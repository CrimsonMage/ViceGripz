//! The decoded-texture cache: the parts of a texture database whose
//! chunks are BCPack-packed (slow to unpack) kept as plain blocks
//! (`bc.rs`) in the cache folder, so a part unpacked once loads at the
//! speed of a file read after.
//!
//! One texture database has one cache, under `textures/` in the cache
//! folder: a data file that only grows (each record one part: its mips
//! as rows of 4x4 blocks) and an index of the records sorted by key (the
//! part's address in the database). The files are named by the
//! database's name and fingerprint ([`crate::cachekey::fingerprint`]:
//! its size, time of last change and first bytes), so a database that
//! changes gets a cache of its own and the old one is no longer read.
//! Reads go through a memory map of the data file.
//!
//! One program writes a cache at a time: it holds the system's lock on
//! a file beside the data (`.bclock`, holding its process id for whoever
//! looks), which the system lets go when the program ends, however it
//! ends; another opening it meanwhile only reads. The index is written
//! beside and moved into place, every few hundred records, every few
//! seconds and when the cache is dropped; records written after the last
//! index are not found again (their bytes stay, unread).
//!
//! ```text
//! data:   "VGBCDAT1", then records:
//!         u32 DXGI format, u32 mips, per mip: u32 level, width, height,
//!         row bytes, rows, then the mip's bytes
//! index:  "VGBCIDX1", u64 count, then per record sorted by key:
//!         u64 key, u64 offset in the data file, u64 length
//! ```
//!
//! All numbers are little-endian.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::Error;
use crate::bc::{BcMip, BcMips};

const DATA_MAGIC: &[u8; 8] = b"VGBCDAT1";
const INDEX_MAGIC: &[u8; 8] = b"VGBCIDX1";

/// The folder under the cache folder the caches are kept in.
pub const FOLDER: &str = "textures";

/// Records added, and time passed, after which the index is written.
const SAVE_EVERY: usize = 256;
const SAVE_AFTER: Duration = Duration::from_secs(2);

/// Where a record lies in the data file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    offset: u64,
    len: u64,
}

/// The cache of one texture database.
pub struct BcCache {
    data_path: PathBuf,
    index_path: PathBuf,
    state: Mutex<State>,
}

struct State {
    index: BTreeMap<u64, Place>,
    /// The data file, open to append to and read.
    file: File,
    /// Whether this program holds the lock file and so writes.
    writable: bool,
    /// The lock file, held open (and so locked) while this program writes.
    _lock: Option<File>,
    /// The data file's length: where the next record goes.
    end: u64,
    /// A map of the data file as long as it was when last mapped.
    map: Option<Arc<memmap2::Mmap>>,
    /// Records added since the index was last written, and when it was.
    unsaved: usize,
    saved_at: Instant,
}

impl BcCache {
    /// The cache of the database at `database` under the cache folder
    /// `cache`, made empty if there is none. Refuses a folder inside a
    /// source tree.
    pub fn open(cache: &Path, database: &Path) -> Result<BcCache, Error> {
        let folder = cache.join(FOLDER);
        crate::ensure_outside_repo(&folder).map_err(|e| Error::Unsupported(e.to_string()))?;
        std::fs::create_dir_all(&folder)?;
        let name = database.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let fingerprint = crate::cachekey::fingerprint(database).ok_or(Error::Corrupt("a database that cannot be read"))?;
        let data_path = folder.join(format!("{name}-{fingerprint:016x}.bcdata"));
        let index_path = folder.join(format!("{name}-{fingerprint:016x}.bcindex"));
        let lock_path = folder.join(format!("{name}-{fingerprint:016x}.bclock"));
        let lock = take_lock(&lock_path);
        let writable = lock.is_some();
        // Written at its end by hand, not opened to append: on Windows a
        // file opened to append cannot be cut short (`prepare_data`).
        let mut file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&data_path)?;
        let end = prepare_data(&mut file, writable)?;
        let index = if end == 0 { BTreeMap::new() } else { read_index(&index_path).unwrap_or_default() };
        let whole = |place: &Place| place.offset >= DATA_MAGIC.len() as u64 && place.offset + place.len <= end;
        let index = index.into_iter().filter(|(_, place)| whole(place)).collect();
        let state = State { index, file, writable, _lock: lock, end, map: None, unsaved: 0, saved_at: Instant::now() };
        Ok(BcCache { data_path, index_path, state: Mutex::new(state) })
    }

    /// The data file's path.
    pub fn data_path(&self) -> &Path {
        &self.data_path
    }

    /// Records the cache holds.
    pub fn len(&self) -> usize {
        self.lock().index.len()
    }

    /// Whether the cache holds nothing.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Bytes of the data file.
    pub fn bytes(&self) -> u64 {
        self.lock().end
    }

    /// Whether a record of `key` is kept.
    pub fn contains(&self, key: u64) -> bool {
        self.lock().index.contains_key(&key)
    }

    /// The record of `key`, if kept and whole.
    pub fn get(&self, key: u64) -> Option<BcMips> {
        let (map, place) = {
            let mut state = self.lock();
            let place = *state.index.get(&key)?;
            let mapped = state.map.as_ref().is_some_and(|m| m.len() as u64 >= place.offset + place.len);
            if !mapped {
                // SAFETY: the data file is only appended to (by the one
                // program holding its lock); bytes once written are never
                // changed, so the map's bytes stay as read.
                let map = unsafe { memmap2::Mmap::map(&state.file) }.ok()?;
                state.map = Some(Arc::new(map));
            }
            (state.map.clone()?, place)
        };
        let bytes = map.get(place.offset as usize..(place.offset + place.len) as usize)?;
        parse_record(bytes)
    }

    /// Keeps `mips` as the record of `key`; a key kept already is left as
    /// it is, and a cache another program writes keeps nothing.
    pub fn put(&self, key: u64, mips: &BcMips) -> Result<(), Error> {
        let record = encode_record(mips);
        let mut state = self.lock();
        if !state.writable || state.index.contains_key(&key) {
            return Ok(());
        }
        let end = state.end;
        state.file.seek(std::io::SeekFrom::Start(end))?;
        state.file.write_all(&record)?;
        let place = Place { offset: state.end, len: record.len() as u64 };
        state.end += place.len;
        state.index.insert(key, place);
        state.unsaved += 1;
        if state.unsaved >= SAVE_EVERY || state.saved_at.elapsed() >= SAVE_AFTER {
            self.write_index(&mut state)?;
        }
        Ok(())
    }

    /// Writes the index if records were added since it was last written.
    pub fn save(&self) -> Result<(), Error> {
        let mut state = self.lock();
        if state.unsaved > 0 {
            self.write_index(&mut state)?;
        }
        Ok(())
    }

    fn write_index(&self, state: &mut State) -> Result<(), Error> {
        write_index(&self.index_path, &state.index)?;
        state.unsaved = 0;
        state.saved_at = Instant::now();
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for BcCache {
    fn drop(&mut self) {
        // The lock file stays: removing it would let a program that opened
        // it just before take a lock on a file no longer there, beside one
        // made after it.
        let _ = self.save();
    }
}

/// Takes the writer's lock at `path`: the system's lock on that file
/// (made where there is none), which it lets go when the file is closed
/// or the program ends. The file, to hold while writing; `None` where
/// another program (or another opener in this one) holds it.
fn take_lock(path: &Path) -> Option<File> {
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path).ok()?;
    file.try_lock().ok()?;
    // The id is for whoever looks; the lock itself is the system's.
    let _ = file.set_len(0).and_then(|()| file.write_all(std::process::id().to_string().as_bytes()));
    Some(file)
}

/// The data file's length, with its magic written where it is new (or,
/// for a cache this program writes, not a cache's); 0 where it holds
/// nothing to read.
fn prepare_data(file: &mut File, writable: bool) -> Result<u64, Error> {
    let len = file.metadata()?.len();
    let mut magic = [0u8; 8];
    file.seek(std::io::SeekFrom::Start(0))?;
    let ours = len >= 8 && file.read_exact(&mut magic).is_ok() && &magic == DATA_MAGIC;
    if ours {
        return Ok(len);
    }
    if !writable {
        return Ok(0);
    }
    file.set_len(0)?;
    file.seek(std::io::SeekFrom::Start(0))?;
    file.write_all(DATA_MAGIC)?;
    Ok(DATA_MAGIC.len() as u64)
}

fn read_index(path: &Path) -> Option<BTreeMap<u64, Place>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.get(..8)? != INDEX_MAGIC {
        return None;
    }
    let count = u64_at(&bytes, 8)? as usize;
    if bytes.len() != 16 + 24 * count {
        return None;
    }
    (0..count)
        .map(|i| {
            let at = 16 + 24 * i;
            Some((u64_at(&bytes, at)?, Place { offset: u64_at(&bytes, at + 8)?, len: u64_at(&bytes, at + 16)? }))
        })
        .collect()
}

/// Writes the index beside and moves it in place, so a crash leaves the
/// old index or the new, never half of one.
fn write_index(path: &Path, index: &BTreeMap<u64, Place>) -> Result<(), Error> {
    let mut out = Vec::with_capacity(16 + 24 * index.len());
    out.extend_from_slice(INDEX_MAGIC);
    out.extend_from_slice(&(index.len() as u64).to_le_bytes());
    for (key, place) in index {
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&place.offset.to_le_bytes());
        out.extend_from_slice(&place.len.to_le_bytes());
    }
    let temporary = path.with_extension("bcindex-new");
    std::fs::write(&temporary, &out)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

fn encode_record(mips: &BcMips) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + mips.mips.len() * 20 + mips.bytes());
    out.extend_from_slice(&mips.format.to_le_bytes());
    out.extend_from_slice(&(mips.mips.len() as u32).to_le_bytes());
    for mip in &mips.mips {
        for value in [mip.level, mip.width, mip.height, mip.row_bytes, mip.rows] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&mip.bytes);
    }
    out
}

fn parse_record(bytes: &[u8]) -> Option<BcMips> {
    let format = u32_at(bytes, 0)?;
    let count = u32_at(bytes, 4)? as usize;
    let mut at = 8;
    let mut mips = Vec::with_capacity(count.min(16));
    for _ in 0..count {
        let field = |k: usize| u32_at(bytes, at + 4 * k);
        let (level, width, height, row_bytes, rows) = (field(0)?, field(1)?, field(2)?, field(3)?, field(4)?);
        at += 20;
        let len = row_bytes as usize * rows as usize;
        let data = bytes.get(at..at + len)?.to_vec();
        at += len;
        mips.push(BcMip { level, width, height, row_bytes, rows, bytes: data });
    }
    (at == bytes.len()).then_some(BcMips { format, mips })
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mips(seed: u8) -> BcMips {
        let mip = |level: u32, side: u32| BcMip {
            level,
            width: side,
            height: side,
            row_bytes: side.div_ceil(4) * 8,
            rows: side.div_ceil(4),
            bytes: vec![seed.wrapping_add(level as u8); (side.div_ceil(4) * 8 * side.div_ceil(4)) as usize],
        };
        BcMips { format: 71, mips: vec![mip(2, 4), mip(3, 2), mip(4, 1)] }
    }

    #[test]
    fn records_come_back_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("db.ttpf");
        std::fs::write(&database, b"RDS5 a database").unwrap();
        let cache = BcCache::open(dir.path(), &database).unwrap();
        assert!(cache.is_empty());
        cache.put(7, &mips(1)).unwrap();
        cache.put(3, &mips(9)).unwrap();
        assert_eq!(cache.get(7), Some(mips(1)));
        assert!(cache.contains(3) && !cache.contains(4));
        drop(cache);
        let again = BcCache::open(dir.path(), &database).unwrap();
        assert_eq!(again.len(), 2);
        assert_eq!(again.get(3), Some(mips(9)));
        assert_eq!(again.get(4), None);
        // A key kept is not written twice.
        let size = again.bytes();
        again.put(3, &mips(5)).unwrap();
        assert_eq!((again.get(3), again.bytes()), (Some(mips(9)), size));
    }

    #[test]
    fn a_second_opener_only_reads() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("db.ttpf");
        std::fs::write(&database, b"RDS5 a database").unwrap();
        let writer = BcCache::open(dir.path(), &database).unwrap();
        writer.put(1, &mips(1)).unwrap();
        writer.save().unwrap();
        let reader = BcCache::open(dir.path(), &database).unwrap();
        assert_eq!(reader.get(1), Some(mips(1)));
        reader.put(2, &mips(2)).unwrap();
        assert!(!reader.contains(2));
        // Records the writer adds later reach the data file only.
        writer.put(3, &mips(3)).unwrap();
        assert_eq!(writer.get(3), Some(mips(3)));
    }

    #[test]
    fn a_lock_left_by_a_process_that_is_gone_is_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("x.bclock");
        // A lock file left behind, naming a process that is gone.
        std::fs::write(&lock, b"4294967295").unwrap();
        let held = take_lock(&lock);
        assert!(held.is_some());
        assert!(take_lock(&lock).is_none());
        // Closing the file (as ending the program does) lets the lock go.
        drop(held);
        assert!(take_lock(&lock).is_some());
    }

    #[test]
    fn a_changed_database_gets_a_cache_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("db.ttpf");
        std::fs::write(&database, b"RDS5 first").unwrap();
        BcCache::open(dir.path(), &database).unwrap().put(1, &mips(1)).unwrap();
        std::fs::write(&database, b"RDS5 second, longer").unwrap();
        assert!(BcCache::open(dir.path(), &database).unwrap().is_empty());
    }

    #[test]
    fn a_damaged_index_or_data_file_is_started_again() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("db.ttpf");
        std::fs::write(&database, b"RDS5 a database").unwrap();
        let cache = BcCache::open(dir.path(), &database).unwrap();
        cache.put(1, &mips(1)).unwrap();
        let (data, index) = (cache.data_path().to_path_buf(), cache.index_path.clone());
        drop(cache);
        // An index cut short reads as none.
        let bytes = std::fs::read(&index).unwrap();
        std::fs::write(&index, &bytes[..bytes.len() - 1]).unwrap();
        assert!(BcCache::open(dir.path(), &database).unwrap().is_empty());
        // A data file that is not a cache's is emptied.
        std::fs::write(&data, b"something else").unwrap();
        let cache = BcCache::open(dir.path(), &database).unwrap();
        assert_eq!((cache.len(), cache.bytes()), (0, 8));
        // A record that does not parse whole is not given.
        assert_eq!(parse_record(&encode_record(&mips(1))[..30]), None);
    }

    #[test]
    fn a_cache_inside_a_source_tree_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".vicegripz-root"), b"").unwrap();
        let database = dir.path().join("db.ttpf");
        std::fs::write(&database, b"RDS5").unwrap();
        assert!(BcCache::open(dir.path(), &database).is_err());
    }
}

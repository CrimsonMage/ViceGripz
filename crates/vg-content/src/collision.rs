//! The map's collision: the `#bn` members of the archives' native tables
//! (composites of triangle meshes and primitives in the world's own
//! space, `bounds.rs`), found by their boxes.
//!
//! The members are named by hashes only, so which one covers a place is
//! read from each member's own header: one pass over an archive's native
//! table reads the first bytes of every `#bn` member (the root's box) and
//! keeps them in the cache (`<archive>.bounds`), so a region later asks
//! only for the members whose boxes meet it. Reading a member needs the
//! owner's reader of the native tables and its workspace
//! (`VG_RPF9_WORKSPACE`, [`crate::sealed::workspace`]); it is asked, never
//! changed.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::bounds::{self, Bound};
use crate::rpf9::{Archive, Reader};
use crate::Error;

const MAGIC: &str = "VVBNDS02";
/// The type the native tables give the map's collision members.
const BOUNDS_TYPE: &str = "#bn";
/// The header bytes the index reads of each member: the root's box.
const HEAD: usize = 0x40;

/// One collision member: its archive, its slots down from the archive's
/// table, and the box its root states, in the world's space.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The archive's place in [`Index::archives`].
    pub archive: u8,
    /// The member's slots (`a/b/c`).
    pub member: String,
    /// The 64-bit hash of its name, as its native table keys it (0
    /// without one): an interior's collision is named after the interior
    /// ([`Index::named`]).
    pub name: u64,
    /// The low and high corners of its box.
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Entry {
    /// Whether it stands in a space of its own rather than the world's:
    /// its box holds the origin (an interior's collision, placed by the
    /// interior's instances; a few of the world's own near the origin are
    /// taken for such too).
    pub fn local(&self) -> bool {
        (0..3).all(|k| self.min[k] <= 0.0 && 0.0 <= self.max[k])
    }

    /// Whether its box comes within `radius` of `centre` across (heights
    /// aside).
    pub fn near(&self, centre: [f32; 2], radius: f32) -> bool {
        let gap = |k: usize| (self.min[k] - centre[k]).max(centre[k] - self.max[k]).max(0.0);
        gap(0).hypot(gap(1)) <= radius
    }
}

/// The collision members of a set of archives.
#[derive(Debug, Default)]
pub struct Index {
    /// The archives, as opened.
    pub archives: Vec<PathBuf>,
    /// Every member found.
    pub entries: Vec<Entry>,
}

impl Index {
    /// The member named `name` (its 64-bit hash as the native table
    /// keys it: `rpf9::name_hash64` of an interior's name, for one).
    pub fn named(&self, name: u64) -> Option<usize> {
        (name != 0).then(|| self.entries.iter().position(|e| e.name == name)).flatten()
    }

    /// The members in the world's space whose boxes come within `radius`
    /// of `centre`, nearest first.
    pub fn within(&self, centre: [f32; 2], radius: f32) -> Vec<usize> {
        let mut found: Vec<(f32, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.local() && e.near(centre, radius))
            .map(|(i, e)| (((e.min[0] + e.max[0]) * 0.5 - centre[0]).hypot((e.min[1] + e.max[1]) * 0.5 - centre[1]), i))
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|(_, i)| i).collect()
    }
}

/// A writer that keeps the first [`HEAD`] bytes and then stops the
/// reader (by failing), so a member's header costs only its first chunk.
struct Head(Vec<u8>);

impl Write for Head {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let room = HEAD - self.0.len();
        self.0.extend_from_slice(&data[..room.min(data.len())]);
        if self.0.len() >= HEAD {
            return Err(std::io::Error::other("header read"));
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The box a member's header states: (low corner, high corner).
fn header_box(head: &[u8]) -> Option<([f32; 3], [f32; 3])> {
    let float = |at: usize| Some(f32::from_le_bytes(head.get(at..at + 4)?.try_into().ok()?));
    let max = [float(0x20)?, float(0x24)?, float(0x28)?];
    let min = [float(0x30)?, float(0x34)?, float(0x38)?];
    (0..3).all(|k| min[k].is_finite() && max[k].is_finite() && min[k] <= max[k]).then_some((min, max))
}

/// The nested archives a pass shares among its threads, and how far it is.
struct Shared<'a> {
    archive: &'a Archive,
    nested: Vec<usize>,
    next: AtomicUsize,
    done: AtomicUsize,
    stop: AtomicBool,
    progress: &'a (dyn Fn(usize, usize) -> bool + Sync),
}

impl Shared<'_> {
    /// One thread's share: nested archives taken in turn until none is
    /// left or the pass is stopped.
    fn work(&self, index: u8) -> Vec<Entry> {
        let mut mine = Vec::new();
        while !self.stop.load(Ordering::Relaxed) {
            let Some(&slot) = self.nested.get(self.next.fetch_add(1, Ordering::Relaxed)) else {
                break;
            };
            if let Ok(child) = self.archive.open_child(slot) {
                collect_all(&child, &slot.to_string(), index, &mut mine);
            }
            if !(self.progress)(self.done.fetch_add(1, Ordering::Relaxed) + 1, self.nested.len()) {
                self.stop.store(true, Ordering::Relaxed);
            }
        }
        mine
    }
}

/// Every collision member of `archive` (down through its nested
/// archives) with its box; `progress` hears how many nested archives are
/// done of how many, and stops the pass by returning `false`.
fn scan_archive(archive: &Archive, index: u8, progress: &(dyn Fn(usize, usize) -> bool + Sync)) -> Option<Vec<Entry>> {
    let nested = archive.entries().iter().filter(|e| e.is_archive()).map(|e| e.slot).collect();
    let shared = Shared { archive, nested, next: AtomicUsize::new(0), done: AtomicUsize::new(0), stop: AtomicBool::new(false), progress };
    let mut found = Vec::new();
    collect(archive, "", index, &mut found);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4));
    let parts: Vec<Vec<Entry>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(|| shared.work(index))).collect();
        workers.into_iter().filter_map(|w| w.join().ok()).collect()
    });
    if shared.stop.load(Ordering::Relaxed) {
        return None;
    }
    found.extend(parts.into_iter().flatten());
    Some(found)
}

/// The collision members of `archive`'s own table (not its nested
/// archives').
fn collect(archive: &Archive, parent: &str, index: u8, out: &mut Vec<Entry>) {
    for e in archive.entries().iter().filter(|e| !e.is_archive() && e.type_extension() == BOUNDS_TYPE) {
        let mut head = Head(Vec::with_capacity(HEAD));
        // The reader stops with an error once the header is in.
        let _ = archive.copy_to(e.slot, &mut head);
        if let Some((min, max)) = header_box(&head.0) {
            let member = if parent.is_empty() { e.slot.to_string() } else { format!("{parent}/{}", e.slot) };
            out.push(Entry { archive: index, member, name: e.name_hash64.unwrap_or(0), min, max });
        }
    }
}

/// [`collect`] down through every nested archive.
fn collect_all(archive: &Archive, parent: &str, index: u8, out: &mut Vec<Entry>) {
    collect(archive, parent, index, out);
    for e in archive.entries().iter().filter(|e| e.is_archive()) {
        if let Ok(child) = archive.open_child(e.slot) {
            collect_all(&child, &format!("{parent}/{}", e.slot), index, out);
        }
    }
}

fn cache_stamp(archive: &Path) -> Result<String, Error> {
    let (size, modified) = crate::cachekey::stamp(archive)?;
    Ok(format!("{size} {modified}"))
}

fn read_cache(path: &Path, stamp: &str, index: u8) -> Option<Vec<Entry>> {
    let text = std::fs::read_to_string(path).ok()?;
    let rest = text.strip_prefix(MAGIC)?.strip_prefix('\n')?;
    let (head, body) = rest.split_once('\n')?;
    if head != stamp {
        return None;
    }
    let row = |line: &str| {
        let mut words = line.split(' ');
        let member = words.next()?.to_owned();
        let name = u64::from_str_radix(words.next()?, 16).ok()?;
        let numbers: Vec<f32> = words.filter_map(|w| w.parse().ok()).collect();
        let [a, b, c, d, e, f] = numbers[..] else {
            return None;
        };
        Some(Entry { archive: index, member, name, min: [a, b, c], max: [d, e, f] })
    };
    Some(body.lines().filter_map(row).collect())
}

fn write_cache(path: &Path, stamp: &str, entries: &[Entry]) -> Result<(), Error> {
    crate::ensure_outside_repo(path).map_err(|e| Error::Unsupported(e.to_string()))?;
    let mut text = format!("{MAGIC}\n{stamp}\n");
    for e in entries {
        let [a, b, c] = e.min;
        let [d, f, g] = e.max;
        text.push_str(&format!("{} {:x} {a} {b} {c} {d} {f} {g}\n", e.member, e.name));
    }
    let temporary = path.with_extension(format!("bounds.{}", std::process::id()));
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

/// The collision index of `archives`: read from `cache`, or made there
/// by a pass over each archive's native table (`progress` hears the
/// archive, the nested archives done and of how many, and stops the pass
/// by returning `false`, which gives `Ok(None)`).
pub fn open(cache: &Path, reader: &Reader, archives: &[PathBuf], progress: &(dyn Fn(&Path, usize, usize) -> bool + Sync)) -> Result<Option<Index>, Error> {
    let mut index = Index { archives: archives.to_vec(), entries: Vec::new() };
    for (number, path) in archives.iter().enumerate() {
        let number = u8::try_from(number).map_err(|_| Error::Unsupported("too many archives".into()))?;
        let file = crate::cachekey::archive_file(cache, path, "bounds");
        let stamp = cache_stamp(path)?;
        if let Some(kept) = read_cache(&file, &stamp, number) {
            index.entries.extend(kept);
            continue;
        }
        let Ok(opened) = reader.archive_at(path) else {
            continue;
        };
        let Some(found) = scan_archive(&opened, number, &|done, all| progress(path, done, all)) else {
            return Ok(None);
        };
        write_cache(&file, &stamp, &found)?;
        index.entries.extend(found);
    }
    Ok(Some(index))
}

/// Reads collision members: keeps the nested archives it opened, so the
/// members of a region (which mostly share a few) are read without
/// opening their tables again.
pub struct Loader {
    reader: Reader,
    archives: Vec<PathBuf>,
    opened: HashMap<(u8, String), Archive>,
}

impl Loader {
    /// A loader of `index`'s members through `reader`.
    pub fn new(reader: Reader, index: &Index) -> Loader {
        Loader { reader, archives: index.archives.clone(), opened: HashMap::new() }
    }

    /// The member's root bound, read whole; `None` if it does not read.
    pub fn load(&mut self, entry: &Entry) -> Option<Bound> {
        let (parent, slot) = match entry.member.rsplit_once('/') {
            Some((parent, slot)) => (parent.to_owned(), slot.parse::<usize>().ok()?),
            None => (String::new(), entry.member.parse::<usize>().ok()?),
        };
        let key = (entry.archive, parent);
        if !self.opened.contains_key(&key) {
            let root = self.reader.archive_at(self.archives.get(usize::from(entry.archive))?).ok()?;
            let archive = if key.1.is_empty() {
                root
            } else {
                let slots = crate::rpf9::parse_slots(&key.1).ok()?;
                slots.iter().try_fold(root, |a, &s| a.open_child(s as usize)).ok()?
            };
            self.opened.insert(key.clone(), archive);
        }
        let archive = self.opened.get(&key)?;
        let system = archive.entry(slot).ok()?.resource_parts()?.0 as usize;
        let mut bytes = Vec::with_capacity(system);
        archive.copy_to(slot, &mut bytes).ok()?;
        bounds::read(&bytes[..system.min(bytes.len())], 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(min: [f32; 3], max: [f32; 3]) -> Entry {
        Entry { archive: 0, member: "1/2".into(), name: 0xabc, min, max }
    }

    #[test]
    fn a_member_is_near_when_its_box_comes_within_the_radius() {
        let e = entry([10.0, 10.0, -5.0], [20.0, 20.0, 5.0]);
        assert!(e.near([15.0, 15.0], 0.0));
        assert!(e.near([0.0, 15.0], 10.0));
        assert!(!e.near([0.0, 0.0], 14.0));
        assert!(e.near([0.0, 0.0], 14.2));
    }

    #[test]
    fn the_head_writer_stops_once_the_header_is_in() {
        let mut head = Head(Vec::new());
        assert!(head.write(&[1; 0x30]).is_ok());
        assert!(head.write(&[2; 0x30]).is_err());
        assert_eq!(head.0.len(), HEAD);
    }

    #[test]
    fn a_header_gives_its_box_and_rejects_an_inside_out_one() {
        let mut head = vec![0u8; HEAD];
        for (k, v) in [5.0f32, 6.0, 7.0].iter().enumerate() {
            head[0x20 + 4 * k..0x24 + 4 * k].copy_from_slice(&v.to_le_bytes());
        }
        assert_eq!(header_box(&head), Some(([0.0; 3], [5.0, 6.0, 7.0])));
        head[0x30..0x34].copy_from_slice(&9.0f32.to_le_bytes());
        assert_eq!(header_box(&head), None);
    }

    #[test]
    fn the_cache_reads_back_what_it_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.bounds");
        let entries = vec![entry([-1.5, 2.0, 3.0], [4.0, 5.25, 6.0])];
        write_cache(&path, "7 8", &entries).unwrap();
        assert_eq!(read_cache(&path, "7 8", 0), Some(entries));
        assert_eq!(read_cache(&path, "7 9", 0), None);
    }

    #[test]
    fn within_lists_the_nearest_first() {
        let index = Index { archives: Vec::new(), entries: vec![entry([100.0, 0.0, 0.0], [110.0, 10.0, 1.0]), entry([1.0, 0.0, 0.0], [10.0, 10.0, 1.0]), entry([500.0; 3], [510.0; 3])] };
        assert_eq!(index.within([5.0, 5.0], 120.0), vec![1, 0]);
    }

    #[test]
    fn a_box_about_the_origin_is_local_and_not_listed_by_place() {
        let index = Index { archives: Vec::new(), entries: vec![entry([-3.0, -2.0, 0.0], [3.0, 5.0, 2.5])] };
        assert!(index.entries[0].local());
        assert!(index.within([0.0, 0.0], 10.0).is_empty());
        assert_eq!(index.named(0xabc), Some(0));
        assert_eq!(index.named(0), None);
    }
}

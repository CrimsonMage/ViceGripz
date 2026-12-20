//! An archive's payloads found without its table of contents, by what
//! marks them: one pass over the file at 16-byte steps.
//!
//! * A **zlib stream** starts an item. A file of more than 64 KiB is
//!   stored as one stream per 64 KiB, each starting at the next multiple
//!   of 16 after the one before; so streams that follow each other that
//!   way, each but the last unpacking to exactly 64 KiB, are one item. (A
//!   file of an exact multiple of 64 KiB cannot be told from its
//!   neighbour: the two come out as one.)
//! * **Stored** files that say their own size: a nested archive's header
//!   (its payloads follow and are found by the same pass; where a nested
//!   archive ends is not in its plain header, so the list is flat), an
//!   audio bank, a Bink video.
//! * What lies between, zero padding trimmed, is one item: **tagged** if
//!   it starts with four letters or digits (a stored file with a magic of
//!   its own, its size taken to be the whole stretch), else **unread**
//!   (bytes that are neither: high entropy in the archives seen).
//!
//! An item's kind comes from its first bytes unpacked. The pass keeps
//! nothing of the file in memory and can stop and go on: [`Scanner::resume`]
//! says where. [`Index`] is the list kept on disk, outside the repository.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use vg_game::{adat, rpf};

use crate::Error;

/// A file is cut into streams of this many unpacked bytes.
pub const SLICE: u64 = 65536;
const STEP: usize = 16;
/// A stream that unpacks to more is not taken for one.
const MAX_STREAM: u64 = 256 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Kind {
    /// The header and table of contents of a nested archive.
    Archive = 1,
    Xml = 2,
    Text = 3,
    /// Starts with a magic of four letters or digits ([`Item::head`]).
    Tagged = 4,
    /// A memory image with pointers placed at a fixed base, whose first
    /// page names itself a page directory.
    Directory = 5,
    /// A memory image with pointers, without that mark.
    Pages = 6,
    AudioBank = 7,
    Video = 8,
    Binary = 9,
    /// Not a stream and not a known stored file.
    Unread = 10,
}

impl Kind {
    pub const ALL: [Kind; 10] = [
        Kind::Archive,
        Kind::Xml,
        Kind::Text,
        Kind::Tagged,
        Kind::Directory,
        Kind::Pages,
        Kind::AudioBank,
        Kind::Video,
        Kind::Binary,
        Kind::Unread,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Archive => "archive",
            Kind::Xml => "xml",
            Kind::Text => "text",
            Kind::Tagged => "tagged",
            Kind::Directory => "directory",
            Kind::Pages => "pages",
            Kind::AudioBank => "audio",
            Kind::Video => "video",
            Kind::Binary => "binary",
            Kind::Unread => "unread",
        }
    }

    fn from_u8(v: u8) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| *k as u8 == v)
    }

    /// Whether the content reads as text.
    pub fn is_text(self) -> bool {
        matches!(self, Kind::Xml | Kind::Text)
    }
}

/// One payload of an archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    /// Where it starts in the file.
    pub offset: u64,
    /// Bytes it takes in the file.
    pub size: u64,
    /// Bytes unpacked (the same for a stored item).
    pub unpacked: u64,
    /// zlib streams of a packed item, streams of an audio bank, frames of
    /// a video; else 0.
    pub count: u32,
    pub kind: Kind,
    /// Packed as zlib streams (else stored).
    pub packed: bool,
    /// Its first eight bytes, unpacked.
    pub head: [u8; 8],
}

const RECORD: usize = 40;

impl Item {
    fn to_bytes(self) -> [u8; RECORD] {
        let mut out = [0u8; RECORD];
        out[..8].copy_from_slice(&self.offset.to_le_bytes());
        out[8..16].copy_from_slice(&self.size.to_le_bytes());
        out[16..24].copy_from_slice(&self.unpacked.to_le_bytes());
        out[24..28].copy_from_slice(&self.count.to_le_bytes());
        out[28] = self.kind as u8;
        out[29] = u8::from(self.packed);
        out[32..].copy_from_slice(&self.head);
        out
    }

    fn from_bytes(b: &[u8; RECORD]) -> Option<Item> {
        let u64_at = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| b[at + i]));
        Some(Item {
            offset: u64_at(0),
            size: u64_at(8),
            unpacked: u64_at(16),
            count: u64_at(24) as u32,
            kind: Kind::from_u8(b[28])?,
            packed: b[29] != 0,
            head: std::array::from_fn(|i| b[32 + i]),
        })
    }

    /// The magic of a tagged item, or its first bytes as hex.
    pub fn head_text(&self) -> String {
        if self.kind == Kind::Tagged {
            String::from_utf8_lossy(&self.head[..4]).into_owned()
        } else {
            self.head.iter().map(|b| format!("{b:02x}")).collect()
        }
    }
}

fn head8(bytes: &[u8]) -> [u8; 8] {
    std::array::from_fn(|i| bytes.get(i).copied().unwrap_or(0))
}

fn is_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4].iter().all(u8::is_ascii_alphanumeric)
}

/// Text in ASCII or UTF-8: nothing below a space but line ends and tabs
/// in its first bytes, and mostly ASCII.
fn is_text(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(64)];
    let plain = |b: &u8| b.is_ascii_graphic() || matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    !sample.is_empty()
        && sample.iter().all(|b| plain(b) || *b >= 0x80)
        && sample.iter().filter(|b| plain(b)).count() * 4 >= sample.len() * 3
}

/// A page of a memory image: eight zero bytes, then a pointer into the
/// 0x5000_0000 space; `Directory` if the page names itself at +16.
fn pages(bytes: &[u8]) -> Option<Kind> {
    let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let image = word(0)? == 0 && word(4)? == 0 && word(8)? >> 28 == 5 && word(12)? == 0;
    image.then(|| {
        if bytes.get(16..20) == Some(b"0DRP") {
            Kind::Directory
        } else {
            Kind::Pages
        }
    })
}

/// What unpacked content is, from its first bytes.
pub fn classify(bytes: &[u8]) -> Kind {
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let first = text.iter().find(|b| !b.is_ascii_whitespace());
    if is_text(text) {
        return if first == Some(&b'<') {
            Kind::Xml
        } else {
            Kind::Text
        };
    }
    if is_magic(bytes) {
        return Kind::Tagged;
    }
    pages(bytes).unwrap_or(Kind::Binary)
}

/// zlib streams being joined into one item.
struct Run {
    item: Item,
    /// Where the next stream of the item would start.
    next: usize,
    /// Bytes the last stream unpacked to.
    last: u64,
}

/// A stretch that is neither stream nor known stored file.
struct Gap {
    start: usize,
    /// End of its last row that is not zero.
    end: usize,
}

pub struct Scanner<'a> {
    bytes: &'a [u8],
    /// The archive's own header: a nested one has the same constants.
    header: rpf::Header,
    pos: usize,
    run: Option<Run>,
    gap: Option<Gap>,
    inflate: zlib_rs::Inflate,
    scratch: Vec<u8>,
}

fn align(at: usize) -> usize {
    at.next_multiple_of(STEP)
}

impl<'a> Scanner<'a> {
    /// Scans `bytes` (a whole archive) from `from`: 0 for the start (the
    /// archive's own header and table are skipped), or a [`Scanner::resume`]
    /// point.
    pub fn new(bytes: &'a [u8], from: u64) -> Result<Scanner<'a>, Error> {
        let header = rpf::Header::parse(bytes)?;
        let start = align(header.data_start as usize).max(from as usize);
        Ok(Scanner {
            bytes,
            header,
            pos: start.min(bytes.len()),
            run: None,
            gap: None,
            inflate: zlib_rs::Inflate::new(true, 15),
            scratch: vec![0; 2 * SLICE as usize],
        })
    }

    pub fn done(&self) -> bool {
        self.pos >= self.bytes.len() && self.run.is_none() && self.gap.is_none()
    }

    /// Bytes of the file passed.
    pub fn position(&self) -> u64 {
        self.pos as u64
    }

    /// Where a new scanner goes on without losing an item: the start of
    /// the item not yet finished.
    pub fn resume(&self) -> u64 {
        let open = self.run.as_ref().map(|r| r.item.offset as usize);
        let open = open.or(self.gap.as_ref().map(|g| g.start));
        open.unwrap_or(self.pos) as u64
    }

    /// Passes at least `budget` more bytes of the file (or to its end),
    /// adding the items finished to `out`.
    pub fn step(&mut self, budget: usize, out: &mut Vec<Item>) {
        let until = self.pos.saturating_add(budget).min(self.bytes.len());
        while self.pos < until {
            self.row(out);
        }
        if self.pos >= self.bytes.len() {
            self.close_run(out);
            self.close_gap(out);
        }
    }

    /// Looks at the 16 bytes at the position and moves past what starts
    /// there.
    fn row(&mut self, out: &mut Vec<Item>) {
        let at = self.pos;
        let row = &self.bytes[at..self.bytes.len().min(at + STEP)];
        if let Some((used, unpacked, head)) = self.stream(at) {
            self.close_gap(out);
            self.add_stream(at, used, unpacked, head, out);
            self.pos = align(at + used);
            return;
        }
        if let Some(item) = stored(&self.bytes[at..], at as u64, &self.header) {
            self.close_run(out);
            self.close_gap(out);
            self.pos = align(at + item.size as usize);
            out.push(item);
            return;
        }
        self.pos = at + STEP;
        if row.iter().all(|&b| b == 0) {
            return;
        }
        self.close_run(out);
        let end = at + row.len();
        match &mut self.gap {
            Some(gap) => gap.end = end,
            None => self.gap = Some(Gap { start: at, end }),
        }
    }

    /// A complete zlib stream at `at`: bytes it takes, bytes it unpacks
    /// to, and the first of those.
    fn stream(&mut self, at: usize) -> Option<(usize, u64, [u8; 64])> {
        let source = &self.bytes[at..];
        let header = u16::from_be_bytes([*source.first()?, *source.get(1)?]);
        // Deflate with a 32 KiB window, and the check bits right.
        if header >> 8 != 0x78 || header % 31 != 0 || header & 0x20 != 0 {
            return None;
        }
        self.inflate.reset(true);
        let mut head = [0u8; 64];
        let (mut read, mut written) = (0usize, 0u64);
        loop {
            let status = self
                .inflate
                .decompress(
                    &source[read..],
                    &mut self.scratch,
                    zlib_rs::InflateFlush::NoFlush,
                )
                .ok()?;
            let (next_read, next_written) =
                (self.inflate.total_in() as usize, self.inflate.total_out());
            if written < 64 {
                let n = (next_written.min(64) - written) as usize;
                head[written as usize..written as usize + n].copy_from_slice(&self.scratch[..n]);
            }
            if status == zlib_rs::Status::StreamEnd {
                return (next_written > 0).then_some((next_read, next_written, head));
            }
            if (next_read == read && next_written == written) || next_written > MAX_STREAM {
                return None;
            }
            (read, written) = (next_read, next_written);
        }
    }

    fn add_stream(
        &mut self,
        at: usize,
        used: usize,
        unpacked: u64,
        head: [u8; 64],
        out: &mut Vec<Item>,
    ) {
        let next = align(at + used);
        if let Some(run) = self
            .run
            .as_mut()
            .filter(|r| r.next == at && r.last == SLICE)
        {
            run.item.size = (at + used) as u64 - run.item.offset;
            run.item.unpacked += unpacked;
            run.item.count += 1;
            (run.next, run.last) = (next, unpacked);
            return;
        }
        self.close_run(out);
        let shown = &head[..unpacked.min(64) as usize];
        self.run = Some(Run {
            item: Item {
                offset: at as u64,
                size: used as u64,
                unpacked,
                count: 1,
                kind: classify(shown),
                packed: true,
                head: head8(shown),
            },
            next,
            last: unpacked,
        });
    }

    fn close_run(&mut self, out: &mut Vec<Item>) {
        out.extend(self.run.take().map(|run| run.item));
    }

    fn close_gap(&mut self, out: &mut Vec<Item>) {
        let Some(gap) = self.gap.take() else {
            return;
        };
        let bytes = &self.bytes[gap.start..gap.end];
        out.push(Item {
            offset: gap.start as u64,
            size: bytes.len() as u64,
            unpacked: bytes.len() as u64,
            count: 0,
            kind: if is_magic(bytes) {
                Kind::Tagged
            } else {
                Kind::Unread
            },
            packed: false,
            head: head8(bytes),
        });
    }
}

/// A stored file that says its own size, at the start of `bytes`.
fn stored(bytes: &[u8], offset: u64, outer: &rpf::Header) -> Option<Item> {
    let (kind, size, count) = match bytes.get(..4)? {
        m if m == rpf::MAGIC => nested(bytes, outer)?,
        m if m == adat::MAGIC => bank(bytes)?,
        [b'K', b'B', b'2', b'a'..=b'z'] => video(bytes)?,
        _ => return None,
    };
    (size <= bytes.len() as u64).then_some(Item {
        offset,
        size,
        unpacked: size,
        count,
        kind,
        packed: false,
        head: head8(bytes),
    })
}

fn nested(bytes: &[u8], outer: &rpf::Header) -> Option<(Kind, u64, u32)> {
    let header = rpf::Header::parse(bytes).ok()?;
    (header.constants == outer.constants).then_some((
        Kind::Archive,
        u64::from(header.data_start),
        0,
    ))
}

fn bank(bytes: &[u8]) -> Option<(Kind, u64, u32)> {
    let len = adat::header_len(bytes).ok()?;
    let bank = adat::Bank::parse(bytes.get(..len)?).ok()?;
    Some((Kind::AudioBank, bank.extent(), bank.streams.len() as u32))
}

/// A Bink 2 file: +4 its size less 8, +8 frames, +20 width, +24 height.
fn video(bytes: &[u8]) -> Option<(Kind, u64, u32)> {
    let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let (size, frames) = (u64::from(word(4)?) + 8, word(8)?);
    let plausible =
        frames > 0 && (1..=16384).contains(&word(20)?) && (1..=16384).contains(&word(24)?);
    plausible.then_some((Kind::Video, size, frames))
}

/// The bytes of `item` unpacked, at most `limit` of them.
pub fn read(bytes: &[u8], item: &Item, limit: usize) -> Result<Vec<u8>, Error> {
    let end = item
        .offset
        .checked_add(item.size)
        .filter(|&e| e <= bytes.len() as u64);
    let end = end.ok_or(Error::Corrupt("an item outside its file"))? as usize;
    let mut source = &bytes[item.offset as usize..end];
    if !item.packed {
        return Ok(source[..source.len().min(limit)].to_vec());
    }
    let mut out = Vec::new();
    let mut inflate = zlib_rs::Inflate::new(true, 15);
    let mut offset = item.offset as usize;
    for _ in 0..item.count {
        if out.len() >= limit {
            break;
        }
        inflate.reset(true);
        let used = unpack_stream(&mut inflate, source, &mut out)?;
        let next = align(offset + used);
        source = source.get(next - offset..).unwrap_or(&[]);
        offset = next;
    }
    out.truncate(limit);
    Ok(out)
}

/// The first `n` bytes of `item` unpacked (fewer where it is shorter):
/// only as much of its first stream is inflated as they need, where
/// [`read`] inflates whole streams.
pub fn start(bytes: &[u8], item: &Item, n: usize) -> Result<Vec<u8>, Error> {
    let end = item.offset.checked_add(item.size).filter(|&e| e <= bytes.len() as u64);
    let end = end.ok_or(Error::Corrupt("an item outside its file"))? as usize;
    let source = &bytes[item.offset as usize..end];
    if !item.packed {
        return Ok(source[..source.len().min(n)].to_vec());
    }
    let mut out = vec![0u8; n];
    let mut inflate = zlib_rs::Inflate::new(true, 15);
    let (mut read, mut written) = (0usize, 0usize);
    while written < n {
        let status = inflate
            .decompress(&source[read..], &mut out[written..], zlib_rs::InflateFlush::NoFlush)
            .map_err(|_| Error::Corrupt("zlib stream"))?;
        let (next_read, next_written) = (inflate.total_in() as usize, inflate.total_out() as usize);
        let stuck = next_read == read && next_written == written;
        (read, written) = (next_read, next_written);
        if status == zlib_rs::Status::StreamEnd || stuck {
            break;
        }
    }
    out.truncate(written);
    Ok(out)
}

/// The zlib streams of a packed `item`, each unpacked on its own. A
/// memory image's page is one stream, and a page of exactly 64 KiB comes
/// out of the scan as one item with the page behind it, so pages are
/// counted in streams, not in items.
pub fn streams(bytes: &[u8], item: &Item) -> Result<Vec<Vec<u8>>, Error> {
    let end = item
        .offset
        .checked_add(item.size)
        .filter(|&e| e <= bytes.len() as u64);
    let end = end.ok_or(Error::Corrupt("an item outside its file"))? as usize;
    if !item.packed {
        return Err(Error::Unsupported("a stored item has no streams".into()));
    }
    let mut source = &bytes[item.offset as usize..end];
    let mut inflate = zlib_rs::Inflate::new(true, 15);
    let mut offset = item.offset as usize;
    let mut out = Vec::with_capacity(item.count as usize);
    for _ in 0..item.count {
        inflate.reset(true);
        let mut stream = Vec::new();
        let used = unpack_stream(&mut inflate, source, &mut stream)?;
        out.push(stream);
        let next = align(offset + used);
        source = source.get(next - offset..).unwrap_or(&[]);
        offset = next;
    }
    Ok(out)
}

/// Where the zlib streams of a packed `item` lie: per stream its offset
/// in the file, the bytes it takes there, and its bytes unpacked.
pub fn spans(bytes: &[u8], item: &Item) -> Result<Vec<(u64, usize, Vec<u8>)>, Error> {
    let end = item
        .offset
        .checked_add(item.size)
        .filter(|&e| e <= bytes.len() as u64 && item.packed);
    let end = end.ok_or(Error::Corrupt("an item outside its file"))? as usize;
    let mut inflate = zlib_rs::Inflate::new(true, 15);
    let mut offset = item.offset as usize;
    let mut out = Vec::with_capacity(item.count as usize);
    for _ in 0..item.count {
        inflate.reset(true);
        let mut stream = Vec::new();
        let used = unpack_stream(&mut inflate, bytes.get(offset..end).unwrap_or(&[]), &mut stream)?;
        out.push((offset as u64, used, stream));
        offset = align(offset + used);
    }
    Ok(out)
}

/// Appends one stream unpacked to `out`; the bytes of `source` it took.
fn unpack_stream(
    inflate: &mut zlib_rs::Inflate,
    source: &[u8],
    out: &mut Vec<u8>,
) -> Result<usize, Error> {
    let bad = Error::Corrupt("zlib stream");
    let (mut read, start) = (0usize, out.len());
    loop {
        let filled = out.len();
        out.resize(filled + SLICE as usize, 0);
        let status = inflate
            .decompress(
                &source[read..],
                &mut out[filled..],
                zlib_rs::InflateFlush::NoFlush,
            )
            .map_err(|_| Error::Corrupt("zlib stream"))?;
        let next_read = inflate.total_in() as usize;
        let written = start + inflate.total_out() as usize;
        let stuck = next_read == read && written == filled;
        out.truncate(written);
        match status {
            zlib_rs::Status::StreamEnd => return Ok(next_read),
            _ if stuck => return Err(bad),
            _ => read = next_read,
        }
    }
}

/// The items of one archive, as kept on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    /// Size and modification time of the archive the items are of.
    pub file_size: u64,
    pub modified: u64,
    /// Where the pass goes on; the file's size once it is complete.
    pub resume: u64,
    pub items: Vec<Item>,
}

pub(crate) const INDEX_MAGIC: &[u8; 8] = b"VVINDEX1";
const INDEX_HEADER: usize = 40;

impl Index {
    pub fn complete(&self) -> bool {
        self.resume >= self.file_size
    }
}

fn stamp(archive: &Path) -> std::io::Result<(u64, u64)> {
    let meta = std::fs::metadata(archive)?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Ok((meta.len(), modified))
}

/// The folder indexes go to when none is named: `vicegripz` under the
/// user's cache folder (`$XDG_CACHE_HOME`, else `~/.cache`; on Windows,
/// where those are not set, `%LOCALAPPDATA%`).
pub fn default_cache() -> Option<PathBuf> {
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let home_cache = || absolute("HOME").map(|home| home.join(".cache"));
    let base = absolute("XDG_CACHE_HOME").or_else(|| if cfg!(windows) { absolute("LOCALAPPDATA").or_else(home_cache) } else { home_cache() })?;
    Some(base.join("vicegripz"))
}

/// Where the index of `archive` is kept under `cache`: named by the
/// archive's name and a fingerprint of the file, so a dump folder moved
/// or renamed keeps its indexes (`cachekey.rs`; an index under the old
/// name, a hash of the whole path, is taken over).
pub fn index_path(cache: &Path, archive: &Path) -> PathBuf {
    crate::cachekey::archive_file(cache, archive, "index")
}

/// The index kept for `archive`, if it is of the file as it is now.
pub fn load(cache: &Path, archive: &Path) -> Result<Option<Index>, Error> {
    let Ok(mut file) = std::fs::File::open(index_path(cache, archive)) else {
        return Ok(None);
    };
    let mut header = [0u8; INDEX_HEADER];
    if file.read_exact(&mut header).is_err() || &header[..8] != INDEX_MAGIC {
        return Ok(None);
    }
    let word = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| header[at + i]));
    let (file_size, modified, resume, count) = (word(8), word(16), word(24), word(32));
    if stamp(archive)? != (file_size, modified) {
        return Ok(None);
    }
    let mut records = Vec::new();
    file.take(count.saturating_mul(RECORD as u64))
        .read_to_end(&mut records)?;
    let items: Vec<Item> = records
        .chunks_exact(RECORD)
        .filter_map(|r| Item::from_bytes(r.try_into().ok()?))
        .collect();
    if items.len() as u64 != count {
        return Ok(None);
    }
    Ok(Some(Index {
        file_size,
        modified,
        resume,
        items,
    }))
}

/// Writes the items after the first `kept` and the header: the file on
/// disk stays an index of what its header counts.
fn save(path: &Path, index: &Index, kept: usize) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    file.seek(SeekFrom::Start((INDEX_HEADER + kept * RECORD) as u64))?;
    let mut records = Vec::with_capacity((index.items.len() - kept) * RECORD);
    for item in &index.items[kept..] {
        records.extend_from_slice(&item.to_bytes());
    }
    file.write_all(&records)?;
    let mut header = INDEX_MAGIC.to_vec();
    for word in [
        index.file_size,
        index.modified,
        index.resume,
        index.items.len() as u64,
    ] {
        header.extend_from_slice(&word.to_le_bytes());
    }
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header)
}

/// Bytes passed between two saves of the index.
const SAVE_EVERY: usize = 256 << 20;
/// Bytes passed between two calls of `progress`.
const TELL_EVERY: usize = 16 << 20;

/// Indexes `archive` (its bytes are `bytes`), going on from the index
/// kept under `cache` if there is one, and keeps the result there.
/// `progress` hears how far the pass is and how many items it has, and
/// stops it by returning `false` (what is done so far is kept).
pub fn scan(
    cache: &Path,
    archive: &Path,
    bytes: &[u8],
    progress: &mut dyn FnMut(u64, usize) -> bool,
) -> Result<Index, Error> {
    scan_in_steps(cache, archive, bytes, TELL_EVERY, progress)
}

fn scan_in_steps(
    cache: &Path,
    archive: &Path,
    bytes: &[u8],
    step: usize,
    progress: &mut dyn FnMut(u64, usize) -> bool,
) -> Result<Index, Error> {
    let (file_size, modified) = stamp(archive)?;
    let mut index = load(cache, archive)?.unwrap_or(Index {
        file_size,
        modified,
        resume: 0,
        items: Vec::new(),
    });
    if index.complete() {
        return Ok(index);
    }
    std::fs::create_dir_all(cache)?;
    let path = index_path(cache, archive);
    let mut scanner = Scanner::new(bytes, index.resume)?;
    let (mut kept, mut since_save) = (index.items.len(), 0usize);
    let mut go_on = true;
    while go_on && !scanner.done() {
        scanner.step(step, &mut index.items);
        since_save += step;
        go_on = progress(scanner.position(), index.items.len());
        if since_save >= SAVE_EVERY || !go_on || scanner.done() {
            index.resume = if scanner.done() {
                file_size
            } else {
                scanner.resume()
            };
            save(&path, &index, kept)?;
            (kept, since_save) = (index.items.len(), 0);
        }
    }
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::zlib_stored;

    /// An archive header whose table of contents ends at `data_start`.
    fn header(data_start: u32) -> Vec<u8> {
        let mut out = rpf::MAGIC.to_vec();
        out.extend_from_slice(&data_start.to_le_bytes());
        out.extend_from_slice(&(data_start - 16).to_le_bytes());
        out.resize(rpf::HEADER, 0);
        out[0x24] = 1;
        out[0x2c] = 1;
        out.resize(data_start as usize, 0xA7);
        out
    }

    fn pad(bytes: &mut Vec<u8>, to: usize) {
        bytes.resize(bytes.len().next_multiple_of(to), 0);
    }

    fn noise(n: usize, seed: u64) -> Vec<u8> {
        let mut state = seed | 1;
        (0..n)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8 | 0x80
            })
            .collect()
    }

    /// An archive with one item of each kind; the offsets of the items.
    fn archive() -> (Vec<u8>, Vec<u64>) {
        let mut b = header(0x80);
        let mut at = Vec::new();
        let mut start = |b: &mut Vec<u8>, to: usize| {
            pad(b, to);
            at.push(b.len() as u64);
        };
        // A small XML file.
        start(&mut b, 16);
        b.extend(zlib_stored(b"\xEF\xBB\xBF<?xml version=\"1.0\"?><a/>"));
        // A text file of 2.5 slices: three streams, 16-byte aligned.
        start(&mut b, 16);
        let text: Vec<u8> = b"line of text\n"
            .iter()
            .cycle()
            .take(SLICE as usize * 5 / 2)
            .copied()
            .collect();
        for slice in text.chunks(SLICE as usize) {
            pad(&mut b, 16);
            b.extend(zlib_stored(slice));
        }
        // A page directory, right behind: a new item, the one before ended short.
        start(&mut b, 16);
        let mut page = vec![0u8; 8];
        page.extend_from_slice(&0x5000_0123u64.to_le_bytes());
        page.extend_from_slice(b"0DRPz\0\0\0");
        page.resize(300, 1);
        b.extend(zlib_stored(&page));
        // Bytes that are nothing known.
        start(&mut b, 4096);
        b.extend(noise(1000, 5));
        // A nested archive's header, then a tagged binary stream in it.
        start(&mut b, 4096);
        b.extend(header(0x60));
        start(&mut b, 16);
        b.extend(zlib_stored(b"PSIN\0\0\x01\0 and so on"));
        // A stored video and a stored audio bank.
        start(&mut b, 4096);
        let mut video = b"KB2n".to_vec();
        for word in [92u32, 30, 0, 30, 1280, 720] {
            video.extend_from_slice(&word.to_le_bytes());
        }
        video.resize(100, 0x33);
        b.extend(video);
        start(&mut b, 4096);
        let mut bank = adat::MAGIC.to_vec();
        for word in [0u32, 1, 28, 1 << 29] {
            bank.extend_from_slice(&word.to_le_bytes());
        }
        bank.extend_from_slice(
            &(u64::from(adat::TAG_DATA) << 56 | 0x40 << 28 | 0x100).to_le_bytes(),
        );
        bank.resize(0x140, 0x44);
        b.extend(bank);
        // A stored file with a magic of its own, to the end.
        start(&mut b, 4096);
        b.extend_from_slice(b"SGD5");
        b.extend(noise(600, 9));
        pad(&mut b, 4096);
        (b, at)
    }

    fn scan_all(bytes: &[u8], budget: usize) -> Vec<Item> {
        let mut scanner = Scanner::new(bytes, 0).unwrap();
        let mut items = Vec::new();
        while !scanner.done() {
            scanner.step(budget, &mut items);
        }
        items
    }

    #[test]
    fn every_kind_is_found_with_its_place_and_size() {
        let (bytes, at) = archive();
        let items = scan_all(&bytes, usize::MAX);
        let got: Vec<(u64, Kind, bool, u32)> = items
            .iter()
            .map(|i| (i.offset, i.kind, i.packed, i.count))
            .collect();
        assert_eq!(
            got,
            [
                (at[0], Kind::Xml, true, 1),
                (at[1], Kind::Text, true, 3),
                (at[2], Kind::Directory, true, 1),
                (at[3], Kind::Unread, false, 0),
                (at[4], Kind::Archive, false, 0),
                (at[5], Kind::Tagged, true, 1),
                (at[6], Kind::Video, false, 30),
                (at[7], Kind::AudioBank, false, 1),
                (at[8], Kind::Tagged, false, 0),
            ]
        );
        assert_eq!(items[1].unpacked, SLICE * 5 / 2);
        // Stretches between items are measured in whole 16-byte rows.
        assert_eq!((items[3].size, items[4].size), (1008, 0x60));
        assert_eq!(
            (items[6].size, items[7].size, items[8].size),
            (100, 0x140, 608)
        );
        assert_eq!(
            (items[5].head_text(), items[8].head_text()),
            ("PSIN".to_owned(), "SGD5".to_owned())
        );

        let text = read(&bytes, &items[1], usize::MAX).unwrap();
        assert_eq!(text.len() as u64, SLICE * 5 / 2);
        assert!(text.starts_with(b"line of text\nline"));
        assert_eq!(read(&bytes, &items[1], 100).unwrap().len(), 100);
        assert_eq!(read(&bytes, &items[0], 1 << 20).unwrap()[3..8], *b"<?xml");
        assert_eq!(read(&bytes, &items[8], 1 << 20).unwrap()[..4], *b"SGD5");
        let outside = Item {
            size: bytes.len() as u64,
            ..items[8]
        };
        assert!(read(&bytes, &outside, 10).is_err());
    }

    #[test]
    fn the_start_of_an_item_is_read_without_its_whole_stream() {
        let (bytes, _) = archive();
        let items = scan_all(&bytes, usize::MAX);
        let text = &items[1];
        let start = super::start(&bytes, text, 20).unwrap();
        assert_eq!(start, read(&bytes, text, 20).unwrap());
        assert_eq!(&start[..12], b"line of text");
        // Asked for more than a stored item holds: what there is.
        assert_eq!(super::start(&bytes, &items[6], 1 << 20).unwrap().len(), 100);
    }

    #[test]
    fn a_pass_in_steps_and_from_resume_points_finds_the_same() {
        let (bytes, _) = archive();
        let whole = scan_all(&bytes, usize::MAX);
        assert_eq!(scan_all(&bytes, 16), whole);
        assert_eq!(scan_all(&bytes, 5000), whole);
        // Stop anywhere, go on from the resume point with a new scanner.
        for stop in [0x90usize, 0x400, 0x8000, 0x2_9000, 0x2_c100] {
            let mut first = Scanner::new(&bytes, 0).unwrap();
            let mut items = Vec::new();
            first.step(stop, &mut items);
            let mut second = Scanner::new(&bytes, first.resume()).unwrap();
            while !second.done() {
                second.step(usize::MAX, &mut items);
            }
            assert_eq!(items, whole, "stopped after {stop:#x}");
        }
    }

    #[test]
    fn content_is_classified_by_its_first_bytes() {
        assert_eq!(classify(b"  \r\n<Root>"), Kind::Xml);
        assert_eq!(classify(b"name = value\n"), Kind::Text);
        assert_eq!(
            classify("Wort für Wort, Zeile für Zeile".as_bytes()),
            Kind::Text
        );
        assert_eq!(classify(b"Text\x01\x02\x03\x04"), Kind::Tagged);
        assert_eq!(classify(b"RBF0\xfb\xff\x01\0"), Kind::Tagged);
        assert_eq!(classify(b"ab\0\0"), Kind::Binary);
        assert_eq!(classify(b""), Kind::Binary);
        let mut page = vec![0u8; 8];
        page.extend_from_slice(&0x5123_4560u64.to_le_bytes());
        assert_eq!(classify(&page), Kind::Pages);
        page[11] = 0x40;
        assert_eq!(classify(&page), Kind::Binary);
    }

    #[test]
    fn the_index_is_kept_and_a_stopped_pass_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let (bytes, _) = archive();
        let path = dir.path().join("made-up.rpf");
        std::fs::write(&path, &bytes).unwrap();
        let cache = dir.path().join("cache");
        assert_eq!(load(&cache, &path).unwrap(), None);

        // Stopped after the second report of a pass in small steps.
        let whole = scan_all(&bytes, usize::MAX);
        let mut calls = 0;
        let stopped = scan_in_steps(&cache, &path, &bytes, 0x4000, &mut |_, _| {
            calls += 1;
            calls < 2
        })
        .unwrap();
        assert!(!stopped.complete());
        assert!(!stopped.items.is_empty() && stopped.items.len() < whole.len());
        assert_eq!(load(&cache, &path).unwrap().unwrap(), stopped);

        let mut reports = 0;
        let done = scan(&cache, &path, &bytes, &mut |_, _| {
            reports += 1;
            true
        })
        .unwrap();
        assert!(done.complete());
        assert_eq!(done.items, whole);
        assert_eq!(load(&cache, &path).unwrap().unwrap(), done);
        // A complete index is not scanned again.
        let again = scan(&cache, &path, &bytes, &mut |_, _| panic!("scanned again")).unwrap();
        assert_eq!(again, done);

        // The archive changed: the index is not its any more.
        let mut longer = bytes.clone();
        longer.extend_from_slice(&[0; 16]);
        std::fs::write(&path, &longer).unwrap();
        assert_eq!(load(&cache, &path).unwrap(), None);
    }
}

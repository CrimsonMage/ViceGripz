//! Memory images: payloads the title maps and uses in place, with their
//! pointers already written for fixed bases. An image has a *system*
//! segment (structures; pointers into it are `0x5000_0000 + offset`) and
//! may have a *graphics* segment (buffers; `0x6000_0000 + offset`). In an
//! archive it is a row of files: the pages of the system segment one
//! after the other, then those of the graphics segment; a page starts in
//! its segment where the page before it ended. A page directory says how
//! far its system segment reaches (its blocks tile it); without one, how
//! many of the files are system pages is not written anywhere plain, and
//! it is taken to be the split under which most pointers land inside
//! their segment.
//!
//! Two things in a system segment describe themselves:
//!
//! * a **page directory**: at +0x10 a marker and a version, at +0x38 a
//!   pointer to a table of 16-byte records (u32 type hash, u32 size, u64
//!   pointer), counted by the u16 at +0x4c: the blocks of the image, each
//!   with the hash of its type's name;
//! * **buffer records**: a pointer into the graphics segment with, in the
//!   16 bytes before it, u32 element count, u16 element size, u16 kind,
//!   u32 format, u32 0.

use crate::Error;
use crate::scan::{self, Item, Kind};

pub const SYSTEM_BASE: u64 = 0x5000_0000;
pub const GRAPHICS_BASE: u64 = 0x6000_0000;
const SEGMENT_SPAN: u64 = 0x1000_0000;
const DIRECTORY_MARK: &[u8; 4] = b"0DRP";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Segment {
    System,
    Graphics,
}

/// A value that has the form of a pointer: where it would point.
pub fn pointer(value: u64) -> Option<(Segment, usize)> {
    let segment = match value & !(SEGMENT_SPAN - 1) {
        SYSTEM_BASE => Segment::System,
        GRAPHICS_BASE => Segment::Graphics,
        _ => return None,
    };
    // Structures and buffers start at multiples of 4 at least; a hash that
    // happens to have the form of a pointer mostly does not.
    (value & 3 == 0).then_some((segment, (value & (SEGMENT_SPAN - 1)) as usize))
}

/// A block of a page directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    /// A hash of its type's name.
    pub kind: u32,
    pub size: u32,
    /// The segment it lies in, and where it starts there.
    pub segment: Segment,
    pub offset: usize,
}

/// A buffer in the graphics segment, as a record in the system segment
/// describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Buffer {
    /// Where the record's pointer lies in the system segment.
    pub at: usize,
    pub count: u32,
    pub element: u16,
    pub kind: u16,
    pub format: u32,
    /// Where the buffer starts in the graphics segment.
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub system: Vec<u8>,
    pub graphics: Vec<u8>,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// The pointer-shaped values of `bytes` at multiples of 8: where each
/// lies and where it would point.
fn pointers_in(bytes: &[u8]) -> impl Iterator<Item = (usize, Segment, usize)> + '_ {
    bytes.chunks_exact(8).enumerate().filter_map(|(i, word)| {
        let value = u64::from_le_bytes(word.try_into().ok()?);
        let (segment, target) = pointer(value)?;
        Some((i * 8, segment, target))
    })
}

impl Image {
    /// An image of the files `parts` in archive order, the first `system`
    /// of them its system segment.
    pub fn split(parts: &[Vec<u8>], system: usize) -> Image {
        let system = system.min(parts.len());
        Image {
            system: parts[..system].concat(),
            graphics: parts[system..].concat(),
        }
    }

    /// An image of the files `parts`, split where most pointers land
    /// inside their segment (the fewest system pages on a tie).
    pub fn assemble(parts: &[Vec<u8>]) -> Image {
        let best = (1..=parts.len().max(1))
            .map(|k| Image::split(parts, k))
            .map(|image| (image.pointers_inside(), image))
            .reduce(|best, next| {
                if next.0.0 * best.0.1 > best.0.0 * next.0.1 {
                    next
                } else {
                    best
                }
            });
        best.map_or_else(|| Image::split(parts, 0), |(_, image)| image)
    }

    /// Every pointer-shaped value of the system segment: where it lies,
    /// and where it would point.
    pub fn pointers(&self) -> impl Iterator<Item = (usize, Segment, usize)> + '_ {
        pointers_in(&self.system)
    }

    pub fn segment(&self, segment: Segment) -> &[u8] {
        match segment {
            Segment::System => &self.system,
            Segment::Graphics => &self.graphics,
        }
    }

    /// How many pointer-shaped values point inside their segment, and how
    /// many there are.
    pub fn pointers_inside(&self) -> (usize, usize) {
        let inside =
            |(_, segment, target): &(usize, Segment, usize)| *target < self.segment(*segment).len();
        let all: Vec<_> = self.pointers().collect();
        (all.iter().filter(|p| inside(p)).count(), all.len())
    }

    /// The version of the page directory the image starts with, if it
    /// does.
    pub fn directory_version(&self) -> Option<u32> {
        (self.system.get(0x10..0x14)? == DIRECTORY_MARK).then(|| u32_at(&self.system, 0x14))?
    }

    /// The blocks of the image's page directory, in table order (records
    /// whose pointer leads nowhere in the image are left out); `None`
    /// without a directory or with a table that does not lie in the image.
    pub fn blocks(&self) -> Option<Vec<Block>> {
        blocks_of(&self.system, self.graphics.len())
    }

    /// The buffer records of the system segment whose buffers lie in the
    /// graphics segment.
    pub fn buffers(&self) -> Vec<Buffer> {
        self.pointers()
            .filter_map(|(at, segment, offset)| {
                let before = at.checked_sub(16)?;
                let size = u32_at(&self.system, before + 4)?;
                let buffer = Buffer {
                    at,
                    count: u32_at(&self.system, before)?,
                    element: size as u16,
                    kind: (size >> 16) as u16,
                    format: u32_at(&self.system, before + 8)?,
                    offset,
                };
                let bytes = u64::from(buffer.count) * u64::from(buffer.element);
                let fits = bytes > 0 && offset as u64 + bytes <= self.graphics.len() as u64;
                let record =
                    segment == Segment::Graphics && u32_at(&self.system, before + 12)? == 0;
                (record && fits && buffer.element <= 256).then_some(buffer)
            })
            .collect()
    }
}

/// The blocks of the directory at the start of the system segment
/// `system`, the graphics segment being `graphics` bytes long.
fn blocks_of(system: &[u8], graphics: usize) -> Option<Vec<Block>> {
    if system.get(0x10..0x14)? != DIRECTORY_MARK {
        return None;
    }
    let (Segment::System, table) = pointer(u64_at(system, 0x38)?)? else {
        return None;
    };
    let count = usize::from(u16::from_le_bytes(system.get(0x4c..0x4e)?.try_into().ok()?));
    let records = system.get(table..table.checked_add(count * 16)?)?;
    let block = |r: &[u8]| {
        let (segment, offset) = pointer(u64_at(r, 8)?)?;
        let block = Block {
            kind: u32_at(r, 0)?,
            size: u32_at(r, 4)?,
            segment,
            offset,
        };
        let len = match segment {
            Segment::System => system.len(),
            Segment::Graphics => graphics,
        };
        (offset + block.size as usize <= len).then_some(block)
    };
    Some(records.chunks_exact(16).filter_map(block).collect())
}

/// The blocks of a directory that lie in its system segment `system`
/// (what a reader without the buffers can look into).
pub fn blocks_in(system: &[u8]) -> Option<Vec<Block>> {
    blocks_of(system, 0)
}

/// The items of the image that starts at item `at` of an archive's list:
/// a pointer page or page directory, and the binary items behind it.
pub fn group(items: &[Item], at: usize) -> Option<std::ops::Range<usize>> {
    let starts = |item: &Item| matches!(item.kind, Kind::Pages | Kind::Directory);
    if !starts(items.get(at)?) {
        return None;
    }
    let more = items[at + 1..]
        .iter()
        .take_while(|i| i.kind == Kind::Binary && i.packed)
        .count();
    Some(at..at + 1 + more)
}

/// Images whose files unpack to more are not loaded.
pub const MAX_IMAGE: u64 = 512 << 20;

/// How far the system segment of a page directory reaches: the end of
/// its block table, and once that is there, of its last block. `None`
/// for bytes that do not start with a directory.
fn directory_reach(system: &[u8]) -> Option<usize> {
    if system.get(0x10..0x14)? != DIRECTORY_MARK {
        return None;
    }
    let (Segment::System, table) = pointer(u64_at(system, 0x38)?)? else {
        return None;
    };
    let count = usize::from(u16::from_le_bytes(system.get(0x4c..0x4e)?.try_into().ok()?));
    let end = table + count * 16;
    let Some(records) = system.get(table..end) else {
        return Some(end);
    };
    let block_end = |r: &[u8]| match pointer(u64_at(r, 8)?)? {
        (Segment::System, offset) => Some(offset + u32_at(r, 4)? as usize),
        _ => None,
    };
    Some(
        records
            .chunks_exact(16)
            .filter_map(block_end)
            .fold(end, usize::max),
    )
}

/// How many pages the system and the graphics segment have, as the
/// image's page map says: the root's pointer at +8 leads to eight zero
/// bytes and the two counts. `None` if the map is not in `system` (too
/// short yet, or bytes that have none).
pub fn page_counts(system: &[u8]) -> Option<(usize, usize)> {
    let (Segment::System, map) = pointer(u64_at(system, 8)?)? else {
        return None;
    };
    let counts = system.get(map..map + 10)?;
    (counts[..8] == [0; 8] && counts[8] > 0)
        .then_some((usize::from(counts[8]), usize::from(counts[9])))
}

/// Where the page map of the image that starts with `system` lies.
fn page_map(system: &[u8]) -> Option<usize> {
    match pointer(u64_at(system, 8)?)? {
        (Segment::System, map) => Some(map),
        _ => None,
    }
}

/// The pages behind an item of an archive's list, one after the other.
struct Pages<'a> {
    bytes: &'a [u8],
    items: &'a [Item],
    next: usize,
    waiting: std::collections::VecDeque<Vec<u8>>,
    /// Bytes given out so far.
    taken: u64,
}

impl Pages<'_> {
    /// The next zlib stream, unpacked; `None` at the end of the packed
    /// items.
    fn stream(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if self.waiting.is_empty() {
            let Some(item) = self.items.get(self.next).filter(|i| i.packed) else {
                return Ok(None);
            };
            if self.taken + item.unpacked > MAX_IMAGE {
                return Err(Error::Unsupported(
                    "a memory image too large to load".into(),
                ));
            }
            self.waiting.extend(scan::streams(self.bytes, item)?);
            self.next += 1;
        }
        let stream = self.waiting.pop_front();
        self.taken += stream.as_ref().map_or(0, |s| s.len() as u64);
        Ok(stream)
    }

    /// The next page: one stream, or for a page of more than
    /// [`PAGE_SLICE`] bytes streams of that size and a shorter last one.
    fn page(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let Some(mut whole) = self.stream()? else {
            return Ok(None);
        };
        let mut last = whole.len();
        while last == PAGE_SLICE {
            let Some(more) = self.stream()? else {
                break;
            };
            last = more.len();
            whole.extend(more);
        }
        Ok(Some(whole))
    }

    /// Appends `count` pages to `segment`; `false` if there are fewer.
    fn extend(&mut self, segment: &mut Vec<u8>, count: usize) -> Result<bool, Error> {
        for _ in 0..count {
            let Some(more) = self.page()? else {
                return Ok(false);
            };
            segment.extend(more);
        }
        Ok(true)
    }
}

/// A page of a memory image larger than this is stored as streams of
/// this many bytes unpacked, the last one shorter.
pub const PAGE_SLICE: usize = 8 << 20;

/// The image at item `at` by its page map: a page is one zlib stream
/// (several of [`PAGE_SLICE`] bytes for a larger one), the system
/// segment's first, then the graphics segment's. `None` if there is no
/// map or the streams behind `at` are fewer than its pages.
fn load_by_map(
    bytes: &[u8],
    items: &[Item],
    at: usize,
    with_graphics: bool,
) -> Result<Option<Image>, Error> {
    let mut pages = Pages {
        bytes,
        items,
        next: at,
        waiting: std::collections::VecDeque::new(),
        taken: 0,
    };
    let Some(mut system) = pages.page()? else {
        return Ok(None);
    };
    let Some(map) = page_map(&system) else {
        return Ok(None);
    };
    // The map may lie in a later page of the system segment.
    let mut taken = 1;
    while map + 10 > system.len() && taken < 255 {
        if !pages.extend(&mut system, 1)? {
            return Ok(None);
        }
        taken += 1;
    }
    let counts = page_counts(&system).filter(|c| c.0 >= taken);
    let Some((system_pages, graphics_pages)) = counts else {
        return Ok(None);
    };
    let mut graphics = Vec::new();
    let whole = pages.extend(&mut system, system_pages - taken)?
        && (!with_graphics || pages.extend(&mut graphics, graphics_pages)?);
    Ok(whole.then_some(Image { system, graphics }))
}

/// The system segment alone of the image at item `at`, by its page map
/// (what a pass over an archive's structures needs; the buffers are not
/// unpacked). `None` if the map does not read.
pub fn load_system(bytes: &[u8], items: &[Item], at: usize) -> Result<Option<Vec<u8>>, Error> {
    if !items.get(at).is_some_and(|i| i.packed) {
        return Ok(None);
    }
    Ok(load_by_map(bytes, items, at, false)?.map(|image| image.system))
}

/// The image that starts at item `at` of the list `items` of the archive
/// whose bytes are `bytes`. Its page map says how many pages each
/// segment has ([`page_counts`]). Where that does not read: a page
/// directory says how far its system segment reaches, so the files
/// behind it are taken until it is whole and the binary files after
/// that are the graphics segment; without a directory the binary files
/// behind the first are split by where the pointers land
/// ([`Image::assemble`]).
pub fn load(bytes: &[u8], items: &[Item], at: usize) -> Result<Image, Error> {
    let not_first = || Error::Unsupported("not the first item of a memory image".into());
    let first = items
        .get(at)
        .filter(|i| matches!(i.kind, Kind::Pages | Kind::Directory));
    let first = first.ok_or_else(not_first)?;
    if first.packed
        && let Some(image) = load_by_map(bytes, items, at, true)?
    {
        return Ok(image);
    }
    let mut system = scan::read(bytes, first, usize::MAX)?;
    let mut next = at + 1;
    let directory = directory_reach(&system).is_some();
    while directory_reach(&system).is_some_and(|reach| reach > system.len()) {
        let Some(item) = items.get(next).filter(|i| i.packed) else {
            break;
        };
        if system.len() as u64 + item.unpacked > MAX_IMAGE {
            return Err(Error::Unsupported(
                "a memory image too large to load".into(),
            ));
        }
        system.extend(scan::read(bytes, item, usize::MAX)?);
        next += 1;
    }
    let behind = items[next..]
        .iter()
        .take_while(|i| i.kind == Kind::Binary && i.packed);
    let mut parts = vec![system];
    let mut size = parts[0].len() as u64;
    for item in behind {
        size += item.unpacked;
        if size > MAX_IMAGE {
            return Err(Error::Unsupported(
                "a memory image too large to load".into(),
            ));
        }
        parts.push(scan::read(bytes, item, usize::MAX)?);
    }
    Ok(if directory {
        Image::split(&parts, 1)
    } else {
        Image::assemble(&parts)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(bytes: &mut [u8], at: usize, value: u64) {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    /// Two system pages and a graphics page: a directory of two blocks,
    /// the second holding a buffer record.
    fn parts() -> Vec<Vec<u8>> {
        let mut first = vec![0u8; 0x100];
        put(&mut first, 8, SYSTEM_BASE + 0x60);
        first[0x10..0x14].copy_from_slice(DIRECTORY_MARK);
        first[0x14] = 122;
        put(&mut first, 0x38, SYSTEM_BASE + 0xc0);
        first[0x4c] = 2;
        // Block table at 0xc0: (hash, size, pointer).
        for (i, (kind, size, offset)) in [
            (0xAAAA_0001u64, 0x40u64, 0x60u64),
            (0xBBBB_0002, 0x30, 0x100),
        ]
        .iter()
        .enumerate()
        {
            put(&mut first, 0xc0 + 16 * i, kind | size << 32);
            put(&mut first, 0xc8 + 16 * i, SYSTEM_BASE + offset);
        }
        // The first block points at the second, in the next page.
        put(&mut first, 0x60, SYSTEM_BASE + 0x100);
        let mut second = vec![0u8; 0x30];
        // A buffer record: 6 elements of 4 bytes, kind 9, at graphics + 8.
        put(&mut second, 0x10, 6 | 4 << 32 | 9 << 48);
        put(&mut second, 0x18, 0x1601);
        put(&mut second, 0x20, GRAPHICS_BASE + 8);
        // A hash that looks like a pointer but is odd.
        put(&mut second, 0x28, SYSTEM_BASE + 0x1235);
        vec![first, second, vec![7u8; 0x20]]
    }

    #[test]
    fn pointers_have_a_base_and_an_alignment() {
        assert_eq!(pointer(0x5000_0040), Some((Segment::System, 0x40)));
        assert_eq!(pointer(0x6fff_fffc), Some((Segment::Graphics, 0x0fff_fffc)));
        assert_eq!(pointer(0x5000_0041), None);
        assert_eq!(pointer(0x4000_0040), None);
        assert_eq!(pointer(0x1_5000_0040), None);
    }

    #[test]
    fn an_image_is_split_where_its_pointers_fit() {
        let parts = parts();
        let image = Image::assemble(&parts);
        assert_eq!((image.system.len(), image.graphics.len()), (0x130, 0x20));
        assert_eq!(image.pointers_inside(), (6, 6));
        // With one system page the pointers into the second do not fit.
        let short = Image::split(&parts, 1);
        assert!(short.pointers_inside().0 < short.pointers_inside().1);

        assert_eq!(image.directory_version(), Some(122));
        let blocks = image.blocks().unwrap();
        assert_eq!(
            blocks,
            [
                Block {
                    kind: 0xAAAA_0001,
                    size: 0x40,
                    segment: Segment::System,
                    offset: 0x60
                },
                Block {
                    kind: 0xBBBB_0002,
                    size: 0x30,
                    segment: Segment::System,
                    offset: 0x100
                }
            ]
        );
        let buffers = image.buffers();
        assert_eq!(buffers.len(), 1);
        let b = buffers[0];
        assert_eq!(
            (b.at, b.count, b.element, b.kind, b.format, b.offset),
            (0x120, 6, 4, 9, 0x1601, 8)
        );

        // No directory: no blocks; an empty row of files: an empty image.
        let plain = Image::split(&parts[1..], 1);
        assert_eq!(plain.blocks(), None);
        assert_eq!(Image::assemble(&[]).system.len(), 0);
    }

    #[test]
    fn a_directory_says_how_far_its_system_segment_reaches() {
        let parts = parts();
        // The first page alone: its table is there, its second block ends
        // at 0x130.
        assert_eq!(directory_reach(&parts[0]), Some(0x130));
        assert_eq!(directory_reach(&parts[0][..0x90]), Some(0xe0));
        assert_eq!(directory_reach(&parts[1]), None);
        assert_eq!(directory_reach(&parts[0][..0x30]), None);
    }

    #[test]
    fn an_image_is_read_by_the_pages_its_map_counts() {
        use crate::synthetic::zlib_stored;
        // Two system pages (the map in the second), two graphics pages,
        // then another image's page. The first page is exactly one slice,
        // so the scan gave it and the page behind it as one item.
        let mut first = vec![0u8; scan::SLICE as usize];
        let map = first.len() + 0x20;
        put(&mut first, 8, SYSTEM_BASE + map as u64);
        let mut second = vec![0u8; 0x40];
        second[0x28] = 2;
        second[0x29] = 2;
        let pages = [first, second, vec![1u8; 0x30], vec![2u8; 0x50], vec![3u8; 0x10]];
        let mut bytes = vec![0u8; 16];
        let mut starts = Vec::new();
        for page in &pages {
            bytes.resize(bytes.len().next_multiple_of(16), 0);
            starts.push(bytes.len() as u64);
            bytes.extend(zlib_stored(page));
        }
        let end = bytes.len() as u64;
        let item = |n: usize, to: usize, count: u32, kind: Kind| Item {
            offset: starts[n],
            size: starts.get(to).copied().unwrap_or(end) - starts[n],
            unpacked: pages[n..to].iter().map(|p| p.len() as u64).sum(),
            count,
            kind,
            packed: true,
            head: [0; 8],
        };
        let items = [
            item(0, 2, 2, Kind::Pages),
            item(2, 3, 1, Kind::Binary),
            item(3, 4, 1, Kind::Binary),
            item(4, 5, 1, Kind::Binary),
        ];
        let image = load(&bytes, &items, 0).unwrap();
        assert_eq!(image.system.len(), scan::SLICE as usize + 0x40);
        assert_eq!(image.graphics.len(), 0x80);
        assert_eq!((image.graphics[0], image.graphics[0x30]), (1, 2));
        assert_eq!(page_counts(&image.system), Some((2, 2)));
        let system = load_system(&bytes, &items, 0).unwrap().unwrap();
        assert_eq!(system, image.system);
        // With a page missing the map is not followed.
        assert!(load_system(&bytes, &items[..1], 0).unwrap().is_some());
        assert!(load_by_map(&bytes, &items[..2], 0, true).unwrap().is_none());
    }

    #[test]
    fn a_page_of_more_than_a_slice_is_several_streams() {
        use crate::synthetic::zlib_stored;
        // One system page, one graphics page of a slice and 100 bytes.
        let mut first = vec![0u8; 0x40];
        put(&mut first, 8, SYSTEM_BASE + 0x20);
        first[0x28] = 1;
        first[0x29] = 1;
        let pages = [first, vec![5u8; PAGE_SLICE], vec![6u8; 100]];
        let mut bytes = vec![0u8; 16];
        let mut items = Vec::new();
        for (n, page) in pages.iter().enumerate() {
            bytes.resize(bytes.len().next_multiple_of(16), 0);
            let offset = bytes.len() as u64;
            bytes.extend(zlib_stored(page));
            items.push(Item {
                offset,
                size: bytes.len() as u64 - offset,
                unpacked: page.len() as u64,
                count: 1,
                kind: if n == 0 { Kind::Pages } else { Kind::Binary },
                packed: true,
                head: [0; 8],
            });
        }
        let image = load(&bytes, &items, 0).unwrap();
        assert_eq!(image.system.len(), 0x40);
        assert_eq!(image.graphics.len(), PAGE_SLICE + 100);
        assert_eq!(image.graphics[PAGE_SLICE], 6);
    }

    #[test]
    fn a_table_outside_the_image_gives_no_blocks() {
        let mut parts = parts();
        put(&mut parts[0], 0x38, SYSTEM_BASE + 0x4000);
        assert_eq!(Image::assemble(&parts).blocks(), None);
    }

    #[test]
    fn an_image_is_a_pointer_page_and_the_binary_items_behind_it() {
        let item = |kind: Kind, packed: bool| Item {
            offset: 0,
            size: 0,
            unpacked: 0,
            count: 0,
            kind,
            packed,
            head: [0; 8],
        };
        let items = [
            item(Kind::Xml, true),
            item(Kind::Pages, true),
            item(Kind::Binary, true),
            item(Kind::Binary, true),
            item(Kind::Directory, true),
            item(Kind::Unread, false),
        ];
        assert_eq!(group(&items, 0), None);
        assert_eq!(group(&items, 1), Some(1..4));
        assert_eq!(group(&items, 4), Some(4..5));
        assert_eq!(group(&items, 9), None);
    }
}

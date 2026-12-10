//! The windows the title lights at night from afar (its
//! `DistantWindowEmissives` programs): a map (`CMapData`) holds a struct
//! of three lists, one of them a window per record (28 bytes, 526,152 in
//! the levels' archive, in 65 maps): a corner (three floats) and its
//! width and its height as two vectors of three half floats, the window
//! lying back from the corner along both (`corner - s across - t up` for
//! s and t from 0 to 1), a `groupId` (the window's group, a record of another list: its
//! box, the building's key, a seed), and a byte (the title's
//! `windowemissives.textureAtlasGridSize` is 16: a cell of its atlas of
//! window looks, 0 to 255, is a reading). The window record's type is
//! found by its member `groupId` (the only one named among the public
//! names) and its shape; the lists by their element types. Kept in the
//! cache folder (`<archive>.windows`) after the first pass.
//!
//! The corner and the two edges are as the title's vertex program
//! (`VS_DistantWindowEmissives`, read in the evaluator's capture) builds
//! its quad and box: from the point back along each vector, about the
//! middle `corner - (across + up) / 2`. The maps agree: a row of a
//! facade's windows stands `|across|` apart, each window touching the
//! next (an earlier reading took the point for the middle and the
//! vectors for half extents, which drew each window twice its size about
//! its corner).
//!
//! Which windows are lit at what hour and in what colour the title
//! decides on the GPU from the group's seed and a palette not read here.

use std::path::Path;

use crate::Error;
use crate::scan::{Item, Kind};
use crate::schema::{self, Struct, kind};

/// A window: a corner, its width and its height as vectors (the window
/// lies back from the corner along both), its group and the byte read as
/// its look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub corner: [f32; 3],
    pub across: [f32; 3],
    pub up: [f32; 3],
    pub group: u16,
    pub look: u8,
}

impl Window {
    /// The window's middle: back from its corner by half of each edge.
    pub fn middle(&self) -> [f32; 3] {
        std::array::from_fn(|k| self.corner[k] - 0.5 * (self.across[k] + self.up[k]))
    }
}

/// Bytes of a window record in the maps, and in the cache file.
const RECORD: usize = 28;
const KEPT: usize = 40;
const MAGIC: &[u8; 8] = b"VGWINDO1";
const HEADER: usize = 32;

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// A half float (IEEE binary16) as a float.
fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f32::from(bits & 0x3ff);
    match exponent {
        0 => sign * fraction * 2f32.powi(-24),
        31 => sign * f32::INFINITY,
        e => sign * (1.0 + fraction / 1024.0) * 2f32.powi(e - 15),
    }
}

/// The window of the record at `at`.
fn window_at(system: &[u8], at: usize) -> Option<Window> {
    let corner = [f32_at(system, at)?, f32_at(system, at + 4)?, f32_at(system, at + 8)?];
    let halves: Vec<f32> = (0..6).map(|k| u16_at(system, at + 12 + 2 * k).map(half)).collect::<Option<_>>()?;
    let window = Window { corner, across: [halves[0], halves[1], halves[2]], up: [halves[3], halves[4], halves[5]], group: u16_at(system, at + 24)?, look: *system.get(at + 26)? };
    let finite = window.corner.iter().chain(&window.across).chain(&window.up).all(|v| v.is_finite() && v.abs() < 1e5);
    finite.then_some(window)
}

/// The window record's type: 28 bytes with a `groupId` at +24.
fn is_window(s: &Struct) -> bool {
    s.size as usize == RECORD && s.offset("groupId", kind::U16) == Some(24)
}

/// The windows of the directory at the start of `system`.
pub fn of_directory(system: &[u8]) -> Vec<Window> {
    let Some(structs) = schema::structs_in(system) else {
        return Vec::new();
    };
    let Some(window) = structs.iter().find(|s| is_window(s)) else {
        return Vec::new();
    };
    // The struct whose list holds windows, and the struct (a map) that
    // holds one of those.
    let Some((lists, list_at)) = structs.iter().find_map(|s| s.lists().find(|(_, _, e)| *e == schema::Element::Struct(window.name)).map(|(_, at, _)| (s, at))) else {
        return Vec::new();
    };
    let holders = structs.iter().filter_map(|s| s.members.iter().find(|m| m.kind == kind::STRUCT && m.of == lists.name).map(|m| (s, m.offset as usize)));
    let blocks = crate::image::blocks_in(system).unwrap_or_default();
    let mut out = Vec::new();
    for (holder, inside) in holders {
        let size = holder.size as usize;
        let starts = blocks.iter().filter(|b| size > 0 && b.kind == holder.name && b.segment == crate::image::Segment::System).flat_map(|b| (0..b.size as usize / size).map(move |i| b.offset + i * size));
        for at in starts {
            let Some((_, start, count)) = schema::list_at(system, at + inside + list_at) else {
                continue;
            };
            out.extend((0..count).filter_map(|i| window_at(system, start + i * RECORD)));
        }
    }
    out
}

/// The windows of every directory of an archive.
pub fn scan(bytes: &[u8], items: &[Item]) -> Vec<Window> {
    let mut out = Vec::new();
    for (n, item) in items.iter().enumerate() {
        if item.kind != Kind::Directory {
            continue;
        }
        if let Ok(Some(system)) = crate::image::load_system(bytes, items, n) {
            out.extend(of_directory(&system));
        }
    }
    out
}

fn to_bytes(stamp: (u64, u64), windows: &[Window]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    for word in [stamp.0, stamp.1, windows.len() as u64] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for w in windows {
        for v in w.corner.iter().chain(&w.across).chain(&w.up) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&w.group.to_le_bytes());
        out.extend_from_slice(&[w.look, 0]);
    }
    out
}

fn from_bytes(bytes: &[u8], stamp: (u64, u64)) -> Option<Vec<Window>> {
    let word = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    if bytes.get(..8)? != MAGIC || (word(8)?, word(16)?) != stamp {
        return None;
    }
    let count = usize::try_from(word(24)?).ok()?;
    let records = bytes.get(HEADER..HEADER + count * KEPT)?;
    records
        .chunks_exact(KEPT)
        .map(|r| {
            let float = |k: usize| f32_at(r, 4 * k);
            Some(Window {
                corner: [float(0)?, float(1)?, float(2)?],
                across: [float(3)?, float(4)?, float(5)?],
                up: [float(6)?, float(7)?, float(8)?],
                group: u16_at(r, 36)?,
                look: r[38],
            })
        })
        .collect()
}

/// The windows of the archive at `archive` (its bytes and scanned
/// items): from the cache folder where a pass kept them for the file as
/// it is, else by a pass, then kept.
pub fn kept(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item]) -> Result<Vec<Window>, Error> {
    let path = crate::cachekey::archive_file(cache, archive, "windows");
    let stamp = crate::cachekey::stamp(archive)?;
    if let Some(found) = std::fs::read(&path).ok().and_then(|b| from_bytes(&b, stamp)) {
        return Ok(found);
    }
    let found = scan(bytes, items);
    crate::ensure_outside_repo(&path).map_err(|e| Error::Unsupported(e.to_string()))?;
    std::fs::write(&path, to_bytes(stamp, &found))?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{hash, synthetic_directory_of};

    #[test]
    fn half_floats_read_as_ieee() {
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0xb9c5), -(1.0 + 453.0 / 1024.0) * 0.5);
        assert_eq!(half(0x0000), 0.0);
    }

    #[test]
    fn a_map_lists_its_windows_by_their_type() {
        // A map holds the lists' struct at +0x10; its list of windows (the
        // second, at +0x10 of it) refers to block 2: two windows.
        let mut map = vec![0u8; 0x20];
        map.extend(2u32.to_le_bytes());
        map.extend(2u32.to_le_bytes());
        map.extend(2u64.to_le_bytes());
        map.resize(0x40, 0);
        let window = |x: f32, group: u16| {
            let mut out: Vec<u8> = [x, 2.0, 3.0].iter().flat_map(|v| v.to_le_bytes()).collect();
            for h in [0u16, 0xb9c5, 0, 0, 0, 0x3951] {
                out.extend(h.to_le_bytes());
            }
            out.extend(group.to_le_bytes());
            out.extend([171, 0]);
            out
        };
        let structs = vec![
            (hash("Map"), 0x40, vec![(0x1234, 0x10, kind::STRUCT, 0, hash("Lists"))]),
            (hash("Lists"), 0x30, vec![(0x100, 0, kind::STRUCT, 0, hash("Window")), (0x2222, 0x10, kind::LIST, 0, 0)]),
            (hash("Window"), 28, vec![(hash("groupId"), 24, kind::U16, 0, 0)]),
        ];
        let directory = synthetic_directory_of(&structs, &[(hash("Map"), map), (hash("Window"), [window(1.0, 7), window(-4.0, 8)].concat())]);
        let windows = of_directory(&directory);
        assert_eq!(windows.len(), 2);
        assert_eq!((windows[0].corner, windows[0].group, windows[0].look), ([1.0, 2.0, 3.0], 7, 171));
        assert!((windows[0].across[1] + 0.7212).abs() < 1e-3 && (windows[0].up[2] - 0.6646).abs() < 1e-3);
        assert_eq!(windows[1].group, 8);
    }

    #[test]
    fn kept_windows_read_back_for_the_same_file_only() {
        let w = Window { corner: [1.0, 2.0, 3.0], across: [0.5, 0.0, 0.0], up: [0.0, 0.0, 0.6], group: 9, look: 200 };
        let bytes = to_bytes((1, 2), &[w, w]);
        assert_eq!(from_bytes(&bytes, (1, 2)), Some(vec![w, w]));
        assert_eq!(from_bytes(&bytes, (1, 3)), None);
    }

    #[test]
    fn a_window_lies_back_from_its_corner_along_both_edges() {
        let w = Window { corner: [10.0, 0.0, 6.0], across: [-1.2, 0.0, 0.0], up: [0.0, 0.0, 1.0], group: 0, look: 0 };
        let middle = w.middle();
        assert!((middle[0] - 10.6).abs() < 1e-5 && middle[1] == 0.0 && middle[2] == 5.5);
    }
}

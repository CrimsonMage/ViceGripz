//! Edits to placements, kept beside the dump and never in it.
//!
//! A **patch file** is text, one per archive, named after it
//! (`<archive name>.patch`) in a folder the user picks:
//!
//! ```text
//! vicegripz patch 1
//! archive levels.rpf size 123456789 header 0123456789abcdef
//! entity 4711 12 position 10.5 -3 0.25
//! entity 4711 12 rotation 0 0 0.7071068 0.7071068
//! entity 4711 13 scale 1 1
//! entity 4712 0 delete
//! ```
//!
//! The second line says which archive is meant: its size and a hash
//! (FNV-1a, 64 bits) of its first 64 bytes, the plain header. An
//! `entity` line names a placement by the payload its map starts at and
//! its number in the map's list of entities, then one field and its new
//! value: `position` (x y z), `rotation` (the turn as stored: x y z w),
//! `scale` (across, up) or `delete`. Lines that start with `#` are
//! notes. A later line for the same field replaces an earlier one.
//!
//! **Deleting** has no rule of its own in the format that this reader
//! could establish: no flag is known to hide an entity. A deleted
//! placement is not drawn here; written back, it is given a scale of
//! nothing, which no shipped map contains, so what the title makes of it
//! is not known.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::world::{Archive, Placement, World};

/// What changes of one placement.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edit {
    pub position: Option<[f32; 3]>,
    pub rotation: Option<[f32; 4]>,
    pub scale: Option<[f32; 2]>,
    pub deleted: bool,
}

impl Edit {
    pub fn is_empty(&self) -> bool {
        *self == Edit::default()
    }

    /// The placement as edited; a deleted one has no scale.
    pub fn applied(&self, p: &Placement) -> Placement {
        Placement {
            position: self.position.unwrap_or(p.position),
            rotation: self.rotation.unwrap_or(p.rotation),
            scale: if self.deleted {
                [0.0, 0.0]
            } else {
                self.scale.unwrap_or(p.scale)
            },
            ..*p
        }
    }
}

/// The edits to one archive's placements.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Patch {
    /// The archive's file name, its size and the hash of its header.
    pub archive: String,
    pub size: u64,
    pub header: u64,
    /// By (the payload the map starts at, the entity's number).
    pub edits: BTreeMap<(u32, u32), Edit>,
}

/// FNV-1a, 64 bits.
pub fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

const FIRST_LINE: &str = "vicegripz patch 1";
/// The same format under the first line an older viewer wrote: read, and
/// written back under [`FIRST_LINE`].
const OLD_FIRST_LINE: &str = "victory-view patch 1";

fn floats<const N: usize>(words: &[&str]) -> Option<[f32; N]> {
    let values: Vec<f32> = words.iter().filter_map(|w| w.parse().ok()).collect();
    (words.len() == N && values.iter().all(|v| v.is_finite()))
        .then(|| values.try_into().ok())
        .flatten()
}

impl Patch {
    /// A patch without edits for the archive whose bytes are `bytes`.
    pub fn of(path: &Path, bytes: &[u8]) -> Patch {
        Patch {
            archive: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            size: bytes.len() as u64,
            header: hash(&bytes[..bytes.len().min(64)]),
            edits: BTreeMap::new(),
        }
    }

    /// Whether the patch is meant for the archive whose bytes are `bytes`.
    pub fn is_for(&self, bytes: &[u8]) -> bool {
        self.size == bytes.len() as u64 && self.header == hash(&bytes[..bytes.len().min(64)])
    }

    /// The edit of a placement, made if it is not there.
    pub fn edit(&mut self, item: u32, ordinal: u32) -> &mut Edit {
        self.edits.entry((item, ordinal)).or_default()
    }

    /// Reads a patch file's text; the error names the line.
    pub fn parse(text: &str) -> Result<Patch, String> {
        let mut lines = text.lines().enumerate().filter(|(_, l)| {
            let l = l.trim();
            !l.is_empty() && !l.starts_with('#')
        });
        let bad = |n: usize, why: &str| format!("line {}: {why}", n + 1);
        match lines.next() {
            Some((_, first)) if [FIRST_LINE, OLD_FIRST_LINE].contains(&first.trim()) => {}
            _ => return Err(format!("not a patch file: it does not start with {FIRST_LINE:?}")),
        }
        let (n, second) = lines.next().ok_or("no archive line")?;
        let words: Vec<&str> = second.split_whitespace().collect();
        let ["archive", name, "size", size, "header", header] = words[..] else {
            return Err(bad(n, "expected: archive <name> size <bytes> header <hash>"));
        };
        let mut patch = Patch {
            archive: name.to_owned(),
            size: size.parse().map_err(|_| bad(n, "the size is not a number"))?,
            header: u64::from_str_radix(header, 16).map_err(|_| bad(n, "the hash is not hex"))?,
            edits: BTreeMap::new(),
        };
        for (n, line) in lines {
            let words: Vec<&str> = line.split_whitespace().collect();
            let ["entity", item, ordinal, field, values @ ..] = &words[..] else {
                return Err(bad(n, "expected: entity <payload> <number> <field> <values>"));
            };
            let number = |w: &str| w.parse::<u32>().map_err(|_| bad(n, "not a number"));
            let edit = patch.edit(number(item)?, number(ordinal)?);
            let wrong = || bad(n, "wrong values for the field");
            match *field {
                "position" => edit.position = Some(floats(values).ok_or_else(wrong)?),
                "rotation" => edit.rotation = Some(floats(values).ok_or_else(wrong)?),
                "scale" => edit.scale = Some(floats(values).ok_or_else(wrong)?),
                "delete" if values.is_empty() => edit.deleted = true,
                _ => return Err(bad(n, "no such field")),
            }
        }
        Ok(patch)
    }

    /// The patch as a file's text.
    pub fn text(&self) -> String {
        let mut out = format!(
            "{FIRST_LINE}\narchive {} size {} header {:016x}\n",
            self.archive, self.size, self.header
        );
        let join = |v: &[f32]| v.iter().map(f32::to_string).collect::<Vec<_>>().join(" ");
        for (&(item, ordinal), edit) in &self.edits {
            let mut line = |field: &str, values: &[f32]| {
                let _ = writeln!(out, "entity {item} {ordinal} {field} {}", join(values));
            };
            if let Some(v) = edit.position {
                line("position", &v);
            }
            if let Some(v) = edit.rotation {
                line("rotation", &v);
            }
            if let Some(v) = edit.scale {
                line("scale", &v);
            }
            if edit.deleted {
                let _ = writeln!(out, "entity {item} {ordinal} delete");
            }
        }
        out
    }

    /// Where the patch of the archive `archive` is kept under `dir`.
    pub fn path(dir: &Path, archive: &Path) -> PathBuf {
        let name = archive.file_name().unwrap_or_default().to_string_lossy();
        dir.join(format!("{name}.patch"))
    }

    /// Writes the patch into `dir`; one without edits removes its file.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let path = dir.join(format!("{}.patch", self.archive));
        if self.edits.values().all(Edit::is_empty) {
            return match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        std::fs::create_dir_all(dir)?;
        std::fs::write(path, self.text())
    }
}

/// The patches kept under `dir` for `archives`, in their order (one
/// without edits where there is no file); a file that does not read or
/// is of another archive is an error.
pub fn load(dir: &Path, archives: &[Archive]) -> Result<Vec<Patch>, String> {
    archives
        .iter()
        .map(|archive| {
            let empty = Patch::of(&archive.path, archive.file.bytes());
            let path = Patch::path(dir, &archive.path);
            let Ok(text) = std::fs::read_to_string(&path) else {
                return Ok(empty);
            };
            let patch = Patch::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            if !patch.is_for(archive.file.bytes()) {
                return Err(format!("{}: made for another file than this archive", path.display()));
            }
            Ok(patch)
        })
        .collect()
}

/// The world with `patches` (one per archive, in the world's order)
/// applied to its placements; how many edits found their placement and
/// how many did not.
pub fn apply(world: World, patches: &[Patch]) -> (World, usize, usize) {
    let props = world.props;
    let water = world.water;
    let mut index = world.index;
    let mut found = 0;
    // An interior's entity stands in every copy of the interior: its
    // record is not the map's, and no edit names it.
    for p in index.placements.iter_mut().filter(|p| p.inside == 0) {
        let edit = patches
            .get(usize::from(p.archive))
            .and_then(|patch| patch.edits.get(&(p.item, p.ordinal)));
        if let Some(edit) = edit {
            *p = edit.applied(p);
            found += 1;
        }
    }
    let all: usize = patches.iter().map(|p| p.edits.len()).sum();
    let mut patched = World::new(index);
    patched.props = props;
    patched.water = water;
    (patched, found, all - found)
}

/// A map's system segment with the edits of `patch` for the map at
/// payload `item` written into its entity records; the number written.
/// `None` if the segment is no map.
pub fn edited(system: &[u8], patch: &Patch, item: u32) -> Option<(Vec<u8>, usize)> {
    let layout = crate::world::Layout::of(system)?;
    let mut out = system.to_vec();
    let written = edit_records(&mut out, &layout, patch, item);
    Some((out, written))
}

/// Applies placement edits to the specified record layout in a decoded resource.
pub fn edit_records(system: &mut [u8], layout: &crate::world::Layout, patch: &Patch, item: u32) -> usize {
    let mut written = 0;
    let mut put = |at: usize, values: &[f32]| {
        for (i, v) in values.iter().enumerate() {
            if let Some(to) = system.get_mut(at + 4 * i..at + 4 * i + 4) {
                to.copy_from_slice(&v.to_le_bytes());
            }
        }
    };
    for (&(_, ordinal), edit) in patch.edits.range((item, 0)..=(item, u32::MAX)) {
        let Some(record) = layout.record(ordinal as usize) else {
            continue;
        };
        written += 1;
        if let Some(v) = edit.position {
            put(record + layout.position, &v);
        }
        if let Some(v) = edit.rotation {
            put(record + layout.rotation, &v);
        }
        let scale = if edit.deleted { Some([0.0, 0.0]) } else { edit.scale };
        if let (Some(v), Some(xy), Some(z)) = (scale, layout.scale_xy, layout.scale_z) {
            put(record + xy, &v[..1]);
            put(record + z, &v[1..]);
        }
    }
    written
}

/// Bytes to lay over an archive: what a reader sees in place of the
/// file's own at those offsets. The file itself is never written.
///
/// As a file: `VVOVERLAY1`, then little-endian the archive's size (u64),
/// the hash of its header (u64), the number of pieces (u64), and per
/// piece its offset (u64), its length (u64) and its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Overlay {
    pub size: u64,
    pub header: u64,
    pub pieces: Vec<(u64, Vec<u8>)>,
}

const OVERLAY_MAGIC: &[u8; 10] = b"VVOVERLAY1";

impl Overlay {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = OVERLAY_MAGIC.to_vec();
        for word in [self.size, self.header, self.pieces.len() as u64] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        for (offset, bytes) in &self.pieces {
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Overlay> {
        let mut rest = bytes.strip_prefix(OVERLAY_MAGIC)?;
        let mut take = |len: usize| {
            let (head, tail) = rest.split_at_checked(len)?;
            rest = tail;
            Some(head)
        };
        let mut words = [0u64; 3];
        for word in &mut words {
            *word = u64::from_le_bytes(take(8)?.try_into().ok()?);
        }
        let mut pieces = Vec::new();
        for _ in 0..words[2] {
            let offset = u64::from_le_bytes(take(8)?.try_into().ok()?);
            let len = u64::from_le_bytes(take(8)?.try_into().ok()?);
            pieces.push((offset, take(usize::try_from(len).ok()?)?.to_vec()));
        }
        take(1).is_none().then_some(Overlay {
            size: words[0],
            header: words[1],
            pieces,
        })
    }

    /// Lays the pieces over `bytes` (a private copy of the archive);
    /// `false` if it is not the archive the overlay was made for or a
    /// piece lies outside it.
    pub fn lay_over(&self, bytes: &mut [u8]) -> bool {
        if self.size != bytes.len() as u64 || self.header != hash(&bytes[..bytes.len().min(64)]) {
            return false;
        }
        for (offset, piece) in &self.pieces {
            let Some(to) = usize::try_from(*offset)
                .ok()
                .and_then(|at| bytes.get_mut(at..at + piece.len()))
            else {
                return false;
            };
            to.copy_from_slice(piece);
        }
        true
    }
}

/// Why a map's edits cannot be written in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The payload is no map, or its pages are not all there.
    NoMap,
    /// A page packed again is longer than the stream it replaces and the
    /// padding behind it, by this many bytes.
    TooLong(usize),
}

/// What writing a map's edits in place gave.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Repacked {
    /// The pieces to lay over the archive: each a page packed again and
    /// filled up with zeros to where the next stream starts.
    pub pieces: Vec<(u64, Vec<u8>)>,
    /// Entities written, pages packed again.
    pub entities: usize,
    pub pages: usize,
    /// Whether every page that changed, packed as it was, gives the
    /// file's own stream again byte for byte: the packer is the file's.
    pub same_packer: bool,
    /// Bytes to spare in the tightest page (the padding left).
    pub spare: usize,
    /// Pages that fit only packed by the slower packer.
    pub harder: usize,
}

/// A zlib stream made longer without changing what it unpacks to: empty
/// stored blocks (five bytes each) are put in behind its two-byte
/// header until it is longer than `least` bytes.
pub fn lengthened(mut stream: Vec<u8>, least: usize) -> Vec<u8> {
    const EMPTY_BLOCK: [u8; 5] = [0, 0, 0, 0xff, 0xff];
    while stream.len() <= least && stream.len() >= 2 {
        stream.splice(2..2, EMPTY_BLOCK);
    }
    stream
}

/// Packs the pages of the map at payload `at` again with `patch`'s
/// edits. A page is one zlib stream; the stream behind it starts at the
/// next multiple of 16, and what lies between is zeros: a page packed
/// again must fit the old stream and that padding, since nothing in the
/// archive can move without its table of contents; a stream that comes
/// out shorter is made longer again ([`lengthened`]). `pack` turns a page's
/// bytes into a zlib stream as the archive's own packer does; `harder`
/// is tried where that stream is too long (a slower packer that gives a
/// shorter one).
pub fn repack(
    bytes: &[u8],
    items: &[crate::scan::Item],
    at: usize,
    patch: &Patch,
    pack: &dyn Fn(&[u8]) -> Vec<u8>,
    harder: &dyn Fn(&[u8]) -> Vec<u8>,
) -> Result<Repacked, Refused> {
    let system = crate::image::load_system(bytes, items, at)
        .ok()
        .flatten()
        .ok_or(Refused::NoMap)?;
    let (changed, entities) = edited(&system, patch, at as u32).ok_or(Refused::NoMap)?;
    let mut out = Repacked {
        entities,
        same_packer: true,
        spare: usize::MAX,
        ..Repacked::default()
    };
    // The system segment's pages are the streams from the item on.
    let mut start = 0;
    for item in &items[at..] {
        if start >= system.len() {
            break;
        }
        let spans = crate::scan::spans(bytes, item).map_err(|_| Refused::NoMap)?;
        for (offset, packed, plain) in spans {
            let end = (start + plain.len()).min(system.len());
            if start >= end {
                break;
            }
            if changed[start..end] != system[start..end] {
                let room = (offset as usize + packed).next_multiple_of(16) - offset as usize;
                let original = &bytes[offset as usize..offset as usize + packed];
                out.same_packer &= pack(&system[start..end]) == original;
                let mut piece = pack(&changed[start..end]);
                if piece.len() > room {
                    piece = harder(&changed[start..end]);
                    out.harder += 1;
                }
                if piece.len() > room {
                    return Err(Refused::TooLong(piece.len() - room));
                }
                // A reader without the table of contents finds the next
                // stream at the next multiple of 16 behind this one: the
                // new stream must end in the same 16 bytes as the old.
                piece = lengthened(piece, room.saturating_sub(16));
                if piece.len() > room {
                    return Err(Refused::TooLong(piece.len() - room));
                }
                out.spare = out.spare.min(room - piece.len());
                piece.resize(room, 0);
                out.pieces.push((offset, piece));
                out.pages += 1;
            }
            start = end;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_is_written_and_read_back_the_same() {
        let mut patch = Patch::of(Path::new("/somewhere/world.rpf"), &[7u8; 100]);
        patch.edit(40, 2).position = Some([1.5, -2.0, 0.25]);
        patch.edit(40, 2).rotation = Some([0.0, 0.0, 1.0, 0.0]);
        patch.edit(41, 0).deleted = true;
        patch.edit(41, 1).scale = Some([2.0, 0.5]);
        let text = patch.text();
        assert!(text.starts_with("vicegripz patch 1\narchive world.rpf size 100 header "));
        assert!(text.contains("\nentity 40 2 position 1.5 -2 0.25\n"));
        assert!(text.contains("\nentity 41 0 delete\n"));
        assert_eq!(Patch::parse(&text).unwrap(), patch);
        // A patch written by the viewer this one was split from reads the same.
        let old = text.replacen(FIRST_LINE, OLD_FIRST_LINE, 1);
        assert_eq!(Patch::parse(&old).unwrap(), patch);
        assert!(patch.is_for(&[7u8; 100]) && !patch.is_for(&[7u8; 101]) && !patch.is_for(&[8u8; 100]));
        // Notes and empty lines are passed over; a later line replaces.
        let more = format!("# a note\n\n{text}entity 41 1 scale 3 3\n");
        assert_eq!(Patch::parse(&more).unwrap().edits[&(41, 1)].scale, Some([3.0, 3.0]));
        // What does not read says where.
        for (wrong, line) in [
            ("entity 1 2 position 1 2\n", "line 3"),
            ("entity 1 2 colour 1\n", "line 3"),
            ("entity x 2 delete\n", "line 3"),
            ("entity 1 2 position 1 2 nan\n", "line 3"),
        ] {
            let text = format!("{}{wrong}", Patch::of(Path::new("a"), &[]).text());
            assert!(Patch::parse(&text).unwrap_err().contains(line), "{wrong}");
        }
        assert!(Patch::parse("something else").is_err());
    }

    #[test]
    fn an_edit_changes_what_it_names_and_a_deleted_placement_has_no_scale() {
        let p = Placement {
            position: [1.0, 2.0, 3.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            model: 5,
            flags: 0,
            distance: -1.0,
            level: 0,
            item: 40,
            ordinal: 2,
            children: 0,
            child_distance: 0.0,
            parent: -1,
            archive: 0,
            inside: 0,
            marks: 0,
            tint: 0,
            set: 0,
            room: 0,
        };
        let moved = Edit {
            position: Some([9.0, 2.0, 3.0]),
            ..Edit::default()
        };
        assert_eq!(moved.applied(&p).position, [9.0, 2.0, 3.0]);
        assert_eq!(moved.applied(&p).rotation, p.rotation);
        let gone = Edit {
            deleted: true,
            ..moved
        };
        assert_eq!(gone.applied(&p).scale, [0.0, 0.0]);
        assert!(Edit::default().is_empty() && !gone.is_empty());

        // Applied to a world: the placement is found by archive, map and
        // number; an edit of a placement that is not there is counted.
        let index = crate::world::Index {
            placements: vec![p, Placement { ordinal: 3, ..p }],
            ..Default::default()
        };
        let mut patch = Patch::default();
        *patch.edit(40, 3) = moved;
        *patch.edit(99, 0) = gone;
        let (world, found, lost) = apply(World::new(index), &[patch]);
        assert_eq!((found, lost), (1, 1));
        assert_eq!(world.index.placements[1].position, [9.0, 2.0, 3.0]);
        assert_eq!(world.within([9.0, 2.0], 0.5), [1]);

        // An overlay is kept as a file and lies over the archive it is
        // for.
        let overlay = Overlay {
            size: 8,
            header: hash(&[0u8; 8]),
            pieces: vec![(2, vec![9, 9]), (6, vec![7])],
        };
        assert_eq!(Overlay::from_bytes(&overlay.to_bytes()), Some(overlay.clone()));
        assert_eq!(Overlay::from_bytes(&overlay.to_bytes()[..30]), None);
        let mut copy = [0u8; 8];
        assert!(overlay.lay_over(&mut copy));
        assert_eq!(copy, [0, 0, 9, 9, 0, 0, 7, 0]);
        assert!(!overlay.lay_over(&mut [0u8; 9]));

        // Kept in a folder; a patch without edits leaves no file.
        let dir = tempfile::tempdir().unwrap();
        let mut kept = Patch::of(Path::new("w.rpf"), &[1, 2, 3]);
        kept.edit(1, 1).deleted = true;
        kept.save(dir.path()).unwrap();
        let path = Patch::path(dir.path(), Path::new("/x/w.rpf"));
        assert_eq!(Patch::parse(&std::fs::read_to_string(&path).unwrap()).unwrap(), kept);
        kept.edits.clear();
        kept.save(dir.path()).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_maps_page_is_packed_again_in_the_room_of_its_stream() {
        use crate::synthetic::zlib_stored;
        let (bytes, items) = crate::world::synthetic::archive();
        let system = crate::image::load_system(&bytes, &items, 0).unwrap().unwrap();
        let before = crate::world::placements(&system).unwrap();
        let mut patch = Patch::of(Path::new("w.rpf"), &bytes);
        patch.edit(0, 1).position = Some([7.0, 8.0, 9.0]);
        patch.edit(0, 2).deleted = true;
        patch.edit(0, 77).deleted = true;
        let (changed, written) = edited(&system, &patch, 0).unwrap();
        assert_eq!(written, 2);
        let after = crate::world::placements(&changed).unwrap();
        assert_eq!(after.placements[0], before.placements[0]);
        assert_eq!(after.placements[1].position, [7.0, 8.0, 9.0]);
        assert_eq!(after.placements[2].scale, [0.0, 0.0]);
        // Only the fields edited differ: 12 bytes and 8.
        let differing = system.iter().zip(&changed).filter(|(a, b)| a != b).count();
        assert!(differing <= 20, "{differing}");

        // Packed with the packer the archive was made with, the page
        // fits its stream; laid over a copy, the map reads back edited
        // and nothing else of the archive differs.
        let stored = |page: &[u8]| zlib_stored(page);
        let packed = repack(&bytes, &items, 0, &patch, &stored, &stored).unwrap();
        assert_eq!((packed.entities, packed.pages, packed.same_packer), (2, 1, true));
        assert_eq!(packed.harder, 0);
        let overlay = Overlay {
            size: bytes.len() as u64,
            header: hash(&bytes[..64]),
            pieces: packed.pieces,
        };
        let mut copy = bytes.clone();
        assert!(overlay.lay_over(&mut copy));
        let read = crate::image::load_system(&copy, &items, 0).unwrap().unwrap();
        assert_eq!(read, changed);
        let (from, piece) = &overlay.pieces[0];
        let untouched = |i: usize| i < *from as usize || i >= *from as usize + piece.len();
        assert!((0..bytes.len()).filter(|&i| untouched(i)).all(|i| bytes[i] == copy[i]));
        // A packer whose streams are longer does not fit.
        let longer = |page: &[u8]| {
            let mut out = zlib_stored(page);
            out.extend_from_slice(&[0; 32]);
            out
        };
        let refused = repack(&bytes, &items, 0, &patch, &longer, &longer);
        assert!(matches!(refused, Err(Refused::TooLong(n)) if n >= 17));
        // Where the usual packer's stream is too long the slower one's
        // is taken.
        let rescued = repack(&bytes, &items, 0, &patch, &longer, &stored).unwrap();
        assert_eq!((rescued.harder, rescued.same_packer), (1, false));
        // A much shorter stream is made as long as the old one's 16
        // bytes ask, and unpacks to the same.
        let long = lengthened(zlib_stored(b"abc"), 40);
        assert!((41..=45).contains(&long.len()));
        let item = crate::scan::Item {
            offset: 0,
            size: long.len() as u64,
            unpacked: 3,
            count: 1,
            kind: crate::scan::Kind::Binary,
            packed: true,
            head: [0; 8],
        };
        assert_eq!(crate::scan::read(&long, &item, usize::MAX).unwrap(), b"abc");
        // A payload that is no map.
        assert_eq!(repack(&bytes, &items, 1, &patch, &longer, &longer).unwrap_err(), Refused::NoMap);
    }
}

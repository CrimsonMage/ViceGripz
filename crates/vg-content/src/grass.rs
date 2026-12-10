//! The grass the maps place. A map's `rage__fwGrassInstanceListDef`
//! records (416 bytes each) state an archetype (`archetypeName`, a
//! `veg_*` model of a `grass_batch*` material), a box, a range of scales,
//! a pair of fade distances, and an array of instances of 16 bytes each
//! that lies in a block of the image's graphics segment (the evaluator's
//! feed 42, read from the type data and measured against a captured
//! frame: its grass cull runs one thread per stored instance, and its
//! last batch's buffer is a list's array as stored). The title scatters
//! nothing at run time: every blade cluster is stored, 222.6 million of
//! them in 208,144 lists of the world archive.
//!
//! An instance ([`Instance`]): its position as three 16-bit steps across
//! the list's box, the ground's normal as two bytes, a tint colour, a
//! scale between the list's two, and a turn's number.
//!
//! [`build`] makes one pass over an archive's directories, reading only
//! their system segments, and keeps the lists beside the scan's index;
//! the instances stay in the archive and are read with their map's image
//! when a region asks for them ([`Store::instances`]).
//!
//! The list's members past the entity's are not named by any name we
//! know: they are looked up by the hashes of their names as the type data
//! states them.

use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::Error;
use crate::image::{self, Image, Segment};
use crate::scan::{Item, Kind};
use crate::schema::{self, Struct, kind};

/// The type of a list.
pub const LIST_TYPE: &str = "rage__fwGrassInstanceListDef";
/// The list's box: the low corner, then the high one 16 bytes on.
const BOX_MEMBER: u32 = 0x6ece_ba6e;
/// The list's scales, smallest and largest (three floats; the third 0).
const SCALE_MEMBER: u32 = 0xa066_4ee6;
/// Where the list's grass starts and ends fading, in metres from the eye.
const FADE_START_MEMBER: u32 = 0x8419_a4aa;
const FADE_END_MEMBER: u32 = 0xc015_6d12;
/// The list's instances: an array whose reference names a block of the
/// image counted from 1, its count a 16-bit word 8 bytes on.
const INSTANCES_MEMBER: u32 = 0x1c08_0bb9;

/// Bytes an instance takes.
pub const INSTANCE: usize = 16;
/// The turns an instance's turn number picks among.
const TURNS: u8 = 72;
/// The fade's width past an instance's own end, in metres (the title's
/// view record +880, measured: 10).
pub const FADE_WIDTH: f32 = 10.0;

const MAGIC: &[u8; 8] = b"VVGRASS1";
const HEADER: usize = 48;
/// Bytes a list takes in the kept file.
const LIST: usize = 56;
/// The side of a cell of the grid lists are looked up by, in metres.
const CELL: f32 = 128.0;
/// A list whose box covers more cells a side than this is looked at by
/// every query (the few lists about 2 km a side).
const WIDE: i32 = 8;
/// Instances kept read in memory at most; past it the kept ones are let go.
const READ_MOST: usize = 4_000_000;

/// One list of grass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct List {
    /// The hash of the name of the model placed.
    pub archetype: u32,
    /// The map directory it was read from (its item in the archive) and
    /// its number among that directory's lists, in record order.
    pub item: u32,
    pub record: u32,
    /// The box its instances' positions span.
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// The smallest and largest scale.
    pub scale: [f32; 2],
    /// Where its grass starts and ends fading, as stated.
    pub fade: [f32; 2],
    pub count: u32,
}

impl List {
    /// How far its box is from `point`, seen from above.
    pub fn distance_from(&self, point: [f32; 2]) -> f32 {
        let dx = (self.low[0] - point[0]).max(point[0] - self.high[0]).max(0.0);
        let dy = (self.low[1] - point[1]).max(point[1] - self.high[1]).max(0.0);
        dx.hypot(dy)
    }
}

/// One instance as stored: 16 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instance(pub [u8; INSTANCE]);

/// An instance placed: its matrix (rows, the position last in each) and
/// its tint colour (`albedo × (colour / 255)²`, as the grass's program
/// tints).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub matrix: [[f32; 4]; 3],
    pub colour: [u8; 3],
}

impl Instance {
    /// Where it stands: its steps across the box.
    pub fn position(&self, list: &List) -> [f32; 3] {
        std::array::from_fn(|axis| {
            let step = u16::from_le_bytes([self.0[2 * axis], self.0[2 * axis + 1]]);
            list.low[axis] + f32::from(step) / 65535.0 * (list.high[axis] - list.low[axis])
        })
    }

    /// The ground's normal it stands on: two bytes over 127.5 less one,
    /// the up part what makes it whole (made whole where the two reach
    /// past it).
    pub fn normal(&self) -> [f32; 3] {
        let x = f32::from(self.0[6]) / 127.5 - 1.0;
        let y = f32::from(self.0[7]) / 127.5 - 1.0;
        normalised([x, y, (1.0 - x * x - y * y).max(0.0).sqrt()]).unwrap_or([0.0, 0.0, 1.0])
    }

    /// Its scale: between the list's two by its byte.
    pub fn scale(&self, list: &List) -> f32 {
        let share = f32::from(self.0[11]) / 255.0;
        list.scale[0] + (list.scale[1] - list.scale[0]) * share
    }

    /// Its turn about the up axis, in radians. The title picks a matrix
    /// of a table of 72 by the byte (not read); steps of 5° stand in.
    pub fn turn(&self) -> f32 {
        f32::from(self.0[13] % TURNS) * (std::f32::consts::TAU / f32::from(TURNS))
    }

    /// Placed: the model's up tilted onto the ground's normal, turned,
    /// its height scaled.
    pub fn placed(&self, list: &List) -> Placed {
        let up = self.normal();
        let (sin, cos) = self.turn().sin_cos();
        // The turn's ahead laid onto the ground's plane, by way of the
        // axis square to both (so the three stay square to one another).
        let across = normalised(cross(up, [cos, sin, 0.0])).unwrap_or([0.0, 1.0, 0.0]);
        let side = cross(across, up);
        let (scale, at) = (self.scale(list), self.position(list));
        // The scale stretches the height only: the title's mesh program
        // applies it to x and y as well unless a per-draw word is set (not
        // read); scaled across too, the median's short grass (scales 0.15
        // to 0.28) stood in separate tufts over bare ground where the
        // title's frames show a whole lawn.
        let matrix = std::array::from_fn(|row| [side[row], across[row], up[row] * scale, at[row]]);
        Placed { matrix, colour: [self.0[8], self.0[9], self.0[10]] }
    }

    /// How far from the eye it is drawn whole (the title's cull): its
    /// list's fade distances times `distance_scale`, and a share between
    /// them by a hash of where it stands and its number in the list, so
    /// the grass thins out by instance rather than shrinking; it fades
    /// out over [`FADE_WIDTH`] past this.
    pub fn end(&self, list: &List, number: usize, distance_scale: f32) -> f32 {
        let (start, end) = (list.fade[0] * distance_scale, list.fade[1] * distance_scale);
        let at = self.position(list);
        let random = ((at[0].sin() + at[1].sin() + number as f32).cos() + 1.0) * 0.5;
        (end - (end - start) * (1.1 - random.powi(4))).max(0.0)
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalised(v: [f32; 3]) -> Option<[f32; 3]> {
    let length = dot(v, v).sqrt();
    (length > 1e-6).then(|| v.map(|c| c / length))
}

/// The lists of one archive; their instances read from it on demand.
pub struct Store {
    lists: Vec<List>,
    file: crate::map::Mapped,
    /// The items of each directory's image, by the directory's item.
    images: HashMap<u32, Vec<Item>>,
    /// The cells' lists, and the lists too wide for cells.
    cells: HashMap<(i32, i32), Vec<u32>>,
    wide: Vec<u32>,
    /// Instances read, by list.
    read: Mutex<HashMap<u32, Arc<[Instance]>>>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "grass::Store {{ {} lists }}", self.lists.len())
    }
}

impl Store {
    /// The lists.
    pub fn lists(&self) -> &[List] {
        &self.lists
    }

    /// The lists whose box comes within `radius` of `centre`, seen from
    /// above.
    pub fn near(&self, centre: [f32; 2], radius: f32) -> Vec<u32> {
        let cell = |v: f32| (v / CELL).floor() as i32;
        let mut out = self.wide.clone();
        for x in cell(centre[0] - radius)..=cell(centre[0] + radius) {
            for y in cell(centre[1] - radius)..=cell(centre[1] + radius) {
                out.extend(self.cells.get(&(x, y)).into_iter().flatten());
            }
        }
        out.sort_unstable();
        out.dedup();
        out.retain(|&n| self.lists[n as usize].distance_from(centre) <= radius);
        out
    }

    /// The instances of the lists numbered `wanted`, each list's map image
    /// read once (and the instances kept for the next region).
    pub fn instances(&self, wanted: &[u32]) -> Vec<(u32, Arc<[Instance]>)> {
        let Ok(mut read) = self.read.lock() else { return Vec::new() };
        let mut missing: Vec<u32> = wanted.iter().copied().filter(|n| !read.contains_key(n)).collect();
        if read.values().map(|r| r.len()).sum::<usize>() > READ_MOST {
            read.clear();
            missing = wanted.to_vec();
        }
        missing.sort_by_key(|&n| self.lists[n as usize].item);
        for chunk in missing.chunk_by(|a, b| self.lists[*a as usize].item == self.lists[*b as usize].item) {
            let item = self.lists[chunk[0] as usize].item;
            let Some(image) = self.images.get(&item).and_then(|items| image::load(self.file.bytes(), items, 0).ok()) else {
                continue;
            };
            let records: Vec<u32> = chunk.iter().map(|&n| self.lists[n as usize].record).collect();
            for (&n, found) in chunk.iter().zip(instances_in(&image, &records)) {
                read.insert(n, found.into());
            }
        }
        wanted.iter().filter_map(|n| Some((*n, read.get(n)?.clone()))).collect()
    }

    fn of(lists: Vec<List>, file: crate::map::Mapped, items: &[Item]) -> Store {
        let mut cells: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        let mut wide = Vec::new();
        let mut images = HashMap::new();
        let cell = |v: f32| (v / CELL).floor() as i32;
        for (n, list) in lists.iter().enumerate() {
            if let Some(range) = image::group(items, list.item as usize) {
                images.entry(list.item).or_insert_with(|| items[range].to_vec());
            }
            let (x0, x1, y0, y1) = (cell(list.low[0]), cell(list.high[0]), cell(list.low[1]), cell(list.high[1]));
            if x1 - x0 > WIDE || y1 - y0 > WIDE {
                wide.push(n as u32);
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    cells.entry((x, y)).or_default().push(n as u32);
                }
            }
        }
        Store { lists, file, images, cells, wide, read: Mutex::default() }
    }
}

/// Where a list's members lie in its record.
struct Layout {
    size: usize,
    archetype: usize,
    bounds: usize,
    scale: usize,
    fade: [usize; 2],
    instances: usize,
}

impl Layout {
    fn of(list: &Struct) -> Option<Layout> {
        let at = |name: u32, kind: u8| list.members.iter().find(|m| m.name == name && m.kind == kind).map(|m| m.offset as usize);
        Some(Layout {
            size: list.size as usize,
            archetype: list.offset("archetypeName", kind::NAME)?,
            bounds: at(BOX_MEMBER, kind::STRUCT)?,
            scale: at(SCALE_MEMBER, kind::VEC3_PADDED)?,
            fade: [at(FADE_START_MEMBER, kind::F32)?, at(FADE_END_MEMBER, kind::F32)?],
            instances: at(INSTANCES_MEMBER, kind::ARRAY)?,
        })
        .filter(|l| l.size > l.instances + 10)
    }

    /// The list a record states (its item and number given), its
    /// instances not read. (Its branches are each member's `?`.)
    fn list(&self, record: &[u8], item: u32, number: u32) -> Option<List> {
        let f = |at: usize| f32_at(record, at);
        let vector = |at: usize| Some([f(at)?, f(at + 4)?, f(at + 8)?]);
        Some(List {
            archetype: u32_at(record, self.archetype)?,
            item,
            record: number,
            low: vector(self.bounds)?,
            high: vector(self.bounds + 16)?,
            scale: [f(self.scale)?, f(self.scale + 4)?],
            fade: [f(self.fade[0])?, f(self.fade[1])?],
            count: u32::from(u16_at(record, self.instances + 8)?),
        })
    }
}

/// The records of grass lists in the system segment `system`, each with
/// its number among them (every record counts, as it is numbered), and
/// where their members lie.
fn records(system: &[u8]) -> Option<(Layout, Vec<(u32, &[u8])>)> {
    let structs = schema::structs_in(system)?;
    let blocks = image::blocks_in(system)?;
    let list = structs.iter().find(|s| s.name == schema::hash(LIST_TYPE))?;
    let layout = Layout::of(list)?;
    let mut out = Vec::new();
    let mut number = 0u32;
    for block in blocks.iter().filter(|b| b.kind == list.name && b.segment == Segment::System) {
        let Some(bytes) = system.get(block.offset..block.offset + block.size as usize) else {
            continue;
        };
        for record in bytes.chunks_exact(layout.size) {
            out.push((number, record));
            number += 1;
        }
    }
    Some((layout, out))
}

/// The lists the directory at item `item` states (system segment
/// `system`), those with instances.
pub fn lists_in(system: &[u8], item: u32) -> Vec<List> {
    let Some((layout, records)) = records(system) else {
        return Vec::new();
    };
    records
        .into_iter()
        .filter_map(|(number, record)| layout.list(record, item, number))
        .filter(|l| l.count > 0 && l.low.iter().chain(&l.high).all(|v| v.is_finite()))
        .collect()
}

/// The instances of the records numbered `wanted` of `image`'s grass
/// lists, in that order (empty for one that leads nowhere).
fn instances_in(image: &Image, wanted: &[u32]) -> Vec<Vec<Instance>> {
    let Some((layout, records)) = records(&image.system) else {
        return vec![Vec::new(); wanted.len()];
    };
    let read = |number: u32| -> Option<Vec<Instance>> {
        let record = records.get(number as usize)?.1;
        let count = usize::from(u16_at(record, layout.instances + 8)?);
        let reached = schema::reference_in(&image.system, u64_at(record, layout.instances)?)?;
        let segment: &[u8] = match reached.segment {
            Segment::System => &image.system,
            Segment::Graphics => &image.graphics,
        };
        let bytes = segment.get(reached.at..reached.at + count * INSTANCE).filter(|_| reached.at + count * INSTANCE <= reached.end)?;
        Some(bytes.chunks_exact(INSTANCE).map(|c| Instance(c.try_into().unwrap_or([0; INSTANCE]))).collect())
    };
    wanted.iter().map(|&n| read(n).unwrap_or_default()).collect()
}

/// Where the lists of `archive` are kept.
pub fn path(cache: &Path, archive: &Path) -> PathBuf {
    crate::scan::index_path(cache, archive).with_extension("grass")
}

/// The archive's size and time of change, which a kept file must match.
fn stamp(archive: &Path) -> Result<(u64, u64), Error> {
    let meta = std::fs::metadata(archive)?;
    let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    Ok((meta.len(), modified))
}

/// The kept lists of `archive` (whose scan lists `items`), if a pass kept
/// them for this very file.
pub fn load(cache: &Path, archive: &Path, items: &[Item]) -> Result<Option<Store>, Error> {
    let path = path(cache, archive);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = std::fs::read(&path)?;
    let word = |at: usize| u64_at(&bytes, at);
    let stamp = stamp(archive)?;
    if bytes.get(..8) != Some(&MAGIC[..]) || (word(8), word(16), word(24)) != (Some(stamp.0), Some(stamp.1), Some(items.len() as u64)) {
        return Ok(None);
    }
    let count = word(32).ok_or(Error::Corrupt("a kept list of grass"))? as usize;
    let lists = (0..count)
        .map(|n| read_list(&bytes, HEADER + n * LIST))
        .collect::<Option<Vec<List>>>()
        .ok_or(Error::Corrupt("a kept list of grass"))?;
    Ok(Some(Store::of(lists, crate::map::Mapped::open(archive)?, items)))
}

/// One pass over the directories of `archive` (bytes `bytes`, payloads
/// `items`), their system segments alone: the lists, kept in the cache
/// folder and read back. `progress` hears how far the pass is and stops
/// it by returning `false` (then nothing is kept).
pub fn build(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item], mut progress: impl FnMut(usize) -> bool) -> Result<Option<Store>, Error> {
    let mut lists = Vec::new();
    for at in 0..items.len() {
        if at % 4096 == 0 && !progress(at) {
            return Ok(None);
        }
        if items[at].kind != Kind::Directory {
            continue;
        }
        if let Ok(Some(system)) = image::load_system(bytes, items, at) {
            lists.extend(lists_in(&system, at as u32));
        }
    }
    keep(cache, archive, items.len(), &lists)?;
    load(cache, archive, items)
}

/// Writes the lists of `archive` (whose scan lists `items` payloads) to
/// the cache folder, whole or not at all.
// Its branches are each write's `?`: a straight run of I/O.
fn keep(cache: &Path, archive: &Path, items: usize, lists: &[List]) -> Result<(), Error> {
    std::fs::create_dir_all(cache)?;
    let path = path(cache, archive);
    let part = path.with_extension("grass-part");
    let mut out = BufWriter::new(std::fs::File::create(&part)?);
    let stamp = stamp(archive)?;
    out.write_all(MAGIC)?;
    for word in [stamp.0, stamp.1, items as u64, lists.len() as u64, 0] {
        out.write_all(&word.to_le_bytes())?;
    }
    for list in lists {
        out.write_all(&list_bytes(list))?;
    }
    out.into_inner().map_err(|e| Error::Io(e.into_error()))?.sync_all()?;
    std::fs::rename(&part, &path)?;
    Ok(())
}

fn list_bytes(list: &List) -> [u8; LIST] {
    let mut out = [0u8; LIST];
    let words = [list.archetype, list.item, list.record, list.count];
    let floats = list.low.iter().chain(&list.high).chain(&list.scale).chain(&list.fade);
    for (k, bits) in words.into_iter().chain(floats.map(|f| f.to_bits())).enumerate() {
        out[4 * k..4 * k + 4].copy_from_slice(&bits.to_le_bytes());
    }
    out
}

fn read_list(bytes: &[u8], at: usize) -> Option<List> {
    let words: [u32; LIST / 4] = std::array::from_fn(|k| u32_at(bytes, at + 4 * k).unwrap_or(0));
    bytes.get(at..at + LIST)?;
    let float = |k: usize| f32::from_bits(words[k]);
    Some(List {
        archetype: words[0],
        item: words[1],
        record: words[2],
        count: words[3],
        low: [float(4), float(5), float(6)],
        high: [float(7), float(8), float(9)],
        scale: [float(10), float(11)],
        fade: [float(12), float(13)],
    })
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    u32_at(bytes, at).map(f32::from_bits)
}

#[cfg(test)]
mod tests;

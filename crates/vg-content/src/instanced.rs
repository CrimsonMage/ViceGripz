//! Props scattered by instance lists. A map's `rage__fwInstancedMapData`
//! holds a `PropInstanceList` of `rage__fwPropInstanceListDef` records:
//! each has an entity's members (`archetypeName`, `lodDist`, ...) and an
//! `InstanceList` of `rage__fwPropInstanceListDef__InstanceData`, 64
//! bytes each: a 3x4 matrix in the world's space, then `Tint` at +52.
//! Each of its three 16-byte rows holds a column of the turn and scale
//! (the model's x, y and z axis in the world) and, last, the position on
//! that row's axis (as the title's mesh program reads it; read as rows of
//! the turn, a stand-in sheet scaled hundreds of times across its zero
//! thickness lay as a strip tens of metres long over the ground, and
//! every scattered prop was turned the mirror way). The
//! instances lie in a block of the image's graphics segment, which the
//! array's reference names (`schema::reference_in`).
//!
//! Measured on a dump: 692,336 lists in 96,707 maps of the world archive
//! hold 24.8 million instances of 13,111 models, of which only 245 are
//! placed as ordinary entities anywhere.
//!
//! [`build`] makes one pass over an archive's directories and keeps what
//! it found beside the scan's index: the lists are read into memory; the
//! instances stay in the mapped file, [`INSTANCE`] bytes each (the
//! position as three 16-bit steps across its list's box, the turn and
//! scale as nine half floats, the tint's palette row and colour), and
//! are read as a region asks
//! for them.
//!
//! The `rage__fwGrassInstanceListDef` records of the same maps are read
//! by `grass.rs`: their instances lie in an array member no name we know
//! names (the two named arrays, of 64-bit keys and typed records, are
//! empty in all but a few lists, which once led us to think the grass was
//! not in the files).

use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::Error;
use crate::image::{self, Image, Segment};
use crate::scan::{Item, Kind};
use crate::schema::{self, kind};

/// The type of a list.
pub const LIST_TYPE: &str = "rage__fwPropInstanceListDef";
/// The type of an instance.
pub const INSTANCE_TYPE: &str = "rage__fwPropInstanceListDef__InstanceData";

/// Bytes an instance takes in the kept file.
pub const INSTANCE: usize = 30;
const MAGIC: &[u8; 8] = b"VVPROPS5";
const HEADER: usize = 64;
/// Bytes a list takes in the kept file.
const LIST: usize = 56;
/// The side of a cell of the grid lists are looked up by, in metres.
const CELL: f32 = 128.0;
/// A list whose box covers more cells a side than this is looked at by
/// every query.
const WIDE: i32 = 32;

/// One list: the model it places, how far it is drawn, the box its
/// instances' positions fill, and which of the store's instances are its.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct List {
    /// The hash of the name of the model placed.
    pub archetype: u32,
    /// Its draw distance (`lodDist`), and where it is drawn from: 0 for a
    /// list that stands in for nothing, else as far as the lists and
    /// placements it stands in for are drawn (`lod::link`).
    pub distance: f32,
    pub near: f32,
    /// Its level of detail (`lodLevel`: 0 the finest, 1 imposters, ...).
    pub level: u8,
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub first: u32,
    pub count: u32,
    /// The map directory it was read from (its item in the archive) and
    /// its number among that directory's lists, in record order: what a
    /// finer record's `parentIndex` names (`lod.rs`).
    pub item: u32,
    pub record: u32,
}

impl List {
    /// How far its box is from `point`, seen from above.
    pub fn distance_from(&self, point: [f32; 2]) -> f32 {
        let dx = (self.low[0] - point[0]).max(point[0] - self.high[0]).max(0.0);
        let dy = (self.low[1] - point[1]).max(point[1] - self.high[1]).max(0.0);
        (dx * dx + dy * dy).sqrt()
    }
}

/// One instance: its matrix (rows; the position in the last column),
/// the row of its model's tint palettes, and its tint colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prop {
    pub matrix: [[f32; 4]; 3],
    pub tint: u8,
    /// The colour its leaves are tinted toward (rgb) and how much (0 to
    /// 255; 0 none): [`tint_colour`].
    pub colour: [u8; 4],
}

/// The lists of one archive, their instances in the kept file.
pub struct Store {
    /// The number of its archive among the world's (`World::merged`).
    pub archive: u8,
    lists: Vec<List>,
    file: crate::map::Mapped,
    /// The cells' lists, and the lists too wide for cells.
    cells: HashMap<(i32, i32), Vec<u32>>,
    wide: Vec<u32>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Store {{ {} lists, {} instances }}", self.lists.len(), self.instances())
    }
}

impl Store {
    /// The lists.
    pub fn lists(&self) -> &[List] {
        &self.lists
    }

    /// The store as the lists of the world's archive numbered `archive`.
    pub fn in_archive(self, archive: u8) -> Store {
        Store { archive, ..self }
    }

    /// Sets where each list is drawn from (`List::near`), by list.
    pub fn set_near(&mut self, near: &[f32]) {
        for (list, &near) in self.lists.iter_mut().zip(near) {
            list.near = near;
        }
    }

    /// Instances in all.
    pub fn instances(&self) -> u64 {
        self.lists.iter().map(|l| u64::from(l.count)).sum()
    }

    /// The lists whose box comes within `radius` of `centre`, seen from
    /// above.
    pub fn near(&self, centre: [f32; 2], radius: f32) -> Vec<u32> {
        let cell = |v: f32| (v / CELL).floor() as i32;
        let (x0, x1) = (cell(centre[0] - radius), cell(centre[0] + radius));
        let (y0, y1) = (cell(centre[1] - radius), cell(centre[1] + radius));
        let mut out: Vec<u32> = self.wide.clone();
        for x in x0..=x1 {
            for y in y0..=y1 {
                out.extend(self.cells.get(&(x, y)).into_iter().flatten());
            }
        }
        out.sort_unstable();
        out.dedup();
        out.retain(|&n| self.lists[n as usize].distance_from(centre) <= radius);
        out
    }

    /// The instances of list `n`.
    pub fn props(&self, n: u32) -> impl Iterator<Item = Prop> + '_ {
        let list = self.lists[n as usize];
        let bytes = self.file.bytes();
        (0..list.count as usize).filter_map(move |k| {
            let at = HEADER + (list.first as usize + k) * INSTANCE;
            Some(decode(bytes.get(at..at + INSTANCE)?, &list))
        })
    }

    fn of(lists: Vec<List>, file: crate::map::Mapped) -> Store {
        let mut cells: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        let mut wide = Vec::new();
        let cell = |v: f32| (v / CELL).floor() as i32;
        for (n, list) in lists.iter().enumerate() {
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
        Store { archive: 0, lists, file, cells, wide }
    }
}

/// A list as a directory holds it, with its instances.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub archetype: u32,
    pub distance: f32,
    /// As far as its finer lists are drawn (0 for none).
    pub near: f32,
    pub level: u8,
    /// Its number among the directory's lists, in record order.
    pub record: u32,
    pub props: Vec<Prop>,
}

/// The lists of the directory image `image`, each with its instances;
/// none if it holds no lists. Where each is drawn from is set once the
/// world's levels of detail are linked (`lod::link`).
pub fn lists_in(image: &Image) -> Vec<Read> {
    let system = &image.system;
    let (Some(structs), Some(blocks)) = (schema::structs_in(system), image::blocks_in(system)) else {
        return Vec::new();
    };
    let found = |name: &str| structs.iter().find(|s| s.name == schema::hash(name));
    let (Some(list), Some(instance)) = (found(LIST_TYPE), found(INSTANCE_TYPE)) else {
        return Vec::new();
    };
    let (Some(model_at), Some(array_at)) = (list.offset("archetypeName", kind::NAME), list.offset("InstanceList", kind::ARRAY)) else {
        return Vec::new();
    };
    let distance_at = list.offset("lodDist", kind::F32);
    let level_at = list.offset("lodLevel", kind::ENUM8);
    let tint_at = instance.offset("Tint", kind::U32);
    let (size, step) = (list.size as usize, instance.size as usize);
    if size == 0 || step < 48 {
        return Vec::new();
    }
    let mut out = Vec::new();
    // Every record counts, read or not: finer records name lists by it.
    let mut number = 0u32;
    for block in blocks.iter().filter(|b| b.kind == list.name && b.segment == Segment::System) {
        let Some(records) = system.get(block.offset..block.offset + block.size as usize) else {
            continue;
        };
        for record in records.chunks_exact(size) {
            let at = number;
            number += 1;
            let (Some(archetype), Some(value), Some(count)) = (u32_at(record, model_at), u64_at(record, array_at), u16_at(record, array_at + 8)) else {
                continue;
            };
            let distance = distance_at.and_then(|at| f32_at(record, at)).unwrap_or(0.0);
            let level = level_at.and_then(|at| record.get(at).copied()).unwrap_or(0);
            let props = instances(image, value, usize::from(count), step, tint_at);
            out.push(Read { archetype, distance, near: 0.0, level, record: at, props });
        }
    }
    out
}

/// The matrix of an instance record (rows, the position last in each):
/// the record's rows hold the turn's columns, each with the position on
/// its own axis last.
fn record_matrix(bytes: &[u8]) -> [[f32; 4]; 3] {
    let at = |offset: usize| f32_at(bytes, offset).unwrap_or(0.0);
    std::array::from_fn(|row| std::array::from_fn(|column| if column == 3 { at(16 * row + 12) } else { at(16 * column + 4 * row) }))
}

/// The `count` instances of `step` bytes the reference `value` leads to.
fn instances(image: &Image, value: u64, count: usize, step: usize, tint_at: Option<usize>) -> Vec<Prop> {
    let Some(reached) = schema::reference_in(&image.system, value) else {
        return Vec::new();
    };
    let segment: &[u8] = match reached.segment {
        Segment::System => &image.system,
        Segment::Graphics => &image.graphics,
    };
    let end = reached.end.min(segment.len());
    if reached.at + count * step > end {
        return Vec::new();
    }
    (0..count)
        .filter_map(|k| {
            let bytes = &segment[reached.at + k * step..reached.at + (k + 1) * step];
            let matrix = record_matrix(bytes);
            let word = tint_at.and_then(|at| u32_at(bytes, at)).unwrap_or(0);
            let (tint, colour) = (tint_row(word), tint_colour(word));
            matrix.iter().flatten().all(|v| v.is_finite() && v.abs() < 1e6).then_some(Prop { matrix, tint, colour })
        })
        .collect()
}

/// The palette row an instance's `Tint` word gives: its top byte where
/// the low ones are clear (rows 1 to 59 seen); a word with low bytes
/// (most `ff165b44`, colours by their form) names no row.
fn tint_row(word: u32) -> u8 {
    if word & 0x00ff_ffff == 0 { (word >> 24) as u8 } else { 0 }
}

/// The tint colour an instance's `Tint` word gives (as the leaves'
/// program reads it, `PS_PropFoliageDeferredTo_GBuffer`): its three low
/// bytes the colour (red first), and how much: bits 24 to 30 over 127
/// where bit 31 is set, else all (255 here); a word that is a palette
/// row ([`tint_row`]) or nothing gives none.
pub fn tint_colour(word: u32) -> [u8; 4] {
    if word & 0x00ff_ffff == 0 {
        return [0; 4];
    }
    let [red, green, blue, top] = word.to_le_bytes();
    let share = if top & 0x80 != 0 { ((u32::from(top & 0x7f) * 255 + 63) / 127) as u8 } else { 255 };
    [red, green, blue, share]
}

/// Where the lists of `archive` are kept.
pub fn path(cache: &Path, archive: &Path) -> PathBuf {
    let index = crate::scan::index_path(cache, archive);
    index.with_extension("props")
}

/// The archive's size and time of change, which a kept file must match.
fn stamp(archive: &Path) -> Result<(u64, u64), Error> {
    let meta = std::fs::metadata(archive)?;
    let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    Ok((meta.len(), modified))
}

/// The kept lists of `archive` (whose scan lists `items` payloads), if a
/// pass kept them for this very file.
pub fn load(cache: &Path, archive: &Path, items: usize) -> Result<Option<Store>, Error> {
    let path = path(cache, archive);
    if !path.is_file() {
        return Ok(None);
    }
    let file = crate::map::Mapped::open(&path)?;
    let bytes = file.bytes();
    let word = |at: usize| u64_at(bytes, at);
    if bytes.get(..8) != Some(&MAGIC[..]) || (word(8), word(16)) != (Some(stamp(archive)?.0), Some(stamp(archive)?.1)) || word(24) != Some(items as u64) {
        return Ok(None);
    }
    let (Some(lists), Some(at)) = (word(32), word(48)) else {
        return Ok(None);
    };
    let lists = (0..lists as usize)
        .map(|n| read_list(bytes, at as usize + n * LIST))
        .collect::<Option<Vec<List>>>()
        .ok_or(Error::Corrupt("a kept list of props"))?;
    Ok(Some(Store::of(lists, file)))
}

/// One pass over the directories of `archive` (bytes `bytes`, payloads
/// `items`): the lists and their instances, kept in the cache folder and
/// read back. `progress` hears how far the pass is and stops it by
/// returning `false` (then nothing is kept).
pub fn build(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item], mut progress: impl FnMut(usize) -> bool) -> Result<Option<Store>, Error> {
    std::fs::create_dir_all(cache)?;
    let mut writer = Writer::create(&path(cache, archive))?;
    for at in 0..items.len() {
        if at % 4096 == 0 && !progress(at) {
            writer.abandon();
            return Ok(None);
        }
        if items[at].kind != Kind::Directory || !holds_lists(bytes, items, at) {
            continue;
        }
        let Ok(image) = image::load(bytes, items, at) else {
            continue;
        };
        for read in lists_in(&image) {
            writer.add(&read, at as u32)?;
        }
    }
    writer.finish(stamp(archive)?, items.len() as u64)?;
    load(cache, archive, items.len())
}

/// Writes a file of lists: the instances as they come, the lists after
/// them, the header last.
struct Writer {
    path: PathBuf,
    part: PathBuf,
    out: BufWriter<std::fs::File>,
    lists: Vec<List>,
    instances: u64,
}

impl Writer {
    fn create(path: &Path) -> Result<Writer, Error> {
        let part = path.with_extension("props-part");
        let mut out = BufWriter::new(std::fs::File::create(&part)?);
        out.write_all(&[0; HEADER])?;
        Ok(Writer { path: path.to_path_buf(), part, out, lists: Vec::new(), instances: 0 })
    }

    /// A list read from the directory at item `item` (none kept without
    /// instances).
    fn add(&mut self, read: &Read, item: u32) -> Result<(), Error> {
        let props = &read.props;
        if props.is_empty() || self.instances + props.len() as u64 > u64::from(u32::MAX) {
            return Ok(());
        }
        let (low, high) = bounds(props);
        let (archetype, distance, near, level) = (read.archetype, read.distance, read.near, read.level);
        let list = List { archetype, distance, near, level, low, high, first: self.instances as u32, count: props.len() as u32, item, record: read.record };
        for prop in props {
            self.out.write_all(&encode(prop, &list))?;
        }
        self.instances += props.len() as u64;
        self.lists.push(list);
        Ok(())
    }

    fn abandon(self) {
        drop(self.out);
        let _ = std::fs::remove_file(&self.part);
    }

    /// Writes the lists and the header, `stamp` and `items` those of the
    /// archive, and puts the file in its place.
    fn finish(mut self, stamp: (u64, u64), items: u64) -> Result<(), Error> {
        let lists_at = HEADER as u64 + self.instances * INSTANCE as u64;
        for list in &self.lists {
            self.out.write_all(&list_bytes(list))?;
        }
        let mut file = self.out.into_inner().map_err(|e| Error::Io(e.into_error()))?;
        let mut header = Vec::with_capacity(HEADER);
        header.extend_from_slice(MAGIC);
        for word in [stamp.0, stamp.1, items, self.lists.len() as u64, self.instances, lists_at] {
            header.extend_from_slice(&word.to_le_bytes());
        }
        use std::io::Seek;
        file.seek(std::io::SeekFrom::Start(0))?;
        file.write_all(&header)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&self.part, &self.path)?;
        Ok(())
    }
}

/// Whether the directory at item `at` describes lists of props (its
/// system segment read first, the image only where it does).
fn holds_lists(bytes: &[u8], items: &[Item], at: usize) -> bool {
    let Ok(Some(system)) = image::load_system(bytes, items, at) else {
        return false;
    };
    let wanted = schema::hash(LIST_TYPE);
    let described = schema::structs_in(&system).is_some_and(|s| s.iter().any(|s| s.name == wanted));
    described && image::blocks_in(&system).is_some_and(|b| b.iter().any(|b| b.kind == wanted))
}

/// The box the positions of `props` fill.
fn bounds(props: &[Prop]) -> ([f32; 3], [f32; 3]) {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in props {
        for axis in 0..3 {
            low[axis] = low[axis].min(p.matrix[axis][3]);
            high[axis] = high[axis].max(p.matrix[axis][3]);
        }
    }
    (low, high)
}

/// An instance as kept: its position in steps across its list's box, its
/// turn and scale as half floats, its tint.
fn encode(prop: &Prop, list: &List) -> [u8; INSTANCE] {
    let mut out = [0u8; INSTANCE];
    for axis in 0..3 {
        let span = list.high[axis] - list.low[axis];
        let step = if span > 0.0 { ((prop.matrix[axis][3] - list.low[axis]) / span * 65535.0).round() } else { 0.0 };
        out[2 * axis..2 * axis + 2].copy_from_slice(&(step.clamp(0.0, 65535.0) as u16).to_le_bytes());
    }
    for (k, value) in (0..9).map(|k| prop.matrix[k / 3][k % 3]).enumerate() {
        out[6 + 2 * k..8 + 2 * k].copy_from_slice(&half(value).to_le_bytes());
    }
    out[24] = prop.tint;
    out[25..29].copy_from_slice(&prop.colour);
    out
}

/// An instance back from its kept bytes.
fn decode(bytes: &[u8], list: &List) -> Prop {
    let mut matrix = [[0.0f32; 4]; 3];
    for (axis, row) in matrix.iter_mut().enumerate() {
        let step = f32::from(u16::from_le_bytes([bytes[2 * axis], bytes[2 * axis + 1]]));
        row[3] = list.low[axis] + (list.high[axis] - list.low[axis]) * step / 65535.0;
        for (column, value) in row.iter_mut().take(3).enumerate() {
            let k = 6 + 2 * (axis * 3 + column);
            *value = from_half(u16::from_le_bytes([bytes[k], bytes[k + 1]]));
        }
    }
    Prop { matrix, tint: bytes[24], colour: [bytes[25], bytes[26], bytes[27], bytes[28]] }
}

fn list_bytes(list: &List) -> [u8; LIST] {
    let mut out = [0u8; LIST];
    let words = [list.archetype, list.distance.to_bits(), list.low[0].to_bits(), list.low[1].to_bits(), list.low[2].to_bits(), list.high[0].to_bits(), list.high[1].to_bits(), list.high[2].to_bits(), list.first, list.count, list.near.to_bits(), u32::from(list.level), list.item, list.record];
    for (k, word) in words.iter().enumerate() {
        out[4 * k..4 * k + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

fn read_list(bytes: &[u8], at: usize) -> Option<List> {
    let word = |k: usize| u32_at(bytes, at + 4 * k);
    let float = |k: usize| word(k).map(f32::from_bits);
    Some(List {
        archetype: word(0)?,
        distance: float(1)?,
        low: [float(2)?, float(3)?, float(4)?],
        high: [float(5)?, float(6)?, float(7)?],
        first: word(8)?,
        count: word(9)?,
        near: float(10)?,
        level: word(11)? as u8,
        item: word(12)?,
        record: word(13)?,
    })
}

/// `value` as a half float (IEEE binary16), rounded to nearest; values
/// too small for its normal range are 0, too large its largest.
fn half(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    if value == 0.0 || exponent <= 0 {
        return sign;
    }
    if exponent >= 31 {
        return sign | 0x7bff;
    }
    let mantissa = bits & 0x7f_ffff;
    let rounded = (exponent as u32) << 10 | (mantissa >> 13);
    let rounded = rounded + ((mantissa >> 12) & 1);
    sign | rounded.min(0x7bff) as u16
}

/// A half float's value.
fn from_half(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exponent = u32::from((bits >> 10) & 0x1f);
    let mantissa = u32::from(bits & 0x3ff);
    if exponent == 0 {
        return f32::from_bits(sign);
    }
    f32::from_bits(sign | (exponent + 127 - 15) << 23 | mantissa << 13)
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

/// A store of `lists` of the archive numbered `archive`, in a made-up
/// kept file (for other modules' tests).
#[cfg(test)]
pub(crate) fn store_for_tests(lists: &[List], archive: u8) -> Store {
    let dir = tempfile::tempdir().expect("a folder for the test");
    let path = dir.path().join("lists.props");
    std::fs::write(&path, [0u8; HEADER]).expect("the test's file");
    let file = crate::map::Mapped::open(&path).expect("the test's file");
    Store::of(lists.to_vec(), file).in_archive(archive)
}

/// A store of `lists` of the archive numbered `archive` whose instances
/// are at the places given per list (unturned, unscaled), in a made-up
/// kept file (for other modules' tests).
#[cfg(test)]
pub(crate) fn store_with_props_for_tests(lists: &[(List, Vec<[f32; 3]>)], archive: u8) -> Store {
    let dir = tempfile::tempdir().expect("a folder for the test");
    let path = dir.path().join("lists.props");
    let mut bytes = vec![0u8; HEADER];
    let mut kept = Vec::new();
    for (list, places) in lists {
        let list = List { first: ((bytes.len() - HEADER) / INSTANCE) as u32, count: places.len() as u32, ..*list };
        for place in places {
            let matrix = [[1.0, 0.0, 0.0, place[0]], [0.0, 1.0, 0.0, place[1]], [0.0, 0.0, 1.0, place[2]]];
            bytes.extend_from_slice(&encode(&Prop { matrix, tint: 0, colour: [0; 4] }, &list));
        }
        kept.push(list);
    }
    std::fs::write(&path, bytes).expect("the test's file");
    let file = crate::map::Mapped::open(&path).expect("the test's file");
    Store::of(kept, file).in_archive(archive)
}

#[cfg(test)]
mod tests;

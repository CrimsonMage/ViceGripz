//! Where things stand: the placements of an archive's maps joined to the
//! images that hold their models.
//!
//! A **map** is a page directory (`schema.rs`) with a root of the type
//! named `CMapData` and one block of entities of the type `CEntityDef`.
//! An entity is a placement: a position, a turn (stored as the inverse
//! of the turn the model is drawn with), a scale across and one upward,
//! a level of detail, and the hash of the name of what it places. The
//! members are found by their names' hashes in the directory's own
//! description of the type, so their offsets are the file's.
//!
//! A **model** names itself: a drawable's and a fragment's name is text
//! in its own image, a dictionary lists the hashes of its entries
//! (`model.rs`). The hash of a model's name in lower case is the hash a
//! placement holds. Nothing of this needs an archive's table of
//! contents.
//!
//! [`build`] makes one pass over an archive's list of payloads and keeps
//! the result beside the scan's index; it can stop and go on.
//!
//! Directories that hold entities without a map root (the insides of
//! buildings, groups of entities) place them in a space of their own;
//! they are counted and left out.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::Error;
use crate::image::{self, Segment};
use crate::model::{self, Root};
use crate::scan::{self, Item, Kind};
use crate::schema::{self, kind};

mod layout;

pub use layout::Layout;

/// One placement of a map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub position: [f32; 3],
    /// The turn as stored (x, y, z, w): the inverse of the turn the model
    /// is drawn with.
    pub rotation: [f32; 4],
    /// The scale across (x and y) and upward (z).
    pub scale: [f32; 2],
    /// The hash of the name of the model placed.
    pub model: u32,
    pub flags: u32,
    /// How far it is drawn; not above 0 where the model's own distance
    /// holds.
    pub distance: f32,
    /// Its level of detail: 0 the finest, 1 to 4 and 6 coarser stand-ins,
    /// 5 a finest without a stand-in.
    pub level: u8,
    /// The item of the archive's list its map starts at, and its number
    /// in the map's list of entities.
    pub item: u32,
    pub ordinal: u32,
    /// How many entities of the next finer level stand in for it, and
    /// the distance inside which they do (it is drawn from there out to
    /// `distance`).
    pub children: u32,
    pub child_distance: f32,
    /// Its coarser stand-in's number in the parent map's entities; below
    /// 0 without one.
    pub parent: i32,
    /// Which archive of a [`World`] of several its map is in.
    pub archive: u8,
    /// 0 for an entity of a map. An entity of an interior is placed
    /// through one of the maps' interior instances: then 1 + that
    /// instance's number in [`World::instances`], and `item` and
    /// `ordinal` are those of its record in the interior's definition.
    pub inside: u32,
    /// The kinds of the extensions its own record carries, and whether
    /// it is of an interior's optional set ([`crate::marks::mark`]).
    pub marks: u16,
    /// Its `tintValue`: the row of its models' tint palettes it is drawn
    /// with (kept in byte 72 of its index record, 0 in indexes written
    /// before it was read).
    pub tint: u8,
    /// For an entity of an interior's optional set: 1 + the set's number
    /// among its interior's `entitySets`; 0 for any other (byte 73 of its
    /// record).
    pub set: u8,
    /// For an entity of an interior: the number of the room it stands in
    /// among its interior's rooms (`interior::Room`); 0 for the outside
    /// (the rooms' first, which takes the entities of no room) and for an
    /// entity of a map (bytes 74 and 75 of its record).
    pub room: u16,
}

impl Placement {
    /// Whether it stands inside: in a room other than the outside of a
    /// placed interior.
    pub fn indoors(&self) -> bool {
        self.inside != 0 && self.room != 0
    }
}

/// The finest level of detail, and the finest of things without a
/// coarser stand-in.
pub const FINEST: [u8; 2] = [0, 5];

impl Placement {
    /// The rows of the turn the model is drawn with (the stored turn's
    /// inverse), as a matrix.
    pub fn turn(&self) -> [[f32; 3]; 3] {
        let [x, y, z, w] = self.rotation;
        // The matrix of (x, y, z, w), transposed.
        [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y + z * w),
                2.0 * (x * z - y * w),
            ],
            [
                2.0 * (x * y - z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z + x * w),
            ],
            [
                2.0 * (x * z + y * w),
                2.0 * (y * z - x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ]
    }

    /// The matrix that takes a point of the model to the world: three
    /// rows of four (the turn times the scale, then the position).
    pub fn matrix(&self) -> [[f32; 4]; 3] {
        let turn = self.turn();
        let scale = [self.scale[0], self.scale[0], self.scale[1]];
        std::array::from_fn(|row| {
            [
                turn[row][0] * scale[0],
                turn[row][1] * scale[1],
                turn[row][2] * scale[2],
                self.position[row],
            ]
        })
    }

    /// Where the model's point `p` stands in the world.
    pub fn place(&self, p: [f32; 3]) -> [f32; 3] {
        let m = self.matrix();
        std::array::from_fn(|row| m[row][0] * p[0] + m[row][1] * p[1] + m[row][2] * p[2] + m[row][3])
    }
}

/// What one directory holds of placements.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Map {
    /// It has a map's root: its entities stand in the world.
    pub world: bool,
    /// Its entities; `item` is left 0.
    pub placements: Vec<Placement>,
    /// The box the map says its entities fill, if it is a world map.
    pub extents: Option<([f32; 3], [f32; 3])>,
}

pub(crate) const ENTITY: &str = "CEntityDef";
const MAP: &str = "CMapData";

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn vec3_at(bytes: &[u8], at: usize) -> Option<[f32; 3]> {
    Some([f32_at(bytes, at)?, f32_at(bytes, at + 4)?, f32_at(bytes, at + 8)?])
}

/// Whether the directory at the start of `bytes` describes a type of
/// entities: a cheap look before the whole segment is loaded. `None` if
/// its description does not lie in `bytes`.
pub fn has_entities(bytes: &[u8]) -> Option<bool> {
    let wanted: Vec<u32> = [ENTITY, "CScenarioPointRegion"].iter().chain(&DEFINITIONS).map(|n| schema::hash(n)).collect();
    let structs = schema::structs_in(bytes)?;
    if structs.iter().any(|s| wanted.contains(&s.name)) {
        return Some(true);
    }
    // A map without entities may still place scenario points: worth
    // loading if its block table, where it lies in the first page,
    // names a block of a type the map's points are of.
    let Some(map) = structs.iter().find(|s| s.name == schema::hash(MAP)) else {
        return Some(false);
    };
    let point_types: Vec<u32> = map
        .arrays()
        .filter_map(|(_, _, e)| match e {
            schema::Element::Struct(t) => Some(t),
            schema::Element::Pointer => None,
        })
        .filter(|t| structs.iter().any(|s| s.name == *t && s.has("ScenarioType")))
        .collect();
    Some(image::blocks_in(bytes).is_none_or(|blocks| blocks.iter().any(|b| point_types.contains(&b.kind))))
}

/// Where the fields of a type of entities lie in a record: the entity
/// type's, or another's that repeats its members (an interior's
/// instance), as the directory describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fields {
    pub size: usize,
    position: usize,
    rotation: usize,
    model: usize,
    scale_xy: Option<usize>,
    scale_z: Option<usize>,
    flags: Option<usize>,
    distance: Option<usize>,
    level: Option<usize>,
    child_distance: Option<usize>,
    children: Option<usize>,
    parent: Option<usize>,
    tint: Option<usize>,
    /// The array of references to its extensions.
    pub extensions: Option<usize>,
}

impl Fields {
    pub(crate) fn of(entity: &schema::Struct) -> Option<Fields> {
        Some(Fields {
            size: entity.size as usize,
            position: entity.offset("position", kind::VEC3)?,
            rotation: entity.offset("rotation", kind::QUATERNION)?,
            model: entity.offset("archetypeName", kind::NAME)?,
            scale_xy: entity.offset("scaleXY", kind::F32),
            scale_z: entity.offset("scaleZ", kind::F32),
            flags: entity.offset("flags", kind::U32),
            distance: entity.offset("lodDist", kind::F32),
            level: entity.offset("lodLevel", kind::ENUM8),
            child_distance: entity.offset("childLodDist", kind::F32),
            children: entity.offset("numChildren", kind::U32),
            parent: entity.offset("parentIndex", kind::I16),
            tint: entity.offset("tintValue", kind::U32),
            extensions: entity.array("extensions").map(|a| a.0),
        })
    }

    /// The placement a record holds, numbered `ordinal`.
    pub(crate) fn read(&self, record: &[u8], ordinal: u32) -> Option<Placement> {
        let position = vec3_at(record, self.position)?;
        let model = u32_at(record, self.model)?;
        let float = |at: Option<usize>, or: f32| at.and_then(|at| f32_at(record, at)).unwrap_or(or);
        Some(Placement {
            position,
            rotation: std::array::from_fn(|i| f32_at(record, self.rotation + 4 * i).unwrap_or(0.0)),
            scale: [float(self.scale_xy, 1.0), float(self.scale_z, 1.0)],
            model,
            flags: self.flags.and_then(|at| u32_at(record, at)).unwrap_or(0),
            distance: float(self.distance, -1.0),
            level: self.level.and_then(|at| record.get(at).copied()).unwrap_or(0),
            item: 0,
            ordinal,
            children: self.children.and_then(|at| u32_at(record, at)).unwrap_or(0),
            child_distance: float(self.child_distance, 0.0),
            parent: self
                .parent
                .and_then(|at| record.get(at..at + 2))
                .map_or(-1, |b| i32::from(i16::from_le_bytes([b[0], b[1]]))),
            archive: 0,
            inside: 0,
            marks: 0,
            tint: self.tint.and_then(|at| u32_at(record, at)).map_or(0, |t| t.min(255) as u8),
            set: 0,
            room: 0,
        })
    }
}

/// The placements of the directory whose system segment is `system`;
/// `None` if it has no type of entities or no block of them.
pub fn placements(system: &[u8]) -> Option<Map> {
    let structs = schema::structs_in(system)?;
    let entity = structs.iter().find(|s| s.name == schema::hash(ENTITY))?;
    let fields = Fields::of(entity)?;
    let blocks = image::blocks_in(system)?;
    let extensions = crate::marks::Extensions::of(&structs);
    let mut out = Map::default();
    for block in blocks.iter().filter(|b| b.segment == Segment::System) {
        if block.kind != entity.name || fields.size == 0 {
            continue;
        }
        let bytes = system.get(block.offset..block.offset + block.size as usize)?;
        for (n, record) in bytes.chunks_exact(fields.size).enumerate() {
            let ordinal = out.placements.len() as u32;
            if let Some(mut p) = fields.read(record, ordinal) {
                let at = block.offset + n * fields.size;
                p.marks = fields.extensions.map_or(0, |e| extensions.marks(system, at + e));
                out.placements.push(p);
            }
        }
    }
    if let Some(map) = structs.iter().find(|s| s.name == schema::hash(MAP)) {
        let root = blocks.iter().find(|b| b.kind == map.name && b.segment == Segment::System);
        out.world = root.is_some();
        let corner = |name: &str| {
            let at = root?.offset + map.offset(name, kind::VEC3_PADDED)?;
            vec3_at(system, at)
        };
        out.extents = corner("entitiesExtentsMin").zip(corner("entitiesExtentsMax"));
    }
    (!out.placements.is_empty() || out.world).then_some(out)
}

/// The types that define what a model's name stands for: its box, its
/// default draw distance.
const DEFINITIONS: [&str; 3] = crate::marks::DEFINITIONS;

/// A model an image holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelEntry {
    /// The hash it is placed by.
    pub name: u32,
    /// The item its image starts at.
    pub item: u32,
    pub root: Root,
    /// Where the drawable lies in the image's system segment.
    pub at: u32,
    /// The sphere about it and the corners of its box, in its own space.
    pub sphere: [f32; 4],
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// Which archive of a [`World`] of several its image is in.
    pub archive: u8,
}

/// What a pass over an archive counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Directories with entities: maps of the world, and others.
    pub maps: u64,
    pub other_directories: u64,
    /// Entities of the directories that are no maps (left out).
    pub other_entities: u64,
    /// Images with models, by their root: drawables, fragments,
    /// dictionaries.
    pub images: [u64; 3],
    /// Images of pages that are none of them.
    pub other_images: u64,
    /// Payloads that could not be read.
    pub unreadable: u64,
}

/// The index of one archive, as kept on disk.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Index {
    pub file_size: u64,
    pub modified: u64,
    /// The item the pass goes on at; the number of items once complete.
    pub resume: u64,
    pub items: u64,
    pub counts: Counts,
    pub placements: Vec<Placement>,
    pub models: Vec<ModelEntry>,
    /// The archetypes defined: default draw distances, hours, extensions.
    pub archetypes: Vec<crate::marks::Archetype>,
    /// The scenario points placed in the world.
    pub points: Vec<crate::marks::Point>,
    /// The maps' instances of interiors, in the world (not kept in the
    /// file: the interiors' own index has them), and how they placed
    /// the interiors' entities, which are among `placements`.
    pub instances: Vec<Placement>,
    pub interiors: crate::interior::Placed,
    /// Per instance of `instances`: its optional sets (not kept in the
    /// file either).
    pub instance_sets: Vec<crate::interior::InstanceSets>,
    /// The rooms and portals of the interiors placed, by the interiors'
    /// names (not kept in the file either).
    pub layouts: crate::rooms::Layouts,
}

impl Index {
    pub fn complete(&self) -> bool {
        self.resume >= self.items
    }
}

pub(crate) const MAGIC: &[u8; 8] = b"VVWORLD4";
const HEADER: usize = 128;
pub(crate) const RECORD: usize = 80;
const PLACEMENT: u8 = 1;
const MODEL: u8 = 2;
const ARCHETYPE: u8 = 3;
const POINT: u8 = 4;

pub(crate) fn placement_bytes(p: &Placement) -> [u8; RECORD] {
    let mut out = [0u8; RECORD];
    out[0] = PLACEMENT;
    out[1] = p.level;
    out[2..4].copy_from_slice(&p.marks.to_le_bytes());
    let floats = p
        .position
        .iter()
        .chain(&p.rotation)
        .chain(&p.scale)
        .chain([&p.distance, &p.child_distance]);
    for (i, v) in floats.enumerate() {
        out[4 + 4 * i..8 + 4 * i].copy_from_slice(&v.to_le_bytes());
    }
    let words = [p.model, p.flags, p.item, p.ordinal, p.children, p.parent as u32];
    for (i, v) in words.iter().enumerate() {
        out[48 + 4 * i..52 + 4 * i].copy_from_slice(&v.to_le_bytes());
    }
    out[72] = p.tint;
    out[73] = p.set;
    out[74..76].copy_from_slice(&p.room.to_le_bytes());
    out
}

fn archetype_bytes(a: &crate::marks::Archetype) -> [u8; RECORD] {
    let mut out = [0u8; RECORD];
    out[0] = ARCHETYPE;
    out[1] = a.kind;
    out[2..4].copy_from_slice(&a.marks.to_le_bytes());
    out[4..8].copy_from_slice(&a.name.to_le_bytes());
    out[8..12].copy_from_slice(&a.distance.to_le_bytes());
    out[12..16].copy_from_slice(&a.hours.to_le_bytes());
    out
}

fn point_bytes(p: &crate::marks::Point) -> [u8; RECORD] {
    let mut out = [0u8; RECORD];
    out[0] = POINT;
    let words = [p.position[0].to_bits(), p.position[1].to_bits(), p.position[2].to_bits(), p.heading.to_bits(), p.scenario, p.hours, p.item];
    for (i, v) in words.iter().enumerate() {
        out[4 + 4 * i..8 + 4 * i].copy_from_slice(&v.to_le_bytes());
    }
    out
}

fn model_bytes(m: &ModelEntry) -> [u8; RECORD] {
    let mut out = [0u8; RECORD];
    out[0] = MODEL;
    out[1] = match m.root {
        Root::Drawable => 0,
        Root::Fragment => 1,
        Root::Dictionary => 2,
    };
    for (i, v) in [m.name, m.item, m.at].iter().enumerate() {
        out[4 + 4 * i..8 + 4 * i].copy_from_slice(&v.to_le_bytes());
    }
    let floats = m.sphere.iter().chain(&m.low).chain(&m.high);
    for (i, v) in floats.enumerate() {
        out[16 + 4 * i..20 + 4 * i].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// The placement a record of [`placement_bytes`] holds.
pub(crate) fn placement_of(r: &[u8]) -> Option<Placement> {
    let float = |at: usize| f32_at(r, at);
    let word = |at: usize| u32_at(r, at);
    Some(Placement {
        position: [float(4)?, float(8)?, float(12)?],
        rotation: [float(16)?, float(20)?, float(24)?, float(28)?],
        scale: [float(32)?, float(36)?],
        distance: float(40)?,
        child_distance: float(44)?,
        model: word(48)?,
        flags: word(52)?,
        item: word(56)?,
        ordinal: word(60)?,
        children: word(64)?,
        parent: word(68)? as i32,
        level: *r.get(1)?,
        archive: 0,
        inside: 0,
        marks: u16::from_le_bytes([*r.get(2)?, *r.get(3)?]),
        tint: r.get(72).copied().unwrap_or(0),
        set: r.get(73).copied().unwrap_or(0),
        room: u16::from_le_bytes([r.get(74).copied().unwrap_or(0), r.get(75).copied().unwrap_or(0)]),
    })
}

fn record(index: &mut Index, r: &[u8]) -> Option<()> {
    let float = |at: usize| f32_at(r, at);
    let word = |at: usize| u32_at(r, at);
    match r[0] {
        PLACEMENT => index.placements.push(placement_of(r)?),
        ARCHETYPE => index.archetypes.push(crate::marks::Archetype {
            name: word(4)?,
            distance: float(8)?,
            hours: word(12)?,
            kind: r[1],
            marks: u16::from_le_bytes([r[2], r[3]]),
        }),
        POINT => index.points.push(crate::marks::Point {
            position: [float(4)?, float(8)?, float(12)?],
            heading: float(16)?,
            scenario: word(20)?,
            hours: word(24)?,
            item: word(28)?,
            archive: 0,
        }),
        MODEL => index.models.push(ModelEntry {
            name: word(4)?,
            item: word(8)?,
            at: word(12)?,
            root: match r[1] {
                0 => Root::Drawable,
                1 => Root::Fragment,
                2 => Root::Dictionary,
                _ => return None,
            },
            sphere: [float(16)?, float(20)?, float(24)?, float(28)?],
            low: [float(32)?, float(36)?, float(40)?],
            high: [float(44)?, float(48)?, float(52)?],
            archive: 0,
        }),
        _ => return None,
    }
    Some(())
}

fn counts_words(c: &Counts) -> [u64; 8] {
    [
        c.maps,
        c.other_directories,
        c.other_entities,
        c.images[0],
        c.images[1],
        c.images[2],
        c.other_images,
        c.unreadable,
    ]
}

/// Where the world index of `archive` is kept under `cache`: beside the
/// scan's index.
pub fn index_path(cache: &Path, archive: &Path) -> PathBuf {
    crate::cachekey::archive_file(cache, archive, "world")
}

/// The world index kept for `archive`, if it is of the file as it is now
/// and of a list of `items` payloads.
pub fn load(cache: &Path, archive: &Path, items: usize) -> Result<Option<Index>, Error> {
    let Ok(mut file) = std::fs::File::open(index_path(cache, archive)) else {
        return Ok(None);
    };
    let mut header = [0u8; HEADER];
    if file.read_exact(&mut header).is_err() || &header[..8] != MAGIC {
        return Ok(None);
    }
    let word = |n: usize| u64::from_le_bytes(std::array::from_fn(|i| header[8 + 8 * n + i]));
    let meta = std::fs::metadata(archive)?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    if (word(0), word(1), word(3)) != (meta.len(), modified, items as u64) {
        return Ok(None);
    }
    let mut index = Index {
        file_size: word(0),
        modified: word(1),
        resume: word(2),
        items: word(3),
        counts: Counts {
            maps: word(5),
            other_directories: word(6),
            other_entities: word(7),
            images: [word(8), word(9), word(10)],
            other_images: word(11),
            unreadable: word(12),
        },
        ..Index::default()
    };
    let mut records = Vec::new();
    file.take(word(4).saturating_mul(RECORD as u64))
        .read_to_end(&mut records)?;
    if records.len() as u64 != word(4) * RECORD as u64 {
        return Ok(None);
    }
    for r in records.chunks_exact(RECORD) {
        if record(&mut index, r).is_none() {
            return Ok(None);
        }
    }
    Ok(Some(index))
}

/// Writes the records after the first `kept` of each kind, then the
/// header: the file stays an index of what its header counts.
fn save(path: &Path, index: &Index, kept: (usize, usize, usize, usize)) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    file.seek(SeekFrom::Start((HEADER + (kept.0 + kept.1 + kept.2 + kept.3) * RECORD) as u64))?;
    let mut records = Vec::new();
    for p in &index.placements[kept.0..] {
        records.extend_from_slice(&placement_bytes(p));
    }
    for m in &index.models[kept.1..] {
        records.extend_from_slice(&model_bytes(m));
    }
    for a in &index.archetypes[kept.2..] {
        records.extend_from_slice(&archetype_bytes(a));
    }
    for p in &index.points[kept.3..] {
        records.extend_from_slice(&point_bytes(p));
    }
    file.write_all(&records)?;
    let mut header = MAGIC.to_vec();
    let count = (index.placements.len() + index.models.len() + index.archetypes.len() + index.points.len()) as u64;
    for word in [index.file_size, index.modified, index.resume, index.items, count] {
        header.extend_from_slice(&word.to_le_bytes());
    }
    for word in counts_words(&index.counts) {
        header.extend_from_slice(&word.to_le_bytes());
    }
    header.resize(HEADER, 0);
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header)
}

/// Looks at the payload at `at` and adds what it holds to `index`.
fn visit(bytes: &[u8], items: &[Item], at: usize, index: &mut Index) -> Result<(), Error> {
    let item = &items[at];
    match item.kind {
        Kind::Directory if item.packed => {
            // The first page tells whether it is worth loading whole.
            let first = scan::streams(
                bytes,
                &Item {
                    count: 1,
                    ..*item
                },
            )?;
            let first = first.first().map_or(&[][..], Vec::as_slice);
            if has_entities(first) == Some(false) {
                return Ok(());
            }
            let Some(system) = image::load_system(bytes, items, at)? else {
                return Ok(());
            };
            add_directory(&system, at, index);
        }
        Kind::Pages if item.packed => {
            let Some(system) = image::load_system(bytes, items, at)? else {
                index.counts.other_images += 1;
                return Ok(());
            };
            let Some(found) = model::read(&system) else {
                index.counts.other_images += 1;
                return Ok(());
            };
            index.counts.images[match found.root {
                Root::Drawable => 0,
                Root::Fragment => 1,
                Root::Dictionary => 2,
            }] += 1;
            index.models.extend(found.drawables.iter().map(|(name, d)| ModelEntry {
                name: *name,
                item: at as u32,
                root: found.root,
                at: d.at as u32,
                sphere: d.sphere,
                low: d.low,
                high: d.high,
                archive: 0,
            }));
        }
        _ => {}
    }
    Ok(())
}

/// Adds what the system segment of the directory at item `at` holds of
/// the world (archetypes, scenario points, a map's placements) to `index`.
pub(crate) fn add_directory(system: &[u8], at: usize, index: &mut Index) {
    index.archetypes.extend(crate::marks::archetypes(system));
    index.points.extend(crate::marks::points(system).into_iter().map(|p| crate::marks::Point { item: at as u32, ..p }));
    let Some(map) = placements(system) else {
        return;
    };
    if map.world {
        index.counts.maps += 1;
        index.placements.extend(map.placements.iter().map(|p| Placement { item: at as u32, ..*p }));
    } else {
        index.counts.other_directories += 1;
        index.counts.other_entities += map.placements.len() as u64;
    }
}

/// Items looked at between two saves of the index.
const SAVE_EVERY: usize = 50_000;
/// Items looked at between two calls of `progress`.
const TELL_EVERY: usize = 2_000;

/// Builds the world index of `archive` (its bytes are `bytes`, its
/// payloads `items`), going on from the one kept under `cache` if there
/// is one, and keeps the result there. `progress` hears how many items
/// are done and how many placements and models are found, and stops the
/// pass by returning `false` (what is done so far is kept).
pub fn build(
    cache: &Path,
    archive: &Path,
    bytes: &[u8],
    items: &[Item],
    mut progress: impl FnMut(usize, &Index) -> bool,
) -> Result<Index, Error> {
    std::fs::create_dir_all(cache)?;
    let path = index_path(cache, archive);
    let mut index = match load(cache, archive, items.len())? {
        Some(index) => index,
        None => {
            // A file of another archive or another list: start over.
            let _ = std::fs::remove_file(&path);
            let meta = std::fs::metadata(archive)?;
            Index {
                file_size: meta.len(),
                modified: meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs()),
                items: items.len() as u64,
                ..Index::default()
            }
        }
    };
    let lengths = |i: &Index| (i.placements.len(), i.models.len(), i.archetypes.len(), i.points.len());
    let mut kept = lengths(&index);
    let mut at = index.resume as usize;
    while at < items.len() {
        let stop = (at + TELL_EVERY).min(items.len());
        for i in at..stop {
            if visit(bytes, items, i, &mut index).is_err() {
                index.counts.unreadable += 1;
            }
        }
        at = stop;
        index.resume = at as u64;
        let go_on = progress(at, &index);
        if at % SAVE_EVERY < TELL_EVERY || !go_on || at == items.len() {
            save(&path, &index, kept)?;
            kept = lengths(&index);
        }
        if !go_on {
            break;
        }
    }
    Ok(index)
}

/// One archive of a world: its file and the list of its payloads.
pub struct Archive {
    pub path: PathBuf,
    pub file: crate::map::Mapped,
    pub items: Vec<Item>,
}

/// A world opened: the archives that hold maps or models, and their
/// placements and models as one.
pub struct Opened {
    pub archives: Vec<Archive>,
    pub world: World,
    /// Archives left out because their scan is not complete.
    pub unscanned: Vec<PathBuf>,
}

/// Opens the world of `path`: of one archive, or of every archive under
/// a folder, the placements of each joined to the models of all. An
/// archive's index is read from `cache` or built there; `progress` hears
/// which archive is being built and how far (items done, items), and
/// stops by returning `false`.
pub fn open(
    cache: &Path,
    path: &Path,
    mut progress: impl FnMut(&Path, usize, usize) -> bool,
) -> Result<Opened, Error> {
    let files = if path.is_dir() {
        crate::stats::files(path)?
    } else {
        vec![path.to_path_buf()]
    };
    let mut out = Opened {
        archives: Vec::new(),
        world: World::new(Index::default()),
        unscanned: Vec::new(),
    };
    let mut indexes = Vec::new();
    let mut inners = Vec::new();
    let mut stores = Vec::new();
    let mut grasses = Vec::new();
    for file in files {
        if crate::Kind::of_file(&file)? != crate::Kind::Archive {
            continue;
        }
        let Some(scanned) = scan::load(cache, &file)?.filter(scan::Index::complete) else {
            out.unscanned.push(file);
            continue;
        };
        let mapped = crate::map::Mapped::open(&file)?;
        let mut index = match load(cache, &file, scanned.items.len())? {
            Some(index) if index.complete() => index,
            _ => build(cache, &file, mapped.bytes(), &scanned.items, |done, _| {
                progress(&file, done, scanned.items.len())
            })?,
        };
        if !index.complete() {
            return Err(Error::Unsupported("the world index was stopped".into()));
        }
        let mut inner = match crate::interior::load(cache, &file, scanned.items.len())? {
            Some(inner) => inner,
            None => crate::interior::build(cache, &file, mapped.bytes(), &scanned.items, |done| {
                progress(&file, done, scanned.items.len())
            })?
            .ok_or_else(|| Error::Unsupported("the pass over the interiors was stopped".into()))?,
        };
        // Directories the scan cannot load, through the native tables.
        crate::sealed::add(cache, &file, mapped.bytes(), &scanned.items, &mut index, &mut inner, &mut |done| progress(&file, done, scanned.items.len()))?;
        let props = match crate::instanced::load(cache, &file, scanned.items.len())? {
            Some(props) => props,
            None => crate::instanced::build(cache, &file, mapped.bytes(), &scanned.items, |done| progress(&file, done, scanned.items.len()))?
                .ok_or_else(|| Error::Unsupported("the pass over the lists of props was stopped".into()))?,
        };
        let grass = match crate::grass::load(cache, &file, &scanned.items)? {
            Some(grass) => grass,
            None => crate::grass::build(cache, &file, mapped.bytes(), &scanned.items, |done| progress(&file, done, scanned.items.len()))?
                .ok_or_else(|| Error::Unsupported("the pass over the lists of grass was stopped".into()))?,
        };
        if !grass.lists().is_empty() {
            grasses.push(grass);
        }
        // An archive without maps, models, interiors and props has
        // nothing to draw.
        if index.placements.is_empty() && index.models.is_empty() && inner.interiors.is_empty() && props.lists().is_empty() {
            continue;
        }
        if !props.lists().is_empty() {
            stores.push(props.in_archive(out.archives.len() as u8));
        }
        indexes.push(index);
        inners.push(inner);
        out.archives.push(Archive {
            path: file,
            file: mapped,
            items: scanned.items,
        });
    }
    let mut index = World::merged(indexes).index;
    let (instances, entities, placed, sets, layouts) = crate::interior::placed(&inners);
    index.layouts = layouts;
    index.placements.extend(entities);
    index.instances = instances;
    index.interiors = placed;
    index.instance_sets = sets;
    out.world = World::new(index);
    out.world.props = stores;
    out.world.grass = grasses;
    out.world.water = crate::water::find(cache, out.archives.iter().map(|a| (a.path.as_path(), a.file.bytes(), a.items.as_slice())));
    // The maps' links between levels of detail.
    let mut maps = Vec::new();
    for archive in &out.archives {
        let found = crate::lod::maps(cache, archive, &mut |done| progress(&archive.path, done, archive.items.len()))?;
        maps.push(found.ok_or_else(|| Error::Unsupported("the pass over the maps was stopped".into()))?);
    }
    crate::lod::link(&mut out.world, &maps);
    Ok(out)
}

/// The side of a cell of the grid placements are looked up by, in the
/// world's units (metres).
const CELL: f32 = 128.0;

/// An index ready to be asked: models by the hash of their name,
/// placements by where they stand.
pub struct World {
    pub index: Index,
    /// The models' numbers, in the order of their names' hashes.
    by_name: Vec<u32>,
    /// The placements' numbers in the order of their cells, and where
    /// each cell's start in that order.
    by_cell: Vec<u32>,
    cells: std::collections::HashMap<(i32, i32), std::ops::Range<u32>>,
    /// Default draw distances by model, and per level of detail the
    /// middle one of the distances its placements state themselves.
    defaults: std::collections::HashMap<u32, f32>,
    by_level: [f32; 8],
    /// The first archetype of each name, by its number.
    archetypes: std::collections::HashMap<u32, u32>,
    /// The props the archives' instance lists scatter (`instanced.rs`).
    pub props: Vec<crate::instanced::Store>,
    /// The grass the archives' grass lists place (`grass.rs`).
    pub grass: Vec<crate::grass::Store>,
    /// The level's water quads (`water.rs`).
    pub water: crate::water::Water,
    /// The optional sets chosen per interior instance (its `inside`
    /// number; bits by set number), where one was chosen: the others show
    /// their defaults ([`World::sets_shown`]).
    chosen_sets: std::sync::Mutex<std::collections::HashMap<u32, u64>>,
    /// Each placement's coarser stand-in, a placement or an instance list
    /// (`lod::StandIn`, kept as a word; [`crate::lod::NONE`] for none);
    /// empty where they were not found (`lod.rs`).
    pub stand_ins: Vec<u32>,
}

fn cell(position: [f32; 3]) -> (i32, i32) {
    (
        (position[0] / CELL).floor() as i32,
        (position[1] / CELL).floor() as i32,
    )
}

impl World {
    pub fn new(index: Index) -> World {
        let mut by_name: Vec<u32> = (0..index.models.len() as u32).collect();
        by_name.sort_by_key(|&i| (index.models[i as usize].name, i));
        let mut by_cell: Vec<u32> = (0..index.placements.len() as u32).collect();
        by_cell.sort_by_key(|&i| (cell(index.placements[i as usize].position), i));
        let mut cells = std::collections::HashMap::new();
        let mut start = 0;
        while start < by_cell.len() {
            let key = cell(index.placements[by_cell[start] as usize].position);
            let run = by_cell[start..]
                .iter()
                .take_while(|&&i| cell(index.placements[i as usize].position) == key)
                .count();
            cells.insert(key, start as u32..(start + run) as u32);
            start += run;
        }
        let defaults = index.archetypes.iter().filter(|a| a.distance > 0.0).map(|a| (a.name, a.distance)).collect();
        let mut archetypes = std::collections::HashMap::new();
        for (n, a) in index.archetypes.iter().enumerate() {
            archetypes.entry(a.name).or_insert(n as u32);
        }
        let by_level = std::array::from_fn(|level| {
            let mut stated: Vec<f32> = index
                .placements
                .iter()
                .filter(|p| usize::from(p.level) == level && p.distance > 0.0)
                .map(|p| p.distance)
                .collect();
            stated.sort_by(f32::total_cmp);
            stated.get(stated.len() / 2).copied().unwrap_or(f32::MAX)
        });
        World {
            index,
            by_name,
            by_cell,
            cells,
            defaults,
            by_level,
            archetypes,
            props: Vec::new(),
            grass: Vec::new(),
            water: crate::water::Water::default(),
            chosen_sets: Default::default(),
            stand_ins: Vec::new(),
        }
    }

    /// The optional sets of the interior instance `inside` (as a
    /// placement's `inside` names it, from 1).
    pub fn instance_sets(&self, inside: u32) -> Option<&crate::interior::InstanceSets> {
        self.index.instance_sets.get(inside.checked_sub(1)? as usize)
    }

    /// The sets the instance `inside` shows, as bits by set number: those
    /// chosen, else its defaults (the sets it names, else the first).
    pub fn sets_shown(&self, inside: u32) -> u64 {
        let chosen = self.chosen_sets.lock().ok().and_then(|c| c.get(&inside).copied());
        chosen.unwrap_or_else(|| self.instance_sets(inside).map_or(0, crate::interior::InstanceSets::default_mask))
    }

    /// Shows the sets `mask` of the instance `inside`.
    pub fn show_sets(&self, inside: u32, mask: u64) {
        if let Ok(mut chosen) = self.chosen_sets.lock() {
            chosen.insert(inside, mask);
        }
    }

    /// Whether `p` is drawn as far as optional sets go: not of a set, or
    /// of one its instance shows.
    pub fn set_shown(&self, p: &Placement) -> bool {
        p.set == 0 || p.inside == 0 || (self.sets_shown(p.inside) >> (p.set - 1)) & 1 == 1
    }

    /// The archetype a placement's model hash names, if one is defined.
    pub fn archetype(&self, name: u32) -> Option<&crate::marks::Archetype> {
        self.archetypes.get(&name).map(|&n| &self.index.archetypes[n as usize])
    }

    /// One world of several archives' indexes: placements and models of
    /// all, each marked with its archive's number in `indexes`.
    pub fn merged(indexes: Vec<Index>) -> World {
        let mut all = Index::default();
        for (n, index) in indexes.into_iter().enumerate() {
            let archive = n as u8;
            all.placements
                .extend(index.placements.into_iter().map(|p| Placement { archive, ..p }));
            all.models
                .extend(index.models.into_iter().map(|m| ModelEntry { archive, ..m }));
            all.archetypes.extend(index.archetypes);
            all.points
                .extend(index.points.into_iter().map(|p| crate::marks::Point { archive, ..p }));
            let c = &index.counts;
            all.counts.maps += c.maps;
            all.counts.other_directories += c.other_directories;
            all.counts.other_entities += c.other_entities;
            all.counts.other_images += c.other_images;
            all.counts.unreadable += c.unreadable;
            for (sum, n) in all.counts.images.iter_mut().zip(c.images) {
                *sum += n;
            }
        }
        World::new(all)
    }

    /// How far a placement is drawn: what it states, else its model's
    /// default, else what is usual for its level of detail.
    pub fn distance(&self, p: &Placement) -> f32 {
        if p.distance > 0.0 {
            return p.distance;
        }
        let default = self.defaults.get(&p.model).copied();
        default.unwrap_or(self.by_level[usize::from(p.level).min(7)])
    }

    /// Whether a placement is drawn seen from `distance` away: nearer
    /// than its draw distance, and not so near that its finer stand-ins
    /// are drawn for it.
    pub fn shown(&self, p: &Placement, distance: f32) -> bool {
        self.shown_with(p, distance, 0.0)
    }

    /// The same with its range made wider by the share `slack` at both
    /// ends.
    pub fn shown_with(&self, p: &Placement, distance: f32, slack: f32) -> bool {
        let from = if p.children > 0 { p.child_distance } else { 0.0 };
        distance >= from * (1.0 - slack) && distance < self.distance(p) * (1.0 + slack)
    }

    /// The models known by the hash `name` (as a rule one).
    pub fn models(&self, name: u32) -> impl Iterator<Item = &ModelEntry> {
        let models = &self.index.models;
        let start = self.by_name.partition_point(|&i| models[i as usize].name < name);
        self.by_name[start..]
            .iter()
            .map(move |&i| &models[i as usize])
            .take_while(move |m| m.name == name)
    }

    /// The model a placement names: the first of its hash.
    pub fn model(&self, name: u32) -> Option<&ModelEntry> {
        self.models(name).next()
    }

    /// The numbers of the placements within `radius` of `centre`, seen
    /// from above.
    pub fn within(&self, centre: [f32; 2], radius: f32) -> Vec<u32> {
        let low = cell([centre[0] - radius, centre[1] - radius, 0.0]);
        let high = cell([centre[0] + radius, centre[1] + radius, 0.0]);
        let mut out = Vec::new();
        for x in low.0..=high.0 {
            for y in low.1..=high.1 {
                let Some(range) = self.cells.get(&(x, y)) else {
                    continue;
                };
                for &i in &self.by_cell[range.start as usize..range.end as usize] {
                    let p = self.index.placements[i as usize].position;
                    let (dx, dy) = (p[0] - centre[0], p[1] - centre[1]);
                    if dx * dx + dy * dy <= radius * radius {
                        out.push(i);
                    }
                }
            }
        }
        out
    }

    /// Calls `each` with the number of every placement that stands in
    /// the box from `low` to `high`, seen from above (a placement in a
    /// cell the box reaches into, just outside, may be given too).
    pub fn in_box(&self, low: [f32; 2], high: [f32; 2], mut each: impl FnMut(u32)) {
        let from = cell([low[0], low[1], 0.0]);
        let to = cell([high[0], high[1], 0.0]);
        if (i64::from(to.0) - i64::from(from.0) + 1) * (i64::from(to.1) - i64::from(from.1) + 1) > self.cells.len() as i64 {
            // Larger than the world: every cell once.
            for range in self.cells.values() {
                self.by_cell[range.start as usize..range.end as usize].iter().for_each(|&i| each(i));
            }
            return;
        }
        for x in from.0..=to.0 {
            for y in from.1..=to.1 {
                if let Some(range) = self.cells.get(&(x, y)) {
                    self.by_cell[range.start as usize..range.end as usize].iter().for_each(|&i| each(i));
                }
            }
        }
    }

    /// The box all placements stand in, seen from above: its lowest and
    /// highest corner.
    pub fn extent(&self) -> ([f32; 2], [f32; 2]) {
        let mut low = [f32::MAX; 2];
        let mut high = [f32::MIN; 2];
        for p in &self.index.placements {
            for a in 0..2 {
                low[a] = low[a].min(p.position[a]);
                high[a] = high[a].max(p.position[a]);
            }
        }
        (low, high)
    }

    /// How the placements find their models: (placements, those whose
    /// hash names a model, those whose hash names exactly one), then the
    /// same three for the distinct hashes.
    pub fn joined(&self, levels: &[u8]) -> [u64; 6] {
        let mut out = [0u64; 6];
        let mut seen = std::collections::HashSet::new();
        for p in &self.index.placements {
            if !levels.is_empty() && !levels.contains(&p.level) {
                continue;
            }
            let found = self.models(p.model).take(2).count();
            let new = seen.insert(p.model);
            for (n, hit) in [true, found > 0, found == 1].into_iter().enumerate() {
                out[n] += u64::from(hit);
                out[3 + n] += u64::from(hit && new);
            }
        }
        out
    }
}

/// The placements seen from above, north up: a dot each, darker where
/// more stand.
#[derive(Debug, Clone, PartialEq)]
pub struct Overview {
    pub image: crate::pixels::Image,
    /// The world's x and y at the picture's upper left corner, and world
    /// units per pixel.
    pub west: f32,
    pub north: f32,
    pub per_pixel: f32,
}

impl Overview {
    /// `side` is the picture's larger side in pixels.
    pub fn new(world: &World, side: u32) -> Overview {
        let (mut low, mut high) = world.extent();
        if world.index.placements.is_empty() {
            (low, high) = ([0.0; 2], [1.0; 2]);
        }
        let span = (high[0] - low[0]).max(high[1] - low[1]).max(1.0);
        let per_pixel = span / (side.max(2) - 1) as f32;
        let width = ((high[0] - low[0]) / per_pixel) as u32 + 1;
        let height = ((high[1] - low[1]) / per_pixel) as u32 + 1;
        let mut out = Overview {
            image: crate::pixels::Image {
                width,
                height,
                rgba: Vec::new(),
            },
            west: low[0],
            north: high[1],
            per_pixel,
        };
        let mut counts = vec![0u32; (width * height) as usize];
        for p in &world.index.placements {
            let (x, y) = out.pixel([p.position[0], p.position[1]]);
            let (x, y) = (x.clamp(0.0, (width - 1) as f32), y.clamp(0.0, (height - 1) as f32));
            counts[y as usize * width as usize + x as usize] += 1;
        }
        out.image.rgba = counts
            .iter()
            .flat_map(|&n| {
                // Nothing white; one placement already a clear dot.
                let v = if n == 0 {
                    255
                } else {
                    (150.0 - 150.0 * (n as f32).ln() / 6.0).clamp(0.0, 150.0) as u8
                };
                [v, v, v.saturating_add(20), 255]
            })
            .collect();
        out
    }

    /// Where a place of the world lies in the picture, in pixels.
    pub fn pixel(&self, place: [f32; 2]) -> (f32, f32) {
        (
            (place[0] - self.west) / self.per_pixel,
            (self.north - place[1]) / self.per_pixel,
        )
    }

    /// The place of the world at a pixel of the picture.
    pub fn place(&self, pixel: (f32, f32)) -> [f32; 2] {
        [
            self.west + pixel.0 * self.per_pixel,
            self.north - pixel.1 * self.per_pixel,
        ]
    }
}

/// Made-up maps and archives for tests.
#[cfg(test)]
pub(crate) mod synthetic {
    use super::*;
    use crate::model::synthetic::Builder;
    use crate::schema::{hash, synthetic_directory};
    use crate::synthetic::zlib_stored;

    pub(crate) fn entity(position: [f32; 3], rotation: [f32; 4], scale: [f32; 2], model: u32, level: u8) -> Vec<u8> {
        let mut out = vec![0u8; 0x50];
        for (i, v) in rotation.iter().enumerate() {
            out[0x10 + 4 * i..0x14 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in position.iter().enumerate() {
            out[0x24 + 4 * i..0x28 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        out[0x30..0x34].copy_from_slice(&model.to_le_bytes());
        out[0x34..0x38].copy_from_slice(&scale[0].to_le_bytes());
        out[0x38..0x3c].copy_from_slice(&scale[1].to_le_bytes());
        out[0x40] = level;
        out
    }

    /// A map's directory: a root with extents and a block of entities.
    pub(crate) fn map(entities: &[Vec<u8>], world: bool) -> Vec<u8> {
        let entity_type = (
            hash(ENTITY),
            0x50,
            vec![
                (hash("rotation"), 0x10, kind::QUATERNION),
                (hash("position"), 0x24, kind::VEC3),
                (hash("archetypeName"), 0x30, kind::NAME),
                (hash("scaleXY"), 0x34, kind::F32),
                (hash("scaleZ"), 0x38, kind::F32),
                (hash("lodLevel"), 0x40, kind::ENUM8),
            ],
        );
        let map_type = (
            hash(MAP),
            0x40,
            vec![
                (hash("entitiesExtentsMin"), 0x10, kind::VEC3_PADDED),
                (hash("entitiesExtentsMax"), 0x20, kind::VEC3_PADDED),
            ],
        );
        let mut root = vec![0u8; 0x40];
        for (i, v) in [-1.0f32, -2.0, -3.0, 0.0, 4.0, 5.0, 6.0].iter().enumerate() {
            root[0x10 + 4 * i..0x14 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        let mut blocks = vec![(hash(ENTITY), entities.concat())];
        if world {
            blocks.insert(0, (hash(MAP), root));
        }
        synthetic_directory(&[map_type, entity_type], &blocks)
    }


    /// An archive of a map and two model images; its items.
    pub(crate) fn archive() -> (Vec<u8>, Vec<Item>) {
        let entities = [
            entity([10.0, 20.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], hash("house"), 0),
            entity([300.0, 20.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], hash("house"), 0),
            entity([12.0, 22.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], hash("missing"), 1),
        ];
        let image = {
            let mut b = Builder::default();
            let root = b.reserve(0xb0);
            let m = b.material(1, &[]);
            let block = crate::mesh::tests::block_with(
                &[[0, 0, 0], [8, 0, 0], [0, 8, 0]],
                2,
                &[[0.0, 0.0, 1.0]; 3],
                &[[0.0, 0.0]; 3],
            );
            let group = crate::mesh::tests::group_bytes(&[(&[0, 1, 2], &[[0, 1, 2]])]);
            b.drawable(root, "House.#dr", &[m], &[&[(block, group, 0)]]);
            b.finish()
        };
        let pages = [
            (map(&entities, true), Kind::Directory),
            (image.system.clone(), Kind::Pages),
            (image.graphics.clone(), Kind::Binary),
            (vec![0x55u8; 0x40], Kind::Binary),
        ];
        let mut bytes = vec![0u8; 32];
        let mut items = Vec::new();
        for (page, kind) in &pages {
            bytes.resize(bytes.len().next_multiple_of(16), 0);
            let offset = bytes.len() as u64;
            bytes.extend(zlib_stored(page));
            items.push(Item {
                offset,
                size: bytes.len() as u64 - offset,
                unpacked: page.len() as u64,
                count: 1,
                kind: *kind,
                packed: true,
                head: [0; 8],
            });
        }
        (bytes, items)
    }
}

#[cfg(test)]
mod tests {
    use super::synthetic::{archive, entity, map};
    use super::*;
    use crate::schema::{hash, synthetic_directory};

    #[test]
    fn a_placement_keeps_its_tint_in_its_index_record() {
        let p = Placement {
            position: [1.0, 2.0, 3.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            model: 7,
            flags: 0,
            distance: 100.0,
            level: 0,
            item: 4,
            ordinal: 2,
            children: 0,
            child_distance: 0.0,
            parent: -1,
            archive: 0,
            inside: 0,
            marks: 0,
            tint: 5,
            set: 0,
            room: 0,
        };
        let back = placement_of(&placement_bytes(&p)).unwrap();
        assert_eq!(back.tint, 5);
        assert_eq!(back, p);
    }

    #[test]
    fn a_map_gives_its_placements_by_the_members_names() {
        let quarter = std::f32::consts::FRAC_1_SQRT_2;
        let entities = [
            entity([10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], 0xAAAA, 0),
            // Stored: a quarter turn about z clockwise seen from above, so
            // the model is drawn turned counter-clockwise.
            entity([0.0, 0.0, 0.0], [0.0, 0.0, -quarter, quarter], [2.0, 3.0], 0xBBBB, 5),
        ];
        let found = placements(&map(&entities, true)).unwrap();
        assert!(found.world);
        assert_eq!(found.extents, Some(([-1.0, -2.0, -3.0], [4.0, 5.0, 6.0])));
        assert_eq!(found.placements.len(), 2);
        let (first, second) = (found.placements[0], found.placements[1]);
        assert_eq!((first.position, first.model, first.level), ([10.0, 20.0, 30.0], 0xAAAA, 0));
        assert_eq!((second.scale, second.level, second.ordinal), ([2.0, 3.0], 5, 1));
        assert_eq!(first.place([1.0, 2.0, 3.0]), [11.0, 22.0, 33.0]);
        // The stored turn takes x to -y; its inverse takes x to y.
        let placed = second.place([1.0, 0.0, 1.0]);
        assert!((placed[0]).abs() < 1e-5 && (placed[1] - 2.0).abs() < 1e-5, "{placed:?}");
        assert!((placed[2] - 3.0).abs() < 1e-5);

        // Entities without a map's root are in a space of their own.
        let group = placements(&map(&entities, false)).unwrap();
        assert!(!group.world && group.placements.len() == 2 && group.extents.is_none());
        assert_eq!(has_entities(&map(&entities, true)), Some(true));
        // Definitions give a model's default draw distance.
        let mut definition = vec![0u8; 0x20];
        definition[4..8].copy_from_slice(&250.0f32.to_le_bytes());
        definition[8..12].copy_from_slice(&0xAAAAu32.to_le_bytes());
        let members = vec![(hash("lodDist"), 4, kind::F32), (hash("name"), 8, kind::NAME)];
        let types = synthetic_directory(
            &[(hash(DEFINITIONS[0]), 0x20, members)],
            &[(hash(DEFINITIONS[0]), [definition.clone(), definition].concat())],
        );
        let defined: Vec<(u32, f32)> = crate::marks::archetypes(&types).iter().map(|a| (a.name, a.distance)).collect();
        assert_eq!(defined, [(0xAAAA, 250.0); 2]);
        assert_eq!(has_entities(&types), Some(true));
        assert!(crate::marks::archetypes(&map(&entities, true)).is_empty());
        // A directory of other types.
        let other = synthetic_directory(&[(hash("Other"), 8, vec![])], &[(hash("Other"), vec![0; 8])]);
        assert_eq!(has_entities(&other), Some(false));
        assert!(placements(&other).is_none());
        assert_eq!(has_entities(&other[..0x40]), None);
    }

    #[test]
    fn a_pass_joins_placements_to_models_and_is_kept() {
        let (bytes, items) = archive();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.rpf");
        std::fs::write(&path, &bytes).unwrap();
        let cache = dir.path().join("cache");
        let index = build(&cache, &path, &bytes, &items, |_, _| true).unwrap();
        assert!(index.complete());
        assert_eq!(index.counts.maps, 1);
        assert_eq!(index.counts.images, [1, 0, 0]);
        assert_eq!((index.placements.len(), index.models.len()), (3, 1));
        assert_eq!(index.models[0].name, hash("house"));
        assert_eq!((index.models[0].item, index.placements[0].item), (1, 0));
        // Kept, and read back the same.
        let kept = load(&cache, &path, items.len()).unwrap().unwrap();
        assert_eq!(kept, index);
        // Another list of items is another index.
        assert!(load(&cache, &path, items.len() + 1).unwrap().is_none());

        // Two archives as one world: the second's placements find the
        // first's model.
        let mut other = index.clone();
        other.models.clear();
        let both = World::merged(vec![index.clone(), other]);
        assert_eq!(both.joined(&[]), [6, 4, 4, 2, 1, 1]);
        assert_eq!(both.index.placements[3].archive, 1);
        assert_eq!(both.model(hash("house")).unwrap().archive, 0);

        let world = World::new(index);
        assert_eq!(world.joined(&[]), [3, 2, 2, 2, 1, 1]);
        assert_eq!(world.joined(&[1]), [1, 0, 0, 1, 0, 0]);
        assert!(world.model(hash("house")).is_some() && world.model(7).is_none());
        let mut near = world.within([11.0, 21.0], 5.0);
        near.sort_unstable();
        assert_eq!(near, [0, 2]);
        assert_eq!(world.within([300.0, 20.0], 1.0), [1]);
        // By a box: the cells it reaches into; one larger than the
        // world gives every placement once.
        let mut boxed = Vec::new();
        world.in_box([250.0, 0.0], [310.0, 40.0], |n| boxed.push(n));
        assert_eq!(boxed, [1]);
        let mut all = Vec::new();
        world.in_box([-1e6, -1e6], [1e6, 1e6], |n| all.push(n));
        all.sort_unstable();
        assert_eq!(all, [0, 1, 2]);
        // No distance is stated anywhere: everything is drawn at any
        // distance, but a stand-in not inside its children's.
        let p = world.index.placements[0];
        assert!(world.shown(&p, 5.0) && world.shown(&p, 5000.0));
        let coarse = Placement {
            children: 3,
            child_distance: 100.0,
            distance: 400.0,
            ..p
        };
        assert!(!world.shown(&coarse, 50.0) && world.shown(&coarse, 200.0));
        assert!(!world.shown(&coarse, 400.0));
        // Kept a tenth past both ends while it was drawn before.
        assert!(world.shown_with(&coarse, 420.0, 0.1) && world.shown_with(&coarse, 95.0, 0.1));
        assert!(!world.shown_with(&coarse, 445.0, 0.1) && !world.shown_with(&coarse, 85.0, 0.1));
        assert_eq!(world.extent(), ([10.0, 20.0], [300.0, 22.0]));
        // From above: 290 units across in 30 pixels; north up.
        let overview = Overview::new(&world, 30);
        assert_eq!((overview.image.width, overview.image.height), (30, 1));
        assert_eq!(overview.pixel([10.0, 22.0]), (0.0, 0.0));
        assert_eq!(overview.place((29.0, 0.0)), [300.0, 22.0]);
        let dark = |x: usize| overview.image.rgba[x * 4] < 255;
        assert!(dark(0) && dark(29) && !dark(15));
    }

    #[test]
    fn a_stopped_pass_goes_on_where_it_was() {
        let (bytes, items) = archive();
        // Enough items for two rounds: the same four again and again.
        let many: Vec<Item> = items.iter().cycle().take(TELL_EVERY + 4).copied().collect();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.rpf");
        std::fs::write(&path, &bytes).unwrap();
        let cache = dir.path().join("cache");
        let stopped = build(&cache, &path, &bytes, &many, |_, _| false).unwrap();
        assert!(!stopped.complete());
        assert_eq!(stopped.resume as usize, TELL_EVERY);
        let whole = build(&cache, &path, &bytes, &many, |_, _| true).unwrap();
        assert!(whole.complete());
        let at_once = {
            let other = dir.path().join("other");
            build(&other, &path, &bytes, &many, |_, _| true).unwrap()
        };
        assert_eq!(whole, at_once);
        assert_eq!(whole.counts.maps as usize, many.len() / 4);
    }
}

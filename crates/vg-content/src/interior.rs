//! The insides of buildings: interiors, and the maps' instances of them.
//!
//! An **interior** is defined in a directory of definitions by a record
//! of the type named `CMloArchetypeDef`: its name (a hash), its box, and
//! an array `entities` of references to entity records (`CEntityDef`)
//! that stand in the interior's own space. A **map** places it by an
//! **instance**, a record of the type `CMloInstanceDef` that repeats the
//! entity's members (position, turn, scales, the name of what it places:
//! the interior's) and adds its own. Nothing of this needs the table of
//! contents.
//!
//! How they are put together was settled by the files' own boxes (the
//! numbers are in `docs/vicegripz.md`, *Placements, and the world*):
//!
//! - an instance's turn is the turn the interior is drawn with **as it
//!   is stored**, not its inverse as for an entity: the interiors' boxes
//!   placed so fill the extents their map states;
//! - an interior's entities stand in its space as a map's stand in the
//!   world, turned by the inverse of their stored turn: so placed, their
//!   models' boxes fill the box the interior states.
//!
//! So a point `p` of a model of an interior stands in the world at
//! `instance.position + R(instance turn) (entity placement of p)`.
//!
//! An interior's optional sets of entities (`entitySets`, structs of
//! the type `CMloEntitySet` with an array `entities` of references) are
//! read with its entities and marked as of a set.
//!
//! Left out: the directories whose root lists entities under a name of
//! its own (groups, in a space of a few metres about their origin):
//! nothing found in the maps places them.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::Error;
use crate::image::{self, Segment};
use crate::scan::{self, Item, Kind};
use crate::schema::{self, Element, kind};
use crate::world::{self, Fields, Placement};

const ENTITY: &str = "CEntityDef";
const DEFINITION: &str = "CMloArchetypeDef";
const INSTANCE: &str = "CMloInstanceDef";
const MAP: &str = "CMapData";

/// An interior as its definition gives it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Interior {
    /// The hash of its name: what an instance places.
    pub name: u32,
    /// The item of the archive's list its directory starts at.
    pub item: u32,
    /// Its box, in its own space.
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// Its entities, in its own space; `ordinal` is the number of the
    /// record among the directory's entity records, `set` 1 + the number
    /// of the optional set it is of (0 for none).
    pub entities: Vec<Placement>,
    /// The names of its optional sets (`entitySets`), in their order.
    pub sets: Vec<u32>,
    /// Its rooms (the first the outside) and the portals between them
    /// (`rooms.rs`); each entity's room is its `room`.
    pub rooms: Vec<crate::rooms::Room>,
    pub portals: Vec<crate::rooms::Portal>,
}

/// What one directory holds of interiors.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    pub interiors: Vec<Interior>,
    /// The instances of a map, numbered among its instance records.
    pub instances: Vec<Placement>,
    /// Per instance: the names of the sets it shows from the start
    /// (`defaultEntitySets`).
    pub defaults: Vec<Vec<u32>>,
    /// Entity records of a directory without a map's root: those no
    /// interior lists, in a directory of interiors and in any other.
    pub unlisted: u64,
    pub grouped: u64,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn vec3_at(bytes: &[u8], at: usize) -> Option<[f32; 3]> {
    let f = |i: usize| Some(f32::from_le_bytes(bytes.get(at + 4 * i..at + 4 * i + 4)?.try_into().ok()?));
    Some([f(0)?, f(1)?, f(2)?])
}

/// Whether the directory at the start of `bytes` describes interiors or
/// their instances: a cheap look before the whole segment is loaded.
/// `None` if its description does not lie in `bytes`.
pub fn has_interiors(bytes: &[u8]) -> Option<bool> {
    let wanted = [schema::hash(DEFINITION), schema::hash(INSTANCE), schema::hash(ENTITY)];
    Some(schema::structs_in(bytes)?.iter().any(|s| wanted.contains(&s.name)))
}

/// Where the records of the type `kind_of` (each `size` bytes) start in
/// a directory's system segment, block by block.
fn records(blocks: &[image::Block], kind_of: u32, size: usize) -> impl Iterator<Item = usize> + '_ {
    blocks
        .iter()
        .filter(move |b| b.kind == kind_of && b.segment == Segment::System && size > 0)
        .flat_map(move |b| (0..b.size as usize / size).map(move |n| b.offset + n * size))
}

/// The entity records an interior's array at `at` names, by the places of
/// the array: their numbers among the directory's entity records (which
/// start at `starts`), `None` for a place whose record is not found.
fn listed_by_place(system: &[u8], at: usize, element: Element, entity: u32, size: usize, starts: &[usize]) -> Vec<Option<usize>> {
    let Some((_, start, count)) = schema::array_at(system, at) else {
        return Vec::new();
    };
    (0..count)
        .map(|n| {
            let record = match element {
                Element::Pointer => u64_at(system, start + 8 * n)
                    .and_then(|r| schema::reference(system, r))
                    .filter(|&(k, _)| k == entity)
                    .map(|(_, at)| at),
                Element::Struct(k) => (k == entity).then_some(start + n * size),
            };
            starts.binary_search(&record?).ok()
        })
        .collect()
}

/// The interiors the definitions of type `definition` give, with their
/// entities read by `fields` from the records at `starts`; which of
/// those records some interior lists.
fn interiors(
    system: &[u8],
    (structs, blocks): (&[schema::Struct], &[image::Block]),
    (definition, set): (&schema::Struct, Option<&schema::Struct>),
    (entity, fields, starts): (u32, &Fields, &[usize]),
    extensions: &crate::marks::Extensions,
) -> (Vec<Interior>, Vec<bool>) {
    let name = definition.offset("name", kind::NAME);
    let low = definition.offset("bbMin", kind::VEC3);
    let high = definition.offset("bbMax", kind::VEC3);
    let array = definition.array("entities");
    // Its optional sets of entities: in place, each with an array of
    // references to entity records.
    let sets = definition.array("entitySets").zip(set).and_then(|((o, element), set)| {
        let entities = set.array("entities")?;
        matches!(element, Element::Struct(t) if t == set.name).then_some((o, set, entities))
    });
    let mut used = vec![false; starts.len()];
    let mut out = Vec::new();
    for at in records(blocks, definition.name, definition.size as usize) {
        let Some(name) = name.and_then(|n| u32_at(system, at + n)) else {
            continue;
        };
        let places = array.map_or_else(Vec::new, |(o, element)| {
            listed_by_place(system, at + o, element, entity, fields.size, starts)
        });
        let (rooms, portals, attached) = crate::rooms::read(system, structs, definition, at);
        // The room of each place of the `entities` array.
        let mut room_of = vec![0u16; places.len()];
        for (r, list) in attached.iter().enumerate() {
            for &place in list {
                if let Some(slot) = room_of.get_mut(place as usize) {
                    *slot = r as u16;
                }
            }
        }
        let mut set_names = Vec::new();
        let in_sets: Vec<(usize, u8, u16)> = sets.map_or_else(Vec::new, |(o, set, (e, element))| {
            let named = set.offset("name", kind::NAME);
            let locations = set.offset("locations", kind::ARRAY);
            schema::elements(system, at + o, false, Element::Struct(set.name), set.size as usize)
                .into_iter()
                .take(usize::from(u8::MAX - 1))
                .enumerate()
                .flat_map(|(k, (_, set_at))| {
                    set_names.push(named.and_then(|n| u32_at(system, set_at + n)).unwrap_or(0));
                    let rooms = locations.map_or_else(Vec::new, |l| crate::rooms::words(system, set_at + l));
                    listed_by_place(system, set_at + e, element, entity, fields.size, starts)
                        .into_iter()
                        .enumerate()
                        .filter_map(move |(n, o)| Some((o?, k as u8 + 1, rooms.get(n).map_or(0, |&r| r as u16))))
                })
                .collect()
        });
        let marked = places
            .iter()
            .zip(&room_of)
            .filter_map(|(o, &room)| Some((((*o)?), 0, 0, room)))
            .chain(in_sets.into_iter().map(|(o, k, room)| (o, crate::marks::mark::SET, k, room)));
        let entities = marked
            .filter_map(|(ordinal, mark, set, room)| {
                let record = system.get(starts[ordinal]..starts[ordinal] + fields.size)?;
                used[ordinal] = true;
                let mut p = fields.read(record, ordinal as u32)?;
                p.marks = mark | fields.extensions.map_or(0, |e| extensions.marks(system, starts[ordinal] + e));
                p.set = set;
                p.room = room;
                Some(p)
            })
            .collect();
        out.push(Interior {
            name,
            item: 0,
            low: low.and_then(|o| vec3_at(system, at + o)).unwrap_or_default(),
            high: high.and_then(|o| vec3_at(system, at + o)).unwrap_or_default(),
            entities,
            sets: set_names,
            rooms,
            portals,
        });
    }
    (out, used)
}

/// The names an array of names at `at` holds.
fn names(system: &[u8], at: usize) -> Vec<u32> {
    let Some((_, start, count)) = schema::array_at(system, at) else {
        return Vec::new();
    };
    (0..count.min(MAX_NAMES)).filter_map(|n| u32_at(system, start + 4 * n)).collect()
}

/// Names of sets kept for an interior or an instance at most.
const MAX_NAMES: usize = 4 * NAMES_PER_RECORD;

/// The interiors and instances of the directory whose system segment is
/// `system`.
pub fn read(system: &[u8]) -> Option<Found> {
    let structs = schema::structs_in(system)?;
    let blocks = image::blocks_in(system)?;
    let find = |name: &str| structs.iter().find(|s| s.name == schema::hash(name));
    let mut out = Found::default();
    let is_map = find(MAP).is_some_and(|m| blocks.iter().any(|b| b.kind == m.name));
    if let Some((instance, fields)) = find(INSTANCE).and_then(|i| Some((i, Fields::of(i)?))) {
        let defaults = instance.offset("defaultEntitySets", kind::ARRAY);
        for (n, at) in records(&blocks, instance.name, fields.size).enumerate() {
            let Some(p) = system.get(at..at + fields.size).and_then(|r| fields.read(r, n as u32)) else {
                continue;
            };
            out.instances.push(p);
            out.defaults.push(defaults.map_or_else(Vec::new, |o| names(system, at + o)));
        }
    }
    let Some((entity, fields)) = find(ENTITY).and_then(|e| Some((e, Fields::of(e)?))) else {
        return Some(out);
    };
    // The entity records in their order: where each starts.
    let starts: Vec<usize> = records(&blocks, entity.name, fields.size).collect();
    let unused = match find(DEFINITION) {
        Some(definition) => {
            let extensions = crate::marks::Extensions::of(&structs);
            let set = find("CMloEntitySet");
            let (interiors, used) = interiors(system, (&structs, &blocks), (definition, set), (entity.name, &fields, &starts), &extensions);
            out.interiors = interiors;
            used.iter().filter(|&&u| !u).count() as u64
        }
        None => starts.len() as u64,
    };
    // A map's own entities stand in the world.
    if !is_map {
        if out.interiors.is_empty() {
            out.grouped = unused;
        } else {
            out.unlisted = unused;
        }
    }
    Some(out)
}

/// A placement of an interior's entity `local` through `instance`, in
/// the world. The instance's turn is applied as stored; the result's
/// turn is stored as an entity's is (the inverse of the drawn one).
pub fn place(instance: &Placement, local: &Placement) -> Placement {
    let q = instance.rotation;
    let s = instance.scale;
    let p = [local.position[0] * s[0], local.position[1] * s[0], local.position[2] * s[1]];
    // R(q) p = p + 2w (u x p) + 2 u x (u x p), u = (x, y, z).
    let u = [q[0], q[1], q[2]];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, p);
    let tt = cross(u, t);
    let turned: [f32; 3] = std::array::from_fn(|i| p[i] + 2.0 * q[3] * t[i] + 2.0 * tt[i]);
    // Drawn: R(q) R(conjugate(e)); stored, the inverse: e * conjugate(q).
    let e = local.rotation;
    let c = [-q[0], -q[1], -q[2], q[3]];
    let rotation = [
        e[3] * c[0] + e[0] * c[3] + e[1] * c[2] - e[2] * c[1],
        e[3] * c[1] - e[0] * c[2] + e[1] * c[3] + e[2] * c[0],
        e[3] * c[2] + e[0] * c[1] - e[1] * c[0] + e[2] * c[3],
        e[3] * c[3] - e[0] * c[0] - e[1] * c[1] - e[2] * c[2],
    ];
    Placement {
        position: std::array::from_fn(|i| instance.position[i] + turned[i]),
        rotation,
        scale: [local.scale[0] * s[0], local.scale[1] * s[1]],
        ..*local
    }
}

/// What a pass over an archive found of interiors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Directories that define interiors, and other directories of
    /// entities without a map's root (groups).
    pub directories: u64,
    pub groups: u64,
    /// Entity records of directories without a map's root: listed by an
    /// interior, not listed (in a directory of interiors), of groups.
    pub listed: u64,
    pub unlisted: u64,
    pub grouped: u64,
    pub unreadable: u64,
}

/// The interiors of one archive, as kept on disk.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Index {
    pub file_size: u64,
    pub modified: u64,
    pub items: u64,
    pub counts: Counts,
    pub interiors: Vec<Interior>,
    /// Instances, `item` naming their map.
    pub instances: Vec<Placement>,
    /// Per instance, the names of the sets it shows from the start.
    pub defaults: Vec<Vec<u32>>,
}

pub(crate) const MAGIC: &[u8; 8] = b"VVINTER7";
const HEADER: usize = 128;
const RECORD: usize = world::RECORD;
const INTERIOR: u8 = 4;
const INSTANCE_RECORD: u8 = 5;
/// A record of up to [`NAMES_PER_RECORD`] names of sets: of the interior
/// or the instance before it.
const NAMES_RECORD: u8 = 6;
const NAMES_PER_RECORD: usize = 18;
/// A room of the interior before it, and a portal.
const ROOM_RECORD: u8 = 7;
const PORTAL_RECORD: u8 = 8;

/// A record of words at 4, 8, ... and floats after them.
fn record_of(kind_of: u8, words: &[u32], floats: &[f32]) -> [u8; RECORD] {
    let mut r = [0u8; RECORD];
    r[0] = kind_of;
    let all = words.iter().map(|w| w.to_le_bytes()).chain(floats.iter().map(|f| f.to_le_bytes()));
    for (i, b) in all.take(RECORD / 4 - 1).enumerate() {
        r[4 + 4 * i..8 + 4 * i].copy_from_slice(&b);
    }
    r
}

fn room_record(room: &crate::rooms::Room) -> [u8; RECORD] {
    let words = [room.name, room.flags, room.floor as u32, room.timecycle, room.timecycle2, room.blend.to_bits(), room.portals, room.exterior_depth as u32];
    record_of(ROOM_RECORD, &words, &[room.low, room.high].concat())
}

fn portal_record(portal: &crate::rooms::Portal) -> [u8; RECORD] {
    let words = [portal.from, portal.to, portal.flags, portal.opacity, portal.mirror_priority, portal.audio];
    record_of(PORTAL_RECORD, &words, portal.corners.as_flattened())
}

/// The records of `names`, each after a type byte and a count.
fn name_records(names: &[u32]) -> Vec<[u8; RECORD]> {
    names
        .chunks(NAMES_PER_RECORD)
        .map(|chunk| {
            let mut r = [0u8; RECORD];
            r[0] = NAMES_RECORD;
            r[1] = chunk.len() as u8;
            for (i, name) in chunk.iter().enumerate() {
                r[4 + 4 * i..8 + 4 * i].copy_from_slice(&name.to_le_bytes());
            }
            r
        })
        .collect()
}

/// Where the interiors of `archive` are kept under `cache`.
pub fn index_path(cache: &Path, archive: &Path) -> PathBuf {
    crate::cachekey::archive_file(cache, archive, "interiors")
}

fn modified(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

fn counts_words(c: &Counts) -> [u64; 6] {
    [c.directories, c.groups, c.listed, c.unlisted, c.grouped, c.unreadable]
}

fn save(path: &Path, index: &Index) -> std::io::Result<()> {
    let mut out = MAGIC.to_vec();
    let named = |names: &[u32]| names.len().div_ceil(NAMES_PER_RECORD);
    let count = index.instances.len()
        + index.defaults.iter().map(|d| named(d)).sum::<usize>()
        + index.interiors.iter().map(|i| 1 + named(&i.sets) + i.entities.len() + i.rooms.len() + i.portals.len()).sum::<usize>();
    for word in [index.file_size, index.modified, index.items, count as u64] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for word in counts_words(&index.counts) {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.resize(HEADER, 0);
    for interior in &index.interiors {
        let mut r = [0u8; RECORD];
        r[0] = INTERIOR;
        let words = [interior.name, interior.item, interior.entities.len() as u32];
        for (i, v) in words.iter().enumerate() {
            r[4 + 4 * i..8 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in interior.low.iter().chain(&interior.high).enumerate() {
            r[16 + 4 * i..20 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&r);
        for r in name_records(&interior.sets) {
            out.extend_from_slice(&r);
        }
        for p in &interior.entities {
            out.extend_from_slice(&world::placement_bytes(p));
        }
        for room in &interior.rooms {
            out.extend_from_slice(&room_record(room));
        }
        for portal in &interior.portals {
            out.extend_from_slice(&portal_record(portal));
        }
    }
    for (n, p) in index.instances.iter().enumerate() {
        let mut r = world::placement_bytes(p);
        r[0] = INSTANCE_RECORD;
        out.extend_from_slice(&r);
        for r in name_records(index.defaults.get(n).map_or(&[][..], Vec::as_slice)) {
            out.extend_from_slice(&r);
        }
    }
    let temporary = path.with_extension("interiors-new");
    std::fs::File::create(&temporary)?.write_all(&out)?;
    std::fs::rename(temporary, path)
}

/// The interiors kept for `archive`, if of the file as it is now and of
/// a list of `items` payloads.
pub fn load(cache: &Path, archive: &Path, items: usize) -> Result<Option<Index>, Error> {
    let Ok(mut file) = std::fs::File::open(index_path(cache, archive)) else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if bytes.len() < HEADER || &bytes[..8] != MAGIC {
        return Ok(None);
    }
    let word = |n: usize| u64::from_le_bytes(std::array::from_fn(|i| bytes[8 + 8 * n + i]));
    let meta = std::fs::metadata(archive)?;
    if (word(0), word(1), word(2)) != (meta.len(), modified(&meta), items as u64) {
        return Ok(None);
    }
    let records = &bytes[HEADER..];
    if records.len() as u64 != word(3) * RECORD as u64 {
        return Ok(None);
    }
    let mut index = Index {
        file_size: word(0),
        modified: word(1),
        items: word(2),
        counts: Counts {
            directories: word(4),
            groups: word(5),
            listed: word(6),
            unlisted: word(7),
            grouped: word(8),
            unreadable: word(9),
        },
        ..Index::default()
    };
    let mut last = 0;
    for r in records.chunks_exact(RECORD) {
        if add_record(&mut index, r, last).is_none() {
            return Ok(None);
        }
        if r[0] != NAMES_RECORD {
            last = r[0];
        }
    }
    Ok(Some(index))
}

/// Adds the kept record `r` to `index`; `last` is the type of the record
/// before it other than names. `None` for a record out of place.
fn add_record(index: &mut Index, r: &[u8], last: u8) -> Option<()> {
    let float = |at: usize| f32::from_le_bytes(r[at..at + 4].try_into().unwrap_or_default());
    let int = |at: usize| u32::from_le_bytes(r[at..at + 4].try_into().unwrap_or_default());
    match r[0] {
        INTERIOR => index.interiors.push(Interior {
            name: int(4),
            item: int(8),
            low: std::array::from_fn(|i| float(16 + 4 * i)),
            high: std::array::from_fn(|i| float(28 + 4 * i)),
            entities: Vec::with_capacity(int(12) as usize),
            sets: Vec::new(),
            rooms: Vec::new(),
            portals: Vec::new(),
        }),
        ROOM_RECORD => index.interiors.last_mut()?.rooms.push(crate::rooms::Room {
            name: int(4),
            flags: int(8),
            floor: int(12) as i32,
            timecycle: int(16),
            timecycle2: int(20),
            blend: f32::from_bits(int(24)),
            portals: int(28),
            exterior_depth: int(32) as i32,
            low: std::array::from_fn(|i| float(36 + 4 * i)),
            high: std::array::from_fn(|i| float(48 + 4 * i)),
        }),
        PORTAL_RECORD => index.interiors.last_mut()?.portals.push(crate::rooms::Portal {
            from: int(4),
            to: int(8),
            flags: int(12),
            opacity: int(16),
            mirror_priority: int(20),
            audio: int(24),
            corners: std::array::from_fn(|c| std::array::from_fn(|i| float(28 + 12 * c + 4 * i))),
        }),
        INSTANCE_RECORD => {
            index.instances.push(world::placement_of(r)?);
            index.defaults.push(Vec::new());
        }
        NAMES_RECORD => {
            let names = (0..usize::from(r[1]).min(NAMES_PER_RECORD)).map(|i| int(4 + 4 * i));
            // Of the instance read last, if it came after the last
            // interior's entities; else of that interior.
            match last {
                INSTANCE_RECORD => index.defaults.last_mut()?.extend(names),
                _ => index.interiors.last_mut()?.sets.extend(names),
            }
        }
        _ => index.interiors.last_mut()?.entities.push(world::placement_of(r)?),
    }
    Some(())
}

/// Looks at the payload at `at` and adds what it holds to `index`.
fn visit(bytes: &[u8], items: &[Item], at: usize, index: &mut Index) -> Result<(), Error> {
    let item = &items[at];
    if item.kind != Kind::Directory || !item.packed {
        return Ok(());
    }
    let first = scan::streams(bytes, &Item { count: 1, ..*item })?;
    if has_interiors(first.first().map_or(&[][..], Vec::as_slice)) == Some(false) {
        return Ok(());
    }
    // A directory whose segment does not load is counted as unreadable.
    let Some(system) = image::load_system(bytes, items, at)? else {
        index.counts.unreadable += 1;
        return Ok(());
    };
    if !add_directory(&system, at, index) {
        index.counts.unreadable += 1;
    }
    Ok(())
}

/// Adds the interiors, instances and groups the system segment of the
/// directory at item `at` holds to `index`; `false` if it holds none
/// that read.
pub(crate) fn add_directory(system: &[u8], at: usize, index: &mut Index) -> bool {
    let Some(found) = read(system) else {
        return false;
    };
    let item = at as u32;
    index.instances.extend(found.instances.iter().map(|p| Placement { item, ..*p }));
    index.defaults.extend(found.defaults);
    let c = &mut index.counts;
    if !found.interiors.is_empty() {
        c.directories += 1;
    } else if found.grouped > 0 {
        c.groups += 1;
    }
    c.listed += found.interiors.iter().map(|i| i.entities.len() as u64).sum::<u64>();
    c.unlisted += found.unlisted;
    c.grouped += found.grouped;
    index.interiors.extend(found.interiors.into_iter().map(|mut i| {
        i.item = item;
        for p in &mut i.entities {
            p.item = item;
        }
        i
    }));
    true
}

/// Builds the interiors of `archive` (its bytes `bytes`, its payloads
/// `items`) in one pass over its directories and keeps them under
/// `cache`. `progress` hears how many items are done and stops the pass
/// by returning `false` (then nothing is kept).
pub fn build(
    cache: &Path,
    archive: &Path,
    bytes: &[u8],
    items: &[Item],
    mut progress: impl FnMut(usize) -> bool,
) -> Result<Option<Index>, Error> {
    std::fs::create_dir_all(cache)?;
    let meta = std::fs::metadata(archive)?;
    let mut index = Index {
        file_size: meta.len(),
        modified: modified(&meta),
        items: items.len() as u64,
        ..Index::default()
    };
    for at in 0..items.len() {
        if visit(bytes, items, at, &mut index).is_err() {
            index.counts.unreadable += 1;
        }
        if at % 2_000 == 1_999 && !progress(at + 1) {
            return Ok(None);
        }
    }
    save(&index_path(cache, archive), &index)?;
    Ok(Some(index))
}

/// How the interiors of a world were placed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Placed {
    /// Instances, and those whose interior is defined somewhere.
    pub instances: u64,
    pub found: u64,
    /// Interiors defined, and those placed at least once.
    pub interiors: u64,
    pub used: u64,
    /// Entities placed in the world through instances.
    pub entities: u64,
    /// What the passes over the archives counted, summed.
    pub counts: Counts,
}

/// An instance's optional sets: their names (its interior's), and the
/// names of those it shows from the start.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InstanceSets {
    pub names: Vec<u32>,
    pub defaults: Vec<u32>,
}

impl InstanceSets {
    /// The sets shown from the start, as bits by set number: those the
    /// instance names, else the first.
    pub fn default_mask(&self) -> u64 {
        let named = self.names.iter().enumerate().filter(|(_, n)| self.defaults.contains(n)).fold(0u64, |m, (k, _)| m | 1u64.checked_shl(k as u32).unwrap_or(0));
        if named != 0 || self.names.is_empty() { named } else { 1 }
    }
}

/// The interiors of several archives (in a world's order) placed by
/// their instances: the instances in the world (`archive` set), the
/// interiors' entities in the world (`inside` naming their instance),
/// how far that went, and each instance's sets.
pub fn placed(indexes: &[Index]) -> (Vec<Placement>, Vec<Placement>, Placed, Vec<InstanceSets>, crate::rooms::Layouts) {
    let mut defined = std::collections::HashMap::new();
    for (archive, index) in indexes.iter().enumerate() {
        for interior in &index.interiors {
            defined.entry(interior.name).or_insert((archive as u8, interior));
        }
    }
    let mut instances = Vec::new();
    let mut entities = Vec::new();
    let mut sets = Vec::new();
    let mut used = std::collections::HashSet::new();
    let mut counts = Placed {
        interiors: defined.len() as u64,
        ..Placed::default()
    };
    for (archive, index) in indexes.iter().enumerate() {
        let (c, sum) = (&index.counts, &mut counts.counts);
        sum.directories += c.directories;
        sum.groups += c.groups;
        sum.listed += c.listed;
        sum.unlisted += c.unlisted;
        sum.grouped += c.grouped;
        sum.unreadable += c.unreadable;
        for (n, instance) in index.instances.iter().enumerate() {
            let instance = Placement {
                archive: archive as u8,
                ..*instance
            };
            instances.push(instance);
            counts.instances += 1;
            let Some(&(home, interior)) = defined.get(&instance.model) else {
                sets.push(InstanceSets::default());
                continue;
            };
            sets.push(InstanceSets { names: interior.sets.clone(), defaults: index.defaults.get(n).cloned().unwrap_or_default() });
            counts.found += 1;
            used.insert(instance.model);
            let inside = instances.len() as u32;
            for local in &interior.entities {
                entities.push(Placement {
                    archive: home,
                    inside,
                    ..place(&instance, local)
                });
            }
            counts.entities += interior.entities.len() as u64;
        }
    }
    counts.used = used.len() as u64;
    let layouts = defined.iter().filter(|(_, (_, i))| !i.rooms.is_empty()).map(|(&name, (_, i))| (name, std::sync::Arc::new(crate::rooms::Layout::of(i)))).collect();
    (instances, entities, counts, sets, layouts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{hash, synthetic_directory_of};
    use crate::world::synthetic::entity;

    const QUARTER: f32 = std::f32::consts::FRAC_1_SQRT_2;

    fn entity_type(name: &str) -> (u32, u32, Vec<(u32, u32, u8, u16, u32)>) {
        (
            hash(name),
            0x50,
            vec![
                (hash("rotation"), 0x10, kind::QUATERNION, 0, 0),
                (hash("position"), 0x24, kind::VEC3, 0, 0),
                (hash("archetypeName"), 0x30, kind::NAME, 0, 0),
                (hash("scaleXY"), 0x34, kind::F32, 0, 0),
                (hash("scaleZ"), 0x38, kind::F32, 0, 0),
                (hash("lodLevel"), 0x40, kind::ENUM8, 0, 0),
            ],
        )
    }

    /// A directory of one interior that lists the second and third of
    /// its three entities (the first is in no list).
    fn definitions() -> Vec<u8> {
        let definition = (
            hash(DEFINITION),
            0x40,
            vec![
                (hash("bbMin"), 0x00, kind::VEC3, 0, 0),
                (hash("bbMax"), 0x0c, kind::VEC3, 0, 0),
                (hash("name"), 0x18, kind::NAME, 0, 0),
                (0x100, 0, kind::POINTER, 0, 0),
                (hash("entities"), 0x20, kind::ARRAY, 3, 0),
            ],
        );
        let mut root = vec![0u8; 0x40];
        for (i, v) in [-1.0f32, -2.0, 0.0, 1.0, 2.0, 3.0].iter().enumerate() {
            root[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        root[0x18..0x1c].copy_from_slice(&hash("room").to_le_bytes());
        // The array: block 3 (the pointers), offset 0, two of them.
        root[0x20..0x28].copy_from_slice(&3u64.to_le_bytes());
        root[0x28..0x2a].copy_from_slice(&2u16.to_le_bytes());
        // Pointers into block 2 (the entities): the second and third.
        let pointers = [(0x50u64 << 20) | 2, (0xa0u64 << 20) | 2];
        let pointers: Vec<u8> = pointers.iter().flat_map(|p| p.to_le_bytes()).collect();
        let entities = [
            entity([9.0, 9.0, 9.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], hash("loose"), 5),
            entity([1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], hash("chair"), 5),
            entity([0.0, 0.0, 2.0], [0.0, 0.0, -QUARTER, QUARTER], [1.0, 1.0], hash("lamp"), 5),
        ];
        synthetic_directory_of(
            &[definition, entity_type(ENTITY)],
            &[
                (hash(DEFINITION), root),
                (hash(ENTITY), entities.concat()),
                (0x7, pointers),
            ],
        )
    }

    #[test]
    fn an_interior_lists_its_entities_by_reference() {
        let found = read(&definitions()).unwrap();
        assert_eq!((found.unlisted, found.grouped, found.instances.len()), (1, 0, 0));
        let interior = &found.interiors[0];
        assert_eq!(interior.name, hash("room"));
        assert_eq!((interior.low, interior.high), ([-1.0, -2.0, 0.0], [1.0, 2.0, 3.0]));
        let names: Vec<u32> = interior.entities.iter().map(|p| p.model).collect();
        assert_eq!(names, [hash("chair"), hash("lamp")]);
        assert_eq!(interior.entities[1].ordinal, 2);
    }

    #[test]
    fn an_interiors_entity_sets_add_their_entities_marked() {
        let set_type = hash("CMloEntitySet");
        let definition = (
            hash(DEFINITION),
            0x40,
            vec![
                (hash("name"), 0x18, kind::NAME, 0, 0),
                (0x100, 0, kind::POINTER, 0, 0),
                (hash("entities"), 0x20, kind::ARRAY, 1, 0),
                (0x100, 0, kind::STRUCT, 0, set_type),
                (hash("entitySets"), 0x30, kind::ARRAY, 3, 0),
            ],
        );
        let set = (set_type, 0x18, vec![(0x100, 0, kind::POINTER, 0, 0), (hash("entities"), 0x08, kind::ARRAY, 0, 0)]);
        let mut root = vec![0u8; 0x40];
        root[0x18..0x1c].copy_from_slice(&hash("room").to_le_bytes());
        // Its entities: block 3, one pointer (the second entity); its
        // sets: block 4, one set, whose entities are block 5, one
        // pointer (the first entity).
        root[0x20..0x28].copy_from_slice(&3u64.to_le_bytes());
        root[0x28..0x2a].copy_from_slice(&1u16.to_le_bytes());
        root[0x30..0x38].copy_from_slice(&4u64.to_le_bytes());
        root[0x38..0x3a].copy_from_slice(&1u16.to_le_bytes());
        let mut set_record = vec![0u8; 0x18];
        set_record[0x08..0x10].copy_from_slice(&5u64.to_le_bytes());
        set_record[0x10..0x12].copy_from_slice(&1u16.to_le_bytes());
        let entities = [
            entity([9.0, 9.0, 9.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], hash("sofa"), 5),
            entity([1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], hash("chair"), 5),
        ];
        let directory = synthetic_directory_of(
            &[definition, set, entity_type(ENTITY)],
            &[
                (hash(DEFINITION), root),
                (hash(ENTITY), entities.concat()),
                (0x7, ((0x50u64 << 20) | 2).to_le_bytes().to_vec()),
                (set_type, set_record),
                (0x7, 2u64.to_le_bytes().to_vec()),
            ],
        );
        let found = read(&directory).unwrap();
        assert_eq!(found.unlisted, 0);
        let entities = &found.interiors[0].entities;
        let got: Vec<(u32, u16, u8)> = entities.iter().map(|p| (p.model, p.marks, p.set)).collect();
        assert_eq!(got, [(hash("chair"), 0, 0), (hash("sofa"), crate::marks::mark::SET, 1)]);
        assert_eq!(found.interiors[0].sets.len(), 1);
    }

    #[test]
    fn an_instance_shows_the_sets_it_names_else_the_first() {
        let sets = |defaults: &[u32]| InstanceSets { names: vec![10, 20, 30], defaults: defaults.to_vec() };
        assert_eq!(sets(&[20, 30]).default_mask(), 0b110);
        assert_eq!(sets(&[]).default_mask(), 0b001);
        assert_eq!(sets(&[99]).default_mask(), 0b001);
        assert_eq!(InstanceSets::default().default_mask(), 0);
        // A world shows them so, until others are chosen.
        let entity = |set: u8| Placement {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            model: 1,
            flags: 0,
            distance: 0.0,
            level: 0,
            item: 0,
            ordinal: 0,
            children: 0,
            child_distance: 0.0,
            parent: -1,
            archive: 0,
            inside: 1,
            marks: crate::marks::mark::SET,
            tint: 0,
            set,
            room: 0,
        };
        let index = world::Index { instance_sets: vec![sets(&[20])], ..world::Index::default() };
        let w = world::World::new(index);
        assert_eq!((w.set_shown(&entity(0)), w.set_shown(&entity(1)), w.set_shown(&entity(2))), (true, false, true));
        w.show_sets(1, 0b001);
        assert_eq!((w.set_shown(&entity(1)), w.set_shown(&entity(2))), (true, false));
    }

    #[test]
    fn an_instance_turns_its_interior_as_stored() {
        // An instance a quarter turn counter-clockwise (as stored) at
        // (100, 0, 10).
        let instance = Placement {
            position: [100.0, 0.0, 10.0],
            rotation: [0.0, 0.0, QUARTER, QUARTER],
            ..read(&definitions()).unwrap().interiors[0].entities[0]
        };
        let interior = read(&definitions()).unwrap().interiors.remove(0);
        // The chair one along x stands one along y of the instance.
        let chair = place(&instance, &interior.entities[0]);
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(close(chair.position, [100.0, 1.0, 10.0]), "{:?}", chair.position);
        // Its model's x axis points along y, as the instance's turn.
        assert!(close(chair.place([1.0, 0.0, 0.0]), [100.0, 2.0, 10.0]));
        // The lamp, turned counter-clockwise itself (stored clockwise),
        // is turned by both: its x axis points along -x.
        let lamp = place(&instance, &interior.entities[1]);
        assert!(close(lamp.place([1.0, 0.0, 0.0]), [99.0, 0.0, 12.0]), "{:?}", lamp.place([1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_map_gives_its_instances_and_a_world_places_through_them() {
        let instance = entity([5.0, 6.0, 7.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], hash("room"), 0);
        let map = synthetic_directory_of(
            &[(hash(MAP), 0x10, vec![]), entity_type(INSTANCE)],
            &[(hash(MAP), vec![0u8; 0x10]), (hash(INSTANCE), instance)],
        );
        let found = read(&map).unwrap();
        assert!(found.interiors.is_empty());
        assert_eq!(found.instances.len(), 1);
        let defined = Index {
            interiors: read(&definitions()).unwrap().interiors,
            ..Index::default()
        };
        let maps = Index {
            instances: found.instances,
            ..Index::default()
        };
        let (instances, entities, counts, _, _) = placed(&[defined, maps]);
        assert_eq!(instances[0].archive, 1);
        assert_eq!(
            counts,
            Placed {
                instances: 1,
                found: 1,
                interiors: 1,
                used: 1,
                entities: 2,
                counts: Counts::default(),
            }
        );
        assert_eq!(entities[0].position, [6.0, 6.0, 7.0]);
        assert_eq!((entities[0].inside, entities[0].archive), (1, 0));
    }

    #[test]
    fn interiors_are_kept_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.rpf");
        let directory = definitions();
        let page = crate::synthetic::zlib_stored(&directory);
        let mut bytes = vec![0u8; 32];
        bytes.extend_from_slice(&page);
        std::fs::write(&archive, &bytes).unwrap();
        let items = vec![Item {
            offset: 32,
            size: page.len() as u64,
            unpacked: directory.len() as u64,
            count: 1,
            kind: Kind::Directory,
            packed: true,
            head: [0; 8],
        }];
        let cache = dir.path().join("cache");
        let built = build(&cache, &archive, &bytes, &items, |_| true).unwrap().unwrap();
        assert_eq!(built.interiors.len(), 1);
        assert_eq!((built.counts.directories, built.counts.listed, built.counts.unlisted), (1, 2, 1));
        assert_eq!(load(&cache, &archive, 1).unwrap(), Some(built));
        assert_eq!(load(&cache, &archive, 2).unwrap(), None);
    }

    #[test]
    fn rooms_and_portals_are_kept_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.rpf");
        std::fs::write(&archive, b"x").unwrap();
        let meta = std::fs::metadata(&archive).unwrap();
        let entity = Placement {
            position: [1.0, 2.0, 3.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            model: 5,
            flags: 0,
            distance: 0.0,
            level: 0,
            item: 0,
            ordinal: 3,
            children: 0,
            child_distance: 0.0,
            parent: -1,
            archive: 0,
            inside: 0,
            marks: 0,
            tint: 0,
            set: 0,
            room: 2,
        };
        let room = crate::rooms::Room { name: 7, low: [0.0, 1.0, 2.0], high: [3.0, 4.0, 5.0], flags: 0x40, floor: -1, timecycle: 9, timecycle2: 0, blend: 0.5, portals: 2, exterior_depth: 1 };
        let portal = crate::rooms::Portal { from: 0, to: 1, flags: 4, opacity: 3, mirror_priority: 0, audio: 1, corners: [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0], [10.0, 11.0, 12.0]] };
        let index = Index {
            file_size: meta.len(),
            modified: modified(&meta),
            items: 1,
            interiors: vec![Interior { name: 1, entities: vec![entity], rooms: vec![crate::rooms::Room::default(), room.clone(), room], portals: vec![portal], ..Interior::default() }],
            ..Index::default()
        };
        let cache = dir.path().join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        save(&index_path(&cache, &archive), &index).unwrap();
        let back = load(&cache, &archive, 1).unwrap().unwrap();
        assert_eq!(back.interiors, index.interiors);
        assert_eq!(back.interiors[0].entities[0].room, 2);
    }
}

//! What marks a placement beyond its model: the extensions an entity or
//! its archetype carries (doors, ladders, lights, places where people
//! do things, ...), the hours a time archetype exists at, and the
//! scenario points the maps and scenario regions place in the world,
//! with the hours of the day they are used at.
//!
//! All of it is read from the directories' own descriptions, by the
//! public names of types and members:
//!
//! - an entity's and an archetype's `extensions` is an array of
//!   references; the type each leads to is the extension's kind
//!   (`CExtensionDefDoor`, `CExtensionDefLadder`, ...);
//! - a **scenario point** is a struct with the members `ScenarioType`,
//!   `ModelSet` and `Components` and one member of four floats: its
//!   place (x, y, z) and its heading. A `CScenarioPointRegion` lists
//!   points; a map (`CMapData`) has an array of them. Points held by an
//!   extension (one with an `offsetPosition` and a list of points)
//!   stand in their entity's space; such an extension marks its entity
//!   as one with points and its points are not placed here;
//! - a point's `Components` are references to structs of several
//!   types; one with a list `TimeWindow` of structs with the members
//!   `TimeStart` and `TimeEnd` (bytes: hours) says when the point is
//!   used. Without one it is used at any hour;
//! - `CTimeArchetypeDef`'s `timeFlags`: its low 24 bits are the hours
//!   the archetype exists at (bit n for the hour from n to n + 1).

use std::collections::HashMap;

use crate::image::{self, Segment};
use crate::schema::{self, Element, Struct, kind};

/// Kinds of extensions, as bits of a placement's marks.
pub mod mark {
    pub const DOOR: u16 = 1 << 0;
    pub const LADDER: u16 = 1 << 1;
    /// Holds scenario points in its entity's space.
    pub const POINTS: u16 = 1 << 2;
    pub const LIGHT: u16 = 1 << 3;
    pub const PARTICLE: u16 = 1 << 4;
    pub const EXPLOSION: u16 = 1 << 5;
    pub const AUDIO: u16 = 1 << 6;
    pub const WIND: u16 = 1 << 7;
    /// An extension of a kind not named here.
    pub const OTHER: u16 = 1 << 8;
    /// An entity of an interior's optional set of entities.
    pub const SET: u16 = 1 << 9;
}

/// Every hour of the day.
pub const ALWAYS: u32 = (1 << 24) - 1;

/// The extension types named here, and their marks.
pub const NAMED: [(&str, u16); 7] = [
    ("CExtensionDefDoor", mark::DOOR),
    ("CExtensionDefLadder", mark::LADDER),
    ("CExtensionDefLightEffect", mark::LIGHT),
    ("CExtensionDefParticleEffect", mark::PARTICLE),
    ("CExtensionDefExplosionEffect", mark::EXPLOSION),
    ("CExtensionDefAudioEmitter", mark::AUDIO),
    ("CExtensionDefWindDisturbance", mark::WIND),
];

/// Whether a struct is a scenario point by its members.
fn is_point(s: &Struct) -> bool {
    s.has("ScenarioType") && s.has("ModelSet") && s.has("Components") && s.members.iter().any(|m| m.kind == kind::QUATERNION)
}

/// The kinds of extensions a directory describes, by their types' hashes.
#[derive(Debug, Clone, Default)]
pub struct Extensions {
    kinds: HashMap<u32, u16>,
}

impl Extensions {
    pub fn of(structs: &[Struct]) -> Extensions {
        let points: Vec<u32> = structs.iter().filter(|s| is_point(s)).map(|s| s.name).collect();
        let mut kinds: HashMap<u32, u16> = NAMED.iter().map(|(n, m)| (schema::hash(n), *m)).collect();
        for s in structs {
            let holds_points = s.has("offsetPosition")
                && s.lists().chain(s.arrays()).any(|(_, _, e)| matches!(e, Element::Struct(t) if points.contains(&t)));
            if holds_points {
                kinds.insert(s.name, mark::POINTS);
            }
        }
        Extensions { kinds }
    }

    /// The marks of the extensions the array of references at `at` of
    /// `system` leads to.
    pub fn marks(&self, system: &[u8], at: usize) -> u16 {
        schema::elements(system, at, false, Element::Pointer, 0)
            .iter()
            .map(|(kind_of, _)| self.kinds.get(kind_of).copied().unwrap_or(mark::OTHER))
            .fold(0, |a, b| a | b)
    }
}

/// The hours from `start` to `end` (wrapping past midnight); every hour
/// where they are the same.
pub fn hours_between(start: u8, end: u8) -> u32 {
    let (start, end) = (u32::from(start) % 24, u32::from(end) % 24);
    if start == end {
        return ALWAYS;
    }
    let mut out = 0;
    let mut h = start;
    while h != end {
        out |= 1 << h;
        h = (h + 1) % 24;
    }
    out
}

/// A scenario point in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub position: [f32; 3],
    /// Its heading (radians, as stored).
    pub heading: f32,
    /// The hash of the name of its scenario type.
    pub scenario: u32,
    /// The hours it is used at (bit n for hour n).
    pub hours: u32,
    /// The item its directory starts at, and which archive of a world.
    pub item: u32,
    pub archive: u8,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    u32_at(bytes, at).map(f32::from_bits)
}

/// The hours a point is used at, from its components' time windows.
fn point_hours(system: &[u8], structs: &HashMap<u32, &Struct>, point: &Struct, at: usize) -> u32 {
    let Some((offset, element)) = point.list("Components") else {
        return ALWAYS;
    };
    let mut hours = 0;
    let mut windows = 0;
    for (kind_of, component) in schema::elements(system, at + offset, true, element, 0) {
        let Some((list, Element::Struct(entry))) = structs.get(&kind_of).and_then(|c| c.list("TimeWindow")) else {
            continue;
        };
        let Some(entry) = structs.get(&entry) else {
            continue;
        };
        let start = entry.offset("TimeStart", kind::U8);
        let end = entry.offset("TimeEnd", kind::U8);
        let (Some(start), Some(end)) = (start, end) else {
            continue;
        };
        for (_, w) in schema::elements(system, component + list, true, Element::Struct(entry.name), entry.size as usize) {
            if let (Some(&s), Some(&e)) = (system.get(w + start), system.get(w + end)) {
                hours |= hours_between(s, e);
                windows += 1;
            }
        }
    }
    if windows == 0 { ALWAYS } else { hours }
}

/// The points in the list or array at `at` (structs of the point type
/// `point` in place).
fn points_at(system: &[u8], by_name: &HashMap<u32, &Struct>, (list, at): (bool, usize), point: &Struct) -> Vec<Point> {
    let Some(place) = point.members.iter().find(|m| m.kind == kind::QUATERNION) else {
        return Vec::new();
    };
    let scenario = point.offset("ScenarioType", kind::NAME);
    let elements = schema::elements(system, at, list, Element::Struct(point.name), point.size as usize);
    elements
        .into_iter()
        .filter_map(|(_, at)| {
            let p = at + place.offset as usize;
            Some(Point {
                position: [f32_at(system, p)?, f32_at(system, p + 4)?, f32_at(system, p + 8)?],
                heading: f32_at(system, p + 12)?,
                scenario: scenario.and_then(|o| u32_at(system, at + o)).unwrap_or(0),
                hours: point_hours(system, by_name, point, at),
                item: 0,
                archive: 0,
            })
        })
        .collect()
}

/// The lists and arrays of points of a holder's type: (a list, where it
/// lies in a record, the point type).
fn point_sequences<'a>(holder: &Struct, by_name: &HashMap<u32, &'a Struct>) -> Vec<(bool, usize, &'a Struct)> {
    let lists = holder.lists().map(|l| (true, l));
    lists
        .chain(holder.arrays().map(|a| (false, a)))
        .filter_map(|(list, (_, offset, element))| match element {
            Element::Struct(t) => by_name.get(&t).filter(|s| is_point(s)).map(|s| (list, offset, *s)),
            Element::Pointer => None,
        })
        .collect()
}

/// The scenario points a directory places in the world: those of its
/// scenario regions' lists and of its map's arrays.
pub fn points(system: &[u8]) -> Vec<Point> {
    let (Some(structs), Some(blocks)) = (schema::structs_in(system), image::blocks_in(system)) else {
        return Vec::new();
    };
    let by_name: HashMap<u32, &Struct> = structs.iter().map(|s| (s.name, s)).collect();
    let mut out = Vec::new();
    for holder in ["CScenarioPointRegion", "CMapData"].iter().filter_map(|h| by_name.get(&schema::hash(h))) {
        let size = holder.size as usize;
        let sequences = point_sequences(holder, &by_name);
        if sequences.is_empty() || size == 0 {
            continue;
        }
        let records = blocks
            .iter()
            .filter(|b| b.kind == holder.name && b.segment == Segment::System)
            .flat_map(|b| (0..b.size as usize / size).map(move |n| b.offset + n * size));
        for record in records {
            for &(list, offset, point) in &sequences {
                out.extend(points_at(system, &by_name, (list, record + offset), point));
            }
        }
    }
    out
}

/// What one archetype or entity record carries: the hash of its
/// archetype's name, the types of its extensions, and the scenario types
/// of the points those hold in its space.
pub fn carried(system: &[u8]) -> Vec<crate::names::Carried> {
    let (Some(structs), Some(blocks)) = (schema::structs_in(system), image::blocks_in(system)) else {
        return Vec::new();
    };
    let by_name: HashMap<u32, &Struct> = structs.iter().map(|s| (s.name, s)).collect();
    // Extensions that hold points: their lists and arrays of points.
    let holders: HashMap<u32, Vec<(bool, usize, &Struct)>> = structs
        .iter()
        .filter(|s| s.has("offsetPosition"))
        .map(|s| (s.name, point_sequences(s, &by_name)))
        .filter(|(_, p)| !p.is_empty())
        .collect();
    let records = [(DEFINITIONS[0], "name"), (DEFINITIONS[1], "name"), (DEFINITIONS[2], "name"), ("CEntityDef", "archetypeName")];
    let mut out = Vec::new();
    for (type_name, member) in records {
        let Some(def) = by_name.get(&schema::hash(type_name)) else {
            continue;
        };
        let (Some(name), Some((extensions, _)), size @ 1..) = (def.offset(member, kind::NAME), def.array("extensions"), def.size as usize) else {
            continue;
        };
        let starts = blocks
            .iter()
            .filter(|b| b.kind == def.name && b.segment == Segment::System)
            .flat_map(|b| (0..b.size as usize / size).map(move |i| b.offset + i * size));
        out.extend(starts.filter_map(|at| carried_by(system, (&by_name, &holders), at + name, at + extensions)));
    }
    out
}

/// What the record whose name lies at `name` and whose array of
/// extensions lies at `extensions` carries; `None` without extensions.
fn carried_by(system: &[u8], (by_name, holders): (&HashMap<u32, &Struct>, &HashMap<u32, Vec<(bool, usize, &Struct)>>), name: usize, extensions: usize) -> Option<crate::names::Carried> {
    let refs = schema::elements(system, extensions, false, Element::Pointer, 0);
    let archetype = u32_at(system, name).filter(|_| !refs.is_empty())?;
    let mut scenarios: Vec<(u32, u32)> = Vec::new();
    let points = refs
        .iter()
        .flat_map(|(k, ext)| holders.get(k).into_iter().flatten().map(move |seq| (*ext, *seq)))
        .flat_map(|(ext, (list, offset, point))| points_at(system, by_name, (list, ext + offset), point));
    for p in points {
        match scenarios.iter_mut().find(|s| s.0 == p.scenario) {
            Some(s) => s.1 += 1,
            None => scenarios.push((p.scenario, 1)),
        }
    }
    Some(crate::names::Carried { archetype, extensions: refs.iter().map(|r| r.0).collect(), scenarios })
}

/// More of a scenario point than the world index keeps: its model set
/// (the hash of its name; 0 for none) and its flags' first word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointDetails {
    pub model_set: u32,
    pub flags: u32,
}

/// The details of the point of a directory that stands at `position`
/// (the nearest within a centimetre).
pub fn point_details(system: &[u8], position: [f32; 3]) -> Option<PointDetails> {
    let (structs, blocks) = (schema::structs_in(system)?, image::blocks_in(system)?);
    let point = structs.iter().find(|s| is_point(s))?;
    let place = point.members.iter().find(|m| m.kind == kind::QUATERNION)?.offset as usize;
    let model_set = point.offset("ModelSet", kind::NAME);
    let flags = point.offset("Flags", 0x65).or_else(|| point.offset("Flags", kind::U32));
    let size = point.size as usize;
    blocks
        .iter()
        .filter(|b| b.kind == point.name && b.segment == Segment::System && size > 0)
        .flat_map(|b| (0..b.size as usize / size).map(move |n| b.offset + n * size))
        .find(|&at| (0..3).all(|i| f32_at(system, at + place + 4 * i).is_some_and(|v| (v - position[i]).abs() < 0.01)))
        .map(|at| PointDetails {
            model_set: model_set.and_then(|o| u32_at(system, at + o)).unwrap_or(0),
            flags: flags.and_then(|o| u32_at(system, at + o)).unwrap_or(0),
        })
}

/// What an archetype definition says beyond its model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Archetype {
    /// The hash of its name: what placements name.
    pub name: u32,
    /// Its default draw distance.
    pub distance: f32,
    /// 0 a plain archetype, 1 a time archetype, 2 an interior's.
    pub kind: u8,
    /// The hours it exists at.
    pub hours: u32,
    /// The marks of its extensions.
    pub marks: u16,
    /// The hash of the model it draws (`assetName`) where that is not its
    /// own name, else 0: some archetypes draw a model of another name (a
    /// fragment shared by two archetypes), which a lookup by name misses.
    pub asset: u32,
}

/// The types of archetype definitions, in the order of [`Archetype::kind`].
pub const DEFINITIONS: [&str; 3] = ["CBaseArchetypeDef", "CTimeArchetypeDef", "CMloArchetypeDef"];

/// The archetypes a directory defines.
pub fn archetypes(system: &[u8]) -> Vec<Archetype> {
    let mut out = Vec::new();
    let (Some(structs), Some(blocks)) = (schema::structs_in(system), image::blocks_in(system)) else {
        return out;
    };
    let extensions = Extensions::of(&structs);
    for (n, type_name) in DEFINITIONS.iter().enumerate() {
        let Some(kind_of) = structs.iter().find(|s| s.name == schema::hash(type_name)) else {
            continue;
        };
        let (Some(name), Some(distance), size @ 1..) =
            (kind_of.offset("name", kind::NAME), kind_of.offset("lodDist", kind::F32), kind_of.size as usize)
        else {
            continue;
        };
        let time = kind_of.offset("timeFlags", kind::U32).filter(|_| n == 1);
        let asset_at = kind_of.offset("assetName", kind::NAME);
        let extension_array = kind_of.array("extensions").map(|a| a.0);
        for block in blocks.iter().filter(|b| b.kind == kind_of.name && b.segment == Segment::System) {
            for at in (0..block.size as usize / size).map(|i| block.offset + i * size) {
                let (Some(name), Some(distance)) = (u32_at(system, at + name), f32_at(system, at + distance)) else {
                    continue;
                };
                let hours = time.and_then(|t| u32_at(system, at + t)).map_or(ALWAYS, |f| f & ALWAYS);
                let asset = asset_at.and_then(|a| u32_at(system, at + a)).filter(|&a| a != name).unwrap_or(0);
                out.push(Archetype {
                    asset,
                    name,
                    distance,
                    kind: n as u8,
                    hours: if hours == 0 { ALWAYS } else { hours },
                    marks: extension_array.map_or(0, |e| extensions.marks(system, at + e)),
                });
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::schema::{hash, synthetic_directory_of};

    #[test]
    fn hours_run_from_the_start_to_the_end_past_midnight() {
        assert_eq!(hours_between(7, 19), 0b1111_1111_1111 << 7);
        assert_eq!(hours_between(22, 2), 1 << 22 | 1 << 23 | 1 | 2);
        assert_eq!(hours_between(5, 5), ALWAYS);
    }

    fn reference(block: u64, offset: u64) -> u64 {
        block | offset << 20
    }

    /// A directory of a scenario region with two points: one used from
    /// 20 to 6 by a time window, one at any hour.
    pub(crate) fn region() -> Vec<u8> {
        let (region, point, window, entry) = (hash("CScenarioPointRegion"), hash("CScenarioPointMadeUp"), hash("CWindowsMadeUp"), hash("CEntryMadeUp"));
        let structs = vec![
            // The region: a list of points in place (member 0 describes them).
            (region, 32, vec![(0, 0, kind::STRUCT, 0, point), (hash("Points"), 8, kind::LIST, 0, 0)]),
            // A point: type, model set, place and heading, components (references).
            (
                point,
                48,
                vec![
                    (hash("ScenarioType"), 0, kind::NAME, 0, 0),
                    (hash("ModelSet"), 4, kind::NAME, 0, 0),
                    (hash("Where"), 16, kind::QUATERNION, 0, 0),
                    (0, 0, kind::POINTER, 0, 0),
                    (hash("Components"), 32, kind::LIST, 3, 0),
                ],
            ),
            (window, 16, vec![(0, 0, kind::STRUCT, 0, entry), (hash("TimeWindow"), 0, kind::LIST, 0, 0)]),
            (entry, 4, vec![(hash("TimeStart"), 0, kind::U8, 0, 0), (hash("TimeEnd"), 1, kind::U8, 0, 0)]),
        ];
        // Blocks: 1 the region, 2 the points, 3 the references of the
        // first point's components, 4 the component, 5 its entries.
        let mut region_block = vec![0u8; 32];
        region_block[8..12].copy_from_slice(&2u32.to_le_bytes());
        region_block[16..24].copy_from_slice(&reference(2, 0).to_le_bytes());
        let mut points = vec![0u8; 96];
        for (n, (x, scenario)) in [(100.0f32, 7u32), (200.0, 8)].iter().enumerate() {
            let at = 48 * n;
            points[at..at + 4].copy_from_slice(&scenario.to_le_bytes());
            for (i, v) in [*x, 50.0, 3.0, 1.5].iter().enumerate() {
                points[at + 16 + 4 * i..at + 20 + 4 * i].copy_from_slice(&v.to_le_bytes());
            }
        }
        points[32..36].copy_from_slice(&1u32.to_le_bytes());
        points[40..48].copy_from_slice(&reference(3, 0).to_le_bytes());
        let components = reference(4, 0).to_le_bytes().to_vec();
        let mut component = vec![0u8; 16];
        component[0..4].copy_from_slice(&1u32.to_le_bytes());
        component[8..16].copy_from_slice(&reference(5, 0).to_le_bytes());
        let entries = vec![20, 6, 0, 0];
        synthetic_directory_of(
            &structs,
            &[(region, region_block), (point, points), (0, components), (window, component), (entry, entries)],
        )
    }

    #[test]
    fn a_region_places_its_points_with_the_hours_their_windows_give() {
        let found = points(&region());
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].position, [100.0, 50.0, 3.0]);
        assert_eq!((found[0].heading, found[0].scenario), (1.5, 7));
        assert_eq!(found[0].hours, hours_between(20, 6));
        assert_eq!((found[1].scenario, found[1].hours), (8, ALWAYS));
    }

    #[test]
    fn archetypes_say_their_hours_and_their_extensions() {
        let (base, time, door, other) = (hash("CBaseArchetypeDef"), hash("CTimeArchetypeDef"), hash("CExtensionDefDoor"), hash("CSomethingMadeUp"));
        let definition = |name: u32, timed: bool| {
            let mut members = vec![
                (hash("name"), 0, kind::NAME, 0, 0),
                (hash("lodDist"), 4, kind::F32, 0, 0),
                (0, 0, kind::POINTER, 0, 0),
                (hash("extensions"), 8, kind::ARRAY, 2, 0),
                (hash("assetName"), 20, kind::NAME, 0, 0),
            ];
            if timed {
                members.push((hash("timeFlags"), 24, kind::U32, 0, 0));
            }
            (name, 32, members)
        };
        let structs = vec![definition(base, false), definition(time, true), (door, 16, vec![]), (other, 16, vec![])];
        // Blocks: 1 two plain archetypes, 2 a time archetype, 3 the
        // references of the first's extensions, 4 a door, 5 another.
        let record = |name: u32, extensions: Option<u64>, flags: u32| {
            let mut r = vec![0u8; 32];
            r[0..4].copy_from_slice(&name.to_le_bytes());
            r[4..8].copy_from_slice(&80f32.to_le_bytes());
            if let Some(at) = extensions {
                r[8..16].copy_from_slice(&at.to_le_bytes());
                r[16..18].copy_from_slice(&2u16.to_le_bytes());
            }
            r[24..28].copy_from_slice(&flags.to_le_bytes());
            // The model drawn: its own name but for the second.
            r[20..24].copy_from_slice(&(if name == 12 { 99u32 } else { name }).to_le_bytes());
            r
        };
        let bases = [record(11, Some(reference(3, 0)), 0), record(12, None, 0)].concat();
        let timed = record(13, None, 0x001f_ff80 | 1 << 30);
        let references = [reference(4, 0).to_le_bytes(), reference(5, 0).to_le_bytes()].concat();
        let directory = synthetic_directory_of(
            &structs,
            &[(base, bases), (time, timed), (0, references), (door, vec![0; 16]), (other, vec![0; 16])],
        );
        let found = archetypes(&directory);
        assert_eq!(found.len(), 3, "{found:?}");
        assert_eq!((found[0].name, found[0].marks, found[0].hours, found[0].kind), (11, mark::DOOR | mark::OTHER, ALWAYS, 0));
        assert_eq!((found[1].name, found[1].marks), (12, 0));
        // An archetype drawing a model of another name says which; one
        // drawing its own says none.
        assert_eq!((found[0].asset, found[1].asset, found[2].asset), (0, 99, 0));
        assert_eq!((found[2].name, found[2].kind, found[2].hours), (13, 1, 0x001f_ff80));
        assert_eq!(found[2].distance, 80.0);
    }
}

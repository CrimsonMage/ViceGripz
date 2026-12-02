//! The world's lights as the maps list them for the distance: a map
//! (`CMapData`) has a struct `DistantLODLightsSOA` of arrays, one entry
//! per light at the same index in each: `position` (three floats, the
//! world's coordinates), `RGB` (a u32: red in the low byte, then green,
//! blue, and 255 in the top byte for nearly every light: the colours then
//! come out the warm whites and oranges of street lamps; read with red in
//! the top byte they came out magenta), `intensity` (a float; 0 for some) and `lightType` (a byte: 1
//! a point light, 2 a spot, 4 a capsule). The maps that hold them have
//! no entities: they are found by a pass over the archive's directories,
//! not through the placements, and kept in the cache folder
//! (`<archive>.lights`) after the first pass, with the lights of the
//! light effect extensions (`effects.rs`), read in the same pass. All of
//! it is read by the public names of types and members (`schema.rs`).

use std::path::Path;

use crate::Error;
use crate::scan::{Item, Kind};
use crate::schema::{self, Struct, kind};

mod effects;

pub use effects::Effects;

/// A light of the maps' distant lists or of a light effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub position: [f32; 3],
    pub colour: [u8; 3],
    pub intensity: f32,
    /// 1 a point light, 2 a spot, 4 a capsule.
    pub kind: u8,
    /// How far it reaches in metres (0: not given, the distant lists).
    pub reach: f32,
    /// The hours it is lit (bit n for the hour from n).
    pub hours: u32,
    /// The way a spot shines, and its cone: the cosine of its half angle
    /// (-1: all round, not a spot).
    pub direction: [f32; 3],
    pub cone: f32,
}

impl Light {
    /// A light of the distant lists (lit at every hour all round, its
    /// reach not given).
    pub fn distant(position: [f32; 3], colour: [u8; 3], intensity: f32, kind: u8) -> Light {
        Light { position, colour, intensity, kind, reach: 0.0, hours: crate::marks::ALWAYS, direction: [0.0, 0.0, -1.0], cone: -1.0 }
    }

    /// The light of a model placed by `placement` (its place and its way
    /// in the model's space).
    pub fn placed(&self, placement: &crate::world::Placement) -> Light {
        let turn = placement.turn();
        let d = self.direction;
        let way: [f32; 3] = std::array::from_fn(|r| turn[r][0] * d[0] + turn[r][1] * d[1] + turn[r][2] * d[2]);
        let length = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt().max(1e-6);
        Light { position: placement.place(self.position), direction: way.map(|v| v / length), ..*self }
    }
}

/// The lights of an archive: the distant lists, the map entities' light
/// effects in the world, and the archetypes' in their own space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub distant: Vec<Light>,
    pub effects: Effects,
}

/// Bytes of a light kept in the cache file: place, intensity, reach,
/// hours, colour and kind, the archetype's name (0 for others), the
/// direction and the cone.
const RECORD: usize = 48;
const MAGIC: &[u8; 8] = b"VGLIGHT5";
const HEADER: usize = 48;

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Where the elements of the array member `name` of the struct at `at`
/// start, and how many there are.
fn array(system: &[u8], soa: &Struct, at: usize, name: &str) -> Option<(usize, usize)> {
    let offset = soa.offset(name, kind::ARRAY)?;
    let (_, start, count) = schema::array_at(system, at + offset)?;
    Some((start, count))
}

/// The distant lights of the directory at the start of `system` (none
/// if it describes no map with them).
pub fn of_directory(system: &[u8]) -> Vec<Light> {
    let Some(structs) = schema::structs_in(system) else {
        return Vec::new();
    };
    let Some(soa) = structs.iter().find(|s| ["position", "RGB", "intensity", "lightType"].iter().all(|n| s.has(n))) else {
        return Vec::new();
    };
    let wanted = schema::hash("DistantLODLightsSOA");
    let holders = structs.iter().filter_map(|s| {
        let member = s.members.iter().find(|m| m.name == wanted && m.kind == kind::STRUCT && m.of == soa.name)?;
        Some((s, member.offset as usize))
    });
    let blocks = crate::image::blocks_in(system).unwrap_or_default();
    let mut out = Vec::new();
    for (holder, inside) in holders {
        let size = holder.size as usize;
        if size == 0 {
            continue;
        }
        let starts = blocks.iter().filter(|b| b.kind == holder.name && b.segment == crate::image::Segment::System).flat_map(|b| (0..b.size as usize / size).map(move |i| b.offset + i * size));
        for at in starts {
            out.extend(lights_at(system, soa, at + inside));
        }
    }
    out
}

/// The lights of the arrays struct at `at`.
fn lights_at(system: &[u8], soa: &Struct, at: usize) -> Vec<Light> {
    let (Some(positions), Some(colours), Some(intensities), Some(kinds)) =
        (array(system, soa, at, "position"), array(system, soa, at, "RGB"), array(system, soa, at, "intensity"), array(system, soa, at, "lightType"))
    else {
        return Vec::new();
    };
    let count = positions.1.min(colours.1).min(intensities.1).min(kinds.1);
    let float = |at: usize| u32_at(system, at).map(f32::from_bits);
    (0..count)
        .filter_map(|i| {
            let p = positions.0 + 12 * i;
            let rgb = u32_at(system, colours.0 + 4 * i)?;
            Some(Light::distant(
                [float(p)?, float(p + 4)?, float(p + 8)?],
                [rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8],
                float(intensities.0 + 4 * i)?,
                *system.get(kinds.0 + i)?,
            ))
        })
        .filter(|l| l.position.iter().all(|v| v.is_finite()))
        .collect()
}

/// The lights of every directory of an archive.
pub fn scan(bytes: &[u8], items: &[Item]) -> Found {
    let mut out = Found::default();
    for (n, item) in items.iter().enumerate() {
        if item.kind != Kind::Directory {
            continue;
        }
        if let Ok(Some(system)) = crate::image::load_system(bytes, items, n) {
            out.distant.extend(of_directory(&system));
            let effects = effects::of_directory(&system);
            out.effects.placed.extend(effects.placed);
            out.effects.archetypes.extend(effects.archetypes);
        }
    }
    out
}

fn record_bytes(out: &mut Vec<u8>, l: &Light, archetype: u32) {
    for v in l.position {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&l.intensity.to_le_bytes());
    out.extend_from_slice(&l.reach.to_le_bytes());
    out.extend_from_slice(&l.hours.to_le_bytes());
    out.extend_from_slice(&[l.colour[0], l.colour[1], l.colour[2], l.kind]);
    out.extend_from_slice(&archetype.to_le_bytes());
    for v in l.direction.iter().chain([&l.cone]) {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn to_bytes(stamp: (u64, u64), found: &Found) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let counts = [found.distant.len(), found.effects.placed.len(), found.effects.archetypes.len()];
    for word in [stamp.0, stamp.1, counts[0] as u64, counts[1] as u64, counts[2] as u64] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for l in found.distant.iter().chain(&found.effects.placed) {
        record_bytes(&mut out, l, 0);
    }
    for (archetype, l) in &found.effects.archetypes {
        record_bytes(&mut out, l, *archetype);
    }
    out
}

fn record_of(r: &[u8]) -> (u32, Light) {
    let float = |at: usize| f32::from_le_bytes(r[at..at + 4].try_into().unwrap_or_default());
    let word = |at: usize| u32::from_le_bytes(r[at..at + 4].try_into().unwrap_or_default());
    let light = Light {
        position: [float(0), float(4), float(8)],
        intensity: float(12),
        reach: float(16),
        hours: word(20),
        colour: [r[24], r[25], r[26]],
        kind: r[27],
        direction: [float(32), float(36), float(40)],
        cone: float(44),
    };
    (word(28), light)
}

fn from_bytes(bytes: &[u8], stamp: (u64, u64)) -> Option<Found> {
    let word = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    if bytes.get(..8)? != MAGIC || (word(8)?, word(16)?) != stamp {
        return None;
    }
    let counts = [usize::try_from(word(24)?).ok()?, usize::try_from(word(32)?).ok()?, usize::try_from(word(40)?).ok()?];
    let records = bytes.get(HEADER..HEADER + (counts[0] + counts[1] + counts[2]) * RECORD)?;
    let mut all = records.chunks_exact(RECORD).map(record_of);
    let distant = all.by_ref().take(counts[0]).map(|(_, l)| l).collect();
    let placed = all.by_ref().take(counts[1]).map(|(_, l)| l).collect();
    let archetypes = all.collect();
    Some(Found { distant, effects: Effects { placed, archetypes } })
}

/// The lights of the archive at `archive` (its bytes and scanned items):
/// from the cache folder where a pass kept them for the file as it is,
/// else by a pass, then kept.
pub fn kept(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item]) -> Result<Found, Error> {
    let path = crate::cachekey::archive_file(cache, archive, "lights");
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

    /// An array member's 16 bytes: a reference to `block` (counted from
    /// 1) at its start, and the count.
    fn array_bytes(block: u64, count: u16) -> Vec<u8> {
        let mut out = block.to_le_bytes().to_vec();
        out.extend_from_slice(&count.to_le_bytes());
        out.resize(16, 0);
        out
    }

    #[test]
    fn a_map_lists_its_distant_lights_in_arrays_by_name() {
        use crate::schema::{hash, synthetic_directory_of};
        // The map holds the arrays struct at +0x10; its arrays lie in
        // blocks 2 to 5: two lights.
        let mut map = vec![0u8; 0x10];
        for (block, count) in [(2, 2), (3, 2), (4, 2), (5, 2)] {
            map.extend(array_bytes(block, count));
        }
        let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let positions = floats(&[1.0, 2.0, 3.0, -4.0, 5.0, 6.5]);
        let colours: Vec<u8> = [0xffe1_f2ffu32, 0xff30_2010].iter().flat_map(|c| c.to_le_bytes()).collect();
        let structs = vec![
            (hash("Map"), 0x50, vec![(hash("DistantLODLightsSOA"), 0x10, kind::STRUCT, 0, hash("Soa"))]),
            (
                hash("Soa"),
                0x40,
                vec![
                    (0x100, 0, kind::STRUCT, 0, hash("Vec")),
                    (hash("position"), 0x00, kind::ARRAY, 0, 0),
                    (0x100, 0, kind::U32, 0, 0),
                    (hash("RGB"), 0x10, kind::ARRAY, 2, 0),
                    (0x100, 0, kind::F32, 0, 0),
                    (hash("intensity"), 0x20, kind::ARRAY, 4, 0),
                    (0x100, 0, kind::U8, 0, 0),
                    (hash("lightType"), 0x30, kind::ARRAY, 6, 0),
                ],
            ),
            (hash("Vec"), 12, vec![]),
        ];
        let directory = synthetic_directory_of(
            &structs,
            &[(hash("Map"), map), (hash("Vec"), positions), (0x15, colours), (0x21, floats(&[1050.0, 0.0])), (0x11, vec![1, 2, 0, 0])],
        );
        let lights = of_directory(&directory);
        assert_eq!(lights.len(), 2);
        assert_eq!(lights[0], Light::distant([1.0, 2.0, 3.0], [255, 242, 225], 1050.0, 1));
        assert_eq!((lights[1].position, lights[1].colour, lights[1].kind), ([-4.0, 5.0, 6.5], [0x10, 0x20, 0x30], 2));
    }

    #[test]
    fn kept_lights_read_back_for_the_same_file_only() {
        let effect = Light { reach: 2.5, hours: 0x00ff_ff00, direction: [0.0, 1.0, 0.0], cone: 0.5, ..Light::distant([7.0, 8.0, 9.0], [9, 8, 7], 1.0, 2) };
        let found = Found {
            distant: vec![Light::distant([1.0, -2.0, 3.5], [255, 242, 225], 1050.0, 1), Light::distant([0.0, 0.0, 0.0], [1, 2, 3], 0.0, 4)],
            effects: Effects { placed: vec![effect], archetypes: vec![(0xabcd, effect)] },
        };
        let bytes = to_bytes((10, 20), &found);
        assert_eq!(from_bytes(&bytes, (10, 20)), Some(found));
        assert_eq!(from_bytes(&bytes, (10, 21)), None);
    }
}

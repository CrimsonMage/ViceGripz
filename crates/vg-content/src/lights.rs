//! The world's lights as the maps list them for the distance: a map
//! (`CMapData`) has a struct `DistantLODLightsSOA` of arrays, one entry
//! per light at the same index in each: `position` (three floats, the
//! world's coordinates), `RGB` (a u32: red in the top byte, then green,
//! blue), `intensity` (a float; 0 for some) and `lightType` (a byte: 1
//! a point light, 2 a spot, 4 a capsule). The maps that hold them have
//! no entities: they are found by a pass over the archive's directories,
//! not through the placements, and kept in the cache folder
//! (`<archive>.lights`) after the first pass. All of it is read by the
//! public names of types and members (`schema.rs`).

use std::path::Path;

use crate::Error;
use crate::scan::{Item, Kind};
use crate::schema::{self, Struct, kind};

/// A light of the maps' distant lists.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub position: [f32; 3],
    pub colour: [u8; 3],
    pub intensity: f32,
    /// 1 a point light, 2 a spot, 4 a capsule.
    pub kind: u8,
}

/// Bytes of a light kept in the cache file.
const RECORD: usize = 20;
const MAGIC: &[u8; 8] = b"VGLIGHT1";
const HEADER: usize = 32;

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
            Some(Light {
                position: [float(p)?, float(p + 4)?, float(p + 8)?],
                colour: [(rgb >> 24) as u8, (rgb >> 16) as u8, (rgb >> 8) as u8],
                intensity: float(intensities.0 + 4 * i)?,
                kind: *system.get(kinds.0 + i)?,
            })
        })
        .filter(|l| l.position.iter().all(|v| v.is_finite()))
        .collect()
}

/// The distant lights of every directory of an archive.
pub fn scan(bytes: &[u8], items: &[Item]) -> Vec<Light> {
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

fn to_bytes(stamp: (u64, u64), lights: &[Light]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    for word in [stamp.0, stamp.1, lights.len() as u64] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for l in lights {
        for v in l.position {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&l.intensity.to_le_bytes());
        out.extend_from_slice(&[l.colour[0], l.colour[1], l.colour[2], l.kind]);
    }
    out
}

fn from_bytes(bytes: &[u8], stamp: (u64, u64)) -> Option<Vec<Light>> {
    let word = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    if bytes.get(..8)? != MAGIC || (word(8)?, word(16)?) != stamp {
        return None;
    }
    let count = usize::try_from(word(24)?).ok()?;
    let records = bytes.get(HEADER..HEADER + count * RECORD)?;
    let float = |r: &[u8], at: usize| f32::from_le_bytes(r[at..at + 4].try_into().unwrap_or_default());
    Some(
        records
            .chunks_exact(RECORD)
            .map(|r| Light { position: [float(r, 0), float(r, 4), float(r, 8)], intensity: float(r, 12), colour: [r[16], r[17], r[18]], kind: r[19] })
            .collect(),
    )
}

/// The distant lights of the archive at `archive` (its bytes and scanned
/// items): from the cache folder where a pass kept them for the file as
/// it is, else by a pass, then kept.
pub fn kept(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item]) -> Result<Vec<Light>, Error> {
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
        let colours: Vec<u8> = [0xfff2_e1ffu32, 0x1020_30ff].iter().flat_map(|c| c.to_le_bytes()).collect();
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
        assert_eq!(lights[0], Light { position: [1.0, 2.0, 3.0], colour: [255, 242, 225], intensity: 1050.0, kind: 1 });
        assert_eq!((lights[1].position, lights[1].colour, lights[1].kind), ([-4.0, 5.0, 6.5], [0x10, 0x20, 0x30], 2));
    }

    #[test]
    fn kept_lights_read_back_for_the_same_file_only() {
        let lights = vec![
            Light { position: [1.0, -2.0, 3.5], colour: [255, 242, 225], intensity: 1050.0, kind: 1 },
            Light { position: [0.0, 0.0, 0.0], colour: [1, 2, 3], intensity: 0.0, kind: 4 },
        ];
        let bytes = to_bytes((10, 20), &lights);
        assert_eq!(from_bytes(&bytes, (10, 20)), Some(lights));
        assert_eq!(from_bytes(&bytes, (10, 21)), None);
    }
}

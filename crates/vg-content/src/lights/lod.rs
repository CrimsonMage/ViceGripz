//! The maps' LOD lights: what the distant lists' lights lack. A map's
//! `LODLightsSOA` (`CLODLight`) holds arrays `direction` (three floats),
//! `falloff` (the reach in metres), `falloffExponent`, `coneInnerAngle`
//! and `coneOuterAngleOrCapExt` (a byte each), one entry per light of
//! the distant list of the map its `parent` names, in the same order (68
//! and 68, 191 and 191 in the samples): the LOD map holds no distant
//! lights and the distant map no LOD lights. Paired, a distant light
//! takes its LOD light's reach, direction, cone and clip plane (a street
//! lamp's spot shining down with a reach of 15 m, a sign's tiny lights a
//! reach of a few centimetres).
//!
//! The cone bytes are the half angle in 255ths of half a turn (a street
//! lamp's 42 and 99: 30 and 70 degrees; the largest seen, 127, a quarter
//! turn): the evaluator's feed on distant lights (§4) measured the
//! title's light records against them, the inner byte (member
//! `455c3938`) as the cone's inner angle.
//!
//! The clip planes (feed §4): the map holding the LOD lights holds its
//! plane list in its member `64bac4ad` (592 bytes after the arrays
//! struct, as the feed measured in the title's memory), two arrays: the
//! planes (`3ebf81d5`: unit normal and offset, four floats) and each
//! one's float f, its soft width (`6e9c2bb6`). A light's u32 `0e852fda`
//! gives the first of its planes in the low half and the end in the high
//! half (most lights one or none; 130,761 of the levels' 492,298 have
//! one). The struct's array `89a1b8c1` is not the planes: 32 bytes of
//! world coordinates per group of lights (bounds, read as such). The title's light record holds the plane as
//! (normal / |f|, w / |f| + 1 if f > 0), so the light is multiplied by
//! sat(dot(normal, surface - light) / |f| + w / |f| (+ 1))², whole on its
//! side and fading to nothing over |f| metres. A plane with f = 0 is left
//! out (its record form was not seen).

use crate::schema::{self, Struct, kind};

use super::{Light, MapLights};

/// The type of a spot light.
const SPOT: u8 = 2;
/// A spot's half angle at most (degrees): wider is lit all round.
const WIDEST: f32 = 89.0;
/// The members of `CLODLight` known by their hashes only: the inner
/// cone's byte and a light's range of planes.
const INNER: u32 = 0x455c_3938;
const PLANE_RANGE: u32 = 0x0e85_2fda;
/// The map's member holding its plane list (`CMapData`), and the list's
/// two arrays (planes, widths) at the start of its two 16-byte slots.
pub const PLANE_LIST: u32 = 0x64ba_c4ad;
const PLANE_WIDTHS: usize = 16;

/// A LOD light: what it gives its distant light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lod {
    pub direction: [f32; 3],
    pub falloff: f32,
    /// The cone's inner and outer half angles in 255ths of half a turn
    /// (the outer a capsule's extent for a capsule).
    pub inner: u8,
    pub outer: u8,
    /// Its clip plane in the title's record form (all zero none).
    pub plane: [f32; 4],
}

/// Where the elements of the array member `name` of the struct at `at`
/// start, and how many there are.
fn array(system: &[u8], soa: &Struct, at: usize, name: &str) -> Option<(usize, usize)> {
    let offset = soa.offset(name, kind::ARRAY)?;
    let (_, start, count) = schema::array_at(system, at + offset)?;
    Some((start, count))
}

/// The same for a member known by its hash only.
fn array_by_hash(system: &[u8], soa: &Struct, at: usize, name: u32) -> Option<(usize, usize)> {
    let offset = soa
        .members
        .iter()
        .find(|m| m.name == name && m.kind == kind::ARRAY)?
        .offset as usize;
    let (_, start, count) = schema::array_at(system, at + offset)?;
    Some((start, count))
}

fn float(system: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(system.get(at..at + 4)?.try_into().ok()?))
}

/// A plane (unit normal and offset) and its width `f` in the title's
/// record form: none (all zero) where the width is 0 or a value is not
/// finite.
pub fn record_plane([nx, ny, nz, w]: [f32; 4], f: f32) -> [f32; 4] {
    if f == 0.0 || ![nx, ny, nz, w, f].iter().all(|v| v.is_finite()) {
        return [0.0; 4];
    }
    let width = f.abs();
    let side = if f > 0.0 { 1.0 } else { 0.0 };
    [nx / width, ny / width, nz / width, w / width + side]
}

/// The plane `n` of the map's plane list at `list` in record form.
fn listed_plane(system: &[u8], list: usize, n: usize) -> Option<[f32; 4]> {
    let (_, planes, count) = schema::array_at(system, list)?;
    let (_, widths, widths_count) = schema::array_at(system, list + PLANE_WIDTHS)?;
    if n >= count.min(widths_count) {
        return None;
    }
    let at = planes + 16 * n;
    let plane = [float(system, at)?, float(system, at + 4)?, float(system, at + 8)?, float(system, at + 12)?];
    Some(record_plane(plane, float(system, widths + 4 * n)?))
}

/// The LOD lights of the arrays struct at `at` (its type `soa`), their
/// planes from the map's plane list at `plane_list` where it has one.
pub fn lods_at(system: &[u8], soa: &Struct, at: usize, plane_list: Option<usize>) -> Vec<Lod> {
    let (Some(directions), Some(falloffs), Some(outers)) = (array(system, soa, at, "direction"), array(system, soa, at, "falloff"), array(system, soa, at, "coneOuterAngleOrCapExt")) else {
        return Vec::new();
    };
    let inners = array_by_hash(system, soa, at, INNER).filter(|i| i.1 >= directions.1);
    let ranges = array_by_hash(system, soa, at, PLANE_RANGE).filter(|r| r.1 >= directions.1);
    // A light's first plane (the title's record holds one).
    let plane_of = |i: usize| -> [f32; 4] {
        let (Some(list), Some((ranges_at, _))) = (plane_list, ranges) else {
            return [0.0; 4];
        };
        let Some(range) = system.get(ranges_at + 4 * i..ranges_at + 4 * i + 4) else {
            return [0.0; 4];
        };
        let first = usize::from(u16::from_le_bytes([range[0], range[1]]));
        let end = usize::from(u16::from_le_bytes([range[2], range[3]]));
        if first >= end {
            return [0.0; 4];
        }
        listed_plane(system, list, first).unwrap_or([0.0; 4])
    };
    let count = directions.1.min(falloffs.1).min(outers.1);
    (0..count)
        .map_while(|i| {
            let d = directions.0 + 12 * i;
            Some(Lod {
                direction: [float(system, d)?, float(system, d + 4)?, float(system, d + 8)?],
                falloff: float(system, falloffs.0 + 4 * i)?,
                inner: inners
                    .and_then(|(start, _)| system.get(start + i).copied())
                    .unwrap_or(0),
                outer: *system.get(outers.0 + i)?,
                plane: plane_of(i),
            })
        })
        .collect()
}

/// The cosine of a cone byte's half angle.
fn cone_cosine(byte: u8) -> f32 {
    (f32::from(byte) * 180.0 / 255.0)
        .max(1.0)
        .to_radians()
        .cos()
}

/// `light` with what its LOD light gives it: reach, direction, a spot's
/// cone and its clip plane.
fn paired(light: &Light, lod: &Lod) -> Light {
    let length = lod.direction.iter().map(|v| v * v).sum::<f32>().sqrt();
    let direction = if length > 1e-3 { lod.direction.map(|v| v / length) } else { light.direction };
    let degrees = f32::from(lod.outer) * 180.0 / 255.0;
    let spot = light.kind == SPOT && degrees < WIDEST;
    let cone = if spot { cone_cosine(lod.outer) } else { -1.0 };
    let inner = if spot && lod.inner < lod.outer {
        cone_cosine(lod.inner)
    } else {
        -1.0
    };
    let reach = if lod.falloff.is_finite() {
        lod.falloff.max(0.0)
    } else {
        0.0
    };
    Light {
        reach,
        direction,
        cone,
        inner,
        plane: lod.plane,
        ..*light
    }
}

/// Gives each map's distant lights what the LOD lights of the map whose
/// parent it is give them, where both list as many.
pub fn pair(maps: &mut [MapLights]) {
    let lods: Vec<(u32, Vec<Lod>)> = maps.iter_mut().filter(|m| !m.lod.is_empty() && m.parent != 0).map(|m| (m.parent, std::mem::take(&mut m.lod))).collect();
    let mut by_name: std::collections::HashMap<u32, Vec<Lod>> = lods.into_iter().collect();
    for map in maps.iter_mut().filter(|m| !m.distant.is_empty()) {
        let Some(lods) = by_name.remove(&map.name) else {
            continue;
        };
        if lods.len() != map.distant.len() {
            continue;
        }
        for (light, lod) in map.distant.iter_mut().zip(&lods) {
            *light = paired(light, lod);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lod_map_gives_its_parents_distant_lights_their_reach_and_cone() {
        let spot = Light::distant([1.0, 2.0, 3.0], [255; 3], 100.0, SPOT);
        let point = Light::distant([4.0, 5.0, 6.0], [255; 3], 50.0, 1);
        let lods = vec![
            Lod {
                direction: [0.0, 0.0, -2.0],
                falloff: 15.0,
                inner: 42,
                outer: 85,
                plane: [0.0, 0.0, 0.2, 1.0374],
            },
            Lod {
                direction: [1.0, 0.0, 0.0],
                falloff: 0.2,
                inner: 0,
                outer: 10,
                plane: [0.0; 4],
            },
        ];
        let mut maps = vec![
            MapLights { name: 0x10, parent: 0, distant: vec![spot, point], lod: Vec::new() },
            MapLights { name: 0x11, parent: 0x10, distant: Vec::new(), lod: lods },
            // A map whose LOD list does not match is left as it is.
            MapLights {
                name: 0x20,
                parent: 0,
                distant: vec![spot],
                lod: Vec::new(),
            },
            MapLights {
                name: 0x21,
                parent: 0x20,
                distant: Vec::new(),
                lod: vec![
                    Lod {
                        direction: [0.0; 3],
                        falloff: 1.0,
                        inner: 0,
                        outer: 1,
                        plane: [0.0; 4]
                    };
                    2
                ],
            },
        ];
        pair(&mut maps);
        let [lit_spot, lit_point] = [maps[0].distant[0], maps[0].distant[1]];
        assert_eq!((lit_spot.reach, lit_spot.direction), (15.0, [0.0, 0.0, -1.0]));
        assert!((lit_spot.cone - 60f32.to_radians().cos()).abs() < 1e-4);
        assert!((lit_spot.inner - (42.0f32 * 180.0 / 255.0).to_radians().cos()).abs() < 1e-4);
        assert_eq!(lit_spot.plane, [0.0, 0.0, 0.2, 1.0374]);
        assert_eq!((lit_point.reach, lit_point.cone), (0.2, -1.0));
        assert_eq!(maps[2].distant[0], spot);
    }

    #[test]
    fn a_plane_takes_the_title_s_record_form() {
        // The tower light of the evaluator's feed: up, w 0.187, width 5.
        let soft_below = record_plane([0.0, 0.0, 1.0, 0.187], 5.0);
        assert!(
            (soft_below[2] - 0.2).abs() < 1e-6
                && (soft_below[3] - (0.187 / 5.0 + 1.0)).abs() < 1e-6
        );
        // A negative width: nothing behind the plane, whole |f| in front.
        assert_eq!(
            record_plane([1.0, 0.0, 0.0, -0.5], -0.25),
            [4.0, 0.0, 0.0, -2.0]
        );
        assert_eq!(record_plane([0.0, 0.0, 1.0, 0.0], 0.0), [0.0; 4]);
    }
}

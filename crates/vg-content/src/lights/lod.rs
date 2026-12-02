//! The maps' LOD lights: what the distant lists' lights lack. A map's
//! `LODLightsSOA` (`CLODLight`) holds arrays `direction` (three floats),
//! `falloff` (the reach in metres), `falloffExponent`, `coneInnerAngle`
//! and `coneOuterAngleOrCapExt` (a byte each), one entry per light of
//! the distant list of the map its `parent` names, in the same order (68
//! and 68, 191 and 191 in the samples): the LOD map holds no distant
//! lights and the distant map no LOD lights. Paired, a distant light
//! takes its LOD light's reach, direction and cone (a street lamp's
//! spot shining down with a reach of 15 m, a sign's tiny lights a reach of
//! a few centimetres).
//!
//! The cone bytes are taken as the half angle in 255ths of half a turn
//! (a street lamp's 42 and 99: 30 and 70 degrees; the largest seen, 127,
//! a quarter turn): a reading of the samples, not confirmed.

use crate::schema::{self, Struct, kind};

use super::{Light, MapLights};

/// The type of a spot light.
const SPOT: u8 = 2;
/// A spot's half angle at most (degrees): wider is lit all round.
const WIDEST: f32 = 89.0;

/// A LOD light: what it gives its distant light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lod {
    pub direction: [f32; 3],
    pub falloff: f32,
    /// The cone's outer half angle in 255ths of half a turn (a capsule's
    /// extent for a capsule).
    pub outer: u8,
}

/// Where the elements of the array member `name` of the struct at `at`
/// start, and how many there are.
fn array(system: &[u8], soa: &Struct, at: usize, name: &str) -> Option<(usize, usize)> {
    let offset = soa.offset(name, kind::ARRAY)?;
    let (_, start, count) = schema::array_at(system, at + offset)?;
    Some((start, count))
}

fn float(system: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(system.get(at..at + 4)?.try_into().ok()?))
}

/// The LOD lights of the arrays struct at `at` (its type `soa`).
pub fn lods_at(system: &[u8], soa: &Struct, at: usize) -> Vec<Lod> {
    let (Some(directions), Some(falloffs), Some(outers)) = (array(system, soa, at, "direction"), array(system, soa, at, "falloff"), array(system, soa, at, "coneOuterAngleOrCapExt")) else {
        return Vec::new();
    };
    let count = directions.1.min(falloffs.1).min(outers.1);
    (0..count)
        .map_while(|i| {
            let d = directions.0 + 12 * i;
            Some(Lod {
                direction: [float(system, d)?, float(system, d + 4)?, float(system, d + 8)?],
                falloff: float(system, falloffs.0 + 4 * i)?,
                outer: *system.get(outers.0 + i)?,
            })
        })
        .collect()
}

/// `light` with what its LOD light gives it: reach, direction, and a
/// spot's cone.
fn paired(light: &Light, lod: &Lod) -> Light {
    let length = lod.direction.iter().map(|v| v * v).sum::<f32>().sqrt();
    let direction = if length > 1e-3 { lod.direction.map(|v| v / length) } else { light.direction };
    let degrees = f32::from(lod.outer) * 180.0 / 255.0;
    let cone = if light.kind == SPOT && degrees < WIDEST { degrees.max(1.0).to_radians().cos() } else { -1.0 };
    let reach = if lod.falloff.is_finite() { lod.falloff.max(0.0) } else { 0.0 };
    Light { reach, direction, cone, ..*light }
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
        let lods = vec![Lod { direction: [0.0, 0.0, -2.0], falloff: 15.0, outer: 85 }, Lod { direction: [1.0, 0.0, 0.0], falloff: 0.2, outer: 10 }];
        let mut maps = vec![
            MapLights { name: 0x10, parent: 0, distant: vec![spot, point], lod: Vec::new() },
            MapLights { name: 0x11, parent: 0x10, distant: Vec::new(), lod: lods },
            // A map whose LOD list does not match is left as it is.
            MapLights { name: 0x20, parent: 0, distant: vec![spot], lod: Vec::new() },
            MapLights { name: 0x21, parent: 0x20, distant: Vec::new(), lod: vec![Lod { direction: [0.0; 3], falloff: 1.0, outer: 1 }; 2] },
        ];
        pair(&mut maps);
        let [lit_spot, lit_point] = [maps[0].distant[0], maps[0].distant[1]];
        assert_eq!((lit_spot.reach, lit_spot.direction), (15.0, [0.0, 0.0, -1.0]));
        assert!((lit_spot.cone - 60f32.to_radians().cos()).abs() < 1e-4);
        assert_eq!((lit_point.reach, lit_point.cone), (0.2, -1.0));
        assert_eq!(maps[2].distant[0], spot);
    }
}

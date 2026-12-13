//! The lights the light effect extensions carry: a
//! `CExtensionDefLightEffect` on an entity or an archetype holds an
//! `offsetPosition` and an array `instances` of `CLightAttrDef` (672
//! bytes each; 1,182,018 of them in the levels' archive, in 141,315
//! extensions), each a light in its owner's space.
//!
//! A `CLightAttrDef`'s members are found by their names: `posn` (three
//! floats), `colour` (three bytes), `intensity` (1 in most), `falloff`
//! (its reach in metres, 1 to 2 for most), `timeFlags` (the low 24 bits
//! the hours it is lit), `direction` and the cone's `coneOuterAngle`
//! and `coneInnerAngle` (degrees), `lightType` (1 a point, 2 a spot, 4
//! a capsule; 1 in the samples).
//!
//! A light may hang on a bone of its model (`boneId`: the hash of the
//! bone's name in lower case; most of a street lamp's lights hang on its
//! head): its place is then in the bone's space, and an archetype's are
//! moved to the bone by `lights::on_bones` once the model's skeleton is
//! read. An entity's lights on a bone are left out (its skeleton is not
//! read here). A light on no bone within [`AT_ORIGIN`] of its model's
//! origin is left out too: drawn there it lit the foot of a pole.
//!
//! An entity's lights are placed by its record (position and turn) when
//! its directory is a map's (it has a `CMapData`); an interior's entity's
//! are kept in its space by the entity's number, for the interior's
//! placed entities to take; an archetype's are kept in its space with its
//! name, for its placements to take.

use crate::schema::{self, Element, Struct, kind};
use crate::world::Fields;

use super::Light;

/// Lights on no bone nearer than this to their model's origin are left
/// out (metres).
const AT_ORIGIN: f32 = 0.25;
/// The type of a spot light.
const SPOT: u8 = 2;

/// What a directory's light effects hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effects {
    /// The lights of a map's entities, in the world.
    pub placed: Vec<Light>,
    /// The lights of archetypes, in each archetype's space, by the hash of
    /// the archetype's name.
    pub archetypes: Vec<(u32, Light)>,
    /// The lights of interiors' entities, in each entity's space, by the
    /// item of the interior's directory and the entity's number among the
    /// directory's entity records (as `world::Placement::item` and
    /// `ordinal` of an interior's entity give them).
    pub interior: Vec<(u32, u32, Light)>,
}

/// Where a `CLightAttrDef`'s members lie.
struct Layout {
    size: usize,
    position: usize,
    colour: usize,
    intensity: usize,
    falloff: usize,
    light_type: usize,
    hours: Option<usize>,
    direction: Option<usize>,
    cone: Option<usize>,
    inner: Option<usize>,
    bone: Option<usize>,
    corona: Option<(usize, usize)>,
}

impl Layout {
    fn of(s: &Struct) -> Option<Layout> {
        Some(Layout {
            size: s.size as usize,
            position: s.member_offset(schema::hash("posn"))?,
            colour: s.member_offset(schema::hash("colour"))?,
            intensity: s.member_offset(schema::hash("intensity"))?,
            falloff: s.member_offset(schema::hash("falloff"))?,
            light_type: s.member_offset(schema::hash("lightType"))?,
            hours: s.member_offset(schema::hash("timeFlags")),
            direction: s.member_offset(schema::hash("direction")),
            cone: s.member_offset(schema::hash("coneOuterAngle")),
            inner: s.member_offset(schema::hash("coneInnerAngle")),
            bone: s.member_offset(schema::hash("boneId")),
            corona: s.member_offset(schema::hash("coronaSize")).zip(s.member_offset(schema::hash("coronaIntensity"))),
        })
    }

    /// The light of the record at `at`, `offset` added to its place.
    fn read(&self, system: &[u8], at: usize, offset: [f32; 3]) -> Option<Light> {
        let record = system.get(at..at + self.size)?;
        let float = |at: usize| Some(f32::from_le_bytes(record.get(at..at + 4)?.try_into().ok()?));
        let local = [float(self.position)?, float(self.position + 4)?, float(self.position + 8)?];
        let bone = self.bone.and_then(|b| Some(u32::from_le_bytes(record.get(b..b + 4)?.try_into().ok()?))).unwrap_or(0);
        if bone == 0 && local.iter().map(|v| v * v).sum::<f32>() < AT_ORIGIN * AT_ORIGIN {
            return None;
        }
        let position = [local[0] + offset[0], local[1] + offset[1], local[2] + offset[2]];
        let colour = [*record.get(self.colour)?, *record.get(self.colour + 1)?, *record.get(self.colour + 2)?];
        let hours = self.hours.and_then(|h| Some(u32::from_le_bytes(record.get(h..h + 4)?.try_into().ok()?)));
        let kind = *record.get(self.light_type)?;
        let direction = self.direction.and_then(|d| Some([float(d)?, float(d + 4)?, float(d + 8)?])).unwrap_or([0.0, 0.0, -1.0]);
        // A spot's cone as the cosine of its half angle; others none.
        let cone = self.cone.and_then(float).filter(|_| kind == SPOT).map_or(-1.0, |degrees| degrees.clamp(1.0, 89.0).to_radians().cos());
        // Its inner cone, where given and inside the outer.
        let inner = self
            .inner
            .and_then(float)
            .filter(|_| kind == SPOT)
            .map(|degrees| degrees.clamp(0.0, 89.0).to_radians().cos())
            .filter(|&c| c > cone)
            .unwrap_or(-1.0);
        let light = Light {
            position,
            colour,
            intensity: float(self.intensity)?,
            kind,
            reach: float(self.falloff)?.max(0.0),
            hours: hours.map_or(crate::marks::ALWAYS, |h| h & crate::marks::ALWAYS),
            direction,
            cone,
            inner,
            plane: [0.0; 4],
            bone,
            corona: self.corona.and_then(|(size, intensity)| Some([float(size)?, float(intensity)?])).unwrap_or([0.0; 2]),
            category: 0,
            distant: false,
            room: (0, 0),
        };
        light.position.iter().all(|v| v.is_finite() && v.abs() < 1e5).then_some(light)
    }
}

/// The lights of the light effect at `at` (its struct `effect`).
fn effect_lights(system: &[u8], effect: &Struct, at: usize, layout: &Layout) -> Vec<Light> {
    let offset = effect.offset("offsetPosition", kind::VEC3_PADDED).or_else(|| effect.offset("offsetPosition", kind::VEC3));
    let float = |at: usize| system.get(at..at + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap_or_default())).unwrap_or(0.0);
    let offset = offset.map_or([0.0; 3], |o| [float(at + o), float(at + o + 4), float(at + o + 8)]);
    let Some((instances, element)) = effect.array("instances") else {
        return Vec::new();
    };
    schema::elements(system, at + instances, false, element, layout.size)
        .into_iter()
        .filter_map(|(_, record)| layout.read(system, record, offset))
        .collect()
}

/// The lights the light effects among the references at `at` (an array
/// of references to extensions) hold.
fn lights_of(system: &[u8], at: usize, effect: &Struct, layout: &Layout) -> Vec<Light> {
    schema::elements(system, at, false, Element::Pointer, 0)
        .into_iter()
        .filter(|(kind_of, _)| *kind_of == effect.name)
        .flat_map(|(_, effect_at)| effect_lights(system, effect, effect_at, layout))
        .collect()
}

/// The records of struct `s` in the directory's blocks.
fn records<'a>(blocks: &'a [crate::image::Block], s: &'a Struct) -> impl Iterator<Item = usize> + 'a {
    let size = s.size as usize;
    blocks
        .iter()
        .filter(move |b| size > 0 && b.kind == s.name && b.segment == crate::image::Segment::System)
        .flat_map(move |b| (0..b.size as usize / size).map(move |i| b.offset + i * size))
}

/// What one directory's reader needs: its bytes and blocks, the light
/// effect's struct and the light's layout.
struct Directory<'a> {
    system: &'a [u8],
    blocks: Vec<crate::image::Block>,
    effect: &'a Struct,
    layout: Layout,
}

impl Directory<'_> {
    /// The lights of the entities of struct `s` (whose extensions lie at
    /// `extensions`), placed by each entity's record.
    fn entities(&self, s: &Struct, entity: &Fields, extensions: usize, out: &mut Vec<Light>) {
        for at in records(&self.blocks, s) {
            let Some(placement) = self.system.get(at..at + entity.size).and_then(|r| entity.read(r, 0)) else {
                continue;
            };
            for light in lights_of(self.system, at + extensions, self.effect, &self.layout).into_iter().filter(|l| l.bone == 0) {
                out.push(Light { position: placement.place(light.position), ..light });
            }
        }
    }

    /// The lights of the entities of struct `s` of an interior's
    /// definition, in each entity's space, by the entity's number.
    fn interior_entities(&self, s: &Struct, extensions: usize, out: &mut Vec<(u32, u32, Light)>) {
        for (ordinal, at) in records(&self.blocks, s).enumerate() {
            let lights = lights_of(self.system, at + extensions, self.effect, &self.layout);
            out.extend(lights.into_iter().filter(|l| l.bone == 0).map(|l| (0, ordinal as u32, l)));
        }
    }

    /// The lights of the archetypes of struct `s` (their name at `name`),
    /// in their own space.
    fn archetypes(&self, s: &Struct, name: usize, extensions: usize, out: &mut Vec<(u32, Light)>) {
        for at in records(&self.blocks, s) {
            let Some(archetype) = self.system.get(at + name..at + name + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap_or_default())) else {
                continue;
            };
            out.extend(lights_of(self.system, at + extensions, self.effect, &self.layout).into_iter().map(|l| (archetype, l)));
        }
    }
}

/// The light effects' lights of the directory at the start of `system`.
pub fn of_directory(system: &[u8]) -> Effects {
    let mut out = Effects::default();
    let Some(structs) = schema::structs_in(system) else {
        return out;
    };
    let effect_name = schema::hash("CExtensionDefLightEffect");
    let (Some(effect), Some(layout)) =
        (structs.iter().find(|s| s.name == effect_name), structs.iter().find(|s| s.name == schema::hash("CLightAttrDef")).and_then(Layout::of))
    else {
        return out;
    };
    let directory = Directory { system, blocks: crate::image::blocks_in(system).unwrap_or_default(), effect, layout };
    let map = structs.iter().any(|s| s.name == schema::hash("CMapData"));
    for s in &structs {
        let Some((extensions, _)) = s.array("extensions") else {
            continue;
        };
        match (Fields::of(s), map, s.offset("name", kind::NAME)) {
            (Some(entity), true, _) => directory.entities(s, &entity, extensions, &mut out.placed),
            (Some(_), false, _) => directory.interior_entities(s, extensions, &mut out.interior),
            (None, _, Some(name)) => directory.archetypes(s, name, extensions, &mut out.archetypes),
            (None, _, None) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{hash, synthetic_directory_of};

    /// An array member's 16 bytes: a reference to `block` (counted from
    /// 1) at its start, and the count.
    fn array_bytes(block: u64, count: u16) -> Vec<u8> {
        let mut out = block.to_le_bytes().to_vec();
        out.extend_from_slice(&count.to_le_bytes());
        out.resize(16, 0);
        out
    }

    fn floats(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// A light record of `CLightAttrDef`'s made-up layout below.
    fn light(posn: [f32; 3], kind_of: u32, colour: [u8; 3]) -> Vec<u8> {
        light_on(posn, kind_of, colour, 0)
    }

    /// As [`light`], hanging on the bone `bone`.
    fn light_on(posn: [f32; 3], kind_of: u32, colour: [u8; 3], bone: u32) -> Vec<u8> {
        let mut out = floats(&posn);
        out.extend(floats(&[1.0, 2.5]));
        out.extend_from_slice(&0x00ff_ff00u32.to_le_bytes());
        out.extend_from_slice(&kind_of.to_le_bytes());
        out.extend_from_slice(&colour);
        out.push(0);
        out.extend(floats(&[0.0, 1.0, 0.0, 60.0]));
        out.extend_from_slice(&bone.to_le_bytes());
        out
    }

    /// A directory of an entity and an archetype with light effects: a
    /// map's when `map`, else an interior's definition's.
    fn directory(map: bool) -> Vec<u8> {
        let attr = hash("CLightAttrDef");
        let map_type = if map { hash("CMapData") } else { hash("Other") };
        let structs = vec![
            (map_type, 16, vec![]),
            (
                hash("CEntityDef"),
                0x30,
                vec![
                    (hash("rotation"), 0x00, kind::QUATERNION, 0, 0),
                    (hash("position"), 0x10, kind::VEC3, 0, 0),
                    (hash("archetypeName"), 0x1c, kind::NAME, 0, 0),
                    (0x100, 0, kind::POINTER, 0, 0),
                    (hash("extensions"), 0x20, kind::ARRAY, 3, 0),
                ],
            ),
            (hash("CExtensionDefLightEffect"), 0x20, vec![(hash("offsetPosition"), 0x00, kind::VEC3, 0, 0), (0x100, 0, kind::STRUCT, 0, attr), (hash("instances"), 0x10, kind::ARRAY, 1, 0)]),
            (
                attr,
                0x34,
                vec![
                    (hash("posn"), 0x00, 0x50, 0, 0),
                    (hash("intensity"), 0x0c, kind::F32, 0, 0),
                    (hash("falloff"), 0x10, kind::F32, 0, 0),
                    (hash("timeFlags"), 0x14, kind::U32, 0, 0),
                    (hash("lightType"), 0x18, kind::U8, 0, 0),
                    (hash("colour"), 0x1c, 0x50, 0, 0),
                    (hash("direction"), 0x20, 0x50, 0, 0),
                    (hash("coneOuterAngle"), 0x2c, kind::F32, 0, 0),
                    (hash("boneId"), 0x30, kind::U32, 0, 0),
                ],
            ),
            (hash("CBaseArchetypeDef"), 0x20, vec![(hash("name"), 0x00, kind::NAME, 0, 0), (0x100, 0, kind::POINTER, 0, 0), (hash("extensions"), 0x10, kind::ARRAY, 1, 0)]),
        ];
        let mut entity = floats(&[0.0, 0.0, 0.0, 1.0, 100.0, 200.0, 10.0]);
        entity.extend_from_slice(&0x1234u32.to_le_bytes());
        entity.extend(array_bytes(3, 1));
        let mut effect = floats(&[1.0, 2.0, 3.0, 0.0]);
        effect.extend(array_bytes(5, 4));
        let mut archetype = 0x5678u32.to_le_bytes().to_vec();
        archetype.resize(0x10, 0);
        archetype.extend(array_bytes(7, 1));
        // Two lights, one on a bone at the bone's origin, and one at the
        // model's origin on no bone (left out).
        let lights = [light([0.5, 0.0, 1.0], 1, [255, 200, 100]), light([0.0, 0.0, 2.0], 2, [10, 20, 30]), light_on([0.0; 3], 1, [1, 2, 3], 0xb0e), light([0.0; 3], 1, [1, 2, 3])].concat();
        let blocks = [
            (hash("CEntityDef"), entity),
            (map_type, vec![0; 16]),
            (0x07, 4u64.to_le_bytes().to_vec()),
            (hash("CExtensionDefLightEffect"), effect),
            (attr, lights),
            (hash("CBaseArchetypeDef"), archetype),
            (0x07, 4u64.to_le_bytes().to_vec()),
        ];
        synthetic_directory_of(&structs, &blocks)
    }

    #[test]
    fn an_interiors_entities_keep_their_lights_by_number() {
        let found = of_directory(&directory(false));
        assert!(found.placed.is_empty());
        assert_eq!(found.interior.len(), 2);
        assert_eq!((found.interior[0].1, found.interior[0].2.position), (0, [1.5, 2.0, 4.0]));
        assert_eq!(found.archetypes.len(), 3);
    }

    #[test]
    fn light_effects_place_their_lights_by_entity_and_keep_them_by_archetype() {
        let found = of_directory(&directory(true));
        assert!(found.interior.is_empty());
        // The entity's light on a bone is left out (its skeleton is not read).
        assert_eq!(found.placed.len(), 2);
        let first = found.placed[0];
        assert_eq!(first.position, [101.5, 202.0, 14.0]);
        assert_eq!((first.colour, first.kind, first.intensity, first.reach, first.hours), ([255, 200, 100], 1, 1.0, 2.5, 0x00ff_ff00));
        assert_eq!(found.placed[1].position, [101.0, 202.0, 15.0]);
        // The archetype's are in its own space, with its name.
        assert_eq!(found.archetypes.len(), 3);
        assert_eq!((found.archetypes[2].1.bone, found.archetypes[2].1.position), (0xb0e, [1.0, 2.0, 3.0]));
        assert_eq!(found.archetypes[0].0, 0x5678);
        assert_eq!(found.archetypes[1].1.position, [1.0, 2.0, 5.0]);
        assert_eq!(found.archetypes[1].1.kind, 2);
        // A spot keeps its direction and cone; a point has none.
        assert_eq!(found.archetypes[1].1.direction, [0.0, 1.0, 0.0]);
        assert!((found.archetypes[1].1.cone - 0.5).abs() < 1e-5);
        assert_eq!(found.placed[0].cone, -1.0);
    }
}

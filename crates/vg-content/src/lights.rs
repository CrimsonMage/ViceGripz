//! The world's lights as the maps list them for the distance: a map
//! (`CMapData`) has a struct `DistantLODLightsSOA` of arrays, one entry
//! per light at the same index in each: `position` (three floats, the
//! world's coordinates), `RGB` (a u32: red in the low byte, then green,
//! blue, and 255 in the top byte for nearly every light: the colours then
//! come out the warm whites and oranges of street lamps; read with red in
//! the top byte they came out magenta), `intensity` (a float; 0 for some) and `lightType` (a byte: 1
//! a point light, 2 a spot, 4 a capsule), and one `category` (a u16) for
//! all of them (0 small, 1 medium, 2 large). The maps that hold them have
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
pub mod lod;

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
    /// A spot's inner cone: the cosine of the half angle within which it
    /// is whole (-1: not given; the light is then softened over the outer
    /// fifth of its cone, `lamps.rs`).
    pub inner: f32,
    /// Its clip plane in the title's record form (`lod.rs`): the light is
    /// multiplied by sat(dot(xyz, surface - light) + w)²; all zero none.
    pub plane: [f32; 4],
    /// The bone of its model it hangs on: the hash of the bone's name in
    /// lower case (0: none; its place is then in the model's space, else
    /// in the bone's until [`on_bones`] moves it).
    pub bone: u32,
    /// Its corona: size and intensity (0 for the distant lists).
    pub corona: [f32; 2],
    /// A distant list's `category` (0 small, 1 medium, 2 large: how far
    /// off the title starts drawing its lights as points); 0 for others.
    pub category: u8,
    /// Of a distant list (else of a light effect).
    pub distant: bool,
    /// The room it stands in, for an interior's light: its interior
    /// instance (as [`crate::world::Placement::inside`]: 1 + its number,
    /// 0 for none) and its room among the interior's (0 the outside).
    /// Taken from the placement it is placed by; not kept in the cache.
    pub room: (u32, u16),
}

impl Light {
    /// A light of the distant lists (lit at every hour all round, its
    /// reach not given until its LOD light gives it: `lod.rs`).
    pub fn distant(position: [f32; 3], colour: [u8; 3], intensity: f32, kind: u8) -> Light {
        Light { position, colour, intensity, kind, reach: 0.0, hours: crate::marks::ALWAYS, direction: [0.0, 0.0, -1.0], cone: -1.0, inner: -1.0, plane: [0.0; 4], bone: 0, corona: [0.0; 2], category: 0, distant: true, room: (0, 0) }
    }

    /// The light of a model placed by `placement` (its place and its way
    /// in the model's space).
    pub fn placed(&self, placement: &crate::world::Placement) -> Light {
        let turn = placement.turn();
        let d = self.direction;
        let way: [f32; 3] = std::array::from_fn(|r| turn[r][0] * d[0] + turn[r][1] * d[1] + turn[r][2] * d[2]);
        let length = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt().max(1e-6);
        let room = if placement.inside != 0 { (placement.inside, placement.room) } else { self.room };
        Light { position: placement.place(self.position), direction: way.map(|v| v / length), room, ..*self }
    }
}

/// Moves the archetypes' lights that hang on a bone ([`Light::bone`])
/// from the bone's space into the model's, by the skeleton
/// `skeleton_of` gives for an archetype's name (read once per
/// archetype); a light whose bone is not found is left out.
pub fn on_bones(archetypes: &mut Vec<(u32, Light)>, mut skeleton_of: impl FnMut(u32) -> Option<crate::skeleton::Skeleton>) {
    let mut skeletons: std::collections::HashMap<u32, Option<crate::skeleton::Skeleton>> = std::collections::HashMap::new();
    archetypes.retain_mut(|(archetype, light)| {
        if light.bone == 0 {
            return true;
        }
        let skeleton = skeletons.entry(*archetype).or_insert_with(|| skeleton_of(*archetype));
        let bone = skeleton.as_ref().and_then(|s| s.bones.iter().find(|b| b.name.as_deref().is_some_and(|n| schema::hash_lower(n) == light.bone)));
        let Some(bone) = bone else {
            return false;
        };
        *light = on_bone(light, &bone.matrix());
        true
    });
}

/// `light` moved from its bone's space by the bone's frame `m` (rows of
/// a 3 by 4 matrix); it then hangs on no bone.
fn on_bone(light: &Light, m: &[[f32; 4]; 3]) -> Light {
    let p = light.position;
    let d = light.direction;
    let position = std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]);
    let direction = std::array::from_fn(|r| m[r][0] * d[0] + m[r][1] * d[1] + m[r][2] * d[2]);
    Light { position, direction, bone: 0, ..*light }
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
/// direction and the cone, the bone, the corona, the category, whether it
/// is a distant list's (and two bytes unused), and an interior entity's
/// number (whose interior's item is kept in the archetype's place), then
/// the inner cone and the clip plane.
const RECORD: usize = 88;
const MAGIC: &[u8; 8] = b"VGLIGHT9";
const HEADER: usize = 56;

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
    maps_of(system).into_iter().flat_map(|m| m.distant).collect()
}

/// A map's lights for the distance: its name and its parent's (hashes),
/// its distant lights, and its LOD lights (`lod.rs`: what its parent's
/// distant lights lack, one per light in the same order).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapLights {
    pub name: u32,
    pub parent: u32,
    pub distant: Vec<Light>,
    pub lod: Vec<lod::Lod>,
}

/// The maps with lights for the distance of the directory at the start
/// of `system`.
fn maps_of(system: &[u8]) -> Vec<MapLights> {
    let Some(structs) = schema::structs_in(system) else {
        return Vec::new();
    };
    let soa = structs.iter().find(|s| ["position", "RGB", "intensity", "lightType"].iter().all(|n| s.has(n)));
    let lod_soa = structs.iter().find(|s| ["direction", "falloff", "falloffExponent"].iter().all(|n| s.has(n)) && !s.has("posn"));
    let (distant_name, lod_name) = (schema::hash("DistantLODLightsSOA"), schema::hash("LODLightsSOA"));
    let member = |s: &Struct, name: u32, of: Option<&Struct>| s.members.iter().find(|m| m.name == name && m.kind == kind::STRUCT && Some(m.of) == of.map(|o| o.name)).map(|m| m.offset as usize);
    let blocks = crate::image::blocks_in(system).unwrap_or_default();
    let mut out = Vec::new();
    for holder in &structs {
        let (distant_at, lod_at) = (member(holder, distant_name, soa), member(holder, lod_name, lod_soa));
        let size = holder.size as usize;
        let plane_list = holder.members.iter().find(|m| m.name == lod::PLANE_LIST && m.kind == kind::STRUCT).map(|m| m.offset as usize);
        if size == 0 || (distant_at.is_none() && lod_at.is_none()) {
            continue;
        }
        let word = |at: usize, name: &str| holder.offset(name, kind::NAME).and_then(|o| u32_at(system, at + o)).unwrap_or(0);
        let starts = blocks.iter().filter(|b| b.kind == holder.name && b.segment == crate::image::Segment::System).flat_map(|b| (0..b.size as usize / size).map(move |i| b.offset + i * size));
        for at in starts {
            let distant = soa.zip(distant_at).map(|(soa, inside)| lights_at(system, soa, at + inside)).unwrap_or_default();
            let plane_list = plane_list.map(|inside| at + inside);
            let lod = lod_soa.zip(lod_at).map(|(soa, inside)| lod::lods_at(system, soa, at + inside, plane_list)).unwrap_or_default();
            if !distant.is_empty() || !lod.is_empty() {
                out.push(MapLights { name: word(at, "name"), parent: word(at, "parent"), distant, lod });
            }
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
    let category = soa.offset("category", kind::U16).and_then(|c| system.get(at + c)).map_or(0, |&c| c.min(2));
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
        .map(|l| Light { category, ..l })
        .filter(|l| l.position.iter().all(|v| v.is_finite()))
        .collect()
}

/// The lights of every directory of an archive.
pub fn scan(bytes: &[u8], items: &[Item]) -> Found {
    let directories = items.iter().enumerate().filter(|(_, item)| item.kind == Kind::Directory);
    of_systems(directories.filter_map(|(n, _)| Some((n as u32, crate::image::load_system(bytes, items, n).ok()??))))
}

/// The lights of the directories `systems` give (each by its item's
/// number and its system segment): their distant lists paired with
/// their LOD lights, and their light effects.
fn of_systems(systems: impl Iterator<Item = (u32, Vec<u8>)>) -> Found {
    let mut out = Found::default();
    let mut maps = Vec::new();
    for (n, system) in systems {
        maps.extend(maps_of(&system));
        let effects = effects::of_directory(&system);
        out.effects.placed.extend(effects.placed);
        out.effects.archetypes.extend(effects.archetypes);
        out.effects.interior.extend(effects.interior.into_iter().map(|(_, ordinal, l)| (n, ordinal, l)));
    }
    lod::pair(&mut maps);
    out.distant = maps.into_iter().flat_map(|m| m.distant).collect();
    out
}

fn record_bytes(out: &mut Vec<u8>, l: &Light, (archetype, ordinal): (u32, u32)) {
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
    out.extend_from_slice(&l.bone.to_le_bytes());
    for v in l.corona {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&[l.category, u8::from(l.distant), 0, 0]);
    out.extend_from_slice(&ordinal.to_le_bytes());
    for v in [l.inner].iter().chain(&l.plane) {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn to_bytes(stamp: (u64, u64), found: &Found) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let effects = &found.effects;
    let counts = [found.distant.len(), effects.placed.len(), effects.archetypes.len(), effects.interior.len()];
    for word in [stamp.0, stamp.1].into_iter().chain(counts.map(|c| c as u64)) {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for l in found.distant.iter().chain(&effects.placed) {
        record_bytes(&mut out, l, (0, 0));
    }
    for (archetype, l) in &effects.archetypes {
        record_bytes(&mut out, l, (*archetype, 0));
    }
    for (item, ordinal, l) in &effects.interior {
        record_bytes(&mut out, l, (*item, *ordinal));
    }
    out
}

fn record_of(r: &[u8]) -> ((u32, u32), Light) {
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
        inner: float(68),
        plane: [float(72), float(76), float(80), float(84)],
        bone: word(48),
        corona: [float(52), float(56)],
        category: r[60],
        distant: r[61] != 0,
        room: (0, 0),
    };
    ((word(28), word(64)), light)
}

fn from_bytes(bytes: &[u8], stamp: (u64, u64)) -> Option<Found> {
    let word = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    if bytes.get(..8)? != MAGIC || (word(8)?, word(16)?) != stamp {
        return None;
    }
    let counts: Vec<usize> = (0..4).map(|k| usize::try_from(word(24 + 8 * k)?).ok()).collect::<Option<_>>()?;
    let records = bytes.get(HEADER..HEADER + counts.iter().sum::<usize>() * RECORD)?;
    let mut all = records.chunks_exact(RECORD).map(record_of);
    let distant = all.by_ref().take(counts[0]).map(|(_, l)| l).collect();
    let placed = all.by_ref().take(counts[1]).map(|(_, l)| l).collect();
    let archetypes = all.by_ref().take(counts[2]).map(|((archetype, _), l)| (archetype, l)).collect();
    let interior = all.map(|((item, ordinal), l)| (item, ordinal, l)).collect();
    Some(Found { distant, effects: Effects { placed, archetypes, interior } })
}

/// The lights of the archive at `archive` (its bytes and scanned items):
/// from the cache folder where a pass kept them for the file as it is,
/// else by a pass, then kept; with those of its sealed directories where
/// the owner's reader is set up (`crate::sealed`: an interior's fittings
/// lie in them), kept in a file of their own.
pub fn kept(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item]) -> Result<Found, Error> {
    let mut found = kept_as(cache, archive, "lights", || Ok(scan(bytes, items)))?;
    if crate::sealed::workspace().is_some() {
        let sealed = kept_as(cache, archive, "sealed-lights", || Ok(of_systems(crate::sealed::systems(cache, archive, bytes, items, &mut |_| true)?.into_iter())))?;
        found.distant.extend(sealed.distant);
        found.effects.placed.extend(sealed.effects.placed);
        found.effects.archetypes.extend(sealed.effects.archetypes);
        found.effects.interior.extend(sealed.effects.interior);
    }
    Ok(found)
}

/// The lights kept for `archive` in its cache file of extension `kind`,
/// else those `pass` finds, then kept there.
fn kept_as(cache: &Path, archive: &Path, kind: &str, pass: impl FnOnce() -> Result<Found, Error>) -> Result<Found, Error> {
    let path = crate::cachekey::archive_file(cache, archive, kind);
    let stamp = crate::cachekey::stamp(archive)?;
    if let Some(found) = std::fs::read(&path).ok().and_then(|b| from_bytes(&b, stamp)) {
        return Ok(found);
    }
    let found = pass()?;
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
        // blocks 2 to 5: two lights, of category 1.
        let mut map = vec![0u8; 0x10];
        for (block, count) in [(2, 2), (3, 2), (4, 2), (5, 2)] {
            map.extend(array_bytes(block, count));
        }
        map.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let positions = floats(&[1.0, 2.0, 3.0, -4.0, 5.0, 6.5]);
        let colours: Vec<u8> = [0xffe1_f2ffu32, 0xff30_2010].iter().flat_map(|c| c.to_le_bytes()).collect();
        let structs = vec![
            (hash("Map"), 0x58, vec![(hash("DistantLODLightsSOA"), 0x10, kind::STRUCT, 0, hash("Soa"))]),
            (
                hash("Soa"),
                0x48,
                vec![
                    (0x100, 0, kind::STRUCT, 0, hash("Vec")),
                    (hash("position"), 0x00, kind::ARRAY, 0, 0),
                    (0x100, 0, kind::U32, 0, 0),
                    (hash("RGB"), 0x10, kind::ARRAY, 2, 0),
                    (0x100, 0, kind::F32, 0, 0),
                    (hash("intensity"), 0x20, kind::ARRAY, 4, 0),
                    (0x100, 0, kind::U8, 0, 0),
                    (hash("lightType"), 0x30, kind::ARRAY, 6, 0),
                    (hash("category"), 0x40, kind::U16, 0, 0),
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
        assert_eq!(lights[0], Light { category: 1, ..Light::distant([1.0, 2.0, 3.0], [255, 242, 225], 1050.0, 1) });
        assert_eq!((lights[1].position, lights[1].colour, lights[1].kind), ([-4.0, 5.0, 6.5], [0x10, 0x20, 0x30], 2));
    }

    #[test]
    fn kept_lights_read_back_for_the_same_file_only() {
        let effect = Light {
            reach: 2.5,
            hours: 0x00ff_ff00,
            direction: [0.0, 1.0, 0.0],
            cone: 0.5,
            inner: 0.8,
            plane: [0.0, 0.0, 0.2, 1.0374],
            bone: 0x42a5_3815,
            corona: [0.35, 2.0],
            category: 2,
            distant: false,
            ..Light::distant([7.0, 8.0, 9.0], [9, 8, 7], 1.0, 2)
        };
        let found = Found {
            distant: vec![Light::distant([1.0, -2.0, 3.5], [255, 242, 225], 1050.0, 1), Light::distant([0.0, 0.0, 0.0], [1, 2, 3], 0.0, 4)],
            effects: Effects { placed: vec![effect], archetypes: vec![(0xabcd, effect)], interior: vec![(77, 5, effect)] },
        };
        let bytes = to_bytes((10, 20), &found);
        assert_eq!(bytes.len(), HEADER + 5 * RECORD);
        assert_eq!(from_bytes(&bytes, (10, 20)), Some(found));
        assert_eq!(from_bytes(&bytes, (10, 21)), None);
    }
    #[test]
    fn lights_on_a_bone_move_to_the_bone_or_are_left_out() {
        use crate::skeleton::{Bone, Skeleton};
        // A head 2 m up, turned a quarter about z (x to y).
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let head = Bone { name: Some("LightHead".into()), parent: None, at: [0.0, 0.0, 2.0], turn: [0.0, 0.0, half, half] };
        let skeleton = Skeleton { bones: vec![head], signature: 0 };
        let on_head = Light { bone: schema::hash_lower("LightHead"), direction: [1.0, 0.0, 0.0], ..Light::distant([0.5, 0.0, -0.1], [255; 3], 1.0, 2) };
        let lost = Light { bone: schema::hash_lower("Elsewhere"), ..on_head };
        let free = Light::distant([1.0, 2.0, 3.0], [255; 3], 1.0, 1);
        let mut lights = vec![(7, on_head), (7, lost), (7, free), (8, on_head)];
        on_bones(&mut lights, |archetype| (archetype == 7).then(|| skeleton.clone()));
        assert_eq!(lights.len(), 2);
        let moved = lights[0].1;
        assert!(moved.bone == 0 && (moved.position[0]).abs() < 1e-5 && (moved.position[1] - 0.5).abs() < 1e-5 && (moved.position[2] - 1.9).abs() < 1e-5);
        assert!((moved.direction[1] - 1.0).abs() < 1e-5);
        assert_eq!(lights[1].1, free);
    }
}

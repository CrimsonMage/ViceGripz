//! The particle effect extensions: where the title's models and entities
//! carry particle effects. A `CExtensionDefParticleEffect` (160 bytes)
//! names an effect by a key (`fxName`) into the entity effect info
//! ([`super::entity_info`]), says what starts it (`fxType`: 0 ambient,
//! running by itself; 1 collision, 2 shot, 3 break, 4 destroy, 7 in
//! water, which wait for an event) and where it stands in its owner's
//! space.
//!
//! Its members, by name where the directories' own type descriptions give
//! one (read) and by hash where they do not, with the offsets measured on
//! the dump (used where a directory does not describe a member):
//!
//! ```text
//! +8   name            +16 offsetPosition (vec3, padded)
//! +32  offsetRotation (quaternion)
//! +48  fxName          +52 fxType          +56 boneTag    +60 scale
//! +64  probability (0 to 100)              +68 flags      +72 color
//! +76  guid            +80 6bbceb55        +84 83759f2b   +88 ec886573
//! +92  85795ca0
//! +96  array 6f8c8277 of 3f61e094          +112 array 01e4b6bd of 8056d01a
//! +128 array 1d527bcb of bytes             +144 array 0f88efd2 of 161378af
//! ```
//!
//! The array 01e4b6bd holds what this reader calls its **instances**
//! (inferred name): structs 8056d01a of 64 bytes, `offsetPosition`,
//! `offsetRotation`, members 83759f2b and ec886573, `scale`, `color` and
//! an array 0f88efd2. Nearly every record has one. Measured on a sample:
//! where an instance's 83759f2b is 0 its offset is the record's; where
//! it is a hash its offset differs (often zero), as if it stood relative
//! to something that hash names (inferred). The record's own offset is
//! the one placed ([`super::placed`]); the instances are kept as read.
//!
//! The records do not sit in an owner's `extensions` array themselves:
//! the array references container structs (89ae90e2: `name`,
//! `offsetPosition`, an inline array of the records at +32; af80c5fe: two
//! such arrays at +32 and +48), found here by their descriptions: any
//! array of a referenced struct whose elements are the record's type.
//! Every container offset sampled was zero; it is kept, not applied.
//!
//! The owners, as for the light effects (`lights/effects.rs`): an
//! archetype definition (by its `name`), a map's entity (placed by its
//! record), an interior's entity (by its number among its directory's
//! entity records, as `world::Placement::ordinal` gives it).

use crate::image::{self, Block, Segment};
use crate::schema::{self, Element, Struct};
use crate::world::{Fields, Placement};

/// The type of the record, and its size (measured).
pub const PARTICLE_EFFECT_TYPE: u32 = schema::hash("CExtensionDefParticleEffect");
pub const PARTICLE_EFFECT_SIZE: usize = 160;
/// The type of an instance (its name not known), and its size.
pub const INSTANCE_TYPE: u32 = 0x8056_d01a;
pub const INSTANCE_SIZE: usize = 64;

/// The values of `fxType` (the engine family's names; 5 and 6 not seen).
pub mod fx_type {
    pub const AMBIENT: i32 = 0;
    pub const COLLISION: i32 = 1;
    pub const SHOT: i32 = 2;
    pub const BREAK: i32 = 3;
    pub const DESTROY: i32 = 4;
    pub const IN_WATER: i32 = 7;
}

/// A member as asked for: the hash of its name, and the offset measured
/// on the dump, taken where a directory does not describe it.
#[derive(Debug, Clone, Copy)]
struct Member {
    name: u32,
    measured: usize,
}

const fn named(name: &str, measured: usize) -> Member {
    Member { name: schema::hash(name), measured }
}

const fn hashed(name: u32, measured: usize) -> Member {
    Member { name, measured }
}

const NAME: Member = named("name", 8);
const OFFSET_POSITION: Member = named("offsetPosition", 16);
const OFFSET_ROTATION: Member = named("offsetRotation", 32);
const FX_NAME: Member = named("fxName", 48);
const FX_TYPE: Member = named("fxType", 52);
const BONE_TAG: Member = named("boneTag", 56);
const SCALE: Member = named("scale", 60);
const PROBABILITY: Member = named("probability", 64);
const FLAGS: Member = named("flags", 68);
const COLOR: Member = named("color", 72);
const GUID: Member = named("guid", 76);
/// Members whose names are not known, kept raw.
const UNKNOWN: [Member; 4] = [hashed(0x6bbc_eb55, 80), hashed(0x8375_9f2b, 84), hashed(0xec88_6573, 88), hashed(0x8579_5ca0, 92)];
/// Arrays not read: their counts are kept.
const OTHER_ARRAYS: [Member; 3] = [hashed(0x6f8c_8277, 96), hashed(0x1d52_7bcb, 128), hashed(0x0f88_efd2, 144)];
/// The array of instances (inferred name).
const INSTANCES: Member = hashed(0x01e4_b6bd, 112);

/// An instance's members: its own place, turn, scale and colour.
const INSTANCE_OFFSET_POSITION: Member = named("offsetPosition", 0);
const INSTANCE_OFFSET_ROTATION: Member = named("offsetRotation", 16);
const INSTANCE_UNKNOWN: [Member; 2] = [hashed(0x8375_9f2b, 32), hashed(0xec88_6573, 36)];
const INSTANCE_SCALE: Member = named("scale", 40);
const INSTANCE_COLOR: Member = named("color", 44);
const INSTANCE_ARRAY: Member = hashed(0x0f88_efd2, 48);

/// A container's own offset (measured on 89ae90e2).
const CONTAINER_OFFSET: Member = named("offsetPosition", 16);

/// One instance of a particle effect extension, in its owner's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParticleEffectInstance {
    pub offset_position: [f32; 3],
    pub offset_rotation: [f32; 4],
    /// Members 83759f2b and ec886573, raw (the first a hash where the
    /// instance's offset is not the record's).
    pub unknown: [u32; 2],
    pub scale: f32,
    /// `color`, raw (its byte order not proven).
    pub color: u32,
    /// The count of its array 0f88efd2 (not read).
    pub other_array: u16,
}

/// One `CExtensionDefParticleEffect`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleEffectExtension {
    pub name: u32,
    /// Its place and turn in its owner's space (the turn applied as
    /// stored: inferred).
    pub offset_position: [f32; 3],
    pub offset_rotation: [f32; 4],
    /// The key into the entity effect info's map of its `fx_type`.
    pub fx_name: u32,
    pub fx_type: i32,
    pub bone_tag: i32,
    pub scale: f32,
    /// 0 to 100 (the roll is the title's code).
    pub probability: i32,
    pub flags: u32,
    /// `color`, raw (its byte order not proven).
    pub color: u32,
    pub guid: u32,
    /// Members 6bbceb55, 83759f2b, ec886573 and 85795ca0, raw.
    pub unknown: [u32; 4],
    /// The counts of the arrays 6f8c8277, 1d527bcb and 0f88efd2 (not read).
    pub other_arrays: [u16; 3],
    /// The `offsetPosition` of the container that holds it (not applied).
    pub container_offset: [f32; 3],
    pub instances: Vec<ParticleEffectInstance>,
}

impl ParticleEffectExtension {
    /// Whether it runs by itself, without a game event.
    pub fn is_ambient(&self) -> bool {
        self.fx_type == fx_type::AMBIENT
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    u32_at(bytes, at).map(f32::from_bits)
}

fn floats<const N: usize>(bytes: &[u8], at: usize) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    for (k, v) in out.iter_mut().enumerate() {
        *v = f32_at(bytes, at + 4 * k)?;
    }
    Some(out)
}

/// Where a type's members lie: as its description says, else measured.
#[derive(Debug, Clone, Copy)]
struct Resolved<'a>(Option<&'a Struct>);

impl Resolved<'_> {
    fn at(&self, member: Member) -> usize {
        self.0.and_then(|s| s.member_offset(member.name)).unwrap_or(member.measured)
    }
}

/// Where a record's and an instance's members lie in a directory.
#[derive(Debug, Clone, Copy)]
struct Layout {
    size: usize,
    name: usize,
    offset_position: usize,
    offset_rotation: usize,
    fx_name: usize,
    fx_type: usize,
    bone_tag: usize,
    scale: usize,
    probability: usize,
    flags: usize,
    color: usize,
    guid: usize,
    unknown: [usize; 4],
    other_arrays: [usize; 3],
    instances: usize,
    instance: InstanceLayout,
}

#[derive(Debug, Clone, Copy)]
struct InstanceLayout {
    kind: u32,
    size: usize,
    offset_position: usize,
    offset_rotation: usize,
    unknown: [usize; 2],
    scale: usize,
    color: usize,
    other_array: usize,
}

impl InstanceLayout {
    fn of(described: Option<&Struct>) -> InstanceLayout {
        let r = Resolved(described);
        InstanceLayout {
            kind: described.map_or(INSTANCE_TYPE, |s| s.name),
            size: described.map_or(INSTANCE_SIZE, |s| s.size as usize),
            offset_position: r.at(INSTANCE_OFFSET_POSITION),
            offset_rotation: r.at(INSTANCE_OFFSET_ROTATION),
            unknown: INSTANCE_UNKNOWN.map(|m| r.at(m)),
            scale: r.at(INSTANCE_SCALE),
            color: r.at(INSTANCE_COLOR),
            other_array: r.at(INSTANCE_ARRAY),
        }
    }

    fn read(&self, record: &[u8]) -> Option<ParticleEffectInstance> {
        Some(ParticleEffectInstance {
            offset_position: floats(record, self.offset_position)?,
            offset_rotation: floats(record, self.offset_rotation)?,
            unknown: [u32_at(record, self.unknown[0])?, u32_at(record, self.unknown[1])?],
            scale: f32_at(record, self.scale)?,
            color: u32_at(record, self.color)?,
            other_array: u16_at(record, self.other_array + 8)?,
        })
    }
}

impl Layout {
    /// The layout a directory's descriptions give (`record` the
    /// record's type, `instance` the instance's, where described).
    fn of(record: Option<&Struct>, instance: Option<&Struct>) -> Layout {
        let r = Resolved(record);
        Layout {
            size: record.map_or(PARTICLE_EFFECT_SIZE, |s| s.size as usize),
            name: r.at(NAME),
            offset_position: r.at(OFFSET_POSITION),
            offset_rotation: r.at(OFFSET_ROTATION),
            fx_name: r.at(FX_NAME),
            fx_type: r.at(FX_TYPE),
            bone_tag: r.at(BONE_TAG),
            scale: r.at(SCALE),
            probability: r.at(PROBABILITY),
            flags: r.at(FLAGS),
            color: r.at(COLOR),
            guid: r.at(GUID),
            unknown: UNKNOWN.map(|m| r.at(m)),
            other_arrays: OTHER_ARRAYS.map(|m| r.at(m)),
            instances: r.at(INSTANCES),
            instance: InstanceLayout::of(instance),
        }
    }

    /// The record at `at` of `system`.
    fn read(&self, system: &[u8], at: usize) -> Option<ParticleEffectExtension> {
        let record = system.get(at..at + self.size)?;
        let word = |offset: usize| u32_at(record, offset);
        let instance = &self.instance;
        let instances = schema::elements(system, at + self.instances, false, Element::Struct(instance.kind), instance.size)
            .into_iter()
            .filter_map(|(_, i)| instance.read(system.get(i..i + instance.size)?))
            .collect();
        Some(ParticleEffectExtension {
            name: word(self.name)?,
            offset_position: floats(record, self.offset_position)?,
            offset_rotation: floats(record, self.offset_rotation)?,
            fx_name: word(self.fx_name)?,
            fx_type: word(self.fx_type)? as i32,
            bone_tag: word(self.bone_tag)? as i32,
            scale: f32_at(record, self.scale)?,
            probability: word(self.probability)? as i32,
            flags: word(self.flags)?,
            color: word(self.color)?,
            guid: word(self.guid)?,
            unknown: [word(self.unknown[0])?, word(self.unknown[1])?, word(self.unknown[2])?, word(self.unknown[3])?],
            other_arrays: self.other_arrays.map(|a| u16_at(record, a + 8).unwrap_or(0)),
            container_offset: [0.0; 3],
            instances,
        })
    }
}

/// What one directory's particle effect extensions hold, by owner.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DirectoryExtensions {
    /// Archetypes' (plain, time and interior definitions), in each
    /// archetype's space, by the hash of its name.
    pub archetypes: Vec<(u32, ParticleEffectExtension)>,
    /// A map's entities', with the placement of each entity (in the
    /// entities' convention: `Placement::matrix` takes its space to the
    /// world, for an interior's instance too).
    pub entities: Vec<(Placement, ParticleEffectExtension)>,
    /// An interior's entities', in each entity's space, by the entity's
    /// number among the directory's entity records.
    pub interior: Vec<(u32, ParticleEffectExtension)>,
}

impl DirectoryExtensions {
    /// Whether it holds nothing.
    pub fn is_empty(&self) -> bool {
        self.archetypes.is_empty() && self.entities.is_empty() && self.interior.is_empty()
    }
}

/// Whether the directory at the start of `bytes` describes the record's
/// type: a cheap look at its first page. `None` if its description does
/// not lie in `bytes`.
pub fn describes_particle_effects(bytes: &[u8]) -> Option<bool> {
    Some(schema::structs_in(bytes)?.iter().any(|s| s.name == PARTICLE_EFFECT_TYPE))
}

/// The records of struct `s` in the directory's blocks.
fn records<'a>(blocks: &'a [Block], s: &'a Struct) -> impl Iterator<Item = usize> + 'a {
    let size = s.size as usize;
    blocks
        .iter()
        .filter(move |b| size > 0 && b.kind == s.name && b.segment == Segment::System)
        .flat_map(move |b| (0..b.size as usize / size).map(move |i| b.offset + i * size))
}

/// One directory being read: its bytes and blocks, the record's layout,
/// and per container type the arrays that hold records.
struct Directory<'a> {
    system: &'a [u8],
    blocks: Vec<Block>,
    layout: Layout,
    containers: std::collections::HashMap<u32, (usize, Vec<(usize, Element)>)>,
}

impl Directory<'_> {
    /// The records the extensions at `at` (an array of references) hold:
    /// themselves, or in a container's arrays.
    fn extensions(&self, at: usize) -> Vec<ParticleEffectExtension> {
        let mut out = Vec::new();
        for (kind_of, extension) in schema::elements(self.system, at, false, Element::Pointer, 0) {
            if kind_of == PARTICLE_EFFECT_TYPE {
                out.extend(self.layout.read(self.system, extension));
                continue;
            }
            let Some((offset, arrays)) = self.containers.get(&kind_of) else {
                continue;
            };
            let container_offset = floats(self.system, extension + offset).unwrap_or([0.0; 3]);
            for &(array, element) in arrays {
                let held = schema::elements(self.system, extension + array, false, element, self.layout.size);
                let read = held.into_iter().filter(|(k, _)| *k == PARTICLE_EFFECT_TYPE).filter_map(|(_, r)| self.layout.read(self.system, r));
                out.extend(read.map(|e| ParticleEffectExtension { container_offset, ..e }));
            }
        }
        out
    }
}

/// The containers a directory describes: per type, its offset member and
/// the arrays whose elements are records (in place, or references).
fn containers(structs: &[Struct]) -> std::collections::HashMap<u32, (usize, Vec<(usize, Element)>)> {
    let holds = |e: &Element| matches!(e, Element::Struct(t) if *t == PARTICLE_EFFECT_TYPE);
    structs
        .iter()
        .filter(|s| s.name != PARTICLE_EFFECT_TYPE)
        .filter_map(|s| {
            let arrays: Vec<(usize, Element)> = s.arrays().filter(|(_, _, e)| holds(e)).map(|(_, at, e)| (at, e)).collect();
            (!arrays.is_empty()).then(|| (s.name, (Resolved(Some(s)).at(CONTAINER_OFFSET), arrays)))
        })
        .collect()
}

/// The particle effect extensions of the directory at the start of
/// `system`, by owner; every `fxType` is kept.
pub fn of_directory(system: &[u8]) -> DirectoryExtensions {
    let mut out = DirectoryExtensions::default();
    let Some(structs) = schema::structs_in(system) else {
        return out;
    };
    let record = structs.iter().find(|s| s.name == PARTICLE_EFFECT_TYPE);
    if record.is_none() {
        return out;
    }
    let instance_type = record.and_then(|r| r.arrays().find(|a| a.0 == INSTANCES.name)).and_then(|(_, _, element)| match element {
        Element::Struct(t) => structs.iter().find(|s| s.name == t),
        Element::Pointer => None,
    });
    let directory = Directory {
        system,
        blocks: image::blocks_in(system).unwrap_or_default(),
        layout: Layout::of(record, instance_type),
        containers: containers(&structs),
    };
    let map = structs.iter().any(|s| s.name == schema::hash("CMapData"));
    for s in &structs {
        let Some((extensions, _)) = s.array("extensions") else {
            continue;
        };
        match (Fields::of(s), map, s.offset("name", schema::kind::NAME)) {
            (Some(entity), true, _) => entities(&directory, s, &entity, extensions, &mut out.entities),
            (Some(_), false, _) => {
                for (ordinal, at) in records(&directory.blocks, s).enumerate() {
                    out.interior.extend(directory.extensions(at + extensions).into_iter().map(|e| (ordinal as u32, e)));
                }
            }
            (None, _, Some(name)) => {
                for at in records(&directory.blocks, s) {
                    let Some(archetype) = u32_at(system, at + name) else { continue };
                    out.archetypes.extend(directory.extensions(at + extensions).into_iter().map(|e| (archetype, e)));
                }
            }
            (None, _, None) => {}
        }
    }
    out
}

/// The records a map's entities of struct `s` carry, with each entity's
/// placement. An interior's instance (`CMloInstanceDef`) turns its space
/// by its turn as stored, an entity by the inverse: an instance's
/// placement is given in the entities' convention.
fn entities(directory: &Directory, s: &Struct, entity: &Fields, extensions: usize, out: &mut Vec<(Placement, ParticleEffectExtension)>) {
    let instance = s.name == schema::hash("CMloInstanceDef");
    for at in records(&directory.blocks, s) {
        let Some(placement) = directory.system.get(at..at + entity.size).and_then(|r| entity.read(r, 0)) else {
            continue;
        };
        let placement = if instance { interior_frame(&placement) } else { placement };
        out.extend(directory.extensions(at + extensions).into_iter().map(|e| (placement, e)));
    }
}

/// The placement, in the entities' convention, of the space of an
/// interior placed by `instance` (its own origin, unturned).
pub fn interior_frame(instance: &Placement) -> Placement {
    let origin = Placement { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0, 1.0], ..*instance };
    crate::interior::place(instance, &origin)
}

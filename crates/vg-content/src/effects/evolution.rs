//! Evolutions (the engine family's `ptxEvolutionList`): named game values
//! (`speed`, `throttle`, `temp`, `LOD`, ...) that move an effect's curves
//! toward other curves. An event emitter's list (+0x30 of the event
//! emitter) holds the evolved curves of its emitter rule, its domains and
//! its particle rule's behaviours; an effect rule's (+0x48) names the same
//! evolutions and holds the effect's own evolved curves (on 414 of 2,652
//! lists; measured).
//!
//! A list is 0x38 bytes (measured: lists lie that far apart, and an
//! effect's list starts 0x38 bytes after its first event emitter's):
//!
//! ```text
//! +0x00 array of evolutions (0x18 each)
//! +0x10 array of evolved properties (0x18 each)
//! +0x20 a pointer to the evolved properties by hash (a map; not read)
//! +0x28 u32 the map's buckets     +0x30 u32 its entries (the properties)
//! ```
//!
//! An evolution: +0 a pointer to its name, +8 the name's hash (lower
//! case), the rest kept raw. An evolved property: +0 an array of evolved
//! curves (0x30 each), +0x10 the hash of the property it moves (a
//! keyframe property's name: `properties.rs`), +0x14 its blend mode (1 on
//! 40,363 of 41,374, 2 on 940, 0 on 67, 3 on 4; measured). An evolved
//! curve: +0 an array of keyframe entries (as a keyframe property's), the
//! property as it is at the evolution's value 1 (inferred from the GPU
//! update's use of the evolution texture, the evaluator's feed 55 §7.3),
//! keyed over the same time as the property; +0x20 u32 the evolution's
//! number in the list; +0x24 a byte telling what drives the evolution (0
//! a game value, 1 the level of detail, 2, 3 and 4 the camera's forward,
//! top and side views: measured against the evolutions' names, every one
//! of 12,634 curves of `LOD` has 1, of `camTopView` 3); +0x25 and +0x26
//! two bytes kept raw (+0x25 set on most behaviours' curves and few
//! emitter rules': taken for the particle keeping its own copy of the
//! values from its birth, which the feed's update reads by a mode bit;
//! inferred).
//!
//! Over the dump (measured): 11,123 of 11,233 event emitters and 2,652
//! of 2,821 effect rules have a list; every curve's evolution number is
//! within its list.
//!
//! Pure: reads through [`Resource`], keeps every structure's bytes raw.

use super::keyframe::{self, KeyframeProperty};
use super::resource::Resource;

/// Bytes of an evolution list.
pub const EVOLUTION_LIST_SIZE: usize = 0x38;
const LIST_EVOLUTIONS: usize = 0x00;
const LIST_PROPERTIES: usize = 0x10;
const LIST_MAP_BUCKETS: usize = 0x28;
const LIST_MAP_ENTRIES: usize = 0x30;

/// Bytes of an evolution.
pub const EVOLUTION_SIZE: usize = 0x18;
const EVOLUTION_NAME: usize = 0x00;
const EVOLUTION_NAME_HASH: usize = 0x08;

/// Bytes of an evolved property.
pub const EVOLVED_PROPERTY_SIZE: usize = 0x18;
const PROPERTY_CURVES: usize = 0x00;
const PROPERTY_HASH: usize = 0x10;
const PROPERTY_BLEND_MODE: usize = 0x14;

/// Bytes of an evolved curve.
pub const EVOLVED_CURVE_SIZE: usize = 0x30;
const CURVE_ENTRIES: usize = 0x00;
const CURVE_EVOLUTION: usize = 0x20;
const CURVE_SOURCE: usize = 0x24;
const CURVE_FLAGS: usize = 0x25;

/// Evolutions and curves a list has at most (the most seen is a few
/// dozen; more is not a list).
const MOST: usize = 1024;

/// One named evolution.
#[derive(Debug, Clone, PartialEq)]
pub struct Evolution {
    pub name: String,
    /// The name's hash as stored (the name in lower case,
    /// [`crate::schema::hash_lower`]): what the game sets it by.
    pub name_hash: u32,
    /// Its bytes as they are.
    pub raw: Vec<u8>,
}

/// What drives an evolution: the byte at +0x24 of its curves. The
/// meanings are read off the names of the evolutions that carry each
/// value (measured), not off the title's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvolutionSource {
    /// 0: a value the game sets (`speed`, `throttle`, `wind`, ...).
    Game,
    /// 1: the level of detail (`LOD`), by the camera's distance.
    LevelOfDetail,
    /// 2, 3, 4: how the camera looks at the effect (`camForwardView`,
    /// `camTopView`, `camSideView`).
    CameraForward,
    CameraTop,
    CameraSide,
    Other(u8),
}

impl EvolutionSource {
    /// The source of byte `value`.
    pub fn of(value: u8) -> EvolutionSource {
        match value {
            0 => EvolutionSource::Game,
            1 => EvolutionSource::LevelOfDetail,
            2 => EvolutionSource::CameraForward,
            3 => EvolutionSource::CameraTop,
            4 => EvolutionSource::CameraSide,
            other => EvolutionSource::Other(other),
        }
    }
}

/// One evolution's curve for a property.
#[derive(Debug, Clone, PartialEq)]
pub struct EvolvedCurve {
    /// The evolution's number in its list.
    pub evolution: usize,
    /// What drives it (+0x24).
    pub source: EvolutionSource,
    /// The two bytes after it (+0x25, +0x26), raw.
    pub flags: [u8; 2],
    /// The curve, under the property's hash: the property's value at the
    /// evolution's value 1 (inferred).
    pub curve: KeyframeProperty,
    /// Its bytes as they are.
    pub raw: Vec<u8>,
}

/// A property and the curves its evolutions move it toward.
#[derive(Debug, Clone, PartialEq)]
pub struct EvolvedProperty {
    /// The keyframe property's name hash.
    pub hash: u32,
    /// How the evolutions' curves are blended in (+0x14; mostly 1).
    pub blend_mode: u32,
    pub curves: Vec<EvolvedCurve>,
}

/// An evolution list.
#[derive(Debug, Clone, PartialEq)]
pub struct EvolutionList {
    pub evolutions: Vec<Evolution>,
    pub properties: Vec<EvolvedProperty>,
    /// The map's buckets and entries (+0x28, +0x30), raw.
    pub map_sizes: [u32; 2],
    /// Its bytes as they are.
    pub raw: Vec<u8>,
}

impl EvolutionList {
    /// The name hash of evolution number `index`.
    pub fn name_hash(&self, index: usize) -> Option<u32> {
        self.evolutions.get(index).map(|e| e.name_hash)
    }

    /// The evolved property of name hash `hash`.
    pub fn property(&self, hash: u32) -> Option<&EvolvedProperty> {
        self.properties.iter().find(|p| p.hash == hash)
    }

    /// Whether it moves any curve.
    pub fn moves_anything(&self) -> bool {
        self.properties.iter().any(|p| p.curves.iter().any(|c| !c.curve.is_empty()))
    }
}

fn raw(resource: &Resource, at: usize, size: usize) -> Vec<u8> {
    resource.bytes_up_to(at, size).map(<[u8]>::to_vec).unwrap_or_default()
}

/// The elements of the array at `at`, `size` bytes apart; `None` for an
/// array beyond [`MOST`].
fn elements(resource: &Resource, at: usize, size: usize) -> Option<Vec<usize>> {
    let (start, count) = resource.array(at)?;
    (count <= MOST).then(|| (0..count).map(|k| start + size * k).collect())
}

fn read_evolution(resource: &Resource, at: usize) -> Option<Evolution> {
    Some(Evolution { name: resource.text(at + EVOLUTION_NAME).unwrap_or_default(), name_hash: resource.u32(at + EVOLUTION_NAME_HASH)?, raw: raw(resource, at, EVOLUTION_SIZE) })
}

fn read_curve(resource: &Resource, at: usize, hash: u32) -> Option<EvolvedCurve> {
    Some(EvolvedCurve {
        evolution: resource.u32(at + CURVE_EVOLUTION)? as usize,
        source: EvolutionSource::of(resource.u8(at + CURVE_SOURCE)?),
        flags: [resource.u8(at + CURVE_FLAGS)?, resource.u8(at + CURVE_FLAGS + 1)?],
        curve: KeyframeProperty { hash, entries: keyframe::read_entries(resource, at + CURVE_ENTRIES)? },
        raw: raw(resource, at, EVOLVED_CURVE_SIZE),
    })
}

fn read_property(resource: &Resource, at: usize) -> Option<EvolvedProperty> {
    let hash = resource.u32(at + PROPERTY_HASH)?;
    let curves = elements(resource, at + PROPERTY_CURVES, EVOLVED_CURVE_SIZE)?.into_iter().map(|c| read_curve(resource, c, hash)).collect::<Option<_>>()?;
    Some(EvolvedProperty { hash, blend_mode: resource.u32(at + PROPERTY_BLEND_MODE)?, curves })
}

/// The evolution list at `at`.
pub fn read(resource: &Resource, at: usize) -> Option<EvolutionList> {
    let evolutions = elements(resource, at + LIST_EVOLUTIONS, EVOLUTION_SIZE)?.into_iter().map(|e| read_evolution(resource, e)).collect::<Option<_>>()?;
    let properties = elements(resource, at + LIST_PROPERTIES, EVOLVED_PROPERTY_SIZE)?.into_iter().map(|p| read_property(resource, p)).collect::<Option<_>>()?;
    Some(EvolutionList { evolutions, properties, map_sizes: [resource.u32(at + LIST_MAP_BUCKETS)?, resource.u32(at + LIST_MAP_ENTRIES)?], raw: raw(resource, at, EVOLUTION_LIST_SIZE) })
}

/// The evolution list the pointer at `at` leads to; `None` for a null
/// pointer or one that does not read.
pub fn read_at(resource: &Resource, at: usize) -> Option<EvolutionList> {
    read(resource, resource.pointer(at)?)
}

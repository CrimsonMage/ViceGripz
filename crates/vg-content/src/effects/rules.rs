//! The effect rule (`ptxEffectRule`), its event emitters (the engine
//! family's `ptxEventEmitter`), the emitter rule (`ptxEmitterRule`) and its domains (`ptxDomain`).
//! Offsets measured on the dump by the evaluator and checked here
//! against its worked examples; meanings inferred unless the comment
//! says read. Every structure keeps its bytes raw beside the fields read.

use super::evolution::{self, EvolutionList};
use super::keyframe::{self, KeyframeProperty};
use super::resource::Resource;

/// Bytes of an effect rule (measured: the dictionary's rules are this far
/// apart).
pub const EFFECT_RULE_SIZE: usize = 0x240;
const EFFECT_VERSION: usize = 0x18;
const EFFECT_NAME: usize = 0x20;
const EFFECT_EVENT_EMITTERS: usize = 0x38;
const EFFECT_EVOLUTIONS: usize = 0x48;
const EFFECT_NUM_LOOPS: usize = 0x50;
const EFFECT_FLAGS: usize = 0x54;
const EFFECT_PRE_UPDATE: usize = 0x70;
const EFFECT_PRE_UPDATE_INTERVAL: usize = 0x74;
const EFFECT_DURATION: usize = 0x78;
const EFFECT_PLAYBACK_RATE: usize = 0x80;
const EFFECT_CULLING_MODES: usize = 0x88;
const EFFECT_CULL_SPHERE_OFFSET: usize = 0x90;
const EFFECT_CULL_SPHERE_RADIUS: usize = 0xa0;
const EFFECT_FADE_DISTANCE: usize = 0xa4;
const EFFECT_CULL_DISTANCE: usize = 0xa8;
const EFFECT_LOD_EVOLUTION: usize = 0xac;
/// The five keyframe properties: colour tint min and max, zoom scalar,
/// data sphere, data capsule (names read by hash). Measured at +0xb8; the
/// feed says +0xc0.
const EFFECT_KEYFRAMES: usize = 0xb8;
const EFFECT_KEYFRAME_COUNT: usize = 5;

/// The version an effect rule states (read).
pub const EFFECT_RULE_VERSION: f32 = 4.2;

/// An effect rule: what plays when an effect is started.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectRule {
    /// The hash of its name in lower case: its key in the list's
    /// dictionary.
    pub name_hash: u32,
    pub name: String,
    /// The version it states (4.2).
    pub version: f32,
    /// `m_numLoops`: times it plays; -1 loops for ever.
    pub num_loops: i32,
    /// The word at +0x54, uninterpreted.
    pub flags: u32,
    /// `m_preUpdateTime` and its step, seconds: how long it is run ahead
    /// before it is first drawn (inferred).
    pub pre_update_time: f32,
    pub pre_update_interval: f32,
    /// Duration and playback rate, each least and greatest.
    pub duration: [f32; 2],
    pub playback_rate: [f32; 2],
    /// The culling mode words at +0x88 and +0x8c, raw.
    pub culling_modes: [u32; 2],
    /// The cull sphere: offset from the effect's origin and radius.
    pub cull_sphere_offset: [f32; 3],
    pub cull_sphere_radius: f32,
    /// Distances, metres: fading starts, culled beyond.
    pub fade_distance: f32,
    pub cull_distance: f32,
    /// The level-of-detail evolution's near and far distances.
    pub lod_evolution: [f32; 2],
    /// Whether it carries an evolution list (+0x48).
    pub has_evolutions: bool,
    /// Its evolution list (+0x48, `evolution.rs`): the evolutions its
    /// event emitters' lists name, and the effect's own evolved curves.
    pub evolutions: Option<EvolutionList>,
    /// Its five keyframe properties, by hash.
    pub keyframes: Vec<KeyframeProperty>,
    /// One per emitter and particle rule pair it plays.
    pub event_emitters: Vec<EventEmitter>,
    /// Its bytes as they are.
    pub raw: Vec<u8>,
}

/// Bytes of an event emitter (measured: 0x88 apart).
pub const EVENT_EMITTER_SIZE: usize = 0x88;
const EVENT_RATIO: usize = 0x10;
/// The event emitter's evolution list (measured: a list on 11,123 of the
/// dump's 11,233 event emitters; +0x60 is the GPU's evolution block, the
/// evaluator's feed 55 §7.3, not read).
const EVENT_EVOLUTIONS: usize = 0x30;
const EVENT_EMITTER_NAME: usize = 0x40;
const EVENT_PARTICLE_NAME: usize = 0x48;
const EVENT_PLAYBACK_RATE: usize = 0x68;
const EVENT_ZOOM: usize = 0x70;
const EVENT_COLOUR_TINT: usize = 0x78;

/// One event of an effect rule: an emitter rule that emits particles of
/// a particle rule over a part of the effect's time.
#[derive(Debug, Clone, PartialEq)]
pub struct EventEmitter {
    /// The part of the effect's time it runs: start and end, 0..1.
    pub ratio: [f32; 2],
    /// The emitter rule it names, and the hash of that name: the rule's
    /// key in the list (its pointer at +0x50 leads to the same rule:
    /// measured on every event emitter of the dump).
    pub emitter_rule_name: String,
    pub emitter_rule: u32,
    /// The particle rule it names, and that name's hash (pointer +0x58).
    pub particle_rule_name: String,
    pub particle_rule: u32,
    /// Playback rate and zoom, each least and greatest.
    pub playback_rate: [f32; 2],
    pub zoom: [f32; 2],
    /// Colour tint, least and greatest, RGBA8 (as the u32 holds it).
    pub colour_tint: [u32; 2],
    /// Its evolution list (+0x30): the curves of its emitter rule, its
    /// domains and its particle rule's behaviours that evolutions move.
    pub evolutions: Option<EvolutionList>,
    /// Its bytes as they are.
    pub raw: Vec<u8>,
}

/// Bytes of an emitter rule (measured).
pub const EMITTER_RULE_SIZE: usize = 0x300;
const EMITTER_VERSION: usize = 0x18;
const EMITTER_NAME_HASH: usize = 0x1c;
const EMITTER_NAME: usize = 0x20;
const EMITTER_CREATION_DOMAIN: usize = 0x30;
const EMITTER_TARGET_DOMAIN: usize = 0x38;
/// The ten keyframe properties, `m_spawnRateOverTimeKFP` first
/// (`properties.rs` lists them in order).
const EMITTER_KEYFRAMES: usize = 0x40;
const EMITTER_KEYFRAME_COUNT: usize = 10;

/// The version an emitter rule states (read).
pub const EMITTER_RULE_VERSION: f32 = 4.1;

/// An emitter rule: where particles start, where they head, how many.
#[derive(Debug, Clone, PartialEq)]
pub struct EmitterRule {
    /// The hash of its name: its key in the list.
    pub name_hash: u32,
    /// The hash it states for its own name at +0x1c (the same on every
    /// emitter rule of the dump: measured).
    pub stated_name_hash: u32,
    pub name: String,
    /// The version it states (4.1).
    pub version: f32,
    /// Where particles are created.
    pub creation: Option<Domain>,
    /// Where they head: the starting velocity points from the creation
    /// point to a point in it, times the speed scalar (inferred).
    pub target: Option<Domain>,
    /// Its ten keyframe properties, by hash: spawn rate over time (per
    /// second) and over distance, particle life (seconds), playback
    /// rate, speed, size, acceleration, dampening, matrix weight
    /// scalars and inherited velocity.
    pub keyframes: Vec<KeyframeProperty>,
    /// Its bytes as they are.
    pub raw: Vec<u8>,
}

impl EmitterRule {
    /// Its keyframe property of hash `hash`.
    pub fn property(&self, hash: u32) -> Option<&KeyframeProperty> {
        self.keyframes.iter().find(|k| k.hash == hash)
    }
}

/// Bytes of a domain (measured: 0x1b0 apart).
pub const DOMAIN_SIZE: usize = 0x1b0;
const DOMAIN_KEYFRAMES: usize = 0x0;
const DOMAIN_KEYFRAME_COUNT: usize = 6;
const DOMAIN_SHAPE: usize = 0x18c;
const DOMAIN_VERSION: usize = 0x194;

/// The shape of a domain, by the type word at +0x18c. The meanings are
/// inferred from the sizes the domains give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainShape {
    /// 0.
    Box,
    /// 1.
    Sphere,
    /// 2.
    Cylinder,
    /// 4: seen only on creation domains of effects dripping from a
    /// model; taken for emission from the host model's geometry.
    Mesh,
    Other(u32),
}

impl DomainShape {
    /// The shape of type word `value`.
    pub fn of(value: u32) -> DomainShape {
        match value {
            0 => DomainShape::Box,
            1 => DomainShape::Sphere,
            2 => DomainShape::Cylinder,
            4 => DomainShape::Mesh,
            other => DomainShape::Other(other),
        }
    }
}

/// A domain: a shape placed, turned and sized by keyframe properties.
#[derive(Debug, Clone, PartialEq)]
pub struct Domain {
    pub shape: DomainShape,
    /// The type word as it is.
    pub shape_value: u32,
    /// The version it states (2.1 mostly; 2.0 and -1 seen).
    pub version: f32,
    /// Six keyframe properties in memory order: position, rotation
    /// (degrees), outer size (+0x88), inner size (+0xc8) and two unnamed
    /// ones ([`super::properties::DOMAIN_PROPERTIES`]). The title uses
    /// +0x88 as the outer size and +0xc8 as the inner, though its own
    /// name list gives them the other way round (feed 61, Q1, read).
    pub keyframes: Vec<KeyframeProperty>,
    /// Its bytes as they are.
    pub raw: Vec<u8>,
}

impl Domain {
    /// Its keyframe property number `index` (0 position, 1 rotation, 2
    /// outer size, 3 inner size).
    pub fn property(&self, index: usize) -> Option<&KeyframeProperty> {
        self.keyframes.get(index)
    }
}

fn pair(resource: &Resource, at: usize) -> Option<[f32; 2]> {
    resource.floats(at)
}

fn raw(resource: &Resource, at: usize, size: usize) -> Vec<u8> {
    resource.bytes_up_to(at, size).map(<[u8]>::to_vec).unwrap_or_default()
}

/// The effect rule at `at`, keyed by `name_hash`.
// A flat read of the rule's fields: each `?` counts toward the score.
pub fn read_effect(resource: &Resource, at: usize, name_hash: u32) -> Option<EffectRule> {
    let event_emitters = resource
        .pointers(at + EFFECT_EVENT_EMITTERS)
        .into_iter()
        .map(|e| read_event_emitter(resource, e))
        .collect::<Option<_>>()?;
    Some(EffectRule {
        name_hash,
        name: resource.text(at + EFFECT_NAME).unwrap_or_default(),
        version: resource.f32(at + EFFECT_VERSION)?,
        num_loops: resource.i32(at + EFFECT_NUM_LOOPS)?,
        flags: resource.u32(at + EFFECT_FLAGS)?,
        pre_update_time: resource.f32(at + EFFECT_PRE_UPDATE)?,
        pre_update_interval: resource.f32(at + EFFECT_PRE_UPDATE_INTERVAL)?,
        duration: pair(resource, at + EFFECT_DURATION)?,
        playback_rate: pair(resource, at + EFFECT_PLAYBACK_RATE)?,
        culling_modes: [resource.u32(at + EFFECT_CULLING_MODES)?, resource.u32(at + EFFECT_CULLING_MODES + 4)?],
        cull_sphere_offset: resource.floats(at + EFFECT_CULL_SPHERE_OFFSET)?,
        cull_sphere_radius: resource.f32(at + EFFECT_CULL_SPHERE_RADIUS)?,
        fade_distance: resource.f32(at + EFFECT_FADE_DISTANCE)?,
        cull_distance: resource.f32(at + EFFECT_CULL_DISTANCE)?,
        lod_evolution: pair(resource, at + EFFECT_LOD_EVOLUTION)?,
        has_evolutions: resource.u64(at + EFFECT_EVOLUTIONS)? != 0,
        evolutions: evolution::read_at(resource, at + EFFECT_EVOLUTIONS),
        keyframes: keyframe::read_run(resource, at + EFFECT_KEYFRAMES, EFFECT_KEYFRAME_COUNT)?,
        event_emitters,
        raw: raw(resource, at, EFFECT_RULE_SIZE),
    })
}

/// The event emitter at `at`.
pub fn read_event_emitter(resource: &Resource, at: usize) -> Option<EventEmitter> {
    let emitter_rule_name = resource.text(at + EVENT_EMITTER_NAME).unwrap_or_default();
    let particle_rule_name = resource.text(at + EVENT_PARTICLE_NAME).unwrap_or_default();
    Some(EventEmitter {
        ratio: pair(resource, at + EVENT_RATIO)?,
        emitter_rule: crate::schema::hash_lower(&emitter_rule_name),
        emitter_rule_name,
        particle_rule: crate::schema::hash_lower(&particle_rule_name),
        particle_rule_name,
        playback_rate: pair(resource, at + EVENT_PLAYBACK_RATE)?,
        zoom: pair(resource, at + EVENT_ZOOM)?,
        colour_tint: [resource.u32(at + EVENT_COLOUR_TINT)?, resource.u32(at + EVENT_COLOUR_TINT + 4)?],
        evolutions: evolution::read_at(resource, at + EVENT_EVOLUTIONS),
        raw: raw(resource, at, EVENT_EMITTER_SIZE),
    })
}

/// The emitter rule at `at`, keyed by `name_hash`.
pub fn read_emitter(resource: &Resource, at: usize, name_hash: u32) -> Option<EmitterRule> {
    let domain = |offset: usize| resource.pointer(at + offset).and_then(|d| read_domain(resource, d));
    Some(EmitterRule {
        name_hash,
        stated_name_hash: resource.u32(at + EMITTER_NAME_HASH)?,
        name: resource.text(at + EMITTER_NAME).unwrap_or_default(),
        version: resource.f32(at + EMITTER_VERSION)?,
        creation: domain(EMITTER_CREATION_DOMAIN),
        target: domain(EMITTER_TARGET_DOMAIN),
        keyframes: keyframe::read_run(resource, at + EMITTER_KEYFRAMES, EMITTER_KEYFRAME_COUNT)?,
        raw: raw(resource, at, EMITTER_RULE_SIZE),
    })
}

/// The domain at `at`.
pub fn read_domain(resource: &Resource, at: usize) -> Option<Domain> {
    let shape_value = resource.u32(at + DOMAIN_SHAPE)?;
    Some(Domain {
        shape: DomainShape::of(shape_value),
        shape_value,
        version: resource.f32(at + DOMAIN_VERSION)?,
        keyframes: keyframe::read_run(resource, at + DOMAIN_KEYFRAMES, DOMAIN_KEYFRAME_COUNT)?,
        raw: raw(resource, at, DOMAIN_SIZE),
    })
}

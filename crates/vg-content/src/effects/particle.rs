//! The particle rule (`ptxParticleRule`): how one kind of particle looks
//! and changes over its life — its behaviours (`ptxBehaviour`s, each a
//! run of keyframe properties), its textures, its shader options and how
//! it is drawn. Offsets measured on the dump by the evaluator and checked
//! here; meanings inferred unless the comment says read or measured.

use super::keyframe::{self, KEYFRAME_PROPERTY_SIZE, KeyframeProperty, KeyframeTexture};
use super::properties::{self, BehaviourKind};
use super::resource::Resource;

/// Bytes of a particle rule (measured: the dictionary's rules are this
/// far apart).
pub const PARTICLE_RULE_SIZE: usize = 0x430;
const TEX_FRAME_ID: usize = 0x170;
const PARTICLE_NAME: usize = 0x178;
const BEHAVIOURS: usize = 0x188;
const TEXTURE_SLOTS: usize = 0x2f0;
const SHADER_OPTIONS: usize = 0x370;
const KEYFRAME_TEXTURE: usize = 0x388;
/// The sort mode byte; the draw kind is the next.
const SORT_MODE: usize = 0x410;
const DRAW_KIND: usize = 0x411;

/// Texture slots of a particle rule, 64-bit texture database ids, 8
/// bytes apart from +0x2f0.
pub const TEXTURE_SLOT_COUNT: usize = 11;

/// What each texture slot is taken to hold, from the formats of the
/// textures found in it (inferred).
pub const TEXTURE_SLOT_ROLES: [&str; TEXTURE_SLOT_COUNT] = [
    "colour (BC7 sRGB)",
    "normal (BC5)",
    "map (BC7 linear)",
    "map (BC7 linear)",
    "mask (BC4)",
    "emissive (BC6H)",
    "shape atlas (BC4)",
    "colour ramp (BC6H)",
    "distortion (BC5)",
    "alpha atlas (BC4)",
    "flow or normal (BC5)",
];

/// How a particle is drawn: the byte at +0x411.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawKind {
    /// 0: a camera-facing sprite.
    Sprite,
    /// 1: a model (measured: such rules, and only they, list drawables at
    /// +0x3b0, but for 24 that list none).
    Model,
    /// 2: a trail (measured: such rules, and only they, have a trail
    /// behaviour and the `trail` shader option).
    Trail,
    Other(u8),
}

impl DrawKind {
    /// The draw kind of byte `value`.
    pub fn of(value: u8) -> DrawKind {
        match value {
            0 => DrawKind::Sprite,
            1 => DrawKind::Model,
            2 => DrawKind::Trail,
            other => DrawKind::Other(other),
        }
    }
}

/// One shader option of a particle rule: the option's name hash and its
/// value (a hash for the modes, else a raw word).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShaderOption {
    pub option: u32,
    pub value: u32,
}

impl ShaderOption {
    /// The option's name, if known.
    pub fn option_name(&self) -> Option<&'static str> {
        properties::option_name(self.option)
    }

    /// The value's name, if it is a known hash.
    pub fn value_name(&self) -> Option<&'static str> {
        properties::option_name(self.value)
    }
}

/// Bytes kept raw after a behaviour's keyframe properties: its own
/// fields follow them. The longest the title reads is the colour
/// behaviour's, to +0x55 past its six properties (the evaluator's feed
/// 61, §6), so this much is kept.
pub const BEHAVIOUR_TAIL: usize = 0x60;
/// Where a keyframe property's invert byte lies (its random pick taken
/// as one less it; feed 61, §2, read).
const INVERT: usize = 0x38;
/// Keyframe properties a behaviour has at most (the light behaviour has
/// nine).
const MAX_BEHAVIOUR_KEYFRAMES: usize = 12;
/// Where the animate-texture behaviour's last frame number lies, after
/// its one keyframe property (`m_lastFrameId`, the frame count less
/// one).
const LAST_FRAME_ID: usize = 0xc;

/// One behaviour of a particle rule. A behaviour starts with its
/// keyframe properties (it has no header); its kind is told by their
/// hashes.
#[derive(Debug, Clone, PartialEq)]
pub struct Behaviour {
    pub kind: BehaviourKind,
    pub keyframes: Vec<KeyframeProperty>,
    /// Per keyframe property, whether its invert byte is set.
    pub inverted: Vec<bool>,
    /// The first [`BEHAVIOUR_TAIL`] bytes after the keyframe properties
    /// (all of the first bytes for one without).
    pub tail: Vec<u8>,
}

impl Behaviour {
    /// Its keyframe property of hash `hash`.
    pub fn property(&self, hash: u32) -> Option<&KeyframeProperty> {
        self.keyframes.iter().find(|k| k.hash == hash)
    }

    /// For an animate-texture behaviour, the number of its last frame.
    pub fn last_frame_id(&self) -> Option<u32> {
        if self.kind != BehaviourKind::AnimateTexture {
            return None;
        }
        let bytes = self.tail.get(LAST_FRAME_ID..LAST_FRAME_ID + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }
}

/// A particle rule.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleRule {
    /// The hash of its name: its key in the list.
    pub name_hash: u32,
    pub name: String,
    /// `texFrameIdMin` / `Max`: the range a particle's first flipbook
    /// frame is picked from.
    pub tex_frame_id: [i32; 2],
    pub behaviours: Vec<Behaviour>,
    /// Texture database ids, 0 where a slot is empty ([`TEXTURE_SLOT_ROLES`]).
    pub textures: [u64; TEXTURE_SLOT_COUNT],
    pub shader_options: Vec<ShaderOption>,
    /// How its particles are sorted for drawing (+0x410, 0 to 4 seen;
    /// read: the title copies it into the GPU emitter record's word at
    /// 388, from which the GPU draw-batch program makes each particle's
    /// sort key: 0 its distance from the camera, 1 that negated, 2 its
    /// age, 3 that negated, 4 a random pick, else none). Not a blend:
    /// smoke and flames have every value.
    pub sort_mode: u8,
    pub draw: DrawKind,
    /// The draw-variable texture (+0x388), if it reads; not the
    /// behaviours' curves ([`KeyframeTexture`]).
    pub keyframe_texture: Option<KeyframeTexture>,
    /// Its bytes as they are.
    pub raw: Vec<u8>,
}

impl ParticleRule {
    /// Its first behaviour of kind `kind`.
    pub fn behaviour(&self, kind: BehaviourKind) -> Option<&Behaviour> {
        self.behaviours.iter().find(|b| b.kind == kind)
    }

    /// Its shader option of hash `option`, if it has it.
    pub fn option(&self, option: u32) -> Option<ShaderOption> {
        self.shader_options.iter().copied().find(|o| o.option == option)
    }

    /// Frames of its flipbook: its animate-texture behaviour's last frame
    /// number and one (none without that behaviour).
    pub fn frame_count(&self) -> Option<u32> {
        self.behaviour(BehaviourKind::AnimateTexture)?.last_frame_id().map(|last| last + 1)
    }
}

/// The particle rule at `at`, keyed by `name_hash`.
pub fn read_particle(resource: &Resource, at: usize, name_hash: u32) -> Option<ParticleRule> {
    let draw = resource.u8(at + DRAW_KIND)?;
    Some(ParticleRule {
        name_hash,
        name: resource.text(at + PARTICLE_NAME).unwrap_or_default(),
        tex_frame_id: [resource.i32(at + TEX_FRAME_ID)?, resource.i32(at + TEX_FRAME_ID + 4)?],
        behaviours: resource.pointers(at + BEHAVIOURS).into_iter().map(|b| read_behaviour(resource, b)).collect::<Option<_>>()?,
        textures: texture_slots(resource, at)?,
        shader_options: shader_options(resource, at + SHADER_OPTIONS)?,
        sort_mode: resource.u8(at + SORT_MODE)?,
        draw: DrawKind::of(draw),
        keyframe_texture: resource.pointer(at + KEYFRAME_TEXTURE).and_then(|k| keyframe::read_texture(resource, k)),
        raw: resource.bytes_up_to(at, PARTICLE_RULE_SIZE).map(<[u8]>::to_vec).unwrap_or_default(),
    })
}

fn texture_slots(resource: &Resource, at: usize) -> Option<[u64; TEXTURE_SLOT_COUNT]> {
    let mut slots = [0u64; TEXTURE_SLOT_COUNT];
    for (k, slot) in slots.iter_mut().enumerate() {
        *slot = resource.u64(at + TEXTURE_SLOTS + 8 * k)?;
    }
    Some(slots)
}

/// The (option hash, value) pairs of the array at `at`.
fn shader_options(resource: &Resource, at: usize) -> Option<Vec<ShaderOption>> {
    let (start, count) = resource.array(at)?;
    (0..count)
        .map(|k| Some(ShaderOption { option: resource.u32(start + 8 * k)?, value: resource.u32(start + 8 * k + 4)? }))
        .collect()
}

/// Whether the words at `at` are a keyframe property of a behaviour: its
/// hash stated twice, and either a known property's or with entries of
/// its own (fields after the properties can repeat a word, a float
/// mostly, without being one).
fn is_behaviour_keyframe(resource: &Resource, at: usize) -> bool {
    keyframe::property_hash(resource, at).is_some_and(|hash| properties::property(hash).is_some() || keyframe::has_entries(resource, at))
}

/// The behaviour at `at`.
pub fn read_behaviour(resource: &Resource, at: usize) -> Option<Behaviour> {
    let count = (0..MAX_BEHAVIOUR_KEYFRAMES).take_while(|&k| is_behaviour_keyframe(resource, at + KEYFRAME_PROPERTY_SIZE * k)).count();
    let keyframes = keyframe::read_run(resource, at, count)?;
    let kind = match keyframes.iter().find_map(|k| properties::property(k.hash)?.behaviour) {
        Some(kind) => kind,
        None if keyframes.is_empty() => BehaviourKind::NoKeyframes,
        None => BehaviourKind::Unknown,
    };
    let inverted = (0..count).map(|k| resource.u8(at + KEYFRAME_PROPERTY_SIZE * k + INVERT).is_some_and(|b| b != 0)).collect();
    let tail_at = at + KEYFRAME_PROPERTY_SIZE * count;
    let tail = resource.bytes_up_to(tail_at, BEHAVIOUR_TAIL)?.to_vec();
    Some(Behaviour { kind, keyframes, inverted, tail })
}

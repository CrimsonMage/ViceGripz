//! The hashes the effect library's structures are keyed by: the names of
//! keyframe properties (`class:member`, hashed in lower case,
//! [`schema::hash_lower`]) and of the particle shaders' options and
//! their values. Where the engine's name is known (recovered by hashing
//! the engine family's member names and matching them to the file's
//! hashes) the constant is computed from it; where no name matched, the
//! constant is the hash as the file holds it, named for what it is
//! taken to be (marked inferred).
//!
//! These are format constants, not a list of the title's content.

use crate::schema::hash_lower;

/// What a behaviour of a particle rule is: told by the hashes of its
/// keyframe properties (a behaviour holds no type of its own).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BehaviourKind {
    Acceleration,
    AnimateTexture,
    Attractor,
    /// Inferred: two keyframe properties with unnamed hashes on rules of
    /// colliding particles.
    Collision,
    Colour,
    Dampening,
    Decal,
    FogVolume,
    Light,
    MatrixWeight,
    /// Inferred: one unnamed keyframe property on wandering particles
    /// (insects).
    Noise,
    Rotation,
    Size,
    /// The trail draw behaviour (`ptxd_Trail`).
    Trail,
    Velocity,
    /// Inferred: one unnamed keyframe property followed by level-of-detail
    /// ranges (the engine's `ptxu_Wind:m_influenceKFP` hashes otherwise).
    Wind,
    ZCull,
    /// One unnamed keyframe property whose values switch between 0 and 1
    /// (inferred: a toggle).
    Toggle,
    /// Keyframe properties whose hashes no name matched.
    Unknown,
    /// No keyframe properties: the age and draw behaviours and others,
    /// not told apart.
    NoKeyframes,
}

/// One known keyframe property: its hash, its name, and the behaviour it
/// belongs to (`None` for the rules' and domains' own properties).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Property {
    pub hash: u32,
    pub name: &'static str,
    pub behaviour: Option<BehaviourKind>,
}

/// A property whose engine name is known: its hash is computed.
const fn named(name: &'static str, behaviour: Option<BehaviourKind>) -> Property {
    Property { hash: hash_lower(name), name, behaviour }
}

/// A property no name matched: the hash as the file holds it.
const fn unnamed(hash: u32, name: &'static str, behaviour: Option<BehaviourKind>) -> Property {
    Property { hash, name, behaviour }
}

// The emitter rule's ten keyframe properties, in the order the rule holds
// them from +0x40.
pub const SPAWN_RATE_OVER_TIME: u32 = hash_lower("ptxEmitterRule:m_spawnRateOverTimeKFP");
pub const SPAWN_RATE_OVER_DIST: u32 = hash_lower("ptxEmitterRule:m_spawnRateOverDistKFP");
pub const PARTICLE_LIFE: u32 = hash_lower("ptxEmitterRule:m_particleLifeKFP");
pub const PLAYBACK_RATE_SCALAR: u32 = hash_lower("ptxEmitterRule:m_playbackRateScalarKFP");
pub const SPEED_SCALAR: u32 = hash_lower("ptxEmitterRule:m_speedScalarKFP");
pub const SIZE_SCALAR: u32 = hash_lower("ptxEmitterRule:m_sizeScalarKFP");
pub const ACCN_SCALAR: u32 = hash_lower("ptxEmitterRule:m_accnScalarKFP");
pub const DAMPENING_SCALAR: u32 = hash_lower("ptxEmitterRule:m_dampeningScalarKFP");
pub const MATRIX_WEIGHT_SCALAR: u32 = hash_lower("ptxEmitterRule:m_matrixWeightScalarKFP");
pub const INHERIT_VELOCITY: u32 = hash_lower("ptxEmitterRule:m_inheritVelocityKFP");

// The effect rule's five keyframe properties, from +0xb8.
pub const COLOUR_TINT_MIN: u32 = hash_lower("ptxEffectRule:m_colourTintMinKFP");
pub const COLOUR_TINT_MAX: u32 = hash_lower("ptxEffectRule:m_colourTintMaxKFP");
pub const ZOOM_SCALAR: u32 = hash_lower("ptxEffectRule:m_zoomScalarKFP");
pub const DATA_SPHERE: u32 = hash_lower("ptxEffectRule:m_dataSphereKFP");
pub const DATA_CAPSULE: u32 = hash_lower("ptxEffectRule:m_dataCapsuleKFP");

// Behaviour properties the readers ask for by name.
pub const SIZE_MIN: u32 = hash_lower("ptxu_Size:m_whdMinKFP");
pub const SIZE_MAX: u32 = hash_lower("ptxu_Size:m_whdMaxKFP");
pub const ACCELERATION_MIN: u32 = hash_lower("ptxu_Acceleration:m_xyzMinKFP");
pub const ACCELERATION_MAX: u32 = hash_lower("ptxu_Acceleration:m_xyzMaxKFP");
pub const ANIMATION_RATE: u32 = hash_lower("ptxu_AnimateTexture:m_animRateKFP");
/// Inferred: the colour behaviour's per-life RGBA curve (its second
/// property; no name matched).
pub const COLOUR_RGBA: u32 = 0xe785_1995;
/// Inferred: the wind behaviour's influence (no name matched).
pub const WIND_INFLUENCE: u32 = 0x89dc_e430;

use BehaviourKind as B;

/// Every keyframe property the readers know, by hash. Unnamed ones carry
/// a name in angle brackets for display.
pub const PROPERTIES: &[Property] = &[
    named("ptxEmitterRule:m_spawnRateOverTimeKFP", None),
    named("ptxEmitterRule:m_spawnRateOverDistKFP", None),
    named("ptxEmitterRule:m_particleLifeKFP", None),
    named("ptxEmitterRule:m_playbackRateScalarKFP", None),
    named("ptxEmitterRule:m_speedScalarKFP", None),
    named("ptxEmitterRule:m_sizeScalarKFP", None),
    named("ptxEmitterRule:m_accnScalarKFP", None),
    named("ptxEmitterRule:m_dampeningScalarKFP", None),
    named("ptxEmitterRule:m_matrixWeightScalarKFP", None),
    named("ptxEmitterRule:m_inheritVelocityKFP", None),
    named("ptxEffectRule:m_colourTintMinKFP", None),
    named("ptxEffectRule:m_colourTintMaxKFP", None),
    named("ptxEffectRule:m_zoomScalarKFP", None),
    named("ptxEffectRule:m_dataSphereKFP", None),
    named("ptxEffectRule:m_dataCapsuleKFP", None),
    named("ptxu_Acceleration:m_xyzMinKFP", Some(B::Acceleration)),
    named("ptxu_Acceleration:m_xyzMaxKFP", Some(B::Acceleration)),
    named("ptxu_AnimateTexture:m_animRateKFP", Some(B::AnimateTexture)),
    named("ptxu_Attractor:m_strengthKFP", Some(B::Attractor)),
    unnamed(0xfa18_3e19, "ptxu_Collision:<unnamed 1>", Some(B::Collision)),
    unnamed(0xb7e5_17c3, "ptxu_Collision:<unnamed 2>", Some(B::Collision)),
    named("ptxu_Colour:m_emissiveIntensityKFP", Some(B::Colour)),
    unnamed(COLOUR_RGBA, "ptxu_Colour:<rgba>", Some(B::Colour)),
    unnamed(0xc144_4d14, "ptxu_Colour:<unnamed 3>", Some(B::Colour)),
    unnamed(0x6dfb_a680, "ptxu_Colour:<unnamed 4>", Some(B::Colour)),
    unnamed(0xa093_0bb2, "ptxu_Colour:<unnamed 5>", Some(B::Colour)),
    unnamed(0xd24d_ef27, "ptxu_Colour:<unnamed 6>", Some(B::Colour)),
    named("ptxu_Dampening:m_xyzMinKFP", Some(B::Dampening)),
    named("ptxu_Dampening:m_xyzMaxKFP", Some(B::Dampening)),
    named("ptxu_Decal:m_dimensionsKFP", Some(B::Decal)),
    named("ptxu_Decal:m_alphaKFP", Some(B::Decal)),
    named("ptxu_FogVolume:m_rgbTintMinKFP", Some(B::FogVolume)),
    named("ptxu_FogVolume:m_rgbTintMaxKFP", Some(B::FogVolume)),
    named("ptxu_FogVolume:m_densityRangeKFP", Some(B::FogVolume)),
    named("ptxu_FogVolume:m_rotationMinKFP", Some(B::FogVolume)),
    named("ptxu_FogVolume:m_rotationMaxKFP", Some(B::FogVolume)),
    named("ptxu_FogVolume:m_scaleMinKFP", Some(B::FogVolume)),
    named("ptxu_FogVolume:m_scaleMaxKFP", Some(B::FogVolume)),
    unnamed(0xcc31_ad40, "ptxu_FogVolume:<unnamed 7>", Some(B::FogVolume)),
    named("ptxu_Light:m_rgbMinKFP", Some(B::Light)),
    named("ptxu_Light:m_rgbMaxKFP", Some(B::Light)),
    named("ptxu_Light:m_intensityKFP", Some(B::Light)),
    named("ptxu_Light:m_rangeKFP", Some(B::Light)),
    named("ptxu_Light:m_coronaRgbMinKFP", Some(B::Light)),
    named("ptxu_Light:m_coronaRgbMaxKFP", Some(B::Light)),
    named("ptxu_Light:m_coronaIntensityKFP", Some(B::Light)),
    named("ptxu_Light:m_coronaSizeKFP", Some(B::Light)),
    named("ptxu_Light:m_coronaFlareKFP", Some(B::Light)),
    named("ptxu_MatrixWeight:m_mtxWeightKFP", Some(B::MatrixWeight)),
    unnamed(0xde74_8af4, "ptxu_Noise:<unnamed>", Some(B::Noise)),
    named("ptxu_Rotation:m_initialAngleMinKFP", Some(B::Rotation)),
    named("ptxu_Rotation:m_initialAngleMaxKFP", Some(B::Rotation)),
    named("ptxu_Rotation:m_angleMinKFP", Some(B::Rotation)),
    named("ptxu_Rotation:m_angleMaxKFP", Some(B::Rotation)),
    named("ptxu_Size:m_whdMinKFP", Some(B::Size)),
    named("ptxu_Size:m_whdMaxKFP", Some(B::Size)),
    named("ptxu_Size:m_tblrScalarKFP", Some(B::Size)),
    named("ptxu_Size:m_tblrVelScalarKFP", Some(B::Size)),
    named("ptxd_Trail:m_texInfoKFP", Some(B::Trail)),
    named("ptxu_Velocity:m_angleKFP", Some(B::Velocity)),
    unnamed(WIND_INFLUENCE, "ptxu_Wind:<influence>", Some(B::Wind)),
    named("ptxu_ZCull:m_heightKFP", Some(B::ZCull)),
    named("ptxu_ZCull:m_fadeDistKFP", Some(B::ZCull)),
    unnamed(0x6d57_6c8d, "<toggle>", Some(B::Toggle)),
];

/// The known property of hash `hash`.
pub fn property(hash: u32) -> Option<&'static Property> {
    PROPERTIES.iter().find(|p| p.hash == hash)
}

/// The keyframe properties of a domain, in the order it holds them from
/// +0 (creation and target domains have hashes of their own; no name
/// matched either set). The meanings are the engine family's order of
/// `ptxDomain` members (inferred; the last two are unnamed).
pub const DOMAIN_PROPERTIES: [&str; 6] = ["position", "rotation", "sizeOuter", "sizeInner", "<unnamed 5>", "<unnamed 6>"];

// Particle shader options (`ptxShaderVar` names, lower case).
pub const LIGHTING_MODE: u32 = hash_lower("lightingmode");
pub const PROJECTION_MODE: u32 = hash_lower("projectionmode");
pub const DIFFUSE_MODE: u32 = hash_lower("diffusemode");
pub const SOFT: u32 = hash_lower("soft");
pub const REFRACT: u32 = hash_lower("refract");
pub const ALPHA_THRESHOLD: u32 = hash_lower("alphathreshold");
pub const TRAIL: u32 = hash_lower("trail");

/// The names of shader options and of their values that are known (the
/// rest print as hashes). Three lighting modes and one diffuse mode have
/// unnamed hashes; what they are taken for (lit smoke, steam,
/// emissive/haze; a second diffuse mode) is inferred from the effects
/// that use them.
const OPTION_NAMES: &[(u32, &str)] = &[
    (LIGHTING_MODE, "lightingmode"),
    (PROJECTION_MODE, "projectionmode"),
    (DIFFUSE_MODE, "diffusemode"),
    (SOFT, "soft"),
    (REFRACT, "refract"),
    (ALPHA_THRESHOLD, "alphathreshold"),
    (TRAIL, "trail"),
    (hash_lower("normalspec"), "normalspec"),
    (hash_lower("rgba"), "rgba"),
    (hash_lower("none"), "none"),
    (0xc228_c28e, "<lit smoke>"),
    (0xc703_b792, "<steam>"),
    (0xc16b_33cc, "<emissive>"),
    (0xe810_53db, "<diffuse 2>"),
];

/// The name of a shader option or option value, if known.
pub fn option_name(hash: u32) -> Option<&'static str> {
    OPTION_NAMES.iter().find(|(h, _)| *h == hash).map(|(_, name)| *name)
}

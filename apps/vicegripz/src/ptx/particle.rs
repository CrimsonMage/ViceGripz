//! One live particle, the title's CPU point record (0xb0 bytes, the
//! evaluator's feed 61, §5) as the behaviours read and write it, and
//! what a frame of an emitter gives the behaviours ([`Context`]).

use super::Transform;

/// The emitter rule's scalars at the particle's birth, as factors (the
/// percent already taken): size, acceleration and dampening per axis
/// (feed 61, §0: evaluated at the birth time, read).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scalars {
    pub size: [f32; 3],
    pub acceleration: [f32; 3],
    pub dampening: [f32; 3],
}

/// One live particle: the point record's fields the behaviours use, with
/// their offsets in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    /// +0x8c: the seed every random pick of the particle hashes.
    pub seed: u32,
    /// +0x1c: the share of its life gone, 0..1 (the curves' time).
    pub life_ratio: f32,
    /// +0x98: one over its life (1/s).
    pub inverse_life: f32,
    /// +0x9c: the emitter's time (0..1) at its birth.
    pub birth_time: f32,
    /// +0xa0: its time scale, multiplying the step in every integrator.
    pub time_scale: f32,
    /// Seconds lived (the noise stand-in's clock).
    pub age: f32,
    /// +0x10: where it is (world, metres).
    pub position: [f32; 3],
    /// +0x50: its velocity (m/s; the record keeps a direction and a
    /// speed).
    pub velocity: [f32; 3],
    /// +0x90: its first angle; +0x30: the angle turned since, or the
    /// absolute angle of a rotation that does not accumulate (radians).
    pub initial_angle: f32,
    pub angle: f32,
    /// +0x7a, +0x7b, +0x7c: flipbook frames A and B and its start frame;
    /// +0x4c: the phase from A to B. `frames_stopped` once a flipbook
    /// that does not loop has ended.
    pub frame_a: u32,
    pub frame_b: u32,
    pub start_frame: u32,
    pub frame_phase: f32,
    pub frames_stopped: bool,
    /// +0x60: colour and alpha (linear).
    pub colour: [f32; 4],
    /// +0x0c: emissive intensity.
    pub emissive: f32,
    /// +0x58: corners' reach: left, right, bottom, top (metres).
    pub extents: [f32; 4],
    /// +0x68: the speed stretch the draw applies, where the size behaviour
    /// leaves it to the draw (metres; along the velocity).
    pub stretch: f32,
    pub scalars: Scalars,
}

/// An attractor's shape at a frame (its domain's instance).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttractorShape {
    pub segment: super::rules::Segment,
    /// Its inner radius and reach (metres) and its swirl.
    pub r0: f32,
    pub reach: f32,
    pub swirl: f32,
}

/// What one frame of an emitter gives its behaviours.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    pub transform: &'a Transform,
    /// The effect's time and the emitter's (each 0..1).
    pub effect_time: f32,
    pub emitter_time: f32,
    /// The emitter's zoom (+0x80 of the emitter instance) and the
    /// effect's.
    pub emitter_zoom: f32,
    pub effect_zoom: f32,
    /// The wind (`crate::wind_table`): its velocity at a particle's place
    /// is `wind.at(position)`.
    pub wind: &'a crate::wind_table::WindTable,
    /// The camera's distance from the effect (metres).
    pub camera_distance: f32,
    /// The event's tint times the effect's (multiplied into the colour).
    pub tint: [f32; 4],
    /// The particle rule's least and greatest start frame.
    pub frame_range: [u32; 2],
    /// The emitter's attractor, where it has one.
    pub attractor: Option<AttractorShape>,
}

impl Context<'_> {
    /// `v` turned into the world from space `space` (1 the effect's, 2
    /// the emitter's, taken as the effect's; else the world's) (feed 61,
    /// Q2: the spaces read; the emitter's matrix inferred the effect's).
    pub fn world_from(&self, v: [f32; 3], space: u32) -> [f32; 3] {
        if matches!(space, 1 | 2) { self.transform.rotate(v) } else { v }
    }

    /// `v` from the world into space `space`.
    pub fn space_from_world(&self, v: [f32; 3], space: u32) -> [f32; 3] {
        if matches!(space, 1 | 2) { self.transform.unrotate(v) } else { v }
    }
}

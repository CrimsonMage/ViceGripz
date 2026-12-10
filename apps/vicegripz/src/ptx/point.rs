//! What the simulation hands a renderer: one [`Point`] per live particle,
//! the fields of the title's 164-byte "ptx point" record that its sprite
//! renderer reads (the evaluator's feed 50, §3.1: `Q[o]` is byte `o` of
//! the record), and per particle rule a [`Batch`] saying how its points
//! are drawn. Renderer-neutral: no GPU types.

use vg_content::effects::particle::TEXTURE_SLOT_COUNT;

/// One live particle as the sprite renderer reads it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    /// Q[0..12]: colour and alpha (linear; the curve's colour times the
    /// tint and the distance fade).
    pub colour: [f32; 4],
    /// Q[16..24]: where it is (world, metres).
    pub position: [f32; 3],
    /// Q[28]: its turn about the view (radians; the record holds a half).
    pub rotation: f32,
    /// Q[44], high half: the share of its life gone (0..1).
    pub life: f32,
    /// Seconds since it was born, and a pick of its own (0..1): what
    /// the age and random sort modes order by.
    pub age: f32,
    pub pick: f32,
    /// Q[48]: flipbook frames A (byte 0) and B (byte 1) and the blend
    /// toward B (bits 16..29).
    pub frame_a: u32,
    pub frame_b: u32,
    pub frame_blend: f32,
    /// Q[112..124]: a direction and a length; a length over 0.001 draws
    /// the sprite along the direction (velocity-aligned), else facing
    /// the camera.
    pub direction: [f32; 3],
    pub stretch: f32,
    /// Q[128..140]: the corners' reach from the pivot: left, right,
    /// bottom, top (metres).
    pub extents: [f32; 4],
    /// The emissive brightness (the colour behaviour's intensity; feed 50
    /// §3.4 step 4's per-particle brightness, Q[96], inferred).
    pub emissive: f32,
    /// Which of the draw list's batches it is drawn in.
    pub batch: u32,
}

/// How a batch's light meets what lies behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendMode {
    /// Over what is behind by its alpha.
    #[default]
    Alpha,
    /// Added to what is behind (the title's transmittance 1).
    Additive,
    /// Bending what is behind (heat haze): not drawn, refraction is
    /// not ported.
    Refract,
}

/// How a batch's points are ordered for drawing: by a key per point,
/// drawn from the least key up. The title's particle sort modes, by the
/// rule's byte +0x410 (read: the GPU draw-batch program makes the key
/// from it; its merge sort takes the lesser key first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortMode {
    /// Key: the distance from the camera (the nearest drawn first).
    Distance,
    /// Key: the distance negated (the farthest drawn first: back to
    /// front, the mode of most rules).
    #[default]
    NegatedDistance,
    /// Key: the age (the youngest drawn first).
    Age,
    /// Key: the age negated (the oldest drawn first).
    NegatedAge,
    /// Key: a pick per particle.
    Random,
    /// No key: drawn as they lie.
    Unsorted,
}

impl SortMode {
    /// The mode of a rule's sort byte.
    pub fn of(byte: u8) -> SortMode {
        match byte {
            0 => SortMode::Distance,
            1 => SortMode::NegatedDistance,
            2 => SortMode::Age,
            3 => SortMode::NegatedAge,
            4 => SortMode::Random,
            _ => SortMode::Unsorted,
        }
    }

    /// The key of a point at `distance` from the camera, `age` seconds
    /// old, with its own pick `pick`.
    pub fn key(self, distance: f32, age: f32, pick: f32) -> f32 {
        match self {
            SortMode::Distance => distance,
            SortMode::NegatedDistance => -distance,
            SortMode::Age => age,
            SortMode::NegatedAge => -age,
            SortMode::Random => pick,
            SortMode::Unsorted => 0.0,
        }
    }
}

/// How a batch is lit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lighting {
    /// By the sun (wrapped about the sprite's facing) and the sky.
    #[default]
    Lit,
    /// By the sun from any side (light passing through: steam) and the
    /// sky.
    Translucent,
    /// Its own light: not lit.
    Emissive,
}

/// How the points of one particle rule are drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    /// The particle rule's name hash.
    pub particle_rule: u32,
    /// Its texture slots (texture database ids, 0 where empty:
    /// `vg_content::effects::particle::TEXTURE_SLOT_ROLES`).
    pub textures: [u64; TEXTURE_SLOT_COUNT],
    /// Frames of its flipbook (1 without one).
    pub frame_count: u32,
    pub blend: BlendMode,
    pub lighting: Lighting,
    /// Its `soft` shader option: faded where it meets what is behind.
    pub soft: bool,
    /// How its points are ordered.
    pub sort: SortMode,
}

/// A frame's points and the batches they are drawn in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrawList {
    pub points: Vec<Point>,
    pub batches: Vec<Batch>,
}

impl DrawList {
    /// The number of the batch of particle rule `batch.particle_rule`,
    /// added if new.
    pub fn batch(&mut self, batch: &Batch) -> u32 {
        if let Some(n) = self.batches.iter().position(|b| b.particle_rule == batch.particle_rule) {
            return n as u32;
        }
        self.batches.push(batch.clone());
        (self.batches.len() - 1) as u32
    }

    pub fn clear(&mut self) {
        self.points.clear();
        self.batches.clear();
    }
}

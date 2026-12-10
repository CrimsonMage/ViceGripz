//! A particle rule's behaviours (`ptxu_*`) as the CPU update runs them
//! (the evaluator's feed 61, read from the title's executable, which
//! gives each one's functions): each is given every new particle at its
//! birth ([`Behaviour::init`]) and every live one each frame
//! ([`Behaviour::update`]), in the rule's list order, behaviour by
//! behaviour. Each reads its keyframe properties and the fields after
//! them (the reader's `tail`: byte t of it is byte 0x40·n + t of the
//! behaviour, n its properties), named here with their offsets.
//!
//! The formulas are `rules.rs`'s; what is not read is marked there or
//! here (inferred).

use vg_content::effects::{self, BehaviourKind, KeyframeProperty, ParticleRule};

use super::particle::{Context, Particle};
use super::random::{self, lerp};
use super::rules::{self, FrameLoop};

/// A keyframe property with its invert byte: its value at a time, and a
/// particle's pick for it (salted by its seed, its name hash).
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub property: KeyframeProperty,
    pub inverted: bool,
}

impl Curve {
    fn of(behaviour: &effects::Behaviour, index: usize) -> Curve {
        let property = behaviour.keyframes.get(index).cloned().unwrap_or(KeyframeProperty { hash: 0, entries: Vec::new() });
        Curve { property, inverted: behaviour.inverted.get(index).copied().unwrap_or(false) }
    }

    /// The property of name hash `hash`, wherever it lies.
    fn named(behaviour: &effects::Behaviour, hash: u32) -> Curve {
        let index = behaviour.keyframes.iter().position(|k| k.hash == hash).unwrap_or(usize::MAX);
        Curve::of(behaviour, index)
    }

    pub fn at(&self, time: f32) -> [f32; 4] {
        self.property.evaluate(time)
    }

    pub fn is_empty(&self) -> bool {
        self.property.is_empty()
    }

    /// The particle seeded `seed`'s pick for it.
    pub fn pick(&self, seed: u32) -> f32 {
        random::pick(seed, self.property.hash, self.inverted)
    }
}

/// The behaviour's field at tail byte `at`.
fn tail_u8(b: &effects::Behaviour, at: usize) -> u8 {
    b.tail.get(at).copied().unwrap_or(0)
}

fn tail_u32(b: &effects::Behaviour, at: usize) -> u32 {
    b.tail.get(at..at + 4).map_or(0, |w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
}

fn tail_f32(b: &effects::Behaviour, at: usize) -> f32 {
    f32::from_bits(tail_u32(b, at))
}

fn xyz(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1], v[2]]
}

/// `ptxu_Velocity`: turns the starting velocity, turns it on at a rate,
/// holds it to a top speed and moves the particle (feed 61, Q2, read).
#[derive(Debug, Clone, PartialEq)]
pub struct Velocity {
    /// x..y the starting turn (degrees), z..w the rate (degrees a second).
    angle: Curve,
    /// beh+0x48, +0x4c: the starting turn's space and axis; +0x50, +0x54
    /// the rate's; +0x5c the top speed (-1 none).
    angle_space: u32,
    angle_axis: u32,
    rate_space: u32,
    rate_axis: u32,
    max_speed: f32,
}

impl Velocity {
    fn of(b: &effects::Behaviour) -> Velocity {
        Velocity { angle: Curve::of(b, 0), angle_space: tail_u32(b, 0x08), angle_axis: tail_u32(b, 0x0c), rate_space: tail_u32(b, 0x10), rate_axis: tail_u32(b, 0x14), max_speed: tail_f32(b, 0x1c) }
    }

    fn turn(ctx: &Context, v: [f32; 3], space: u32, axis: u32, degrees: f32) -> [f32; 3] {
        if degrees == 0.0 {
            return v;
        }
        ctx.world_from(rules::turned_about(ctx.space_from_world(v, space), axis, degrees.to_radians()), space)
    }

    /// The starting turn, then one update (over the particle's head start
    /// in the frame of its birth: inferred).
    fn init(&self, p: &mut Particle, ctx: &Context, head_start: f32) {
        let degrees = rules::range_value(self.angle.at(p.birth_time), self.angle.pick(p.seed));
        p.velocity = Velocity::turn(ctx, p.velocity, self.angle_space, self.angle_axis, degrees);
        self.update(p, ctx, head_start);
    }

    fn update(&self, p: &mut Particle, ctx: &Context, dt: f32) {
        let step = dt * p.time_scale;
        let rate = rules::second_range_value(self.angle.at(p.life_ratio), self.angle.pick(p.seed));
        p.velocity = Velocity::turn(ctx, p.velocity, self.rate_space, self.rate_axis, rate * step);
        p.velocity = rules::held_to(p.velocity, self.max_speed);
        p.position = rules::add(p.position, rules::scale(p.velocity, step));
    }
}

/// `ptxu_Acceleration` (feed 61, Q2, read).
#[derive(Debug, Clone, PartialEq)]
pub struct Acceleration {
    min: Curve,
    max: Curve,
    /// beh+0x88 its space; +0x8c times the effect's zoom; +0x8d adds
    /// gravity.
    space: u32,
    effect_zoom: bool,
    gravity: bool,
}

impl Acceleration {
    fn of(b: &effects::Behaviour) -> Acceleration {
        Acceleration { min: Curve::of(b, 0), max: Curve::of(b, 1), space: tail_u32(b, 0x08), effect_zoom: tail_u8(b, 0x0c) != 0, gravity: tail_u8(b, 0x0d) != 0 }
    }

    fn update(&self, p: &mut Particle, ctx: &Context, dt: f32) {
        let t = p.life_ratio;
        let picked = xyz(rules::pair_value(self.min.at(t), self.max.at(t), self.min.pick(p.seed)));
        let zoom = ctx.emitter_zoom * if self.effect_zoom { ctx.effect_zoom } else { 1.0 };
        let mut a = ctx.world_from(std::array::from_fn(|k| picked[k] * p.scalars.acceleration[k] * zoom), self.space);
        if self.gravity {
            // The title sets z from its gravity here; taken as added.
            // (inferred)
            a[2] -= rules::GRAVITY;
        }
        p.velocity = rules::accelerate(p.velocity, a, dt * p.time_scale);
    }
}

/// `ptxu_Dampening` (feed 61, Q2, read).
#[derive(Debug, Clone, PartialEq)]
pub struct Dampening {
    min: Curve,
    max: Curve,
    /// beh+0x88: its space (the rates laid along that space's axes).
    space: u32,
}

impl Dampening {
    fn of(b: &effects::Behaviour) -> Dampening {
        Dampening { min: Curve::of(b, 0), max: Curve::of(b, 1), space: tail_u32(b, 0x08) }
    }

    fn update(&self, p: &mut Particle, ctx: &Context, dt: f32) {
        let t = p.life_ratio;
        let picked = xyz(rules::pair_value(self.min.at(t), self.max.at(t), self.min.pick(p.seed)));
        let k: [f32; 3] = std::array::from_fn(|axis| picked[axis] * p.scalars.dampening[axis]);
        let k = if matches!(self.space, 1 | 2) {
            // |kx row0| + |ky row1| + |kz row2| (read).
            let rows = ctx.transform.axes;
            std::array::from_fn(|c| (0..3).map(|r| (k[r] * rows[r][c]).abs()).sum())
        } else {
            k
        };
        // The air's factor (+0x8c asks the game for one, not read) is 1.
        p.velocity = rules::dampen(p.velocity, k, dt * p.time_scale);
    }
}

/// `ptxu_Size` (feed 61, Q4, read).
#[derive(Debug, Clone, PartialEq)]
pub struct Size {
    min: Curve,
    max: Curve,
    tblr: Curve,
    tblr_velocity: Curve,
    /// beh+0x108 the curves' time (0 life, 1 effect, 2 emitter, 3 birth);
    /// +0x10c one pick for every lane; +0x10d the speed stretch left to
    /// the draw.
    key_time: u32,
    proportional: bool,
    stretch_in_draw: bool,
}

impl Size {
    fn of(b: &effects::Behaviour) -> Size {
        use effects::properties as p;
        Size {
            min: Curve::named(b, p::SIZE_MIN),
            max: Curve::named(b, p::SIZE_MAX),
            tblr: Curve::named(b, hash("ptxu_Size:m_tblrScalarKFP")),
            tblr_velocity: Curve::named(b, hash("ptxu_Size:m_tblrVelScalarKFP")),
            key_time: tail_u32(b, 0x08),
            proportional: tail_u8(b, 0x0c) != 0,
            stretch_in_draw: tail_u8(b, 0x0d) != 0,
        }
    }

    fn update(&self, p: &mut Particle, ctx: &Context) {
        let time = key_time(self.key_time, p, ctx);
        let r = if self.proportional { [self.min.pick(p.seed); 4] } else { random::lanes(p.seed, self.min.property.hash, self.min.inverted) };
        let zoom = ctx.emitter_zoom * ctx.effect_zoom;
        let mut whd = rules::pair_value_by_lane(self.min.at(time), self.max.at(time), r);
        for (k, v) in whd.iter_mut().take(3).enumerate() {
            *v *= p.scalars.size[k] * zoom;
        }
        let tblr = if self.tblr.is_empty() { [1.0; 4] } else { self.tblr.at(time) };
        let extents = rules::extents(whd, tblr);
        let speed = rules::length(p.velocity);
        let velocity_scalar = self.tblr_velocity.at(time);
        if self.stretch_in_draw {
            // The draw's use of it is not read: taken as a stretch along
            // the velocity by the top's scalar. (inferred)
            p.extents = extents;
            p.stretch = speed * zoom * velocity_scalar[0];
        } else {
            p.extents = rules::stretched(extents, speed, zoom, velocity_scalar);
            p.stretch = 0.0;
        }
    }
}

/// The time a behaviour keyed by `key` reads its curves at (0 the
/// particle's life, 1 the effect's time, 2 the emitter's, 3 the
/// particle's birth) (feed 61, Q4, read).
fn key_time(key: u32, p: &Particle, ctx: &Context) -> f32 {
    match key {
        1 => ctx.effect_time,
        2 => ctx.emitter_time,
        3 => p.birth_time,
        _ => p.life_ratio,
    }
}

/// `ptxu_Colour` (feed 61, Q5, read).
#[derive(Debug, Clone, PartialEq)]
pub struct Colour {
    emissive: Curve,
    /// Up to five RGBA curves.
    curves: Vec<Curve>,
    /// beh+0x188 the thresholds between the curves; +0x19c how many are
    /// used; +0x1d4 the blend between two rounded.
    thresholds: [f32; 5],
    count: usize,
    round: bool,
}

impl Colour {
    fn of(b: &effects::Behaviour) -> Colour {
        Colour {
            emissive: Curve::of(b, 0),
            curves: (1..b.keyframes.len().min(6)).map(|k| Curve::of(b, k)).collect(),
            thresholds: std::array::from_fn(|k| tail_f32(b, 0x08 + 4 * k)),
            count: tail_u32(b, 0x1c) as usize,
            round: tail_u8(b, 0x54) != 0,
        }
    }

    fn update(&self, p: &mut Particle, ctx: &Context) {
        let t = p.life_ratio;
        let base = match self.curves.as_slice() {
            [] => [1.0; 4],
            [only, ..] if self.count < 2 || self.curves.len() < 2 => only.at(t),
            [first, ..] => {
                let (band, f) = rules::colour_band(self.thresholds, self.count.min(self.curves.len()), first.pick(p.seed), self.round);
                rules::pair_value(self.curves[band].at(t), self.curves[band + 1].at(t), f)
            }
        };
        p.colour = std::array::from_fn(|k| base[k] * ctx.tint[k]);
        // Without an intensity curve the sprite is not dimmed. (inferred)
        p.emissive = if self.emissive.is_empty() { 1.0 } else { rules::range_value(self.emissive.at(t), self.emissive.pick(p.seed)) };
    }
}

/// `ptxu_Rotation` (feed 61, Q6, read).
#[derive(Debug, Clone, PartialEq)]
pub struct Rotation {
    initial_min: Curve,
    initial_max: Curve,
    rate_min: Curve,
    rate_max: Curve,
    /// beh+0x110 a speed it fades in under; +0x114 the rate accumulates
    /// (else the curve is the angle itself).
    threshold: f32,
    accumulate: bool,
}

impl Rotation {
    fn of(b: &effects::Behaviour) -> Rotation {
        Rotation { initial_min: Curve::of(b, 0), initial_max: Curve::of(b, 1), rate_min: Curve::of(b, 2), rate_max: Curve::of(b, 3), threshold: tail_f32(b, 0x10), accumulate: tail_u8(b, 0x14) != 0 }
    }

    fn init(&self, p: &mut Particle) {
        let tb = p.birth_time;
        let degrees = lerp(self.initial_min.at(tb)[0], self.initial_max.at(tb)[0], self.initial_min.pick(p.seed));
        p.initial_angle = rules::wrapped(degrees.to_radians());
        p.angle = 0.0;
    }

    fn update(&self, p: &mut Particle, dt: f32) {
        let t = p.life_ratio;
        let rate = lerp(self.rate_min.at(t)[0], self.rate_max.at(t)[0], self.rate_min.pick(p.seed)).to_radians();
        p.angle = if self.accumulate {
            let fade = rules::speed_fade(rules::length(p.velocity), self.threshold);
            rules::wrapped(p.angle + rate * dt * p.time_scale * fade)
        } else {
            rate
        };
    }
}

/// How the flipbook runs (beh+0x74, feed 61, Q3, read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameMode {
    /// 0: at the rate curve's frames a second.
    Rate,
    /// 1: the curve gives the frame.
    Direct,
    /// 2: from the start frame to the last once over the life.
    OverLife,
}

/// `ptxu_AnimateTexture` (feed 61, Q3, read).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimateTexture {
    rate: Curve,
    /// beh+0x4c the last frame; +0x50 the loop; +0x54 a random start;
    /// +0x55 frames A and B blended; +0x56 held on the last frame; +0x70
    /// a speed the rate fades in under; +0x74 the mode.
    last: u32,
    frame_loop: FrameLoop,
    random_start: bool,
    blend: bool,
    hold: bool,
    threshold: f32,
    mode: FrameMode,
}

/// How many frames a particle may pass in one step at most.
const FRAMES_PER_STEP: u32 = 64;

impl AnimateTexture {
    fn of(b: &effects::Behaviour) -> AnimateTexture {
        let mode = match tail_u32(b, 0x34) {
            1 => FrameMode::Direct,
            2 => FrameMode::OverLife,
            _ => FrameMode::Rate,
        };
        AnimateTexture {
            rate: Curve::of(b, 0),
            last: tail_u32(b, 0x0c),
            frame_loop: FrameLoop::of(tail_u32(b, 0x10)),
            random_start: tail_u8(b, 0x14) != 0,
            blend: tail_u8(b, 0x15) != 0,
            hold: tail_u8(b, 0x16) != 0,
            threshold: tail_f32(b, 0x30),
            mode,
        }
    }

    /// A pick for the frames chosen at random (the title mixes a frame
    /// counter in: not repeatable; the particle's seed here). (inferred)
    fn frame_pick(seed: u32) -> f32 {
        random::bias(seed, 0x7a7b_7c00)
    }

    /// The flipbook from the start frame the spawn gave (A and B both,
    /// feed 65, S3 g), at random again in the rule's range where the
    /// behaviour asks.
    fn init(&self, p: &mut Particle, ctx: &Context) {
        if self.random_start {
            p.start_frame = rules::range_frame(ctx.frame_range, AnimateTexture::frame_pick(p.seed));
        }
        p.start_frame = p.start_frame.min(self.last);
        (p.frame_a, p.frame_b, p.frame_phase, p.frames_stopped) = (p.start_frame, p.start_frame, 0.0, false);
    }

    fn update(&self, p: &mut Particle, ctx: &Context, dt: f32) {
        let t = p.life_ratio;
        let rate = rules::range_value(self.rate.at(t), self.rate.pick(p.seed));
        match self.mode {
            FrameMode::Direct => {
                let place = rate.max(0.0);
                p.frame_a = place.floor() as u32 % (self.last + 1);
                p.frame_b = if self.blend { (p.frame_a + 1).min(self.last) } else { p.frame_a };
                p.frame_phase = place.fract();
                return;
            }
            FrameMode::Rate => p.frame_phase += rate * dt * p.time_scale * rules::speed_fade(rules::length(p.velocity), self.threshold),
            FrameMode::OverLife => p.frame_phase += self.last.saturating_sub(p.start_frame) as f32 * p.inverse_life * dt,
        }
        let mut passed = 0;
        while p.frame_phase >= 1.0 && passed < FRAMES_PER_STEP {
            p.frame_phase -= 1.0;
            passed += 1;
            self.advance(p, ctx);
        }
    }

    /// A becomes B, B the frame after (feed 61, Q3, read).
    fn advance(&self, p: &mut Particle, ctx: &Context) {
        if p.frames_stopped || (self.hold && p.frame_b == self.last) {
            p.frame_a = p.frame_b;
            p.frames_stopped = true;
            return;
        }
        p.frame_a = p.frame_b;
        match rules::next_frame(p.frame_b, self.last, self.frame_loop, p.start_frame, ctx.frame_range, AnimateTexture::frame_pick(p.seed ^ p.frame_b)) {
            Some(next) => p.frame_b = next,
            None => p.frames_stopped = true,
        }
    }

    /// Frames A and B and the blend the draw shows: A alone without the
    /// blend byte (feed 61, Q3, read).
    pub fn drawn(&self, p: &Particle) -> (u32, u32, f32) {
        if self.blend && !p.frames_stopped { (p.frame_a, p.frame_b, p.frame_phase.clamp(0.0, 1.0)) } else { (p.frame_a, p.frame_a, 0.0) }
    }
}

/// `ptxu_Wind` (feed 61, Q8, read).
#[derive(Debug, Clone, PartialEq)]
pub struct Wind {
    influence: Curve,
    /// beh+0x48, +0x4c: camera distances it acts within (full, then from
    /// a cached sample; both taken as full here).
    distances: [f32; 2],
}

impl Wind {
    fn of(b: &effects::Behaviour) -> Wind {
        Wind { influence: Curve::of(b, 0), distances: [tail_f32(b, 0x08), tail_f32(b, 0x0c)] }
    }

    fn update(&self, p: &mut Particle, ctx: &Context, dt: f32) {
        let reach = self.distances[0].max(self.distances[1]);
        if reach > 0.0 && ctx.camera_distance > reach {
            return;
        }
        let influence = rules::range_value(self.influence.at(p.life_ratio), self.influence.pick(p.seed));
        p.velocity = rules::wind_drag(p.velocity, ctx.wind.at(p.position), influence, dt);
    }
}

/// `ptxu_Noise`, with a stand-in for the title's table (feed 61, Q7: the
/// fields read, the table's contents not known).
#[derive(Debug, Clone, PartialEq)]
pub struct Noise {
    strength: Curve,
    /// beh+0x48 its space; +0x50..+0x58 the cell size (metres); +0x5c the
    /// top speed; +0x60 the speed kept.
    space: u32,
    cell: [f32; 3],
    max_speed: f32,
    keep_speed: bool,
}

impl Noise {
    fn of(b: &effects::Behaviour) -> Noise {
        Noise {
            strength: Curve::of(b, 0),
            space: tail_u32(b, 0x08),
            cell: std::array::from_fn(|k| tail_f32(b, 0x10 + 4 * k)),
            max_speed: tail_f32(b, 0x1c),
            keep_speed: tail_u8(b, 0x20) != 0,
        }
    }

    fn update(&self, p: &mut Particle, ctx: &Context, dt: f32) {
        let cell_position: [f32; 3] = std::array::from_fn(|k| if self.cell[k] > 0.0 { p.position[k] / self.cell[k] } else { 0.0 });
        let phases = std::array::from_fn(|k| random::bias(p.seed, self.strength.property.hash.wrapping_add(k as u32)));
        let push = ctx.world_from(rules::noise_stand_in(self.strength.at(p.life_ratio), cell_position, p.age, phases), self.space);
        let speed = rules::length(p.velocity);
        p.velocity = rules::accelerate(p.velocity, push, dt * p.time_scale);
        if self.keep_speed {
            p.velocity = rules::scale(rules::normalised(p.velocity), speed);
        }
        p.velocity = rules::held_to(p.velocity, if self.max_speed > 0.0 { self.max_speed } else { -1.0 });
    }
}

/// `ptxu_Attractor` (feed 61, Q7, read).
#[derive(Debug, Clone, PartialEq)]
pub struct Attractor {
    strength: Curve,
}

impl Attractor {
    fn update(&self, p: &mut Particle, ctx: &Context, dt: f32) {
        let Some(shape) = ctx.attractor else {
            return;
        };
        let (pull, distance) = rules::attractor_pull(p.position, rules::normalised(p.velocity), shape.segment, shape.swirl);
        let strength = rules::range_value(self.strength.at(p.life_ratio), self.strength.pick(p.seed));
        let falloff = rules::attractor_falloff(distance, shape.r0, shape.reach);
        p.velocity = rules::accelerate(p.velocity, rules::scale(pull, strength * falloff), dt * p.time_scale);
    }
}

/// One behaviour the CPU update runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Behaviour {
    Velocity(Velocity),
    Acceleration(Acceleration),
    Dampening(Dampening),
    Size(Size),
    Colour(Colour),
    Rotation(Rotation),
    AnimateTexture(AnimateTexture),
    Wind(Wind),
    Noise(Noise),
    Attractor(Attractor),
}

impl Behaviour {
    /// The behaviour `b` runs as, where it is one the update runs (the
    /// age and draw behaviours have no properties; the age is run by the
    /// emitter, first, as the data always lists it).
    fn of(b: &effects::Behaviour) -> Option<Behaviour> {
        Some(match b.kind {
            BehaviourKind::Velocity => Behaviour::Velocity(Velocity::of(b)),
            BehaviourKind::Acceleration => Behaviour::Acceleration(Acceleration::of(b)),
            BehaviourKind::Dampening => Behaviour::Dampening(Dampening::of(b)),
            BehaviourKind::Size => Behaviour::Size(Size::of(b)),
            BehaviourKind::Colour => Behaviour::Colour(Colour::of(b)),
            BehaviourKind::Rotation => Behaviour::Rotation(Rotation::of(b)),
            BehaviourKind::AnimateTexture => Behaviour::AnimateTexture(AnimateTexture::of(b)),
            BehaviourKind::Wind => Behaviour::Wind(Wind::of(b)),
            BehaviourKind::Noise => Behaviour::Noise(Noise::of(b)),
            BehaviourKind::Attractor => Behaviour::Attractor(Attractor { strength: Curve::of(b, 0) }),
            _ => return None,
        })
    }

    /// At the particle's birth, `head_start` seconds before the frame's
    /// end (feed 61, §3: every behaviour's InitPoint in list order; which
    /// update a birth runs is read for the velocity only, the size's and
    /// colour's taken so a new particle has them at once: inferred).
    pub fn init(&self, p: &mut Particle, ctx: &Context, head_start: f32) {
        match self {
            Behaviour::Velocity(b) => b.init(p, ctx, head_start),
            Behaviour::Rotation(b) => b.init(p),
            Behaviour::AnimateTexture(b) => b.init(p, ctx),
            Behaviour::Size(b) => b.update(p, ctx),
            Behaviour::Colour(b) => b.update(p, ctx),
            _ => {}
        }
    }

    /// One frame of `dt` seconds.
    pub fn update(&self, p: &mut Particle, ctx: &Context, dt: f32) {
        match self {
            Behaviour::Velocity(b) => b.update(p, ctx, dt),
            Behaviour::Acceleration(b) => b.update(p, ctx, dt),
            Behaviour::Dampening(b) => b.update(p, ctx, dt),
            Behaviour::Size(b) => b.update(p, ctx),
            Behaviour::Colour(b) => b.update(p, ctx),
            Behaviour::Rotation(b) => b.update(p, dt),
            Behaviour::AnimateTexture(b) => b.update(p, ctx, dt),
            Behaviour::Wind(b) => b.update(p, ctx, dt),
            Behaviour::Noise(b) => b.update(p, ctx, dt),
            Behaviour::Attractor(b) => b.update(p, ctx, dt),
        }
    }
}

/// The behaviours of `rule` the update runs, in its list order, and its
/// flipbook behaviour (the draw reads its frames).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Behaviours {
    pub list: Vec<Behaviour>,
}

impl Behaviours {
    pub fn of(rule: &ParticleRule) -> Behaviours {
        Behaviours { list: rule.behaviours.iter().filter_map(Behaviour::of).collect() }
    }

    /// The flipbook behaviour, where there is one.
    pub fn animate(&self) -> Option<&AnimateTexture> {
        self.list.iter().find_map(|b| match b {
            Behaviour::AnimateTexture(a) => Some(a),
            _ => None,
        })
    }
}

/// The hash of a property's name (lower case).
fn hash(name: &str) -> u32 {
    vg_content::schema::hash_lower(name)
}

#[cfg(test)]
mod tests {
    use vg_content::effects::Keyframe;

    use super::super::Transform;
    use super::super::particle::Scalars;
    use super::*;

    /// No wind.
    static CALM: std::sync::LazyLock<crate::wind_table::WindTable> = std::sync::LazyLock::new(crate::wind_table::WindTable::default);

    fn constant(hash: u32, value: [f32; 4]) -> KeyframeProperty {
        KeyframeProperty { hash, entries: vec![Keyframe { time: 0.0, inverse_step: 0.0, raw: [0; 2], value }] }
    }

    fn behaviour(kind: BehaviourKind, keyframes: Vec<KeyframeProperty>, fields: &[(usize, u32)]) -> effects::Behaviour {
        let mut tail = vec![0; 0x60];
        for &(at, value) in fields {
            tail[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        effects::Behaviour { kind, inverted: vec![false; keyframes.len()], keyframes, tail }
    }

    fn particle() -> Particle {
        Particle {
            seed: 9,
            life_ratio: 0.0,
            inverse_life: 0.5,
            birth_time: 0.0,
            time_scale: 1.0,
            age: 0.0,
            position: [0.0; 3],
            velocity: [0.0; 3],
            initial_angle: 0.0,
            angle: 0.0,
            frame_a: 0,
            frame_b: 0,
            start_frame: 0,
            frame_phase: 0.0,
            frames_stopped: false,
            colour: [1.0; 4],
            emissive: 1.0,
            extents: [0.0; 4],
            stretch: 0.0,
            scalars: Scalars { size: [1.0; 3], acceleration: [1.0; 3], dampening: [1.0; 3] },
        }
    }

    fn context(transform: &Transform) -> Context<'_> {
        Context { transform, effect_time: 0.0, emitter_time: 0.0, emitter_zoom: 1.0, effect_zoom: 1.0, wind: &CALM, camera_distance: 0.0, tint: [1.0; 4], frame_range: [1, 1], attractor: None }
    }

    #[test]
    fn a_flipbook_runs_at_its_frames_a_second_and_loops_to_its_start() {
        let rate = constant(effects::properties::ANIMATION_RATE, [10.0, 10.0, 0.0, 0.0]);
        let b = Behaviour::of(&behaviour(BehaviourKind::AnimateTexture, vec![rate], &[(0x0c, 3), (0x10, 0), (0x34, 0)])).unwrap();
        let transform = Transform::at([0.0; 3]);
        let ctx = context(&transform);
        let mut p = particle();
        p.start_frame = 1;
        b.init(&mut p, &ctx, 0.0);
        assert_eq!((p.frame_a, p.frame_b), (1, 1), "A and B both the start frame");
        b.update(&mut p, &ctx, 0.25);
        // 2.5 frames on: B 2, then 3.
        assert_eq!((p.frame_a, p.frame_b), (2, 3));
        b.update(&mut p, &ctx, 0.2);
        // 2 more: A 3 with B back at the start (1), then A 1.
        assert_eq!((p.frame_a, p.frame_b), (1, 2));
        let Behaviour::AnimateTexture(animate) = &b else { unreachable!() };
        assert_eq!(animate.drawn(&p), (1, 1, 0.0), "no blend without its byte");
    }

    #[test]
    fn a_flipbook_over_the_life_reaches_its_last_frame_at_death() {
        let b = Behaviour::of(&behaviour(BehaviourKind::AnimateTexture, vec![constant(0, [1.0; 4])], &[(0x0c, 9), (0x34, 2)])).unwrap();
        let transform = Transform::at([0.0; 3]);
        let ctx = context(&transform);
        let mut p = particle();
        p.start_frame = 1;
        b.init(&mut p, &ctx, 0.0);
        // Life 2 s: 8 steps (from 1 to 9) over it, the first to B.
        for _ in 0..20 {
            b.update(&mut p, &ctx, 0.0999);
        }
        assert_eq!((p.frame_a, p.frame_b), (7, 8));
    }

    #[test]
    fn colours_blend_by_the_particles_pick_and_take_the_tint() {
        let curves = vec![constant(0, [2.0, 2.0, 0.0, 0.0]), constant(1, [0.0; 4]), constant(2, [1.0; 4])];
        let b = Behaviour::of(&behaviour(BehaviourKind::Colour, curves, &[(0x0c, 1.0f32.to_bits()), (0x1c, 2)])).unwrap();
        let transform = Transform::at([0.0; 3]);
        let mut ctx = context(&transform);
        ctx.tint = [0.5; 4];
        let mut p = particle();
        b.update(&mut p, &ctx, 0.0);
        let r = random::bias(p.seed, 1);
        assert!((p.colour[0] - 0.5 * r).abs() < 1e-5, "{:?} by {r}", p.colour);
        assert_eq!(p.emissive, 2.0);
    }

    #[test]
    fn a_rotation_accumulates_or_sets_the_angle() {
        let curves = |rate: f32| vec![constant(0, [0.0; 4]), constant(1, [0.0; 4]), constant(2, [rate; 4]), constant(3, [rate; 4])];
        let transform = Transform::at([0.0; 3]);
        let ctx = context(&transform);
        let accumulating = Behaviour::of(&behaviour(BehaviourKind::Rotation, curves(90.0), &[(0x14, 1)])).unwrap();
        let mut p = particle();
        accumulating.update(&mut p, &ctx, 0.5);
        accumulating.update(&mut p, &ctx, 0.5);
        assert!((p.angle - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        let absolute = Behaviour::of(&behaviour(BehaviourKind::Rotation, curves(45.0), &[])).unwrap();
        absolute.update(&mut p, &ctx, 0.5);
        assert!((p.angle - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
    }
}

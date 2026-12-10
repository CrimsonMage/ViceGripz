//! The rules of the CPU particle simulation, each one small named
//! function, so a correction is a change of one line. Most are read from
//! the title's executable (the evaluator's feed 61, which gives the
//! address of each); those marked (inferred) are our reading of the data
//! or of code only partly read. The curves themselves
//! (`KeyframeProperty::evaluate`, linear and clamped) are read.
//!
//! Units: metres, seconds, degrees in the data (radians once turned).

use std::f32::consts::{PI, TAU};

use vg_content::effects::{DomainShape, ParticleRule, properties};

use super::point::{BlendMode, Lighting};

/// The emitter rule's size, acceleration and dampening scalars are
/// percent (feed 61, Q1: × 0.01 in the size, acceleration and dampening
/// updates, read). The effect's zoom is taken as percent too (its values
/// are 95 to 100). (inferred for the zoom)
pub fn percent(value: f32) -> f32 {
    value * 0.01
}

/// A min/max pair of curves already evaluated at the same time, blended
/// by one pick `r` for every lane (feed 61, §1, read).
pub fn pair_value(min: [f32; 4], max: [f32; 4], r: f32) -> [f32; 4] {
    std::array::from_fn(|k| min[k] + (max[k] - min[k]) * r)
}

/// As [`pair_value`] with a pick per lane (the size where it is not
/// proportional, feed 61, Q4).
pub fn pair_value_by_lane(min: [f32; 4], max: [f32; 4], r: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|k| min[k] + (max[k] - min[k]) * r[k])
}

/// A single curve holding a range: x to y by `r` (feed 61, §1, read; the
/// velocity's angle, the flipbook's rate, the attractor's strength, the
/// wind's influence, the emissive intensity).
pub fn range_value(value: [f32; 4], r: f32) -> f32 {
    value[0] + (value[1] - value[0]) * r
}

/// The second range a curve holds: z to w by `r` (feed 61, §1, read: the
/// velocity behaviour's rate).
pub fn second_range_value(value: [f32; 4], r: f32) -> f32 {
    value[2] + (value[3] - value[2]) * r
}

/// Particles to spawn this frame and the fraction carried to the next:
/// n = floor(amount + carry) (feed 61, Q1, read).
pub fn spawn_count(amount: f32, carry: f32) -> (u32, f32) {
    let total = amount.max(0.0) + carry;
    let whole = total.floor();
    (whole as u32, total - whole)
}

/// The amount spawned over `dt` seconds at `rate` a second, at the
/// event's playback rate `playback`. The rate a second times the step is
/// read (the title's spawn amount, 0x140673090); the time scale it also
/// multiplies by (the emitter's, 0x1455a5cb0) is taken as the event's
/// playback rate (inferred), and the share of a frame an emitter starts
/// or ends within and the spawn over distance are left out.
pub fn spawn_amount(rate: f32, dt: f32, playback: f32) -> f32 {
    rate * dt * playback
}

/// The amount a one-shot emitter spawns: its spawn rate's pick itself, a
/// count, not a rate (read: 0x140673090 takes the pick, times the
/// emitter's scale, without the step or the time scale where the rule's
/// one-shot byte is set).
pub fn burst_amount(rate: f32) -> f32 {
    rate.max(0.0)
}

/// Whether an emitter rule is one-shot by its byte +0x2f0: at 1 it
/// spawns only in the frame it starts (the emitter's prep, 0x144adae20,
/// spawns it only when its start flags are set, not by its event's
/// time), its whole count at once (0x140673090), keeping no fraction
/// over (0x144f659f0) and with every particle born at the frame's start
/// (0x140c6bd10). Read in the title's executable; that the start flags
/// mean the emitter's first frame in a loop of its effect is inferred
/// (they are cleared after each spawn, 0x144ad98d6).
pub fn is_one_shot(byte: u8) -> bool {
    byte == 1
}

/// A new particle's corners' reach where no size behaviour sets it: one
/// metre each side (the point initialiser 0x144ad9dd0 writes its extents
/// and colour, +0x58 and +0x60, as eight halves of 1.0: read).
pub const UNSIZED_EXTENTS: [f32; 4] = [1.0; 4];

/// What a domain's spawn amount is scaled by where its byte +0x1a9 asks
/// (1 its surface, 2 its volume; other values 1), from its half extents
/// or radii (feed 61, Q1, read; the cylinder's volume with its inner
/// tube removed inferred).
pub fn domain_measure(shape: DomainShape, mode: u8, outer: [f32; 3], inner: [f32; 3]) -> f32 {
    let [x, y, z] = outer;
    let [xi, yi, zi] = inner;
    match (shape, mode) {
        (DomainShape::Box, 1) => 8.0 * (y * (x + z) + x * z),
        (DomainShape::Box, 2) => 8.0 * (x * y * z - xi * yi * zi),
        (DomainShape::Sphere, 1) => 4.0 * PI * x * x,
        (DomainShape::Sphere, 2) => 4.0 / 3.0 * PI * (x.powi(3) - xi.powi(3)),
        (DomainShape::Cylinder, 1) => PI * (x + z) * 2.0 * y + 2.0 * PI * x * z,
        (DomainShape::Cylinder, 2) => PI * 2.0 * y * (x * z - xi * zi),
        _ => 1.0,
    }
}

/// Where in the frame (0 its start, 1 its end) new particle `k` of an
/// amount `amount` is born, after a carry of `carry`: ((1 - carry) + k)
/// / amount, so a frame's births are spread evenly (feed 65, S4, read;
/// the spawn block's fields' meanings inferred).
pub fn birth_fraction(carry: f32, k: u32, amount: f32) -> f32 {
    if amount <= 0.0 {
        return 1.0;
    }
    (((1.0 - carry) + k as f32) / amount).clamp(0.0, 1.0)
}

/// A particle's life (seconds): its emitter's pick at its time, over the
/// emitter's playback rate, at least 0.01 (feed 65, S3 b, read).
pub fn effective_life(life: f32, playback: f32) -> f32 {
    let life = if playback > 0.0 { life / playback } else { life };
    life.max(0.01)
}

/// A curve's spread about x by y: x + y (2u - 1) (feed 65, S3 d: the
/// normal speed, read).
pub fn spread(value: [f32; 4], u: f32) -> f32 {
    value[0] + value[1] * (2.0 * u - 1.0)
}

/// A curve's range x to y spread both ways: x + (y - x)(2u - 1) (feed
/// 65, S3 d: the offset along the normal, read).
pub fn spread_between(value: [f32; 4], u: f32) -> f32 {
    value[0] + (value[1] - value[0]) * (2.0 * u - 1.0)
}

/// A new particle's velocity: (target - creation) × speed plus the
/// normal × its speed; the gap not normalised, so the distance to the
/// target scales the speed (feed 65, S3 f, read).
pub fn initial_velocity(creation: [f32; 3], target: [f32; 3], speed: f32, normal: [f32; 3], normal_speed: f32) -> [f32; 3] {
    add(scale(sub(target, creation), speed), scale(normal, normal_speed))
}

/// The corners' reach (left, right, bottom, top) of a sprite of width
/// `whd[0]` and height `whd[1]`: (top, bottom, left, right) = (h, h, w,
/// w) × 0.5 × the behaviour's tblr scalar (feed 61, Q4, read).
pub fn extents(whd: [f32; 4], tblr: [f32; 4]) -> [f32; 4] {
    let [half_width, half_height] = [whd[0] * 0.5, whd[1] * 0.5];
    let [top, bottom, left, right] = tblr;
    [half_width * left, half_width * right, half_height * bottom, half_height * top]
}

/// The extents stretched by the speed: each side plus speed × zoom × the
/// behaviour's tblr velocity scalar for that side (top, bottom, left,
/// right) (feed 61, Q4, read).
pub fn stretched(extents: [f32; 4], speed: f32, zoom: f32, tblr_velocity: [f32; 4]) -> [f32; 4] {
    let [top, bottom, left, right] = tblr_velocity.map(|v| speed * zoom * v);
    [extents[0] + left, extents[1] + right, extents[2] + bottom, extents[3] + top]
}

/// Gravity (metres a second squared) for an acceleration behaviour whose
/// gravity byte is set: the title asks its game interface, whose value
/// was not read. (inferred)
pub const GRAVITY: f32 = 9.8;

/// The velocity after `dt` seconds (already times the point's time
/// scale) of acceleration `a`: v += a dt (feed 61, Q2, read).
pub fn accelerate(velocity: [f32; 3], a: [f32; 3], dt: f32) -> [f32; 3] {
    std::array::from_fn(|k| velocity[k] + a[k] * dt)
}

/// The velocity after `dt` seconds of dampening `k` per axis:
/// v *= max(1 - dt k, 0) per axis, not exponential (feed 61, Q2, read).
pub fn dampen(velocity: [f32; 3], k: [f32; 3], dt: f32) -> [f32; 3] {
    std::array::from_fn(|axis| velocity[axis] * (1.0 - dt * k[axis]).max(0.0))
}

/// The velocity after `dt` seconds of the wind's drag: d = wind - v;
/// v += d |d| influence dt, quadratic in the gap, per component never
/// past the wind (feed 61, Q8, read; the vector form inferred from the
/// lane code).
pub fn wind_drag(velocity: [f32; 3], wind: [f32; 3], influence: f32, dt: f32) -> [f32; 3] {
    let gap = sub(wind, velocity);
    let reach = length(gap);
    std::array::from_fn(|k| {
        let step = gap[k] * reach * influence * dt;
        if step.abs() > gap[k].abs() { wind[k] } else { velocity[k] + step }
    })
}

/// The attractor's falloff between its inner radius `r0` and its reach
/// `reach` at distance `distance`: f (1 - f) with f the clamped share of
/// the way out; zero at both ends, strongest between (feed 61, Q7, read).
pub fn attractor_falloff(distance: f32, r0: f32, reach: f32) -> f32 {
    let f = ((distance - r0) / ((r0 + 0.01).max(reach) - r0)).clamp(0.0, 1.0);
    f * (1.0 - f)
}

/// An attractor's segment: its centre, unit axis and half length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub centre: [f32; 3],
    pub axis: [f32; 3],
    pub half: f32,
}

/// The pull of an attractor on a particle at `position` heading
/// `direction`: toward the closest point of its segment, with a swirl
/// about the axis on the side the particle moves; the unit pull and the
/// distance (feed 61, Q7, read).
pub fn attractor_pull(position: [f32; 3], direction: [f32; 3], segment: Segment, swirl: f32) -> ([f32; 3], f32) {
    let along = dot(sub(position, segment.centre), segment.axis).clamp(-segment.half, segment.half);
    let towards = sub(add(segment.centre, scale(segment.axis, along)), position);
    let distance = length(towards);
    if distance < 1e-6 {
        return ([0.0; 3], 0.0);
    }
    let mut around = cross(scale(towards, 1.0 / distance), segment.axis);
    if dot(around, direction) < 0.0 {
        around = scale(around, -1.0);
    }
    (normalised(add(towards, scale(around, swirl))), distance)
}

/// A stand-in for the noise behaviour: the title reads a vector from a
/// Morton-ordered table at the particle's cell (feed 61, Q7) whose
/// contents are not known; this swings each axis as a sine of the
/// particle's place in its cells and of its age, of the curve's
/// strength. (inferred: a stand-in)
pub fn noise_stand_in(strength: [f32; 4], cell_position: [f32; 3], age: f32, phases: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| {
        let frequency = 2.0 + 4.0 * phases[k];
        strength[k] * (age * frequency + (cell_position[k] + phases[k]) * TAU).sin()
    })
}

/// `v` turned `radians` about axis `axis` (0 x, 1 y, 2 z) (feed 61, Q2,
/// read: the velocity behaviour's turns).
pub fn turned_about(v: [f32; 3], axis: u32, radians: f32) -> [f32; 3] {
    let (s, c) = radians.sin_cos();
    let [x, y, z] = v;
    match axis {
        1 => [x * c + z * s, y, -x * s + z * c],
        2 => [x * c - y * s, x * s + y * c, z],
        _ => [x, y * c - z * s, y * s + z * c],
    }
}

/// The velocity held to `max_speed` where that is not negative (the
/// default -1 leaves it free) (feed 61, Q2, read).
pub fn held_to(velocity: [f32; 3], max_speed: f32) -> [f32; 3] {
    let speed = length(velocity);
    if max_speed < 0.0 || speed <= max_speed {
        return velocity;
    }
    scale(velocity, max_speed / speed)
}

/// An angle brought into [0, 2π) (feed 61, Q6, read).
pub fn wrapped(radians: f32) -> f32 {
    radians.rem_euclid(TAU)
}

/// A rate faded in by the speed under a threshold: min(speed /
/// threshold, 1) where the threshold is set. (inferred: the feed reads
/// a threshold, not how it is used)
pub fn speed_fade(speed: f32, threshold: f32) -> f32 {
    if threshold > 0.0 { (speed / threshold).min(1.0) } else { 1.0 }
}

/// Which two of a colour behaviour's `count` curves a particle blends
/// and by how much, from its pick `r` and the thresholds: the band i
/// with th[i] < r <= th[i+1], f = (r - th[i]) / (th[i+1] - th[i])
/// clamped, rounded where the behaviour says (feed 61, Q5, read).
pub fn colour_band(thresholds: [f32; 5], count: usize, r: f32, round: bool) -> (usize, f32) {
    let last = count.clamp(2, 5) - 1;
    let band = (0..last).find(|&i| r <= thresholds[i + 1]).unwrap_or(last - 1);
    let span = thresholds[band + 1] - thresholds[band];
    let f = if span > 0.0 { ((r - thresholds[band]) / span).clamp(0.0, 1.0) } else { 0.0 };
    (band, if round { f.round() } else { f })
}

/// What the flipbook does past its last frame (feed 61, Q3, read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameLoop {
    /// Back to the particle's start frame (0).
    Start,
    /// To frame 0 (1).
    First,
    /// To the rule's least start frame (2), greatest (3), or one between
    /// at random (4).
    Least,
    Greatest,
    Random,
    /// It stops (any other value).
    Stop,
}

impl FrameLoop {
    /// The loop of the behaviour's loop-mode word.
    pub fn of(mode: u32) -> FrameLoop {
        match mode {
            0 => FrameLoop::Start,
            1 => FrameLoop::First,
            2 => FrameLoop::Least,
            3 => FrameLoop::Greatest,
            4 => FrameLoop::Random,
            _ => FrameLoop::Stop,
        }
    }
}

/// The frame after `b`: b + 1, or past `last` the loop's choice (None
/// when it stops). `start` is the particle's start frame, `range` the
/// rule's least and greatest start frame, `r` a pick (feed 61, Q3, read).
pub fn next_frame(b: u32, last: u32, mode: FrameLoop, start: u32, range: [u32; 2], r: f32) -> Option<u32> {
    if b < last {
        return Some(b + 1);
    }
    match mode {
        FrameLoop::Start => Some(start),
        FrameLoop::First => Some(0),
        FrameLoop::Least => Some(range[0]),
        FrameLoop::Greatest => Some(range[1]),
        FrameLoop::Random => Some(range_frame(range, r)),
        FrameLoop::Stop => None,
    }
}

/// A frame in `range` (least and greatest, both in) by `r`.
pub fn range_frame(range: [u32; 2], r: f32) -> u32 {
    let span = range[1].saturating_sub(range[0]) + 1;
    range[0] + ((span as f32 * r) as u32).min(span - 1)
}

/// The flipbook's grid, columns and rows, for `frames` frames on a
/// texture `width` by `height`: the columns are the power of two at or
/// above the square root of the frames times the aspect, the rows what
/// the frames then need. (inferred: the grid is stored nowhere found;
/// this gives the grids seen: 64 frames 8 by 8 on a square, 32 frames 8
/// by 4 on a square and on 2:1, 64 frames 16 by 4 on 2:1, 4 frames 2 by
/// 2)
pub fn flipbook_grid(frames: u32, width: u32, height: u32) -> (u32, u32) {
    let frames = frames.max(1);
    let aspect = width.max(1) as f32 / height.max(1) as f32;
    let columns = ((frames as f32 * aspect).sqrt().ceil() as u32).max(1).next_power_of_two().min(frames.next_power_of_two());
    (columns, frames.div_ceil(columns))
}

/// How a particle rule blends: a refracting rule (its `refract` shader
/// option) bends what is behind and is not drawn; an emissive one adds
/// its light; the rest lie over what is behind by their alpha.
/// (inferred: the title picks additive or blended per particle by a flag
/// whose source is not traced; its byte +0x410, once taken for the
/// blend, is the sort mode, read)
pub fn blend_mode(rule: &ParticleRule) -> BlendMode {
    if rule.option(properties::REFRACT).is_some() {
        return BlendMode::Refract;
    }
    match lighting(rule) {
        Lighting::Emissive => BlendMode::Additive,
        Lighting::Lit | Lighting::Translucent => BlendMode::Alpha,
    }
}

/// How a particle rule is lit, by its `lightingmode` shader option's
/// value. (inferred: the three unnamed values are taken for lit smoke,
/// steam and emissive from the effects that use them; `normalspec` is
/// lit)
pub fn lighting(rule: &ParticleRule) -> Lighting {
    const STEAM: u32 = 0xc703_b792;
    const EMISSIVE: u32 = 0xc16b_33cc;
    match rule.option(properties::LIGHTING_MODE).map(|o| o.value) {
        Some(EMISSIVE) => Lighting::Emissive,
        Some(STEAM) => Lighting::Translucent,
        _ => Lighting::Lit,
    }
}

/// Whether an effect with `num_loops` loops for ever (-1). (read: the
/// field's name, `m_numLoops`)
pub fn loops_forever(num_loops: i32) -> bool {
    num_loops < 0
}

/// Whether an effect that has played `loops_done` loops of `num_loops`
/// still emits.
pub fn still_emitting(num_loops: i32, loops_done: u32) -> bool {
    loops_forever(num_loops) || loops_done < num_loops.max(1) as u32
}

/// An RGBA8 tint word as the event emitter holds it, as floats (/255,
/// feed 61, Q5): red in the highest byte. (inferred: white tints read
/// ffffffff either way)
pub fn tint_of(word: u32) -> [f32; 4] {
    word.to_be_bytes().map(|b| f32::from(b) / 255.0)
}

/// The share of an effect's alpha left at `distance` metres from the
/// camera: whole up to the fade distance, none from the cull distance on,
/// linear between. (inferred: the effect rule's two distances)
pub fn distance_fade(distance: f32, fade_from: f32, cull_beyond: f32) -> f32 {
    if cull_beyond <= 0.0 {
        return 1.0;
    }
    if cull_beyond <= fade_from {
        return if distance < cull_beyond { 1.0 } else { 0.0 };
    }
    ((cull_beyond - distance) / (cull_beyond - fade_from)).clamp(0.0, 1.0)
}

/// The length of `v`.
pub fn length(v: [f32; 3]) -> f32 {
    dot(v, v).sqrt()
}

/// The dot product.
pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `a + b`.
pub fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + b[k])
}

/// `a - b`.
pub fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

/// `a × by`.
pub fn scale(a: [f32; 3], by: f32) -> [f32; 3] {
    a.map(|v| v * by)
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// `v` at unit length (zero stays zero).
pub fn normalised(v: [f32; 3]) -> [f32; 3] {
    let reach = length(v);
    if reach > 1e-6 { scale(v, 1.0 / reach) } else { [0.0; 3] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integrators_follow_the_feed() {
        let damped = dampen([2.0, 2.0, 2.0], [0.5, 20.0, 0.0], 0.1);
        assert!((damped[0] - 1.9).abs() < 1e-6 && damped[1] == 0.0 && damped[2] == 2.0);
        assert_eq!(accelerate([0.0, 0.0, 1.0], [0.0, 0.0, 2.0], 0.5), [0.0, 0.0, 2.0]);
        // Quadratic: a gap of 2 at influence 0.1 for 0.1 s closes 0.04.
        let v = wind_drag([0.0; 3], [2.0, 0.0, 0.0], 0.1, 0.1);
        assert!((v[0] - 0.04).abs() < 1e-6);
        assert_eq!(wind_drag([0.0; 3], [2.0, 0.0, 0.0], 100.0, 1.0), [2.0, 0.0, 0.0], "never past the wind");
        assert_eq!(held_to([3.0, 4.0, 0.0], 2.5), [1.5, 2.0, 0.0]);
        assert_eq!(held_to([3.0, 4.0, 0.0], -1.0), [3.0, 4.0, 0.0]);
    }

    #[test]
    fn spawning_carries_the_fraction() {
        assert_eq!(spawn_count(1.0, 0.5), (1, 0.5));
        assert_eq!(spawn_count(0.25, 0.5), (0, 0.75));
        assert_eq!(birth_fraction(0.5, 0, 2.0), 0.25);
        assert_eq!(birth_fraction(0.5, 1, 2.0), 0.75);
        assert_eq!(effective_life(3.0, 2.0), 1.5);
        assert_eq!(effective_life(0.0, 1.0), 0.01);
        // The steam: a target 0.8 m up at a speed of 1 gives 0.8 m/s.
        assert_eq!(initial_velocity([0.0; 3], [0.0, 0.0, 0.8], 1.0, [1.0, 0.0, 0.0], 0.0), [0.0, 0.0, 0.8]);
        assert!((domain_measure(DomainShape::Box, 2, [1.0, 1.0, 1.0], [0.0; 3]) - 8.0).abs() < 1e-6);
        assert_eq!(domain_measure(DomainShape::Sphere, 0, [1.0; 3], [0.0; 3]), 1.0);
    }

    #[test]
    fn sizes_give_their_sides() {
        assert_eq!(extents([2.0, 4.0, 0.0, 0.0], [1.0, 0.5, 1.0, 1.0]), [1.0, 1.0, 1.0, 2.0]);
        assert_eq!(stretched([1.0; 4], 2.0, 1.0, [1.0, 0.0, 0.0, 0.0]), [1.0, 1.0, 1.0, 3.0]);
    }

    #[test]
    fn colours_blend_between_the_bands_and_frames_loop() {
        assert_eq!(colour_band([0.0, 1.0, 0.0, 0.0, 0.0], 2, 0.25, false), (0, 0.25));
        assert_eq!(colour_band([0.0, 0.5, 1.0, 0.0, 0.0], 3, 0.75, false), (1, 0.5));
        assert_eq!(colour_band([0.0, 1.0, 0.0, 0.0, 0.0], 2, 0.75, true), (0, 1.0));
        assert_eq!(next_frame(2, 3, FrameLoop::Start, 1, [0, 5], 0.0), Some(3));
        assert_eq!(next_frame(3, 3, FrameLoop::Start, 1, [0, 5], 0.0), Some(1));
        assert_eq!(next_frame(3, 3, FrameLoop::First, 1, [0, 5], 0.0), Some(0));
        assert_eq!(next_frame(3, 3, FrameLoop::Stop, 1, [0, 5], 0.0), None);
        assert_eq!(range_frame([2, 4], 0.999), 4);
    }

    #[test]
    fn the_attractor_pulls_most_between_its_radii_and_turns_about_axes() {
        assert_eq!(attractor_falloff(0.5, 0.5, 2.0), 0.0);
        assert_eq!(attractor_falloff(3.0, 0.5, 2.0), 0.0);
        assert!((attractor_falloff(1.25, 0.5, 2.0) - 0.25).abs() < 1e-6);
        let segment = Segment { centre: [0.0; 3], axis: [0.0, 0.0, 1.0], half: 1.0 };
        let (pull, distance) = attractor_pull([2.0, 0.0, 0.0], [0.0, 1.0, 0.0], segment, 0.0);
        assert!((pull[0] + 1.0).abs() < 1e-6 && (distance - 2.0).abs() < 1e-6);
        let up = turned_about([0.0, 1.0, 0.0], 0, PI / 2.0);
        assert!((up[2] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn flipbook_grids_come_out_as_the_textures_lay_them() {
        assert_eq!(flipbook_grid(64, 2048, 2048), (8, 8));
        assert_eq!(flipbook_grid(32, 2048, 1024), (8, 4));
        assert_eq!(flipbook_grid(64, 2048, 1024), (16, 4));
        assert_eq!(flipbook_grid(32, 1024, 1024), (8, 4));
        assert_eq!(flipbook_grid(4, 128, 128), (2, 2));
        assert_eq!(flipbook_grid(1, 64, 64), (1, 1));
    }
}

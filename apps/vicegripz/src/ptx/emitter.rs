//! One event emitter of a playing effect: the particles its emitter rule
//! spawns in its domains, aged, then run through its particle rule's
//! behaviours behaviour by behaviour in the rule's list order (the
//! evaluator's feed 61, §3, read), and written out as [`Point`]s.

use vg_content::effects::{KeyframeProperty, properties};

use super::domain::{self, Role};
use super::particle::{Context, Particle, Scalars};
use super::random;
use super::rules;
use super::EventRules;
use crate::ptx::point::{DrawList, Point};

/// The longest step a particle is moved by at once (seconds): a longer
/// frame is cut into steps of this.
pub const LONGEST_STEP: f32 = 0.1;

/// The emitter rule's one-shot byte (+0x2f0): at 1 the emitter spawns
/// its whole count at once, in the frame it starts, and keeps no
/// fraction of a particle (read in the title's executable: `rules.rs`,
/// [`rules::is_one_shot`]).
const ONE_SHOT: usize = 0x2f0;

/// The salt of a particle's pick for the random sort mode (ours: the
/// title hashes the particle's index, not followed).
const SORT_PICK: u32 = 0x5027_0004;

/// An event emitter at play.
#[derive(Debug, Clone)]
pub struct EmitterInstance {
    seed: u32,
    /// The fraction of a particle carried to the next frame (+0x64).
    carry: f32,
    /// The effect's loop in which a one-shot emitter last fired.
    fired_in_loop: Option<u32>,
    next_index: u32,
    particles: Vec<Particle>,
}

impl EmitterInstance {
    pub fn new(seed: u32) -> EmitterInstance {
        EmitterInstance { seed, carry: 0.0, fired_in_loop: None, next_index: 0, particles: Vec::new() }
    }

    /// The emitter's own pick for property `hash` (its spawn rate, zoom,
    /// tint and time scale are picked once per emitter: inferred).
    pub fn pick(&self, hash: u32) -> f32 {
        random::bias(self.seed, hash)
    }

    /// Live particles.
    pub fn len(&self) -> usize {
        self.particles.len()
    }

    /// One frame of `dt` seconds (feed 65, S1, read): its particles aged
    /// and run through every behaviour in turn, the dead dropped, then,
    /// where `spawn_loop` gives the effect's loop it may spawn in, the
    /// frame's new ones spawned (at the event's playback rate
    /// `playback`); a new particle gets no update in the frame of its
    /// birth, only its behaviours' births over the part of the frame
    /// after it.
    pub fn step(&mut self, rules: &EventRules, ctx: &Context, playback: f32, spawn_loop: Option<u32>, dt: f32) {
        self.particles.retain_mut(|p| age(p, dt));
        for behaviour in &rules.behaviours.list {
            for particle in &mut self.particles {
                behaviour.update(particle, ctx, dt);
            }
        }
        if let Some(loop_number) = spawn_loop {
            self.spawn_frame(rules, ctx, playback, loop_number, dt);
        }
    }

    /// The frame's new particles: a rate's share of the frame, or, for a
    /// one-shot emitter, its whole count once a loop of its effect.
    fn spawn_frame(&mut self, rules: &EventRules, ctx: &Context, playback: f32, loop_number: u32, dt: f32) {
        let one_shot = rules::is_one_shot(rules.emitter.raw.get(ONE_SHOT).copied().unwrap_or(0));
        if one_shot {
            if self.fired_in_loop == Some(loop_number) {
                return;
            }
            self.fired_in_loop = Some(loop_number);
        }
        let rate = rules::range_value(curve(rules, properties::SPAWN_RATE_OVER_TIME).map_or([0.0; 4], |c| c.evaluate(ctx.emitter_time)), self.pick(properties::SPAWN_RATE_OVER_TIME));
        let measure = rules.emitter.creation.as_ref().map_or(1.0, |d| domain::spawn_scale(d, ctx.emitter_time, ctx.emitter_zoom * ctx.effect_zoom));
        let amount = if one_shot { rules::burst_amount(rate * measure) } else { rules::spawn_amount(rate * measure, dt, playback) };
        let carried = self.carry;
        let (count, carry) = rules::spawn_count(amount, carried);
        self.carry = if one_shot { 0.0 } else { carry };
        for k in 0..count {
            // A burst's particles are all born at the frame's start; a
            // rate's are spread over it (feed 65, S4; 0x140c6bd10, read).
            let born = if one_shot { 0.0 } else { rules::birth_fraction(carried, k, amount) };
            let particle = self.spawn(rules, ctx, dt * (1.0 - born));
            self.particles.push(particle);
        }
    }

    /// A new particle (feed 65, S3, read): its seed, life and speed; its
    /// creation point and the normal there; its target point; its
    /// velocity toward the target; its flipbook's start; then every
    /// behaviour's birth in list order over `unrun` seconds of the frame.
    fn spawn(&mut self, rules: &EventRules, ctx: &Context, unrun: f32) -> Particle {
        let seed = random::point_seed(self.seed, self.next_index);
        self.next_index = self.next_index.wrapping_add(1);
        let tb = ctx.emitter_time;
        let time_scale = time_scale(rules, tb);
        let life = rules::effective_life(spawn_value(rules, properties::PARTICLE_LIFE, tb, random::bias(seed, random::LIFE_SALT)), time_scale);
        let speed = spawn_value(rules, properties::SPEED_SCALAR, tb, random::bias(seed, random::SPEED_SALT));
        let (creation, normal, normal_speed) = creation_point(rules, ctx, seed);
        let target = target_point(rules, ctx, seed, creation);
        let [first, last] = ctx.frame_range;
        let start_frame = rules::range_frame([first, last], random::bias(seed, random::FRAME_SALT));
        let mut particle = Particle {
            seed,
            life_ratio: 0.0,
            inverse_life: 1.0 / life,
            birth_time: tb,
            time_scale,
            age: 0.0,
            position: creation,
            velocity: rules::initial_velocity(creation, target, speed, normal, normal_speed),
            initial_angle: 0.0,
            angle: 0.0,
            frame_a: start_frame,
            frame_b: start_frame,
            start_frame,
            frame_phase: 0.0,
            frames_stopped: false,
            colour: [1.0; 4],
            emissive: 1.0,
            extents: rules::UNSIZED_EXTENTS,
            stretch: 0.0,
            scalars: Scalars { size: scalar(rules, properties::SIZE_SCALAR, tb), acceleration: scalar(rules, properties::ACCN_SCALAR, tb), dampening: scalar(rules, properties::DAMPENING_SCALAR, tb) },
        };
        // Its age over the unrun part as well. (inferred)
        age(&mut particle, unrun);
        for behaviour in &rules.behaviours.list {
            behaviour.init(&mut particle, ctx, unrun);
        }
        particle
    }

    /// Its particles as points of batch `batch`, faded by `fade`.
    pub fn points(&self, rules: &EventRules, batch: u32, fade: f32, out: &mut DrawList) {
        out.points.extend(self.particles.iter().map(|p| point(p, rules, batch, fade)));
    }
}

/// The age behaviour: the life share on by `dt` over the life; whether
/// it still lives (feed 61, §5: t += dt / life, dead past 1, read; the
/// looping-life flags are not taken).
fn age(p: &mut Particle, dt: f32) -> bool {
    p.life_ratio += p.inverse_life * dt;
    p.age += dt;
    p.life_ratio <= 1.0
}

fn curve(rules: &EventRules, hash: u32) -> Option<&KeyframeProperty> {
    rules.emitter.property(hash).filter(|p| !p.is_empty())
}

/// A spawn value of the emitter rule (its life, speed) at the emitter's
/// time `tb`: x to y by the pick `r` (feed 65, S3 b and c, read); 0
/// without the curve.
fn spawn_value(rules: &EventRules, hash: u32, tb: f32, r: f32) -> f32 {
    curve(rules, hash).map_or(0.0, |c| rules::range_value(c.evaluate(tb), r))
}

/// The time scale a particle is born with: the emitter rule's playback
/// rate at its time, 1 without (feed 65, S3, read; its x taken, the
/// evolutions' blend left out).
fn time_scale(rules: &EventRules, tb: f32) -> f32 {
    curve(rules, properties::PLAYBACK_RATE_SCALAR).map_or(1.0, |c| c.evaluate(tb)[0]).max(0.0)
}

/// A new particle's creation point in the world, its normal and its
/// speed along it: the domain's random point through the effect's frame
/// (its turn left out for a world-aligned domain), pushed along the
/// normal by the domain's curve at +0x108 (feed 65, S3 d, read; the
/// sub-frame interpolation of a moving frame is not done, placed effects
/// stand still).
fn creation_point(rules: &EventRules, ctx: &Context, seed: u32) -> ([f32; 3], [f32; 3], f32) {
    let Some(creation) = &rules.emitter.creation else {
        return (ctx.transform.position, [0.0, 0.0, 1.0], 0.0);
    };
    let tb = ctx.emitter_time;
    let point = domain::point_in(creation, tb, ctx.emitter_zoom * ctx.effect_zoom, seed, Role::Creation);
    let aligned = domain::world_aligned(creation);
    let turn = |v: [f32; 3]| if aligned { v } else { ctx.transform.rotate(v) };
    let normal = turn(point.normal);
    let (offset, speed) = domain::normal_curves(creation, tb);
    let pushed = rules::spread_between(offset, random::bias(seed, random::NORMAL_SALT));
    let position = rules::add(rules::add(ctx.transform.position, turn(point.position)), rules::scale(normal, pushed));
    (position, normal, rules::spread(speed, random::bias(seed, random::NORMAL_SPEED_SALT)))
}

/// A new particle's target point in the world: the target domain's
/// random point through the effect's frame, or about the creation point
/// where the domain asks (feed 65, S3 e, read); the creation point itself
/// without a target domain.
fn target_point(rules: &EventRules, ctx: &Context, seed: u32, creation: [f32; 3]) -> [f32; 3] {
    let Some(target) = &rules.emitter.target else {
        return creation;
    };
    let tb = ctx.emitter_time;
    let scale = ctx.emitter_zoom * ctx.effect_zoom;
    let point = ctx.transform.apply(domain::point_in(target, tb, scale, seed, Role::Target).position);
    if domain::about_the_particle(target) {
        rules::add(rules::sub(point, ctx.transform.apply(domain::centre(target, tb, scale))), creation)
    } else {
        point
    }
}

/// An emitter-rule scalar per axis at `tb`, as a factor (percent); 1
/// where the rule has none (feed 61, Q1, read).
fn scalar(rules: &EventRules, hash: u32, tb: f32) -> [f32; 3] {
    curve(rules, hash).map_or([1.0; 3], |c| {
        let v = c.evaluate(tb);
        [rules::percent(v[0]), rules::percent(v[1]), rules::percent(v[2])]
    })
}

/// `p` as the renderer reads it.
fn point(p: &Particle, rules: &EventRules, batch: u32, fade: f32) -> Point {
    let (frame_a, frame_b, frame_blend) = rules.behaviours.animate().map_or((p.frame_a, p.frame_a, 0.0), |a| a.drawn(p));
    let speed = rules::length(p.velocity);
    let mut colour = p.colour;
    colour[3] *= fade;
    Point {
        colour,
        position: p.position,
        rotation: p.initial_angle + p.angle,
        life: p.life_ratio.clamp(0.0, 1.0),
        age: p.age,
        pick: random::bias(p.seed, SORT_PICK),
        frame_a,
        frame_b,
        frame_blend,
        direction: if speed > 1e-6 { rules::scale(p.velocity, 1.0 / speed) } else { [0.0, 0.0, 1.0] },
        stretch: p.stretch,
        extents: p.extents,
        emissive: p.emissive,
        batch,
    }
}

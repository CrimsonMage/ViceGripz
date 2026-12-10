//! The title's CPU particle effects ("ptx"): an effect rule played at a
//! place in the world, its event emitters spawning particles that its
//! particle rules move and colour, written each frame as the points the
//! sprite renderer draws (`point.rs`, the fields of the title's 164-byte
//! point record).
//!
//! The title simulates placed effects like steam and fire on the CPU and
//! writes each particle's final size and colour into its point (the
//! evaluator's feeds 50 and 55); this is that simulation. It reads only
//! `vg_content::effects`'s rules and gives renderer-neutral points: no
//! GPU, window or app state, so it can be lifted as it is.
//!
//! What is read and what is inferred: the rules' fields and curves are
//! read (`vg_content::effects`); the update itself follows the title's
//! executable as the evaluator's feed 61 reads it: the stateless random
//! picks (`random.rs`), the domains' sampling (`domain.rs`), each
//! behaviour's update in the rule's list order (`behaviours.rs`). Every
//! formula is one small function in `rules.rs`, marked (inferred) where
//! it is not read (how the spawn amount and the starting velocity are
//! made, the noise table, a few spaces and flags).
//!
//! Time: an effect's clock runs over its duration (picked once) and loops
//! as `num_loops` says; its event emitters spawn over their part of that
//! time, a one-shot emitter (its rule's byte +0x2f0) its whole count at
//! once, in the first frame of its part in each loop. Particles live in world space from their spawn on. An effect is
//! run ahead by its `pre_update_time` when it starts, so steam is
//! already flowing when it is first drawn.
//!
//! Evolutions: the game's named values (`speed`, `throttle`, ...) move
//! the rules' curves (`evolution.rs`); an instance keeps its rules as
//! read and the rules blended at its values, made again when a value
//! changes ([`EffectInstance::set_evolution`]).

pub mod behaviours;
pub mod domain;
mod emitter;
pub mod evolution;
pub mod engine_damage;
pub mod exhaust;
pub mod particle;
pub mod point;
pub mod random;
pub mod rules;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use vg_content::effects::{EffectRule, EmitterRule, EventEmitter, FxList, ParticleRule, properties};

pub use point::{Batch, BlendMode, DrawList};

use emitter::EmitterInstance;
use particle::Context;

/// Where an effect plays: its origin in the world and its axes (x, y, z
/// of effect space in world space, unit length).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub position: [f32; 3],
    pub axes: [[f32; 3]; 3],
}

impl Transform {
    /// At `position`, unturned.
    pub fn at(position: [f32; 3]) -> Transform {
        Transform { position, axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] }
    }

    /// Direction `v` of effect space in the world.
    pub fn rotate(&self, v: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|k| self.axes[0][k] * v[0] + self.axes[1][k] * v[1] + self.axes[2][k] * v[2])
    }

    /// Direction `v` of the world in effect space.
    pub fn unrotate(&self, v: [f32; 3]) -> [f32; 3] {
        self.axes.map(|axis| rules::dot(axis, v))
    }

    /// Point `p` of effect space in the world.
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let turned = self.rotate(p);
        std::array::from_fn(|k| self.position[k] + turned[k])
    }
}

/// What the world gives a frame's update.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Environment {
    /// The frame's wind (`crate::wind_table`): each particle takes its
    /// velocity at its own place (feed 54: particles read the field).
    pub wind: crate::wind_table::WindTable,
    /// Where the camera is: effects fade and cull by their distance.
    pub camera: [f32; 3],
}

/// The keyframe property `hash` of `effect`, where it has entries.
fn effect_property(effect: &EffectRule, hash: u32) -> Option<&vg_content::effects::KeyframeProperty> {
    effect.keyframes.iter().find(|k| k.hash == hash && !k.is_empty())
}

/// The emitter's time (0..1) within its event's part `start..end` of the
/// effect's time. (inferred: the event's ratio as the emitter's life)
fn event_time(effect_time: f32, start: f32, end: f32) -> f32 {
    if end > start { ((effect_time - start) / (end - start)).clamp(0.0, 1.0) } else { 0.0 }
}

/// One event emitter's rules, looked up once.
#[derive(Debug, Clone)]
pub struct EventRules {
    pub event: EventEmitter,
    pub emitter: EmitterRule,
    pub particle: ParticleRule,
    pub behaviours: behaviours::Behaviours,
    /// How its points are drawn.
    pub batch: Batch,
    /// The event's least and greatest colour tint.
    pub tint: [[f32; 4]; 2],
}

/// An effect rule with its event emitters' rules: what a placement plays.
#[derive(Debug, Clone)]
pub struct EffectRules {
    pub effect: EffectRule,
    /// The event emitters whose rules are in the list and are drawn as
    /// sprites (models and trails are not simulated).
    pub events: Vec<EventRules>,
}

impl EffectRules {
    /// `effect`'s rules from its list `list`.
    pub fn resolve(list: &FxList, effect: &EffectRule) -> EffectRules {
        let events = effect.event_emitters.iter().filter_map(|event| {
            let emitter = list.emitter(event.emitter_rule)?.clone();
            let particle = list.particle(event.particle_rule)?.clone();
            (particle.draw == vg_content::effects::DrawKind::Sprite).then(|| event_rules(event, emitter, particle))
        });
        EffectRules { effect: effect.clone(), events: events.collect() }
    }
}

impl EffectRules {
    /// The rules with their curves moved by the evolution values
    /// `values`: the effect's own (by its list), and each event's
    /// emitter rule, domains and particle behaviours (by the event's).
    pub fn evolved(&self, values: &evolution::Values) -> EffectRules {
        let mut effect = self.effect.clone();
        if let Some(list) = &self.effect.evolutions {
            evolution::evolve_all(&mut effect.keyframes, list, values);
        }
        EffectRules { effect, events: self.events.iter().map(|e| e.evolved(values)).collect() }
    }
}

impl EventRules {
    /// The event's rules with the curves its evolution list names moved
    /// by `values`.
    pub fn evolved(&self, values: &evolution::Values) -> EventRules {
        let Some(list) = &self.event.evolutions else {
            return self.clone();
        };
        let mut emitter = self.emitter.clone();
        let mut particle = self.particle.clone();
        evolution::evolve_all(&mut emitter.keyframes, list, values);
        for domain in [&mut emitter.creation, &mut emitter.target].into_iter().flatten() {
            evolution::evolve_all(&mut domain.keyframes, list, values);
        }
        for behaviour in &mut particle.behaviours {
            evolution::evolve_all(&mut behaviour.keyframes, list, values);
        }
        event_rules(&self.event, emitter, particle)
    }
}

fn event_rules(event: &EventEmitter, emitter: EmitterRule, particle: ParticleRule) -> EventRules {
    let batch = Batch {
        particle_rule: particle.name_hash,
        textures: particle.textures,
        frame_count: particle.frame_count().unwrap_or(1).max(1),
        blend: rules::blend_mode(&particle),
        lighting: rules::lighting(&particle),
        soft: particle.option(properties::SOFT).is_some(),
        sort: point::SortMode::of(particle.sort_mode),
    };
    EventRules {
        event: event.clone(),
        behaviours: behaviours::Behaviours::of(&particle),
        batch,
        tint: event.colour_tint.map(rules::tint_of),
        emitter,
        particle,
    }
}

/// An effect playing at a place.
#[derive(Debug, Clone)]
pub struct EffectInstance {
    /// The rules as played (blended at `values`), and as read.
    rules: Arc<EffectRules>,
    base: Arc<EffectRules>,
    values: evolution::Values,
    /// Whether it was told to stop emitting (its particles live on).
    stopped: bool,
    transform: Transform,
    /// Its own seed (the effect instance's +0x2a0).
    seed: u32,
    /// Seconds into the current loop, its length, loops played.
    time: f32,
    duration: f32,
    loops_done: u32,
    /// How fast its clock runs, and its zoom (sizes and positions).
    playback: f32,
    zoom: f32,
    /// Its alpha's share (an ambient effect fading with the hour).
    fade: f32,
    emitters: Vec<EmitterInstance>,
}

/// The step an effect's run ahead is cut into where its rule gives none
/// (seconds).
const PRE_UPDATE_STEP: f32 = 1.0 / 30.0;

/// The effect rule's byte that blends its tint between its least and
/// greatest by a pick per effect (+0x210, feed 61, Q5, read).
const TINT_RANDOM: usize = 0x210;

impl EffectInstance {
    /// Starts `rules` at `transform`; `seed` makes its random numbers
    /// (two placements of one effect should differ). It is run ahead by
    /// its pre-update time.
    pub fn new(rules: Arc<EffectRules>, transform: Transform, seed: u32) -> EffectInstance {
        EffectInstance::scaled(rules, transform, seed, 1.0)
    }

    /// As [`EffectInstance::new`] at `scale` times its size (a
    /// placement's scale, taken as a factor of the effect's zoom:
    /// inferred).
    pub fn scaled(rules: Arc<EffectRules>, transform: Transform, seed: u32, scale: f32) -> EffectInstance {
        let seed = random::mixed(seed, 0x0eff_ec75);
        let effect = &rules.effect;
        let zoom = effect_property(effect, properties::ZOOM_SCALAR).map_or(1.0, |p| rules::percent(rules::range_value(p.evaluate(0.0), random::bias(seed, properties::ZOOM_SCALAR))));
        let zoom = zoom * if scale > 0.0 { scale } else { 1.0 };
        let duration = random::lerp(effect.duration[0], effect.duration[1], random::bias(seed, 1));
        let playback = random::lerp(effect.playback_rate[0], effect.playback_rate[1], random::bias(seed, 2));
        let emitters = (0..rules.events.len() as u32).map(|k| EmitterInstance::new(random::mixed(seed, k + 1))).collect();
        let mut instance = EffectInstance { base: Arc::clone(&rules), rules, values: evolution::Values::default(), stopped: false, transform, seed, time: 0.0, duration: duration.max(1e-3), loops_done: 0, playback: if playback > 0.0 { playback } else { 1.0 }, zoom, fade: 1.0, emitters };
        instance.pre_update();
        instance
    }

    /// Draws it at `fade` of its alpha (0..1).
    pub fn set_fade(&mut self, fade: f32) {
        self.fade = fade.clamp(0.0, 1.0);
    }

    /// Moves it to `transform` (its particles stay where they are: they
    /// live in world space).
    pub fn set_transform(&mut self, transform: Transform) {
        self.transform = transform;
    }

    /// Sets evolution `name_hash` (the lower-case hash of its name) to
    /// `value` (0..1): the rules are blended anew where the rounded value
    /// changed.
    pub fn set_evolution(&mut self, name_hash: u32, value: f32) {
        if self.values.set(name_hash, value) {
            self.rules = if self.values.all_zero() { Arc::clone(&self.base) } else { Arc::new(self.base.evolved(&self.values)) };
        }
    }

    /// The value evolution `name_hash` is set to.
    #[cfg(test)]
    pub fn evolution(&self, name_hash: u32) -> f32 {
        self.values.get(name_hash)
    }

    /// Stops it emitting: its particles live out their lives, then it is
    /// done ([`EffectInstance::alive`]).
    pub fn stop(&mut self) {
        self.stopped = true;
    }

    fn pre_update(&mut self) {
        let effect = &self.rules.effect;
        let step = if effect.pre_update_interval > 0.0 { effect.pre_update_interval } else { PRE_UPDATE_STEP };
        let mut left = effect.pre_update_time.min(30.0);
        while left > 1e-4 {
            let dt = left.min(step);
            self.update(dt, &Environment::default());
            left -= dt;
        }
    }

    /// Whether it emits still or has particles alive.
    pub fn alive(&self) -> bool {
        self.emitting() || self.particle_count() > 0
    }

    /// Whether it spawns still: not stopped, loops left.
    fn emitting(&self) -> bool {
        !self.stopped && rules::still_emitting(self.rules.effect.num_loops, self.loops_done)
    }

    /// Particles alive.
    pub fn particle_count(&self) -> usize {
        self.emitters.iter().map(EmitterInstance::len).sum()
    }

    /// Runs it `dt` seconds on (in steps of at most
    /// [`emitter::LONGEST_STEP`]).
    pub fn update(&mut self, dt: f32, environment: &Environment) {
        let mut left = dt.max(0.0);
        while left > 0.0 {
            let step = left.min(emitter::LONGEST_STEP);
            self.step(step, environment);
            left -= step;
        }
    }

    /// The effect's tint at `effect_time`: its least tint, or a blend to
    /// its greatest by its own pick where its rule asks; white where it
    /// has none (feed 61, Q5, read).
    fn tint(&self, effect_time: f32) -> [f32; 4] {
        let effect = &self.rules.effect;
        let at = |hash| effect_property(effect, hash).map(|p| p.evaluate(effect_time));
        let Some(least) = at(properties::COLOUR_TINT_MIN) else {
            return [1.0; 4];
        };
        let blend = effect.raw.get(TINT_RANDOM).is_some_and(|&b| b != 0);
        match at(properties::COLOUR_TINT_MAX) {
            Some(greatest) if blend => rules::pair_value(least, greatest, random::bias(self.seed, properties::COLOUR_TINT_MIN)),
            _ => least,
        }
    }

    fn step(&mut self, dt: f32, environment: &Environment) {
        let effect_time = (self.time / self.duration).clamp(0.0, 1.0);
        let emitting = self.emitting();
        let effect_tint = self.tint(effect_time);
        let camera_distance = rules::length(rules::sub(self.transform.position, environment.camera));
        for (emitter, event) in self.emitters.iter_mut().zip(&self.rules.events) {
            let [start, end] = event.event.ratio;
            let emitter_time = event_time(effect_time, start, end);
            // The emitter's zoom, tint and the event's playback rate (which
            // scales the spawn amount) are picked once per emitter instance
            // between the event's least and greatest. (inferred)
            let emitter_zoom = random::lerp(event.event.zoom[0], event.event.zoom[1], emitter.pick(1)).max(0.0);
            let event_tint = rules::pair_value(event.tint[0], event.tint[1], emitter.pick(2));
            let playback = random::lerp(event.event.playback_rate[0], event.event.playback_rate[1], emitter.pick(3)).max(0.0);
            let [first, last] = event.particle.tex_frame_id;
            let ctx = Context {
                transform: &self.transform,
                effect_time,
                emitter_time,
                emitter_zoom,
                effect_zoom: self.zoom,
                wind: &environment.wind,
                camera_distance,
                tint: std::array::from_fn(|k| event_tint[k] * effect_tint[k]),
                frame_range: [first.max(0) as u32, last.max(first).max(0) as u32],
                // The attractor domain is not read. (left out)
                attractor: None,
            };
            let spawn_loop = (emitting && (start..=end).contains(&effect_time)).then_some(self.loops_done);
            emitter.step(event, &ctx, playback, spawn_loop, dt);
        }
        self.time += dt * self.playback;
        while self.time >= self.duration {
            self.time -= self.duration;
            self.loops_done = self.loops_done.saturating_add(1);
        }
    }

    /// Its particles' points, added to `out` (with their batches), faded
    /// by the camera's distance; none beyond the cull distance.
    pub fn points(&self, environment: &Environment, out: &mut DrawList) {
        let effect = &self.rules.effect;
        let distance = (0..3).map(|k| (self.transform.position[k] - environment.camera[k]).powi(2)).sum::<f32>().sqrt();
        let fade = rules::distance_fade(distance, effect.fade_distance, effect.cull_distance) * self.fade;
        if fade <= 0.0 {
            return;
        }
        for (emitter, event) in self.emitters.iter().zip(&self.rules.events) {
            if emitter.len() == 0 || event.batch.blend == BlendMode::Refract {
                continue;
            }
            let batch = out.batch(&event.batch);
            emitter.points(event, batch, fade, out);
        }
    }
}

/// The effects playing in a view.
#[derive(Debug, Clone, Default)]
pub struct System {
    effects: Vec<EffectInstance>,
}

impl System {
    /// Starts an effect.
    pub fn place(&mut self, effect: EffectInstance) {
        self.effects.push(effect);
    }

    /// Effects playing, particles alive.
    pub fn counts(&self) -> (usize, usize) {
        (self.effects.len(), self.effects.iter().map(EffectInstance::particle_count).sum())
    }

    /// Runs every effect `dt` seconds on; drops those done.
    pub fn update(&mut self, dt: f32, environment: &Environment) {
        for effect in &mut self.effects {
            effect.update(dt, environment);
        }
        self.effects.retain(EffectInstance::alive);
    }

    /// The frame's points and batches, into `out` (cleared first).
    pub fn draw_list(&self, environment: &Environment, out: &mut DrawList) {
        out.clear();
        for effect in &self.effects {
            effect.points(environment, out);
        }
    }
}

//! A vehicle's exhaust: the effects its effect info names
//! (`vg_content::effects::vehicle_info`) played at its exhaust pipes, as
//! the evaluator's feed 74 (§3, §4) reads the title's per-frame driver.
//!
//! Read: one instance per pipe and kind, each at its bone's frame with
//! no offset; the smoke loops while the forward speed is at most
//! `ptFxCutOffSpeed` (in reverse it stays) and the eye is within
//! `ptFxRange`; its evolutions are `speed` = ramp(|v|, `ptFxSpeedEvoMin`,
//! `ptFxSpeedEvoMax`), `temp` = ramp(the air's degrees, `ptFxTempEvoMin`,
//! `ptFxTempEvoMax`), `damage` = ramp(engine damage, 0, 1000),
//! `throttle` = |throttle|, `tunnel` = 1 indoors; every scale is capped
//! at 50. Starting the engine fires the ignition once per pipe (its
//! `sputter` and `strain` falling from 1 to 0 over a second, `damage` =
//! ramp(damage, 0, 2000)), then, the next frame, the start-up. Misfire,
//! backfire and quick shift carry `damage` (ramp 0..1000; inferred for
//! the last two); nitrous plays while the boost is on, with no
//! evolutions.
//!
//! Inferred: the air at 23 degrees where none is given (the dump's
//! value, measured); the misfire's `misfire` evolution at 1 while it
//! plays (the title's value is not read); how long a press of nitrous lasts
//! ([`NITROUS_SECONDS`]) and when a one-shot that loops is stopped
//! ([`SHOT_SECONDS`]); the title fires backfires from its audio's exhaust
//! pops, here from a button.
//!
//! Pure simulation over `crate::ptx`: no GPU, window or app state.

use std::sync::Arc;

use vg_content::effects::vehicle_info::{ExhaustEffect, ExhaustSmoke, VehicleExhaust};
use vg_content::schema::hash_lower;
use vg_content::skeleton::Skeleton;

use super::{DrawList, EffectInstance, EffectRules, Environment, Transform};

/// The smoke's evolutions, by the hashes of their names.
pub const THROTTLE: u32 = hash_lower("throttle");
pub const SPEED: u32 = hash_lower("speed");
pub const TEMPERATURE: u32 = hash_lower("temp");
pub const DAMAGE: u32 = hash_lower("damage");
pub const TUNNEL: u32 = hash_lower("tunnel");
pub const SPUTTER: u32 = hash_lower("sputter");
pub const STRAIN: u32 = hash_lower("strain");
pub const MISFIRE: u32 = hash_lower("misfire");

/// The engine damage the smoke's and the ignition's `damage` evolution
/// reach 1 at (feed 74, read).
const SMOKE_DAMAGE_FULL: f32 = 1000.0;
const IGNITION_DAMAGE_FULL: f32 = 2000.0;
/// Seconds the ignition's `sputter` and `strain` fall over (read).
const IGNITION_DECAY: f32 = 1.0;
/// The largest scale an exhaust effect plays at (read).
const MOST_SCALE: f32 = 50.0;

/// How long a one-shot that loops plays before it is stopped (seconds;
/// inferred).
pub const SHOT_SECONDS: f32 = 1.0;
/// How long a press of nitrous plays (seconds; inferred).
pub const NITROUS_SECONDS: f32 = 3.0;
/// The air's temperature where none is given (degrees; the dump's,
/// measured by feed 74).
pub const MILD_AIR: f32 = 23.0;

/// What drives the exhaust each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Controls {
    /// The throttle, 0..1.
    pub throttle: f32,
    /// Metres a second along the vehicle's forward axis (negative in
    /// reverse).
    pub forward_speed: f32,
    /// The air's degrees.
    pub air: f32,
    /// Engine damage (0 healthy, ~5000 wrecked).
    pub damage: f32,
    /// In a tunnel or an interior.
    pub tunnel: bool,
}

impl Default for Controls {
    fn default() -> Controls {
        Controls { throttle: 0.0, forward_speed: 0.0, air: MILD_AIR, damage: 0.0, tunnel: false }
    }
}

/// A frame: rows of a 3 by 4 matrix (a point of its space to the
/// space it stands in).
pub type Frame = [[f32; 4]; 3];

/// Whether bone name `name` is an exhaust pipe's: `exhaust`, or
/// `exhaust_` and a number (the title's names, read off the vehicles'
/// skeletons).
pub fn is_pipe(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "exhaust" || lower.strip_prefix("exhaust_").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The exhaust bones of `skeleton` with their frames in its space, in
/// the order of their numbers.
pub fn pipes_of(skeleton: &Skeleton) -> Vec<(String, Frame)> {
    let mut pipes: Vec<(String, Frame)> = skeleton.bones.iter().filter_map(|b| Some((b.name.clone().filter(|n| is_pipe(n))?, b.matrix()))).collect();
    let number = |name: &str| name.rsplit('_').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(1);
    pipes.sort_by_key(|(name, _)| number(name));
    pipes
}

/// The effect transform of frame `m`: its place, and its axes (the
/// matrix's columns, unit length).
pub fn transform_of(m: &Frame) -> Transform {
    let column = |c: usize| {
        let v = [m[0][c], m[1][c], m[2][c]];
        let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
        v.map(|x| x / length)
    };
    Transform { position: [m[0][3], m[1][3], m[2][3]], axes: [column(0), column(1), column(2)] }
}

/// One effect of the exhaust and its rules.
#[derive(Debug, Clone)]
pub struct Played {
    pub effect: ExhaustEffect,
    pub rules: Arc<EffectRules>,
}

/// The effects played once, at each pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shot {
    Ignition,
    Startup,
    Stall,
    Misfire,
    Backfire,
    QuickShift,
    Nitrous,
}

impl Shot {
    pub const ALL: [Shot; 7] = [Shot::Ignition, Shot::Startup, Shot::Stall, Shot::Misfire, Shot::Backfire, Shot::QuickShift, Shot::Nitrous];

    /// The record's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Shot::Ignition => "ignition",
            Shot::Startup => "start-up",
            Shot::Stall => "stall",
            Shot::Misfire => "misfire",
            Shot::Backfire => "backfire",
            Shot::QuickShift => "quick shift",
            Shot::Nitrous => "nitrous",
        }
    }

    /// How long it plays before it is stopped, where it loops.
    fn hold(self) -> f32 {
        if self == Shot::Nitrous { NITROUS_SECONDS } else { SHOT_SECONDS }
    }
}

/// An exhaust record's effects with their rules (those whose effect has
/// sprites to draw).
#[derive(Debug, Clone, Default)]
pub struct ExhaustRules {
    pub smoke: Option<(ExhaustSmoke, Arc<EffectRules>)>,
    shots: Vec<(Shot, Played)>,
}

impl ExhaustRules {
    /// The rules of `exhaust`'s effects, each looked up by `rules_of`
    /// (its key in the effect library).
    pub fn resolve(exhaust: &VehicleExhaust, mut rules_of: impl FnMut(u32) -> Option<Arc<EffectRules>>) -> ExhaustRules {
        let smoke = exhaust.smoke.and_then(|s| Some((s, rules_of(s.effect.pt_fx_hash_name)?)));
        let named = [
            (Shot::Ignition, exhaust.ignition),
            (Shot::Startup, exhaust.engine_startup),
            (Shot::Stall, exhaust.engine_stall),
            (Shot::Misfire, exhaust.misfire),
            (Shot::Backfire, exhaust.backfire),
            (Shot::QuickShift, exhaust.quick_shift),
            (Shot::Nitrous, exhaust.nitrous),
        ];
        let shots = named.into_iter().filter_map(|(shot, effect)| Some((shot, Played { effect: effect?, rules: rules_of(effect?.pt_fx_hash_name)? }))).collect();
        ExhaustRules { smoke, shots }
    }

    /// The effect played for `shot`, where the record names one.
    pub fn shot(&self, shot: Shot) -> Option<&Played> {
        self.shots.iter().find(|(s, _)| *s == shot).map(|(_, p)| p)
    }

    /// Every effect's rules (to ask for their textures).
    pub fn all(&self) -> impl Iterator<Item = &Arc<EffectRules>> {
        self.smoke.iter().map(|(_, r)| r).chain(self.shots.iter().map(|(_, p)| &p.rules))
    }
}

/// A one-shot playing: its kind (none for smoke stopped), its effect,
/// its age and the seconds left before it is stopped.
#[derive(Debug, Clone)]
struct Playing {
    shot: Option<Shot>,
    effect: EffectInstance,
    age: f32,
    left: f32,
}

/// A vehicle's exhaust playing.
#[derive(Debug, Clone)]
pub struct Exhaust {
    rules: Arc<ExhaustRules>,
    /// The pipes' frames in the world (each effect's transform).
    pipes: Vec<Transform>,
    engine: bool,
    /// The start-up waits for the frame after the ignition.
    startup_due: bool,
    controls: Controls,
    /// The smoke at each pipe (empty with the engine off, past the cut-off
    /// speed or out of range).
    smoke: Vec<EffectInstance>,
    /// The one-shots, and the smoke stopped, living out their particles.
    playing: Vec<Playing>,
    seed: u32,
    started: u32,
}

/// A one-shot's evolutions at `age` seconds under engine damage
/// `damage` (feed 74 §3; nitrous and the start-up carry none).
fn shot_evolutions(shot: Option<Shot>, age: f32, damage: f32) -> Vec<(u32, f32)> {
    let damaged = share(damage, [0.0, SMOKE_DAMAGE_FULL]);
    match shot {
        Some(Shot::Ignition) => {
            let fading = (1.0 - age / IGNITION_DECAY).max(0.0);
            vec![(SPUTTER, fading), (STRAIN, fading), (DAMAGE, share(damage, [0.0, IGNITION_DAMAGE_FULL]))]
        }
        // The misfire's own evolution carries its spawn rates (the
        // effect spawns nothing at 0); the value the title passes is not
        // read, so it is full while the misfire plays (inferred).
        Some(Shot::Misfire) => vec![(MISFIRE, 1.0), (DAMAGE, damaged)],
        Some(Shot::Backfire | Shot::QuickShift) => vec![(DAMAGE, damaged)],
        _ => Vec::new(),
    }
}

/// `value` within `low..high` as 0..1 (0 where the range is empty).
fn share(value: f32, [low, high]: [f32; 2]) -> f32 {
    if high > low { ((value - low) / (high - low)).clamp(0.0, 1.0) } else { 0.0 }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

impl Exhaust {
    /// The exhaust of `rules`, the engine off; `seed` tells two vehicles'
    /// smoke apart.
    pub fn new(rules: Arc<ExhaustRules>, seed: u32) -> Exhaust {
        Exhaust { rules, pipes: Vec::new(), engine: false, startup_due: false, controls: Controls::default(), smoke: Vec::new(), playing: Vec::new(), seed, started: 0 }
    }

    /// Its rules.
    pub fn rules(&self) -> &Arc<ExhaustRules> {
        &self.rules
    }

    /// Places the pipes: their frames in the world, this frame.
    pub fn set_pipes(&mut self, pipes: Vec<Transform>) {
        if pipes.len() != self.pipes.len() {
            self.retire_smoke();
        }
        for (smoke, pipe) in self.smoke.iter_mut().zip(&pipes) {
            smoke.set_transform(*pipe);
        }
        self.pipes = pipes;
    }

    /// Starts the engine without its start-up and ignition: a vehicle
    /// found running (the world's traffic).
    pub fn run_quietly(&mut self) {
        self.engine = true;
    }

    /// Starts the engine (the ignition plays, the start-up the frame
    /// after) or stops it (the smoke stops; its particles live on).
    pub fn set_engine(&mut self, on: bool) {
        if on == self.engine {
            return;
        }
        self.engine = on;
        if on {
            self.fire(Shot::Ignition);
            self.startup_due = true;
        } else {
            self.startup_due = false;
            self.retire_smoke();
        }
    }

    /// What drives it this frame.
    pub fn set_controls(&mut self, controls: Controls) {
        self.controls = Controls { throttle: controls.throttle.abs().clamp(0.0, 1.0), ..controls };
    }

    /// Plays `shot` at each pipe; whether the record names it.
    pub fn fire(&mut self, shot: Shot) -> bool {
        let Some(played) = self.rules.shot(shot).cloned() else {
            return false;
        };
        for pipe in self.pipes.clone() {
            self.started = self.started.wrapping_add(1);
            let seed = self.seed ^ self.started.wrapping_mul(0x9e37_79b9);
            let effect = EffectInstance::scaled(Arc::clone(&played.rules), pipe, seed, played.effect.scale.min(MOST_SCALE));
            self.playing.push(Playing { shot: Some(shot), effect, age: 0.0, left: shot.hold() });
        }
        true
    }

    /// Moves the smoke to the effects living out their particles.
    fn retire_smoke(&mut self) {
        for mut smoke in self.smoke.drain(..) {
            smoke.stop();
            self.playing.push(Playing { shot: None, effect: smoke, age: 0.0, left: 0.0 });
        }
    }

    /// Whether the smoke should play: the engine on, below the cut-off
    /// speed, the eye within range of a pipe.
    fn smoke_wanted(&self, smoke: &ExhaustSmoke, camera: [f32; 3]) -> bool {
        let below_cut_off = smoke.cut_off_speed <= 0.0 || self.controls.forward_speed <= smoke.cut_off_speed;
        let near = smoke.effect.range <= 0.0 || self.pipes.iter().any(|p| distance(p.position, camera) <= smoke.effect.range);
        self.engine && below_cut_off && near
    }

    /// Starts or stops the smoke as wanted and sets its evolutions.
    fn keep_smoke(&mut self, camera: [f32; 3]) {
        let Some((smoke, rules)) = self.rules.smoke.clone() else {
            return;
        };
        if !self.smoke_wanted(&smoke, camera) {
            self.retire_smoke();
            return;
        }
        if self.smoke.is_empty() {
            let scale = smoke.effect.scale.min(MOST_SCALE);
            self.smoke = self.pipes.iter().enumerate().map(|(k, pipe)| EffectInstance::scaled(Arc::clone(&rules), *pipe, self.seed ^ k as u32, scale)).collect();
        }
        let c = self.controls;
        let evolutions = [
            (THROTTLE, c.throttle),
            (SPEED, share(c.forward_speed.abs(), smoke.speed_evo)),
            (TEMPERATURE, share(c.air, smoke.temp_evo)),
            (DAMAGE, share(c.damage, [0.0, SMOKE_DAMAGE_FULL])),
            (TUNNEL, if c.tunnel { 1.0 } else { 0.0 }),
        ];
        for instance in &mut self.smoke {
            for (name, value) in evolutions {
                instance.set_evolution(name, value);
            }
        }
    }

    /// Runs it `dt` seconds on.
    pub fn update(&mut self, dt: f32, environment: &Environment) {
        if self.startup_due && self.engine {
            self.startup_due = false;
            self.fire(Shot::Startup);
        }
        self.keep_smoke(environment.camera);
        for smoke in &mut self.smoke {
            smoke.update(dt, environment);
        }
        let damage = self.controls.damage;
        for playing in &mut self.playing {
            playing.age += dt;
            playing.left -= dt;
            if playing.left <= 0.0 {
                playing.effect.stop();
            }
            for (name, value) in shot_evolutions(playing.shot, playing.age, damage) {
                playing.effect.set_evolution(name, value);
            }
            playing.effect.update(dt, environment);
        }
        self.playing.retain(|p| p.effect.alive());
    }

    /// Its particles' points, added to `out`.
    pub fn points(&self, environment: &Environment, out: &mut DrawList) {
        for effect in self.smoke.iter().chain(self.playing.iter().map(|p| &p.effect)) {
            effect.points(environment, out);
        }
    }

    /// Effects playing and particles alive.
    pub fn counts(&self) -> (usize, usize) {
        let effects = self.smoke.iter().chain(self.playing.iter().map(|p| &p.effect));
        effects.fold((0, 0), |(e, p), effect| (e + 1, p + effect.particle_count()))
    }

    /// Whether nothing plays.
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.smoke.is_empty() && self.playing.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::effects::vehicle_info::ExhaustEffect;

    /// A smoke record and a backfire's, played by the test list's effect.
    fn exhaust() -> Exhaust {
        let list = super::super::tests::looping_list(10.0);
        let rules = Arc::new(EffectRules::resolve(&list, &list.effects[0]));
        let effect = |key| ExhaustEffect { key, pt_fx_hash_name: 1, range: 30.0, scale: 1.0 };
        let smoke = ExhaustSmoke { effect: effect(1), cut_off_speed: 20.0, speed_evo: [0.0, 3.0], temp_evo: [20.0, 25.0], throttle_evo_on_gear_change: false };
        let record = VehicleExhaust { key: 9, smoke: Some(smoke), nitrous: None, ignition: None, engine_startup: None, engine_stall: None, misfire: None, backfire: Some(effect(2)), quick_shift: None };
        let rules = ExhaustRules::resolve(&record, |_| Some(Arc::clone(&rules)));
        let mut out = Exhaust::new(Arc::new(rules), 5);
        out.set_pipes(vec![Transform::at([0.0; 3]), Transform::at([1.0, 0.0, 0.0])]);
        out
    }

    fn run(exhaust: &mut Exhaust, seconds: f32, camera: [f32; 3]) {
        let environment = Environment { camera, ..Environment::default() };
        for _ in 0..(seconds * 30.0) as usize {
            exhaust.update(1.0 / 30.0, &environment);
        }
    }

    fn bone(name: &str, at: [f32; 3]) -> vg_content::skeleton::Bone {
        vg_content::skeleton::Bone { name: Some(name.into()), parent: None, at, turn: [0.0, 0.0, 0.0, 1.0] }
    }

    #[test]
    fn the_pipes_are_the_exhaust_bones_in_their_numbers_order() {
        let skeleton = Skeleton { bones: vec![bone("exhaust_2", [0.5, -2.0, 0.3]), bone("exhaust_pipe", [0.0; 3]), bone("chassis", [0.0; 3]), bone("exhaust", [-0.5, -2.0, 0.3])], signature: 0 };
        let pipes = pipes_of(&skeleton);
        assert_eq!(pipes.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["exhaust", "exhaust_2"]);
        let frame = transform_of(&pipes[1].1);
        assert_eq!(frame.position, [0.5, -2.0, 0.3]);
        assert_eq!(frame.axes, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    }

    #[test]
    fn the_smoke_plays_at_each_pipe_while_the_engine_runs() {
        let mut e = exhaust();
        run(&mut e, 0.5, [0.0; 3]);
        assert!(e.idle());
        e.set_engine(true);
        run(&mut e, 0.5, [0.0; 3]);
        assert_eq!(e.smoke.len(), 2);
        assert!(e.counts().1 > 0);
        e.set_engine(false);
        assert!(e.smoke.is_empty() && !e.playing.is_empty());
    }

    #[test]
    fn no_smoke_past_the_cut_off_speed_or_out_of_range() {
        let mut e = exhaust();
        e.set_engine(true);
        e.set_controls(Controls { forward_speed: 25.0, ..Controls::default() });
        run(&mut e, 0.2, [0.0; 3]);
        assert!(e.smoke.is_empty());
        e.set_controls(Controls::default());
        run(&mut e, 0.2, [100.0, 0.0, 0.0]);
        assert!(e.smoke.is_empty());
        run(&mut e, 0.2, [5.0, 0.0, 0.0]);
        assert_eq!(e.smoke.len(), 2);
    }

    #[test]
    fn the_smokes_evolutions_follow_the_controls() {
        let mut e = exhaust();
        e.set_engine(true);
        e.set_controls(Controls { throttle: -0.5, forward_speed: -1.5, air: 30.0, damage: 500.0, tunnel: true });
        run(&mut e, 0.1, [0.0; 3]);
        let smoke = &e.smoke[0];
        assert_eq!((smoke.evolution(THROTTLE), smoke.evolution(SPEED), smoke.evolution(TEMPERATURE)), (0.5, 0.5, 1.0));
        assert_eq!((smoke.evolution(DAMAGE), smoke.evolution(TUNNEL)), (0.5, 1.0));
        // The dump's generic car at idle: temp 0.6 at 23 degrees (feed 74 §4).
        assert!((share(MILD_AIR, [20.0, 25.0]) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn the_ignitions_sputter_fades_over_a_second() {
        let at = |age: f32| shot_evolutions(Some(Shot::Ignition), age, 1000.0);
        assert_eq!(at(0.0), [(SPUTTER, 1.0), (STRAIN, 1.0), (DAMAGE, 0.5)]);
        assert_eq!(at(0.5)[0], (SPUTTER, 0.5));
        assert_eq!(at(2.0)[1], (STRAIN, 0.0));
        assert!(shot_evolutions(Some(Shot::Nitrous), 0.0, 1000.0).is_empty());
        assert_eq!(shot_evolutions(Some(Shot::Misfire), 0.0, 500.0), [(MISFIRE, 1.0), (DAMAGE, 0.5)]);
    }

    #[test]
    fn a_shot_plays_at_each_pipe_where_the_record_names_it() {
        let mut e = exhaust();
        assert!(e.fire(Shot::Backfire));
        assert!(!e.fire(Shot::Nitrous));
        assert_eq!(e.playing.len(), 2);
        // Held past its time it is stopped, then done once its particles are.
        run(&mut e, SHOT_SECONDS + 3.0, [0.0; 3]);
        assert!(e.idle());
    }
}

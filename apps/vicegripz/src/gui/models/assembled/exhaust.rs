//! The assembled vehicle's exhaust: the effects its record of the
//! vehicles' effect info names (`vg_content::effects::vehicle_info`),
//! played by the CPU simulation (`crate::ptx::exhaust`) at the body's
//! exhaust bones and drawn by the sprite renderer.
//!
//! The pipes are the body skeleton's bones named `exhaust`, `exhaust_2`,
//! `exhaust_3`, ... (`ptx::exhaust::pipes_of`), each effect in its
//! bone's frame. Which record a vehicle plays is in model
//! data not read: the record keyed by the vehicle's own name where there
//! is one, else `CAR`'s (inferred); the panel steps through the others.
//!
//! The engine-damage effects the record names (`ptx::engine_damage`)
//! play at their bones of the body's skeleton (found by the hash of the
//! bone's name) as the damage slider passes their ranges; the bonnet is
//! taken as shut and the vehicle as standing (inferred: the view has no
//! open bonnet or speed).
//!
//! The sprites are lit by the timecycle's air, so the timecycle is read
//! into the view the first time the engine is started (the view is lit
//! by it from then on, as the World view is).
//!
//! Self-test steps: `engine:on|off`, `throttle:<0-1>`, `backfire`,
//! `nitrous`, `misfire`, `air:<degrees>`, `damage:<0-5000>`,
//! `exhaust-info:<NAME>` (the
//! record `VFXVEHICLEINFO_<NAME>`), `wait:<seconds>` (the next step held
//! while the effects play).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui;
use vg_content::assembly::{self, Matrix};
use vg_content::effects::vehicle_info::{self, VehicleEffectInfo};
use vg_content::skeleton::Skeleton;

use super::super::super::effect_assets::{self, EffectAssets, SpriteTextures};
use super::super::super::kit;
use super::super::super::world::timecycle::Timecycle;
use super::build::Kind;
use super::{Assembled, Context};
use crate::ptx::engine_damage::{DamageEffects, DamageState};
use crate::ptx::exhaust::{Controls, Exhaust, ExhaustRules, MILD_AIR, Shot, pipes_of, transform_of};
use crate::ptx::{DrawList, EffectRules, Environment, Transform};

/// The most engine damage the slider gives (the damage's scale, read).
const MOST_DAMAGE: f32 = 5000.0;
/// How often the simulation's cost is written to standard error.
const REPORT_EVERY: Duration = Duration::from_secs(5);
/// The record names offered by name in the panel: the classes the
/// title's code asks for (`vehicle_info::class`).
const CLASSES: [&str; 9] = [
    vehicle_info::class::CAR,
    vehicle_info::class::CAR_SPORTS,
    vehicle_info::class::CAR_ELECTRIC,
    vehicle_info::class::TRUCK,
    vehicle_info::class::VAN,
    vehicle_info::class::BUS,
    vehicle_info::class::TRACTOR,
    vehicle_info::class::MONSTER_TRUCK,
    vehicle_info::class::BICYCLE,
];

/// The exhaust's state in the Assembled view.
pub(super) struct ExhaustState {
    /// Whether the engine was ever started (the assets and the timecycle
    /// are read from then on).
    wanted: bool,
    loading: Option<Receiver<Option<EffectAssets>>>,
    assets: Option<Arc<EffectAssets>>,
    failed: bool,
    timecycle: Timecycle,
    resolved: HashMap<u32, Option<Arc<EffectRules>>>,
    sprites: SpriteTextures,
    /// The record chosen by hand (its key), else the vehicle's own or
    /// `CAR`'s.
    chosen: Option<u32>,
    /// The vehicle and record the exhaust plays for, and the exhaust.
    playing_for: Option<(String, u32)>,
    exhaust: Option<Exhaust>,
    /// The engine-damage effects, and each entry's frame in the body's
    /// space (its bone's moved by its offset; `None` where the body has
    /// not the bone), found for the vehicle numbered so.
    damage_effects: Option<DamageEffects>,
    damage_frames: Vec<Option<Matrix>>,
    damage_frames_for: Option<usize>,
    /// The pipes' bone frames in the body's space, and their names.
    pipes: Vec<(String, Matrix)>,
    pipes_for: Option<usize>,
    /// The controls: the engine, the throttle (0..1), the air's degrees,
    /// the engine's damage (0..5000).
    engine: bool,
    throttle: f32,
    air: f32,
    damage: f32,
    last: Option<Instant>,
    /// A `wait:` step holds the next until then.
    hold_until: Option<Instant>,
    /// A `freeze:<ms>` step arms the next shot fired: from it the
    /// effects play that many seconds more (`play_left`), then hold still
    /// (a one-shot's burst stays to be looked at) until `freeze:off`.
    freeze_next: Option<f32>,
    play_left: Option<f32>,
    spent: Duration,
    frames: u32,
    since: Option<Instant>,
}

impl Default for ExhaustState {
    fn default() -> ExhaustState {
        ExhaustState {
            wanted: false,
            loading: None,
            assets: None,
            failed: false,
            timecycle: Timecycle::default(),
            resolved: HashMap::new(),
            sprites: SpriteTextures::default(),
            chosen: None,
            playing_for: None,
            exhaust: None,
            damage_effects: None,
            damage_frames: Vec::new(),
            damage_frames_for: None,
            pipes: Vec::new(),
            pipes_for: None,
            engine: false,
            throttle: 0.0,
            air: MILD_AIR,
            damage: 0.0,
            last: None,
            hold_until: None,
            freeze_next: None,
            play_left: None,
            spent: Duration::ZERO,
            frames: 0,
            since: None,
        }
    }
}

/// The record's name where it is one of the classes or `vehicle`'s own,
/// else its key.
fn record_name(key: u32, vehicle: &str) -> String {
    std::iter::once(vehicle.to_ascii_uppercase())
        .chain(CLASSES.iter().map(|c| (*c).to_owned()))
        .find(|name| vehicle_info::info_key(name) == key)
        .unwrap_or_else(|| format!("{key:08x}"))
}

impl ExhaustState {
    /// Whether nothing is being read and every texture asked for has
    /// come: a picture can be taken.
    pub(super) fn settled(&self) -> bool {
        !self.wanted || self.failed || (self.assets.is_some() && self.timecycle.settled() && self.sprites.settled())
    }

    /// Whether a `wait:` step holds the next.
    pub(super) fn holding(&self) -> bool {
        self.hold_until.is_some_and(|until| Instant::now() < until)
    }

    fn poll_assets(&mut self, cx: &Context, ctx: &egui::Context) {
        if self.assets.is_some() || self.failed {
            return;
        }
        let loading = self.loading.get_or_insert_with(|| effect_assets::read(cx.root.to_path_buf(), cx.cache.to_path_buf(), ctx.clone()));
        let Ok(read) = loading.try_recv() else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        self.loading = None;
        match read {
            Some(assets) if assets.vehicles.is_some() => self.assets = Some(Arc::new(assets)),
            _ => self.failed = true,
        }
    }

    /// The record the vehicle `name` plays.
    fn record(&self, info: &VehicleEffectInfo, name: &str) -> Option<u32> {
        self.chosen.filter(|k| info.record(vehicle_info::VEHICLE_INFOS, *k).is_some()).or_else(|| info.for_vehicle(name, &[]))
    }

    /// Makes the exhaust anew where the vehicle or the record changed.
    fn keep_exhaust(&mut self, assets: &Arc<EffectAssets>, name: &str) {
        let Some(info) = assets.vehicles.as_ref() else {
            return;
        };
        let Some(key) = self.record(info, name) else {
            self.exhaust = None;
            return;
        };
        if self.playing_for.as_ref().is_some_and(|(n, k)| n == name && *k == key) {
            return;
        }
        self.playing_for = Some((name.to_owned(), key));
        self.keep_damage_effects(assets, info, name, key);
        let Some(record) = info.exhaust(key) else {
            eprintln!("exhaust: {name}: record {} names no exhaust", record_name(key, name));
            self.exhaust = None;
            return;
        };
        let resolved = &mut self.resolved;
        let rules = ExhaustRules::resolve(&record, |effect| effect_assets::rules_of(resolved, &assets.library, effect));
        for r in rules.all() {
            self.sprites.request_rules(&assets.textures, r);
        }
        let shots: Vec<String> = Shot::ALL.iter().filter_map(|s| rules.shot(*s).map(|p| format!("{} {:08x}", s.name(), p.effect.pt_fx_hash_name))).collect();
        eprintln!("exhaust: {name} plays record {} (exhaust {:08x}): smoke {}, shots {shots:?}; {} pipes", record_name(key, name), record.key, rules.smoke.is_some(), self.pipes.len());
        let mut exhaust = Exhaust::new(Arc::new(rules), vehicle_info::info_key(name));
        exhaust.set_engine(self.engine);
        self.exhaust = Some(exhaust);
    }

    /// Makes the engine-damage effects of record `key` for vehicle `name`.
    fn keep_damage_effects(&mut self, assets: &EffectAssets, info: &VehicleEffectInfo, name: &str, key: u32) {
        self.damage_frames_for = None;
        let Some(damage) = info.engine_damage(key) else {
            eprintln!("exhaust: {name}: record {} names no engine damage", record_name(key, name));
            self.damage_effects = None;
            return;
        };
        let resolved = &mut self.resolved;
        let effects = DamageEffects::new(&damage, vehicle_info::info_key(name), |effect| effect_assets::rules_of(resolved, &assets.library, effect));
        for r in effects.all_rules() {
            self.sprites.request_rules(&assets.textures, r);
        }
        eprintln!("exhaust: {name}: engine damage {:08x}: {} entries, {} with sprites", damage.key, damage.entries.len(), effects.entries().count());
        self.damage_effects = Some(effects);
    }

    /// Finds the damage entries' frames on `skeleton` where not found for
    /// vehicle `vehicle` yet.
    fn keep_damage_frames(&mut self, skeleton: Option<&Skeleton>, vehicle: Option<usize>, name: &str) {
        let (Some(effects), Some(skeleton)) = (self.damage_effects.as_ref(), skeleton) else {
            return;
        };
        if self.damage_frames_for == vehicle && self.damage_frames.len() == effects.entries().count() {
            return;
        }
        self.damage_frames = effects.entries().map(|e| bone_frame(skeleton, e.attach_bone, e.offset)).collect();
        self.damage_frames_for = vehicle;
        let missing: Vec<String> = effects.entries().zip(&self.damage_frames).filter(|(_, f)| f.is_none()).map(|(e, _)| format!("{:08x}", e.attach_bone)).collect();
        eprintln!("exhaust: {name}: engine damage bones: {} found, missing {missing:?}", self.damage_frames.len() - missing.len());
    }

    /// The step `dt` the effects play this frame, cut to what a
    /// `freeze:` step leaves.
    fn frozen_step(&mut self, dt: f32) -> f32 {
        let Some(left) = self.play_left.as_mut() else {
            return dt;
        };
        let step = dt.min(*left);
        *left -= step;
        step
    }

    /// Adds a frame's simulation time; writes the mean when it is time.
    fn note(&mut self, spent: Duration, points: usize) {
        self.spent += spent;
        self.frames += 1;
        let since = *self.since.get_or_insert_with(Instant::now);
        if since.elapsed() < REPORT_EVERY {
            return;
        }
        let (effects, particles) = self.exhaust.as_ref().map_or((0, 0), Exhaust::counts);
        let (damage, damage_particles) = self.damage_effects.as_ref().map_or((0, 0), DamageEffects::counts);
        eprintln!(
            "exhaust: {effects} effects, {particles} particles, {damage} engine-damage effects, {damage_particles} particles, {points} points; CPU simulation and points {:.3} ms a frame over {} frames",
            self.spent.as_secs_f64() * 1e3 / f64::from(self.frames.max(1)),
            self.frames
        );
        (self.spent, self.frames, self.since) = (Duration::ZERO, 0, Some(Instant::now()));
    }
}

impl Assembled {
    /// The body's skeleton and its frame in the assembly.
    fn body_skeleton(&self) -> Option<(&Skeleton, Matrix)> {
        let body = self.pieces.iter().find(|p| p.placed.role == assembly::Role::Body)?;
        Some((body.skeleton.as_ref()?, body.placed.matrix))
    }

    /// Once a frame: reads what the exhaust needs once the engine was
    /// started, plays it on and hands the view its points.
    pub(super) fn exhaust_tick(&mut self, cx: &Context, ctx: &egui::Context) {
        if self.kind != Kind::Vehicle || !self.exhaust.wanted {
            self.view.particles = None;
            return;
        }
        self.exhaust.timecycle.feed(&mut self.view, (cx.root, cx.cache), None, ctx);
        self.exhaust.poll_assets(cx, ctx);
        let (Some(assets), Some(name)) = (self.exhaust.assets.clone(), self.current_name()) else {
            return;
        };
        if self.exhaust.pipes_for != self.vehicle || self.exhaust.pipes.is_empty() {
            self.exhaust.pipes = self.body_skeleton().map(|(s, _)| pipes_of(s)).unwrap_or_default();
            self.exhaust.pipes_for = self.vehicle.filter(|_| !self.pieces.is_empty());
            if self.exhaust.pipes_for.is_some() {
                let names: Vec<&str> = self.exhaust.pipes.iter().map(|(n, _)| n.as_str()).collect();
                eprintln!("exhaust: {name}: exhaust bones {names:?}");
            }
        }
        self.exhaust.keep_exhaust(&assets, &name);
        let vehicle = self.vehicle.filter(|_| !self.pieces.is_empty());
        // The body's skeleton, borrowed beside the exhaust's state.
        let skeleton = self.pieces.iter().find(|p| p.placed.role == assembly::Role::Body).and_then(|body| body.skeleton.as_ref());
        self.exhaust.keep_damage_frames(skeleton, vehicle, &name);
        self.exhaust.sprites.poll(&self.view);
        self.play_exhaust();
        ctx.request_repaint();
    }

    /// Plays the exhaust on by the time since the last frame (at most a
    /// tenth of a second), at the pipes where the assembly stands.
    fn play_exhaust(&mut self) {
        let now = Instant::now();
        let dt = self.exhaust.last.map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.1));
        self.exhaust.last = Some(now);
        let dt = self.exhaust.frozen_step(dt);
        let whole = match self.body_skeleton() {
            Some((_, body)) => assembly::mul(&self.turn(), &body),
            None => self.turn(),
        };
        let pipes: Vec<Transform> = self.exhaust.pipes.iter().map(|(_, m)| transform_of(&assembly::mul(&whole, m))).collect();
        let environment = Environment { wind: self.view.wind_table(), camera: self.view.camera().eye };
        let damage_frames: Vec<Option<Transform>> = self.exhaust.damage_frames.iter().map(|f| f.map(|m| transform_of(&assembly::mul(&whole, &m)))).collect();
        let state = &mut self.exhaust;
        let mut list = DrawList::default();
        if let Some(exhaust) = state.exhaust.as_mut() {
            exhaust.set_pipes(pipes);
            exhaust.set_engine(state.engine);
            exhaust.set_controls(Controls { throttle: state.throttle, air: state.air, damage: state.damage, ..Controls::default() });
            exhaust.update(dt, &environment);
            exhaust.points(&environment, &mut list);
        }
        if let Some(effects) = state.damage_effects.as_mut() {
            effects.update(&DamageState { damage: state.damage, panel_ratio: 0.0, speed: 0.0 }, &damage_frames, dt, &environment);
            effects.points(&environment, &mut list);
        }
        let points = list.points.len();
        state.note(now.elapsed(), points);
        self.view.particles = (points > 0).then(|| Arc::new(list));
    }

    /// Plays `shot` now; a note where the record has none.
    fn fire_shot(&mut self, shot: Shot) {
        self.exhaust.wanted = true;
        let fired = self.exhaust.exhaust.as_mut().is_some_and(|e| e.fire(shot));
        if let Some(seconds) = self.exhaust.freeze_next.take().filter(|_| fired) {
            self.exhaust.play_left = Some(seconds);
        }
        if !fired {
            self.message = format!("The exhaust record names no {} effect (or it is not read yet).", shot.name());
        }
    }

    /// The panel's Exhaust section.
    pub(super) fn exhaust_controls(&mut self, ui: &mut egui::Ui) {
        kit::section(ui, "asm-exhaust", "Exhaust", "", true, |ui| {
            let state = &mut self.exhaust;
            if state.failed {
                kit::note(ui, "The vehicles' effect info is read through the native tables: set VG_RPF9_WORKSPACE.");
                return;
            }
            kit::note(ui, "The effects the vehicle's effect info names, at its exhaust bones. Their sprites are lit by the timecycle, read into the view when the engine first starts.");
            ui.horizontal(|ui| {
                if kit::toggle(ui, &mut state.engine, kit::glyph::PLAY, "Engine", "The engine running: its start-up and ignition play once, then the smoke loops") && state.engine {
                    state.wanted = true;
                }
                kit::label(ui, "Throttle");
                ui.add(egui::Slider::new(&mut state.throttle, 0.0..=1.0).fixed_decimals(2)).on_hover_text("The smoke's throttle evolution");
            });
            ui.horizontal(|ui| {
                kit::label(ui, "Air");
                ui.add(egui::Slider::new(&mut state.air, -10.0..=40.0).suffix(" °C").fixed_decimals(0))
                    .on_hover_text("The air's temperature: the smoke's temperature evolution runs over the record's range");
            });
            ui.horizontal(|ui| {
                kit::label(ui, "Engine damage");
                ui.add(egui::Slider::new(&mut state.damage, 0.0..=MOST_DAMAGE).fixed_decimals(0)).on_hover_text(
                    "The engine's damage: the smoke's evolution runs over 0..1000, the ignition's over 0..2000; the record's engine-damage effects play within their ranges (the bonnet shut, the vehicle standing)",
                );
            });
            self.exhaust_record_row(ui);
        });
        ui.horizontal(|ui| {
            for shot in [Shot::Backfire, Shot::Nitrous, Shot::Misfire] {
                let named = self.exhaust.exhaust.as_ref().is_some_and(|e| e.rules().shot(shot).is_some());
                if kit::button_enabled(ui, named, kit::glyph::GO, shot.name(), "Plays the effect once at each pipe").clicked() {
                    self.fire_shot(shot);
                }
            }
        });
    }

    /// The record played, stepped through the info's vehicle records.
    fn exhaust_record_row(&mut self, ui: &mut egui::Ui) {
        let state = &mut self.exhaust;
        let Some(info) = state.assets.as_ref().and_then(|a| a.vehicles.as_ref()) else {
            return;
        };
        let keys = info.vehicle_keys();
        let Some((name, key)) = state.playing_for.clone() else {
            return;
        };
        let mut at = keys.iter().position(|k| *k == key);
        kit::label(ui, &format!("Record {} of {}; {} pipes", record_name(key, &name), keys.len(), state.pipes.len()));
        if Assembled::stepper(ui, "assembled-exhaust-record", &mut at, keys.len(), false, |k| record_name(keys[k], &name)) {
            state.chosen = at.map(|k| keys[k]);
        }
    }

    /// The self-test's exhaust steps; whether `what` was one. (A flat
    /// match over the step names: its branch count is its shape.)
    pub(super) fn exhaust_step(&mut self, what: &str, value: &str) -> bool {
        match what {
            "engine" => {
                self.exhaust.engine = value != "off";
                self.exhaust.wanted |= self.exhaust.engine;
            }
            "throttle" => self.exhaust.throttle = value.parse::<f32>().unwrap_or(0.0).clamp(0.0, 1.0),
            "air" => self.exhaust.air = value.parse().unwrap_or(MILD_AIR),
            "damage" => self.exhaust.damage = value.parse::<f32>().unwrap_or(0.0).clamp(0.0, MOST_DAMAGE),
            "backfire" => self.fire_shot(Shot::Backfire),
            "nitrous" => self.fire_shot(Shot::Nitrous),
            "misfire" => self.fire_shot(Shot::Misfire),
            "exhaust-info" => self.exhaust.chosen = Some(vehicle_info::info_key(value)),
            "freeze" => {
                self.exhaust.freeze_next = (value != "off").then(|| value.parse::<f32>().unwrap_or(0.0).max(0.0) / 1000.0);
                self.exhaust.play_left = None;
            }
            "wait" => self.exhaust.hold_until = Some(Instant::now() + Duration::from_secs_f32(value.parse::<f32>().unwrap_or(1.0).max(0.0))),
            _ => return false,
        }
        true
    }
}

/// The frame of the bone of `skeleton` whose name hashes (in lower
/// case) to `bone`, moved by `offset` in its own frame.
fn bone_frame(skeleton: &Skeleton, bone: u32, offset: [f32; 3]) -> Option<Matrix> {
    let found = skeleton.bones.iter().find(|b| b.name.as_deref().is_some_and(|n| vg_content::schema::hash_lower(n) == bone))?;
    let mut m = found.matrix();
    for row in &mut m {
        row[3] += row[0] * offset[0] + row[1] * offset[1] + row[2] * offset[2];
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_freeze_plays_its_milliseconds_then_holds_still() {
        let mut state = ExhaustState { play_left: Some(0.05), ..ExhaustState::default() };
        assert_eq!(state.frozen_step(0.03), 0.03);
        assert!((state.frozen_step(0.03) - 0.02).abs() < 1e-6);
        assert_eq!(state.frozen_step(0.03), 0.0);
        state.play_left = None;
        assert_eq!(state.frozen_step(0.03), 0.03);
    }

    #[test]
    fn a_record_is_named_by_its_class_or_the_vehicle() {
        assert_eq!(record_name(vehicle_info::info_key("CAR_SPORTS"), "zentorno"), "CAR_SPORTS");
        assert_eq!(record_name(vehicle_info::info_key("ZENTORNO"), "zentorno"), "ZENTORNO");
        assert_eq!(record_name(0x1234_5678, "zentorno"), "12345678");
    }

    #[test]
    fn a_damage_entry_stands_at_its_bone_moved_in_the_bones_frame() {
        use vg_content::skeleton::Bone;
        // A quarter turn about z: the bone's x is the model's y.
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let bone = |name: &str, at| Bone { name: Some(name.to_owned()), parent: None, at, turn: [0.0, 0.0, half, half] };
        let skeleton = Skeleton { bones: vec![bone("chassis", [0.0; 3]), bone("Engine", [0.0, 1.5, 0.5])], signature: 0 };
        let frame = bone_frame(&skeleton, vg_content::schema::hash_lower("engine"), [0.3, 0.0, 0.1]).expect("the engine bone");
        let at = [frame[0][3], frame[1][3], frame[2][3]];
        assert!((at[0] - 0.0).abs() < 1e-5 && (at[1] - 1.8).abs() < 1e-5 && (at[2] - 0.6).abs() < 1e-5, "{at:?}");
        assert!(bone_frame(&skeleton, vg_content::schema::hash_lower("radiator"), [0.0; 3]).is_none());
    }
}

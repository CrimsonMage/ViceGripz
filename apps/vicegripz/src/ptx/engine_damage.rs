//! A vehicle's engine-damage effects: the smoke, fire, sparks and leaks
//! its record of the vehicles' effect info names
//! (`vg_content::effects::vehicle_info::EngineDamage`), each played at
//! its bone with its offset while the engine's damage lies within the
//! entry's range, as the evaluator's feed on the vehicles' effects (§2b)
//! reads the title's per-frame driver.
//!
//! Read: an entry plays while `start <= damage < end`, the panel's open
//! ratio lies within `ptFxPanelRatioRangeMin..Max`, the vehicle drew it
//! by `ptFxProbability` and the eye is within `ptFxRange`; `start` and
//! `end` are drawn once per vehicle within their min..max; its
//! evolutions are `damage` = ramp(damage, `ptFxDamageEvoMin`, `Max`),
//! `speed` = ramp(|v|, `ptFxSpeedEvoMin`, `Max`) and `panel` =
//! ramp(panel ratio, `ptFxPanelEvoMin`, `Max`); every scale is capped at
//! 50; it stands at its bone's frame moved by `ptFxAttachBoneOffset` in
//! that frame.
//!
//! Inferred: the comparisons' exact ends; the draws (a hash of the
//! vehicle's seed and the entry's number: the title's generator is not
//! traced). Not played: the event modes (`ptFxTriggerMode` other than 0:
//! a radiator pop, the bonnet opening or shutting, the explosion), the
//! entries that wait for the zone's fire or a timer (word 20), and the
//! evolutions of fire, deformation and the second damage zone, whose
//! sources the viewer does not have.
//!
//! Pure simulation over `crate::ptx`: no GPU, window or app state.

use std::sync::Arc;

use vg_content::effects::vehicle_info::{DamageEntry, EngineDamage};
use vg_content::schema::hash_lower;

use super::exhaust::{DAMAGE, SPEED};
use super::random::{bias, lerp};
use super::{DrawList, EffectInstance, EffectRules, Environment, Transform};

/// The panel evolution, by the hash of its name.
pub const PANEL: u32 = hash_lower("panel");
/// The largest scale an effect plays at (read).
const MOST_SCALE: f32 = 50.0;
/// Salts of the per-vehicle draws (ours).
const SALT_START: u32 = 1;
const SALT_END: u32 = 2;
const SALT_PROBABILITY: u32 = 3;

/// What drives the damage effects each frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DamageState {
    /// The engine zone's damage (0 healthy, ~5000 wrecked).
    pub damage: f32,
    /// How far the bonnet is open (0 shut, 1 open).
    pub panel_ratio: f32,
    /// The vehicle's speed (metres a second).
    pub speed: f32,
}

/// An entry with its rules and its vehicle's draws.
#[derive(Debug, Clone)]
struct Slot {
    entry: DamageEntry,
    rules: Arc<EffectRules>,
    start: f32,
    end: f32,
    drawn: bool,
}

/// `value` within `low..high` as 0..1 (0 where the range is empty).
fn share(value: f32, [low, high]: [f32; 2]) -> f32 {
    if high > low { ((value - low) / (high - low)).clamp(0.0, 1.0) } else { 0.0 }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

impl Slot {
    /// Whether its entry plays under `state`, the eye at `camera` and the
    /// entry standing at `at`.
    fn wanted(&self, state: &DamageState, at: [f32; 3], camera: [f32; 3]) -> bool {
        let p = &self.entry.params;
        let continuous = p.trigger_mode == 0 && p.condition == 0;
        let in_range = self.start <= state.damage && state.damage < self.end;
        let panel = p.panel_ratio[0] <= state.panel_ratio && state.panel_ratio <= p.panel_ratio[1];
        let near = self.entry.range <= 0.0 || distance(at, camera) <= self.entry.range;
        continuous && self.drawn && in_range && panel && near
    }

    /// Its evolutions under `state`.
    fn evolutions(&self, state: &DamageState) -> [(u32, f32); 3] {
        let p = &self.entry.params;
        [(DAMAGE, share(state.damage, p.damage_evo)), (SPEED, share(state.speed, p.speed_evo)), (PANEL, share(state.panel_ratio, p.panel_evo))]
    }
}

/// A vehicle's engine-damage effects playing.
#[derive(Debug, Clone, Default)]
pub struct DamageEffects {
    slots: Vec<Slot>,
    /// Each slot's effect while it plays.
    playing: Vec<Option<EffectInstance>>,
    /// The effects stopped, living out their particles.
    retired: Vec<EffectInstance>,
    seed: u32,
}

impl DamageEffects {
    /// The effects of `damage` whose rules `rules_of` finds (by the
    /// effect's key), drawn for the vehicle seeded `seed`.
    pub fn new(damage: &EngineDamage, seed: u32, mut rules_of: impl FnMut(u32) -> Option<Arc<EffectRules>>) -> DamageEffects {
        let slots: Vec<Slot> = damage
            .entries
            .iter()
            .enumerate()
            .filter_map(|(k, entry)| {
                let rules = rules_of(entry.pt_fx_hash_name)?;
                let draw = |salt: u32| bias(seed ^ (k as u32).wrapping_mul(0x9e37_79b9), salt);
                let p = &entry.params;
                Some(Slot { entry: *entry, rules, start: lerp(p.start[0], p.start[1], draw(SALT_START)), end: lerp(p.end[0], p.end[1], draw(SALT_END)), drawn: draw(SALT_PROBABILITY) < p.probability })
            })
            .collect();
        let playing = vec![None; slots.len()];
        DamageEffects { slots, playing, retired: Vec::new(), seed }
    }

    /// The entries played (with rules), in order: each wants a frame
    /// from the caller.
    pub fn entries(&self) -> impl Iterator<Item = &DamageEntry> {
        self.slots.iter().map(|s| &s.entry)
    }

    /// Every effect's rules (to ask for their textures).
    pub fn all_rules(&self) -> impl Iterator<Item = &Arc<EffectRules>> {
        self.slots.iter().map(|s| &s.rules)
    }

    /// Runs it `dt` seconds on under `state`, each entry at `frames`'
    /// transform (its bone's frame moved by its offset, in the world;
    /// `None` where the vehicle has not its bone).
    pub fn update(&mut self, state: &DamageState, frames: &[Option<Transform>], dt: f32, environment: &Environment) {
        for (k, slot) in self.slots.iter().enumerate() {
            let at = frames.get(k).copied().flatten();
            let wanted = at.is_some_and(|t| slot.wanted(state, t.position, environment.camera));
            let playing = &mut self.playing[k];
            match (wanted, playing.as_mut(), at) {
                (true, Some(effect), Some(t)) => effect.set_transform(t),
                (true, None, Some(t)) => {
                    let seed = self.seed ^ (k as u32 + 1).wrapping_mul(0x85eb_ca6b);
                    *playing = Some(EffectInstance::scaled(Arc::clone(&slot.rules), t, seed, slot.entry.scale.clamp(0.0, MOST_SCALE)));
                }
                _ => {
                    if let Some(mut effect) = playing.take() {
                        effect.stop();
                        self.retired.push(effect);
                    }
                }
            }
            if let Some(effect) = playing.as_mut() {
                for (name, value) in slot.evolutions(state) {
                    effect.set_evolution(name, value);
                }
            }
        }
        for effect in self.playing.iter_mut().flatten().chain(&mut self.retired) {
            effect.update(dt, environment);
        }
        self.retired.retain(EffectInstance::alive);
    }

    /// Its particles' points, added to `out`.
    pub fn points(&self, environment: &Environment, out: &mut DrawList) {
        for effect in self.playing.iter().flatten().chain(&self.retired) {
            effect.points(environment, out);
        }
    }

    /// Effects playing (not counting those living out their particles)
    /// and particles alive.
    pub fn counts(&self) -> (usize, usize) {
        let playing = self.playing.iter().flatten().count();
        let particles = self.playing.iter().flatten().chain(&self.retired).map(EffectInstance::particle_count).sum();
        (playing, particles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::effects::vehicle_info::DamageParams;

    fn params(start: [f32; 2], end: [f32; 2]) -> DamageParams {
        DamageParams {
            category: 6,
            trigger_mode: 0,
            probability: 1.0,
            start,
            end,
            panel_ratio: [0.0, 0.2],
            speed_evo: [0.0, 15.0],
            damage_evo: [100.0, 600.0],
            panel_evo: [0.0, 0.0],
            condition: 0,
            condition_seconds: 0.0,
        }
    }

    fn effects(entries: Vec<DamageParams>) -> DamageEffects {
        let list = super::super::tests::looping_list(10.0);
        let rules = Arc::new(EffectRules::resolve(&list, &list.effects[0]));
        let entries = entries.into_iter().map(|params| DamageEntry { pt_fx_hash_name: 1, attach_bone: 2, offset: [0.0; 3], range: 80.0, scale: 1.0, params }).collect();
        DamageEffects::new(&EngineDamage { key: 1, has_panel: true, entries }, 7, |_| Some(Arc::clone(&rules)))
    }

    fn run(e: &mut DamageEffects, damage: f32, panel_ratio: f32) -> usize {
        let environment = Environment { camera: [0.0, 0.0, 10.0], ..Environment::default() };
        let frames = vec![Some(Transform::at([0.0; 3])); e.slots.len()];
        e.update(&DamageState { damage, panel_ratio, speed: 0.0 }, &frames, 0.1, &environment);
        e.counts().0
    }

    #[test]
    fn an_entry_plays_within_its_damage_range_and_panel_ratio() {
        let mut e = effects(vec![params([100.0, 100.0], [1000.0, 1000.0])]);
        assert_eq!(run(&mut e, 50.0, 0.0), 0, "below the start");
        assert_eq!(run(&mut e, 400.0, 0.0), 1, "within the range, the bonnet shut");
        assert_eq!(run(&mut e, 400.0, 0.5), 0, "the bonnet open past the entry's ratio");
        assert_eq!(run(&mut e, 1000.0, 0.0), 0, "at the end");
    }

    #[test]
    fn the_damage_evolution_runs_over_the_entrys_range() {
        let mut e = effects(vec![params([0.0, 0.0], [5000.0, 5000.0])]);
        run(&mut e, 350.0, 0.0);
        let effect = e.playing[0].as_ref().expect("playing");
        assert!((effect.evolution(DAMAGE) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn the_thresholds_are_drawn_within_their_ranges_and_events_wait() {
        let mut event = params([100.0, 120.0], [1000.0, 1000.0]);
        event.trigger_mode = 2;
        let e = effects(vec![params([100.0, 120.0], [2800.0, 3200.0]), event]);
        let slot = &e.slots[0];
        assert!((100.0..=120.0).contains(&slot.start) && (2800.0..=3200.0).contains(&slot.end));
        let mut e = e;
        assert_eq!(run(&mut e, 500.0, 0.0), 1, "the event mode's entry is not played");
    }

    #[test]
    fn an_entry_without_its_bone_does_not_play() {
        let mut e = effects(vec![params([0.0, 0.0], [5000.0, 5000.0])]);
        let environment = Environment::default();
        e.update(&DamageState { damage: 400.0, panel_ratio: 0.0, speed: 0.0 }, &[None], 0.1, &environment);
        assert_eq!(e.counts().0, 0);
    }
}

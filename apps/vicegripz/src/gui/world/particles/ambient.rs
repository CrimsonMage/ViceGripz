//! The ambient effects the world places (steam from vents, fires, moths
//! about lamps: `vg_content::effects::ambient_in_region`): read for the
//! region when it loads, and played while the camera is within an
//! effect's culling distance and the hour is one it shows at.
//!
//! The records of every archive (`ParticleExtensions::of_world`, half a
//! minute the first time, then from its cache file) are read once on a
//! thread. Placing a region's effects takes a couple of milliseconds and
//! is done when the region changes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use vg_content::effects::{EntityInfo, ParticleExtensions, PlacedEffect, Source};
use vg_content::world::World;

use crate::gui::world::Data;
use crate::ptx::{DrawList, EffectInstance, EffectRules, Environment, Transform, random};

/// How often the effects to play are chosen again.
const CHOOSE_EVERY: Duration = Duration::from_millis(250);
/// The distance an effect plays within where neither its entry nor its
/// rule gives one (metres). (inferred)
const DEFAULT_REACH: f32 = 50.0;

/// The ambient effects of the loaded region and those playing.
#[derive(Default)]
pub(super) struct Ambient {
    reading: Option<Receiver<Option<ParticleExtensions>>>,
    extensions: Option<Arc<ParticleExtensions>>,
    /// The records could not be read: no ambient effects.
    failed: bool,
    /// The region placed, and its effects (those drawn as the world's
    /// placements are).
    region: Option<([f32; 2], f32)>,
    placed: Vec<PlacedEffect>,
    /// Playing, by number in `placed`; those whose loops ran out.
    playing: HashMap<usize, EffectInstance>,
    finished: HashSet<usize>,
    chosen_at: Option<Instant>,
}

impl Ambient {
    /// Whether the records are read (or could not be).
    pub(super) fn settled(&self) -> bool {
        self.failed || self.extensions.is_some()
    }

    /// Effects playing and their particles.
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.playing.len(), self.playing.values().map(EffectInstance::particle_count).sum())
    }

    /// Reads the records on a thread the first time; places the effects
    /// of `circle` with `info` when it is a region not placed yet.
    pub(super) fn feed(&mut self, data: &Arc<Data>, cache: &Path, info: &EntityInfo, circle: ([f32; 2], f32), ctx: &egui::Context) {
        if self.failed {
            return;
        }
        if self.extensions.is_none() {
            let reading = self.reading.get_or_insert_with(|| read(Arc::clone(data), cache.to_path_buf(), ctx.clone()));
            match reading.try_recv() {
                Ok(Some(extensions)) => self.extensions = Some(Arc::new(extensions)),
                Ok(None) => self.failed = true,
                Err(_) => return,
            }
            self.reading = None;
        }
        let Some(extensions) = &self.extensions else {
            return;
        };
        if self.region == Some(circle) {
            return;
        }
        let started = Instant::now();
        let mut placed = vg_content::effects::ambient_in_region(&data.world, extensions, info, circle.0, circle.1);
        placed.retain(|effect| effect.effect != 0 && drawn(&data.world, effect));
        eprintln!("particles: {} ambient effects in the region, placed in {:.2} ms", placed.len(), started.elapsed().as_secs_f64() * 1e3);
        (self.placed, self.region) = (placed, Some(circle));
        self.playing.clear();
        self.finished.clear();
        self.chosen_at = None;
    }

    /// Starts the effects near enough `camera` at `hour` and stops those
    /// no longer, every [`CHOOSE_EVERY`]; `rules` resolves an effect key
    /// (`None` where it plays nothing). The rules of the effects started.
    pub(super) fn choose(&mut self, camera: [f32; 3], hour: f32, mut rules: impl FnMut(u32) -> Option<Arc<EffectRules>>) -> Vec<Arc<EffectRules>> {
        if self.chosen_at.is_some_and(|at| at.elapsed() < CHOOSE_EVERY) {
            return Vec::new();
        }
        self.chosen_at = Some(Instant::now());
        let mut started = Vec::new();
        for (number, effect) in self.placed.iter().enumerate() {
            let share = hour_share(hour, effect.fade_hours);
            let Some(effect_rules) = (share > 0.0 && within_reach(effect, camera) && chosen(number, effect.probability)).then(|| rules(effect.effect)).flatten() else {
                self.playing.remove(&number);
                continue;
            };
            if self.finished.contains(&number) {
                continue;
            }
            let instance = self.playing.entry(number).or_insert_with(|| {
                started.push(Arc::clone(&effect_rules));
                EffectInstance::scaled(effect_rules, frame(effect), number as u32, effect.scale)
            });
            instance.set_fade(share);
        }
        started
    }

    /// Plays them `dt` seconds on; those finished are not started again
    /// until the region changes.
    pub(super) fn update(&mut self, dt: f32, environment: &Environment) {
        for instance in self.playing.values_mut() {
            instance.update(dt, environment);
        }
        let finished: Vec<usize> = self.playing.iter().filter(|(_, i)| !i.alive()).map(|(&n, _)| n).collect();
        for number in finished {
            self.playing.remove(&number);
            self.finished.insert(number);
        }
    }

    /// Their points, added to `out`.
    pub(super) fn points(&self, environment: &Environment, out: &mut DrawList) {
        for instance in self.playing.values() {
            instance.points(environment, out);
        }
    }
}

/// Whether a placed effect's owner is drawn as the world's placements
/// are: of the finest level of detail (0, or 5 for one without a
/// stand-in), and of an interior's optional set only where the set is
/// shown. (inferred: the coarser levels stand in for the same models, so
/// their effects would repeat)
fn drawn(world: &World, effect: &PlacedEffect) -> bool {
    let placement = match effect.source {
        Source::Archetype { placement, .. } | Source::InteriorEntity { placement, .. } => world.index.placements.get(placement as usize),
        Source::Interior { .. } | Source::Entity { .. } => return true,
    };
    placement.is_some_and(|p| matches!(p.level, 0 | 5) && world.set_shown(p))
}

/// Whether the camera is within the effect's culling distance (its
/// entry's; [`DEFAULT_REACH`] without).
fn within_reach(effect: &PlacedEffect, camera: [f32; 3]) -> bool {
    let reach = if effect.culling_distance > 0.0 { effect.culling_distance } else { DEFAULT_REACH };
    let p = effect.position();
    (0..3).map(|k| (p[k] - camera[k]).powi(2)).sum::<f32>() <= reach * reach
}

/// Whether placed effect number `number` plays by its probability (0 to
/// 100): a fixed pick per placement, so it does not flicker. (inferred:
/// 0 and below taken as always)
fn chosen(number: usize, probability: i32) -> bool {
    probability <= 0 || probability >= 100 || random::bias(number as u32, 0x0b5e_55ed) * 100.0 < probability as f32
}

/// How much of an effect shows at `hour` by its fade hours (fade in from,
/// to; fade out from, to), wrapping past midnight; all zero for always.
/// (inferred: the entry's four hours read as two fades)
pub(super) fn hour_share(hour: f32, fade_hours: [f32; 4]) -> f32 {
    if fade_hours.iter().all(|&h| h == 0.0) {
        return 1.0;
    }
    let [in_from, in_to, out_from, out_to] = fade_hours;
    let after = |from: f32, h: f32| (h - from).rem_euclid(24.0);
    let since = after(in_from, hour);
    let (rising, full, falling) = (after(in_from, in_to), after(in_from, out_from), after(in_from, out_to));
    if since < rising {
        since / rising
    } else if since <= full {
        1.0
    } else if since < falling {
        1.0 - (since - full) / (falling - full)
    } else {
        0.0
    }
}

/// The effect's frame: its place, and its axes at unit length (its
/// owner's scale is left out). (inferred)
fn frame(effect: &PlacedEffect) -> Transform {
    let m = effect.transform;
    let axis = |k: usize| crate::ptx::rules::normalised([m[0][k], m[1][k], m[2][k]]);
    Transform { position: effect.position(), axes: [axis(0), axis(1), axis(2)] }
}

/// Reads the records of the world's archives on a thread.
fn read(data: Arc<Data>, cache: PathBuf, ctx: egui::Context) -> Receiver<Option<ParticleExtensions>> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let started = Instant::now();
        let read = ParticleExtensions::of_world(&cache, &data.archives).map_err(|e| eprintln!("particles: the effect records: {e}")).ok();
        if let Some(extensions) = &read {
            let [archetypes, entities, interior] = extensions.counts();
            eprintln!("particles: effect records of {archetypes} archetypes, {entities} entities, {interior} interiors' entities read in {:.1} s", started.elapsed().as_secs_f64());
        }
        let _ = send.send(read);
        ctx.request_repaint();
    });
    receive
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_fade_in_and_out_across_midnight() {
        let night = [20.0, 21.0, 5.0, 6.0];
        assert_eq!(hour_share(12.0, night), 0.0);
        assert_eq!(hour_share(23.0, night), 1.0);
        assert_eq!(hour_share(2.0, night), 1.0);
        assert!((hour_share(20.5, night) - 0.5).abs() < 1e-5);
        assert!((hour_share(5.5, night) - 0.5).abs() < 1e-5);
        assert_eq!(hour_share(12.0, [0.0; 4]), 1.0);
    }

    #[test]
    fn a_probability_keeps_its_share() {
        let kept = (0..10_000).filter(|&n| chosen(n, 30)).count();
        assert!((2_700..3_300).contains(&kept), "{kept}");
        assert!(chosen(5, 100) && chosen(5, 0));
    }
}

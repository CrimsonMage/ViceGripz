//! The traffic's exhausts in the World view: every parked and driving
//! vehicle within its smoke's range of the eye idles its exhaust
//! (`crate::ptx::exhaust`) at its exhaust bones. That parked vehicles
//! idle at all, and that the traffic runs at no throttle, are inferred
//! (the title starts and stops engines by what its drivers do, not
//! read); the range is the smoke record's `ptFxRange` (read).
//!
//! The traffic hands its vehicles each frame ([`Source`]); a vehicle's
//! record is the one keyed by its name, else `CAR`'s (inferred, as in
//! the Assembled view).

use std::collections::HashMap;
use std::sync::Arc;

use vg_content::assembly::{self, Matrix};

use crate::gui::effect_assets::{self, EffectAssets, SpriteTextures};
use crate::ptx::exhaust::{Controls, Exhaust, ExhaustRules, transform_of};
use crate::ptx::{DrawList, EffectRules, Environment};

/// How far past its smoke's range a vehicle's exhaust is kept (a share
/// of the range), so that one at the edge does not start and stop.
const KEEP: f32 = 1.25;

/// A vehicle of the traffic: a key that stays its own while it is
/// there, its name, its frame in the world, its pipes' frames in its
/// space, its speed (metres a second).
#[derive(Debug, Clone)]
pub struct Source {
    pub key: u64,
    pub name: String,
    pub frame: Matrix,
    pub pipes: Arc<Vec<Matrix>>,
    pub speed: f32,
}

/// The exhausts playing.
#[derive(Default)]
pub(super) struct Exhausts {
    playing: HashMap<u64, Exhaust>,
    /// Each vehicle name's exhaust rules (`None`: its record names no
    /// exhaust with sprites).
    rules: HashMap<String, Option<Arc<ExhaustRules>>>,
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

impl Exhausts {
    /// The exhaust rules of vehicle `name`, made once.
    fn rules_for(&mut self, name: &str, assets: &EffectAssets, resolved: &mut HashMap<u32, Option<Arc<EffectRules>>>, sprites: &mut SpriteTextures) -> Option<Arc<ExhaustRules>> {
        if let Some(known) = self.rules.get(name) {
            return known.clone();
        }
        let info = assets.vehicles.as_ref();
        let record = info.and_then(|i| i.exhaust(i.for_vehicle(name, &[])?));
        let rules = record.map(|r| ExhaustRules::resolve(&r, |effect| effect_assets::rules_of(resolved, &assets.library, effect))).filter(|r| r.smoke.is_some()).map(Arc::new);
        for r in rules.iter().flat_map(|r| r.all()) {
            sprites.request_rules(&assets.textures, r);
        }
        self.rules.insert(name.to_owned(), rules.clone());
        rules
    }

    /// Starts the exhausts of the vehicles of `sources` within range of
    /// `camera`, places them, and ends those of vehicles gone or far.
    pub(super) fn feed(&mut self, sources: &[Source], assets: &EffectAssets, (resolved, sprites): (&mut HashMap<u32, Option<Arc<EffectRules>>>, &mut SpriteTextures), (camera, indoors): ([f32; 3], bool)) {
        let mut seen = Vec::with_capacity(sources.len());
        for source in sources {
            if source.pipes.is_empty() {
                continue;
            }
            let Some(rules) = self.rules_for(&source.name, assets, resolved, sprites) else {
                continue;
            };
            let range = rules.smoke.as_ref().map_or(0.0, |(s, _)| s.effect.range);
            let at = [source.frame[0][3], source.frame[1][3], source.frame[2][3]];
            if distance(at, camera) > range * KEEP {
                continue;
            }
            seen.push(source.key);
            let exhaust = self.playing.entry(source.key).or_insert_with(|| {
                let mut e = Exhaust::new(rules, source.key as u32);
                e.run_quietly();
                e
            });
            exhaust.set_pipes(source.pipes.iter().map(|p| transform_of(&assembly::mul(&source.frame, p))).collect());
            exhaust.set_controls(Controls { forward_speed: source.speed, tunnel: indoors, ..Controls::default() });
        }
        self.playing.retain(|key, _| seen.contains(key));
    }

    /// Runs them `dt` seconds on.
    pub(super) fn update(&mut self, dt: f32, environment: &Environment) {
        for exhaust in self.playing.values_mut() {
            exhaust.update(dt, environment);
        }
    }

    /// Their points, added to `out`.
    pub(super) fn points(&self, environment: &Environment, out: &mut DrawList) {
        for exhaust in self.playing.values() {
            exhaust.points(environment, out);
        }
    }

    /// Exhausts playing and their particles.
    pub(super) fn counts(&self) -> (usize, usize) {
        self.playing.values().map(Exhaust::counts).fold((0, 0), |(v, p), (_, n)| (v + 1, p + n))
    }
}

//! Evolutions in the simulation: the game sets named values (`speed`,
//! `throttle`, `temp`, ...; 0 to 1) and each curve an evolution list
//! names (`vg_content::effects::evolution`) moves its property's curve
//! toward the evolution's curve by that value.
//!
//! The blend follows the GPU update's (the evaluator's feed 55 §7.3,
//! read): a value `v` moved by evolution value `w` toward the curve's `c`
//! is `v + (c - v) * w`. Which blend mode is which is inferred: mode 1
//! (nearly every property), 0 and 3 apply the evolutions one after
//! another in the list's order; mode 2 takes the greatest of the
//! evolutions' blends (its curves rise from a base of 0, which a product
//! could not do).
//!
//! The blended curve is made once per change of the values, not per
//! particle: both the property and the evolutions' curves are linear
//! between their keys, so evaluating the blend at the union of their keys
//! and joining the results linearly is the same blend at every time
//! (exact). The values are rounded to [`STEPS`] steps so that a moving
//! slider does not rebuild the rules each frame.
//!
//! Where a property's own curve is empty the rule leaves it at its
//! default; the evolutions blend from that default (a percent scalar's
//! 100, a playback rate's 1, else 0; inferred, as the simulation reads an
//! empty curve).

use vg_content::effects::{EvolutionList, EvolvedProperty, Keyframe, KeyframeProperty, properties};

/// The steps an evolution's value is rounded to.
pub const STEPS: f32 = 64.0;

/// Keys closer than this (in the curve's time) are one key.
const SAME_TIME: f32 = 1e-5;

/// The blend mode that takes the greatest of the evolutions' blends.
const BLEND_GREATEST: u32 = 2;

/// Evolution values by the lower-case hash of their names; unset ones
/// are 0 (the curve as the rule holds it).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Values {
    values: Vec<(u32, f32)>,
}

impl Values {
    /// Sets evolution `name_hash` to `value`, clamped to 0..1 and rounded
    /// to [`STEPS`]; whether the stored value changed.
    pub fn set(&mut self, name_hash: u32, value: f32) -> bool {
        let value = (value.clamp(0.0, 1.0) * STEPS).round() / STEPS;
        match self.values.iter_mut().find(|(h, _)| *h == name_hash) {
            Some((_, old)) if *old == value => false,
            Some((_, old)) => {
                *old = value;
                true
            }
            None => {
                self.values.push((name_hash, value));
                true
            }
        }
    }

    /// The value of evolution `name_hash`.
    pub fn get(&self, name_hash: u32) -> f32 {
        self.values.iter().find(|(h, _)| *h == name_hash).map_or(0.0, |(_, v)| *v)
    }

    /// Whether every value is 0.
    pub fn all_zero(&self) -> bool {
        self.values.iter().all(|(_, v)| *v == 0.0)
    }
}

/// What property `hash` is where its curve is empty (inferred: as the
/// simulation reads an empty curve).
fn default_value(hash: u32) -> [f32; 4] {
    match hash {
        properties::SIZE_SCALAR | properties::ACCN_SCALAR | properties::DAMPENING_SCALAR | properties::ZOOM_SCALAR => [100.0; 4],
        properties::PLAYBACK_RATE_SCALAR => [1.0; 4],
        _ => [0.0; 4],
    }
}

/// `value` moved toward `target` by `weight` (feed 55 §7.3, read).
fn toward(value: [f32; 4], target: [f32; 4], weight: f32) -> [f32; 4] {
    std::array::from_fn(|k| value[k] + (target[k] - value[k]) * weight)
}

/// `base` blended with the evolutions' values `curves` (weight, value) by
/// blend mode `mode`.
fn blend(mode: u32, base: [f32; 4], curves: &[(f32, [f32; 4])]) -> [f32; 4] {
    if mode == BLEND_GREATEST {
        return curves.iter().fold(base, |most, &(weight, target)| {
            let moved = toward(base, target, weight);
            std::array::from_fn(|k| most[k].max(moved[k]))
        });
    }
    curves.iter().fold(base, |value, &(weight, target)| toward(value, target, weight))
}

/// The sorted union of the curves' key times.
fn key_times<'a>(curves: impl Iterator<Item = &'a KeyframeProperty>) -> Vec<f32> {
    let mut times: Vec<f32> = curves.flat_map(|c| c.entries.iter().map(|e| e.time)).collect();
    times.sort_by(f32::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < SAME_TIME);
    times
}

/// `base` moved by the evolved property `evolved` of `list` at the
/// evolution values `values`; `None` where no evolution moves it (all of
/// its evolutions at 0, or their curves empty).
pub fn evolve(base: &KeyframeProperty, evolved: &EvolvedProperty, list: &EvolutionList, values: &Values) -> Option<KeyframeProperty> {
    let moving: Vec<(f32, &KeyframeProperty)> = evolved
        .curves
        .iter()
        .filter(|c| !c.curve.is_empty())
        .filter_map(|c| Some((values.get(list.name_hash(c.evolution)?), &c.curve)))
        .filter(|(weight, _)| *weight > 0.0)
        .collect();
    if moving.is_empty() {
        return None;
    }
    let mut times = key_times(std::iter::once(base).chain(moving.iter().map(|(_, c)| *c)));
    if times.is_empty() {
        times.push(0.0);
    }
    let default = default_value(base.hash);
    let base_at = |time: f32| if base.is_empty() { default } else { base.evaluate(time) };
    let entries = times
        .iter()
        .enumerate()
        .map(|(k, &time)| {
            let targets: Vec<(f32, [f32; 4])> = moving.iter().map(|(w, c)| (*w, c.evaluate(time))).collect();
            let inverse_step = if k == 0 { 0.0 } else { 1.0 / (time - times[k - 1]) };
            Keyframe { time, inverse_step, raw: [0; 2], value: blend(evolved.blend_mode, base_at(time), &targets) }
        })
        .collect();
    Some(KeyframeProperty { hash: base.hash, entries })
}

/// Every property of `properties` that `list` evolves, moved by `values`.
pub fn evolve_all(properties: &mut [KeyframeProperty], list: &EvolutionList, values: &Values) {
    for property in properties {
        if let Some(moved) = list.property(property.hash).and_then(|e| evolve(property, e, list, values)) {
            *property = moved;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::effects::{Evolution, EvolutionSource, EvolvedCurve};

    fn curve(hash: u32, keys: &[(f32, f32)]) -> KeyframeProperty {
        let entries = keys.iter().map(|&(time, v)| Keyframe { time, inverse_step: 0.0, raw: [0; 2], value: [v, v, 0.0, 0.0] }).collect();
        KeyframeProperty { hash, entries }
    }

    /// A list of evolutions `speed` and `throttle` evolving `hash` by
    /// blend mode `mode` toward `curves` (evolution, keys).
    fn list(hash: u32, mode: u32, curves: &[(usize, &[(f32, f32)])]) -> EvolutionList {
        let evolution = |name: &str| Evolution { name: name.into(), name_hash: vg_content::schema::hash_lower(name), raw: Vec::new() };
        let curves = curves.iter().map(|(evolution, keys)| EvolvedCurve { evolution: *evolution, source: EvolutionSource::Game, flags: [0; 2], curve: curve(hash, keys), raw: Vec::new() }).collect();
        EvolutionList { evolutions: vec![evolution("speed"), evolution("throttle")], properties: vec![EvolvedProperty { hash, blend_mode: mode, curves }], map_sizes: [11, 1], raw: Vec::new() }
    }

    fn values(pairs: &[(&str, f32)]) -> Values {
        let mut out = Values::default();
        for (name, v) in pairs {
            out.set(vg_content::schema::hash_lower(name), *v);
        }
        out
    }

    #[test]
    fn an_evolution_at_zero_leaves_the_curve_and_at_one_takes_its_own() {
        let hash = properties::SPAWN_RATE_OVER_TIME;
        let base = curve(hash, &[(0.0, 4.0)]);
        let l = list(hash, 1, &[(0, &[(0.0, 8.0)])]);
        assert!(evolve(&base, &l.properties[0], &l, &values(&[("speed", 0.0)])).is_none());
        let full = evolve(&base, &l.properties[0], &l, &values(&[("speed", 1.0)])).unwrap();
        assert_eq!(full.evaluate(0.3)[0], 8.0);
        let half = evolve(&base, &l.properties[0], &l, &values(&[("speed", 0.5)])).unwrap();
        assert_eq!(half.evaluate(0.3)[0], 6.0);
    }

    #[test]
    fn the_blend_is_exact_between_keys_of_either_curve() {
        let hash = properties::SPAWN_RATE_OVER_TIME;
        let base = curve(hash, &[(0.0, 0.0), (1.0, 10.0)]);
        let l = list(hash, 1, &[(1, &[(0.0, 4.0), (0.5, 4.0), (1.0, 0.0)])]);
        let w = 0.25;
        let moved = evolve(&base, &l.properties[0], &l, &values(&[("throttle", w)])).unwrap();
        assert_eq!(moved.entries.len(), 3);
        for t in [0.0, 0.1, 0.3, 0.5, 0.6, 0.9, 1.0] {
            let (b, c) = (base.evaluate(t)[0], l.properties[0].curves[0].curve.evaluate(t)[0]);
            assert!((moved.evaluate(t)[0] - (b + (c - b) * w)).abs() < 1e-4, "at {t}");
        }
    }

    #[test]
    fn evolutions_apply_in_turn_or_by_the_greatest() {
        let hash = properties::SPAWN_RATE_OVER_TIME;
        let base = curve(hash, &[(0.0, 0.0)]);
        let both = values(&[("speed", 1.0), ("throttle", 0.5)]);
        let in_turn = list(hash, 1, &[(0, &[(0.0, 10.0)]), (1, &[(0.0, 2.0)])]);
        // 0 -> 10 by speed, then halfway to 2 by throttle.
        assert_eq!(evolve(&base, &in_turn.properties[0], &in_turn, &both).unwrap().evaluate(0.0)[0], 6.0);
        let greatest = list(hash, 2, &[(0, &[(0.0, 10.0)]), (1, &[(0.0, 2.0)])]);
        assert_eq!(evolve(&base, &greatest.properties[0], &greatest, &both).unwrap().evaluate(0.0)[0], 10.0);
    }

    #[test]
    fn an_empty_curve_blends_from_its_default() {
        let hash = properties::SIZE_SCALAR;
        let l = list(hash, 1, &[(0, &[(0.0, 200.0)])]);
        let moved = evolve(&curve(hash, &[]), &l.properties[0], &l, &values(&[("speed", 0.5)])).unwrap();
        assert_eq!(moved.evaluate(0.0)[0], 150.0);
    }

    #[test]
    fn values_round_to_steps_and_say_when_they_change() {
        let mut v = Values::default();
        assert!(v.set(7, 0.5));
        assert!(!v.set(7, 0.501));
        assert!(v.set(7, 2.0));
        assert_eq!((v.get(7), v.get(8)), (1.0, 0.0));
        assert!(!v.all_zero());
    }
}

//! The facial layering's layers that play clips at random over a mood:
//! the blinks (a mood's last layer: `face@face_human@<who>@blinks`) and
//! the layering clips of its second and third layers (`..._u` the upper
//! face, `..._m` the mouth, and the like:
//! `face@face_human@<who>@moods@layering`).
//!
//! Each such layer names a clip set and plays one of its clips at random,
//! at a rate and a weight drawn in its ranges, after a wait drawn in its
//! range (`vg_content::anim::facial`). A clip is laid over the face by how
//! far it moves each control from its first frame, times its weight. That
//! blend is inferred (as the blinks'): the layers' blend times are not
//! applied, and how the title mixes the layers is not in the data read.

use vg_content::anim::facial::Layer;
use vg_content::anim::{Clip, rig};
use vg_content::schema::hash_lower;

use super::clips::Clips;
use super::face::{FACES, Played};

/// A layer that plays clips of a clip set at random: its clips, the
/// seconds to wait between plays, the rates and weights they play at (each
/// from, to).
pub struct RandomLayer {
    pub clips: Vec<Played>,
    pub interval: [f32; 2],
    pub rate: [f32; 2],
    pub weight: [f32; 2],
}

/// A clip of a layer playing: which, the share of the way through it, and
/// the weight it is laid over at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playing {
    pub clip: usize,
    pub share: f32,
    pub weight: f32,
}

impl RandomLayer {
    /// Lays `playing` over `controls`: each control moved by how far the
    /// clip moves it from its first frame, times the weight.
    pub fn lay_over(&self, controls: &mut rig::Controls, playing: Playing) {
        let Some(played) = self.clips.get(playing.clip) else {
            return;
        };
        let rest = played.controls(0.0);
        for (control, value) in played.controls(playing.share.clamp(0.0, 1.0) * played.clip.duration) {
            let from = rest.get(&control).copied().unwrap_or(value);
            let base = controls.entry(control).or_default();
            for k in 0..4 {
                base[k] = (base[k] + (value[k] - from[k]) * playing.weight).clamp(-1.0, 1.0);
            }
        }
    }

    /// A number in `range` (from, to) by `random` (0 to 1).
    fn within(range: [f32; 2], random: f32) -> f32 {
        range[0] + (range[1] - range[0]).max(0.0) * random
    }
}

/// When a layer's clips play: the play due or playing (when it starts,
/// its clip, how long it lasts at its rate, its weight).
#[derive(Debug, Clone, Copy, Default)]
pub struct Schedule {
    next: Option<(f32, usize, f32, f32)>,
}

impl Schedule {
    /// The clip of `layer` playing at `time`, the next plays drawn (by
    /// `random`, 0 to 1) as the last ones end.
    pub fn at(&mut self, time: f32, layer: &RandomLayer, random: &mut impl FnMut() -> f32) -> Option<Playing> {
        if layer.clips.is_empty() {
            return None;
        }
        // Drawn afresh when there is none, or the clock went back.
        if self.next.is_none_or(|(start, ..)| start > time + layer.interval[1].max(0.0) + 1.0) {
            let wait = RandomLayer::within(layer.interval, random());
            self.next = Some(Self::draw(time + wait, layer, random));
        }
        while let Some((start, _, length, _)) = self.next.filter(|&(start, _, length, _)| time >= start + length) {
            let wait = RandomLayer::within(layer.interval, random());
            self.next = Some(Self::draw(start + length + wait, layer, random));
        }
        let (start, clip, length, weight) = self.next?;
        (time >= start).then(|| Playing { clip, share: (time - start) / length.max(1e-3), weight })
    }

    /// A play starting at `start`: a clip at random, at a rate and a
    /// weight in range.
    fn draw(start: f32, layer: &RandomLayer, random: &mut impl FnMut() -> f32) -> (f32, usize, f32, f32) {
        let clip = ((random() * layer.clips.len() as f32) as usize).min(layer.clips.len() - 1);
        let rate = RandomLayer::within(layer.rate, random());
        let weight = RandomLayer::within(layer.weight, random());
        (start, clip, layer.clips[clip].clip.duration / rate.max(1e-3), weight)
    }
}

/// The end of the names of the dictionaries of layering clips.
const LAYERING: &str = "@moods@layering";

impl Clips {
    /// The layering layers of the set whose base is `mood`: its layers
    /// between the first (the mood) and the last (the blinks) that name a
    /// clip set, their clips found in the layering dictionaries.
    pub(super) fn layering(&self, mood: &Clip, face_sets: [&str; 2]) -> Vec<RandomLayer> {
        let Some(facial) = self.facial() else {
            return Vec::new();
        };
        let Some(layers) = facial.playing(hash_lower(mood.short_name())) else {
            return Vec::new();
        };
        let middle = layers.get(1..layers.len().saturating_sub(1)).unwrap_or_default();
        middle.iter().filter_map(|layer| self.random_layer(layer, face_sets, LAYERING)).collect()
    }

    /// The clips of `layer`'s clip set (or its one clip) found in the
    /// dictionaries whose names end in `ending`: the face sets' own first
    /// (`face@face_human@<set><ending>`), then any face set's; the first
    /// dictionary that holds some gives them.
    pub(super) fn random_layer(&self, layer: &Layer, face_sets: [&str; 2], ending: &str) -> Option<RandomLayer> {
        let wanted: Vec<u32> = match layer.clip {
            0 => self.facial()?.clip_sets.get(&layer.clip_set)?.clone(),
            clip => vec![clip],
        };
        let named = |set: &&str| self.dictionaries().iter().find(|(_, n)| *n == format!("{FACES}{set}{ending}")).map(|(i, _)| *i);
        let mut dictionaries: Vec<u32> = face_sets.iter().filter_map(named).collect();
        dictionaries.extend(self.dictionaries().iter().filter(|(_, n)| n.starts_with(FACES) && n.ends_with(ending)).map(|(i, _)| *i));
        dictionaries.into_iter().find_map(|item| {
            let (system, d) = self.read(item)?;
            let clips: Vec<Played> = d
                .clips
                .iter()
                .filter(|c| wanted.contains(&hash_lower(c.short_name())))
                .map(|c| Played { system: system.clone(), clip: c.clone(), label: format!("{} / {}", d.name.trim_start_matches(FACES), c.short_name()) })
                .collect();
            (!clips.is_empty()).then_some(RandomLayer { clips, interval: layer.interval, rate: layer.rate, weight: layer.weight })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(durations: &[f32], interval: [f32; 2]) -> RandomLayer {
        let played = |duration: f32| Played { system: Vec::new(), clip: Clip { name: "pack:/a.clip".into(), kind: 0, duration, played: Vec::new() }, label: String::new() };
        RandomLayer { clips: durations.iter().map(|&d| played(d)).collect(), interval, rate: [0.8, 1.2], weight: [0.5, 1.0] }
    }

    #[test]
    fn a_layer_waits_as_its_range_says_and_draws_its_weight() {
        let layer = layer(&[0.27, 0.23], [1.0, 6.0]);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut schedule = Schedule::default();
        let (mut starts, mut was) = (Vec::new(), false);
        for step in 0..6000 {
            let time = step as f32 * 0.01;
            let playing = schedule.at(time, &layer, &mut random);
            if let Some(p) = playing {
                assert!((0.5..=1.0).contains(&p.weight) && (0.0..=1.0).contains(&p.share), "{p:?}");
            }
            if playing.is_some() && !was {
                starts.push(time);
            }
            was = playing.is_some();
        }
        assert!(starts.len() >= 8, "{starts:?}");
        for pair in starts.windows(2) {
            // A wait of 1 to 6 seconds after a clip of at most 0.27 / 0.8 s.
            assert!((0.99..=6.36).contains(&(pair[1] - pair[0])), "{pair:?}");
        }
        assert!(Schedule::default().at(1.0, &super::tests::layer(&[], [1.0, 2.0]), &mut || 0.5).is_none());
    }
}

//! The Assembled mode's self-test steps (`--smoke models,assembled,...`),
//! each done once the mode is idle (the catalogue built, nothing being
//! read or uploaded):
//!
//! `vehicle`, `weapon`, `ped` (the kind), `pick:<name>` or `pick:#<n>`,
//! `random[:<seed>]`; vehicles: `rim:<name|#n|none>`, `tyre:...`,
//! `vpart:<name>` (shown or hidden), `vopen:<doors|bonnet|boot|steer>:<degrees>`, `vextra:<word>:off|on`, `paint:<rrggbb>[:<rrggbb>]`,
//! `radius:<m>`, `lights`, `dirt:<0-1>`; weapons:
//! `fit:<slot>:<name|#n|none>`; characters:
//! `slot:<slot>:<#drawable|name|none>[:<#variant|words>]`, `tint:<slot>:<rrggbb>`,
//! `prow:<slot>:<row>[:<row>:<row>]|none` (the rows of its tint palette),
//! `skin:<rrggbb>`, `hair:<rrggbb>`, `outfit:<#n|none|first>`; the view: `alod:high|low`, `abones`,
//! `aflat`, `aturntable`, `abg:<0-3>`, `aturn:<degrees>`,
//! `atilt:<degrees>`, `acloser:<share>`, `ahead[:<m>]` (the top of the
//! assembly, a head, from that far), `simple`, `studio`, `dress:on|off`, `stance:bind|relaxed|clip[<n>]` (the n-th idle clip offered), `face:on|off|<seconds>`, `blink:<0..1>|off|live`, `layering:on|off`, `facemesh:detailed|coarse` (`face.rs`), `network:on|off` (`network.rs`), `speak:<bank item>:<#stream|line>[:<seconds>]|off` (`speech.rs`), `style:<n|item<n>|none|default>`, `layer:<k>:off|on`, `curls:off|on`,
//! `strands:title|dense` (`hair.rs`), `engine:on|off`, `throttle:<0-1>`,
//! `backfire`, `nitrous`, `misfire`, `air:<degrees>`, `damage:<0-2000>`,
//! `exhaust-info:<NAME>`, `wait:<seconds>` (`exhaust.rs`), `preset:<n>`
//! (`colours.rs`),
//! `aexport:<folder>`, `snap:<name>` (a picture, `snap.rs`).

use std::sync::atomic::Ordering;

use eframe::egui;
use vg_content::assembly::{self, Fitting};
use vg_content::look::tint;

use super::super::super::gpu::STUDIO;
use super::super::super::state::State;
use super::build::Kind;
use super::{Assembled, Context};

/// A colour written `rrggbb`.
fn colour(text: &str) -> Option<[f32; 3]> {
    let v = u32::from_str_radix(text.trim_start_matches('#'), 16).ok()?;
    (text.trim_start_matches('#').len() == 6).then(|| [(v >> 16) as u8, (v >> 8) as u8, v as u8].map(|c| f32::from(c) / 255.0))
}

/// `#n` as a number, `none` as none, else the position of the name.
fn choose(value: &str, names: impl Iterator<Item = String>) -> Option<Option<usize>> {
    if value == "none" {
        return Some(None);
    }
    if let Some(n) = value.strip_prefix('#') {
        return n.parse().ok().map(Some);
    }
    let names: Vec<String> = names.collect();
    names.iter().position(|n| n == value).or_else(|| names.iter().position(|n| n.contains(value))).map(Some)
}

/// The lights a `lamps:` step names, as the view's switches: `all`,
/// `none`, or names joined by `+` (`head+tail`).
fn lamp_switches(value: &str) -> u32 {
    use vg_content::look::vehicle::LampGroup;
    match value {
        "all" => LampGroup::ALL.iter().fold(0, |m, g| m | 1 << *g as u32),
        "none" => 0,
        names => LampGroup::ALL.iter().filter(|g| names.split('+').any(|n| n == g.name())).fold(0, |m, g| m | 1 << *g as u32),
    }
}

impl Assembled {
    fn ready_for_step(&self) -> bool {
        let uploaded = self.view.gpu.lock().is_ok_and(|gpu| gpu.settled());
        let clips_settled = self.clips_reading.is_none() && (self.kind != Kind::Ped || self.ped.is_none() || self.offered_for == self.ped || self.clips.is_none());
        clips_settled && self.face.settled() && self.exhaust.settled() && self.colours.settled() && !self.exhaust.holding() && self.snap.is_none() && !self.smoke.is_empty() && self.catalog.is_some() && self.reading.is_none() && !self.stale && self.exporting.is_none() && uploaded
    }

    pub(super) fn smoke_step(&mut self, cx: &Context, state: &State, ctx: &egui::Context) {
        if self.exhaust.holding() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if !self.ready_for_step() {
            return;
        }
        let step = self.smoke.remove(0);
        ctx.request_repaint();
        let mut words = step.split(':');
        let what = words.next().unwrap_or_default();
        let rest: Vec<&str> = words.collect();
        let first = rest.first().copied().unwrap_or_default();
        let number = first.parse::<f32>().unwrap_or(0.0);
        if self.vehicle_effect_step(what, first) {
            return;
        }
        match what {
            "vehicle" | "weapon" | "ped" => {
                self.kind = match what {
                    "vehicle" => Kind::Vehicle,
                    "weapon" => Kind::Weapon,
                    _ => Kind::Ped,
                };
                self.pieces.clear();
            }
            "pick" => match first.strip_prefix('#').map_or_else(|| self.find(first), |n| n.parse().ok()) {
                Some(i) => self.pick(i),
                None => self.message = format!("nothing named {first}"),
            },
            "random" => self.random(first.parse().ok()),
            "rim" | "tyre" => self.wheel_step(what, first),
            "vpart" => self.part_step(first),
            "vextra" => self.extra_step(first, rest.get(1) != Some(&"off")),
            "vopen" => self.open_step(first, rest.get(1).and_then(|d| d.parse().ok()).unwrap_or(60.0)),
            "paint" | "finish" | "skin" | "hair" => self.colour_step(what, first, rest.get(1).copied().unwrap_or_default()),
            "radius" => {
                self.vchoice.radius = Some(number);
                self.stale = true;
            }
            "lights" => self.shading.lights = true,
            // `lamps:head+tail+brake`, `lamps:all`, `lamps:none`: the lights switched on.
            "lamps" => self.shading.lamps = lamp_switches(first),
            "night" => self.view.set_night(true),
            // `sun:<azimuth>:<elevation>` about the view (180 behind what is seen).
            "sun" => self.view.sun = Some([number, rest.get(1).and_then(|e| e.parse().ok()).unwrap_or(30.0)]),
            "dirt" => self.shading.dirt = number.clamp(0.0, 1.0),
            // `pfinish:<default|gloss|metallic>` forces a paint's finish
            // over its preset's records; `pfinish:preset` the records
            // again. `wear:<0-1>` how much wear layer A shows.
            "pfinish" => super::paint::forced_finish(&mut self.shading.paint, first),
            "wear" => self.shading.paint.wear = number.clamp(0.0, 1.0),
            "fit" => self.fit_step(first, rest.get(1).copied().unwrap_or("none")),
            "slot" => self.slot_step(first, rest.get(1).copied().unwrap_or("none"), rest.get(2).copied()),
            "tint" => self.tint_step(first, rest.get(1).copied().unwrap_or_default()),
            "prow" => self.palette_step(first, &rest[1.min(rest.len())..]),
            // `outfit:<#n|none|first>`: the outfit worn (`outfit.rs`).
            "outfit" => self.outfit_step(first),
            "alod" => {
                self.low = first == "low";
                self.stale = true;
            }
            "abones" => self.bones = true,
            "stance" | "dress" => self.person_step(what, first),
            "face" | "blink" | "facemesh" | "layering" => self.face_step(what, first),
            "network" => self.network_step(first),
            "speak" => self.speech_step(&rest),
            // `style:<n>` the n-th style that fits the head (from 0), `style:none`
            // none, `style:default` the default; `layer:<k>:off|on` its k-th
            // layer (from 0); `curls:off|on`; `strands:title|dense` the
            // counts grown.
            "style" => self.style_step(first),
            "layer" => self.layer_step(first, rest.get(1).copied().unwrap_or("off")),
            "snap" => self.snap = Some(first.to_owned()),
            "curls" => {
                self.curls = first != "off";
                self.stale = true;
            }
            "strands" => {
                self.dense_strands = first == "dense";
                self.stale = true;
            }
            "aflat" | "aturntable" | "abg" | "aturn" | "atilt" | "acloser" | "ahead" => {
                self.view_step(what, first)
            }
            "simple" => STUDIO.store(false, Ordering::Relaxed),
            "studio" => STUDIO.store(true, Ordering::Relaxed),
            "aexport" => {
                let name = format!("smoke-assembled-{}.glb", self.current_name().unwrap_or_else(|| "assembly".into()).replace([' ', '(', ')'], ""));
                if first.is_empty() {
                    match state.target(&name) {
                        Ok(out) => self.export_to(cx, out, ctx),
                        Err(e) => self.message = e,
                    }
                } else {
                    self.export_to(cx, std::path::Path::new(first).join(name), ctx);
                }
            }
            _ => self.message = format!("unknown step {what}"),
        }
    }

    /// The colour steps: `paint:<rrggbb>[:<rrggbb>]` (primary and
    /// secondary), `finish:<rrggbb>`, `skin:<rrggbb>`, `hair:<rrggbb>`.
    fn colour_step(&mut self, what: &str, first: &str, second: &str) {
        let slots: &[(u8, &str)] = match what {
            "paint" => &[(tint::PRIMARY, first), (tint::SECONDARY, second)],
            "finish" => &[(tint::FINISH, first)],
            "skin" => &[(tint::SKIN, first)],
            _ => &[(tint::HAIR, first)],
        };
        for &(slot, text) in slots {
            if let Some(c) = colour(text) {
                self.shading.tints[usize::from(slot)] = c;
            }
        }
    }

    /// The vehicle's colour preset (`preset:<n>`, `colours.rs`) and its
    /// exhaust's steps (`exhaust.rs`); whether `what` was one of them.
    fn vehicle_effect_step(&mut self, what: &str, value: &str) -> bool {
        if what == "preset" {
            self.preset_step(value);
            return true;
        }
        self.exhaust_step(what, value)
    }

    /// The view's steps: `aflat`, `aturntable`, `abg:<n>`, `aturn:<degrees>`,
    /// `atilt:<degrees>`, `acloser:<share>`, `ahead[:<m>]`.
    fn view_step(&mut self, what: &str, value: &str) {
        let number = value.parse::<f32>().unwrap_or(0.0);
        match what {
            "aflat" => self.view.flat = true,
            "aturntable" => self.turntable = true,
            "abg" => self.view.backdrop = crate::gui::theme::Backdrop::nth(value.parse::<usize>().unwrap_or(0)),
            "aturn" => self.view.turn += number.to_radians(),
            "atilt" => self.view.tilt = (self.view.tilt + number.to_radians()).clamp(-1.55, 1.55),
            "acloser" => self.view.distance *= number.max(0.01),
            _ => self.aim_at_head(if number > 0.0 { number } else { 0.8 }),
        }
    }

    /// Turns the orbit about the top of the assembly (a character's head),
    /// `distance` metres away.
    /// `style:<n|item<n>|none|default>`: the style worn as strands.
    fn style_step(&mut self, value: &str) {
        self.style = match value {
            "none" => super::hair::StyleChoice::None,
            "default" => super::hair::StyleChoice::Default,
            // `item<n>`: the style one of whose grooms is at item n.
            n => match n.strip_prefix("item").and_then(|i| i.parse::<u32>().ok()) {
                Some(item) => self.head_styles.iter().position(|s| s.grooms.iter().any(|g| g.item == item)).map_or(super::hair::StyleChoice::Default, super::hair::StyleChoice::Pick),
                None => n.parse().map_or(super::hair::StyleChoice::Default, super::hair::StyleChoice::Pick),
            },
        };
        self.stale = true;
    }

    /// Turns layer `k` (from 0) of the style shown off or on.
    fn layer_step(&mut self, k: &str, state: &str) {
        let item = k.parse::<usize>().ok().and_then(|k| self.strands.as_ref().and_then(|g| self.head_styles.get(g.style)).and_then(|s| s.grooms.get(k)).map(|g| g.item));
        if let Some(item) = item {
            if state == "on" {
                self.hidden_layers.remove(&item);
            } else {
                self.hidden_layers.insert(item);
            }
            self.stale = true;
        }
    }

    fn aim_at_head(&mut self, distance: f32) {
        if let Some((low, high)) = self.bounds() {
            let height = high[2] - low[2];
            self.view.target = [(low[0] + high[0]) * 0.5, (low[1] + high[1]) * 0.5, high[2] - height * 0.1];
            self.view.distance = distance;
        }
    }

    /// `stance:bind|relaxed|clip[<n>]` (the n-th idle clip offered), `dress:on|off`.
    fn person_step(&mut self, what: &str, value: &str) {
        if what == "stance" {
            self.stance_by_hand = true;
            self.stance = match value {
                "bind" => vg_content::pose::Stance::Bind,
                "relaxed" => vg_content::pose::Stance::Relaxed,
                clip => vg_content::pose::Stance::Clip(clip.trim_start_matches("clip").trim_start_matches(':').parse().unwrap_or(0)),
            };
        } else {
            self.dress = value != "off";
        }
        self.stale = true;
    }

    fn wheel_step(&mut self, what: &str, value: &str) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let list = if what == "rim" { &catalog.garage.rims } else { &catalog.garage.tyres };
        if let Some(found) = choose(value, list.iter().map(|w| w.name.clone())) {
            if what == "rim" {
                self.vchoice.rim = found;
            } else {
                self.vchoice.tyre = found;
            }
            self.stale = true;
        }
    }

    /// `vextra:<word of its name>:off|on` (`siren`, `wiper`).
    fn extra_step(&mut self, word: &str, on: bool) {
        let Some((name, _)) = vg_content::rigid::EXTRAS.iter().find(|(name, _)| name.to_ascii_lowercase().contains(word)) else {
            return;
        };
        self.vchoice.hidden_extras.retain(|h| h != name);
        if !on {
            self.vchoice.hidden_extras.push((*name).to_owned());
        }
        self.stale = true;
    }

    /// `vopen:<doors|bonnet|boot|steer>:<degrees>`.
    fn open_step(&mut self, what: &str, degrees: f32) {
        let panels = &mut self.vchoice.panels;
        match what {
            "doors" => panels.doors = degrees,
            "bonnet" => panels.bonnet = degrees,
            "boot" => panels.boot = degrees,
            "steer" => panels.steer = degrees,
            _ => return,
        }
        self.stale = true;
    }

    fn part_step(&mut self, name: &str) {
        let (Some(catalog), Some(v)) = (self.catalog.clone(), self.vehicle) else {
            return;
        };
        let parts = &catalog.garage.vehicles[v].parts;
        if let Some(Some(k)) = choose(name, parts.iter().map(|p| p.name.clone())) {
            if self.vchoice.parts.contains(&k) {
                self.vchoice.parts.retain(|&p| p != k);
            } else {
                self.vchoice.parts.push(k);
            }
            self.stale = true;
        }
    }

    fn fit_step(&mut self, slot: &str, value: &str) {
        let (Some(catalog), Some(w)) = (self.catalog.clone(), self.weapon) else {
            return;
        };
        let weapon = &catalog.armoury.weapons[w];
        let options: Vec<Fitting> = assembly::candidates(&self.found.fittings, slot);
        if let Some(found) = choose(value, options.iter().map(|&f| catalog.armoury.fitting(weapon, f).name.clone())) {
            self.wchoice.picks.insert(slot.to_owned(), found.and_then(|k| options.get(k).copied()));
            self.stale = true;
        } else {
            self.message = format!("no fitting {value} for {slot}");
        }
    }

    fn slot_index(&self, label: &str) -> Option<usize> {
        let catalog = self.catalog.as_ref()?;
        let ped = catalog.peds.get(self.ped?)?;
        ped.slots.iter().position(|s| s.label == label || s.label.replace(' ', "") == label)
    }

    /// Wears in slot `label` the drawable `drawable` (`#n`, a part of its
    /// label, or `none`) in the variant `variant` (`#n` or a part of its
    /// words; the first by default).
    fn slot_step(&mut self, label: &str, drawable: &str, variant: Option<&str>) {
        let Some(k) = self.slot_index(label) else {
            self.message = format!("no slot {label}");
            return;
        };
        let Some(slot) = self.catalog.as_ref().and_then(|c| Some(c.peds.get(self.ped?)?.slots[k].clone())) else {
            return;
        };
        let picked = choose(drawable, slot.drawables.iter().map(|d| d.label.clone()));
        self.pchoice[k] = match picked {
            Some(Some(d)) if d < slot.drawables.len() => {
                let variants = slot.drawables[d].variants.iter().map(|(words, _)| words.clone());
                let v = variant.and_then(|v| choose(v, variants)).flatten().unwrap_or(0);
                Some((d, v.min(slot.drawables[d].variants.len() - 1)))
            }
            Some(_) => None,
            None => {
                self.message = format!("no drawable {drawable} in {label}");
                return;
            }
        };
        self.stale = true;
    }

    /// `prow:<slot>:<row>[:<row>:<row>]`: the rows of the slot's tint
    /// palette (the second and third 255, none, where not given);
    /// `prow:<slot>:none` none picked.
    fn palette_step(&mut self, label: &str, rows: &[&str]) {
        let Some(k) = self.slot_index(label) else {
            self.message = format!("no slot {label}");
            return;
        };
        let row = |n: usize| rows.get(n).and_then(|r| r.parse::<u8>().ok());
        match row(0) {
            Some(first) => self.palette_rows.insert(k, [first, row(1).unwrap_or(u8::MAX), row(2).unwrap_or(u8::MAX)]),
            None => self.palette_rows.remove(&k),
        };
        self.stale = true;
    }

    fn tint_step(&mut self, label: &str, text: &str) {
        if let (Some(k), Some(c)) = (self.slot_index(label), colour(text)) {
            self.shading.tints[usize::from(tint::SLOTS) + k.min(tint::COUNT - 1 - usize::from(tint::SLOTS))] = c;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_choices_read_as_written() {
        assert_eq!(colour("ff8000"), Some([1.0, 128.0 / 255.0, 0.0]));
        assert_eq!(colour("12345"), None);
        let names = || ["rim_a_001".to_owned(), "rim_b_002".to_owned()].into_iter();
        assert_eq!(choose("none", names()), Some(None));
        assert_eq!(choose("#1", names()), Some(Some(1)));
        assert_eq!(choose("b_00", names()), Some(Some(1)));
        assert_eq!(choose("zzz", names()), None);
    }
}

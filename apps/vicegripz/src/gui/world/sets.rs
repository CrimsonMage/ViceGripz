//! The optional sets of an interior instance in the inspector: which are
//! shown, switched one by one, each told by what it holds. The sets'
//! names are hashes no payload names, so a set is told by its entities'
//! models (a gym's treadmill and bench, a hoarder's bags and boxes).

use std::collections::HashMap;

use eframe::egui;

use crate::gui::kit;
use crate::gui::theme;

use super::{Data, WorldView, named};

/// The most frequent models a set's line names; its hover text names
/// more.
const NAMED_IN_LINE: usize = 2;
const NAMED_IN_HOVER: usize = 10;

/// What one optional set holds: how many entities, and its models' names
/// by how many entities use them (most first, then by name).
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Contents {
    pub entities: usize,
    pub models: Vec<String>,
}

/// What each of `sets` optional sets holds, from the instance's entities
/// as (set number from 1, 0 for none; model hash), models named by
/// `name` (unnamed ones left out of the names, not the count).
pub(super) fn contents(entities: impl Iterator<Item = (u8, u32)>, sets: usize, name: impl Fn(u32) -> Option<String>) -> Vec<Contents> {
    let mut counts: Vec<HashMap<u32, usize>> = vec![HashMap::new(); sets];
    for (set, model) in entities {
        if let Some(of_set) = usize::from(set).checked_sub(1).and_then(|k| counts.get_mut(k)) {
            *of_set.entry(model).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .map(|models| {
            let entities = models.values().sum();
            let mut named: Vec<(usize, String)> = models.into_iter().filter_map(|(m, n)| Some((n, name(m)?))).collect();
            named.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            Contents { entities, models: named.into_iter().map(|(_, n)| n).collect() }
        })
        .collect()
}

/// A model's name shortened for a line: without the common prefixes and
/// the variant suffix (`prop_am_gym_treadmill_01a` as `gym_treadmill`).
fn short(name: &str) -> &str {
    let mut out = name;
    for prefix in ["prop_am_", "prop_", "v_res_", "v_"] {
        if let Some(rest) = out.strip_prefix(prefix) {
            out = rest;
            break;
        }
    }
    match out.rsplit_once('_') {
        Some((head, tail)) if tail.len() <= 3 && tail.starts_with(|c: char| c.is_ascii_digit()) => head,
        _ => out,
    }
}

/// A set's line: its entities and its most frequent models.
fn line(contents: &Contents) -> String {
    let models: Vec<&str> = contents.models.iter().take(NAMED_IN_LINE).map(|n| short(n)).collect();
    if models.is_empty() { format!("{} entities", contents.entities) } else { format!("{}: {}", contents.entities, models.join(", ")) }
}

impl WorldView {
    /// The optional sets of the interior instance `inside`: which are
    /// shown, switched one by one. An instance shows the sets it names
    /// from the start, else its first.
    pub(super) fn sets_panel(&mut self, ui: &mut egui::Ui, data: &Data, inside: u32) {
        let Some(sets) = data.world.instance_sets(inside).filter(|s| !s.names.is_empty()) else {
            return;
        };
        if self.set_contents.as_ref().is_none_or(|(of, _)| *of != inside) {
            let gathered = self.gathered.as_deref();
            let entities = data.world.index.placements.iter().filter(|p| p.inside == inside).map(|p| (p.set, p.model));
            self.set_contents = Some((inside, contents(entities, sets.names.len(), |m| named::model_name(gathered, m))));
        }
        let held = self.set_contents.as_ref().map(|(_, c)| c.as_slice()).unwrap_or_default();
        ui.add_space(kit::GAP);
        theme::caption(ui, "Optional sets of this interior").on_hover_text("States of its rooms the title switches on and off (CMloEntitySet); the instance's defaultEntitySets are shown from the start, else the first set. Each is told by its entities' models.");
        let shown = data.world.sets_shown(inside);
        let mut wanted = shown;
        for (k, &name) in sets.names.iter().enumerate().take(64) {
            let mut on = (shown >> k) & 1 == 1;
            let label = named::model_name(self.gathered.as_deref(), name).unwrap_or_else(|| format!("{name:08x}"));
            let default = if sets.defaults.contains(&name) { " (default)" } else { "" };
            let held = held.get(k).cloned().unwrap_or_default();
            let hover = held.models.iter().take(NAMED_IN_HOVER).cloned().collect::<Vec<_>>().join("\n");
            if ui.checkbox(&mut on, format!("{label}{default} \u{b7} {}", line(&held))).on_hover_text(hover).changed() {
                wanted ^= 1 << k;
            }
        }
        if wanted != shown {
            data.world.show_sets(inside, wanted);
            self.choose(ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_is_told_by_its_most_used_models() {
        let names = |m: u32| (m != 9).then(|| format!("prop_am_model_{m}_01a"));
        // Set 1: model 3 twice, model 2 once, an unnamed one; set 2:
        // nothing; entities of no set are left out.
        let entities = [(1, 2), (1, 3), (1, 3), (1, 9), (0, 5), (3, 4)];
        let held = contents(entities.into_iter(), 2, names);
        assert_eq!(held[0], Contents { entities: 4, models: vec!["prop_am_model_3_01a".into(), "prop_am_model_2_01a".into()] });
        assert_eq!(held[1], Contents::default());
        assert_eq!(line(&held[0]), "4: model_3, model_2");
        assert_eq!(line(&held[1]), "0 entities");
    }

    #[test]
    fn a_short_name_drops_the_prefix_and_the_variant() {
        assert_eq!(short("prop_am_gym_treadmill_01a"), "gym_treadmill");
        assert_eq!(short("v_res_tre_bed2"), "tre_bed2");
        assert_eq!(short("prop_box_wood"), "box_wood");
    }
}

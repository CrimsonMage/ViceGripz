//! The names gathered for the world (`vg_content::names`): read
//! from the cache folder or gathered on a thread once the world is
//! open; the scenario points' activity groups (their colours, legend
//! and filters); and what a picked point or interactable says.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, sync_channel};

use eframe::egui;
use vg_content::activity::{self, Activity, Group, UNNAMED_SHADES};
use vg_content::category::{self, Category, Uses};
use vg_content::gather::{self, Progress};
use vg_content::marks::{Point, PointDetails};
use vg_content::names::Names;
use vg_content::world::Placement;

use super::Data;

/// Threads that gather names while the window runs.
const GATHERERS: usize = 2;

/// What the names give the World view.
pub(in crate::gui) struct Gathered {
    pub names: Names,
    /// Usable objects by archetype.
    pub uses: Uses,
    /// Per scenario type of the world: its activity and how many points.
    pub activities: HashMap<u32, (Activity, u32)>,
}

impl Gathered {
    pub fn new(names: Names, data: &Data) -> Gathered {
        let uses = vg_content::usable::usables(&names, data.counts.keys().copied());
        let mut counts: HashMap<u32, u32> = HashMap::new();
        for p in &data.world.index.points {
            *counts.entry(p.scenario).or_default() += 1;
        }
        let activities = counts.into_iter().map(|(t, n)| (t, (activity::of(t, &names), n))).collect();
        Gathered { names, uses, activities }
    }

    pub fn group(&self, scenario: u32) -> Group {
        self.activities.get(&scenario).map_or(Group::Unnamed, |a| a.0.group)
    }

    /// A lower-case name by its hash, or the hash.
    pub fn name(&self, hash: u32) -> String {
        self.names.dictionary.lower(hash).map_or_else(|| format!("{hash:08x}"), str::to_owned)
    }
}

/// The names being read or gathered.
pub(in crate::gui) struct NamingTask {
    pub progress: Arc<Progress>,
    pub result: Receiver<Result<Option<Gathered>, String>>,
}

pub(in crate::gui) fn start(data: Arc<Data>, root: PathBuf, cache: PathBuf, ctx: &egui::Context) -> NamingTask {
    let progress = Arc::new(Progress::default());
    let (send, result) = sync_channel(1);
    let (told, ctx) = (Arc::clone(&progress), ctx.clone());
    std::thread::spawn(move || {
        let found = gather::open(&root, &cache, &data.archives, &data.world, GATHERERS, &told)
            .map(|names| names.map(|n| Gathered::new(n, &data)))
            .map_err(|e| e.to_string());
        let _ = send.send(found);
        ctx.request_repaint();
    });
    NamingTask { progress, result }
}

/// The first palette entry of the activity groups (after the
/// categories); the unnamed shades come after the named groups.
pub(super) const GROUP_BASE: usize = Category::ALL.len();
const SHADE_BASE: usize = GROUP_BASE + Group::Unnamed as usize;

/// Every colour the World view draws with, by palette number.
pub(super) fn palette() -> Vec<[f32; 4]> {
    let categories = Category::ALL.iter().map(|c| c.colour());
    let groups = Group::ALL.iter().filter(|g| **g != Group::Unnamed).map(|g| g.colour());
    let shades = (0..UNNAMED_SHADES).map(activity::shade_colour);
    categories.chain(groups).chain(shades).collect()
}

/// The palette number a point is drawn with.
pub(super) fn slot(gathered: Option<&Gathered>, p: &Point) -> u8 {
    match gathered.map_or(Group::Unnamed, |g| g.group(p.scenario)) {
        Group::Unnamed => (SHADE_BASE + activity::unnamed_shade(p.scenario)) as u8,
        group => (GROUP_BASE + group as usize) as u8,
    }
}

/// The palette bits of a group's points.
pub(super) fn group_bits(group: Group) -> u64 {
    match group {
        Group::Unnamed => ((1u64 << UNNAMED_SHADES) - 1) << SHADE_BASE,
        g => 1 << (GROUP_BASE + g as usize),
    }
}

/// The palette bits of every point, and the category's own.
pub(super) fn point_bits() -> u64 {
    Group::ALL.iter().fold(1 << Category::Point as u8, |bits, g| bits | group_bits(*g))
}

/// Points of a group in view at the last frame.
pub(super) fn seen(seen_by: &[usize], group: Group) -> usize {
    (0..64).filter(|b| group_bits(group) >> b & 1 != 0).map(|b| seen_by.get(b).copied().unwrap_or(0)).sum()
}

/// The legend of the scenario points: per group a switch, its colour,
/// how many are in view, its types and points in the world, and next.
/// Returns the group to jump to.
pub(super) fn legend(ui: &mut egui::Ui, gathered: Option<&Gathered>, hidden: &mut u64, seen_by: &[usize]) -> Option<Group> {
    let Some(g) = gathered else {
        crate::gui::kit::note(ui, "Names are being gathered: points are drawn by their type's hash meanwhile.");
        return None;
    };
    let mut totals: HashMap<Group, (u32, u32)> = HashMap::new();
    for (a, n) in g.activities.values() {
        let t = totals.entry(a.group).or_default();
        t.0 += 1;
        t.1 += n;
    }
    let mut jump = None;
    for group in Group::ALL {
        let (types, points) = totals.get(&group).copied().unwrap_or_default();
        if points == 0 {
            continue;
        }
        let tip = if group == Group::Unnamed {
            "The plain payloads do not name these types: drawn in dull shades by their type's hash (points of one type share a shade)."
        } else {
            "Told from the type's name by keyword rules."
        };
        let bits = group_bits(group);
        let mut shown = *hidden & bits != bits;
        let colour = if group == Group::Unnamed { activity::shade_colour(3) } else { group.colour() };
        let (flipped, next) = ui
            .horizontal(|ui| {
                ui.add_space(18.0);
                super::panel::category_line(ui, colour, group.name(), &format!("{tip} {types} types, {points} points in the world."), seen(seen_by, group), &mut shown, true, "Fly to the nearest point of this group, then the next")
            })
            .inner;
        if flipped {
            *hidden = if shown { *hidden & !bits } else { *hidden | bits };
        }
        if next {
            jump = Some(group);
        }
    }
    jump
}

/// What a picked scenario point is, in lines.
pub(super) fn point_text(data: &Data, gathered: Option<&Gathered>, n: usize, p: &Point, details: Option<&PointDetails>) -> String {
    let archive = data.archives.get(usize::from(p.archive)).and_then(|a| a.path.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let place = format!(
        "Scenario point {n} of the directory at payload {} of {archive}: at ({:.2}, {:.2}, {:.2}), heading {:.2}, used {}.",
        p.item,
        p.position[0],
        p.position[1],
        p.position[2],
        p.heading,
        category::hours_text(p.hours)
    );
    let Some(g) = gathered else {
        return format!("Scenario type {:08x} (names are being gathered). {place}", p.scenario);
    };
    let (activity, count) = g.activities.get(&p.scenario).cloned().unwrap_or((activity::of(p.scenario, &g.names), 0));
    let name = activity.name.clone().map_or_else(|| format!("{:08x} (unnamed)", p.scenario), |n| format!("{n} ({:08x})", p.scenario));
    let source = g.names.dictionary.source(p.scenario).map_or(String::new(), |s| format!(", the name read from {}", s.name()));
    let model_set = match details {
        Some(d) if d.model_set != 0 => format!("model set {}", g.name(d.model_set)),
        Some(_) => "no model set".into(),
        None => "model set not read".into(),
    };
    let mut lines = vec![
        format!("Scenario type: {name}{source}; {count} points of it in the world; {model_set}."),
        format!("Activity group: {} ({}).", activity.group.name(), activity.how_text()),
    ];
    let defined: Vec<String> = g.names.references_to(p.scenario).take(3).map(|r| g.names.reference_text(r)).collect();
    if !defined.is_empty() {
        lines.push(format!("Named in the plain XML: {}.", defined.join("; ")));
    }
    if let Some(carriers) = carriers(g, p.scenario) {
        lines.push(carriers);
    }
    if let Some(near) = nearby(data, g, p.position) {
        lines.push(near);
    }
    lines.push(place);
    lines.join("\n")
}

/// The objects whose extensions hold points of a type, in a line.
fn carriers(g: &Gathered, scenario: u32) -> Option<String> {
    let mut found: Vec<(u32, u32)> = g.names.carried.iter().filter_map(|c| c.scenarios.iter().find(|s| s.0 == scenario).map(|s| (s.1, c.archetype))).collect();
    if found.is_empty() {
        return None;
    }
    found.sort_unstable_by(|a, b| b.cmp(a));
    let names: Vec<String> = found.iter().take(3).map(|(n, a)| format!("{} ({n})", g.name(*a))).collect();
    Some(format!("Objects whose extensions hold points of this type: {} archetypes, most {}.", found.len(), names.join(", ")))
}

/// The named objects standing within a few metres of a place.
fn nearby(data: &Data, g: &Gathered, at: [f32; 3]) -> Option<String> {
    let mut near: Vec<(f32, u32)> = data
        .world
        .within([at[0], at[1]], 3.0)
        .into_iter()
        .map(|n| &data.world.index.placements[n as usize])
        .filter(|q| (q.position[2] - at[2]).abs() < 3.0 && vg_content::world::FINEST.contains(&q.level))
        .map(|q| (((q.position[0] - at[0]).powi(2) + (q.position[1] - at[1]).powi(2)).sqrt(), q.model))
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.dedup_by_key(|n| n.1);
    let names: Vec<String> = near.iter().take(3).map(|(d, m)| format!("{} at {d:.1} m", g.name(*m))).collect();
    (!names.is_empty()).then(|| format!("Placed within 3 m (by their origins; a hint, not a rule): {}.", names.join(", ")))
}

/// The details of a point that the index does not keep, read from its
/// directory.
pub(super) fn details(data: &Data, p: &Point) -> Option<PointDetails> {
    let archive = data.archives.get(usize::from(p.archive))?;
    let system = vg_content::image::load_system(archive.file.bytes(), &archive.items, p.item as usize).ok()??;
    vg_content::marks::point_details(&system, p.position)
}

/// Why a placement counts as a player interactable, in a line; `None`
/// if it does not.
pub(super) fn interactable_text(data: &Data, gathered: Option<&Gathered>, p: &Placement, what: Category) -> Option<String> {
    let firm = vg_content::usable::Firmness::Firm.text();
    match what {
        Category::Door => return Some(format!("Player interactable: a door ({firm}: a CExtensionDefDoor).")),
        Category::Ladder => return Some(format!("Player interactable: a ladder ({firm}: a CExtensionDefLadder).")),
        _ => {}
    }
    let u = category::usable(&data.world, p, gathered.map(|g| &g.uses))?;
    (category::of_use(u) == what).then(|| format!("Player interactable: {} ({}): {}.", what.name(), u.firmness().text(), u.why_text()))
}

/// The extension types an archetype's records carry, by name where the
/// dictionary has one (read or composed) and else by hash, and how many
/// scenario points they hold.
pub(super) fn extensions_text(g: &Gathered, archetype: u32) -> Option<String> {
    let c = g.names.carried_by(archetype)?;
    let mut types: Vec<String> = c.extensions.iter().map(|e| g.names.dictionary.exact(*e).map_or_else(|| format!("{e:08x}"), |n| n.trim_start_matches("CExtensionDef").to_owned())).collect();
    types.sort();
    let points: u32 = c.scenarios.iter().map(|s| s.1).sum();
    if points > 0 {
        types.push(format!("{points} scenario points"));
    }
    (!types.is_empty()).then(|| types.join(", "))
}

/// The name of a placement's model by the gathered names.
pub(super) fn model_name(gathered: Option<&Gathered>, model: u32) -> Option<String> {
    gathered.and_then(|g| g.names.dictionary.lower(model)).map(str::to_owned)
}

/// How far the gathering is, in a line.
pub(super) fn progress_text(task: &NamingTask) -> String {
    let (done, total) = (task.progress.done.load(Ordering::Relaxed), task.progress.total.load(Ordering::Relaxed));
    if total == 0 {
        "Names: reading the cached dictionary...".into()
    } else {
        format!("Names: gathering from the plain payloads, {done} of {total} read (once; kept in the cache folder).")
    }
}

impl super::WorldView {
    /// Starts gathering the names once the world is open, and takes
    /// them when they come: what is drawn is chosen again, coloured by
    /// what the names say.
    pub(super) fn poll_names(&mut self, ctx: &egui::Context) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if self.gathered.is_none() && self.naming.is_none() && !self.naming_failed {
            self.naming = Some(start(data, self.root.clone(), self.cache.clone(), ctx));
        }
        let Some(result) = self.naming.as_ref().and_then(|t| t.result.try_recv().ok()) else {
            if self.naming.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
            return;
        };
        self.naming = None;
        match result {
            Ok(Some(gathered)) => {
                self.gathered = Some(Arc::new(gathered));
                self.jumps.clear();
                if self.shown.is_some() {
                    self.choose(ctx);
                }
            }
            Ok(None) => self.naming_failed = true,
            Err(e) => {
                self.naming_failed = true;
                self.message = format!("Names could not be gathered: {e}");
            }
        }
    }
}

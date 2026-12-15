//! An archive's world in the window: a map of its placements seen from
//! above, on which a middle and a radius are picked, and the region
//! about it drawn in 3D with its models (`view3d.rs`, `gpu.rs`).
//!
//! The index of placements and models is read from the cache folder, or
//! built there with progress. A region's models are loaded on threads
//! of their own, nearest first, up to a budget of triangles and of
//! bytes; what is loaded goes to the GPU and the copies here are dropped.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};

use eframe::egui;
use vg_content::scene::{self, Region};
use vg_content::textures::Library;
use vg_content::patch::{Edit, Patch};
use vg_content::world::{self, Archive, ModelEntry, Placement, World};

use super::gpu::CpuModel;
use super::places;
use super::theme;
use super::tree::size_text;
use super::view_textures::{self, Decoded, Reach};
use super::view3d::{Handle, Instance, Mode, View3d, pick};

mod edits;
mod fly;
mod choose;
mod goto;
mod ground;
mod inside;
mod lights;
mod loading;
pub(crate) use loading::set_texture_budget;
mod map;
mod room_light;
mod sets;
pub(crate) mod timecycle;
mod named;
mod panel;
mod particles;
mod physics;
mod props;
mod shown;
mod people;
mod smoke;
mod tiles;
mod traffic;

use edits::*;
use loading::*;
use shown::*;
#[cfg(test)]
mod tests;

/// What a region needs of an archive, shared with the loading threads
/// (and with the Models view).
pub(super) struct Data {
    pub(super) archives: Vec<Archive>,
    pub(super) world: World,
    pub(super) library: Option<Library>,
    /// Placements in the whole world by the hash of their model's name.
    pub(super) counts: HashMap<u32, u32>,
    /// What each archive's payloads say of garments, read when a garment
    /// of that archive is first dressed (`vg_content::wardrobe`).
    pub(super) wardrobes: std::sync::Mutex<HashMap<u8, Arc<vg_content::wardrobe::Wardrobe>>>,
    /// The ground tiles, and those about the eye found so far
    /// (`ground.rs`).
    pub(super) ground: ground::Tiles,
}

impl Data {
    /// The garments' variants of archive `archive` (read once, about
    /// 0.8 s for the characters' archive).
    pub(super) fn wardrobe(&self, archive: u8) -> Arc<vg_content::wardrobe::Wardrobe> {
        if let Some(kept) = self.wardrobes.lock().ok().and_then(|w| w.get(&archive).cloned()) {
            return kept;
        }
        let read = self.archives.get(usize::from(archive)).map_or_else(Default::default, |a| vg_content::wardrobe::Wardrobe::read(a.file.bytes(), &a.items));
        let read = Arc::new(read);
        if let Ok(mut kept) = self.wardrobes.lock() {
            kept.insert(archive, Arc::clone(&read));
        }
        read
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Map,
    Region,
}

pub struct WorldView {
    cache: PathBuf,
    /// The dump's folder: its archives are the world, its texture
    /// databases the textures.
    root: PathBuf,
    task: Option<IndexTask>,
    data: Option<Arc<Data>>,
    /// The world's lights, read for the night (`world/lights.rs`).
    lights: lights::WorldLights,
    /// The title's weathers the view is lit by (`world/timecycle.rs`).
    timecycle: timecycle::Timecycle,
    /// The map's tiles, the Map's view, the minimap and the compass over
    /// the 3D view (`map.rs`, `tiles.rs`), and the ground's height found
    /// last under the eye (where, and the height if anything stands
    /// there).
    tiles: tiles::Tiles,
    map_view: map::MapView,
    minimap: map::Minimap,
    compass: bool,
    /// The side panel of the region (flying, the categories) unfolded.
    pub(super) side_open: bool,
    ground_at: Option<([f32; 2], Option<f32>)>,
    tab: Tab,
    centre: [f32; 2],
    centre_text: String,
    radius: f32,
    /// Levels of detail are chosen by the files' distances from the
    /// eye (the default); else the finest within the radius.
    by_distance: bool,
    /// Millions of triangles loaded at most.
    budget: f32,
    shown: Option<Shown>,
    view: View3d,
    message: String,
    /// The interior entered, if any (`inside.rs`).
    inside: Option<inside::Inside>,
    /// The interior left by hand: not entered again by itself until the
    /// eye has been out of it.
    left_interior: Option<usize>,
    /// A region to load once the index is there: x, y, radius.
    then_region: Option<[f32; 3]>,
    /// The edits made, by the placement's number in the index, and the
    /// steps that led to them, for taking back and doing again: (the
    /// placement, its edit before, its edit after).
    edits: HashMap<u32, Edit>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The folder patch files are kept in, as typed.
    patch_dir: String,
    /// Read the patches of `patch_dir` once the world is open.
    patches_then: bool,
    /// What is drawn is chosen again as the eye moves (with levels of
    /// detail by distance), and models left far behind are dropped.
    follow: bool,
    /// The gizmo's handle being dragged, and where the view was drawn
    /// at the last frame.
    dragging: Option<Handle>,
    last_rect: Option<egui::Rect>,
    /// Names the loaded models state in their images, by model key.
    names: HashMap<u64, String>,
    /// The boxes of the trees the loaded imposter models stand in for, by
    /// the imposters' keys: what their cards are culled by (`props.rs`).
    imposter_boxes: HashMap<u64, [[f32; 3]; 2]>,
    /// The filter of the model list, the place typed to go to, the
    /// bookmarks and the name for a new one, and per model the last of
    /// its placements flown to.
    filter: String,
    goto: String,
    bookmarks: Vec<places::Bookmark>,
    mark_name: String,
    visited: HashMap<u64, usize>,
    /// The lists of places and models open (for the self-test's picture).
    lists_open: bool,
    /// Things to do once, for the self-test: fly, wireframe, pick the
    /// placement in the middle of the view, move it.
    pub smoke: Vec<String>,
    /// The picture a self-test step waits for (`snap.rs`).
    pub snap: Option<String>,
    /// When the self-test's `wait:<seconds>` step lets the next one run.
    smoke_until: Option<std::time::Instant>,
    /// Models drawn flat: one colour per placement by its category.
    flat: bool,
    /// Models known to cover a terrain tile, by key.
    terrain: HashSet<u64>,
    /// The place typed to fly to.
    teleport: String,
    /// Per category, the placements (or points) of it in the whole world
    /// by distance from where the first jump was asked, and the next to
    /// go to.
    jumps: HashMap<u8, (Vec<u32>, usize)>,
    /// A placement (or point) to pick once it is drawn.
    then_pick: Option<u32>,
    /// The names gathered for the world, and the task gathering them
    /// (`named.rs`); whether that failed.
    gathered: Option<Arc<named::Gathered>>,
    naming: Option<named::NamingTask>,
    naming_failed: bool,
    /// What the optional sets of an interior instance hold (its
    /// `inside` number), for the last one shown (`sets.rs`).
    set_contents: Option<(u32, Vec<sets::Contents>)>,
    /// The details read of the point picked last.
    point_details: Option<(usize, Option<vg_content::marks::PointDetails>)>,
    /// A steady flight of the self-test: metres a second, seconds left.
    cruise: Option<(f32, f32)>,
    /// What is drawn being chosen again on a thread of its own while
    /// the eye moves (`choose.rs`).
    planning: Option<choose::Planning>,
    /// Where the eye was a frame ago and when, and how fast it moves
    /// (smoothed, metres a second): where it will be is planned for too.
    motion: Option<([f32; 3], std::time::Instant)>,
    velocity: [f32; 3],
    /// The simulation, the collision about the eye, walking
    /// (`physics.rs`).
    physics: physics::WorldPhysics,
    /// Parked vehicles, traffic, spawn markers (`traffic.rs`).
    traffic: traffic::Traffic,
    /// People standing at the scenario points (`people.rs`).
    people: people::Crowd,
    /// The particle effects placed and played (`particles.rs`).
    particles: particles::WorldParticles,
}

/// The product of two turns (x, y, z, w).
fn turned(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// The stored turn of a placement turned by `degrees` about the up axis
/// (seen from above, counter-clockwise). The stored turn is the inverse
/// of the drawn one, so the step is taken off behind it.
fn yawed(rotation: [f32; 4], degrees: f32) -> [f32; 4] {
    let (sin, cos) = (degrees.to_radians() * 0.5).sin_cos();
    turned(rotation, [0.0, 0.0, -sin, cos])
}

/// The height the placements about a point stand at: the middle one's.
fn ground(world: &World, centre: [f32; 2], radius: f32) -> f32 {
    let mut heights: Vec<f32> = world
        .within(centre, radius)
        .iter()
        .map(|&p| world.index.placements[p as usize].position[2])
        .collect();
    heights.sort_by(f32::total_cmp);
    heights.get(heights.len() / 2).copied().unwrap_or(0.0)
}

impl WorldView {
    pub fn new(cache: &Path, root: &Path) -> WorldView {
        WorldView {
            cache: cache.to_path_buf(),
            root: root.to_path_buf(),
            task: None,
            data: None,
            lights: lights::WorldLights::default(),
            timecycle: timecycle::Timecycle::default(),
            tiles: tiles::Tiles::default(),
            map_view: map::MapView::default(),
            minimap: map::Minimap::default(),
            compass: true,
            side_open: true,
            ground_at: None,
            tab: Tab::Map,
            centre: [0.0; 2],
            centre_text: String::new(),
            radius: 150.0,
            by_distance: true,
            budget: 6.0,
            shown: None,
            view: {
                let view = View3d { palette: named::palette(), sea: true, ..View3d::new() };
                if let Ok(mut gpu) = view.gpu.lock() {
                    gpu.set_texture_limits(STREAMED_SIDE, texture_budget() as usize);
                }
                view
            },
            message: String::new(),
            inside: None,
            left_interior: None,
            then_region: None,
            edits: HashMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            patch_dir: String::new(),
            patches_then: false,
            follow: true,
            dragging: None,
            last_rect: None,
            names: HashMap::new(),
            imposter_boxes: HashMap::new(),
            filter: String::new(),
            goto: String::new(),
            bookmarks: places::bookmarks_path().map(|p| places::load_bookmarks(&p)).unwrap_or_default(),
            mark_name: String::new(),
            visited: HashMap::new(),
            lists_open: false,
            smoke: Vec::new(),
            snap: None,
            smoke_until: None,
            flat: false,
            terrain: HashSet::new(),
            teleport: String::new(),
            jumps: HashMap::new(),
            then_pick: None,
            gathered: None,
            naming: None,
            naming_failed: false,
            point_details: None,
            set_contents: None,
            cruise: None,
            planning: None,
            motion: None,
            velocity: [0.0; 3],
            physics: physics::WorldPhysics::default(),
            traffic: traffic::Traffic::default(),
            people: people::Crowd::default(),
            particles: particles::WorldParticles::default(),
        }
    }

    /// Looks at `at` (its height the ground's where it is not given) and
    /// loads the region about it.
    fn go_to(&mut self, ctx: &egui::Context, at: [f32; 3], radius: f32) {
        self.set_centre([at[0], at[1]]);
        self.radius = radius;
        self.load_region(ctx);
        if at[2].is_finite() {
            let distance = self.view.distance;
            self.view.look_at(at, distance);
        }
    }

    fn keep_bookmarks(&mut self) {
        let kept = places::bookmarks_path().map(|p| places::save_bookmarks(&p, &self.bookmarks));
        if let Some(Err(e)) = kept {
            self.message = format!("bookmarks not kept: {e}");
        }
    }

    fn index_bar(&mut self, ui: &mut egui::Ui) {
        match &self.task {
            Some(task) => {
                let share = task.done.load(Ordering::Acquire) as f32 / 1000.0;
                ui.horizontal(|ui| {
                    ui.add(egui::ProgressBar::new(share).show_percentage().desired_width(300.0));
                    if super::kit::button(ui, super::kit::glyph::STOP, "Stop", "Stop; what is done is kept").clicked() {
                        task.stop.store(true, Ordering::Release);
                    }
                    ui.weak("Joining placements to models; what is done is kept.");
                });
            }
            None => {
                ui.horizontal(|ui| {
                    if theme::primary(ui, "Build the world index").clicked() {
                        self.start(ui.ctx());
                    }
                    ui.weak(
                        "One pass over each scanned archive of the folder: the maps' placements and the models they name.",
                    );
                });
            }
        }
    }

    /// The gizmo of the first placement picked: its arrows and ring are
    /// taken by the pointer before the camera; what to draw over the view.
    fn gizmo(&mut self, ui: &egui::Ui, rect: egui::Rect) -> Option<super::view3d::Gizmo> {
        let first = self.picked().first().copied();
        let Some((placement, data)) = first.zip(self.data.clone()) else {
            self.dragging = None;
            self.view.frozen = false;
            return None;
        };
        let p = self.effective(&data, placement);
        let gizmo = self.view.gizmo(rect, p.position).filter(|_| p.inside == 0)?;
        let (pressed, down, at, delta) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos(),
                i.pointer.delta(),
            )
        });
        if pressed {
            self.dragging = at.filter(|at| rect.contains(*at)).and_then(|at| gizmo.hit(at));
        } else if !down {
            self.dragging = None;
        }
        self.view.frozen = self.dragging.is_some();
        match self.dragging {
            Some(Handle::Axis(axis)) if delta != egui::Vec2::ZERO => {
                let mut by = [0.0; 3];
                by[axis] = gizmo.along(axis, delta);
                self.move_picked(by, !pressed);
            }
            Some(Handle::Turn) if delta.x != 0.0 => {
                let picked = self.picked();
                self.change(&picked, !pressed, |edit, p| edit.rotation = Some(yawed(p.rotation, -delta.x * 0.6)));
            }
            _ => {}
        }
        // Drawn where the placement is now.
        let p = self.effective(&data, placement);
        self.view.gizmo(rect, p.position)
    }

    fn region(&mut self, ui: &mut egui::Ui) {
        if self.shown.is_none() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.4);
                ui.label(egui::RichText::new("Pick a middle on the map and load the region").color(theme::palette().dim).size(theme::HEADING));
            });
            return;
        }
        if self.side_open {
            egui::Panel::right("categories")
                .default_size(340.0)
                .size_range(260.0..=520.0)
                .frame(super::kit::panel_frame())
                .show(ui, |ui| {
                    let started = std::time::Instant::now();
                    self.inspector(ui);
                    super::gpu::phases::ui_part(super::gpu::phases::UiPart::Inspector, started);
                });
        } else {
            egui::Panel::right("categories-folded")
                .exact_size(30.0)
                .resizable(false)
                .frame(theme::strip_frame())
                .show(ui, |ui| {
                    if theme::folded_strip(ui, "\u{2039}", "Inspector", &format!("Show the side panel ({})", super::kit::shortcut(ui.ctx(), true, "B"))) {
                        self.side_open = true;
                    }
                });
        }
        // The gizmo takes the pointer before the camera does.
        let gizmo = self.last_rect.and_then(|rect| self.gizmo(ui, rect));
        if let (Some(data), Some(shown)) = (&self.data, &self.shown) {
            self.timecycle.feed(&mut self.view, (&self.root, &self.cache), Some(&data.world.water), ui.ctx());
            self.particles.set_exhaust_sources(self.traffic.exhaust_sources(&self.physics.physics));
            self.particles.feed(&mut self.view, data, (&self.root, &self.cache), shown.circle, ui.ctx());
            self.view.indoors = self.inside.is_some();
            // The room the eye stands in sets the exposure's curve (its
            // timecycle modifier's).
            self.view.daylight.modifier = data.world.room_at(self.view.camera().eye).map_or(0, |r| r.timecycle);
            self.lights.feed(&mut self.view, data, &self.cache, shown.circle, ui.ctx());
        }
        let Some(response) = self.show_region_layers(ui) else {
            return;
        };
        let Some(shown) = &mut self.shown else {
            return;
        };
        if shown.loading.running.load(Ordering::Acquire) == 0 {
            shown.outgoing.clear();
        }
        self.last_rect = Some(response.rect);
        if shown.loading.running.load(Ordering::Acquire) > 0 {
            ui.ctx().request_repaint();
        }
        // A click picks the placement under the pointer; with Ctrl or
        // Shift it is added to those picked, or taken out.
        if let Some(at) = response.interact_pointer_pos().filter(|_| response.clicked() && self.dragging.is_none()) {
            let (origin, direction) = self.view.ray(response.rect, at);
            let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);
            let view = &self.view;
            match pick(&shown.instances, origin, direction, |i| view.shows(i)) {
                Some(n) if add => match shown.selected.iter().position(|&s| s == n) {
                    Some(at) => {
                        shown.selected.remove(at);
                    }
                    None => shown.selected.push(n),
                },
                Some(n) => shown.selected = vec![n],
                None if !add => shown.selected.clear(),
                None => {}
            }
        }
        for instance in shown.selected.iter().filter_map(|&n| shown.instances.get(n)) {
            self.view.outline(ui, response.rect, instance);
        }
        if let Some(gizmo) = gizmo {
            gizmo.draw(&ui.painter().with_clip_rect(response.rect), self.dragging);
        }
        let rect = response.rect;
        if response.hovered() && ui.input(|i| i.key_pressed(egui::Key::M)) && !ui.ctx().egui_wants_keyboard_input() {
            self.minimap.shown = !self.minimap.shown;
        }
        if self.compass {
            self.compass(ui, rect);
        }
        let started = std::time::Instant::now();
        self.minimap(ui, rect);
        super::gpu::phases::ui_part(super::gpu::phases::UiPart::Minimap, started);
        let started = std::time::Instant::now();
        self.view_controls(ui, rect);
        super::gpu::phases::ui_part(super::gpu::phases::UiPart::ViewControls, started);
        self.traffic_overlay(ui, rect);
        self.traffic_frame(&ui.ctx().clone());
        self.people_frame(&ui.ctx().clone());
        self.cruise(ui.ctx());
        self.physics_frame(&ui.ctx().clone());
        self.smoke_steps(&ui.ctx().clone(), response.rect);
        self.follow_eye(&ui.ctx().clone());
    }

    /// Draws the view; a line for the status bar.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<String> {
        self.poll_index();
        if self.data.is_none() {
            self.index_bar(ui);
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
            return Some(
                "The world: placements are read from the archive's maps and joined to its models by the hash of the model's name; the table of contents is not needed."
                    .into(),
            );
        }
        if let Some([x, y, radius]) = self.then_region.take() {
            self.set_centre([x, y]);
            // A radius of nothing only marks the middle on the map.
            if radius > 0.0 {
                self.radius = radius;
                self.load_region(ui.ctx());
            }
        }
        // The self-test may start with a flight instead of a region.
        if self.shown.is_none() && self.smoke.first().is_some_and(|s| s == "flymap") {
            self.smoke.remove(0);
            let centre = self.centre;
            self.start_fly(ui.ctx(), centre, None);
        }
        self.poll_region();
        self.poll_names(ui.ctx());
        if let Some(data) = &self.data {
            self.tiles.set_source(data, self.gathered.as_ref());
        }
        self.tiles.begin(ui.ctx());
        let started = std::time::Instant::now();
        self.controls(ui);
        super::gpu::phases::ui_part(super::gpu::phases::UiPart::Controls, started);
        ui.add_space(4.0);
        match self.tab {
            Tab::Map => self.map(ui),
            Tab::Region => self.region(ui),
        }
        self.tiles.end();
        Some(self.status())
    }

    fn status(&self) -> String {
        let Some(data) = &self.data else {
            return String::new();
        };
        let index = &data.world.index;
        let world = format!(
            "{} placements of {} maps, {} models named.",
            super::kit::thousands(index.placements.len() as u64),
            super::kit::thousands(index.counts.maps),
            super::kit::thousands(index.models.len() as u64)
        );
        let Some(shown) = &self.shown else {
            return world;
        };
        let loading = &shown.loading;
        let Ok(gpu) = self.view.gpu.lock() else {
            return world;
        };
        let state = if loading.running.load(Ordering::Acquire) > 0 {
            "loading"
        } else if loading.over_budget() {
            "budget spent"
        } else {
            "loaded"
        };
        let (atlases, atlas_bytes) = gpu.imposter_atlases();
        format!(
            "Region {state} \u{b7} {} of {} models \u{b7} {:.2} M triangles. {} failed; on the GPU {} of meshes, {} of {} textures (budget {}; {} read smaller, {} left out), {} of {atlases} imposter atlases; last frame {} of {} placements in view, {:.2} M triangles. {world}",
            super::kit::thousands((shown.loaded + shown.already) as u64),
            super::kit::thousands(loading.region.models.len() as u64),
            loading.triangles.load(Ordering::Relaxed) as f64 / 1e6,
            shown.failed,
            size_text(gpu.model_bytes as u64),
            size_text(gpu.texture_bytes as u64),
            gpu.textures(),
            size_text(texture_budget()),
            loading.textures_smaller.load(Ordering::Relaxed),
            loading.textures_left.load(Ordering::Relaxed),
            size_text(atlas_bytes as u64),
            super::kit::thousands(self.view.seen.0 as u64),
            super::kit::thousands(self.view.seen.1 as u64),
            gpu.drawn.0 as f64 / 1e6
        )
    }
}

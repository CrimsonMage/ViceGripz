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

mod fly;
mod choose;
mod goto;
mod lights;
mod map;
mod timecycle;
mod named;
mod panel;
mod props;
mod smoke;
mod tiles;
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

/// The index being read or built on a thread of its own.
struct IndexTask {
    done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    result: Receiver<Result<Data, String>>,
}

/// Textures read as pixels are read at this many texels a side at most;
/// those uploaded as they are have room for mips up to
/// [`STREAMED_SIDE`], the larger read as the camera comes near.
const TEXTURE_SIDE: u32 = 256;
const STREAMED_SIDE: u32 = 1024;
/// Bytes of textures a region takes at most; past half of it textures
/// are read at half the side (pixels) or made with room for a quarter
/// of it (plain mips, `gpu/stream.rs`).
const TEXTURE_BYTES: u64 = 512 << 20;
/// Bytes of vertices and indices a region takes at most.
const MODEL_BYTES: u64 = 1 << 30;
/// Threads that load a region's models.
const LOADERS_FEWEST: usize = 3;
const LOADERS_MOST: usize = 6;

/// Threads that load a region's models: the machine's threads less two
/// (the window and the GPU), at least three, at most six.
fn loaders() -> usize {
    // `VG_NO_AHEAD` measures against the loading before streaming ahead.
    if std::env::var_os("VG_NO_AHEAD").is_some() {
        return LOADERS_FEWEST;
    }
    let threads = std::thread::available_parallelism().map_or(LOADERS_FEWEST, std::num::NonZero::get);
    threads.saturating_sub(2).clamp(LOADERS_FEWEST, LOADERS_MOST)
}
/// Following the eye: the share of the radius it moves before what is
/// drawn is chosen again, and the share past a placement's range it
/// stays drawn (so that levels of detail do not flip on a border).
const FOLLOW_STEP: f32 = 0.1;
const FOLLOW_SLACK: f32 = 0.1;
/// Flying the whole map: the radius set (the eye sees four times as
/// far, by the files' levels of detail), the height above the ground
/// a flight starts at, and its speed in metres a second.
const FLY_RADIUS: f32 = 750.0;
const FLY_HEIGHT: f32 = 150.0;
const FLY_SPEED: f32 = 60.0;
/// Scenario points are shown no farther than this from the eye.
const POINT_RANGE: f32 = 600.0;
/// The key of the marker model scenario points are drawn with, and the
/// numbers of their instances (above every placement's number).
const MARKER: u64 = u64::MAX - 1;
const POINT_BASE: u32 = 1 << 31;
/// A marker's height in metres.
const MARKER_SIZE: f32 = 1.6;

/// `library` with its BCPack parts kept decoded in the cache folder
/// (`vg_content::bccache`), unless `VG_TEXTURE_CACHE=off` says not to
/// (to measure a cold read).
fn keep_decoded(library: Library, cache: &Path) -> Library {
    if std::env::var("VG_TEXTURE_CACHE").is_ok_and(|v| v == "off") {
        return library;
    }
    library.with_decoded_cache(cache)
}

/// A model's key on the GPU: the same for the same model in any region.
fn key(entry: &ModelEntry) -> u64 {
    u64::from(entry.archive) << 56 | u64::from(entry.item & 0xff_ffff) << 32 | u64::from(entry.at)
}

/// One step that can be taken back: per placement its edit before and
/// after.
type Step = Vec<(u32, Edit, Edit)>;
enum Loaded {
    /// A model: its key, its buffers, the name it states, whether its
    /// meshes cover a terrain tile.
    Model(u64, CpuModel, Option<String>, bool),
    Texture(u64, Decoded),
    Failed,
}

/// A region being loaded: what the threads share.
struct Loading {
    data: Arc<Data>,
    region: Region,
    next: AtomicUsize,
    stop: AtomicBool,
    triangles: AtomicU64,
    model_bytes: AtomicU64,
    texture_bytes: AtomicU64,
    budget: u64,
    asked: Mutex<HashSet<u64>>,
    /// Models on the GPU already: not loaded again.
    present: HashSet<u64>,
    /// Threads still running.
    running: AtomicUsize,
    /// Models are loaded for the flat mode: points only, no textures.
    flat: bool,
}

impl Loading {
    fn over_budget(&self) -> bool {
        self.triangles.load(Ordering::Relaxed) >= self.budget
            || self.model_bytes.load(Ordering::Relaxed) >= MODEL_BYTES
    }

    /// The model in `slot`: the region's models, then those wanted soon.
    fn entry(&self, slot: usize) -> Option<&vg_content::world::ModelEntry> {
        let drawn = self.region.models.len();
        self.region.models.get(slot).or_else(|| self.region.prefetch.get(slot.checked_sub(drawn)?))
    }

    /// Loads the model in `slot` and the textures it is the first to
    /// name.
    fn load(&self, slot: usize, out: &SyncSender<Loaded>) -> bool {
        let data = &self.data;
        let Some(entry) = self.entry(slot) else {
            return false;
        };
        if self.present.contains(&key(entry)) {
            return true;
        }
        let Ok(model) = scene::load(&data.archives, entry) else {
            return out.send(Loaded::Failed).is_ok();
        };
        let terrain = model.parts.iter().any(|p| scene::covers_its_tile(&p.mesh));
        if self.flat {
            let cpu = CpuModel::flat(&model);
            self.triangles.fetch_add(cpu.triangles() as u64, Ordering::Relaxed);
            self.model_bytes.fetch_add(cpu.bytes() as u64, Ordering::Relaxed);
            return out.send(Loaded::Model(key(entry), cpu, model.name, terrain)).is_ok();
        }
        let looks = scene::part_looks(&model, data.library.as_ref());
        if !self.textures(&looks, out) {
            return false;
        }
        let cpu = CpuModel::new(&model, &looks);
        self.triangles.fetch_add(cpu.triangles() as u64, Ordering::Relaxed);
        self.model_bytes.fetch_add(cpu.bytes() as u64, Ordering::Relaxed);
        out.send(Loaded::Model(key(entry), cpu, model.name, terrain)).is_ok()
    }

    /// Reads the textures of `looks` no thread asked for before, several
    /// side by side, while the budget lasts; whether `out` still takes
    /// them.
    fn textures(&self, looks: &[vg_content::look::Look], out: &SyncSender<Loaded>) -> bool {
        let Some(library) = self.data.library.as_ref() else {
            return true;
        };
        let first = |id: &u64| self.asked.lock().is_ok_and(|mut asked| asked.insert(*id));
        let ids: Vec<u64> = looks.iter().flat_map(vg_content::look::Look::ids).filter(first).collect();
        let taken = self.texture_bytes.load(Ordering::Relaxed);
        if ids.is_empty() || taken >= TEXTURE_BYTES {
            return true;
        }
        let side = if taken >= TEXTURE_BYTES / 2 { TEXTURE_SIDE / 2 } else { TEXTURE_SIDE };
        for (id, decoded) in view_textures::decode_all(&ids, |id| view_textures::decode(library, id, side, Reach::Base)) {
            self.texture_bytes.fetch_add(decoded.gpu_bytes() as u64, Ordering::Relaxed);
            if out.send(Loaded::Texture(id, decoded)).is_err() {
                return false;
            }
        }
        true
    }

    /// A loading thread: the models in order, nearest first, then those
    /// wanted soon, until the budget is spent or the region is given up.
    fn run(&self, out: &SyncSender<Loaded>, wake: &egui::Context) {
        loop {
            let slot = self.next.fetch_add(1, Ordering::Relaxed);
            let go_on = slot < self.region.models.len() + self.region.prefetch.len()
                && !self.stop.load(Ordering::Relaxed)
                && !self.over_budget();
            if !go_on || !self.load(slot, out) {
                break;
            }
            wake.request_repaint();
        }
        self.running.fetch_sub(1, Ordering::Release);
        wake.request_repaint();
    }
}

/// A region on screen.
struct Shown {
    loading: Arc<Loading>,
    incoming: Receiver<Loaded>,
    instances: Vec<Instance>,
    /// The number in the index of each instance's placement.
    placements: Vec<u32>,
    /// The instances picked, the first the one the fields show.
    selected: Vec<usize>,
    /// Where the eye was when what is drawn was chosen, and the circle
    /// it was chosen from (its middle and radius, seen from above).
    chosen_at: [f32; 3],
    circle: ([f32; 2], f32),
    loaded: usize,
    failed: usize,
    /// What the plan before drew and this one does not (coarser stand-ins
    /// left behind as the eye came nearer, finer ones as it went away):
    /// drawn on while this plan's models load, as the title draws a
    /// stand-in until the finer models it stands in for are there, so a
    /// flight leaves no holes where they are still loading.
    outgoing: Vec<Instance>,
    /// The props of instance lists, a layer of their own (`props.rs`).
    props: Vec<Instance>,
}

impl Shown {
    /// The instances to draw now: the plan's, and while its models load
    /// what the plan before drew in their place.
    fn drawn(&self) -> std::borrow::Cow<'_, [Instance]> {
        if self.outgoing.is_empty() || self.loading.running.load(Ordering::Acquire) == 0 {
            return std::borrow::Cow::Borrowed(&self.instances);
        }
        let mut all = self.instances.clone();
        all.extend_from_slice(&self.outgoing);
        std::borrow::Cow::Owned(all)
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.loading.stop.store(true, Ordering::Relaxed);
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
    /// eye; else the finest within the radius.
    by_distance: bool,
    /// Millions of triangles loaded at most.
    budget: f32,
    shown: Option<Shown>,
    view: View3d,
    message: String,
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

/// An edit in a line: which placement, and what changed.
fn edit_line(data: &Data, p: &Placement, edit: &Edit) -> String {
    let archive = data
        .archives
        .get(usize::from(p.archive))
        .and_then(|a| a.path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut what = Vec::new();
    if edit.deleted {
        what.push("deleted (a scale of nothing: untested with the game)".to_owned());
    }
    if let Some(at) = edit.position {
        what.push(format!("at ({:.2}, {:.2}, {:.2})", at[0], at[1], at[2]));
    }
    if edit.rotation.is_some() {
        what.push("turned".to_owned());
    }
    if let Some(scale) = edit.scale {
        what.push(format!("scaled {:.2} across, {:.2} up", scale[0], scale[1]));
    }
    format!("entity {} of the map at payload {} of {archive}: {}", p.ordinal, p.item, what.join(", "))
}

/// Edits by placement as patches: added to `empty` (one per archive).
fn patches_of(mut patches: Vec<Patch>, edits: &HashMap<u32, Edit>, placements: &[Placement]) -> Vec<Patch> {
    for (&placement, edit) in edits {
        let p = &placements[placement as usize];
        if let Some(patch) = patches.get_mut(usize::from(p.archive)) {
            *patch.edit(p.item, p.ordinal) = *edit;
        }
    }
    patches
}

/// The edits of `patches` (one per archive) by the number of the
/// placement they name. An interior's entities are named by none.
fn edits_of(patches: &[Patch], placements: &[Placement]) -> Vec<(u32, Edit)> {
    placements
        .iter()
        .enumerate()
        .filter(|(_, p)| p.inside == 0)
        .filter_map(|(n, p)| {
            let edit = patches.get(usize::from(p.archive))?.edits.get(&(p.item, p.ordinal))?;
            Some((n as u32, *edit))
        })
        .collect()
}

fn open_data(
    cache: &Path,
    root: &Path,
    progress: impl FnMut(&Path, usize, usize) -> bool,
) -> Result<Data, String> {
    let opened = world::open(cache, root, progress).map_err(|e| e.to_string())?;
    let mut counts = HashMap::new();
    for p in &opened.world.index.placements {
        *counts.entry(p.model).or_insert(0) += 1;
    }
    Ok(Data {
        counts,
        wardrobes: std::sync::Mutex::default(),
        archives: opened.archives,
        world: opened.world,
        library: Library::open(root).ok().map(|(library, _)| keep_decoded(library.with_cache(cache), cache)),
    })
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
            by_distance: false,
            budget: 6.0,
            shown: None,
            view: {
                let view = View3d { palette: named::palette(), sea: true, ..View3d::new() };
                if let Ok(mut gpu) = view.gpu.lock() {
                    gpu.set_texture_limits(STREAMED_SIDE, TEXTURE_BYTES as usize);
                }
                view
            },
            message: String::new(),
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
            filter: String::new(),
            goto: String::new(),
            bookmarks: places::bookmarks_path().map(|p| places::load_bookmarks(&p)).unwrap_or_default(),
            mark_name: String::new(),
            visited: HashMap::new(),
            lists_open: false,
            smoke: Vec::new(),
            snap: None,
            flat: false,
            terrain: HashSet::new(),
            teleport: String::new(),
            jumps: HashMap::new(),
            then_pick: None,
            gathered: None,
            naming: None,
            naming_failed: false,
            point_details: None,
            cruise: None,
            planning: None,
            motion: None,
            velocity: [0.0; 3],
        }
    }

    /// Reads the patches under `dir` once the world is open, and keeps
    /// Save's folder there.
    pub fn patches_when_ready(&mut self, dir: Option<PathBuf>) {
        if let Some(dir) = dir {
            self.patch_dir = dir.display().to_string();
            self.patches_then = true;
        }
    }

    /// A placement as edited.
    fn effective(&self, data: &Data, placement: u32) -> Placement {
        let base = data.world.index.placements[placement as usize];
        self.edits.get(&placement).map_or(base, |e| e.applied(&base))
    }

    /// Sets the edit of a placement and moves it in the region shown.
    fn set_edit(&mut self, placement: u32, edit: Edit) {
        if edit.is_empty() {
            self.edits.remove(&placement);
        } else {
            self.edits.insert(placement, edit);
        }
        let Some(data) = self.data.clone() else {
            return;
        };
        let matrix = self.effective(&data, placement).matrix();
        if let Some(shown) = &mut self.shown {
            for (n, _) in shown.placements.iter().enumerate().filter(|(_, p)| **p == placement) {
                shown.instances[n].matrix = matrix;
            }
        }
    }

    /// Changes the edits of `placements` by `change`, as one step that
    /// can be taken back; `same_step` adds it to the step before if that
    /// was of the same placements (a drag). An interior's entity is left
    /// as it is: its record is the interior's, not the map's.
    fn change(&mut self, placements: &[u32], same_step: bool, change: impl Fn(&mut Edit, &Placement)) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let mut step = Step::new();
        for &placement in placements {
            if data.world.index.placements.get(placement as usize).is_none_or(|p| p.inside != 0) {
                continue;
            }
            let before = self.edits.get(&placement).copied().unwrap_or_default();
            let mut after = before;
            change(&mut after, &self.effective(&data, placement));
            if after != before {
                step.push((placement, before, after));
            }
        }
        if step.is_empty() {
            return;
        }
        for &(placement, _, after) in &step {
            self.set_edit(placement, after);
        }
        let same = |last: &Step| last.iter().map(|s| s.0).eq(step.iter().map(|s| s.0));
        match self.undo.last_mut() {
            Some(last) if same_step && same(last) => {
                for (old, new) in last.iter_mut().zip(&step) {
                    old.2 = new.2;
                }
            }
            _ => self.undo.push(step),
        }
        self.redo.clear();
    }

    fn step_back(&mut self) {
        if let Some(step) = self.undo.pop() {
            for &(placement, before, _) in &step {
                self.set_edit(placement, before);
            }
            self.redo.push(step);
        }
    }

    fn step_again(&mut self) {
        if let Some(step) = self.redo.pop() {
            for &(placement, _, after) in &step {
                self.set_edit(placement, after);
            }
            self.undo.push(step);
        }
    }

    /// The placements picked, by their numbers in the index.
    fn picked(&self) -> Vec<u32> {
        self.shown
            .as_ref()
            .map(|s| s.selected.iter().map(|&n| s.placements[n]).filter(|&p| p < POINT_BASE).collect())
            .unwrap_or_default()
    }

    /// The scenario point picked first, by its number.
    fn picked_point(&self) -> Option<usize> {
        let shown = self.shown.as_ref()?;
        let first = shown.placements[*shown.selected.first()?];
        (first >= POINT_BASE).then(|| (first - POINT_BASE) as usize)
    }

    /// Moves the placements picked by `by`, together.
    fn move_picked(&mut self, by: [f32; 3], same_step: bool) {
        self.change(&self.picked(), same_step, |edit, p| {
            edit.position = Some(std::array::from_fn(|i| p.position[i] + by[i]));
        });
    }

    /// The edits as patches, one per archive.
    fn patches(&self, data: &Data) -> Vec<Patch> {
        let empty = data.archives.iter().map(|a| Patch::of(&a.path, a.file.bytes())).collect();
        patches_of(empty, &self.edits, &data.world.index.placements)
    }

    fn save_patches(&mut self) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let dir = PathBuf::from(self.patch_dir.trim());
        let outside = vg_content::ensure_outside_repo(&dir).map_err(|e| e.to_string());
        let saved = outside.and_then(|()| {
            let patches = self.patches(&data);
            patches.iter().try_for_each(|p| p.save(&dir)).map_err(|e| e.to_string())
        });
        self.message = match saved {
            Ok(()) => format!("{} edits kept in {}", self.edits.len(), dir.display()),
            Err(e) => e,
        };
    }

    fn load_patches(&mut self) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let dir = PathBuf::from(self.patch_dir.trim());
        let patches = match vg_content::patch::load(&dir, &data.archives) {
            Ok(patches) => patches,
            Err(e) => {
                self.message = e;
                return;
            }
        };
        for placement in std::mem::take(&mut self.edits).into_keys() {
            self.set_edit(placement, Edit::default());
        }
        self.undo.clear();
        self.redo.clear();
        for (placement, edit) in edits_of(&patches, &data.world.index.placements) {
            self.set_edit(placement, edit);
        }
        self.message = format!("{} edits read from {}", self.edits.len(), dir.display());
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

    /// Whether every scanned archive of the folder has its world index
    /// (the world opens at once then).
    pub fn has_index(&self) -> bool {
        let archives = vg_content::stats::files(&self.root).unwrap_or_default();
        let scanned = |p: &&PathBuf| vg_content::scan::index_path(&self.cache, p).exists();
        let mut scanned = archives.iter().filter(scanned).peekable();
        scanned.peek().is_some() && scanned.all(|p| world::index_path(&self.cache, p).exists())
    }

    /// Reads the indexes, or builds them, on a thread of its own.
    pub fn start(&mut self, ctx: &egui::Context) {
        if self.task.is_some() || self.data.is_some() {
            return;
        }
        let (done, stop) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let (send, result) = sync_channel(1);
        let (cache, root, ctx) = (self.cache.clone(), self.root.clone(), ctx.clone());
        let (told, stopped) = (Arc::clone(&done), Arc::clone(&stop));
        std::thread::spawn(move || {
            let data = open_data(&cache, &root, |_, at, items| {
                told.store((at * 1000 / items.max(1)) as u64, Ordering::Release);
                ctx.request_repaint();
                !stopped.load(Ordering::Acquire)
            });
            let _ = send.send(data);
            ctx.request_repaint();
        });
        self.task = Some(IndexTask { done, stop, result });
    }

    /// Loads the region about (x, y) once the index is there.
    pub fn region_when_ready(&mut self, region: [f32; 3]) {
        self.then_region = Some(region);
    }

    /// Nothing is being read, loaded or uploaded.
    pub fn settled(&self) -> bool {
        // The GPU takes what is loaded only while the region is drawn.
        let region = self.tab == Tab::Region;
        let loading = region && self.shown.as_ref().is_some_and(|s| s.loading.running.load(Ordering::Acquire) > 0);
        let uploaded = !region || self.view.gpu.lock().is_ok_and(|gpu| gpu.settled());
        let map_step = self.smoke.first().is_some_and(|s| s.starts_with("map") || (self.tab == Tab::Map && s.starts_with("tab:")));
        let stepping = (!self.smoke.is_empty() && self.shown.is_some()) || self.cruise.is_some() || map_step;
        let naming = self.naming.is_some();
        // The tiles shown are drawn (the Map's, or the minimap's).
        let map_shown = self.data.is_some() && (!region || (self.minimap.shown && self.shown.is_some()));
        let tiles = map_shown && self.tiles.pending();
        self.task.is_none() && self.then_region.is_none() && !loading && uploaded && !stepping && !naming && !tiles && self.lights.settled() && self.timecycle.settled()
    }

    fn poll_index(&mut self) {
        let Some(result) = self.task.as_ref().and_then(|t| t.result.try_recv().ok()) else {
            return;
        };
        self.task = None;
        match result {
            Ok(data) => {
                let (low, high) = data.world.extent();
                self.set_centre([(low[0] + high[0]) * 0.5, (low[1] + high[1]) * 0.5]);
                self.data = Some(Arc::new(data));
                if std::mem::take(&mut self.patches_then) {
                    self.load_patches();
                }
            }
            Err(e) => self.message = e,
        }
    }

    fn set_centre(&mut self, centre: [f32; 2]) {
        self.centre = centre;
        self.centre_text = format!("{:.0}, {:.0}", centre[0], centre[1]);
    }

    /// Starts loading the region about the middle picked.
    fn load_region(&mut self, ctx: &egui::Context) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let height = ground(&data.world, self.centre, self.radius.min(500.0));
        let target = [self.centre[0], self.centre[1], height];
        self.view.look_at(target, self.radius.min(2000.0) * 1.3);
        if let Ok(mut gpu) = self.view.gpu.lock() {
            gpu.clear();
        }
        self.shown = None;
        self.choose(ctx);
        self.tab = Tab::Region;
    }

    /// Hands what the loading threads sent to the GPU.
    fn poll_region(&mut self) {
        let mut newly_terrain = Vec::new();
        let started = std::time::Instant::now();
        self.take_loaded(&mut newly_terrain);
        super::frames::note(super::frames::Part::Take, started);
        // Models found to be terrain colour their placements so.
        let (Some(data), Some(shown)) = (self.data.clone(), self.shown.as_ref()) else {
            return;
        };
        if newly_terrain.is_empty() {
            return;
        }
        let changed: Vec<(usize, u8)> = shown
            .instances
            .iter()
            .enumerate()
            .filter(|(_, i)| newly_terrain.contains(&i.model))
            .map(|(n, i)| (n, self.classify(&data, shown.placements[n], i.model).0))
            .collect();
        if let Some(shown) = &mut self.shown {
            for (n, category) in changed {
                shown.instances[n].category = category;
            }
        }
    }

    fn take_loaded(&mut self, newly_terrain: &mut Vec<u64>) {
        let Some(shown) = &mut self.shown else {
            return;
        };
        let Ok(mut gpu) = self.view.gpu.lock() else {
            return;
        };
        // No more than the GPU takes in a few frames waits there.
        for _ in 0..32 {
            if !gpu.has_room() {
                break;
            }
            match shown.incoming.try_recv() {
                Ok(Loaded::Model(key, model, name, terrain)) => {
                    shown.loaded += 1;
                    if let Some(name) = name {
                        self.names.insert(key, name);
                    }
                    if terrain && self.terrain.insert(key) {
                        newly_terrain.push(key);
                    }
                    if !gpu.has_model(key) {
                        gpu.add_model(key, model);
                    }
                }
                Ok(Loaded::Texture(id, decoded)) => decoded.give(&mut gpu, id),
                Ok(Loaded::Failed) => shown.failed += 1,
                Err(_) => break,
            }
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
                ui.label(egui::RichText::new("Pick a middle on the map and load the region").color(theme::palette().dim).size(15.0));
            });
            return;
        }
        if self.side_open {
            egui::Panel::right("categories")
                .default_size(340.0)
                .size_range(260.0..=520.0)
                .frame(super::kit::panel_frame())
                .show(ui, |ui| self.inspector(ui));
        } else {
            egui::Panel::right("categories-folded")
                .exact_size(30.0)
                .resizable(false)
                .frame(theme::strip_frame())
                .show(ui, |ui| {
                    if theme::folded_strip(ui, "\u{2039}", "Inspector", "Show the side panel (Ctrl+Shift+B)") {
                        self.side_open = true;
                    }
                });
        }
        self.view_controls(ui);
        ui.add_space(4.0);
        // The gizmo takes the pointer before the camera does.
        let gizmo = self.last_rect.and_then(|rect| self.gizmo(ui, rect));
        if let (Some(data), Some(shown)) = (&self.data, &self.shown) {
            self.timecycle.feed(&mut self.view, (&self.root, &self.cache), &data.world.water, ui.ctx());
            self.lights.feed(&mut self.view, data, &self.cache, shown.circle, ui.ctx());
        }
        let Some(shown) = &mut self.shown else {
            return;
        };
        let idle = shown.loading.running.load(Ordering::Acquire) == 0 && self.planning.is_none();
        crate::gui::frames::REGION_IDLE.store(idle, Ordering::Relaxed);
        let response = self.view.show_layers(ui, &[&shown.drawn(), &shown.props]);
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
        self.minimap(ui, rect);
        self.cruise(ui.ctx());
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
        self.controls(ui);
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
            index.placements.len(),
            index.counts.maps,
            index.models.len()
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
        format!(
            "Region {state} \u{b7} {} of {} models \u{b7} {:.2} M triangles. {} failed; on the GPU {} of meshes, {} of {} textures; last frame {} of {} placements in view, {:.2} M triangles. {world}",
            shown.loaded,
            loading.region.models.len(),
            loading.triangles.load(Ordering::Relaxed) as f64 / 1e6,
            shown.failed,
            size_text(gpu.model_bytes as u64),
            size_text(gpu.texture_bytes as u64),
            gpu.textures(),
            self.view.seen.0,
            self.view.seen.1,
            gpu.drawn.0 as f64 / 1e6
        )
    }
}

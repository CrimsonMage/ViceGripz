//! Reading the world and loading a region: the index on a thread of its
//! own, the models and textures of a region on threads of their own.

use super::*;

/// The index being read or built on a thread of its own.
pub(super) struct IndexTask {
    pub(super) done: Arc<AtomicU64>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) result: Receiver<Result<Data, String>>,
}

/// Textures read as pixels are read at this many texels a side at most;
/// those uploaded as they are have room for mips up to
/// [`STREAMED_SIDE`], the larger read as the camera comes near.
pub(super) const TEXTURE_SIDE: u32 = 256;
pub(super) const STREAMED_SIDE: u32 = 1024;
/// The ground tiles' maps are read whole (`ground.rs`): the kind maps
/// are read texel by texel, the largest (the weights) 2048 a side.
const GROUND_MAP_SIDE: u32 = 2048;
/// The ground kinds' own textures (the cliffs', repeating every 4 m) are
/// read at most this many texels a side (the title's are 512 to 1024): a
/// tile has up to 81 kinds of three textures.
const KIND_TEXTURE_SIDE: u32 = 512;
/// Bytes of textures the world's view keeps on the GPU, from the video
/// memory ([`set_texture_budget`]): past half of it textures are read at
/// half the side, past all of it at a quarter (so a near tree still gets
/// its colours, read first as the nearest models load first), past half
/// as much again none. When a region is chosen the models no longer
/// drawn are dropped, the farthest first, while textures take more than
/// half of it (their textures go with the last model using them).
pub(super) fn texture_budget() -> u64 {
    *TEXTURE_BUDGET.get().unwrap_or(&FALLBACK_BUDGET)
}

static TEXTURE_BUDGET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
/// Without a known video memory (or before the GPU is set up).
const FALLBACK_BUDGET: u64 = 512 << 20;
/// The share of the video memory textures may take, and the bounds.
const VIDEO_SHARE: u64 = 4;
const BUDGET_FEWEST: u64 = 512 << 20;
const BUDGET_MOST: u64 = 4 << 30;

/// Sets the world's texture budget from the adapter's video memory: a
/// quarter of it, within 512 MiB and 4 GiB. The memory is
/// `VG_VIDEO_MIB` if set, else what the driver reports outside wgpu
/// (which does not say): `nvidia-smi` for NVIDIA, the amdgpu memory
/// files for AMD; else 1 GiB of budget on a discrete GPU, 512 MiB
/// otherwise.
pub(crate) fn set_texture_budget(info: &eframe::egui_wgpu::wgpu::AdapterInfo) {
    let budget = video_memory(info).map_or_else(
        || if info.device_type == eframe::egui_wgpu::wgpu::DeviceType::DiscreteGpu { 1 << 30 } else { FALLBACK_BUDGET },
        |bytes| (bytes / VIDEO_SHARE).clamp(BUDGET_FEWEST, BUDGET_MOST),
    );
    let _ = TEXTURE_BUDGET.set(budget);
}

/// The adapter's video memory in bytes, where it can be told.
fn video_memory(info: &eframe::egui_wgpu::wgpu::AdapterInfo) -> Option<u64> {
    let mib = |text: &str| text.trim().lines().next()?.trim().parse::<u64>().ok().map(|m| m << 20);
    if let Some(m) = std::env::var("VG_VIDEO_MIB").ok().as_deref().and_then(mib) {
        return Some(m);
    }
    const NVIDIA: u32 = 0x10de;
    const AMD: u32 = 0x1002;
    match info.vendor {
        NVIDIA => {
            let out = std::process::Command::new("nvidia-smi").args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"]).output().ok()?;
            mib(std::str::from_utf8(&out.stdout).ok()?)
        }
        AMD => std::fs::read_dir("/sys/class/drm").ok()?.flatten().find_map(|card| {
            std::fs::read_to_string(card.path().join("device/mem_info_vram_total")).ok()?.trim().parse().ok()
        }),
        _ => None,
    }
}
/// Bytes of vertices and indices a region takes at most.
pub(super) const MODEL_BYTES: u64 = 1 << 30;
/// Threads that load a region's models.
pub(super) const LOADERS_FEWEST: usize = 3;
pub(super) const LOADERS_MOST: usize = 6;

/// Threads that load a region's models: the machine's threads less two
/// (the window and the GPU), at least three, at most six.
pub(super) fn loaders() -> usize {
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
pub(super) const FOLLOW_STEP: f32 = 0.1;
pub(super) const FOLLOW_SLACK: f32 = 0.1;
/// Flying the whole map: the radius set (the eye sees four times as
/// far, by the files' levels of detail), the height above the ground
/// a flight starts at, and its speed in metres a second.
pub(super) const FLY_RADIUS: f32 = 750.0;
pub(super) const FLY_HEIGHT: f32 = 150.0;
pub(super) const FLY_SPEED: f32 = 60.0;
/// Scenario points are shown no farther than this from the eye.
pub(super) const POINT_RANGE: f32 = 600.0;
/// The key of the marker model scenario points are drawn with, and the
/// numbers of their instances (above every placement's number).
pub(super) const MARKER: u64 = u64::MAX - 1;
pub(super) const POINT_BASE: u32 = 1 << 31;
/// A marker's height in metres.
pub(super) const MARKER_SIZE: f32 = 1.6;

/// `library` with its BCPack parts kept decoded in the cache folder
/// (`vg_content::bccache`), unless `VG_TEXTURE_CACHE=off` says not to
/// (to measure a cold read).
pub(super) fn keep_decoded(library: Library, cache: &Path) -> Library {
    if std::env::var("VG_TEXTURE_CACHE").is_ok_and(|v| v == "off") {
        return library;
    }
    library.with_decoded_cache(cache)
}

/// A model's key on the GPU: the same for the same model in any region.
pub(super) fn key(entry: &ModelEntry) -> u64 {
    u64::from(entry.archive) << 56 | u64::from(entry.item & 0xff_ffff) << 32 | u64::from(entry.at)
}

pub(super) enum Loaded {
    /// A model: its key, its buffers, the name it states, whether its
    /// meshes cover a terrain tile.
    Model(u64, CpuModel, Option<String>, bool),
    /// A tree's imposter model: its key, the name it states, and its
    /// tree's model, which its card's atlas is drawn from
    /// (`gpu/imposter.rs`).
    Imposter(u64, Option<String>, Box<CpuModel>, [[f32; 3]; 2]),
    Texture(u64, Decoded),
    /// The title's detail atlas (`view_textures::detail_atlas`).
    Detail(std::sync::Arc<crate::gui::gpu::DetailAtlas>),
    /// The title's stars texture (`view_textures::stars`).
    Stars(std::sync::Arc<crate::gui::gpu::SkyTexture>),
    Clouds(std::sync::Arc<crate::gui::gpu::clouds::CloudTextures>),
    /// The standing water's tint maps' keys (`view_textures::
    /// weather_map_keys`), sent after their textures.
    WeatherMaps([u64; 2]),
    /// The ground tiles about the eye (`ground.rs`), sent after their
    /// textures.
    GroundTiles(Vec<std::sync::Arc<crate::gui::gpu::ground::NearTile>>),
    Failed,
}

/// Sends the standing water's tint maps, their textures first, where
/// the dump has them; false once the receiver is gone.
fn send_weather_maps(library: &vg_content::textures::Library, out: &SyncSender<Loaded>) -> bool {
    let Some(keys) = view_textures::weather_map_keys(library) else {
        return true;
    };
    let side = view_textures::WEATHER_MAP_SIDE;
    for id in keys {
        let Some(decoded) = view_textures::decode(library, id, side, Reach::Side(side)) else {
            return true;
        };
        if out.send(Loaded::Texture(id, decoded)).is_err() {
            return false;
        }
    }
    out.send(Loaded::WeatherMaps(keys)).is_ok()
}

/// A region being loaded: what the threads share.
pub(super) struct Loading {
    pub(super) data: Arc<Data>,
    pub(super) region: Region,
    pub(super) next: AtomicUsize,
    pub(super) stop: AtomicBool,
    pub(super) triangles: AtomicU64,
    pub(super) model_bytes: AtomicU64,
    pub(super) texture_bytes: AtomicU64,
    /// Textures read smaller than asked for, and left out, past the
    /// texture budget (shown in the region's line).
    pub(super) textures_smaller: AtomicU64,
    pub(super) textures_left: AtomicU64,
    pub(super) budget: u64,
    pub(super) asked: Mutex<HashSet<u64>>,
    /// Models on the GPU already: not loaded again.
    pub(super) present: HashSet<u64>,
    /// Threads still running.
    pub(super) running: AtomicUsize,
    /// Models are loaded for the flat mode: points only, no textures.
    pub(super) flat: bool,
    /// When the threads started, and how many (the last to finish logs
    /// how long the region took).
    pub(super) started: std::time::Instant,
    pub(super) threads: usize,
    /// Where the eye is (x, y), and whether a thread has sent the ground
    /// tiles about it.
    pub(super) eye: [f32; 2],
    pub(super) ground_sent: AtomicBool,
}

impl Loading {
    pub(super) fn over_budget(&self) -> bool {
        self.triangles.load(Ordering::Relaxed) >= self.budget
            || self.model_bytes.load(Ordering::Relaxed) >= MODEL_BYTES
    }

    /// The model in `slot`: the region's models, then those wanted soon.
    pub(super) fn entry(&self, slot: usize) -> Option<&vg_content::world::ModelEntry> {
        let drawn = self.region.models.len();
        self.region.models.get(slot).or_else(|| self.region.prefetch.get(slot.checked_sub(drawn)?))
    }

    /// Loads the model in `slot` and the textures it is the first to
    /// name.
    pub(super) fn load(&self, slot: usize, out: &SyncSender<Loaded>) -> bool {
        let data = &self.data;
        let Some(entry) = self.entry(slot) else {
            return false;
        };
        if self.present.contains(&key(entry)) {
            return true;
        }
        // Every level of detail, for each placement to draw the one its
        // distance takes; the flat mode, which merges the parts, the
        // finest alone.
        let read = if self.flat { scene::load } else { scene::load_levels };
        let Ok(mut model) = read(&data.archives, entry) else {
            return out.send(Loaded::Failed).is_ok();
        };
        // A lighting proxy is kept on the GPU empty: placed, never drawn.
        if scene::lights_only(&model) {
            model.parts.clear();
        }
        let terrain = model.parts.iter().any(|p| scene::covers_its_tile(&p.mesh));
        if self.flat {
            let cpu = CpuModel::flat(&model);
            self.triangles.fetch_add(cpu.triangles() as u64, Ordering::Relaxed);
            self.model_bytes.fetch_add(cpu.bytes() as u64, Ordering::Relaxed);
            return out.send(Loaded::Model(key(entry), cpu, model.name, terrain)).is_ok();
        }
        if let Some(tree) = model.name.as_deref().and_then(vg_content::look::flora::imposter_of).and_then(|name| data.world.model(name)) {
            return self.load_imposter(key(entry), model.name.clone(), tree, out);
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

    /// Loads the tree `tree` an imposter model (`key`, named `name`)
    /// stands in for, with its textures: the imposter is drawn as a card
    /// over an atlas of it (`gpu/imposter.rs`), not as its own model (a
    /// stack of squares with placeholder textures).
    fn load_imposter(&self, key: u64, name: Option<String>, tree: &vg_content::world::ModelEntry, out: &SyncSender<Loaded>) -> bool {
        let Ok(model) = scene::load(&self.data.archives, tree) else {
            return out.send(Loaded::Failed).is_ok();
        };
        let looks = scene::part_looks(&model, self.data.library.as_ref());
        if !self.textures(&looks, out) {
            return false;
        }
        let cpu = CpuModel::new(&model, &looks);
        self.triangles.fetch_add(2, Ordering::Relaxed);
        out.send(Loaded::Imposter(key, name, Box::new(cpu), [tree.low, tree.high])).is_ok()
    }

    /// Reads the textures of `looks` no thread asked for before, several
    /// side by side, while the budget lasts; whether `out` still takes
    /// them.
    pub(super) fn textures(&self, looks: &[vg_content::look::Look], out: &SyncSender<Loaded>) -> bool {
        let Some(library) = self.data.library.as_ref() else {
            return true;
        };
        let first = |id: &u64| self.asked.lock().is_ok_and(|mut asked| asked.insert(*id));
        // The detail atlas goes first, once (0 is no texture's id).
        if first(&0)
            && let Some(atlas) = view_textures::detail_atlas(library)
            && out.send(Loaded::Detail(atlas)).is_err()
        {
            return false;
        }
        // So do the sky's stars (1 is no texture's id either).
        if first(&1)
            && let Some(stars) = view_textures::stars(library)
            && out.send(Loaded::Stars(stars)).is_err()
        {
            return false;
        }
        // And the clouds' textures (2 is no texture's id either).
        if first(&2)
            && let Some(clouds) = view_textures::clouds(library)
            && out.send(Loaded::Clouds(clouds)).is_err()
        {
            return false;
        }
        // And the standing water's tint maps (3 is no texture's id either).
        if first(&3) && !send_weather_maps(library, out) {
            return false;
        }
        // And the ground tiles about the eye, once a region.
        if !self.ground_sent.swap(true, Ordering::AcqRel) && !self.send_ground(library, out) {
            return false;
        }
        // Past the budget and a half no texture is read; one left out is
        // not marked asked, so a later region may read it.
        let (taken, budget) = (self.texture_bytes.load(Ordering::Relaxed), texture_budget());
        if taken >= budget + budget / 2 {
            let left = looks.iter().flat_map(vg_content::look::Look::ids).filter(|id| self.asked.lock().is_ok_and(|asked| !asked.contains(id))).count();
            self.textures_left.fetch_add(left as u64, Ordering::Relaxed);
            return true;
        }
        let ids: Vec<u64> = looks.iter().flat_map(vg_content::look::Look::ids).filter(first).collect();
        if ids.is_empty() {
            return true;
        }
        let side = match taken {
            t if t >= budget => TEXTURE_SIDE / 4,
            t if t >= budget / 2 => TEXTURE_SIDE / 2,
            _ => TEXTURE_SIDE,
        };
        if side < TEXTURE_SIDE {
            self.textures_smaller.fetch_add(ids.len() as u64, Ordering::Relaxed);
        }
        for (id, decoded) in view_textures::decode_all(&ids, |id| view_textures::decode(library, id, side, Reach::Base)) {
            self.texture_bytes.fetch_add(decoded.gpu_bytes() as u64, Ordering::Relaxed);
            if out.send(Loaded::Texture(id, decoded)).is_err() {
                return false;
            }
        }
        true
    }

    /// Sends the ground tiles about the eye, their textures first (those
    /// no thread asked for before; every mip, none larger than the
    /// tiles' largest map); false once the receiver is gone.
    fn send_ground(&self, library: &vg_content::textures::Library, out: &SyncSender<Loaded>) -> bool {
        let tiles = self.data.ground.about(&self.data.world, &self.data.archives, self.eye);
        let new = |ids: Vec<(u64, bool)>| -> Vec<u64> { ids.into_iter().map(|(id, _)| id).filter(|id| self.asked.lock().is_ok_and(|mut asked| asked.insert(*id))).collect() };
        let maps = new(tiles.iter().flat_map(|t| t.maps()).collect());
        let kinds = new(tiles.iter().flat_map(|t| t.kind_textures()).collect());
        for (ids, side) in [(maps, GROUND_MAP_SIDE), (kinds, KIND_TEXTURE_SIDE)] {
            for (id, decoded) in view_textures::decode_all(&ids, |id| view_textures::decode(library, id, side, Reach::Side(side))) {
                self.texture_bytes.fetch_add(decoded.gpu_bytes() as u64, Ordering::Relaxed);
                if out.send(Loaded::Texture(id, decoded)).is_err() {
                    return false;
                }
            }
        }
        out.send(Loaded::GroundTiles(tiles)).is_ok()
    }

    /// A loading thread: the models in order, nearest first, then those
    /// wanted soon, until the budget is spent or the region is given up.
    pub(super) fn run(&self, out: &SyncSender<Loaded>, wake: &egui::Context) {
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
        if self.running.fetch_sub(1, Ordering::Release) == 1 {
            let read = self.next.load(Ordering::Relaxed).min(self.region.models.len() + self.region.prefetch.len());
            eprintln!("region: {read} models read in {:.2} s on {} threads", self.started.elapsed().as_secs_f32(), self.threads);
        }
        wake.request_repaint();
    }
}

pub(super) fn open_data(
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
        ground: super::ground::Tiles::default(),
        archives: opened.archives,
        world: opened.world,
        library: Library::open(root).ok().map(|(library, _)| keep_decoded(library.with_cache(cache), cache)),
    })
}

impl WorldView {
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
        let map_step = self.smoke.first().is_some_and(|s| s.starts_with("map") || (self.tab == Tab::Map && ["tab:", "snap:", "wait:"].iter().any(|p| s.starts_with(p))));
        let stepping = (!self.smoke.is_empty() && self.shown.is_some()) || self.cruise.is_some() || map_step;
        let naming = self.naming.is_some();
        // The tiles shown are drawn (the Map's, or the minimap's).
        let map_shown = self.data.is_some() && (!region || (self.minimap.shown && self.shown.is_some()));
        let tiles = map_shown && self.tiles.pending();
        self.task.is_none() && self.then_region.is_none() && !loading && uploaded && !stepping && !naming && !tiles && self.lights.settled_for(region) && self.timecycle.settled()
    }

    pub(super) fn poll_index(&mut self) {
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

    pub(super) fn set_centre(&mut self, centre: [f32; 2]) {
        self.centre = centre;
        self.centre_text = format!("{:.0}, {:.0}", centre[0], centre[1]);
    }

    /// Starts loading the region about the middle picked.
    pub(super) fn load_region(&mut self, ctx: &egui::Context) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let height = ground(&data.world, self.centre, self.radius.min(500.0));
        let target = [self.centre[0], self.centre[1], height];
        self.view.look_at(target, self.radius.min(2000.0) * crate::gui::view3d::REGION_DISTANCE_PER_RADIUS);
        if let Ok(mut gpu) = self.view.gpu.lock() {
            gpu.clear();
        }
        self.shown = None;
        self.choose(ctx);
        self.tab = Tab::Region;
    }

    /// Hands what the loading threads sent to the GPU.
    pub(super) fn poll_region(&mut self) {
        let mut newly_terrain = Vec::new();
        let started = std::time::Instant::now();
        self.take_loaded(&mut newly_terrain);
        crate::gui::frames::note(crate::gui::frames::Part::Take, started);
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

    pub(super) fn take_loaded(&mut self, newly_terrain: &mut Vec<u64>) {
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
                Ok(Loaded::Imposter(key, name, tree, tree_box)) => {
                    shown.loaded += 1;
                    if let Some(name) = name {
                        self.names.insert(key, name);
                    }
                    self.imposter_boxes.insert(key, tree_box);
                    super::props::give_box(&mut shown.props, key, tree_box);
                    if !gpu.has_model(key) {
                        gpu.add_imposter(key, *tree);
                    }
                }
                Ok(Loaded::Texture(id, decoded)) => decoded.give(&mut gpu, id),
                Ok(Loaded::Detail(atlas)) => gpu.set_detail(atlas),
                Ok(Loaded::Stars(stars)) => gpu.set_stars(stars),
                Ok(Loaded::Clouds(clouds)) => gpu.set_clouds(clouds),
                Ok(Loaded::WeatherMaps(keys)) => gpu.set_weather_maps(keys),
                Ok(Loaded::GroundTiles(tiles)) => gpu.set_ground_tiles(tiles),
                Ok(Loaded::Failed) => shown.failed += 1,
                Err(_) => break,
            }
        }
    }
}

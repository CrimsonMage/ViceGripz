//! The World view's title path on the window's device: the models the
//! region loads (`load.rs`) on the GPU, each part with a translated,
//! unflagged pair drawn by the title's own programs into a G-buffer of
//! the title's formats at the World view's own placements and camera,
//! every other part left to its WGSL family in the same frame (the plan
//! asks [`TitleView::covers`]); the G-buffer then joins the view's depth
//! and colour passes (`light.rs`). What is not drawn this way is counted
//! by family and logged for the shader lab (`fallback.rs`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use eframe::egui_wgpu::wgpu;

use super::camera::{self, TRANSFORM_SLOT};
use super::computeform::{self, DumpPlan};
use super::draw::{self, PartBuffers, Textures};
use super::fallback::{self, Fallback, Reason};
use super::index;
use super::light::{self, Light};
use super::load::{Source, TitleMaterial, TitleModel};
use super::pipeline::{self, PairKey, PairPipeline, Refused};
use super::resources::{self, Shared};
use crate::gui::gpu::program_cache::ProgramCache;
use crate::gui::gpu::{Frame, GpuTexture, INSTANCE};

/// Transform slots the buffer starts with (it doubles as needed).
const FIRST_SLOTS: u32 = 4096;
/// How long a pair's first draws may take on the GPU (`qualify`).
const PAIR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(4);
/// A pair's draws that take longer than this each are logged as slow.
const SLOW_DRAW_US: f64 = 2000.0;

/// A part on the GPU: its pair (`None`: drawn by its WGSL family), its
/// buffers and its group-0 bind group once made.
struct LivePart {
    shader: String,
    pair: Option<PairKey>,
    vertex_block: wgpu::Buffer,
    meshlet_group: wgpu::Buffer,
    meshlets: u32,
    triangles: u32,
    material: usize,
    group: Option<wgpu::BindGroup>,
    /// Its compute form's group 0, where its pair has one.
    compute_group: Option<wgpu::BindGroup>,
    /// Why it is not drawn by the title's programs.
    fallback: Option<Box<Fallback>>,
}

/// A material on the GPU: its constants, its textures by table place, and
/// its heaps' bind group per pair with the textures it found then.
struct LiveMaterial {
    constants: wgpu::Buffer,
    record: wgpu::Buffer,
    places: Vec<Option<u64>>,
    groups: HashMap<PairKey, (wgpu::BindGroup, usize)>,
    /// The heaps' groups of compute forms, per pair.
    compute_groups: HashMap<PairKey, wgpu::BindGroup>,
}

struct LiveModel {
    name: Option<String>,
    parts: Vec<LivePart>,
    materials: Vec<LiveMaterial>,
}

/// The view a frame is drawn for: its clip matrix (rows first, depth
/// reversed), the inverse, and the target's size.
struct ViewMatrices {
    clip: [[f32; 4]; 4],
    unclip: [[f32; 4]; 4],
    size: [u32; 2],
}

/// One draw of a frame: a part at an instance's transform slot.
#[derive(Clone, Copy)]
struct Draw {
    pair: PairKey,
    key: u64,
    part: usize,
    slot: u32,
}

/// The title path's state on the window's device.
pub struct TitleView {
    source: Arc<Source>,
    shared: Shared,
    waiting: Vec<(u64, TitleModel)>,
    models: HashMap<u64, LiveModel>,
    pipelines: HashMap<PairKey, Result<PairPipeline, Box<Refused>>>,
    view_info: HashMap<PairKey, wgpu::BindGroup>,
    /// Compute forms' group 1 by pair, the dump arena every pair shares
    /// (its binding size grows as a frame's draws need) and each pair's
    /// groups of it.
    compute_view_info: HashMap<PairKey, wgpu::BindGroup>,
    arena: Option<computeform::DumpArena>,
    dump_groups: HashMap<PairKey, computeform::DumpGroups>,
    /// The lab's loop reports, by pair, where its programs declare one.
    loop_reports: HashMap<PairKey, wgpu::Buffer>,
    /// Heaps' bind groups by pair and textures (shared by materials of the
    /// same textures), with the textures found when made.
    heaps: HashMap<(PairKey, Vec<Option<u64>>), (wgpu::BindGroup, usize)>,
    records: HashMap<(u64, u32), index::Program>,
    /// The tint palettes, uploaded whole by the title path (their 2-D and
    /// 1-D views), by texture id.
    palettes: HashMap<u64, resources::Uploaded>,
    /// Textures stored as sRGB (their sRGB view is bound).
    srgb: HashSet<u64>,
    camera: wgpu::Buffer,
    transforms: wgpu::Buffer,
    slots: u32,
    light: Option<Light>,
    frame: Option<light::Frame>,
    log: fallback::Log,
    /// Parts counted already (model key, part), once a session.
    counted: HashSet<(u64, usize)>,
    /// Parts by family: drawn by the title's programs, by WGSL.
    pub families: BTreeMap<String, (u64, u64)>,
    /// The last frame's title draws and triangles.
    pub drawn: (u64, u64),
    /// New parts were counted since the log was written, and when it was.
    log_due: bool,
    log_written: Option<std::time::Instant>,
    /// Pairs whose draws finished on the GPU within the time limit once
    /// (`qualify`).
    qualified: HashSet<PairKey>,
    /// Where the log is written.
    cache: std::path::PathBuf,
    /// Pairs that did not finish on the GPU in an earlier start.
    hung: fallback::Hung,
    /// Mesh programs found to draw wrong (`fallback::Wrong`).
    wrong: fallback::Wrong,
}

/// The WGSL view's textures and the palettes, as the heaps take them.
struct LiveTextures<'a> {
    wgsl: &'a HashMap<u64, GpuTexture>,
    palettes: &'a HashMap<u64, resources::Uploaded>,
    srgb: &'a HashSet<u64>,
}

impl Textures for LiveTextures<'_> {
    fn view(&self, key: u64, dimension: wgpu::TextureViewDimension) -> Option<&wgpu::TextureView> {
        // A palette's own upload first: the mesh program takes the
        // palette's shape from its 2-D view's width, and the WGSL view's
        // texture is viewed from its largest mip streamed in so far (a
        // narrower width: every lookup past the row, black).
        if let Some(palette) = self.palettes.get(&key) {
            return match dimension {
                wgpu::TextureViewDimension::D1 => palette.row.as_ref(),
                wgpu::TextureViewDimension::D2 => Some(&palette.plain),
                _ => None,
            };
        }
        match dimension {
            wgpu::TextureViewDimension::D2 => self.wgsl.get(&key).filter(|t| !t.cube).map(|t| if self.srgb.contains(&key) { &t.srgb } else { &t.view }),
            _ => None,
        }
    }
}

impl LiveTextures<'_> {
    /// How many of `places` are on the GPU.
    fn present(&self, places: &[Option<u64>]) -> usize {
        places.iter().flatten().filter(|&&k| self.wgsl.contains_key(&k) || self.palettes.contains_key(&k)).count()
    }
}

impl TitleView {
    /// The path's state, its log written under `cache`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, source: Arc<Source>, cache: std::path::PathBuf) -> TitleView {
        let snapshot = source.snapshot_name.clone();
        TitleView {
            source,
            shared: Shared::new(device, queue),
            waiting: Vec::new(),
            models: HashMap::new(),
            pipelines: HashMap::new(),
            view_info: HashMap::new(),
            compute_view_info: HashMap::new(),
            arena: None,
            dump_groups: HashMap::new(),
            loop_reports: HashMap::new(),
            heaps: HashMap::new(),
            records: HashMap::new(),
            palettes: HashMap::new(),
            srgb: HashSet::new(),
            camera: resources::buffer(device, "title camera", &[0u8; camera::CAMERA_BYTES]),
            transforms: transforms_buffer(device, FIRST_SLOTS),
            slots: FIRST_SLOTS,
            light: None,
            frame: None,
            log: fallback::Log::new(&snapshot),
            counted: HashSet::new(),
            families: BTreeMap::new(),
            drawn: (0, 0),
            log_due: false,
            log_written: None,
            qualified: HashSet::new(),
            hung: fallback::Hung::read(&fallback::hung_path(&cache, &snapshot)),
            wrong: fallback::Wrong::read(&cache, &snapshot),
            cache,
        }
    }

    /// Takes a model made ready on a loading thread.
    pub fn add(&mut self, key: u64, model: TitleModel) {
        self.waiting.push((key, model));
    }

    /// Drops models (their WGSL models were dropped).
    pub fn evict(&mut self, keys: &[u64]) {
        for key in keys {
            self.models.remove(key);
        }
    }

    /// Drops everything (the region is cleared).
    pub fn clear(&mut self) {
        self.models.clear();
        self.waiting.clear();
        self.heaps.clear();
    }

    /// Whether the title's programs draw part `part` of model `key`: its
    /// pair's pipeline made (and not refused since: a compute form's draw
    /// over the dump arena refuses its pair after its groups were made)
    /// and its bind groups ready.
    pub fn covers(&self, key: u64, part: usize) -> bool {
        let made = |pair: &PairKey| matches!(self.pipelines.get(pair), Some(Ok(_)));
        self.models.get(&key).and_then(|m| m.parts.get(part)).is_some_and(|p| p.group.is_some() && p.pair.is_some_and(|pair| made(&pair) && self.models[&key].materials[p.material].groups.contains_key(&pair)))
    }

    /// Uploads what waits, makes the pipelines of new pairs and the bind
    /// groups the parts lack.
    pub(in crate::gui::gpu) fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, programs: &ProgramCache, textures: &HashMap<u64, GpuTexture>) {
        for (key, model) in std::mem::take(&mut self.waiting) {
            let live = self.upload(device, queue, model);
            self.models.insert(key, live);
        }
        let wanted: HashSet<PairKey> = self.models.values().flat_map(|m| m.parts.iter().filter_map(|p| p.pair)).filter(|p| !self.pipelines.contains_key(p)).collect();
        for pair in wanted {
            let name = |key| self.records.get(&key).map_or("", |r: &index::Program| r.name.as_str());
            if let Some(why) = self.wrong.refuses_pair(name(pair.mesh), name(pair.pixel)) {
                let mut refused = Refused::new(Reason::Mismatch, format!("the pair draws wrong here: {why}"));
                refused.detail.error = Some(refused.message.clone());
                self.pipelines.insert(pair, Err(Box::new(refused)));
                continue;
            }
            if let Some(why) = self.hung.refuses((pair.mesh, pair.pixel)) {
                let mut refused = Refused::new(Reason::GpuTimeLimit, why.into());
                refused.detail.error = Some(refused.message.clone());
                self.pipelines.insert(pair, Err(Box::new(refused)));
                continue;
            }
            let made = self.source.with(|c| pipeline::make(device, programs, &c.pack, &self.records, (pair, c.blend(&pair)), pipeline::Instruments::default())).unwrap_or_else(|| Err(Refused::error("the catalogue is poisoned".into())));
            if let Ok(made) = &made {
                self.shared.prepare(device, &made.bound);
                let one = draw::view_info_group(device, made.side());
                self.view_info.insert(pair, one.group);
                if let Some(form) = &made.compute {
                    self.shared.prepare(device, &form.bound);
                    self.compute_view_info.insert(pair, draw::view_info_group(device, form.side()).group);
                }
                if let Some(report) = one.report {
                    self.loop_reports.insert(pair, report);
                }
            }
            self.pipelines.insert(pair, made.map_err(Box::new));
        }
        self.bind(device, textures);
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, model: TitleModel) -> LiveModel {
        self.records.extend(model.records);
        let materials = model.materials.into_iter().map(|m| self.material(device, queue, m)).collect();
        let parts = model
            .parts
            .into_iter()
            .map(|p| {
                let (pair, fallback) = match p.outcome {
                    Ok(pair) => (Some(pair), None),
                    Err(fallback) => (None, Some(fallback)),
                };
                LivePart {
                    shader: p.shader,
                    pair,
                    vertex_block: resources::buffer(device, "title vertex block", &p.vertex_block),
                    meshlet_group: resources::buffer(device, "title meshlet group", &p.meshlet_group),
                    meshlets: p.meshlets,
                    triangles: p.triangles,
                    material: p.material,
                    group: None,
                    compute_group: None,
                    fallback,
                }
            })
            .collect();
        LiveModel { name: model.name, parts, materials }
    }

    fn material(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, material: TitleMaterial) -> LiveMaterial {
        for (id, srgb) in material.textures.iter().flatten() {
            if *srgb {
                self.srgb.insert(*id);
            }
        }
        let palette_id = material.textures.get(2).copied().flatten().map(|(id, _)| id);
        if let (Some(id), Some(image)) = (palette_id, &material.palette)
            && !self.palettes.contains_key(&id)
        {
            let uploaded = resources::upload(device, queue, image, self.srgb.contains(&id), device.limits().max_texture_dimension_1d);
            self.palettes.insert(id, uploaded);
        }
        let places: Vec<Option<u64>> = material.textures.iter().map(|t| t.map(|(id, _)| id)).collect();
        let record = resources::buffer(device, "title material record", &resources::material_record(&places));
        LiveMaterial { constants: resources::buffer(device, "title material", &material.constants), record, places, groups: HashMap::new(), compute_groups: HashMap::new() }
    }

    /// Makes the bind groups parts lack, and remakes a material's heaps
    /// when more of its textures have come since.
    fn bind(&mut self, device: &wgpu::Device, textures: &HashMap<u64, GpuTexture>) {
        let live = LiveTextures { wgsl: textures, palettes: &self.palettes, srgb: &self.srgb };
        for model in self.models.values_mut() {
            for part in &mut model.parts {
                let Some(pair) = part.pair else { continue };
                let Some(Ok(made)) = self.pipelines.get(&pair) else { continue };
                let material = &mut model.materials[part.material];
                let buffers = PartBuffers { vertex_block: &part.vertex_block, meshlet_group: &part.meshlet_group, constants: &material.constants, record: &material.record, camera: &self.camera, transforms: &self.transforms };
                if part.group.is_none() {
                    part.group = Some(draw::part_group(device, made.side(), &self.shared, &buffers, &material.places, &live));
                    part.compute_group = made.compute.as_ref().map(|form| draw::part_group(device, form.side(), &self.shared, &buffers, &material.places, &live));
                }
                let present = live.present(&material.places);
                if material.groups.get(&pair).is_none_or(|(_, had)| *had < present) {
                    // Materials of the same textures share their heaps.
                    let shared = &self.shared;
                    let heaps = self.heaps.entry((pair, material.places.clone())).or_insert_with(|| (draw::material_group(device, made.side(), shared, &buffers, &material.places, &live), present));
                    if heaps.1 < present {
                        *heaps = (draw::material_group(device, made.side(), shared, &buffers, &material.places, &live), present);
                    }
                    material.groups.insert(pair, heaps.clone());
                    // A compute form's heaps, remade with the render side's.
                    if let Some(form) = &made.compute {
                        material.compute_groups.insert(pair, draw::material_group(device, form.side(), shared, &buffers, &material.places, &live));
                    }
                }
            }
        }
    }

    /// Draws `frame`'s instances of the parts the title covers into the
    /// G-buffer at the view's size (made or remade there); whether it drew
    /// (not when the transforms' buffer had to grow, which unmade every
    /// part's group: the frame's parts are not counted then).
    fn encode(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, frame: &Frame, view: &ViewMatrices, shared: &crate::gui::gpu::device::Shared) -> bool {
        let (clip, unclip, size) = (&view.clip, &view.unclip, view.size);
        let light = self.light.get_or_insert_with(|| Light::new(device, &shared.programs, &shared.frame_layout));
        if self.frame.as_ref().is_none_or(|f| f.size != size) {
            self.frame = Some(light.frame(device, size));
        }
        let (draws, transforms) = self.draws(frame);
        let slots = (draws.iter().map(|d| d.slot).max().map_or(0, |s| s + 1)).max(1);
        if slots > self.slots {
            // A larger buffer: every part's group binds the old one.
            self.slots = slots.next_power_of_two();
            self.transforms = transforms_buffer(device, self.slots);
            self.models.values_mut().flat_map(|m| m.parts.iter_mut()).for_each(|p| {
                p.group = None;
                p.compute_group = None;
            });
            return false;
        }
        queue.write_buffer(&self.camera, 0, &camera::buffer_from_clip(clip, frame.eye, frame.axes));
        if !transforms.is_empty() {
            queue.write_buffer(&self.transforms, 0, &transforms);
        }
        let Some(target) = &self.frame else { return false };
        target.set_unclip(queue, unclip);
        self.size_dumps(device, &draws);
        self.qualify(device, queue, &draws);
        let Some(target) = &self.frame else { return false };
        self.drawn = self.record(encoder, &draws, target);
        true
    }

    /// Draws each pair not drawn before in a submission of its own and
    /// waits for it with a time limit (as `title-render` does): a pair that
    /// does not finish is logged and the viewer stops, so that a translated
    /// program that never ends cannot hold the GPU (and the desktop) for
    /// ever. A pair that finishes slowly is logged as slow.
    fn qualify(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, draws: &[Draw]) {
        let fresh: Vec<PairKey> = draws.iter().map(|d| d.pair).filter(|p| !self.qualified.contains(p)).collect::<HashSet<_>>().into_iter().collect();
        for pair in fresh {
            let Some(target) = &self.frame else { return };
            let only: Vec<Draw> = draws.iter().copied().filter(|d| d.pair == pair).collect();
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("title pair check") });
            self.record(&mut encoder, &only, target);
            let started = std::time::Instant::now();
            let submission = queue.submit([encoder.finish()]);
            let waited = device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(PAIR_TIMEOUT) });
            let took = started.elapsed();
            if waited.is_err() || took >= PAIR_TIMEOUT {
                self.stop_hung(pair, took);
            }
            if let Some(words) = self.loop_reports.get(&pair).and_then(|b| read_report(device, queue, b)).filter(|w| w[1] > 0) {
                let detail = fallback::Detail { error: Some(format!("loop at header offset {} capped {} times", words[0].wrapping_sub(1), words[1])), loop_report: Some(words), ..Default::default() };
                self.log_pair_detail(pair, Reason::LoopCapped, detail);
            }
            let per_draw = took.as_secs_f64() * 1e6 / only.len().max(1) as f64;
            if per_draw > SLOW_DRAW_US {
                self.log_pair(pair, Reason::Slow, format!("{per_draw:.0} us a draw (the first frame's submission)"), Some(fallback::Timing { median_us: per_draw, draws: only.len() as u64 }));
            }
            self.qualified.insert(pair);
        }
    }

    /// A pair did not finish: logged for every part that uses it, the log
    /// written, the viewer stopped.
    fn stop_hung(&mut self, pair: PairKey, took: std::time::Duration) -> ! {
        let why = format!("the pair's draws did not finish on the GPU within {PAIR_TIMEOUT:?} (waited {took:?}): the viewer stops");
        self.log_pair(pair, Reason::GpuTimeLimit, why.clone(), None);
        self.write_log(&self.cache);
        // Not drawn again by the next start (`hung`).
        let name = |key: &(u64, u32)| self.records.get(key).map_or_else(|| "?".to_owned(), |r| r.name.clone());
        fallback::add_hung(&self.cache, &self.source.snapshot_name, (pair.mesh, pair.pixel), [&name(&pair.mesh), &name(&pair.pixel)]);
        eprintln!("title: {why}");
        std::process::exit(3);
    }

    /// Logs every part drawn by `pair` with `reason`.
    fn log_pair(&mut self, pair: PairKey, reason: Reason, why: String, timing: Option<fallback::Timing>) {
        self.log_pair_detail(pair, reason, fallback::Detail { error: Some(why), timing, ..Default::default() });
    }

    fn log_pair_detail(&mut self, pair: PairKey, reason: Reason, detail: fallback::Detail) {
        let programs: Vec<fallback::ProgramId> = [pair.mesh, pair.pixel].iter().map(|&(k, p)| self.records.get(&(k, p)).map_or_else(|| fallback::ProgramId::new("", k, p, ""), |r| fallback::ProgramId::new(&r.name, k, p, &r.stage))).collect();
        for model in self.models.values() {
            for part in model.parts.iter().filter(|p| p.pair == Some(pair)) {
                let fallback = Fallback { shader: part.shader.clone(), reason, programs: programs.clone(), detail: Box::new(detail.clone()) };
                let use_ = fallback::Use { triangles: u64::from(part.triangles), draws: 0, samples: Vec::new(), bounds: None };
                self.log.add(&fallback, use_);
            }
        }
    }

    /// The frame's draws, sorted by pair, and the transforms of the
    /// instances they draw (a slot each).
    fn draws(&self, frame: &Frame) -> (Vec<Draw>, Vec<u8>) {
        let mut draws = Vec::new();
        let mut transforms = Vec::new();
        for &(key, first, count) in &frame.draws {
            let Some(model) = self.models.get(&key) else { continue };
            let covered: Vec<(usize, PairKey)> = model.parts.iter().enumerate().filter(|(n, _)| self.covers(key, *n)).filter_map(|(n, p)| p.pair.map(|pair| (n, pair))).collect();
            if covered.is_empty() {
                continue;
            }
            for instance in first..first + count {
                let rows = &frame.instances[instance as usize * INSTANCE..][..12];
                let matrix: [[f32; 4]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| rows[r * 4 + c]));
                let slot = (transforms.len() / TRANSFORM_SLOT) as u32;
                let packed = frame.instances[instance as usize * INSTANCE + 15];
                transforms.extend(camera::transforms(&matrix, frame.eye, tint_row(packed), packed, tint_colour(frame, instance)));
                draws.extend(covered.iter().map(|&(part, pair)| Draw { pair, key, part, slot }));
            }
        }
        draws.sort_by_key(|d| (d.pair.mesh, d.pair.pixel, d.key, d.part));
        (draws, transforms)
    }

    /// The dump regions of `draws` in the arena (`computeform::plan_dumps`,
    /// bound at the arena's size where it has one).
    fn plan(&self, draws: &[Draw]) -> DumpPlan {
        let regions: Vec<Option<u64>> = draws
            .iter()
            .map(|d| {
                let Some(Ok(made)) = self.pipelines.get(&d.pair) else { return None };
                let meshlets = self.models.get(&d.key)?.parts[d.part].meshlets;
                made.compute.as_ref().map(|form| form.region(meshlets))
            })
            .collect();
        computeform::plan_dumps(&regions, self.arena.as_ref().map_or(0, |a| a.binding))
    }

    /// Makes the arena bind this frame's largest compute-form draw and each
    /// pair its groups; a pair with a draw over the most one draw may write
    /// falls back (logged).
    fn size_dumps(&mut self, device: &wgpu::Device, draws: &[Draw]) {
        let plan = self.plan(draws);
        let over: HashSet<PairKey> = plan.refused.iter().map(|&k| draws[k].pair).collect();
        for pair in over {
            let why = format!("a draw of its compute form writes more than the {} bytes one draw may have of the dump arena", computeform::DUMP_MOST);
            self.log_pair(pair, Reason::BindingUnresolved, why.clone(), None);
            self.pipelines.insert(pair, Err(Box::new(Refused::new(Reason::BindingUnresolved, why))));
        }
        if plan.chunks == 0 {
            return;
        }
        if self.arena.as_ref().is_none_or(|a| a.binding < plan.binding) {
            eprintln!("title: compute form dump arena of {} MiB, regions bound at {} KiB", computeform::DUMP_CAP >> 20, plan.binding >> 10);
            self.arena = Some(computeform::DumpArena::new(device, plan.binding));
            self.dump_groups.clear();
        }
        let Some(arena) = &self.arena else { return };
        for d in draws {
            let Some(Ok(made)) = self.pipelines.get(&d.pair) else { continue };
            let Some(form) = &made.compute else { continue };
            self.dump_groups.entry(d.pair).or_insert_with(|| arena.groups(device, made, form));
        }
    }

    /// The compute forms' dispatches of the draws numbered `chosen`: each
    /// draw's exports into its region of the arena.
    fn dispatch(&self, encoder: &mut wgpu::CommandEncoder, draws: &[Draw], chosen: &[usize], plan: &DumpPlan) {
        if chosen.is_empty() {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("title compute forms"), timestamp_writes: None });
        for &k in chosen {
            let d = &draws[k];
            let (Some(Ok(made)), Some(model), Some(dump), Some(info), Some(placed)) = (self.pipelines.get(&d.pair), self.models.get(&d.key), self.dump_groups.get(&d.pair), self.compute_view_info.get(&d.pair), plan.placed[k]) else { continue };
            let Some(form) = &made.compute else { continue };
            let part = &model.parts[d.part];
            let (Some(group), Some(heaps)) = (&part.compute_group, model.materials[part.material].compute_groups.get(&d.pair)) else { continue };
            pass.set_pipeline(&form.pipeline);
            pass.set_bind_group(0, group, &form.side().offsets(d.slot * TRANSFORM_SLOT as u32));
            pass.set_bind_group(1, info, &[]);
            pass.set_bind_group(2, heaps, &[]);
            pass.set_bind_group(computeform::DUMP_GROUP, &dump.compute, &[placed.offset]);
            pass.dispatch_workgroups(part.meshlets, 1, 1);
        }
    }

    /// Records the G-buffer: a pass a chunk of the compute forms' dumps
    /// (each chunk's dispatches, then its draws; the mesh-form draws in
    /// the first), then the decals' pass; the draws and triangles drawn.
    fn record(&self, encoder: &mut wgpu::CommandEncoder, draws: &[Draw], target: &light::Frame) -> (u64, u64) {
        let plan = self.plan(draws);
        let blended = |k: usize| draws[k].pair.blend.is_some();
        let mut triangles = 0;
        for chunk in 0..plan.chunks.max(1) {
            let in_chunk: Vec<usize> = (0..draws.len()).filter(|&k| plan.placed[k].is_some_and(|p| p.chunk == chunk)).collect();
            self.dispatch(encoder, draws, &in_chunk, &plan);
            let mesh_forms: Vec<usize> = if chunk == 0 { (0..draws.len()).filter(|&k| plan.placed[k].is_none() && !plan.refused.contains(&k) && !blended(k)).collect() } else { Vec::new() };
            let chosen: Vec<usize> = mesh_forms.into_iter().chain(in_chunk).collect();
            triangles += self.render_pass(encoder, draws, &chosen, &plan, target, chunk == 0);
        }
        // The decals, blended over what the passes before drew (a blended
        // pair has no compute form).
        let decals: Vec<usize> = (0..draws.len()).filter(|&k| blended(k) && plan.placed[k].is_none() && !plan.refused.contains(&k)).collect();
        if !decals.is_empty() {
            triangles += self.render_pass(encoder, draws, &decals, &plan, target, false);
        }
        (draws.len() as u64, triangles)
    }

    /// One G-buffer render pass of the draws numbered `chosen` (the
    /// targets cleared first where `clear`); the triangles drawn.
    fn render_pass(&self, encoder: &mut wgpu::CommandEncoder, draws: &[Draw], chosen: &[usize], plan: &DumpPlan, target: &light::Frame, clear: bool) -> u64 {
        let views: Vec<wgpu::TextureView> = target.targets.colour.iter().map(|(_, t)| t.create_view(&Default::default())).collect();
        let load = if clear { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load };
        let attachments: Vec<Option<wgpu::RenderPassColorAttachment>> = views.iter().map(|view| Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })).collect();
        let depth = target.targets.depth.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("title gbuffer"),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &depth, depth_ops: Some(wgpu::Operations { load: if clear { wgpu::LoadOp::Clear(0.0) } else { wgpu::LoadOp::Load }, store: wgpu::StoreOp::Store }), stencil_ops: None }),
            ..Default::default()
        });
        let mut current = None;
        let mut triangles = 0u64;
        for &k in chosen {
            let d = &draws[k];
            let (Some(Ok(made)), Some(model)) = (self.pipelines.get(&d.pair), self.models.get(&d.key)) else { continue };
            let part = &model.parts[d.part];
            let (Some(group), Some((heaps, _))) = (&part.group, model.materials[part.material].groups.get(&d.pair)) else { continue };
            if current != Some(d.pair) {
                pass.set_pipeline(&made.pipeline);
                if let Some(info) = self.view_info.get(&d.pair) {
                    pass.set_bind_group(1, info, &[]);
                }
                current = Some(d.pair);
            }
            pass.set_bind_group(0, group, &made.side().offsets(d.slot * TRANSFORM_SLOT as u32));
            pass.set_bind_group(2, heaps, &[]);
            match (&made.compute, self.dump_groups.get(&d.pair), plan.placed[k]) {
                // The pull vertex program over the draw's dump region.
                (Some(form), Some(dump), Some(placed)) => {
                    pass.set_bind_group(computeform::DUMP_GROUP, &dump.pull, &[placed.offset]);
                    pass.draw(0..3 * part.meshlets * form.primitives, 0..1);
                }
                (Some(_), _, _) => continue,
                (None, _, _) => pass.draw_mesh_tasks(part.meshlets, 1, 1),
            }
            triangles += u64::from(part.triangles);
        }
        triangles
    }

    /// The G-buffer's depth into the depth pass.
    pub fn depth_into(&self, pass: &mut wgpu::RenderPass, frame_bind: &wgpu::BindGroup) {
        if let (Some(light), Some(frame)) = (&self.light, &self.frame) {
            light.depth_into(pass, frame, frame_bind);
        }
    }

    /// The G-buffer lit into the colour pass.
    pub fn light_into(&self, pass: &mut wgpu::RenderPass, frame_bind: &wgpu::BindGroup) {
        if let (Some(light), Some(frame)) = (&self.light, &self.frame) {
            light.light_into(pass, frame, frame_bind);
        }
    }

    /// Counts and logs, once a session, each part of `frame`'s models
    /// seen for the first time: drawn by the title's programs or by its
    /// WGSL family (`family`: the family's name of a model's part).
    /// Whether anything new was counted.
    fn count(&mut self, frame: &Frame, family: impl Fn(u64, usize) -> String) -> bool {
        let mut new = false;
        for &(key, first, count) in &frame.draws {
            let Some(model) = self.models.get(&key) else { continue };
            for n in 0..model.parts.len() {
                if !self.counted.insert((key, n)) {
                    continue;
                }
                new = true;
                let covered = self.covers(key, n);
                let entry = self.families.entry(family(key, n)).or_default();
                if covered {
                    entry.0 += 1;
                } else {
                    entry.1 += 1;
                }
                let use_ = use_in_frame(frame, first, count, model.name.as_deref(), model.parts[n].triangles);
                match self.fallback_of(key, n) {
                    Some(fallback) => self.log.add(&fallback, use_),
                    None => {
                        self.log.drawn(&use_);
                        for note in self.stale_note(key, n).into_iter().chain(self.descriptor_note(key, n)) {
                            self.log.add(&note, use_.clone());
                        }
                    }
                }
            }
        }
        new
    }

    /// The note of a drawn part whose programs read descriptor words with
    /// untraced bits.
    fn descriptor_note(&self, key: u64, n: usize) -> Option<Fallback> {
        let part = &self.models[&key].parts[n];
        let pair = part.pair?;
        let note = super::command::descriptor_note(self.pipelines.get(&pair)?.as_ref().ok()?)?;
        Some(Fallback {
            shader: part.shader.clone(),
            reason: note.reason,
            programs: [pair.mesh, pair.pixel].iter().map(|&(k, p)| self.records.get(&(k, p)).map_or_else(|| fallback::ProgramId::new("", k, p, ""), |r| fallback::ProgramId::new(&r.name, k, p, &r.stage))).collect(),
            detail: note.detail,
        })
    }

    /// The note of a drawn part whose pixel program carries a stale
    /// `FLAGGED` label.
    fn stale_note(&self, key: u64, n: usize) -> Option<Fallback> {
        let part = &self.models[&key].parts[n];
        let pair = part.pair?;
        let flags = pipeline::stale_flags(&self.records, pair);
        (!flags.is_empty()).then(|| Fallback {
            shader: part.shader.clone(),
            reason: Reason::StaleFlag,
            programs: [pair.mesh, pair.pixel].iter().map(|&(k, p)| self.records.get(&(k, p)).map_or_else(|| fallback::ProgramId::new("", k, p, ""), |r| fallback::ProgramId::new(&r.name, k, p, &r.stage))).collect(),
            detail: Box::new(fallback::Detail { approximations: flags, ..Default::default() }),
        })
    }

    /// Why part `n` of model `key` is not drawn by the title's programs.
    fn fallback_of(&self, key: u64, n: usize) -> Option<Fallback> {
        let part = &self.models[&key].parts[n];
        if let Some(fallback) = &part.fallback {
            return Some((**fallback).clone());
        }
        let pair = part.pair?;
        match self.pipelines.get(&pair) {
            Some(Err(refused)) => {
                let programs = [pair.mesh, pair.pixel].iter().map(|&(k, p)| self.records.get(&(k, p)).map_or_else(|| fallback::ProgramId::new("", k, p, ""), |r| fallback::ProgramId::new(&r.name, k, p, &r.stage))).collect();
                Some(Fallback { shader: part.shader.clone(), reason: refused.reason, programs, detail: refused.detail.clone() })
            }
            Some(Ok(_)) if !self.covers(key, n) => Some(Fallback { shader: part.shader.clone(), reason: Reason::BindingUnresolved, programs: Vec::new(), detail: Box::new(fallback::Detail { error: Some("its bind groups were not made by its first frame".into()), ..Default::default() }) }),
            _ => None,
        }
    }

    /// Writes the fallback log under `cache`; its summary line.
    pub fn write_log(&self, cache: &std::path::Path) -> String {
        let summary = self.log.summary();
        match self.log.write(cache) {
            Ok(path) => eprintln!("title fallbacks: {summary} ({})", path.display()),
            Err(e) => eprintln!("title fallbacks: {summary} (not written: {e})"),
        }
        let families: Vec<String> = self.families.iter().map(|(f, (t, w))| format!("{f} {t}/{w}")).collect();
        eprintln!("title by family (title/WGSL parts): {}", families.join(", "));
        summary
    }
}

/// An instance's palette row from the fourth of its colour, less what
/// marks it indoors (`view3d::palette_row`: the row plus 256 times a room).
fn tint_row(packed: f32) -> u8 {
    (packed.max(0.0) % 256.0) as u8
}

/// An instance's tint colour (rgb, how much) from its floats 16 to 19
/// (`gpu::INSTANCE`: each over 255).
fn tint_colour(frame: &Frame, instance: u32) -> [u8; 4] {
    let floats = &frame.instances[instance as usize * INSTANCE + 16..][..4];
    std::array::from_fn(|k| (floats[k] * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// A model's instances in `frame` as the fallback log takes them.
fn use_in_frame(frame: &Frame, first: u32, count: u32, name: Option<&str>, triangles: u32) -> fallback::Use {
    let position = |i: u32| {
        let rows = &frame.instances[i as usize * INSTANCE..][..12];
        [rows[3], rows[7], rows[11]]
    };
    let samples = (first..first + count).take(fallback::MAX_SAMPLES).map(|i| fallback::Sample { archetype: name.unwrap_or_default().to_owned(), placement: None, position: position(i) }).collect();
    let bounds = (first..first + count).map(position).fold(None, |b: Option<[[f32; 3]; 2]>, q| Some(b.map_or([q, q], |b| [std::array::from_fn(|i| b[0][i].min(q[i])), std::array::from_fn(|i| b[1][i].max(q[i]))])));
    fallback::Use { triangles: u64::from(triangles), draws: u64::from(count), samples, bounds }
}

/// The two words of a loop report (after its pair's draws finished).
pub fn read_report(device: &wgpu::Device, queue: &wgpu::Queue, report: &wgpu::Buffer) -> Option<[u32; 2]> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor { label: Some("title loop report read"), size: draw::LOOP_REPORT_BYTES, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(report, 0, &staging, 0, draw::LOOP_REPORT_BYTES);
    queue.submit([encoder.finish()]);
    staging.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(PAIR_TIMEOUT) }).ok()?;
    let bytes = staging.slice(..).get_mapped_range().ok()?;
    Some([u32::from_le_bytes(bytes[0..4].try_into().ok()?), u32::from_le_bytes(bytes[4..8].try_into().ok()?)])
}

fn transforms_buffer(device: &wgpu::Device, slots: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some("title transforms"), size: u64::from(slots) * TRANSFORM_SLOT as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
}

/// How often at most the fallback log is written again while new parts
/// come in.
const LOG_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

impl crate::gui::gpu::Gpu {
    /// Before the frame's plan: makes the title path ready (its view at
    /// the first frame, uploads, pipelines, bind groups) where it is on and
    /// `wanted` (a lit, solid frame); whether it draws this frame.
    pub(in crate::gui::gpu) fn title_begin(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, shared: &crate::gui::gpu::device::Shared, wanted: bool) {
        self.title_active = false;
        if !wanted || !crate::gui::gpu::TITLE.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        if self.title.is_none() {
            let Some(source) = self.title_source.clone() else { return };
            let mut view = TitleView::new(device, queue, source, self.title_cache.clone());
            for (key, model) in std::mem::take(&mut self.title_waiting) {
                view.add(key, model);
            }
            self.title = Some(view);
        }
        let Some(view) = &mut self.title else { return };
        view.prepare(device, queue, &shared.programs, &self.textures);
        self.title_active = true;
    }

    /// Whether this frame draws part `part` of model `key` by the title's
    /// programs (the families leave it out).
    pub(in crate::gui::gpu) fn title_covers(&self, key: u64, part: usize) -> bool {
        self.title_active && self.title.as_ref().is_some_and(|t| t.covers(key, part))
    }

    /// The title path's G-buffer pass for `frame` at `size`, and the parts
    /// seen for the first time counted (the log written now and then).
    pub(in crate::gui::gpu) fn title_gbuffer(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &crate::gui::gpu::device::Shared, frame: &Frame, size: [u32; 2]) {
        if !self.title_active {
            return;
        }
        let clip = crate::gui::gpu::draw::reversed(&frame.clip);
        let matrices = ViewMatrices { clip, unclip: crate::gui::gpu::draw::inverse(&clip), size };
        let models = &self.models;
        let Some(view) = &mut self.title else { return };
        if !view.encode(device, queue, encoder, frame, &matrices, shared) {
            return;
        }
        let family = |key: u64, n: usize| models.get(&key).and_then(|m| m.parts.get(n)).map_or_else(|| "unknown".to_owned(), |p| format!("{:?}", p.look.family));
        if view.count(frame, family) {
            view.log_due = true;
        }
    }

    /// The title path's full-screen draw into the depth pass (`depth`) or
    /// the colour pass, whose frame group is `frame_bind`.
    pub(in crate::gui::gpu) fn title_into(&self, pass: &mut wgpu::RenderPass, frame_bind: &wgpu::BindGroup, depth: bool) {
        let Some(view) = self.title.as_ref().filter(|_| self.title_active) else { return };
        if depth {
            view.depth_into(pass, frame_bind);
        } else {
            view.light_into(pass, frame_bind);
        }
    }

    /// Writes the title path's log under `cache` when new parts were
    /// counted and it was not written for a while; its summary line.
    pub fn title_log(&mut self, cache: &std::path::Path) -> Option<String> {
        let view = self.title.as_mut()?;
        if view.log_due && view.log_written.is_none_or(|t| t.elapsed() >= LOG_EVERY) {
            view.write_log(cache);
            view.log_due = false;
            view.log_written = Some(std::time::Instant::now());
        }
        Some(view.log.summary())
    }
}

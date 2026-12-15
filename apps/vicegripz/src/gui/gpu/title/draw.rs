//! A region drawn by the title's own programs into a G-buffer of the
//! title's formats: the pairs' pipelines, each part's raw geometry and
//! material on the GPU, a draw per part and placement, and the targets
//! read back.

use std::collections::HashMap;

use eframe::egui_wgpu::wgpu;

use super::bindings::Shape;
use super::camera::{self, PLACEMENT_BYTES, PLACEMENT_RECORD, TINT_RECORD, TRANSFORM_SLOT};
use super::descriptors;
use super::emulate::{Feed, Stage};
use super::pipeline::{self, Bound, PairKey, PairPipeline, Side};
use super::resources::{self, Shared, Uploaded};

/// One part to draw: its pair, its geometry on the GPU, its material.
pub struct Part {
    pub pair: PairKey,
    /// The model and part (of the run's models) it was made from.
    pub origin: (usize, usize),
    pub vertex_block: wgpu::Buffer,
    pub meshlet_group: wgpu::Buffer,
    pub meshlets: u32,
    pub triangles: u32,
    pub material: usize,
}

/// One material on the GPU: its constants, and the key of its texture at
/// each table place (`None` where it has none or the texture is not
/// found).
pub struct Material {
    pub constants: wgpu::Buffer,
    /// Its record in the material pool (`resources::material_record`).
    pub record: wgpu::Buffer,
    pub textures: Vec<Option<u64>>,
}

/// One draw: a part at a placement (its transforms' slot).
#[derive(Debug, Clone, Copy)]
pub struct Draw {
    pub part: usize,
    pub slot: u32,
}

/// What a frame binds and draws.
pub struct Scene {
    pub parts: Vec<Part>,
    pub materials: Vec<Material>,
    pub textures: HashMap<u64, Uploaded>,
    pub draws: Vec<Draw>,
    /// Each slot's placement: matrix and palette row.
    pub placements: Vec<([[f32; 4]; 3], u8)>,
    pub transforms: wgpu::Buffer,
    pub camera: wgpu::Buffer,
}

/// The G-buffer's targets and the depth.
pub struct Targets {
    pub colour: Vec<(u32, wgpu::Texture)>,
    pub depth: wgpu::Texture,
}

impl Targets {
    /// Targets for the locations the pairs write.
    pub fn new(device: &wgpu::Device, size: [u32; 2], locations: &[u32]) -> Targets {
        let make = |format: wgpu::TextureFormat, label: &str| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        Targets {
            colour: locations.iter().map(|&l| (l, make(pipeline::GBUFFER[l as usize], "title gbuffer"))).collect(),
            depth: make(pipeline::DEPTH, "title depth"),
        }
    }
}

/// The bind groups of one pair, made as they are first wanted.
#[derive(Default)]
pub struct Groups {
    view_info: Option<wgpu::BindGroup>,
    /// The lab's loop report, where the pair's programs declare one.
    pub report: Option<wgpu::Buffer>,
    /// The captured positions, where the mesh program copies them.
    pub capture: Option<wgpu::Buffer>,
    by_part: HashMap<usize, wgpu::BindGroup>,
    by_material: HashMap<usize, wgpu::BindGroup>,
    /// A compute form's bind groups (its own layouts) and its dump.
    compute: Option<ComputeGroups>,
}

/// The bind groups of a pair's compute form, and its groups of the dump
/// arena every pair shares (bound by the compute program and the pull
/// vertex program at the draw's region).
struct ComputeGroups {
    view_info: wgpu::BindGroup,
    by_part: HashMap<usize, wgpu::BindGroup>,
    by_material: HashMap<usize, wgpu::BindGroup>,
    dump: Option<super::computeform::DumpGroups>,
}

/// The buffers a part's bindings take: its own geometry and material
/// constants, and the frame's camera and transforms.
pub struct PartBuffers<'a> {
    pub vertex_block: &'a wgpu::Buffer,
    pub meshlet_group: &'a wgpu::Buffer,
    pub constants: &'a wgpu::Buffer,
    pub record: &'a wgpu::Buffer,
    pub camera: &'a wgpu::Buffer,
    pub transforms: &'a wgpu::Buffer,
}

/// Where a material heap's textures come from: a view of texture `key`
/// of a dimension, if there is one.
pub trait Textures {
    fn view(&self, key: u64, dimension: wgpu::TextureViewDimension) -> Option<&wgpu::TextureView>;
}

impl Textures for HashMap<u64, Uploaded> {
    fn view(&self, key: u64, dimension: wgpu::TextureViewDimension) -> Option<&wgpu::TextureView> {
        let uploaded = self.get(&key)?;
        match dimension {
            wgpu::TextureViewDimension::D2 => Some(&uploaded.plain),
            wgpu::TextureViewDimension::D2Array => Some(&uploaded.layered),
            wgpu::TextureViewDimension::D1 => uploaded.row.as_ref(),
            _ => None,
        }
    }
}

/// The binding resource of a group-0 binding of a part.
fn part_resource<'a>(bound: &Bound, shared: &'a Shared, buffers: &PartBuffers<'a>) -> wgpu::BindingResource<'a> {
    match bound.feed {
        Feed::UserData => shared.user_data.as_entire_binding(),
        Feed::VertexBlock => buffers.vertex_block.as_entire_binding(),
        Feed::MeshletGroup => buffers.meshlet_group.as_entire_binding(),
        Feed::Camera => buffers.camera.as_entire_binding(),
        Feed::Material => buffers.constants.as_entire_binding(),
        Feed::Transforms => wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: buffers.transforms, offset: 0, size: wgpu::BufferSize::new(TINT_RECORD as u64) }),
        Feed::TintRows => wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: buffers.transforms, offset: TINT_RECORD as u64, size: wgpu::BufferSize::new((PLACEMENT_RECORD - TINT_RECORD) as u64) }),
        Feed::Placements => wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: buffers.transforms, offset: PLACEMENT_RECORD as u64, size: wgpu::BufferSize::new(PLACEMENT_BYTES as u64) }),
        Feed::InstanceList => shared.instance_list.as_entire_binding(),
        Feed::MaterialRecord => buffers.record.as_entire_binding(),
        Feed::UvTransforms => shared.uv_transforms.as_entire_binding(),
        Feed::HeapRemap => shared.heap_remap.as_entire_binding(),
        Feed::HeapViewInfo => shared.heap_view_info.as_entire_binding(),
        Feed::Sampler { words } => wgpu::BindingResource::Sampler(shared.made_sampler(words, matches!(bound.slot.shape, Shape::Sampler { comparison: true }))),
        Feed::DefaultSamplers => wgpu::BindingResource::Sampler(if matches!(bound.slot.shape, Shape::Sampler { comparison: true }) { &shared.default_comparison } else { &shared.default_sampler }),
        _ => match bound.slot.shape {
            Shape::Texture { dimension, depth, .. } => wgpu::BindingResource::TextureView(shared.blank(dimension, depth)),
            // A write-only side output (6StarWarrant): a scratch texture.
            Shape::StorageTexture { format, .. } => wgpu::BindingResource::TextureView(shared.scratch(format)),
            _ => shared.zeros.as_entire_binding(),
        },
    }
}

/// The views of a heap of `count` textures of `dimension` for a material
/// whose texture at table place k is `places[k]`: element `k + 1` that
/// texture (for a material heap, as its record names it), else blanks.
fn heap_views<'a>(shared: &'a Shared, textures: &'a dyn Textures, places: &[Option<u64>], bound: &Bound, dimension: wgpu::TextureViewDimension) -> Vec<&'a wgpu::TextureView> {
    let count = bound.slot.count.unwrap_or(1) as usize;
    (0..count)
        .map(|element| {
            let place = element.checked_sub(1).filter(|&p| p + 1 < resources::RECORD_BLANK as usize);
            let key = if bound.feed == Feed::MaterialTextures { place.and_then(|p| places.get(p).copied().flatten()) } else { None };
            key.and_then(|key| textures.view(key, dimension)).unwrap_or_else(|| shared.blank(dimension, false))
        })
        .collect()
}

/// A pair's group 1 and the buffers its programs write there.
pub struct GroupOne {
    pub group: wgpu::BindGroup,
    /// The lab's loop report (zeros at first: both programs' in one).
    pub report: Option<wgpu::Buffer>,
    /// The captured positions (`capture.rs`).
    pub capture: Option<wgpu::Buffer>,
}

/// A zeroed buffer a program writes and the run reads back.
fn written(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
}

/// The pair's group-1 bind group: each program's `view_info`, the
/// strides of its views by its own binding numbers, its choice strides
/// (`Feed::ChoiceViewInfo`), its code words (`Feed::CodeWords`), the lab's
/// loop report where a program
/// declares one and the capture where the mesh program has one.
pub fn view_info_group(device: &wgpu::Device, side: Side) -> GroupOne {
    let report = side.bound.iter().any(|b| b.feed == Feed::LoopReport).then(|| written(device, "title loop report", LOOP_REPORT_BYTES));
    let capture = side.bound.iter().any(|b| b.feed == Feed::Capture).then(|| written(device, "title capture", super::capture::CAPTURE_BYTES));
    let buffers: Vec<(u32, wgpu::Buffer)> = side
        .bound
        .iter()
        .filter(|b| b.slot.group == 1 && !matches!(b.feed, Feed::LoopReport | Feed::Capture))
        .map(|b| {
            if matches!(b.feed, Feed::ChoiceViewInfo | Feed::CodeWords) {
                // At least one word: a storage binding is never empty.
                let words = if b.words.is_empty() { vec![0] } else { b.words.clone() };
                let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                return (b.slot.binding, resources::buffer(device, "title words", &bytes));
            }
            let mut strides = vec![0u32; 128];
            // (The choice strides at group 1 are not a view of the program.)
            for other in side.bound.iter().filter(|o| o.stage == b.stage && o.slot.group != 1) {
                if let Some(s) = strides.get_mut(other.own_binding as usize) {
                    *s = other.stride;
                }
            }
            let bytes: Vec<u8> = strides.iter().flat_map(|s| s.to_le_bytes()).collect();
            (b.slot.binding, resources::buffer(device, "title view info", &bytes))
        })
        .collect();
    let mut entries: Vec<wgpu::BindGroupEntry> = buffers.iter().map(|(binding, buffer)| wgpu::BindGroupEntry { binding: *binding, resource: buffer.as_entire_binding() }).collect();
    if let Some(report) = &report {
        entries.extend(side.bound.iter().filter(|b| b.feed == Feed::LoopReport).map(|b| wgpu::BindGroupEntry { binding: b.slot.binding, resource: report.as_entire_binding() }));
    }
    if let Some(capture) = &capture {
        entries.extend(side.bound.iter().filter(|b| b.feed == Feed::Capture).map(|b| wgpu::BindGroupEntry { binding: b.slot.binding, resource: capture.as_entire_binding() }));
    }
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("title view info"), layout: &side.layouts[1], entries: &entries });
    GroupOne { group, report, capture }
}

/// Bytes of the lab's loop report: two words.
pub const LOOP_REPORT_BYTES: u64 = 8;

/// The pair's group-0 bind group for a part.
pub fn part_group(device: &wgpu::Device, side: Side, shared: &Shared, buffers: &PartBuffers, places: &[Option<u64>], textures: &dyn Textures) -> wgpu::BindGroup {
    let arrays = arrays(side, shared, textures, places, 0);
    // The descriptor words (contract 9) of what the rest is bound to.
    let tables: Vec<(u32, wgpu::Buffer)> = side
        .bound
        .iter()
        .filter(|b| b.feed == Feed::DescriptorTable)
        .map(|b| (b.slot.binding, resources::buffer(device, "title descriptor table", &descriptor_table(side, b, shared, buffers, places, textures).bytes())))
        .collect();
    let resource = |b: &Bound| tables.iter().find(|(binding, _)| *binding == b.slot.binding).map_or_else(|| part_resource(b, shared, buffers), |(_, buffer)| buffer.as_entire_binding());
    let mut entries: Vec<wgpu::BindGroupEntry> = side.bound.iter().filter(|b| b.slot.group == 0 && b.slot.count.is_none()).map(|b| wgpu::BindGroupEntry { binding: b.slot.binding, resource: resource(b) }).collect();
    entries.extend(arrays.iter().map(|(binding, array)| wgpu::BindGroupEntry { binding: *binding, resource: array_resource(array) }));
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("title part"), layout: &side.layouts[0], entries: &entries })
}

/// The descriptor of one resource as the console would hold it: a T# of
/// a view, a V# of a buffer, an S# of a sampler (`descriptors.rs`).
fn descriptor_of(bound: &Bound, resource: &wgpu::BindingResource) -> Option<[u32; descriptors::ENTRY_WORDS]> {
    match (resource, bound.slot.shape) {
        (wgpu::BindingResource::Buffer(binding), _) => Some(descriptors::buffer_words(binding.size.map_or(binding.buffer.size() - binding.offset, |s| s.get()), bound.stride)),
        (wgpu::BindingResource::TextureView(view), Shape::Texture { dimension, .. } | Shape::StorageTexture { dimension, .. }) => Some(descriptors::image_words(&descriptors::ImageFacts::of(view, dimension))),
        (wgpu::BindingResource::Sampler(_), Shape::Sampler { comparison }) => Some(match bound.feed {
            Feed::Sampler { words } => [words[0], words[1], words[2], words[3], 0, 0, 0, 0],
            _ => descriptors::sampler_words(&resources::default_sampler(comparison)),
        }),
        _ => None,
    }
}

/// The words of the descriptor table `table` (a [`Feed::DescriptorTable`]
/// binding) for a part: each binding of the same program that arrives in
/// that table, its descriptor at its offset; for a heap, each element of
/// the program's heaps at that register, samplers first and textures
/// last (a texture's T# wins an element both name).
fn descriptor_table(side: Side, table: &Bound, shared: &Shared, buffers: &PartBuffers, places: &[Option<u64>], textures: &dyn Textures) -> descriptors::Table {
    let mut out = descriptors::Table::default();
    let pipeline::Arrives::Words { ud, heap } = table.arrives else { return out };
    let mine = side.bound.iter().filter(|b| b.stage == table.stage);
    if !heap {
        for b in mine.filter(|b| b.slot.count.is_none()) {
            let pipeline::Arrives::Table { ud: at, offset } = b.arrives else { continue };
            if let Some(words) = (at == ud).then(|| descriptor_of(b, &part_resource(b, shared, buffers))).flatten() {
                out.put(offset as usize / 4, &words);
            }
        }
        return out;
    }
    let mut heaps: Vec<&Bound> = mine.filter(|b| b.slot.count.is_some() && b.arrives == pipeline::Arrives::Heap { ud }).collect();
    heaps.sort_by_key(|b| matches!(b.slot.shape, Shape::Texture { .. }));
    for b in heaps {
        let count = b.slot.count.unwrap_or(1) as usize;
        let words: Vec<[u32; descriptors::ENTRY_WORDS]> = match b.slot.shape {
            Shape::Texture { dimension, .. } => heap_views(shared, textures, places, b, dimension).iter().map(|view| descriptors::image_words(&descriptors::ImageFacts::of(view, dimension))).collect(),
            Shape::Sampler { comparison } => vec![descriptors::sampler_words(&resources::default_sampler(comparison)); count],
            Shape::Buffer { .. } => vec![descriptors::buffer_words(shared.zeros.size(), b.stride); count],
            Shape::StorageTexture { .. } => Vec::new(),
        };
        for (element, entry) in words.iter().enumerate() {
            out.put(element * descriptors::ENTRY_WORDS, entry);
        }
    }
    out
}

/// The resources of the arrays of group `group` for a material: views,
/// samplers or buffers, as many as each array holds.
enum Array<'a> {
    Views(Vec<&'a wgpu::TextureView>),
    Samplers(Vec<&'a wgpu::Sampler>),
    Buffers(Vec<wgpu::BufferBinding<'a>>),
}

fn arrays<'a>(side: Side<'a>, shared: &'a Shared, textures: &'a dyn Textures, places: &[Option<u64>], group: u32) -> Vec<(u32, Array<'a>)> {
    side.bound
        .iter()
        .filter(|b| b.slot.group == group && b.slot.count.is_some())
        .map(|b| {
            let count = b.slot.count.unwrap_or(1) as usize;
            let array = match b.slot.shape {
                Shape::Texture { dimension, .. } => Array::Views(heap_views(shared, textures, places, b, dimension)),
                Shape::StorageTexture { format, .. } => Array::Views(vec![shared.scratch(format); count]),
                Shape::Sampler { comparison } => Array::Samplers(vec![if comparison { &shared.default_comparison } else { &shared.default_sampler }; count]),
                Shape::Buffer { .. } => Array::Buffers((0..count).map(|_| shared.zeros.as_entire_buffer_binding()).collect()),
            };
            (b.slot.binding, array)
        })
        .collect()
}

fn array_resource<'a>(array: &'a Array<'a>) -> wgpu::BindingResource<'a> {
    match array {
        Array::Views(views) => wgpu::BindingResource::TextureViewArray(views),
        Array::Samplers(samplers) => wgpu::BindingResource::SamplerArray(samplers),
        Array::Buffers(buffers) => wgpu::BindingResource::BufferArray(buffers),
    }
}

/// The pair's group-2 bind group (the heaps) for a material.
pub fn material_group(device: &wgpu::Device, side: Side, shared: &Shared, buffers: &PartBuffers, places: &[Option<u64>], textures: &dyn Textures) -> wgpu::BindGroup {
    let arrays = arrays(side, shared, textures, places, 2);
    let mut entries: Vec<wgpu::BindGroupEntry> = arrays.iter().map(|(binding, array)| wgpu::BindGroupEntry { binding: *binding, resource: array_resource(array) }).collect();
    // A single resource in the heaps' group (none seen): fed as in group 0.
    entries.extend(side.bound.iter().filter(|b| b.slot.group == 2 && b.slot.count.is_none()).map(|b| wgpu::BindGroupEntry { binding: b.slot.binding, resource: part_resource(b, shared, buffers) }));
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("title heaps"), layout: &side.layouts[2], entries: &entries })
}

/// A part's buffers in `scene`.
fn scene_buffers<'a>(scene: &'a Scene, part: &'a Part) -> PartBuffers<'a> {
    let material = &scene.materials[part.material];
    PartBuffers { vertex_block: &part.vertex_block, meshlet_group: &part.meshlet_group, constants: &material.constants, record: &material.record, camera: &scene.camera, transforms: &scene.transforms }
}

/// The dump regions of `scene`'s draws: every compute-form draw's, in
/// scene order, in the arena every pair shares (`computeform::plan_dumps`).
fn scene_plan(pairs: &HashMap<PairKey, PairPipeline>, scene: &Scene) -> super::computeform::DumpPlan {
    let regions: Vec<Option<u64>> = scene.draws.iter().map(|d| {
        let part = &scene.parts[d.part];
        pairs.get(&part.pair).and_then(|p| p.compute.as_ref()).map(|form| form.region(part.meshlets))
    }).collect();
    super::computeform::plan_dumps(&regions, 0)
}

/// The bind groups every draw of `scene` needs, by pair (made once; a
/// frame only records them).
pub fn bind_groups(device: &wgpu::Device, pairs: &HashMap<PairKey, PairPipeline>, shared: &Shared, scene: &Scene) -> HashMap<PairKey, Groups> {
    let mut groups: HashMap<PairKey, Groups> = HashMap::new();
    for draw in &scene.draws {
        let part = &scene.parts[draw.part];
        let Some(pair) = pairs.get(&part.pair) else { continue };
        let g = groups.entry(part.pair).or_default();
        if g.view_info.is_none() {
            let one = view_info_group(device, pair.side());
            g.view_info = Some(one.group);
            g.report = one.report;
            g.capture = one.capture;
        }
        if let Some(form) = pair.compute.as_ref().filter(|_| g.compute.is_none()) {
            g.compute = Some(ComputeGroups { view_info: view_info_group(device, form.side()).group, by_part: HashMap::new(), by_material: HashMap::new(), dump: None });
        }
        let buffers = scene_buffers(scene, part);
        let places = &scene.materials[part.material].textures;
        g.by_part.entry(draw.part).or_insert_with(|| part_group(device, pair.side(), shared, &buffers, places, &scene.textures));
        g.by_material.entry(part.material).or_insert_with(|| material_group(device, pair.side(), shared, &buffers, places, &scene.textures));
        if let (Some(form), Some(c)) = (&pair.compute, &mut g.compute) {
            c.by_part.entry(draw.part).or_insert_with(|| part_group(device, form.side(), shared, &buffers, places, &scene.textures));
            c.by_material.entry(part.material).or_insert_with(|| material_group(device, form.side(), shared, &buffers, places, &scene.textures));
        }
    }
    // One arena for every compute form's draws, chunked under its cap.
    let plan = scene_plan(pairs, scene);
    if plan.chunks > 0 {
        let arena = super::computeform::DumpArena::new(device, plan.binding);
        for (key, g) in &mut groups {
            if let (Some(pair), Some(c)) = (pairs.get(key), g.compute.as_mut()) {
                c.dump = pair.compute.as_ref().map(|form| arena.groups(device, pair, form));
            }
        }
    }
    if !plan.refused.is_empty() {
        eprintln!("title: {} compute-form draws over the dump's most ({} bytes) not drawn", plan.refused.len(), super::computeform::DUMP_MOST);
    }
    groups
}

/// What one recorded pass draws: the draws of the pair `only` (all where
/// `None`), the targets cleared first where `clear`, the GPU's time
/// written into `timestamps` (its two queries) where given.
#[derive(Clone, Copy)]
pub struct PassOptions<'a> {
    pub only: Option<PairKey>,
    /// Only this draw (its number in the scene's draws): a capture's.
    pub one_draw: Option<usize>,
    pub clear: bool,
    pub timestamps: Option<&'a wgpu::QuerySet>,
}

/// The compute forms' dispatches of the draws numbered `computed`, each
/// into its dump region (`plan`).
fn dispatch(encoder: &mut wgpu::CommandEncoder, (pairs, groups): (&HashMap<PairKey, PairPipeline>, &HashMap<PairKey, Groups>), scene: &Scene, computed: &[usize], plan: &super::computeform::DumpPlan) {
    if computed.is_empty() {
        return;
    }
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("title compute forms"), timestamp_writes: None });
    for &k in computed {
        let draw = &scene.draws[k];
        let part = &scene.parts[draw.part];
        let (Some(form), Some(c), Some(placed)) = (pairs.get(&part.pair).and_then(|p| p.compute.as_ref()), groups.get(&part.pair).and_then(|g| g.compute.as_ref()), plan.placed[k]) else { continue };
        let Some(dump) = &c.dump else { continue };
        pass.set_pipeline(&form.pipeline);
        pass.set_bind_group(0, &c.by_part[&draw.part], &form.side().offsets(draw.slot * TRANSFORM_SLOT as u32));
        pass.set_bind_group(1, &c.view_info, &[]);
        pass.set_bind_group(2, &c.by_material[&part.material], &[]);
        pass.set_bind_group(super::computeform::DUMP_GROUP, &dump.compute, &[placed.offset]);
        pass.dispatch_workgroups(part.meshlets, 1, 1);
    }
}

/// Records a G-buffer pass (one a chunk of the compute forms' dumps:
/// each chunk's dispatches, then its draws; the mesh-form draws in the
/// first), then the decals' pass; returns the triangles drawn.
pub fn encode(encoder: &mut wgpu::CommandEncoder, pairs: &HashMap<PairKey, PairPipeline>, groups: &HashMap<PairKey, Groups>, scene: &Scene, targets: &Targets, options: &PassOptions) -> u64 {
    let only = options.only;
    let wanted = |part: &Part| only.is_none_or(|o| o == part.pair);
    let chosen = |k: usize| options.one_draw.is_none_or(|one| one == k);
    let selected: Vec<usize> = (0..scene.draws.len()).filter(|&k| chosen(k) && wanted(&scene.parts[scene.draws[k].part])).collect();
    let blended = |k: usize| scene.parts[scene.draws[k].part].pair.blend.is_some();
    let plan = scene_plan(pairs, scene);
    let chunks = selected.iter().filter_map(|&k| plan.placed[k]).map(|p| p.chunk + 1).max().unwrap_or(0);
    let first_chunk = selected.iter().filter_map(|&k| plan.placed[k]).map(|p| p.chunk).min().unwrap_or(0);
    let mut triangles = 0;
    for chunk in first_chunk..chunks.max(first_chunk + 1) {
        let in_chunk: Vec<usize> = selected.iter().copied().filter(|&k| plan.placed[k].is_some_and(|p| p.chunk == chunk)).collect();
        dispatch(encoder, (pairs, groups), scene, &in_chunk, &plan);
        let mesh_forms: Vec<usize> = if chunk == first_chunk { selected.iter().copied().filter(|&k| plan.placed[k].is_none() && !plan.refused.contains(&k) && !blended(k)).collect() } else { Vec::new() };
        let draws: Vec<usize> = mesh_forms.into_iter().chain(in_chunk).collect();
        let first = chunk == first_chunk;
        triangles += render_pass(encoder, (pairs, groups), scene, targets, &draws, &plan, PassOptions { clear: options.clear && first, timestamps: options.timestamps.filter(|_| first), ..*options });
    }
    // The decals, blended over what the passes before drew (mesh forms
    // only: a blended pair has no compute form).
    let decals: Vec<usize> = selected.iter().copied().filter(|&k| blended(k) && plan.placed[k].is_none() && !plan.refused.contains(&k)).collect();
    if !decals.is_empty() {
        triangles += render_pass(encoder, (pairs, groups), scene, targets, &decals, &plan, PassOptions { clear: false, timestamps: None, ..*options });
    }
    triangles
}

/// One G-buffer render pass of the draws numbered `draws`.
fn render_pass(encoder: &mut wgpu::CommandEncoder, (pairs, groups): (&HashMap<PairKey, PairPipeline>, &HashMap<PairKey, Groups>), scene: &Scene, targets: &Targets, draws: &[usize], plan: &super::computeform::DumpPlan, options: PassOptions) -> u64 {
    let clear = options.clear;
    let views: Vec<(u32, wgpu::TextureView)> = targets.colour.iter().map(|(l, t)| (*l, t.create_view(&Default::default()))).collect();
    let highest = views.iter().map(|(l, _)| *l).max().unwrap_or(0);
    let attachments: Vec<Option<wgpu::RenderPassColorAttachment>> = (0..=highest)
        .map(|l| {
            views.iter().find(|(v, _)| *v == l).map(|(_, view)| wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: if clear { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load }, store: wgpu::StoreOp::Store } })
        })
        .collect();
    let depth = targets.depth.create_view(&Default::default());
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("title gbuffer"),
        color_attachments: &attachments,
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &depth, depth_ops: Some(wgpu::Operations { load: if clear { wgpu::LoadOp::Clear(0.0) } else { wgpu::LoadOp::Load }, store: wgpu::StoreOp::Store }), stencil_ops: None }),
        timestamp_writes: options.timestamps.map(|query_set| wgpu::RenderPassTimestampWrites { query_set, beginning_of_pass_write_index: Some(0), end_of_pass_write_index: Some(1) }),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let mut triangles = 0u64;
    let mut current: Option<PairKey> = None;
    for &k in draws {
        let draw = &scene.draws[k];
        let part = &scene.parts[draw.part];
        let (Some(pair), Some(g)) = (pairs.get(&part.pair), groups.get(&part.pair)) else { continue };
        if current != Some(part.pair) {
            pass.set_pipeline(&pair.pipeline);
            if let Some(view_info) = &g.view_info {
                pass.set_bind_group(1, view_info, &[]);
            }
            current = Some(part.pair);
        }
        pass.set_bind_group(0, &g.by_part[&draw.part], &pair.side().offsets(draw.slot * TRANSFORM_SLOT as u32));
        pass.set_bind_group(2, &g.by_material[&part.material], &[]);
        match (&pair.compute, g.compute.as_ref().and_then(|c| c.dump.as_ref()), plan.placed[k]) {
            // The pull vertex program: three corners of every primitive
            // record of every workgroup.
            (Some(form), Some(dump), Some(placed)) => {
                pass.set_bind_group(super::computeform::DUMP_GROUP, &dump.pull, &[placed.offset]);
                pass.draw(0..3 * part.meshlets * form.primitives, 0..1);
            }
            (Some(_), _, _) => continue,
            (None, _, _) => pass.draw_mesh_tasks(part.meshlets, 1, 1),
        }
        triangles += u64::from(part.triangles);
    }
    triangles
}

/// The camera buffer and the slots of every draw (placements: matrix and
/// palette row).
pub fn frame_buffers(device: &wgpu::Device, view: &vg_content::raster::Camera, aspect: f32, placements: &[([[f32; 4]; 3], u8)]) -> (wgpu::Buffer, wgpu::Buffer) {
    let camera_buffer = resources::buffer(device, "title camera", &camera::buffer(view, aspect));
    let mut transforms = Vec::with_capacity(placements.len().max(1) * TRANSFORM_SLOT);
    for (matrix, tint_row) in placements {
        // The offscreen placements carry no tint colour.
        transforms.extend(camera::transforms(matrix, view.eye, *tint_row, f32::from(*tint_row), [0; 4]));
    }
    transforms.resize(transforms.len().max(TRANSFORM_SLOT), 0);
    (camera_buffer, resources::buffer(device, "title transforms", &transforms))
}

/// A target's texels read back, as RGBA8 (half floats mapped from -1..1
/// to 0..255 in red and green).
pub fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Result<vg_content::pixels::Image, String> {
    let (width, height) = (texture.width(), texture.height());
    let texel = texture.format().block_copy_size(None).unwrap_or(4);
    let row = (width * texel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("title read back"), size: u64::from(row * height), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(height) } },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
    let data = buffer.slice(..).get_mapped_range().map_err(|e| format!("{e:?}"))?;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let line = &data[(y * row) as usize..(y * row + width * texel) as usize];
        for texel_bytes in line.chunks(texel as usize) {
            rgba.extend(match texel {
                4 => [texel_bytes[0], texel_bytes[1], texel_bytes[2], 255],
                _ => {
                    let half = |at: usize| f16_to_f32(u16::from_le_bytes([texel_bytes[at], texel_bytes[at + 1]]));
                    let byte = |v: f32| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                    [byte(half(0)), byte(half(2)), 128, 255]
                }
            });
        }
    }
    Ok(vg_content::pixels::Image { width, height, rgba })
}

/// A half float's value.
pub(super) fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);
    match exponent {
        0 => sign * mantissa * 2f32.powi(-24),
        31 => sign * f32::INFINITY,
        e => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(e - 15),
    }
}

/// The stage a draw's binding is seen by, for the report.
pub fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Mesh => "mesh",
        Stage::Pixel => "pixel",
        Stage::Vertex => "vertex",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn half_floats_read() {
        assert_eq!(super::f16_to_f32(0x3c00), 1.0);
        assert_eq!(super::f16_to_f32(0xc000), -2.0);
        assert_eq!(super::f16_to_f32(0x3800), 0.5);
        assert_eq!(super::f16_to_f32(0), 0.0);
    }
}

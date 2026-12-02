//! A mesh pipeline from a pair of the title's own programs: the mesh
//! program and the G-buffer pixel program of a material shader, both from
//! the IR pack, their interface made to meet (`interface.rs`), their
//! bindings laid out side by side (`bindings.rs`) and each fed what
//! `emulate.rs` says.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use eframe::egui_wgpu::wgpu;

use super::bindings::{self, PIXEL_BINDINGS, Shape, Slot};
use super::emulate::{self, Feed, Stage};
use super::index;
use super::interface;
use super::pack::Pack;
use crate::gui::gpu::program_cache::ProgramCache;

/// The G-buffer's targets by the pixel program's output location: the
/// formats 6StarWarrant saw the title's G-buffer pass use (`world-frame.md`,
/// pass 6): colour in sRGB, three plain targets, the velocity in half
/// floats, a sixth plain target.
pub const GBUFFER: [wgpu::TextureFormat; 6] = [
    wgpu::TextureFormat::Rgba8UnormSrgb,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rg16Float,
    wgpu::TextureFormat::Rgba8Unorm,
];
/// The depth buffer: 32-bit floats, reversed (1 the near plane).
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// One binding of the pair, what it is fed and its layout.
#[derive(Debug, Clone, Copy)]
pub struct Bound {
    pub stage: Stage,
    pub slot: Slot,
    pub feed: Feed,
    /// The stride the lab records for it (what `view_info` holds).
    pub stride: u32,
    /// Its binding number as the program states it (before the pixel
    /// program's are moved up).
    pub own_binding: u32,
}

/// A pair's pipeline and how to bind it.
pub struct PairPipeline {
    pub pipeline: wgpu::RenderPipeline,
    pub layouts: Vec<wgpu::BindGroupLayout>,
    pub bound: Vec<Bound>,
    pub timing: Timing,
}

/// What making a pair cost.
#[derive(Debug, Clone, Copy, Default)]
pub struct Timing {
    pub deserialise: Duration,
    pub modules: Duration,
    pub pipeline: Duration,
}

/// The pair's programs by (key, native program).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PairKey {
    pub mesh: (u64, u32),
    pub pixel: (u64, u32),
}

/// The pixel program's output locations.
fn fragment_outputs(module: &naga::Module) -> Vec<u32> {
    let mut out = Vec::new();
    for entry in module.entry_points.iter().filter(|e| e.stage == naga::ShaderStage::Fragment) {
        let Some(result) = &entry.function.result else { continue };
        match (&result.binding, &module.types[result.ty].inner) {
            (Some(naga::Binding::Location { location, .. }), _) => out.push(*location),
            (None, naga::TypeInner::Struct { members, .. }) => out.extend(members.iter().filter_map(|m| match m.binding {
                Some(naga::Binding::Location { location, .. }) => Some(location),
                _ => None,
            })),
            _ => {}
        }
    }
    out.sort_unstable();
    out
}

/// The bindings of one program with their feeds.
fn bound_of(stage: Stage, module: &naga::Module, record: &index::Program, moved: u32) -> Result<Vec<Bound>, String> {
    let heads = if stage == Stage::Mesh { emulate::masked_heads(module) } else { Vec::new() };
    let mut out = Vec::new();
    for slot in bindings::slots(module)? {
        let own_binding = slot.binding - moved;
        // The lab lists bindings of groups 0 and 2 by number; group 1 is
        // `view_info`, which it does not list.
        let recorded = (slot.group != 1).then(|| record.binding(own_binding)).flatten();
        let feed = emulate::feed(stage, &Slot { binding: own_binding, ..slot }, recorded, &heads);
        out.push(Bound { stage, slot, feed, stride: recorded.map_or(0, |b| b.stride), own_binding });
    }
    Ok(out)
}

/// Makes the pipeline of `pair`: the programs out of `pack`, their
/// records out of `records`; the pixel program changed to show `probe`
/// where one is asked.
pub fn make(device: &wgpu::Device, programs: &ProgramCache, pack: &Pack, records: &HashMap<(u64, u32), index::Program>, pair: PairKey, probe: Option<super::probe::Probe>) -> Result<PairPipeline, String> {
    let mut timing = Timing::default();
    let started = Instant::now();
    let mut mesh = pack.module(pair.mesh.0, pair.mesh.1)?;
    let mut pixel = pack.module(pair.pixel.0, pair.pixel.1)?;
    timing.deserialise = started.elapsed();
    let mesh_record = records.get(&pair.mesh).ok_or("the mesh program is not in the index")?;
    let pixel_record = records.get(&pair.pixel).ok_or("the pixel program is not in the index")?;
    // The lab flags a program whose translation is known to be wrong
    // where the subgroup is narrower than the console's 64 lanes (NVIDIA's
    // 32): not drawn, counted.
    for record in [mesh_record, pixel_record] {
        if let Some(flag) = record.approximations.keys().find(|k| k.starts_with("FLAGGED")) {
            return Err(format!("{} flagged by the lab ({})", record.name, flag.chars().take(60).collect::<String>()));
        }
    }
    interface::meet(&mut mesh, &pixel)?;
    if let Some(probe) = probe {
        super::probe::apply(&mut pixel, probe)?;
    }
    bindings::renumber(&mut pixel, PIXEL_BINDINGS);
    let outputs = fragment_outputs(&pixel);
    if outputs.iter().any(|&l| l as usize >= GBUFFER.len()) {
        return Err(format!("the pixel program writes location {:?}, past the G-buffer's targets", outputs.last()));
    }
    let mut bound = bound_of(Stage::Mesh, &mesh, mesh_record, 0)?;
    bound.extend(bound_of(Stage::Pixel, &pixel, pixel_record, PIXEL_BINDINGS)?);
    // A storage texture is written outside the G-buffer (a side effect
    // the title's other passes read); not emulated, so not drawn.
    if let Some(b) = bound.iter().find(|b| matches!(b.slot.shape, Shape::StorageTexture { .. })) {
        return Err(format!("a storage texture at {}/{} (not emulated)", b.slot.group, b.own_binding));
    }
    let layouts = layouts(device, &bound);
    let started = Instant::now();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mesh_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("title mesh"), source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(mesh)) });
    let pixel_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("title pixel"), source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(pixel)) });
    if let Some(error) = super::device::block_on(scope.pop()) {
        return Err(format!("module: {error}"));
    }
    timing.modules = started.elapsed();
    let started = Instant::now();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let layout_refs: Vec<Option<&wgpu::BindGroupLayout>> = layouts.iter().map(Some).collect();
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("title pair"), bind_group_layouts: &layout_refs, immediate_size: 0 });
    // Every pair draws into all the G-buffer's targets (one pass), writing
    // those its pixel program has outputs for.
    let targets: Vec<Option<wgpu::ColorTargetState>> = (0..GBUFFER.len() as u32)
        .map(|l| Some(wgpu::ColorTargetState { format: GBUFFER[l as usize], blend: None, write_mask: if outputs.contains(&l) { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() } }))
        .collect();
    let pipeline = programs.mesh(device, &wgpu::MeshPipelineDescriptor {
        label: Some("title pair"),
        layout: Some(&pipeline_layout),
        task: None,
        mesh: wgpu::MeshState { module: &mesh_module, entry_point: Some("main"), compilation_options: Default::default() },
        // The title's rasteriser state is not read: no culling (a face is
        // drawn whichever way it turns).
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::Greater), stencil: Default::default(), bias: Default::default() }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState { module: &pixel_module, entry_point: Some("main"), compilation_options: Default::default(), targets: &targets }),
        multiview: None,
        cache: programs.cache(),
    });
    if let Some(error) = super::device::block_on(scope.pop()) {
        return Err(format!("pipeline: {error}"));
    }
    timing.pipeline = started.elapsed();
    Ok(PairPipeline { pipeline, layouts, bound, timing })
}

/// The pair's bind group layouts, groups 0 to 2.
fn layouts(device: &wgpu::Device, bound: &[Bound]) -> Vec<wgpu::BindGroupLayout> {
    (0..3u32)
        .map(|group| {
            let entries: Vec<wgpu::BindGroupLayoutEntry> = bound
                .iter()
                .filter(|b| b.slot.group == group)
                .map(|b| {
                    let visibility = match b.stage {
                        Stage::Mesh => wgpu::ShaderStages::MESH,
                        Stage::Pixel => wgpu::ShaderStages::FRAGMENT,
                    };
                    bindings::layout_entry(&b.slot, visibility, b.feed == Feed::Transforms)
                })
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("title group"), entries: &entries })
        })
        .collect()
}

impl PairPipeline {
    /// The bindings fed per draw at an offset (the transforms), in binding
    /// order: the order of a draw's dynamic offsets.
    pub fn dynamic(&self) -> usize {
        self.bound.iter().filter(|b| b.slot.group == 0 && b.feed == Feed::Transforms).count()
    }
}

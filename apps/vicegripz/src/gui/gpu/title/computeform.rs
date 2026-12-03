//! The compute form of a mesh program (the shader lab's contract 10, from
//! its 8dfe7cf packs): for a mesh program still over a budget after the
//! pair is linked, the lab ships a second translation of the same body as
//! a compute program (pack entry `program + 0x100`) whose exports go to a
//! dump buffer instead of naga's staged mesh output, and the pair is drawn
//! by dispatching it with the mesh draw's group counts, then drawing
//! `groups * primitives` triangles with a **pull vertex program** that
//! reads them back. The pixel program runs unchanged.
//!
//! The dump layout and the pull vertex program are the lab's own
//! (`pullvs.rs`, copied):
//!
//! - workgroup `w` owns `stride` words from `w * stride`, with
//!   `vs = 4 + 4 * locations`;
//! - vertex `v` (< `mv`) at `v * vs`: the position, then each location in
//!   ascending order, four f32 words each;
//! - primitive `p` (< `mp`) at `mv * vs + p * 4`: three vertex indices and a
//!   cull word (1 culled);
//! - then the vertex count and the primitive count;
//! - `stride = mv * vs + mp * 4 + 2`.

use std::time::Instant;

use eframe::egui_wgpu::wgpu;
use naga::Module;

use super::bindings::{Shape, Slot};
use super::emulate::{Feed, Stage};
use super::fallback::Reason;
use super::index;
use super::pullvs;
use super::pack::Pack;
use super::pipeline::{self, Arrives, Bound, ComputeForm, PairPipeline, Refused};
use crate::gui::gpu::program_cache::ProgramCache;

/// The bind group of a compute form's dump, in the compute program (moved
/// there from the lab's `dump_binding`) and the pull vertex program alike:
/// one small group a pair, bound at the draw's region.
pub const DUMP_GROUP: u32 = 3;

/// The bytes of the dump arena every compute form of a frame shares: a
/// frame whose draws need more is drawn in chunks, each its dispatches,
/// then its draws.
pub const DUMP_CAP: u64 = 64 << 20;
/// The most one draw may write (half the arena, so that a chunk always
/// takes at least one draw): a draw over it is not drawn by the title's
/// programs (its pair falls back, logged).
pub const DUMP_MOST: u64 = DUMP_CAP / 2;

/// Where a draw's dump region is: its chunk and its byte offset in the
/// arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub chunk: usize,
    pub offset: u32,
}

/// The dump regions of a frame's draws (`plan_dumps`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DumpPlan {
    /// By draw: its region, `None` for a mesh-form draw or one over
    /// [`DUMP_MOST`].
    pub placed: Vec<Option<Placement>>,
    pub chunks: usize,
    /// The bytes each region is bound as: the largest region's, at a
    /// power of two (at least `floor`).
    pub binding: u64,
    /// The draws over [`DUMP_MOST`].
    pub refused: Vec<usize>,
}

/// Places the draws' dump regions (`regions`: by draw, the bytes of a
/// compute-form draw) in the arena in order, a new chunk where the next
/// region bound at the common binding size would pass [`DUMP_CAP`].
pub fn plan_dumps(regions: &[Option<u64>], floor: u64) -> DumpPlan {
    let mut plan = DumpPlan { placed: vec![None; regions.len()], ..DumpPlan::default() };
    let most = regions.iter().flatten().copied().filter(|&r| r <= DUMP_MOST).max();
    let Some(most) = most else {
        plan.refused = regions.iter().enumerate().filter(|(_, r)| r.is_some()).map(|(k, _)| k).collect();
        return plan;
    };
    plan.binding = most.max(floor).next_power_of_two().min(DUMP_MOST);
    let (mut chunk, mut running) = (0usize, 0u64);
    for (k, region) in regions.iter().enumerate() {
        let Some(region) = *region else { continue };
        if region > DUMP_MOST {
            plan.refused.push(k);
            continue;
        }
        if running + plan.binding > DUMP_CAP {
            (chunk, running) = (chunk + 1, 0);
        }
        plan.placed[k] = Some(Placement { chunk, offset: running as u32 });
        running += region;
    }
    plan.chunks = chunk + 1;
    plan
}

/// The dump arena ([`DUMP_CAP`] bytes) and the size its regions are bound
/// at.
pub struct DumpArena {
    buffer: wgpu::Buffer,
    pub binding: u64,
}

/// A pair's bind groups of the arena: its compute program's and its pull
/// vertex program's.
pub struct DumpGroups {
    pub compute: wgpu::BindGroup,
    pub pull: wgpu::BindGroup,
}

impl DumpArena {
    pub fn new(device: &wgpu::Device, binding: u64) -> DumpArena {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("title compute form dump"), size: DUMP_CAP, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        DumpArena { buffer, binding }
    }

    /// The arena's groups for `pair`, whose compute form is `form`.
    pub fn groups(&self, device: &wgpu::Device, pair: &PairPipeline, form: &ComputeForm) -> DumpGroups {
        let group = |layout: &wgpu::BindGroupLayout| {
            let resource = wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &self.buffer, offset: 0, size: wgpu::BufferSize::new(self.binding) });
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("title dump"), layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource }] })
        };
        let at = DUMP_GROUP as usize;
        DumpGroups { compute: group(&form.layouts[at]), pull: group(&pair.layouts[at]) }
    }
}

/// A pair's compute form, its programs read and checked: the compute
/// program, the pull vertex program and the dump layout.
pub struct Prepared {
    pub compute: Module,
    pull: Module,
    layout: pullvs::Layout,
}

impl Prepared {
    /// The compute form of the mesh program `mesh` (its record and its
    /// module before linking) for the pixel program `pixel`: the dump
    /// layout read off the mesh program and checked against the lab's
    /// record, the linker's plan for the pull vertex program.
    pub fn new(pack: &Pack, record: &index::Program, mesh: (u64, u32), unlinked: &Module, pixel: &Module) -> Result<Prepared, String> {
        let program = record.compute_program.ok_or("no compute form")?;
        let mut compute = pack.module(mesh.0, program)?;
        super::bindings::shrink_heaps(&mut compute);
        let dump = record.dump_binding.ok_or("no dump binding in the lab's record")?;
        let global = compute.global_variables.iter_mut().find(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == dump.group && b.binding == dump.binding)).ok_or("the compute form has no global at the dump binding")?;
        global.1.binding = Some(naga::ResourceBinding { group: DUMP_GROUP, binding: 0 });
        let layout = pullvs::Layout::of(unlinked).ok_or("the mesh program's outputs are not a vertex struct")?;
        if record.dump_locations.as_ref().is_some_and(|l| *l != layout.locations) || record.mesh_max.is_some_and(|m| m != [layout.mv, layout.mp]) || record.dump_stride_words.is_some_and(|w| w != layout.stride()) {
            return Err(format!("the dump layout read off the mesh program ({layout:?}, {} words) is not the lab's record", layout.stride()));
        }
        // The lab's pull program, its dump moved to the dump's group: by
        // semantic with the dense locations `linksem::link_pair` gives the
        // pixel program, else by number.
        let mut pull = match super::linksem::link_pair(unlinked, pixel)? {
            Some(_) => pullvs::build_linked_pair(unlinked, pixel)?,
            None => pullvs::build_linked(unlinked, pixel)?,
        };
        let dump_global = pull.global_variables.iter_mut().find(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == 0 && b.binding == 0)).ok_or("the pull program has no dump at group 0, binding 0")?;
        dump_global.1.binding = Some(naga::ResourceBinding { group: DUMP_GROUP, binding: 0 });
        Ok(Prepared { compute, pull, layout })
    }
}

/// The pull program's binding of the dump.
fn pull_dump() -> Bound {
    Bound { stage: Stage::Vertex, slot: Slot { group: DUMP_GROUP, binding: 0, shape: Shape::Buffer { writable: false }, count: None }, feed: Feed::Dump, stride: 0, own_binding: 0, arrives: Arrives::Elsewhere, words: Vec::new() }
}

/// Makes a compute form's pipelines: the compute program with the mesh
/// program's bindings (`bound`'s mesh side), the pull vertex program with
/// the pixel program (its side and the dump). `made` carries what the
/// pair's making found so far.
pub fn make(device: &wgpu::Device, programs: &ProgramCache, prepared: Prepared, bound: Vec<Bound>, pixel: Module, outputs: &[u32], made: (super::prune::Budget, pipeline::Timing, Vec<String>)) -> Result<PairPipeline, Refused> {
    let (budget, mut timing, descriptor_reads) = made;
    let (mesh_side, pixel_side): (Vec<Bound>, Vec<Bound>) = bound.into_iter().partition(|b| b.stage == Stage::Mesh);
    if !mesh_side.iter().any(|b| b.feed == Feed::Dump) {
        return Err(Refused::new(Reason::BindingUnresolved, "the compute form's dump binding is not where the lab's record puts it".into()));
    }
    let render_side: Vec<Bound> = std::iter::once(pull_dump()).chain(pixel_side).collect();
    let compute_layouts = pipeline::layouts(device, &mesh_side, wgpu::ShaderStages::COMPUTE);
    let render_layouts = pipeline::layouts(device, &render_side, wgpu::ShaderStages::COMPUTE);
    let started = Instant::now();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = |label: &'static str, module: Module| device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)) });
    let (compute_module, pull_module, pixel_module) = (module("title compute form", prepared.compute), module("title pull", prepared.pull), module("title pixel", pixel));
    if let Some(error) = super::device::block_on(scope.pop()) {
        return Err(Refused::error(format!("module: {error}")));
    }
    timing.modules = started.elapsed();
    let started = Instant::now();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline_layout = |layouts: &[wgpu::BindGroupLayout]| {
        let refs: Vec<Option<&wgpu::BindGroupLayout>> = layouts.iter().map(Some).collect();
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("title pair"), bind_group_layouts: &refs, immediate_size: 0 })
    };
    let compute = programs.compute(device, &wgpu::ComputePipelineDescriptor { label: Some("title compute form"), layout: Some(&pipeline_layout(&compute_layouts)), module: &compute_module, entry_point: None, compilation_options: Default::default(), cache: programs.cache() });
    let targets = pipeline::gbuffer_targets(outputs);
    let render = programs.render(device, &wgpu::RenderPipelineDescriptor {
        label: Some("title pull"),
        layout: Some(&pipeline_layout(&render_layouts)),
        vertex: wgpu::VertexState { module: &pull_module, entry_point: Some("main"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        depth_stencil: Some(pipeline::depth_state()),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState { module: &pixel_module, entry_point: Some("main"), compilation_options: Default::default(), targets: &targets }),
        multiview_mask: None,
        cache: programs.cache(),
    });
    if let Some(error) = super::device::block_on(scope.pop()) {
        return Err(Refused::error(format!("pipeline: {error}")));
    }
    timing.pipeline = started.elapsed();
    let alignment = u64::from(device.limits().min_storage_buffer_offset_alignment);
    let form = ComputeForm { pipeline: compute, bound: mesh_side, layouts: compute_layouts, stride_bytes: 4 * u64::from(prepared.layout.stride()), primitives: prepared.layout.mp, alignment };
    Ok(PairPipeline { pipeline: render, budget, layouts: render_layouts, bound: render_side, timing, descriptor_reads, compute: Some(form) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dump_regions_are_chunked_under_the_cap() {
        let mib = 1u64 << 20;
        // Two 20 MiB draws, a mesh-form draw, one over the most, a 1 MiB one.
        let plan = plan_dumps(&[Some(20 * mib), Some(20 * mib), None, Some(DUMP_MOST + 1), Some(mib)], 0);
        assert_eq!(plan.binding, 32 * mib);
        assert_eq!(plan.refused, [3]);
        assert_eq!(plan.placed[0], Some(Placement { chunk: 0, offset: 0 }));
        // 20 MiB + 32 MiB bound fits; 40 MiB + 32 would pass 64.
        assert_eq!(plan.placed[1], Some(Placement { chunk: 0, offset: (20 * mib) as u32 }));
        assert_eq!((plan.placed[2], plan.placed[4]), (None, Some(Placement { chunk: 1, offset: 0 })));
        assert_eq!(plan.chunks, 2);
    }
}

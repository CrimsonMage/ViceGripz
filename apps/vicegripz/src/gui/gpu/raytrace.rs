//! Ray-traced sun shadows: the views' first use of ray tracing, through
//! wgpu's ray queries and a hand-written program (`raytrace.wgsl`).
//!
//! Each model on the GPU gets a bottom-level acceleration structure once,
//! built from its own vertex and index buffers (nothing copied) out of
//! the parts that cast a solid shadow. Each frame the placements drawn
//! go into the top-level structure by their matrices, rebuilt only when
//! what is drawn changed, and one compute pass traces a ray a pixel from
//! the depth pass's surface toward the sun, ending at the first hit. The
//! colour pass takes that where it was traced at the fragment's own
//! surface and the shadow cascades elsewhere (hair strands, glass:
//! `scene.wgsl`, `sun_visibility`).
//!
//! The casters are the placements drawn this frame, as for the cascades,
//! so the levels of detail chosen by distance decide what far shadows
//! cost. Not yet: parts with alpha-tested holes (leaves, fences) are left
//! out rather than tested at each hit.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui_wgpu::wgpu;

use super::program_cache::ProgramCache;
use super::{FLAT_VERTEX, Frame, GpuModel, INSTANCE, Part, Run};
use vg_content::look::Family;

mod stopwatch;
pub use stopwatch::{Span, Stopwatch, Tally};

/// Writes `span`'s start or end where a stopwatch times this frame.
pub fn stamp(watch: Option<&Stopwatch>, encoder: &mut wgpu::CommandEncoder, span: Span, end: bool) {
    if let Some(watch) = watch {
        watch.stamp(encoder, span, end);
    }
}

/// Whether the views trace the sun's shadows, where the device can
/// (`VG_RAYTRACE=on` starts with it on).
pub static RAYTRACE: AtomicBool = AtomicBool::new(false);
/// Whether the device can trace rays (set once the device is made).
pub static AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Bytes of the trace's uniforms (`Params` of `raytrace.wgsl`).
const PARAMS_BYTES: u64 = 64 + 16 + 16;
/// At most this many triangles go into new bottom-level structures in a
/// frame, so a region coming in does not stall one frame.
const TRIANGLES_PER_FRAME: u64 = 2_000_000;
/// The smallest top-level structure made, in placements.
const LEAST_PLACEMENTS: u32 = 1024;

/// What `VG_RAYTRACE` says: `off` keeps the device from being asked.
fn setting() -> Option<String> {
    std::env::var("VG_RAYTRACE").ok()
}

/// The device features ray tracing takes, where the adapter has them
/// (none with `VG_RAYTRACE=off`).
pub fn wanted_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    let wanted = wgpu::Features::EXPERIMENTAL_RAY_QUERY;
    if setting().is_some_and(|v| v == "off") || !adapter.features().contains(wanted) {
        return wgpu::Features::empty();
    }
    wanted
}

/// `limits` with the adapter's own acceleration-structure limits where
/// ray tracing is asked for (wgpu's defaults for them are 0).
pub fn with_limits(limits: wgpu::Limits, adapter: &wgpu::Adapter, features: wgpu::Features) -> wgpu::Limits {
    if features.is_empty() {
        return limits;
    }
    let own = adapter.limits();
    wgpu::Limits {
        max_blas_primitive_count: own.max_blas_primitive_count,
        max_blas_geometry_count: own.max_blas_geometry_count,
        max_tlas_instance_count: own.max_tlas_instance_count,
        max_acceleration_structures_per_shader_stage: own.max_acceleration_structures_per_shader_stage,
        max_buffers_and_acceleration_structures_per_shader_stage: own.max_buffers_and_acceleration_structures_per_shader_stage,
        ..limits
    }
}

/// The token wgpu takes for its experimental features, given where ray
/// tracing is asked for.
pub fn experimental(features: wgpu::Features) -> wgpu::ExperimentalFeatures {
    if features.is_empty() {
        return wgpu::ExperimentalFeatures::disabled();
    }
    // SAFETY: (of the token, not of memory) ray queries are wgpu's
    // experimental feature; only this module, behind its switch, uses them.
    unsafe { wgpu::ExperimentalFeatures::enabled() }
}

/// Notes whether `device` can trace rays, and the switch's first state.
pub fn note_device(device: &wgpu::Device) {
    let can = device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY);
    AVAILABLE.store(can, Ordering::Relaxed);
    RAYTRACE.store(can && setting().is_some_and(|v| v == "on"), Ordering::Relaxed);
    eprintln!("raytrace: ray queries {}", if can { "available (the Rays switch)" } else { "not available" });
}

/// The switch in a view's row, where the device can trace rays.
pub fn switch(ui: &mut eframe::egui::Ui) {
    if !AVAILABLE.load(Ordering::Relaxed) {
        return;
    }
    let mut on = RAYTRACE.load(Ordering::Relaxed);
    if super::super::kit::toggle(ui, &mut on, super::super::kit::glyph::LIGHT, "Rays", "The sun's shadows traced by rays against the placements drawn (off: the shadow cascades)") {
        RAYTRACE.store(on, Ordering::Relaxed);
    }
}

/// The trace's program and its stopwatch, made where the device can.
pub struct Programs {
    pipeline: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    /// The GPU's time for the cascades, the structures and the trace.
    pub stopwatch: Option<Stopwatch>,
}

impl Programs {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, programs: &ProgramCache) -> Option<Programs> {
        if !device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
            return None;
        }
        let module = programs.module(device, "raytrace", super::sources::RAYTRACE_WGSL);
        let pipeline = super::device::compute(device, programs, &module, "cs_sun_shadow");
        let params = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ray params"), size: PARAMS_BYTES, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Some(Programs { pipeline, params, stopwatch: Stopwatch::new(device, queue) })
    }
}

/// The buffer usages a model's vertices and indices take on a device
/// that traces rays (the structures are built from them).
pub fn model_usages(device: &wgpu::Device) -> wgpu::BufferUsages {
    if device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) { wgpu::BufferUsages::BLAS_INPUT } else { wgpu::BufferUsages::empty() }
}

/// Whether a part casts a solid shadow the structures hold: not glass, a
/// decal, a lens, water or hair, and without alpha-tested holes (not
/// tested at each hit yet).
fn casts(part: &Part) -> bool {
    !part.look.family.blended() && !part.look.strands && !super::draw::cut_by_alpha(&part.look) && !matches!(part.look.family, Family::Foliage)
}

/// The sun and the eye for a trace.
pub struct Sun {
    /// Clip space (depth reversed) to the world, columns first.
    pub unclip: [f32; 16],
    pub eye: [f32; 3],
    /// Toward the sun, of length 1.
    pub toward: [f32; 3],
    /// The longest ray, in metres.
    pub reach: f32,
}

/// The structure a placement of model `key` drawn at `level` is traced
/// with, of those `built`: that level's, else the nearest coarser one
/// built, else the nearest finer.
fn structure(built: &HashMap<(u64, u8), wgpu::Blas>, key: u64, level: u8) -> Option<&wgpu::Blas> {
    let coarser = (level..vg_content::model::LEVELS as u8).find_map(|l| built.get(&(key, l)));
    coarser.or_else(|| (0..level).rev().find_map(|l| built.get(&(key, l))))
}

/// The acceleration structures of what is on the GPU, and what the last
/// top level was built from.
#[derive(Default)]
pub struct Scene {
    /// The bottom-level structure of each level of detail of each model,
    /// by the model's key and the level (none: it casts no solid shadow):
    /// a placement is traced at the level it is drawn at, so the far ones
    /// cost the title's coarse levels.
    built: HashMap<(u64, u8), wgpu::Blas>,
    /// Levels of models uploaded and not built yet, the oldest first.
    waiting: Vec<(u64, u8)>,
    tlas: Option<wgpu::Tlas>,
    capacity: u32,
    /// The placements the top level holds.
    placed: usize,
    /// The draws and matrices it was built from, and whether a model's
    /// structure came or went since.
    last_draws: Vec<Run>,
    last_instances: Vec<f32>,
    changed: bool,
    /// Triangles in the bottom-level structures (logged).
    pub triangles: u64,
}

impl Scene {
    /// Has the structures of the model `key`'s `levels` levels of detail
    /// built (from the next frame on), the coarsest first: the cheapest
    /// stand in for the others until they are built.
    pub(super) fn add(&mut self, key: u64, levels: usize) {
        self.waiting.extend((0..levels.max(1) as u8).rev().map(|level| (key, level)));
    }

    /// Forgets the model `key`'s structures.
    pub(super) fn forget(&mut self, key: u64) {
        self.waiting.retain(|(k, _)| *k != key);
        let before = self.built.len();
        self.built.retain(|(k, _), _| *k != key);
        self.changed |= self.built.len() != before;
    }

    /// Forgets every structure.
    pub(super) fn clear(&mut self) {
        *self = Scene::default();
    }

    /// The placements in the top level.
    /// Whether models wait for their structures, the top level waits to
    /// take new ones, or none has been placed.
    pub(super) fn building(&self) -> bool {
        !self.waiting.is_empty() || self.changed || self.placed == 0
    }

    /// What the structures hold, in a line: placements traced, models
    /// built and their triangles, models waiting.
    pub(super) fn report(&self) -> String {
        format!("{} placements traced, {} models built ({:.2} M triangles), {} waiting", self.placed, self.built.len(), self.triangles as f64 / 1e6, self.waiting.len())
    }

    /// Where the structures stand for `frame`: what is traced, drawn,
    /// built and waiting.
    pub(super) fn tally(&self, frame: &Frame) -> Tally {
        Tally {
            placed: self.placed as u64,
            drawn: frame.draws.iter().map(|run| u64::from(run.count)).sum(),
            built: self.built.len() as u64,
            waiting: self.waiting.len() as u64,
            triangles: self.triangles,
        }
    }

    /// Builds what waits (a bounded amount) and the top level from
    /// `frame`'s placements; whether there is a top level to trace.
    pub(super) fn prepare(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, models: &super::IdMap<GpuModel>, frame: &Frame) -> bool {
        let made = self.make_waiting(device, models);
        let entries: Vec<wgpu::BlasBuildEntry> = made
            .iter()
            .filter_map(|((key, _), blas, geometries)| {
                let model = models.get(key)?;
                let triangles = geometries
                    .iter()
                    .map(|(first, size)| wgpu::BlasTriangleGeometry {
                        size,
                        vertex_buffer: &model.vertices,
                        first_vertex: 0,
                        vertex_stride: (model.stride * 4) as u64,
                        index_buffer: Some(&model.indices),
                        first_index: Some(*first),
                        transform_buffer: None,
                        transform_buffer_offset: None,
                    })
                    .collect();
                Some(wgpu::BlasBuildEntry { blas, geometry: wgpu::BlasGeometries::TriangleGeometries(triangles) })
            })
            .collect();
        self.changed |= !entries.is_empty();
        let rebuild = self.place(device, frame);
        encoder.build_acceleration_structures(entries.iter(), self.tlas.iter().filter(|_| rebuild));
        drop(entries);
        // The top level was filled before these were built (they build in
        // the same call), so it is filled again next frame with them.
        self.changed |= !made.is_empty();
        for (key, blas, _) in made {
            self.built.insert(key, blas);
        }
        self.tlas.is_some() && self.placed > 0
    }

    /// Makes the structures of waiting models, up to the frame's share of
    /// triangles: each with its casting parts' first index and size.
    fn make_waiting(&mut self, device: &wgpu::Device, models: &super::IdMap<GpuModel>) -> Vec<((u64, u8), wgpu::Blas, Vec<(u32, wgpu::BlasTriangleGeometrySizeDescriptor)>)> {
        let mut made = Vec::new();
        let mut triangles = 0u64;
        while triangles < TRIANGLES_PER_FRAME && !self.waiting.is_empty() {
            let (key, level) = self.waiting.remove(0);
            let Some(model) = models.get(&key).filter(|m| m.stride != FLAT_VERTEX) else {
                continue;
            };
            let vertex_count = (model.vertices.size() / (model.stride * 4) as u64) as u32;
            let geometries: Vec<(u32, wgpu::BlasTriangleGeometrySizeDescriptor)> = model
                .parts
                .iter()
                .filter(|part| part.level == level && part.count >= 3 && casts(part))
                .map(|part| {
                    let size = wgpu::BlasTriangleGeometrySizeDescriptor {
                        vertex_format: wgpu::VertexFormat::Float32x3,
                        vertex_count,
                        index_format: Some(wgpu::IndexFormat::Uint32),
                        index_count: Some(part.count / 3 * 3),
                        flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
                    };
                    (part.first, size)
                })
                .collect();
            if geometries.is_empty() {
                continue;
            }
            let model_triangles: u64 = geometries.iter().map(|(_, size)| u64::from(size.index_count.unwrap_or(0) / 3)).sum();
            triangles += model_triangles;
            self.triangles += model_triangles;
            let blas = device.create_blas(
                &wgpu::CreateBlasDescriptor { label: Some("model"), flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE, update_mode: wgpu::AccelerationStructureUpdateMode::Build },
                wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: geometries.iter().map(|(_, size)| size.clone()).collect() },
            );
            made.push(((key, level), blas, geometries));
        }
        made
    }

    /// Fills the top level with `frame`'s placements of built models,
    /// unless nothing changed since; whether it is to be built again.
    fn place(&mut self, device: &wgpu::Device, frame: &Frame) -> bool {
        if !self.changed && self.last_draws == frame.draws && self.last_instances == frame.instances {
            return false;
        }
        let wanted: u32 = frame.draws.iter().filter(|run| structure(&self.built, run.key, run.level).is_some()).map(|run| run.count).sum();
        self.ensure_capacity(device, wanted);
        let Some(tlas) = &mut self.tlas else {
            return false;
        };
        let mut slot = 0;
        for run in &frame.draws {
            let Some(blas) = structure(&self.built, run.key, run.level) else {
                continue;
            };
            for instance in run.placements() {
                let Some(rows) = frame.instances.get(instance as usize * INSTANCE..instance as usize * INSTANCE + 12) else {
                    continue;
                };
                let transform: [f32; 12] = std::array::from_fn(|k| rows[k]);
                tlas[slot] = Some(wgpu::TlasInstance::new(blas, transform, 0, 0xff));
                slot += 1;
            }
        }
        for stale in slot..self.placed {
            tlas[stale] = None;
        }
        self.placed = slot;
        self.last_draws.clone_from(&frame.draws);
        self.last_instances.clone_from(&frame.instances);
        self.changed = false;
        true
    }

    /// A top level that holds `wanted` placements (made again, larger,
    /// when it does not).
    fn ensure_capacity(&mut self, device: &wgpu::Device, wanted: u32) {
        if self.tlas.is_some() && wanted <= self.capacity {
            return;
        }
        let capacity = wanted.max(LEAST_PLACEMENTS).next_power_of_two().min(device.limits().max_tlas_instance_count.max(1));
        self.tlas = Some(device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: Some("placements"),
            max_instances: capacity,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        }));
        self.capacity = capacity;
        self.placed = 0;
    }

    /// Traces the sun's shadow of each pixel of `depth` into `mask`: its
    /// distance from the eye, negative where it is in shadow, 0 where
    /// nothing is drawn.
    pub(super) fn trace(&self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, programs: &Programs, (depth, mask, size): (&wgpu::TextureView, &wgpu::TextureView, [u32; 2]), sun: &Sun) {
        let Some(tlas) = &self.tlas else {
            return;
        };
        queue.write_buffer(&programs.params, 0, &params_bytes(sun));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ray trace"),
            layout: &programs.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: programs.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(mask) },
                wgpu::BindGroupEntry { binding: 3, resource: tlas.as_binding() },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sun rays"), timestamp_writes: None });
        pass.set_pipeline(&programs.pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(size[0].div_ceil(8), size[1].div_ceil(8), 1);
    }
}

/// The trace's uniforms (`Params` of `raytrace.wgsl`).
fn params_bytes(sun: &Sun) -> Vec<u8> {
    let mut floats = sun.unclip.to_vec();
    floats.extend([sun.eye[0], sun.eye[1], sun.eye[2], 0.0]);
    floats.extend([sun.toward[0], sun.toward[1], sun.toward[2], sun.reach]);
    floats.iter().flat_map(|f| f.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_params_are_the_size_the_program_reads() {
        let sun = Sun { unclip: [0.0; 16], eye: [1.0, 2.0, 3.0], toward: [0.0, 0.0, 1.0], reach: 500.0 };
        let bytes = params_bytes(&sun);
        assert_eq!(bytes.len() as u64, PARAMS_BYTES);
        assert_eq!(f32::from_le_bytes(bytes[64..68].try_into().unwrap()), 1.0);
        assert_eq!(f32::from_le_bytes(bytes[92..96].try_into().unwrap()), 500.0);
    }

    #[test]
    fn glass_hair_and_cut_outs_cast_no_solid_shadow() {
        let mut part = Part::plain(0, 3);
        assert!(casts(&part));
        part.look.family = Family::Glass;
        assert!(!casts(&part));
        part.look.family = Family::Hair;
        assert!(!casts(&part));
        part.look = Default::default();
        part.look.cutout = true;
        assert!(!casts(&part));
    }
}

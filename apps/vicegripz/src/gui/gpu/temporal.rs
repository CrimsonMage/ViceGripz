//! The temporal resolve (`temporal.wgsl`): the jitter the scene's
//! projection moves by each frame, and the two pictures of history a
//! view keeps, one read and one written each frame. It runs over the
//! timecycle's lit picture after the particles and before the exposure
//! (`draw.rs`, `atmosphere_and_particles`); without the timecycle there
//! is no jitter and no resolve.

use std::cell::Cell;
use std::sync::atomic::AtomicBool;

use eframe::egui_wgpu::wgpu;

use super::device;
use super::program_cache::ProgramCache;

/// Whether the resolve runs (`VG_TEMPORAL=off` turns it off, to
/// compare).
pub static RESOLVE: AtomicBool = AtomicBool::new(true);

/// The jitter's phases: the title's sequence repeats every eight frames
/// (measured over eleven captured frames).
const PHASES: u32 = 8;
/// The plastic constant, the root of x³ = x + 1: the R2 sequence's
/// step, its square the second axis's.
const PLASTIC: f64 = 1.324_717_957_244_746;
/// The materials' textures' mip bias while the resolve runs: the
/// title's two-thirds render's ratio, log2(2/3) (its samplers' bias,
/// inferred: the evaluator's ground-fidelity note, 3.2), which keeps
/// the detail the resolve's pixel-wide average takes off.
pub const MIP_BIAS: f32 = -0.585;
/// Bytes of the resolve's uniforms (`Temporal` of `temporal.wgsl`).
const UNIFORM_BYTES: u64 = 24 * 4;

/// The frame's jitter in pixels (x right, y down) at frame `number`:
/// the R2 sequence's point, each axis about the pixel's middle.
pub fn jitter(number: u32) -> [f32; 2] {
    let n = f64::from(number % PHASES);
    let axis = |step: f64| ((0.5 + n / step).fract() - 0.5) as f32;
    [axis(PLASTIC), axis(PLASTIC * PLASTIC)]
}

/// `clip` (rows first) moved so the picture it draws moves by `jitter`
/// pixels (x right, y down) on a view `size` pixels across and down.
pub fn jittered(clip: &[[f32; 4]; 4], jitter: [f32; 2], size: [u32; 2]) -> [[f32; 4]; 4] {
    let across = 2.0 * jitter[0] / size[0].max(1) as f32;
    let down = -2.0 * jitter[1] / size[1].max(1) as f32;
    let mut moved = *clip;
    for column in 0..4 {
        moved[0][column] += across * clip[3][column];
        moved[1][column] += down * clip[3][column];
    }
    moved
}

/// The resolve's pipeline and its history's sampler.
pub struct Programs {
    resolve: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
}

impl Programs {
    pub fn new(device: &wgpu::Device, programs: &ProgramCache) -> Programs {
        let module = programs.module(device, "temporal", super::sources::TEMPORAL_WGSL);
        Programs {
            resolve: device::compute(device, programs, &module, "cs_resolve"),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() }),
        }
    }
}

/// A frame's camera as the resolve takes it: its projection without the
/// jitter (rows first, depth reversed) and the jitter in pixels.
pub struct Camera {
    pub clip: [[f32; 4]; 4],
    pub jitter: [f32; 2],
}

/// What a frame's resolve reads and writes: the lit picture (read, then
/// written back with the resolved one) and the scene's depth.
pub struct Pictures<'a> {
    pub lit: &'a wgpu::Texture,
    pub lit_view: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
}

/// A view's history: two pictures its size, the one written last, and
/// last frame's camera (none until a frame was resolved).
pub struct Temporal {
    size: [u32; 2],
    pictures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    uniforms: wgpu::Buffer,
    written: Cell<usize>,
    previous: Cell<Option<[[f32; 4]; 4]>>,
}

impl Temporal {
    pub fn new(device: &wgpu::Device, size: [u32; 2]) -> Temporal {
        let picture = || {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("temporal history"),
                size: wgpu::Extent3d { width: size[0].max(1), height: size[1].max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: device::HDR,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let pictures = [picture(), picture()];
        let views = [0, 1].map(|k| pictures[k].create_view(&wgpu::TextureViewDescriptor::default()));
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor { label: Some("temporal"), size: UNIFORM_BYTES, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Temporal { size, pictures, views, uniforms, written: Cell::new(0), previous: Cell::new(None) }
    }

    /// Forgets the history: the next frame starts it again (a cut, or a
    /// frame drawn without the resolve).
    pub fn forget(&self) {
        self.previous.set(None);
    }

    /// Resolves the frame's lit picture against the history, writes the
    /// result into the other history picture and back over the lit one.
    pub fn resolve(&self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, programs: &Programs, pictures: &Pictures, camera: &Camera) {
        let read = self.written.get();
        let write = 1 - read;
        queue.write_buffer(&self.uniforms, 0, super::bytes_of(&self.uniform_floats(camera)));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("temporal"),
            layout: &programs.resolve.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(pictures.lit_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.views[read]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(pictures.depth) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&programs.sampler) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&self.views[write]) },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("temporal"), timestamp_writes: None });
            pass.set_pipeline(&programs.resolve);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(self.size[0].div_ceil(8), self.size[1].div_ceil(8), 1);
        }
        encoder.copy_texture_to_texture(
            self.pictures[write].as_image_copy(),
            pictures.lit.as_image_copy(),
            wgpu::Extent3d { width: self.size[0].max(1), height: self.size[1].max(1), depth_or_array_layers: 1 },
        );
        self.written.set(write);
        self.previous.set(Some(camera.clip));
    }

    /// `Temporal` of `temporal.wgsl`: the reprojection by columns, the
    /// jitter and whether there is history, the size.
    fn uniform_floats(&self, camera: &Camera) -> [f32; 24] {
        let previous = self.previous.get();
        let reproject = reprojection(&previous.unwrap_or(camera.clip), &camera.clip);
        let mut floats = [0.0; 24];
        floats[..16].copy_from_slice(&std::array::from_fn::<f32, 16, _>(|i| reproject[i % 4][i / 4]));
        floats[16..20].copy_from_slice(&[camera.jitter[0], camera.jitter[1], f32::from(u8::from(previous.is_some())), 0.0]);
        let [w, h] = self.size.map(|s| s.max(1) as f32);
        floats[20..].copy_from_slice(&[w, h, 1.0 / w, 1.0 / h]);
        floats
    }
}

/// From `current`'s clip space to `previous`'s (rows first): previous
/// times the inverse of current, in double precision.
pub fn reprojection(previous: &[[f32; 4]; 4], current: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let back = super::draw::inverse_f64(current);
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| f64::from(previous[r][k]) * back[k][c]).sum::<f64>() as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_jitter_walks_eight_points_within_the_pixel() {
        let points: Vec<[f32; 2]> = (0..PHASES).map(jitter).collect();
        assert!(points.iter().flatten().all(|v| v.abs() <= 0.5));
        // Eight different points, then the same again.
        for (i, a) in points.iter().enumerate() {
            assert!(points[i + 1..].iter().all(|b| a != b));
        }
        assert_eq!(jitter(PHASES), points[0]);
        // The first: n = 0 sits at the pixel's middle.
        assert_eq!(points[0], [0.0, 0.0]);
        // As measured in the title's frames (the evaluator's
        // ground-fidelity note, 1.4).
        for (n, measured) in [(1, [-0.2451, -0.4302]), (3, [0.2646, -0.2905]), (6, [-0.4707, 0.4190])] {
            let ours = points[n];
            assert!((ours[0] - measured[0]).abs() < 1e-3 && (ours[1] - measured[1]).abs() < 1e-3, "{n}: {ours:?}");
        }
    }

    #[test]
    fn a_still_camera_far_from_the_origin_reprojects_exactly() {
        // A projection whose camera stands 3,000 m out: last frame's
        // and this one's the same, the reprojection is the identity to
        // well under a thousandth of a pixel's share.
        let clip = [[1.2, 0.0, 0.0, 3_600.0], [0.0, 0.0, 2.1, -6_300.0], [0.0, 0.1, 0.0, 296.9], [0.0, 1.0, 0.0, -2_970.0]];
        let m = reprojection(&clip, &clip);
        for (r, row) in m.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                let expected = if r == c { 1.0 } else { 0.0 };
                assert!((v - expected).abs() < 1e-6, "{r} {c}: {v}");
            }
        }
    }

    #[test]
    fn a_jittered_projection_moves_the_picture_by_the_jitter() {
        // A plain projection: x and y as they are, w = 1.
        let clip = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let moved = jittered(&clip, [0.5, 0.25], [100, 50]);
        let p = [0.2, -0.4, 0.5, 1.0];
        let x: f32 = (0..4).map(|c| moved[0][c] * p[c]).sum();
        let y: f32 = (0..4).map(|c| moved[1][c] * p[c]).sum();
        // Half a pixel right is 1/100 of clip space's 2; a quarter pixel
        // down is 1/100 of it up.
        assert!((x - (0.2 + 0.01)).abs() < 1e-6);
        assert!((y - (-0.4 - 0.01)).abs() < 1e-6);
    }
}

//! Screen-space reflections (`reflect.wgsl`): per view, the previous
//! frame's lit picture (the history), a half-resolution target of
//! reflections, and the pass that traces them after the depth pass. The
//! colour pass reads the target (`scene.wgsl`, `screen_reflection`); after
//! it, the frame's picture is copied into the history, and its camera kept
//! for the next frame's trace to find its hits in.
//!
//! The title (the evaluator's feed 39) traces on the screen first, then by
//! ray tracing for what the screen cannot confirm, and denoises both; this
//! is the first half, with a longer reach and no denoising. What the trace
//! misses keeps the sky's reflection.

use std::sync::atomic::AtomicBool;

use super::device::{self, HDR};

/// Whether the views trace the screen's reflections (`VG_REFLECTIONS=off`
/// starts with them off, to measure them).
pub static REFLECTIONS: AtomicBool = AtomicBool::new(true);

/// Bytes of the trace's values (`Params` of `reflect.wgsl`).
pub const PARAMS_BYTES: u64 = 64 * 3 + 16 * 2;

/// A view's reflection targets.
pub struct Reflections {
    history: wgpu::Texture,
    /// The reflections at half the view's size: the colour (times the
    /// exposure, as the picture holds it), how sure (0 none).
    pub result: wgpu::TextureView,
    params: wgpu::Buffer,
    bind: wgpu::BindGroup,
    half: [u32; 2],
    /// The previous frame's world-to-clip matrix (depth reversed), where
    /// the history holds that frame.
    previous: Option<[[f32; 4]; 4]>,
}

impl Reflections {
    /// The targets for a view of `size` pixels whose depth is `depth`.
    pub fn new(device: &wgpu::Device, pipeline: &wgpu::ComputePipeline, sampler: &wgpu::Sampler, size: [u32; 2], depth: &wgpu::TextureView) -> Reflections {
        use wgpu::TextureUsages as U;
        let texture = |label: &str, size: [u32; 2], usage: U| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR,
                usage,
                view_formats: &[],
            })
        };
        let half = [size[0].div_ceil(2), size[1].div_ceil(2)];
        let history = texture("reflection history", size, U::COPY_DST | U::TEXTURE_BINDING);
        let result = texture("reflections", half, U::STORAGE_BINDING | U::TEXTURE_BINDING).create_view(&wgpu::TextureViewDescriptor::default());
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("reflection values"),
            size: PARAMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let history_view = history.create_view(&wgpu::TextureViewDescriptor::default());
        use wgpu::BindingResource as R;
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("reflections"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: R::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 2, resource: R::TextureView(&history_view) },
                wgpu::BindGroupEntry { binding: 3, resource: R::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 4, resource: R::TextureView(&result) },
            ],
        });
        Reflections { history, result, params, bind, half, previous: None }
    }

    /// Traces the frame's reflections: `clip` its world-to-clip matrix
    /// (depth reversed), `unclip` its inverse, `eye` where it is seen
    /// from, `number` the frame's number.
    pub fn trace(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, (clip, unclip): (&[[f32; 4]; 4], &[[f32; 4]; 4]), eye: [f32; 3], number: u32) {
        queue.write_buffer(&self.params, 0, &params_bytes((clip, unclip), self.previous.as_ref(), eye, number));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("reflections"), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.dispatch_workgroups(self.half[0].div_ceil(8), self.half[1].div_ceil(8), 1);
    }

    /// Keeps the frame's picture `picture` (as the colour pass left it)
    /// and its camera `clip` for the next frame's trace.
    pub fn keep(&mut self, encoder: &mut wgpu::CommandEncoder, picture: &wgpu::Texture, clip: [[f32; 4]; 4]) {
        encoder.copy_texture_to_texture(picture.as_image_copy(), self.history.as_image_copy(), picture.size());
        self.previous = Some(clip);
    }

    /// Forgets the history (the next frame traces nothing).
    pub fn forget(&mut self) {
        self.previous = None;
    }
}

/// The trace's values: the inverse, this frame's and the previous frame's
/// matrices (columns first), the eye and whether the history holds a
/// frame, the frame's number.
fn params_bytes((clip, unclip): (&[[f32; 4]; 4], &[[f32; 4]; 4]), previous: Option<&[[f32; 4]; 4]>, eye: [f32; 3], number: u32) -> Vec<u8> {
    let columns = |m: &[[f32; 4]; 4]| (0..4).flat_map(move |c| (0..4).map(move |r| m[r][c])).collect::<Vec<f32>>();
    let mut floats = columns(unclip);
    floats.extend(columns(clip));
    floats.extend(columns(previous.unwrap_or(clip)));
    floats.extend([eye[0], eye[1], eye[2], if previous.is_some() { 1.0 } else { 0.0 }]);
    floats.extend([(number % 1024) as f32, 0.0, 0.0, 0.0]);
    floats.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// A one-texel target of no reflections, for the passes that bind the
/// frame without them.
pub fn none(device: &wgpu::Device) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("no reflections"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: device::HDR,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_fill_the_programs_struct_and_say_whether_there_is_a_history() {
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let without = params_bytes((&identity, &identity), None, [1.0, 2.0, 3.0], 7);
        assert_eq!(without.len() as u64, PARAMS_BYTES);
        let word = |bytes: &[u8], k: usize| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
        assert_eq!((word(&without, 48), word(&without, 51), word(&without, 52)), (1.0, 0.0, 7.0));
        let with = params_bytes((&identity, &identity), Some(&identity), [0.0; 3], 7);
        assert_eq!(word(&with, 51), 1.0);
    }

    #[test]
    fn the_program_is_valid_wgsl() {
        let source = super::super::sources::REFLECT_WGSL;
        let module = wgpu::naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), wgpu::naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }
}

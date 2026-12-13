//! The night's lit windows (`windows.wgsl`): per view, a target of two
//! layers the window pass fills after the depth pass and the colour pass
//! reads (`scene.wgsl`): layer 0 the title's deferred factor on an
//! interior window's room light, layer 1 a far window's glow. The
//! windows are the last of the frame's lights (`lamps.rs`, tagged
//! [`lamps::WINDOW`]); the pass draws a box (the factor) and a quad (the
//! glow) for each, both tested against the depth pass's surface.
//!
//! The title's passes are `DISTANT_WINDOW_EMISSIVES_DEFERRED` and
//! `DISTANT_WINDOW_EMISSIVES` (the evaluator's capture: feed
//! `interior-day-and-reflections`, A1.3); `windows.wgsl` says what is
//! read and what is ours.

use std::cell::Cell;
use std::ops::Range;
use std::sync::{Mutex, OnceLock};

use eframe::egui_wgpu::wgpu;

use super::device::HDR;
use super::program_cache::ProgramCache;
use super::stopwatch::Stopwatch;
use crate::gui::lamps;

/// Bytes of the pass's values (`Params` of `windows.wgsl`).
const PARAMS_BYTES: u64 = 64 * 2 + 16 * 2;
/// The target's layers: the deferred factor and the far glow.
const FACTOR: u32 = 0;
const GLOW: u32 = 1;
const LAYERS: u32 = 2;
/// Vertices of a window's box (twelve triangles) and of its quad.
const BOX_VERTICES: u32 = 36;
const QUAD_VERTICES: u32 = 6;
/// The stretches the stopwatch times: the window pass, and the colour
/// pass that reads its target.
const STRETCHES: &[&str] = &["windows", "colour pass"];

/// Whether the views draw the windows' light: `VG_WINDOWS=off` leaves
/// the target clear (no room boosted or darkened, no glow), to measure
/// the pass and to compare.
fn switched_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VG_WINDOWS").as_deref() != Ok("off"))
}

/// The window pass's programs.
pub struct Programs {
    layout: wgpu::BindGroupLayout,
    boxes: wgpu::RenderPipeline,
    glows: wgpu::RenderPipeline,
    /// A target of one texel with no window light, for the passes that
    /// bind the frame without it.
    pub none: wgpu::TextureView,
    /// The GPU's time for the window pass and the colour pass after it,
    /// where the device can tell it (its means go to standard error).
    watch: Mutex<Option<Stopwatch>>,
}

/// A colour target of the pass: `format` blended by `blend`, written by
/// a pipeline only where `written`.
fn target(blend: wgpu::BlendComponent, written: bool) -> Option<wgpu::ColorTargetState> {
    Some(wgpu::ColorTargetState {
        format: HDR,
        blend: Some(wgpu::BlendState { color: blend, alpha: blend }),
        write_mask: if written { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() },
    })
}

/// The factor layer keeps the largest of the boxes over a pixel (the
/// title multiplies a room's light once a box; overlapping boxes are
/// ours, as the growth with depth makes them); the glows add up.
const MOST: wgpu::BlendComponent = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Max };
const ADD: wgpu::BlendComponent = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };

fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 3] {
    let stages = wgpu::ShaderStages::VERTEX_FRAGMENT;
    [
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: stages,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(PARAMS_BYTES) },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: stages,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(super::device::LIGHT_BYTES) },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: true },
            count: None,
        },
    ]
}

impl Programs {
    /// The programs, made through `programs`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, programs: &ProgramCache) -> Programs {
        let module = programs.module(device, "windows", super::sources::WINDOWS_WGSL);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("windows"), entries: &layout_entries() });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("windows"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = |label: &str, (vertex, fragment): (&str, &str), targets: &[Option<wgpu::ColorTargetState>]| {
            programs.render(device, &wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some(vertex), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fragment), compilation_options: Default::default(), targets }),
                multiview_mask: None,
                cache: programs.cache(),
            })
        };
        let boxes = pipeline("window boxes", ("vs_box", "fs_box"), &[target(MOST, true), target(ADD, false)]);
        let glows = pipeline("window glows", ("vs_glow", "fs_glow"), &[target(MOST, false), target(ADD, true)]);
        let none = layered(device, "no window light", [1, 1], wgpu::TextureUsages::TEXTURE_BINDING).create_view(&array_view());
        Programs { layout, boxes, glows, none, watch: Mutex::new(Stopwatch::new(device, queue, "windows", STRETCHES)) }
    }

    /// Sets mark `index` of the stopwatch (0 before the window pass, 1
    /// after it, 2 after the colour pass).
    pub fn mark(&self, encoder: &mut wgpu::CommandEncoder, index: usize) {
        if let Ok(mut watch) = self.watch.lock()
            && let Some(watch) = watch.as_mut()
        {
            watch.mark(encoder, index);
        }
    }
}

fn array_view() -> wgpu::TextureViewDescriptor<'static> {
    wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() }
}

fn layered(device: &wgpu::Device, label: &str, size: [u32; 2], usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: LAYERS },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HDR,
        usage,
        view_formats: &[],
    })
}

/// What the pass needs of the frame's camera.
pub struct Camera {
    /// World to clip space, depth reversed (rows first, as `Frame::clip`).
    pub clip: [[f32; 4]; 4],
    /// Its inverse.
    pub unclip: [[f32; 4]; 4],
    pub eye: [f32; 3],
    /// The tangent of half the vertical angle of view.
    pub tan_half: f32,
}

/// A view's window light target and the pass's bindings.
pub struct Targets {
    /// Both layers, as the colour pass binds them.
    pub light: wgpu::TextureView,
    layers: [wgpu::TextureView; LAYERS as usize],
    params: wgpu::Buffer,
    bind: wgpu::BindGroup,
    size: [u32; 2],
    /// Whether the target holds no light (cleared, and no window drawn
    /// since), so a frame without windows need not clear it again.
    clear: Cell<bool>,
}

impl Targets {
    /// The target for a view of `size` pixels, whose depth pass writes
    /// `depth` and whose lights (the windows among them) are `lights`.
    pub fn new(device: &wgpu::Device, programs: &Programs, size: [u32; 2], depth: &wgpu::TextureView, lights: &wgpu::Buffer) -> Targets {
        let texture = layered(device, "window light", size, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
        let layer = |layer: u32| texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2), base_array_layer: layer, array_layer_count: Some(1), ..Default::default() });
        let params = device.create_buffer(&wgpu::BufferDescriptor { label: Some("window values"), size: PARAMS_BYTES, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("windows"),
            layout: &programs.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: lights.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(depth) },
            ],
        });
        Targets { light: texture.create_view(&array_view()), layers: [layer(FACTOR), layer(GLOW)], params, bind, size, clear: Cell::new(false) }
    }

    /// Fills the target with the light of the windows among the frame's
    /// lights at `windows` (cleared, the boxes, then the quads), or
    /// leaves it clear where there are none.
    pub fn draw(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, programs: &Programs, camera: &Camera, windows: Range<u32>) {
        let windows = if switched_on() { windows } else { 0..0 };
        if windows.is_empty() && self.clear.get() {
            return;
        }
        queue.write_buffer(&self.params, 0, &params_bytes(camera, self.size));
        let attachment = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("windows"),
            color_attachments: &[attachment(&self.layers[0]), attachment(&self.layers[1])],
            ..Default::default()
        });
        self.clear.set(windows.is_empty());
        if windows.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.bind, &[]);
        pass.set_pipeline(&programs.boxes);
        pass.draw(0..BOX_VERTICES, windows.clone());
        pass.set_pipeline(&programs.glows);
        pass.draw(0..QUAD_VERTICES, windows);
    }
}

/// Where the windows begin among `lights`: they come last, each tagged
/// [`lamps::WINDOW`].
pub fn first_window(lights: &[crate::gui::lamps::GpuLight]) -> usize {
    lights.iter().rposition(|light| light[15] != lamps::WINDOW).map_or(0, |last| last + 1)
}

/// The pass's values (`Params`): the matrices (columns first), the eye
/// and a pixel's size a metre away, the target's size.
fn params_bytes(camera: &Camera, size: [u32; 2]) -> Vec<u8> {
    let columns = |m: &[[f32; 4]; 4]| (0..4).flat_map(move |c| (0..4).map(move |r| m[r][c])).collect::<Vec<f32>>();
    let [width, height] = size.map(|v| v.max(1) as f32);
    let mut floats = columns(&camera.clip);
    floats.extend(columns(&camera.unclip));
    let [x, y, z] = camera.eye;
    floats.extend([x, y, z, 2.0 * camera.tan_half / height]);
    floats.extend([width, height, 1.0 / width, 1.0 / height]);
    floats.iter().flat_map(|f| f.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_are_found_after_the_lights() {
        let light = |tag: f32| {
            let mut l = [0.0; crate::gui::lamps::LIGHT_FLOATS];
            l[15] = tag;
            l
        };
        assert_eq!(first_window(&[light(1.0), light(8.5), light(lamps::WINDOW), light(lamps::WINDOW)]), 2);
        assert_eq!(first_window(&[light(1.0)]), 1);
        assert_eq!(first_window(&[light(lamps::WINDOW)]), 0);
        assert_eq!(first_window(&[]), 0);
    }

    #[test]
    fn the_values_fill_the_programs_struct() {
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let camera = Camera { clip: identity, unclip: identity, eye: [1.0, 2.0, 3.0], tan_half: 0.5 };
        let bytes = params_bytes(&camera, [200, 100]);
        assert_eq!(bytes.len() as u64, PARAMS_BYTES);
        let word = |k: usize| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap());
        assert_eq!((word(32), word(35), word(36), word(39)), (1.0, 0.01, 200.0, 0.01));
    }

    #[test]
    fn the_program_is_valid_wgsl() {
        let source = super::super::sources::WINDOWS_WGSL;
        let module = wgpu::naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), wgpu::naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }
}

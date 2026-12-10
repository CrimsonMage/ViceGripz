//! The hair's visibility buffer, as the title draws its grown strands
//! (`PS_HairStrandVBuffer`, then `hair_resolve`; the evaluator's feed 56,
//! section 1d): the strands are rasterised into a single-sample target
//! that keeps, per pixel, which strand is nearest and where along it,
//! never shading there; then one draw per hair part shades each pixel
//! its strands won, once, into the colour pass at the strand's depth
//! (`families/hair.wgsl`, `fs_hair_vis` and `fs_hair_resolve`;
//! `draw/hair.rs` records them). Shading costs a covered pixel, not a
//! strand's fragment times the overdraw.
//!
//! The title's texel is depth 24 | instance 13 | segment 23 | level of
//! detail 3 | software 1 bits, written by an atomic maximum, and its
//! resolve reads the segment's two points again. Here the strands'
//! points are in their model's vertex buffer, which a pixel program
//! cannot read, so the texel carries what the resolve needs of them (the
//! strand's direction, its number, how far along it, which hair part)
//! and the depth is the hardware's own test on a target of its own. The
//! title's software rasteriser for thin and far strands (`CS_VisHair`)
//! is not ported.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use eframe::egui_wgpu::wgpu;

use super::device::{self, DEPTH, HDR, SAMPLES};
use super::program_cache::ProgramCache;
use super::stopwatch::Stopwatch;

/// The visibility target's texel: two words (`hair.wgsl`, `strand_texel`).
pub const ID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Uint;

/// The bytes of the blur's immediates (`hair.wgsl`, `HairAverage`).
const AVERAGE_BYTES: u32 = 16;

/// The most still frames the hair's average weighs alike: the keep
/// noise's cycle (`hair.wgsl`, `strand_keep_threshold`), after which
/// each frame keeps a share of one in this many.
pub const MOST_AVERAGED: u32 = 64;

/// The stretches the hair's stopwatch times: the visibility pass, from it
/// to the blur (the colour pass with the resolve, and more), the blur.
const STRETCHES: &[&str] = &["visibility", "to the blur", "blur"];

/// The visibility pass's and the resolve's pipelines, the grown strands'
/// shadow pipeline, the hair blur's, the group the resolve and the blur
/// read the targets through, and the stopwatch over the passes (its
/// means on standard error, where the device writes timestamps).
pub struct Programs {
    pub layout: wgpu::BindGroupLayout,
    /// The blur's group: the resolve's and the scene's depth (`hair.wgsl`,
    /// `hair_scene_depth`), which the colour pass draws into, so the
    /// resolve's group cannot hold it.
    pub blur_group: wgpu::BindGroupLayout,
    pub vis: wgpu::RenderPipeline,
    pub resolve: wgpu::RenderPipeline,
    pub shadow: wgpu::RenderPipeline,
    pub blur: wgpu::RenderPipeline,
    watch: Mutex<Option<Stopwatch>>,
}

/// The layouts the pipelines are made with: the scene's (its frame and
/// material groups and the part's immediates), its depth passes' (a
/// material's cut group) and the frame's and material's groups.
pub struct Layouts<'a> {
    pub scene: &'a wgpu::PipelineLayout,
    pub cut: &'a wgpu::PipelineLayout,
    pub frame: &'a wgpu::BindGroupLayout,
    pub material: &'a wgpu::BindGroupLayout,
}

impl Programs {
    /// The pipelines, from the scene's program `module`.
    pub fn new((device, queue): (&wgpu::Device, &wgpu::Queue), programs: &ProgramCache, module: &wgpu::ShaderModule, layouts: &Layouts) -> Programs {
        let texture = |binding: u32, sample_type: wgpu::TextureSampleType, multisampled: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled },
            count: None,
        };
        let shared = [
            texture(0, wgpu::TextureSampleType::Uint, false),
            texture(1, wgpu::TextureSampleType::Depth, false),
            texture(2, wgpu::TextureSampleType::Float { filterable: false }, false),
            texture(3, wgpu::TextureSampleType::Float { filterable: false }, false),
        ];
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("hair visibility"), entries: &shared });
        let mut blur_entries = shared.to_vec();
        blur_entries.push(texture(4, wgpu::TextureSampleType::Depth, SAMPLES > 1));
        let blur_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("hair blur"), entries: &blur_entries });
        let resolve_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hair resolve"),
            bind_group_layouts: &[Some(layouts.frame), Some(layouts.material), Some(&layout)],
            immediate_size: device::PART_BYTES,
        });
        let blur_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hair blur"),
            bind_group_layouts: &[None, None, Some(&blur_group)],
            immediate_size: AVERAGE_BYTES,
        });
        Programs {
            blur: blur_pipeline(device, programs, module, &blur_layout),
            vis: vis_pipeline(device, programs, module, layouts.scene),
            resolve: resolve_pipeline(device, programs, module, &resolve_layout),
            shadow: shadow_pipeline(device, programs, module, layouts.cut),
            layout,
            blur_group,
            watch: Mutex::new(Stopwatch::new(device, queue, "hair", STRETCHES)),
        }
    }

    /// Sets mark `index` of the stopwatch (0 before the visibility pass,
    /// 1 after it, 2 before the blur, 3 after it).
    pub fn mark(&self, encoder: &mut wgpu::CommandEncoder, index: usize) {
        if let Ok(mut watch) = self.watch.lock()
            && let Some(watch) = watch.as_mut()
        {
            watch.mark(encoder, index);
        }
    }
}

/// The strands into the visibility target: the scene's vertices (the
/// depth pass's vertex program: placed, faced and widened to the pixel),
/// one sample, the nearest kept.
fn vis_pipeline(device: &wgpu::Device, programs: &ProgramCache, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout) -> wgpu::RenderPipeline {
    let buffers = [
        Some(wgpu::VertexBufferLayout { array_stride: device::VERTEX_BYTES, step_mode: wgpu::VertexStepMode::Vertex, attributes: &device::FULL_ATTRIBUTES }),
        Some(instance_buffer()),
    ];
    programs.render(device, &wgpu::RenderPipelineDescriptor {
        label: Some("hair visibility"),
        layout: Some(layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs_depth"), compilation_options: Default::default(), buffers: &buffers },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            // Reversed: nearer is greater.
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_hair_vis"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format: ID_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: programs.cache(),
    })
}

/// One triangle over the view per hair part, into the colour pass: its
/// pixels shaded once, at the strand's depth, tested sample by sample
/// against the scene's.
fn resolve_pipeline(device: &wgpu::Device, programs: &ProgramCache, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout) -> wgpu::RenderPipeline {
    // The instance's constants come through its usual buffer (slot 1);
    // there are no vertices.
    let buffers = [None, Some(instance_buffer())];
    programs.render(device, &wgpu::RenderPipelineDescriptor {
        label: Some("hair resolve"),
        layout: Some(layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs_hair_resolve"), compilation_options: Default::default(), buffers: &buffers },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_hair_resolve"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: programs.cache(),
    })
}

/// The hair blur (`fs_hair_blur`): one triangle over the view's resolved
/// picture, one sample, no depth; the picture, and the frames' average
/// kept for the next frame.
fn blur_pipeline(device: &wgpu::Device, programs: &ProgramCache, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout) -> wgpu::RenderPipeline {
    programs.render(device, &wgpu::RenderPipelineDescriptor {
        label: Some("hair blur"),
        layout: Some(layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs_hair_blur"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_hair_blur"),
            compilation_options: Default::default(),
            targets: &[
                Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL }),
                Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL }),
            ],
        }),
        multiview_mask: None,
        cache: programs.cache(),
    })
}

/// The grown strands into a shadow cascade: depth alone, no pixel program
/// (nothing is cut: every other strand casts whole, `hair.wgsl`,
/// `strand_casts`), so the depth test stays early; the scene's shadow
/// bias.
fn shadow_pipeline(device: &wgpu::Device, programs: &ProgramCache, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout) -> wgpu::RenderPipeline {
    let buffers = [
        Some(wgpu::VertexBufferLayout { array_stride: device::VERTEX_BYTES, step_mode: wgpu::VertexStepMode::Vertex, attributes: &device::FULL_ATTRIBUTES }),
        Some(instance_buffer()),
    ];
    programs.render(device, &wgpu::RenderPipelineDescriptor {
        label: Some("hair shadow"),
        layout: Some(layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs_shadow"), compilation_options: Default::default(), buffers: &buffers },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: device::SHADOW_BIAS,
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: None,
        multiview_mask: None,
        cache: programs.cache(),
    })
}

fn instance_buffer() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout { array_stride: device::INSTANCE_BYTES, step_mode: wgpu::VertexStepMode::Instance, attributes: &device::INSTANCE_ATTRIBUTES }
}

/// A view's visibility target, its depth, the copy of the resolved
/// picture the blur reads, the frames' average (the blur's second output,
/// copied into the history it reads next frame), and the group the
/// resolve and the blur read them through, the view's size; and the
/// frames counted (the keep noise's frame number), the still frames
/// averaged and what the view and its strands were last frame.
pub struct Targets {
    pub ids: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    pub blur_source: wgpu::Texture,
    pub history: wgpu::Texture,
    pub average: wgpu::Texture,
    pub average_view: wgpu::TextureView,
    pub bind: wgpu::BindGroup,
    /// The blur's group ([`Programs::blur_group`]).
    pub blur_bind: wgpu::BindGroup,
    frames: AtomicU32,
    averaged: AtomicU32,
    last_view: AtomicU64,
}

impl Targets {
    /// The targets of a view of `size` pixels, `scene_depth` the view's
    /// own depth (multisampled).
    pub fn new(device: &wgpu::Device, programs: &Programs, size: [u32; 2], scene_depth: &wgpu::TextureView) -> Targets {
        let texture = |label: &str, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size[0].max(1), height: size[1].max(1), depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
        };
        let target = |label: &str, format| texture(label, format, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&wgpu::TextureViewDescriptor::default());
        let (ids, depth) = (target("hair visibility", ID_FORMAT), target("hair visibility depth", DEPTH));
        let blur_source = texture("hair blur source", HDR, wgpu::TextureUsages::COPY_DST);
        let source = blur_source.create_view(&wgpu::TextureViewDescriptor::default());
        let history = texture("hair history", HDR, wgpu::TextureUsages::COPY_DST);
        let history_view = history.create_view(&wgpu::TextureViewDescriptor::default());
        let average = texture("hair average", HDR, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let average_view = average.create_view(&wgpu::TextureViewDescriptor::default());
        let entries = [
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&ids) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&depth) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&source) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&history_view) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(scene_depth) },
        ];
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("hair visibility"), layout: &programs.layout, entries: &entries[..4] });
        let blur_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("hair blur"), layout: &programs.blur_group, entries: &entries });
        Targets { ids, depth, blur_source, history, average, average_view, bind, blur_bind, frames: AtomicU32::new(0), averaged: AtomicU32::new(0), last_view: AtomicU64::new(0) }
    }

    /// The next frame's number, for the keep noise.
    pub fn next_frame(&self) -> u32 {
        self.frames.fetch_add(1, Ordering::Relaxed)
    }

    /// This frame's share of the hair's average ([`average_weight`]),
    /// `view` a hash of what the frame shows (the camera and its
    /// strands): a frame unlike the last starts the average again.
    pub fn average_weight(&self, view: u64) -> f32 {
        let still = self.last_view.swap(view, Ordering::Relaxed) == view;
        let averaged = if still { self.averaged.load(Ordering::Relaxed).saturating_add(1) } else { 0 };
        self.averaged.store(averaged, Ordering::Relaxed);
        average_weight(averaged)
    }
}

/// The share of a frame in the average after `averaged` still frames
/// before it: one over the frames averaged, at least one in
/// [`MOST_AVERAGED`] (1 starts it again).
pub fn average_weight(averaged: u32) -> f32 {
    1.0 / (averaged.min(MOST_AVERAGED - 1) + 1) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_frames_are_averaged_alike_up_to_the_noises_cycle() {
        assert_eq!(average_weight(0), 1.0);
        assert_eq!(average_weight(3), 0.25);
        assert_eq!(average_weight(MOST_AVERAGED - 1), 1.0 / MOST_AVERAGED as f32);
        assert_eq!(average_weight(10_000), 1.0 / MOST_AVERAGED as f32);
    }
}

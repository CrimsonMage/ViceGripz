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

use eframe::egui_wgpu::wgpu;

use super::device::{self, DEPTH, HDR, SAMPLES};
use super::program_cache::ProgramCache;

/// The visibility target's texel: two words (`hair.wgsl`, `strand_texel`).
pub const ID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Uint;

/// The visibility pass's and the resolve's pipelines, the grown strands'
/// shadow pipeline, the hair blur's, and the group the resolve and the
/// blur read the targets through.
pub struct Programs {
    pub layout: wgpu::BindGroupLayout,
    pub vis: wgpu::RenderPipeline,
    pub resolve: wgpu::RenderPipeline,
    pub shadow: wgpu::RenderPipeline,
    pub blur: wgpu::RenderPipeline,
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
    pub fn new(device: &wgpu::Device, programs: &ProgramCache, module: &wgpu::ShaderModule, layouts: &Layouts) -> Programs {
        let texture = |binding: u32, sample_type: wgpu::TextureSampleType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hair visibility"),
            entries: &[texture(0, wgpu::TextureSampleType::Uint), texture(1, wgpu::TextureSampleType::Depth), texture(2, wgpu::TextureSampleType::Float { filterable: false })],
        });
        let resolve_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hair resolve"),
            bind_group_layouts: &[Some(layouts.frame), Some(layouts.material), Some(&layout)],
            immediate_size: device::PART_BYTES,
        });
        let blur_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hair blur"),
            bind_group_layouts: &[None, None, Some(&layout)],
            immediate_size: 0,
        });
        Programs {
            blur: blur_pipeline(device, programs, module, &blur_layout),
            vis: vis_pipeline(device, programs, module, layouts.scene),
            resolve: resolve_pipeline(device, programs, module, &resolve_layout),
            shadow: shadow_pipeline(device, programs, module, layouts.cut),
            layout,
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
/// picture, one sample, no depth; pixels away from the hair discarded.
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
            targets: &[Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL })],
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
/// picture the blur reads, and the group the resolve and the blur read
/// them through, the view's size.
pub struct Targets {
    pub ids: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    pub blur_source: wgpu::Texture,
    pub bind: wgpu::BindGroup,
}

impl Targets {
    /// The targets of a view of `size` pixels.
    pub fn new(device: &wgpu::Device, programs: &Programs, size: [u32; 2]) -> Targets {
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
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hair visibility"),
            layout: &programs.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&ids) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&depth) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&source) },
            ],
        });
        Targets { ids, depth, blur_source, bind }
    }
}

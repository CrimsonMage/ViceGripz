//! What every 3D view shares on the device: the programs (pipelines),
//! the layouts of what they bind, the samplers and the stand-in texture.
//! Made once when the window opens and kept in egui-wgpu's callback
//! resources.

use eframe::egui_wgpu::wgpu;
use wgpu::util::DeviceExt as _;

/// The colour target the views draw into: half floats, so light above 1
/// is kept until the picture is put on the window.
pub const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The depth buffer: 32-bit floats, reversed (1 near, 0 far).
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Samples a pixel of a view takes.
pub const SAMPLES: u32 = 4;
/// Bytes of a drawn part's immediate data (`PartUniforms` in the shader).
pub const PART_BYTES: u32 = 32;
/// Bytes of a frame's uniforms (`FrameUniforms`).
pub const FRAME_BYTES: u64 = 112;
/// Floats a vertex of a full model and of a model of points take.
const VERTEX_BYTES: u64 = 12 * 4;
const POINT_BYTES: u64 = 3 * 4;
/// Bytes an instance takes: three rows of four, then its colour.
pub const INSTANCE_BYTES: u64 = 16 * 4;

/// Textures a part binds: colour, second layer, grime, normal,
/// specular, emissive.
pub const MATERIAL_TEXTURES: u32 = 6;

/// How a run of parts is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// Solid, written to the depth buffer.
    Opaque,
    /// Blended over what is there, not written to the depth buffer.
    Blended,
    /// One colour per placement, lit by the face.
    Flat,
    /// The triangles' edges.
    Wire,
}

/// The pipelines of one vertex layout.
pub struct Pipelines {
    pub opaque: wgpu::RenderPipeline,
    pub blended: wgpu::RenderPipeline,
    pub flat: wgpu::RenderPipeline,
    pub wire: wgpu::RenderPipeline,
}

impl Pipelines {
    pub fn get(&self, pass: Pass) -> &wgpu::RenderPipeline {
        match pass {
            Pass::Opaque => &self.opaque,
            Pass::Blended => &self.blended,
            Pass::Flat => &self.flat,
            Pass::Wire => &self.wire,
        }
    }
}

pub struct Shared {
    pub frame_layout: wgpu::BindGroupLayout,
    pub material_layout: wgpu::BindGroupLayout,
    pub composite_layout: wgpu::BindGroupLayout,
    mip_layout: wgpu::BindGroupLayout,
    pub sampler: wgpu::Sampler,
    mip_sampler: wgpu::Sampler,
    /// A white texel, bound where a part has no texture.
    pub blank: wgpu::TextureView,
    /// Models with every attribute, and models of points alone.
    pub full: Pipelines,
    pub points: Pipelines,
    pub composite: wgpu::RenderPipeline,
    mips: wgpu::RenderPipeline,
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

/// A program of one triangle over its target (`vs_main` of `module`).
fn fullscreen(device: &wgpu::Device, label: &str, module: &wgpu::ShaderModule, layout: &wgpu::BindGroupLayout, target: wgpu::ColorTargetState) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(target)],
        }),
        multiview_mask: None,
        cache: None,
    })
}

const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4];
const FULL_ATTRIBUTES: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2, 4 => Float32x2];
const POINT_ATTRIBUTES: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];

/// Colour and alpha blended over what is there, the alpha kept as the
/// coverage the picture is put on the window by.
const OVER: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

struct SceneProgram<'a> {
    device: &'a wgpu::Device,
    module: &'a wgpu::ShaderModule,
    layout: &'a wgpu::PipelineLayout,
    lines: bool,
}

impl SceneProgram<'_> {
    fn pipeline(&self, points: bool, pass: Pass) -> wgpu::RenderPipeline {
        let (stride, attributes, vertex_entry): (u64, &[wgpu::VertexAttribute], &str) =
            if points { (POINT_BYTES, &POINT_ATTRIBUTES, "vs_points") } else { (VERTEX_BYTES, &FULL_ATTRIBUTES, "vs_main") };
        let fragment_entry = match pass {
            Pass::Opaque | Pass::Blended => "fs_main",
            Pass::Flat => "fs_flat",
            Pass::Wire => "fs_wire",
        };
        let buffers = [
            Some(wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Vertex, attributes }),
            Some(wgpu::VertexBufferLayout { array_stride: INSTANCE_BYTES, step_mode: wgpu::VertexStepMode::Instance, attributes: &INSTANCE_ATTRIBUTES }),
        ];
        let blended = pass == Pass::Blended;
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene"),
            layout: Some(self.layout),
            vertex: wgpu::VertexState {
                module: self.module,
                entry_point: Some(vertex_entry),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            primitive: wgpu::PrimitiveState {
                polygon_mode: if pass == Pass::Wire && self.lines { wgpu::PolygonMode::Line } else { wgpu::PolygonMode::Fill },
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(!blended),
                // Reversed: nearer is greater.
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: self.module,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR,
                    blend: blended.then_some(OVER),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    fn all(&self, points: bool) -> Pipelines {
        Pipelines {
            opaque: self.pipeline(points, Pass::Opaque),
            blended: self.pipeline(points, Pass::Blended),
            flat: self.pipeline(points, Pass::Flat),
            wire: self.pipeline(points, Pass::Wire),
        }
    }
}

/// The source of the scene's program.
pub const SCENE_WGSL: &str = include_str!("scene.wgsl");
pub const COMPOSITE_WGSL: &str = include_str!("composite.wgsl");
pub const MIPS_WGSL: &str = include_str!("mips.wgsl");

/// The device features the views ask for when the window opens: immediate
/// data for each part's few values, lines for the wireframe.
pub fn wanted_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    adapter.features() & (wgpu::Features::IMMEDIATES | wgpu::Features::POLYGON_MODE_LINE)
}

impl Shared {
    /// `target` is the format of the window egui paints into.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, target: wgpu::TextureFormat) -> Shared {
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(FRAME_BYTES),
                    },
                    count: None,
                },
                sampler_entry(1),
            ],
        });
        let entries: Vec<_> = (0..MATERIAL_TEXTURES).map(texture_entry).collect();
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("material"), entries: &entries });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite"),
            entries: &[texture_entry(0)],
        });
        let mip_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mips"),
            entries: &[texture_entry(0), sampler_entry(1)],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let mip_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("mips"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let blank = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("blank"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[255, 255, 255, 255],
            )
            .create_view(&wgpu::TextureViewDescriptor::default());
        let scene = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene"),
            source: wgpu::ShaderSource::Wgsl(SCENE_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(&frame_layout), Some(&material_layout)],
            immediate_size: PART_BYTES,
        });
        let program = SceneProgram {
            device,
            module: &scene,
            layout: &layout,
            lines: device.features().contains(wgpu::Features::POLYGON_MODE_LINE),
        };
        let composite_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("composite"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITE_WGSL.into()),
        });
        let composite = fullscreen(device, "composite", &composite_module, &composite_layout, wgpu::ColorTargetState {
            format: target,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        });
        let mips_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mips"),
            source: wgpu::ShaderSource::Wgsl(MIPS_WGSL.into()),
        });
        let mips = fullscreen(device, "mips", &mips_module, &mip_layout, wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        Shared {
            full: program.all(false),
            points: program.all(true),
            frame_layout,
            material_layout,
            composite_layout,
            mip_layout,
            sampler,
            mip_sampler,
            blank,
            composite,
            mips,
        }
    }

    /// Fills the mips of `texture` below the first, each from the one
    /// above it.
    pub fn make_mips(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture) {
        for level in 1..texture.mip_level_count() {
            let view = |level: u32| {
                texture.create_view(&wgpu::TextureViewDescriptor { base_mip_level: level, mip_level_count: Some(1), ..Default::default() })
            };
            let (above, target) = (view(level - 1), view(level));
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mip"),
                layout: &self.mip_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&above) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.mip_sampler) },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mip"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.mips);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// Puts the shared resources where the views' callbacks find them, and
/// says on the error stream which adapter draws.
pub fn install(state: &eframe::egui_wgpu::RenderState) {
    let info = state.adapter.get_info();
    eprintln!("wgpu: {} ({:?}, {:?}), window format {:?}", info.name, info.backend, info.device_type, state.target_format);
    let shared = Shared::new(&state.device, &state.queue, state.target_format);
    state.renderer.write().callback_resources.insert(shared);
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::naga;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::IMMEDIATES)
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }

    #[test]
    fn the_programs_are_valid_wgsl() {
        for source in [SCENE_WGSL, COMPOSITE_WGSL, MIPS_WGSL] {
            validate(source);
        }
    }
}

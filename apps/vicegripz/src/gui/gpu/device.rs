//! What every 3D view shares on the device: the programs (pipelines),
//! the layouts of what they bind, the samplers, the stand-in textures and
//! the sky's light (made once by `ibl.wgsl`). Made when the window opens
//! and kept in egui-wgpu's callback resources.

use eframe::egui_wgpu::wgpu;
use wgpu::util::DeviceExt as _;

use super::program_cache::ProgramCache;

/// The colour target the views draw into: half floats, so light above 1
/// is kept until the picture is tone-mapped onto the window.
pub const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The depth buffer: 32-bit floats, reversed (1 near, 0 far).
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Samples a pixel of a view takes.
pub const SAMPLES: u32 = 4;
/// Bytes of a drawn part's immediate data (`PartUniforms` in the shader).
pub const PART_BYTES: u32 = 64;
/// Bytes of a frame's uniforms (`FrameUniforms`): 4 matrices, 10
/// vectors, the wind table's block and the sea's (`wind.wgsl`).
pub const FRAME_BYTES: u64 = 64 * 4 + 16 * 11 + 4 * (crate::wind_table::WIND_FLOATS + crate::ocean::SEA_FLOATS) as u64;
/// Bytes of a light (`PointLight` in the shader), and the lights a view
/// holds at most (the lights, the nearest first, then the windows:
/// `lamps.rs`'s `GLOWS` and `WINDOWS`).
pub const LIGHT_BYTES: u64 = 4 * crate::gui::lamps::LIGHT_FLOATS as u64;
pub const MAX_LIGHTS: u64 = 131_072 + 65_536;
/// Vectors of four floats the rooms' light takes at most (`rooms` of the
/// shader: two per room, four per opening).
pub const ROOM_VECTORS: u64 = 1 << 16;
/// Bytes of the ambient occlusion's uniforms.
pub const SSAO_BYTES: u64 = 64 * 2 + 16;
/// The side of a shadow cascade, and the cascades.
pub const SHADOW_SIZE: u32 = 2048;
pub const CASCADES: u32 = 3;
/// Bytes a vertex of a full model and of a model of points take.
/// A shadow caster is pushed away from the sun by its slope.
/// The materials' samplers' anisotropy (the most the devices offer).
const ANISOTROPY: u16 = 16;
pub(super) const SHADOW_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: -2, slope_scale: -2.0, clamp: 0.0 };
pub(super) const VERTEX_BYTES: u64 = super::VERTEX as u64 * 4;
const POINT_BYTES: u64 = 3 * 4;
/// Bytes an instance takes (`gpu::INSTANCE` floats).
pub const INSTANCE_BYTES: u64 = super::INSTANCE as u64 * 4;
/// The maps a material names (`MaterialRecord`'s `maps`): colour, second
/// layer, grime, normal, specular, emissive, packed, detail, tint palette,
/// then a four-layer material's colours, normal maps, surface maps and
/// mask, the overlay and the wide normal map (`look::Uber`); the colours,
/// the grime, the emissive, the palette and the overlay read through sRGB
/// views.
pub const SRGB_SLOTS: [bool; vg_content::look::TEXTURE_SLOTS] = [
    true, true, true, false, false, true, false, false, true, // the nine of every material
    true, true, true, true, false, false, false, false, false, false, false, false, false, true, false, // four layers, the overlay, the wide normal
];
/// Bytes of a four-layer material's values (`UberValues` in the shader).
pub const UBER_BYTES: u64 = 16 * vg_content::look::MATERIAL_ROWS as u64;
/// Textures the frame's table holds at most (`material_textures`, the
/// size `scene.wgsl` declares; a device with less room gets a smaller
/// table, `table_room`).
pub const TABLE_TEXTURES: u32 = 4096;
/// Cube maps the table holds (`material_cubes`).
pub const TABLE_CUBES: u32 = 256;
/// Textures the views sample in one stage besides the table: the frame's
/// and the detail atlas, with room.
pub const STAGE_TEXTURES: u32 = 48;

/// Textures the table can hold on a device of `limits`: what its binding
/// arrays and its stage's sampled textures leave beside the frame's own
/// and the cube maps, at most [`TABLE_TEXTURES`].
pub fn table_room(limits: &wgpu::Limits) -> u32 {
    let arrays = limits.max_binding_array_elements_per_shader_stage.saturating_sub(TABLE_CUBES);
    let sampled = limits.max_sampled_textures_per_shader_stage.saturating_sub(STAGE_TEXTURES + TABLE_CUBES);
    TABLE_TEXTURES.min(arrays).min(sampled)
}

/// The limits to ask for the table (`table_room`) on an adapter of
/// `adapter`'s, over `base`.
pub fn with_table_limits(base: wgpu::Limits, adapter: &wgpu::Limits) -> wgpu::Limits {
    let wanted = TABLE_TEXTURES + TABLE_CUBES;
    wgpu::Limits {
        max_binding_array_elements_per_shader_stage: wanted.min(adapter.max_binding_array_elements_per_shader_stage),
        max_sampled_textures_per_shader_stage: (wanted + STAGE_TEXTURES).min(adapter.max_sampled_textures_per_shader_stage).max(base.max_sampled_textures_per_shader_stage),
        ..base
    }
}

/// Cuts the scene program's texture table (`material_textures`) to the
/// `room` the device gives it: the declared size stands for the backends
/// that cannot write an unsized array, and a pipeline's array may not be
/// larger than its layout's.
pub fn fit_table(module: &mut wgpu::naga::Module, room: u32) {
    use wgpu::naga::{ArraySize, ImageDimension, TypeInner};
    let handles: Vec<_> = module.global_variables.iter().map(|(h, _)| h).collect();
    for handle in handles {
        let ty = module.global_variables[handle].ty;
        let TypeInner::BindingArray { base, size: ArraySize::Constant(n) } = module.types[ty].inner else { continue };
        let flat = matches!(module.types[base].inner, TypeInner::Image { dim: ImageDimension::D2, arrayed: false, .. });
        let Some(size) = std::num::NonZeroU32::new(room).filter(|&r| flat && r < n) else { continue };
        let shorter = wgpu::naga::Type { name: module.types[ty].name.clone(), inner: TypeInner::BindingArray { base, size: ArraySize::Constant(size) } };
        let span = module.types.get_span(ty);
        module.global_variables[handle].ty = module.types.insert(shorter, span);
    }
}

/// The sky's cubes and the environment table.
const IRRADIANCE_SIZE: u32 = 32;
const PREFILTER_SIZE: u32 = 128;
const PREFILTER_MIPS: u32 = 6;
const TABLE_SIZE: u32 = 64;

/// How a run of parts is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// Depth only, first, holes cut: what the colour pass and the
    /// ambient occlusion compare against.
    Depth,
    /// Solid, against the depth pass's depth.
    Opaque,
    /// Blended over what is there, not written to the depth buffer.
    Blended,
    /// One colour per placement, lit by the face (writes its depth).
    Flat,
    /// The triangles' edges.
    Wire,
    /// Into a shadow cascade.
    Shadow,
    /// Hair cards' solid pass: alpha to coverage, writing its depth.
    Hair,
    /// Glass and liquids: the background kept by what comes through, per
    /// channel, by a second blend source (where the device blends by two;
    /// else as `Blended`).
    Transmit,
}

/// The pipelines of one vertex layout (those a layout lacks are `None`).
pub struct Pipelines {
    depth: Option<wgpu::RenderPipeline>,
    opaque: Option<wgpu::RenderPipeline>,
    blended: Option<wgpu::RenderPipeline>,
    flat: wgpu::RenderPipeline,
    wire: wgpu::RenderPipeline,
    shadow: Option<wgpu::RenderPipeline>,
    hair: Option<wgpu::RenderPipeline>,
    transmit: Option<wgpu::RenderPipeline>,
}

impl Pipelines {
    pub fn get(&self, pass: Pass) -> &wgpu::RenderPipeline {
        let found = match pass {
            Pass::Depth => self.depth.as_ref(),
            Pass::Opaque => self.opaque.as_ref(),
            Pass::Blended => self.blended.as_ref(),
            Pass::Shadow => self.shadow.as_ref(),
            Pass::Hair => self.hair.as_ref(),
            Pass::Transmit => self.transmit.as_ref().or(self.blended.as_ref()),
            Pass::Flat => None,
            Pass::Wire => Some(&self.wire),
        };
        found.unwrap_or(&self.flat)
    }
}

/// The sky's light: its irradiance, its prefiltered reflections, the
/// environment table.
pub struct Sky {
    pub irradiance: wgpu::TextureView,
    pub prefiltered: wgpu::TextureView,
    pub table: wgpu::TextureView,
}

pub struct Shared {
    pub frame_layout: wgpu::BindGroupLayout,
    /// The frame's texture table (group 1) and the materials' records
    /// (group 3, at a dynamic offset): `materials.rs`.
    pub table_layout: wgpu::BindGroupLayout,
    pub record_layout: wgpu::BindGroupLayout,
    /// Textures the table holds on this device (`table_room`), whether it
    /// may leave the places past those used unbound, and the records'
    /// stride (a record rounded up to the device's offset alignment).
    pub table_room: u32,
    pub partial_table: bool,
    pub record_stride: u64,
    pub composite_layout: wgpu::BindGroupLayout,
    mip_layout: wgpu::BindGroupLayout,
    pub repeat: wgpu::Sampler,
    pub clamp: wgpu::Sampler,
    pub compare: wgpu::Sampler,
    mip_sampler: wgpu::Sampler,
    /// A white texel, bound where a part has no texture (in either view).
    pub blank: wgpu::TextureView,
    /// A grey texel as an array of one layer, the detail atlas's stand-in.
    pub blank_array: wgpu::TextureView,
    /// A one-texel grey cube: what a material without cube maps binds.
    pub blank_cube: wgpu::TextureView,
    /// A depth array of one texel at the far plane (for passes that draw
    /// into the shadow map), and a white occlusion.
    pub no_shadow: wgpu::TextureView,
    pub no_occlusion: wgpu::TextureView,
    /// Models with every attribute, and models of points alone.
    pub full: Pipelines,
    pub points: Pipelines,
    pub composite: wgpu::RenderPipeline,
    mips: wgpu::RenderPipeline,
    pub occlusion: wgpu::ComputePipeline,
    pub blur: wgpu::ComputePipeline,
    /// The screen-space reflections' trace (`reflect.rs`), and the
    /// target of none bound where a frame has none.
    pub reflect: wgpu::ComputePipeline,
    pub no_reflections: wgpu::TextureView,
    /// The lights' glows (`vs_glow`, `fs_glow`).
    pub glow: wgpu::RenderPipeline,
    /// The night's lit windows (`windows.rs`).
    pub windows: super::windows::Programs,
    /// The timecycle's sky, atmosphere, exposure and tone curve.
    pub atmosphere: super::atmosphere::Programs,
    pub sky: Sky,
    /// The GPU's time for the passes, where the device can tell it.
    pub timer: Option<super::timer::Timer>,
    /// The hair lighting's tables (`hair_tables.rs`).
    pub hair: super::hair_tables::HairTables,
    /// The grown strands' visibility pass and resolve (`hair_vis.rs`).
    pub hair_vis: super::hair_vis::Programs,
    /// The ray-traced shadows' program, where the device traces rays
    /// (`raytrace.rs`).
    pub raytrace: Option<super::raytrace::Programs>,
    /// How the programs are made (`program_cache`), for those made later.
    pub programs: ProgramCache,
}

/// The texture table's layout (`material_textures`, the detail atlas,
/// `material_cubes`) for a table of `room` textures. The vertex stage
/// reads the tint palette through it (`Varyings::palette_first`).
fn table_layout(device: &wgpu::Device, room: u32) -> wgpu::BindGroupLayout {
    let float = wgpu::TextureSampleType::Float { filterable: true };
    let mut textures = texture_entry(0, wgpu::TextureViewDimension::D2, float);
    textures.visibility = wgpu::ShaderStages::VERTEX_FRAGMENT;
    textures.count = std::num::NonZeroU32::new(room.max(1));
    let mut cubes = texture_entry(2, wgpu::TextureViewDimension::Cube, float);
    cubes.count = std::num::NonZeroU32::new(TABLE_CUBES);
    let entries = [textures, texture_entry(1, wgpu::TextureViewDimension::D2Array, float), cubes];
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("texture table"), entries: &entries })
}

/// A material's record (`materials.rs`), at a dynamic offset. The vertex
/// stage reads it too: the plants' wind, a cable's radius and the maps'
/// places (`families/flora.wgsl`).
fn record_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entry = wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: wgpu::BufferSize::new(super::materials::RECORD_BYTES) },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("material record"), entries: &[entry] })
}

fn texture_entry(binding: u32, dimension: wgpu::TextureViewDimension, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: dimension, multisampled: false },
        count: None,
    }
}

pub(super) fn plain_texture(binding: u32) -> wgpu::BindGroupLayoutEntry {
    texture_entry(binding, wgpu::TextureViewDimension::D2, wgpu::TextureSampleType::Float { filterable: true })
}

fn sampler_entry(binding: u32, kind: wgpu::SamplerBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(kind), count: None }
}

/// A program of one triangle over its target (`vs_main` of `module`).
pub(super) fn fullscreen(device: &wgpu::Device, programs: &ProgramCache, label: &str, module: &wgpu::ShaderModule, layout: &wgpu::BindGroupLayout, target: wgpu::ColorTargetState) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
    programs.render(device, &wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState { module, entry_point: Some("fs_main"), compilation_options: Default::default(), targets: &[Some(target)] }),
        multiview_mask: None,
        cache: programs.cache(),
    })
}

pub(super) const INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 15 => Float32x4];
pub(super) const FULL_ATTRIBUTES: [wgpu::VertexAttribute; 11] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2, 4 => Float32x2, 9 => Float32x4, 10 => Unorm8x4, 11 => Unorm8x4, 12 => Float16x2, 13 => Float16x2, 14 => Unorm8x4];
const POINT_ATTRIBUTES: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];

/// Glass and liquids (`families/transmit.wgsl`): what is there kept by
/// the second source per channel (what comes through), the first added
/// (the light the surface sends); the alpha over, as `OVER`'s.
const TRANSMIT: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::Src1, operation: wgpu::BlendOperation::Add },
    alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
};

/// Colour and alpha blended over what is there, the alpha kept as the
/// coverage the picture is put on the window by.
const OVER: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
    alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
};

struct SceneProgram<'a> {
    device: &'a wgpu::Device,
    programs: &'a ProgramCache,
    module: &'a wgpu::ShaderModule,
    /// The program with the second blend source (`TRANSMIT_WGSL`), where
    /// the device blends by two sources.
    transmit: Option<&'a wgpu::ShaderModule>,
    layout: &'a wgpu::PipelineLayout,
    lines: bool,
}

impl SceneProgram<'_> {
    fn pipeline(&self, points: bool, pass: Pass) -> wgpu::RenderPipeline {
        let (stride, attributes, mut vertex_entry): (u64, &[wgpu::VertexAttribute], &str) =
            if points { (POINT_BYTES, &POINT_ATTRIBUTES, "vs_points") } else { (VERTEX_BYTES, &FULL_ATTRIBUTES, "vs_main") };
        match pass {
            Pass::Shadow => vertex_entry = "vs_shadow",
            // The depth pass's material group has no palette (`vs_depth`).
            Pass::Depth if !points => vertex_entry = "vs_depth",
            _ => {}
        }
        let fragment_entry = match pass {
            Pass::Depth => "fs_depth",
            Pass::Shadow => "fs_shadow",
            Pass::Opaque | Pass::Blended | Pass::Hair => "fs_main",
            Pass::Transmit => "fs_transmit",
            Pass::Flat => "fs_flat",
            Pass::Wire => "fs_wire",
        };
        let buffers = [
            Some(wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Vertex, attributes }),
            Some(wgpu::VertexBufferLayout { array_stride: INSTANCE_BYTES, step_mode: wgpu::VertexStepMode::Instance, attributes: &INSTANCE_ATTRIBUTES }),
        ];
        let colour = !matches!(pass, Pass::Depth | Pass::Shadow);
        let blend = match pass {
            Pass::Blended => Some(OVER),
            Pass::Transmit => Some(TRANSMIT),
            _ => None,
        };
        let targets = [Some(wgpu::ColorTargetState { format: HDR, blend, write_mask: wgpu::ColorWrites::ALL })];
        let module = if pass == Pass::Transmit { self.transmit.unwrap_or(self.module) } else { self.module };
        let shadow = pass == Pass::Shadow;
        self.programs.render(self.device, &wgpu::RenderPipelineDescriptor {
            label: Some("scene"),
            layout: Some(self.layout),
            vertex: wgpu::VertexState { module, entry_point: Some(vertex_entry), compilation_options: Default::default(), buffers: &buffers },
            primitive: wgpu::PrimitiveState {
                polygon_mode: if pass == Pass::Wire && self.lines { wgpu::PolygonMode::Line } else { wgpu::PolygonMode::Fill },
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                // The colour passes test against the depth pass's depth.
                depth_write_enabled: Some(matches!(pass, Pass::Depth | Pass::Flat | Pass::Wire | Pass::Shadow | Pass::Hair)),
                // Reversed: nearer is greater.
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: wgpu::StencilState::default(),
                // A shadow caster is pushed away from the sun by its slope.
                bias: match pass {
                    Pass::Shadow => SHADOW_BIAS,
                    _ => wgpu::DepthBiasState::default(),
                },
            }),
            multisample: wgpu::MultisampleState { count: if shadow { 1 } else { SAMPLES }, alpha_to_coverage_enabled: pass == Pass::Hair, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: if colour { &targets } else { &[] },
            }),
            multiview_mask: None,
            cache: self.programs.cache(),
        })
    }

    /// Every pass's pipeline, each made on a thread of its own: they are
    /// independent, and a driver compiling them cold does so in parallel.
    fn all(&self, points: bool) -> Pipelines {
        std::thread::scope(|scope| {
            let spawn = |pass: Pass| scope.spawn(move || self.pipeline(points, pass));
            let full = |pass: Pass| (!points).then(|| spawn(pass));
            let (depth, opaque, blended, shadow, hair) = (full(Pass::Depth), full(Pass::Opaque), full(Pass::Blended), full(Pass::Shadow), full(Pass::Hair));
            let transmit = self.transmit.and_then(|_| full(Pass::Transmit));
            let (flat, wire) = (spawn(Pass::Flat), spawn(Pass::Wire));
            Pipelines {
                depth: depth.map(joined),
                opaque: opaque.map(joined),
                blended: blended.map(joined),
                flat: joined(flat),
                wire: joined(wire),
                shadow: shadow.map(joined),
                hair: hair.map(joined),
                transmit: transmit.map(joined),
            }
        })
    }
}

/// What a scoped thread made (its panic carried on).
fn joined<T>(thread: std::thread::ScopedJoinHandle<'_, T>) -> T {
    thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The scene's pipelines for both vertex layouts, and the timecycle's
/// programs on a thread beside them (independent of each other).
fn scene_and_atmosphere(program: &SceneProgram<'_>, target: wgpu::TextureFormat) -> (Pipelines, Pipelines, super::atmosphere::Programs) {
    std::thread::scope(|scope| {
        let atmosphere = scope.spawn(|| super::atmosphere::Programs::new(program.device, program.programs, target));
        let (full, points) = (program.all(false), program.all(true));
        (full, points, joined(atmosphere))
    })
}

/// The sources of the programs (`sources.rs`, which the build script
/// packs as naga IR).
pub use super::sources::{COMPOSITE_WGSL, IBL_WGSL, IMPOSTER_WGSL, MIPS_WGSL, REFLECT_WGSL, SCENE_WGSL, SSAO_WGSL, TRANSMIT_WGSL};

/// The device features the views ask for when the window opens: immediate
/// data for each part's few values, lines for the wireframe, timestamps
/// for the GPU's time, block-compressed textures (BC1 to BC7) to
/// upload the title's textures as they are, blending by two sources
/// (glass's per-channel transmission), the driver's pipeline cache
/// (`program_cache`, Vulkan), and the materials' texture table as a
/// binding array, partly bound where the device allows (`materials.rs`),
/// indexed per pixel (the ground tiles' maps, `families/ground.wgsl`, as
/// the title's terrain program indexes its heap; Vulkan's descriptor
/// indexing, DX12's and Metal's binding arrays all have it).
pub fn wanted_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    adapter.features()
        & (wgpu::Features::IMMEDIATES
            | wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY
            | wgpu::Features::POLYGON_MODE_LINE
            | wgpu::Features::TEXTURE_COMPRESSION_BC
            | wgpu::Features::DUAL_SOURCE_BLENDING
            | wgpu::Features::PIPELINE_CACHE
            | super::timer::features())
}

pub(super) fn compute(device: &wgpu::Device, programs: &ProgramCache, module: &wgpu::ShaderModule, entry: &str) -> wgpu::ComputePipeline {
    programs.compute(device, &wgpu::ComputePipelineDescriptor {
        label: Some(entry),
        layout: None,
        module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: programs.cache(),
    })
}

fn one_texel(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, bytes: &[u8], dimension: wgpu::TextureViewDimension, view_formats: &[wgpu::TextureFormat]) -> wgpu::Texture {
    let _ = dimension;
    device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("one texel"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytes,
    )
}

/// A one-texel grey cube (six layers of one texel) and its cube view,
/// readable as sRGB too.
fn blank_cube(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("blank cube"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 6 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &[128u8, 128, 128, 255].repeat(6),
    );
    texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::Cube), ..Default::default() })
}

/// Bakes the sky's light (`ibl.wgsl`) and submits it.
fn bake_sky(device: &wgpu::Device, queue: &wgpu::Queue, programs: &ProgramCache) -> Sky {
    let ibl = programs.module(device, "ibl", IBL_WGSL);
    let cube = |label: &str, size: u32, mips: u32| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        })
    };
    let irradiance = cube("irradiance", IRRADIANCE_SIZE, 1);
    let prefiltered = cube("prefiltered", PREFILTER_SIZE, PREFILTER_MIPS);
    let table = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("environment table"),
        size: wgpu::Extent3d { width: TABLE_SIZE, height: TABLE_SIZE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HDR,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    });
    let sun = vg_content::raster::SUN;
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sky") });
    // One pipeline per entry point, made once (the prefilter runs per mip).
    let pipelines: Vec<(&str, wgpu::ComputePipeline)> = ["cs_irradiance", "cs_prefilter", "cs_table"].into_iter().map(|entry| (entry, compute(device, programs, &ibl, entry))).collect();
    let mut run = |entry: &str, target: &wgpu::TextureView, size: u32, layers: u32, roughness: f32, samples: u32| {
        let Some((_, pipeline)) = pipelines.iter().find(|(made, _)| *made == entry) else { return };
        let mut bytes = Vec::new();
        for v in [sun[0], sun[1], sun[2], 0.0, roughness] {
            bytes.extend_from_slice(&f32::to_le_bytes(v));
        }
        for v in [size, samples, 0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("sky"), contents: &bytes, usage: wgpu::BufferUsages::UNIFORM });
        let binding = if entry == "cs_table" { 2 } else { 1 };
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(target) },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(entry), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(size.div_ceil(8), size.div_ceil(8), layers);
    };
    let storage = |texture: &wgpu::Texture, mip: u32, cube: bool| {
        texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(if cube { wgpu::TextureViewDimension::D2Array } else { wgpu::TextureViewDimension::D2 }),
            base_mip_level: mip,
            mip_level_count: Some(1),
            ..Default::default()
        })
    };
    run("cs_irradiance", &storage(&irradiance, 0, true), IRRADIANCE_SIZE, 6, 0.0, 512);
    for mip in 0..PREFILTER_MIPS {
        let roughness = mip as f32 / (PREFILTER_MIPS - 1) as f32;
        run("cs_prefilter", &storage(&prefiltered, mip, true), PREFILTER_SIZE >> mip, 6, roughness, 256);
    }
    run("cs_table", &storage(&table, 0, false), TABLE_SIZE, 1, 0.0, 1024);
    queue.submit([encoder.finish()]);
    let cube_view = |texture: &wgpu::Texture| texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::Cube), ..Default::default() });
    Sky { irradiance: cube_view(&irradiance), prefiltered: cube_view(&prefiltered), table: table.create_view(&wgpu::TextureViewDescriptor::default()) }
}

fn frame_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use wgpu::TextureViewDimension as D;
    let float = wgpu::TextureSampleType::Float { filterable: true };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("frame"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(FRAME_BYTES) },
                count: None,
            },
            sampler_entry(1, wgpu::SamplerBindingType::Filtering),
            sampler_entry(2, wgpu::SamplerBindingType::Filtering),
            sampler_entry(3, wgpu::SamplerBindingType::Comparison),
            texture_entry(4, D::D2Array, wgpu::TextureSampleType::Depth),
            texture_entry(5, D::Cube, float),
            texture_entry(6, D::Cube, float),
            texture_entry(7, D::D2, float),
            texture_entry(8, D::D2, wgpu::TextureSampleType::Float { filterable: false }),
            wgpu::BindGroupLayoutEntry {
                binding: 9,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(LIGHT_BYTES) },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 10,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(16) },
                count: None,
            },
            // The lights' grid (`light_grid.rs`).
            wgpu::BindGroupLayoutEntry {
                binding: 11,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(4) },
                count: None,
            },
            // The hair lighting's tables (`hair_tables.rs`): the
            // longitudinal and azimuthal lobes, the fibre's surface, the
            // scattering's colour.
            texture_entry(12, D::D3, float),
            texture_entry(13, D::D3, float),
            texture_entry(14, D::D2, float),
            texture_entry(15, D::D3, float),
            // The ray-traced shadows' mask (`raytrace.wgsl`).
            texture_entry(16, D::D2, wgpu::TextureSampleType::Float { filterable: false }),
            // The screen-space reflections (`reflect.wgsl`).
            texture_entry(17, D::D2, float),
            // The night's window light (`windows.wgsl`).
            texture_entry(18, D::D2Array, wgpu::TextureSampleType::Float { filterable: false }),
            // The vehicle's paint records (`vehicle_records.rs`).
            wgpu::BindGroupLayoutEntry {
                binding: 19,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(4) },
                count: None,
            },
            // The ground tiles near the eye (`ground.rs`).
            wgpu::BindGroupLayoutEntry {
                binding: 20,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(4) },
                count: None,
            },
        ],
    })
}

/// The lights' glows: a square facing the eye per light, added to what
/// is there where it is in front of it (no depth written), four samples
/// a pixel as the colour pass.
fn glow_pipeline(device: &wgpu::Device, programs: &ProgramCache, module: &wgpu::ShaderModule, frame_layout: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("glow"), bind_group_layouts: &[Some(frame_layout)], immediate_size: 0 });
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    programs.render(device, &wgpu::RenderPipelineDescriptor {
        label: Some("glow"),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs_glow"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_glow"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format: HDR, blend: Some(wgpu::BlendState { color: add, alpha: wgpu::BlendComponent::OVER }), write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: programs.cache(),
    })
}

impl Shared {
    /// `target` is the format of the window egui paints into; `hair` the
    /// dump's hair lighting tables (stand-ins where `None`); `programs`
    /// makes the modules and pipelines.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, target: wgpu::TextureFormat, hair: Option<&vg_content::hair_lighting::HairTables>, programs: ProgramCache) -> Shared {
        let frame_layout = frame_layout(device);
        let table_room = table_room(&device.limits());
        let table_layout = table_layout(device, table_room);
        let record_layout = record_layout(device);
        let alignment = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let record_stride = super::materials::RECORD_BYTES.div_ceil(alignment) * alignment;
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("composite"), entries: &[plain_texture(0)] });
        let mip_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mips"),
            entries: &[plain_texture(0), sampler_entry(1, wgpu::SamplerBindingType::Filtering)],
        });
        let linear = |mode: wgpu::AddressMode, anisotropy: u16| wgpu::SamplerDescriptor {
            address_mode_u: mode,
            address_mode_v: mode,
            address_mode_w: mode,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: anisotropy,
            ..Default::default()
        };
        // Anisotropy 16 on both: the title's sampler set holds
        // Anisotropic16X (which slots use it is open; the evaluator's
        // ground-fidelity note, 3.2), and the ground's sub-tiles and the
        // grass's atlas read clamped. The reads at an explicit level (the
        // sky's cubes, the tables) take no anisotropy.
        let repeat = device.create_sampler(&linear(wgpu::AddressMode::Repeat, ANISOTROPY));
        let clamp = device.create_sampler(&linear(wgpu::AddressMode::ClampToEdge, ANISOTROPY));
        let compare = device.create_sampler(&wgpu::SamplerDescriptor {
            compare: Some(wgpu::CompareFunction::GreaterEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mip_sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let blank = one_texel(device, queue, wgpu::TextureFormat::Rgba8Unorm, &[255; 4], wgpu::TextureViewDimension::D2, &[]).create_view(&wgpu::TextureViewDescriptor::default());
        let no_shadow = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("no shadow"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        let no_occlusion = one_texel(device, queue, wgpu::TextureFormat::R32Float, &1.0f32.to_le_bytes(), wgpu::TextureViewDimension::D2, &[]).create_view(&wgpu::TextureViewDescriptor::default());
        let fit = |module: &mut wgpu::naga::Module| fit_table(module, table_room);
        let scene = programs.module_with(device, "scene", SCENE_WGSL, fit);
        // Group 2 is the strand programs' own (`hair_vis.rs`).
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(&frame_layout), Some(&table_layout), None, Some(&record_layout)],
            immediate_size: PART_BYTES,
        });
        let transmit = device.features().contains(wgpu::Features::DUAL_SOURCE_BLENDING).then(|| programs.module_with(device, "transmit", TRANSMIT_WGSL, fit));
        let program = SceneProgram { device, programs: &programs, module: &scene, transmit: transmit.as_ref(), layout: &layout, lines: device.features().contains(wgpu::Features::POLYGON_MODE_LINE) };
        let composite_module = programs.module(device, "composite", COMPOSITE_WGSL);
        let composite = fullscreen(device, &programs, "composite", &composite_module, &composite_layout, wgpu::ColorTargetState {
            format: target,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        });
        let mips_module = programs.module(device, "mips", MIPS_WGSL);
        let mips = fullscreen(device, &programs, "mips", &mips_module, &mip_layout, wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL });
        let ssao = programs.module(device, "ssao", SSAO_WGSL);
        let reflect = programs.module(device, "reflect", REFLECT_WGSL);
        let (full, points, atmosphere) = scene_and_atmosphere(&program, target);
        Shared {
            full,
            points,
            occlusion: compute(device, &programs, &ssao, "cs_occlusion"),
            blur: compute(device, &programs, &ssao, "cs_blur"),
            reflect: compute(device, &programs, &reflect, "cs_reflect"),
            no_reflections: super::reflect::none(device),
            glow: glow_pipeline(device, &programs, &scene, &frame_layout),
            windows: super::windows::Programs::new(device, queue, &programs),
            atmosphere,
            sky: bake_sky(device, queue, &programs),
            timer: super::timer::Timer::new(device, queue),
            raytrace: super::raytrace::Programs::new(device, queue, &programs),
            hair: super::hair_tables::HairTables::new(device, queue, hair),
            hair_vis: super::hair_vis::Programs::new((device, queue), &programs, &scene, &super::hair_vis::Layouts { scene: &layout, frame: &frame_layout, table: &table_layout, record: &record_layout }),
            frame_layout,
            table_layout,
            record_layout,
            table_room,
            partial_table: device.features().contains(wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY),
            record_stride,
            composite_layout,
            mip_layout,
            repeat,
            clamp,
            compare,
            mip_sampler,
            blank,
            blank_array: one_texel(device, queue, wgpu::TextureFormat::Rgba8Unorm, &[128, 128, 128, 255], wgpu::TextureViewDimension::D2Array, &[])
                .create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() }),
            blank_cube: blank_cube(device, queue),
            no_shadow,
            no_occlusion,
            composite,
            mips,
            programs,
        }
    }

    /// Fills the mips of `texture` below the first, each from the one
    /// above it.
    pub fn make_mips(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture) {
        for level in 1..texture.mip_level_count() {
            let view = |level: u32| texture.create_view(&wgpu::TextureViewDescriptor { base_mip_level: level, mip_level_count: Some(1), ..Default::default() });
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
/// says on the error stream which adapter draws (and whether the hair
/// lighting's tables were found in the dump at `dump`). The programs'
/// caches live in `cache`'s `gpu` folder; `started` is when the window
/// was asked for (the startup line counts from it).
pub fn install(state: &eframe::egui_wgpu::RenderState, dump: &std::path::Path, cache: &std::path::Path, started: std::time::Instant) {
    let began = std::time::Instant::now();
    let info = state.adapter.get_info();
    eprintln!("wgpu: {} ({:?}, {:?}), window format {:?}", info.name, info.backend, info.device_type, state.target_format);
    let hair = vg_content::hair_lighting::read(dump);
    if let Err(error) = &hair {
        eprintln!("hair lighting: the dump's tables not read ({error}); stand-ins");
    }
    let shared = Shared::new(&state.device, &state.queue, state.target_format, hair.as_ref().ok(), ProgramCache::open(&state.device, &info, Some(&cache.join("gpu")), started));
    // Glass and liquids keep the background per channel only where the
    // device blends by two sources (`Pass::Transmit`).
    let dual = state.device.features().contains(wgpu::Features::DUAL_SOURCE_BLENDING);
    let made = shared.full.transmit.is_some();
    eprintln!("glass: dual-source blending {}, transmit pipeline {}", if dual { "on" } else { "off" }, if made { "made (per-channel transmission)" } else { "not made (the mean)" });
    shared.programs.installed(began);
    state.renderer.write().callback_resources.insert(shared);
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::naga;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::IMMEDIATES
                | naga::valid::Capabilities::DUAL_SOURCE_BLENDING
                | naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY
                | naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING)
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }

    #[test]
    fn the_programs_are_valid_wgsl() {
        for source in [SCENE_WGSL, TRANSMIT_WGSL, COMPOSITE_WGSL, MIPS_WGSL, IBL_WGSL, SSAO_WGSL, IMPOSTER_WGSL] {
            validate(source);
        }
    }

    #[test]
    fn the_texture_table_is_cut_to_the_room_the_device_gives_and_the_cubes_kept() {
        let mut module = naga::front::wgsl::parse_str(SCENE_WGSL).unwrap_or_else(|e| panic!("{}", e.emit_to_string(SCENE_WGSL)));
        fit_table(&mut module, 500);
        let mut sizes: Vec<u32> = module
            .global_variables
            .iter()
            .filter_map(|(_, g)| match module.types[g.ty].inner {
                naga::TypeInner::BindingArray { size: naga::ArraySize::Constant(n), .. } => Some(n.get()),
                _ => None,
            })
            .collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [TABLE_CUBES, 500]);
    }

    #[test]
    fn the_table_room_is_what_the_limits_leave() {
        let limits = wgpu::Limits { max_binding_array_elements_per_shader_stage: 1000, max_sampled_textures_per_shader_stage: 100_000, ..wgpu::Limits::default() };
        assert_eq!(table_room(&limits), 1000 - TABLE_CUBES);
        let roomy = wgpu::Limits { max_binding_array_elements_per_shader_stage: u32::MAX, ..limits };
        assert_eq!(table_room(&roomy), TABLE_TEXTURES);
    }

    #[test]
    fn the_ray_program_is_valid_wgsl() {
        let source = super::super::sources::RAYTRACE_WGSL;
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::RAY_QUERY).validate(&module).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }
}

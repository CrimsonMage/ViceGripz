//! The timecycle's sky and atmosphere on the GPU, for a view whose frame
//! carries conditions (`Frame::daylight`): the sky's tables (`sky.wgsl`),
//! the light on surfaces made from them (`ibl.wgsl`'s `_table` entry
//! points, into the view's own cubes), the fog, haze and shafts and the
//! sky after the colour pass (`atmosphere.wgsl`), the automatic exposure
//! (`exposure.wgsl`) and the tone curve onto the window (`grade.wgsl`).
//!
//! The light is physical (lux, cd/m²) and every target holds it
//! exposed: the colour pass multiplies by the last frame's exposure,
//! copied into its uniforms on the GPU before it runs.

use eframe::egui_wgpu::wgpu;
use wgpu::util::DeviceExt as _;

use super::air::{self, AIR_BYTES};
use super::device::{self, Sky};
use super::program_cache::ProgramCache;
use super::stopwatch::Stopwatch;

/// The programs' sources, each after the shared air (`sources.rs`, which
/// the build script packs as naga IR).
pub use super::sources::{ATMOSPHERE_WGSL, EXPOSURE_WGSL, GRADE_WGSL, SKY_WGSL, WATER_WGSL};

/// Floats of a water quad as the water pass takes it: its rectangle,
/// then its height and kind (`Frame::water`).
pub const WATER_QUAD: usize = 8;
/// The water's surface target: height and kind (plus one) per pixel.
const WATER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;

/// The tables' sizes: the transmittance, the light scattered more than
/// once, the sky about the eye (each the title's), the surroundings for
/// the light on surfaces.
const TRANSMITTANCE: [u32; 2] = [256, 64];
const MULTISCATTER: [u32; 2] = [32, 32];
const SKY: [u32; 2] = [192, 108];
const SURROUNDINGS: [u32; 2] = [128, 64];
/// The cubes of the light on surfaces (as `device.rs`'s).
const IRRADIANCE_SIZE: u32 = 32;
const PREFILTER_SIZE: u32 = 128;
const PREFILTER_MIPS: u32 = 6;
/// Bytes of the histogram: 64 counts, 64 weighted counts, the frame's
/// brightest and darkest (`exposure.wgsl`); where those two lie.
const HISTOGRAM_BYTES: u64 = 2 * 64 * 4 + 8;
const HISTOGRAM_RANGE_OFFSET: u64 = 2 * 64 * 4;
/// The local exposure's grid: pixels a cell a side, brightness levels,
/// and its two sums a level (`exposure.wgsl`).
const GRID_CELL: u32 = 64;
const GRID_LEVELS: u64 = 32;
/// Where the exposure lies in the scene's frame uniforms (`eye.w` after
/// the clip matrix and three cascade matrices).
const FRAME_EXPOSURE_OFFSET: u64 = 64 * 4 + 12;

/// The programs every view shares.
pub struct Programs {
    transmittance: wgpu::ComputePipeline,
    multiscatter: wgpu::ComputePipeline,
    sky: wgpu::ComputePipeline,
    surroundings: wgpu::ComputePipeline,
    irradiance: wgpu::ComputePipeline,
    prefilter: wgpu::ComputePipeline,
    air: wgpu::ComputePipeline,
    atmosphere: wgpu::ComputePipeline,
    histogram: wgpu::ComputePipeline,
    adapt: wgpu::ComputePipeline,
    grid: wgpu::ComputePipeline,
    grid_cells: wgpu::ComputePipeline,
    pub grade: wgpu::RenderPipeline,
    grade_layout: wgpu::BindGroupLayout,
    water: wgpu::RenderPipeline,
    /// Bilinear, wrapping across (the surroundings' bearing).
    sampler: wgpu::Sampler,
    /// Bilinear, clamped at the edges (the sky's tables, as the title
    /// reads them).
    table_sampler: wgpu::Sampler,
    /// Trilinear, wrapping (the title's stars texture).
    stars_sampler: wgpu::Sampler,
    clouds: super::clouds::Programs,
    /// The particle sprites, drawn over the light (`particles.rs`).
    pub particles: super::particles::Programs,
    /// The temporal resolve over the lit picture (`temporal.rs`).
    pub temporal: super::temporal::Programs,
}

impl Programs {
    /// `target` is the window's format.
    pub fn new(device: &wgpu::Device, programs: &ProgramCache, target: wgpu::TextureFormat) -> Programs {
        let sky = programs.module(device, "sky", SKY_WGSL);
        let ibl = programs.module(device, "ibl", device::IBL_WGSL);
        let atmosphere = programs.module(device, "atmosphere", ATMOSPHERE_WGSL);
        let exposure = programs.module(device, "exposure", EXPOSURE_WGSL);
        let grade = programs.module(device, "grade", GRADE_WGSL);
        let water = programs.module(device, "water", WATER_WGSL);
        let uniform = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(AIR_BYTES) },
            count: None,
        };
        let read_storage = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let grade_entries = [uniform, device::plain_texture(4), read_storage(22), read_storage(23), read_storage(24)];
        let grade_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("grade"), entries: &grade_entries });
        let opaque = wgpu::ColorTargetState { format: target, blend: None, write_mask: wgpu::ColorWrites::ALL };
        Programs {
            transmittance: device::compute(device, programs, &sky, "cs_transmittance"),
            multiscatter: device::compute(device, programs, &sky, "cs_multiscatter"),
            sky: device::compute(device, programs, &sky, "cs_sky"),
            surroundings: device::compute(device, programs, &sky, "cs_surroundings"),
            irradiance: device::compute(device, programs, &ibl, "cs_irradiance_table"),
            prefilter: device::compute(device, programs, &ibl, "cs_prefilter_table"),
            air: device::compute(device, programs, &atmosphere, "cs_air"),
            atmosphere: device::compute(device, programs, &atmosphere, "cs_atmosphere"),
            histogram: device::compute(device, programs, &exposure, "cs_histogram"),
            adapt: device::compute(device, programs, &exposure, "cs_adapt"),
            grid: device::compute(device, programs, &exposure, "cs_grid"),
            grid_cells: device::compute(device, programs, &exposure, "cs_grid_cells"),
            grade: device::fullscreen(device, programs, "grade", &grade, &grade_layout, opaque),
            grade_layout,
            water: water_pipeline(device, programs, &water),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                address_mode_u: wgpu::AddressMode::Repeat,
                ..Default::default()
            }),
            table_sampler: device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() }),
            stars_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            clouds: super::clouds::Programs::new(device, programs),
            particles: super::particles::Programs::new(device, programs),
            temporal: super::temporal::Programs::new(device, programs),
        }
    }
}

/// The water pass: quads as instances, a depth buffer of its own (one
/// sample a pixel, reversed), the surface's height and kind written.
fn water_pipeline(device: &wgpu::Device, programs: &ProgramCache, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
    let attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
    let buffers = [Some(wgpu::VertexBufferLayout { array_stride: (WATER_QUAD * 4) as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &attributes })];
    programs.render(device, &wgpu::RenderPipelineDescriptor {
        label: Some("water"),
        layout: None,
        vertex: wgpu::VertexState { module, entry_point: Some("vs_water"), compilation_options: Default::default(), buffers: &buffers },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: device::DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_water"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format: WATER_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: programs.cache(),
    })
}

fn table(device: &wgpu::Device, label: &str, size: [u32; 2], format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    })
}

fn cube(device: &wgpu::Device, label: &str, size: u32, mips: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: device::HDR,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    })
}

fn view_of(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// A cube's mip as the six layers a compute program writes.
fn cube_mip(texture: &wgpu::Texture, mip: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        base_mip_level: mip,
        mip_level_count: Some(1),
        ..Default::default()
    })
}

fn quad_buffer(device: &wgpu::Device, quads: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("water quads"),
        size: quads * (WATER_QUAD * 4) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// A texture of RGBA texels with its levels from the largest.
fn upload_levels(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, width: u32, height: u32, levels: &[Vec<u8>]) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: levels.len().max(1) as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, texels) in levels.iter().enumerate() {
        let (w, h) = ((width >> level).max(1), (height >> level).max(1));
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            texels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }
    view_of(&texture)
}

/// The whole of `b` as a binding.
fn buffer(b: &wgpu::Buffer) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::Buffer(b.as_entire_buffer_binding())
}

fn storage(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: wgpu::BufferUsages::STORAGE | usage, mapped_at_creation: false })
}

/// What one view's frame binds after its colour pass, made for its size.
struct Sized {
    size: [u32; 2],
    /// The frame's exposed light (the particles are drawn into it too;
    /// the temporal resolve writes it back).
    lit: wgpu::TextureView,
    lit_texture: wgpu::Texture,
    water_surface: wgpu::TextureView,
    water_depth: wgpu::TextureView,
    water: wgpu::BindGroup,
    /// The air on the half-sized grid (`cs_air`), and its size.
    air: wgpu::BindGroup,
    half: [u32; 2],
    air_light: wgpu::TextureView,
    /// The clouds on the quarter-sized grid (`clouds.wgsl`), and its size.
    cloud_light: wgpu::TextureView,
    cloud_through: wgpu::TextureView,
    quarter: [u32; 2],
    atmosphere: wgpu::BindGroup,
    histogram: wgpu::BindGroup,
    grade: wgpu::BindGroup,
    /// The local exposure's grid and its cells' means, and the passes
    /// filling them; the grid's cells across and down.
    grid: wgpu::Buffer,
    grid_fill: wgpu::BindGroup,
    grid_cells: wgpu::BindGroup,
    cells: [u32; 2],
}

/// One view's atmosphere: its uniforms, tables, cubes and exposure.
pub struct Atmosphere {
    air: wgpu::Buffer,
    transmittance: wgpu::TextureView,
    multiscatter: wgpu::TextureView,
    /// The sky about the eye per lux of the sun's and of the moon's light.
    sky_sun: wgpu::TextureView,
    sky_moon: wgpu::TextureView,
    surroundings: wgpu::TextureView,
    /// The surroundings with the clouds over their sky: what the cubes
    /// are made from.
    clouded: wgpu::TextureView,
    irradiance: wgpu::Texture,
    prefiltered: wgpu::Texture,
    /// The cubes as the scene binds them.
    pub sky: Sky,
    exposure: wgpu::Buffer,
    histogram: wgpu::Buffer,
    /// The water quads near the eye (`WATER_QUAD` floats each).
    quads: wgpu::Buffer,
    tables_made: Option<Vec<u32>>,
    surroundings_made: Option<Vec<u32>>,
    /// What the clouded surroundings were made from (the clouds' key).
    clouded_made: Option<(Vec<u32>, bool)>,
    sized: Option<Sized>,
    /// The title's stars texture, black until it is read.
    stars: wgpu::TextureView,
    clouds: super::clouds::Clouds,
    /// The GPU's time for the passes after the colour pass.
    stopwatch: Option<Stopwatch>,
}

/// The stretches the stopwatch times in [`Atmosphere::after`].
const STRETCHES: &[&str] = &["water quads", "air", "clouds", "atmosphere and water"];

/// Sets mark `index` of the stopwatch, if there is one.
fn mark(stopwatch: &mut Option<Stopwatch>, encoder: &mut wgpu::CommandEncoder, index: usize) {
    if let Some(stopwatch) = stopwatch {
        stopwatch.mark(encoder, index);
    }
}

/// What the passes after the colour pass read from the view.
pub struct Targets<'a> {
    pub size: [u32; 2],
    pub resolved: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub shadow: &'a wgpu::TextureView,
    pub compare: &'a wgpu::Sampler,
}

impl Atmosphere {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, shared: &device::Shared) -> Atmosphere {
        let irradiance = cube(device, "timecycle irradiance", IRRADIANCE_SIZE, 1);
        let prefiltered = cube(device, "timecycle prefiltered", PREFILTER_SIZE, PREFILTER_MIPS);
        let cube_view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::Cube), ..Default::default() });
        let sky = Sky { irradiance: cube_view(&irradiance), prefiltered: cube_view(&prefiltered), table: shared.sky.table.clone() };
        // A first exposure for a sunlit scene; the next frames adapt.
        let first: [f32; 4] = [1e-4, 1e-4f32.log2(), 0.0, 0.0];
        let exposure = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("exposure"),
            contents: super::bytes_of(&first),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        Atmosphere {
            air: device.create_buffer(&wgpu::BufferDescriptor { label: Some("air"), size: AIR_BYTES, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
            transmittance: view_of(&table(device, "transmittance", TRANSMITTANCE, device::HDR)),
            multiscatter: view_of(&table(device, "multiple scattering", MULTISCATTER, device::HDR)),
            sky_sun: view_of(&table(device, "sky about the eye (sun)", SKY, device::HDR)),
            sky_moon: view_of(&table(device, "sky about the eye (moon)", SKY, device::HDR)),
            surroundings: view_of(&table(device, "surroundings", SURROUNDINGS, device::HDR)),
            clouded: view_of(&table(device, "clouded surroundings", SURROUNDINGS, device::HDR)),
            irradiance,
            prefiltered,
            sky,
            exposure,
            histogram: storage(device, "histogram", HISTOGRAM_BYTES, wgpu::BufferUsages::COPY_DST),
            quads: quad_buffer(device, 256),
            tables_made: None,
            surroundings_made: None,
            clouded_made: None,
            sized: None,
            stars: upload_levels(device, queue, "no stars", 1, 1, &[vec![0; 4]]),
            clouds: super::clouds::Clouds::new(device, queue),
            stopwatch: Stopwatch::new(device, queue, "atmosphere", STRETCHES),
        }
    }

    /// Takes the title's stars texture (the passes are bound again).
    pub fn set_stars(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, stars: &super::SkyTexture) {
        self.stars = upload_levels(device, queue, "stars", stars.width, stars.height, &stars.levels);
        self.sized = None;
    }

    /// Takes the title's cloud textures.
    pub fn set_clouds(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, textures: std::sync::Arc<super::clouds::CloudTextures>) {
        self.clouds.set_textures(device, queue, textures);
    }

    /// A bind group of `pipeline`'s first group from `(binding, resource)`:
    /// exactly the bindings its entry point uses (its layout is made from
    /// them).
    fn bind(device: &wgpu::Device, pipeline: &wgpu::ComputePipeline, entries: &[(u32, wgpu::BindingResource)]) -> wgpu::BindGroup {
        let entries: Vec<wgpu::BindGroupEntry> = entries.iter().map(|(binding, resource)| wgpu::BindGroupEntry { binding: *binding, resource: resource.clone() }).collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("atmosphere"), layout: &pipeline.get_bind_group_layout(0), entries: &entries })
    }

    fn run(encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, bind: &wgpu::BindGroup, groups: [u32; 3]) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("atmosphere"), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.dispatch_workgroups(groups[0], groups[1], groups[2]);
    }

    fn groups(size: [u32; 2]) -> [u32; 3] {
        [size[0].div_ceil(8), size[1].div_ceil(8), 1]
    }

    /// Before the frame's passes: writes the uniforms, makes the tables
    /// and the light on surfaces again where what they depend on changed,
    /// makes the sky about the eye, and hands the last frame's exposure
    /// to the scene's uniforms `frame`.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, programs: &Programs, floats: &[f32], frame: &wgpu::Buffer) {
        use wgpu::BindingResource as R;
        queue.write_buffer(&self.air, 0, super::bytes_of(floats));
        let air = || R::Buffer(self.air.as_entire_buffer_binding());
        let tables_key = air::tables_key(floats);
        if self.tables_made.as_ref() != Some(&tables_key) {
            let bind = Self::bind(device, &programs.transmittance, &[(0, air()), (4, R::TextureView(&self.transmittance))]);
            Self::run(encoder, &programs.transmittance, &bind, Self::groups(TRANSMITTANCE));
            let entries = [(0, air()), (1, R::TextureView(&self.transmittance)), (3, R::Sampler(&programs.table_sampler)), (5, R::TextureView(&self.multiscatter))];
            let bind = Self::bind(device, &programs.multiscatter, &entries);
            Self::run(encoder, &programs.multiscatter, &bind, Self::groups(MULTISCATTER));
            self.tables_made = Some(tables_key);
        }
        let read_tables = [(0, air()), (1, R::TextureView(&self.transmittance)), (2, R::TextureView(&self.multiscatter)), (3, R::Sampler(&programs.table_sampler))];
        let mut entries = read_tables.to_vec();
        entries.extend([(6, R::TextureView(&self.sky_sun)), (9, R::TextureView(&self.sky_moon))]);
        let bind = Self::bind(device, &programs.sky, &entries);
        Self::run(encoder, &programs.sky, &bind, Self::groups(SKY));
        let surroundings_key = air::surroundings_key(floats);
        let surroundings_new = self.surroundings_made.as_ref() != Some(&surroundings_key);
        if surroundings_new {
            // No light scattered more than once is read here.
            let mut entries: Vec<_> = read_tables.iter().filter(|(binding, _)| *binding != 2).cloned().collect();
            entries.extend([(20, R::TextureView(&self.sky_sun)), (21, R::TextureView(&self.sky_moon)), (8, R::TextureView(&self.surroundings))]);
            let bind = Self::bind(device, &programs.surroundings, &entries);
            Self::run(encoder, &programs.surroundings, &bind, Self::groups(SURROUNDINGS));
            self.surroundings_made = Some(surroundings_key);
        }
        let clouds_key = self.clouds.around_key();
        if surroundings_new || self.clouded_made.as_ref() != Some(&clouds_key) {
            let around = super::clouds::AroundTargets {
                air: &self.air,
                transmittance: &self.transmittance,
                table_sampler: &programs.table_sampler,
                irradiance: &self.sky.irradiance,
                input: &self.surroundings,
                output: &self.clouded,
                size: SURROUNDINGS,
            };
            self.clouds.around(device, encoder, &programs.clouds, &around);
            self.bake_cubes(device, encoder, programs);
            self.clouded_made = Some(clouds_key);
        }
        encoder.copy_buffer_to_buffer(&self.exposure, 0, frame, FRAME_EXPOSURE_OFFSET, 4);
    }

    /// The light on surfaces from the surroundings: the irradiance and
    /// the reflections for each roughness.
    fn bake_cubes(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, programs: &Programs) {
        use wgpu::BindingResource as R;
        let mut run = |pipeline: &wgpu::ComputePipeline, target: &wgpu::TextureView, size: u32, roughness: f32, samples: u32| {
            let mut bytes = Vec::new();
            for v in [0.0f32, 0.0, 1.0, 0.0, roughness] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            for v in [size, samples, 0] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("timecycle sky"), contents: &bytes, usage: wgpu::BufferUsages::UNIFORM });
            let entries = [(0, R::Buffer(params.as_entire_buffer_binding())), (1, R::TextureView(target)), (3, R::TextureView(&self.clouded)), (4, R::Sampler(&programs.sampler))];
            let bind = Self::bind(device, pipeline, &entries);
            Self::run(encoder, pipeline, &bind, [size.div_ceil(8), size.div_ceil(8), 6]);
        };
        run(&programs.irradiance, &cube_mip(&self.irradiance, 0), IRRADIANCE_SIZE, 0.0, 256);
        for mip in 0..PREFILTER_MIPS {
            let roughness = mip as f32 / (PREFILTER_MIPS - 1) as f32;
            run(&programs.prefilter, &cube_mip(&self.prefiltered, mip), PREFILTER_SIZE >> mip, roughness, 128);
        }
    }

    /// The bind groups of the passes after the colour pass, made again
    /// for a new size.
    fn sized(&mut self, device: &wgpu::Device, programs: &Programs, targets: &Targets) {
        use wgpu::BindingResource as R;
        if self.sized.as_ref().is_some_and(|s| s.size == targets.size) {
            return;
        }
        let lit_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lit"),
            size: wgpu::Extent3d { width: targets.size[0], height: targets.size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: device::HDR,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let lit = view_of(&lit_texture);
        let target = |label: &str, format: wgpu::TextureFormat| {
            view_of(&device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: targets.size[0], height: targets.size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            }))
        };
        let water_surface = target("water surface", WATER_FORMAT);
        let water_depth = target("water depth", device::DEPTH);
        let half = targets.size.map(|v| v.div_ceil(2));
        let half_texture = |label: &str| view_of(&table(device, label, half, device::HDR));
        let (air_light, air_through) = (half_texture("air light"), half_texture("air through"));
        let quarter = half.map(|v| v.div_ceil(2));
        let cloud_light = super::clouds::grid_target(device, "cloud light", quarter);
        let cloud_through = super::clouds::grid_target(device, "cloud through", quarter);
        let air = || R::Buffer(self.air.as_entire_buffer_binding());
        // Each pass binds exactly what its entry point reads.
        let air_entries = [
            (0, air()),
            (1, R::TextureView(&self.transmittance)),
            (2, R::TextureView(&self.multiscatter)),
            (3, R::Sampler(&programs.table_sampler)),
            (5, R::TextureView(targets.depth)),
            (6, R::TextureView(targets.shadow)),
            (7, R::Sampler(targets.compare)),
            (9, R::TextureView(&self.sky.irradiance)),
            (14, R::TextureView(&water_surface)),
            (15, R::TextureView(&air_light)),
            (16, R::TextureView(&air_through)),
        ];
        let air_bind = Self::bind(device, &programs.air, &air_entries);
        let entries = [
            (0, air()),
            (1, R::TextureView(&self.transmittance)),
            (3, R::Sampler(&programs.table_sampler)),
            (4, R::TextureView(targets.resolved)),
            (5, R::TextureView(targets.depth)),
            (6, R::TextureView(targets.shadow)),
            (7, R::Sampler(targets.compare)),
            (9, R::TextureView(&self.sky.irradiance)),
            (10, R::Buffer(self.exposure.as_entire_buffer_binding())),
            (11, R::TextureView(&lit)),
            (14, R::TextureView(&water_surface)),
            (17, R::TextureView(&air_light)),
            (18, R::TextureView(&air_through)),
            (20, R::TextureView(&self.sky_sun)),
            (27, R::TextureView(&cloud_light)),
            (28, R::TextureView(&cloud_through)),
            (21, R::TextureView(&self.sky_moon)),
            (25, R::TextureView(&self.stars)),
            (26, R::Sampler(&programs.stars_sampler)),
        ];
        let atmosphere = Self::bind(device, &programs.atmosphere, &entries);
        let histogram_entries = [
            (0, air()),
            (5, R::TextureView(targets.depth)),
            (10, R::Buffer(self.exposure.as_entire_buffer_binding())),
            (12, R::TextureView(&lit)),
            (13, R::Buffer(self.histogram.as_entire_buffer_binding())),
        ];
        let histogram = Self::bind(device, &programs.histogram, &histogram_entries);
        let cells = targets.size.map(|v| v.div_ceil(GRID_CELL));
        let cell_count = u64::from(cells[0]) * u64::from(cells[1]);
        let grid = storage(device, "local exposure grid", cell_count * GRID_LEVELS * 8, wgpu::BufferUsages::COPY_DST);
        let cell_means = storage(device, "local exposure cells", cell_count * 4, wgpu::BufferUsages::empty());
        let grid_fill = Self::bind(device, &programs.grid, &[(0, air()), (12, R::TextureView(&lit)), (13, buffer(&self.histogram)), (22, buffer(&grid))]);
        let grid_cells = Self::bind(device, &programs.grid_cells, &[(0, air()), (13, buffer(&self.histogram)), (22, buffer(&grid)), (23, buffer(&cell_means))]);
        let grade = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grade"),
            layout: &programs.grade_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: air() },
                wgpu::BindGroupEntry { binding: 4, resource: R::TextureView(&lit) },
                wgpu::BindGroupEntry { binding: 22, resource: buffer(&grid) },
                wgpu::BindGroupEntry { binding: 23, resource: buffer(&cell_means) },
                wgpu::BindGroupEntry { binding: 24, resource: buffer(&self.histogram) },
            ],
        });
        let water = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water"),
            layout: &programs.water.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: air() }, wgpu::BindGroupEntry { binding: 5, resource: R::TextureView(targets.depth) }],
        });
        self.sized = Some(Sized { size: targets.size, lit: lit.clone(), lit_texture, water_surface, water_depth, water, air: air_bind, half, air_light, cloud_light, cloud_through, quarter, atmosphere, histogram, grade, grid, grid_fill, grid_cells, cells });
    }

    /// The water quads' surfaces where nothing solid is nearer.
    fn water_pass(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, programs: &Programs, quads: &[[f32; WATER_QUAD]]) {
        let bytes = (quads.len() * WATER_QUAD * 4) as u64;
        if bytes > self.quads.size() {
            self.quads = quad_buffer(device, (quads.len() as u64).next_power_of_two());
        }
        if !quads.is_empty() {
            queue.write_buffer(&self.quads, 0, super::bytes_of(quads.as_flattened()));
        }
        let Some(sized) = &self.sized else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &sized.water_surface,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: -1e9, g: 0.0, b: 0.0, a: 0.0 }), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &sized.water_depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        if !quads.is_empty() {
            pass.set_pipeline(&programs.water);
            pass.set_bind_group(0, &sized.water, &[]);
            pass.set_vertex_buffer(0, self.quads.slice(..bytes));
            pass.draw(0..6, 0..quads.len() as u32);
        }
    }

    /// After the colour pass: the water's surfaces and the atmosphere into
    /// the frame's light (then the particles, and [`Atmosphere::expose`]).
    pub fn after(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, programs: &Programs, targets: &Targets, (water, clouds): (&[[f32; WATER_QUAD]], Option<&vg_content::timecycle::Clouds>)) {
        self.sized(device, programs, targets);
        mark(&mut self.stopwatch, encoder, 0);
        self.water_pass(device, queue, encoder, programs, water);
        mark(&mut self.stopwatch, encoder, 1);
        self.clouds.prepare(device, queue, encoder, &programs.clouds, clouds);
        let Some(sized) = &self.sized else {
            return;
        };
        Self::run(encoder, &programs.air, &sized.air, Self::groups(sized.half));
        mark(&mut self.stopwatch, encoder, 2);
        let march = super::clouds::MarchTargets {
            air: &self.air,
            transmittance: &self.transmittance,
            table_sampler: &programs.table_sampler,
            irradiance: &self.sky.irradiance,
            air_light: &sized.air_light,
            light: &sized.cloud_light,
            through: &sized.cloud_through,
            size: sized.quarter,
        };
        self.clouds.march(device, encoder, &programs.clouds, &march);
        mark(&mut self.stopwatch, encoder, 3);
        Self::run(encoder, &programs.atmosphere, &sized.atmosphere, Self::groups(targets.size));
        mark(&mut self.stopwatch, encoder, 4);
    }

    /// What the particle sprites draw with (after [`Atmosphere::after`]):
    /// the frame's light as their target, the air, its tables, the light
    /// on surfaces and the exposure.
    pub fn sprite_targets<'a>(&'a self, programs: &'a Programs, targets: &Targets<'a>, white: &'a wgpu::TextureView) -> Option<super::particles::Targets<'a>> {
        let sized = self.sized.as_ref()?;
        Some(super::particles::Targets {
            air: &self.air,
            transmittance: &self.transmittance,
            table_sampler: &programs.table_sampler,
            irradiance: &self.sky.irradiance,
            exposure: &self.exposure,
            lit: &sized.lit,
            depth: targets.depth,
            shadow: targets.shadow,
            compare: targets.compare,
            white,
        })
    }

    /// After the light is complete: its histogram, the local exposure's
    /// grid and the next frame's exposure.
    pub fn expose(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, programs: &Programs, targets: &Targets) {
        let Some(sized) = &self.sized else {
            return;
        };
        encoder.clear_buffer(&self.histogram, HISTOGRAM_RANGE_OFFSET, None);
        encoder.clear_buffer(&sized.grid, 0, None);
        let half = [targets.size[0].div_ceil(2), targets.size[1].div_ceil(2)];
        let half_groups = [half[0].div_ceil(16), half[1].div_ceil(16), 1];
        Self::run(encoder, &programs.histogram, &sized.histogram, half_groups);
        Self::run(encoder, &programs.grid, &sized.grid_fill, half_groups);
        Self::run(encoder, &programs.grid_cells, &sized.grid_cells, Self::groups(sized.cells));
        let adapt = Self::bind(device, &programs.adapt, &[
            (0, wgpu::BindingResource::Buffer(self.air.as_entire_buffer_binding())),
            (10, wgpu::BindingResource::Buffer(self.exposure.as_entire_buffer_binding())),
            (13, wgpu::BindingResource::Buffer(self.histogram.as_entire_buffer_binding())),
        ]);
        Self::run(encoder, &programs.adapt, &adapt, [1, 1, 1]);
    }

    /// The frame's lit picture and a view of it, once the view is sized.
    pub fn lit(&self) -> Option<(&wgpu::Texture, &wgpu::TextureView)> {
        self.sized.as_ref().map(|s| (&s.lit_texture, &s.lit))
    }

    /// Puts the frame's light on the window through the tone curve.
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'static>, programs: &Programs) -> bool {
        let Some(sized) = &self.sized else {
            return false;
        };
        pass.set_pipeline(&programs.grade);
        pass.set_bind_group(0, &sized.grade, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::naga;

    #[test]
    fn the_atmosphere_programs_are_valid_wgsl() {
        for source in [SKY_WGSL, ATMOSPHERE_WGSL, EXPOSURE_WGSL, GRADE_WGSL, WATER_WGSL, super::super::sources::CLOUDS_WGSL, super::super::sources::PARTICLES_WGSL, super::super::sources::TEMPORAL_WGSL] {
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        }
    }
}

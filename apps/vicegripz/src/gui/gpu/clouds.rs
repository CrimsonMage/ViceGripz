//! The timecycle's clouds on the GPU (`clouds.wgsl`): the title's cloud
//! textures (its noise volume, its height profiles, each weather's cloud
//! map pair) uploaded once read, the density field made again when the
//! weather's pair changes, and the march over a quarter-sized grid each
//! frame, between the air's half-sized grid and the frame's atmosphere
//! (`atmosphere.rs`), which joins its result.
//!
//! The four layers' constants and the field's shear are the title's
//! code's (measured in its constant block in a clear weather; no data
//! file holds them for the weathers drawn here).

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui_wgpu::wgpu;

use super::SkyTexture;
use super::device;
use super::program_cache::ProgramCache;

/// The density field's texels across and its slices up the slab.
const FIELD_SIDE: u32 = 256;
const FIELD_SLICES: u32 = 16;
/// The quarter-sized grid's pixel format (as the air's).
const GRID_FORMAT: wgpu::TextureFormat = device::HDR;
/// Floats of the uniforms (`Clouds` of `clouds.wgsl`).
const UNIFORM_FLOATS: usize = 8 * 4 + 4 * LAYER_FLOATS;
const LAYER_FLOATS: usize = 6 * 4;
/// The planet's radius the clouds curve by, metres (the title's, measured;
/// smaller than the air's).
const CLOUD_PLANET_RADIUS: f32 = 346_726.0;
/// The field's shear across the slab's depth, in cloud map repeats.
const FIELD_SHEAR: [f32; 2] = [0.0066, -0.0079];
/// The three noises' frequencies, per metre (4 km, 1 km and 200 m tiles).
const NOISE_FREQUENCIES: [f32; 3] = [0.000_25, 0.001, 0.005];
/// The droplets' diameter the phase is fitted at, micrometres.
const DROPLET_DIAMETER: f32 = 5.0;
/// The noise volume's levels uploaded: its full size to the light
/// march's (level 2).
const NOISE_LEVELS: u32 = 3;

/// One cloud layer's constants (`CloudLayer` of `clouds.wgsl`).
struct Layer {
    /// Amplitudes of the three noises and the density gain, at the
    /// layer's bottom and top.
    low: [f32; 4],
    high: [f32; 4],
    /// The edge ramp, the height offset and scale, the density scale.
    shape: [f32; 4],
    /// The bias at coverage 0 and 1.
    bias: [f32; 2],
    /// The weights of the noises' two channels: the first, the second,
    /// the third.
    weights: [[f32; 2]; 3],
}

/// The title's four layers: a deep cumulus one, a low one, a thin low one
/// and a high thin one.
const LAYERS: [Layer; 4] = [
    Layer { low: [0.5, 0.3, 0.1, 0.5], high: [0.5, 0.3, 0.1, 3.0], shape: [20.0, -0.545, 1.818, 1.0], bias: [-0.5, 0.5], weights: [[1.0, 0.0], [1.0, 0.0], [1.0, 0.0]] },
    Layer { low: [0.3, 0.5, 0.15, 0.5], high: [0.3, 0.5, 0.15, 2.0], shape: [4.0, -0.143, 2.857, 0.25], bias: [-0.3, 0.4], weights: [[1.0, 0.0], [1.0, 0.0], [1.0, 0.0]] },
    Layer { low: [0.5, 0.3, 0.1, 0.1], high: [0.5, 0.3, 0.1, 1.0], shape: [2.0, -0.217, 4.348, 0.1], bias: [-0.4, 0.3], weights: [[1.0, 0.0], [0.7, 0.3], [0.0, 1.0]] },
    Layer { low: [0.1, 0.4, 0.15, 0.0], high: [0.1, 0.4, 0.15, 0.3], shape: [1.333, -5.25, 8.333, 0.05], bias: [-0.3, 0.3], weights: [[0.0, 1.0], [0.0, 1.0], [0.0, 1.0]] },
];

/// The title's cloud textures as read from the dump: the noise volume's
/// levels (four bytes a texel, slices one after another), the height
/// profiles, and every cloud map texture by its name in lower case.
pub struct CloudTextures {
    pub noise_side: u32,
    pub noise: Vec<Vec<u8>>,
    pub profile: SkyTexture,
    pub maps: HashMap<String, SkyTexture>,
}

/// The cloud programs every view shares.
pub struct Programs {
    field: wgpu::ComputePipeline,
    march: wgpu::ComputePipeline,
    /// Wrapping every way, trilinear (the maps and the noise).
    wrap: wgpu::Sampler,
    /// Wrapping across, clamped up the slab (the field).
    field_sampler: wgpu::Sampler,
    /// Clamped to the edge every way (the profiles, as the title reads
    /// them: wrapped, a coverage just above 0 blended in the full
    /// column's profile, so every clear patch had a dense rim).
    clamped: wgpu::Sampler,
    /// The surroundings with the clouds over their sky.
    around: wgpu::ComputePipeline,
}

impl Programs {
    pub fn new(device: &wgpu::Device, programs: &ProgramCache) -> Programs {
        let module = programs.module(device, "clouds", super::sources::CLOUDS_WGSL);
        let linear = wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        };
        Programs {
            field: device::compute(device, programs, &module, "cs_cloud_field"),
            march: device::compute(device, programs, &module, "cs_clouds"),
            around: device::compute(device, programs, &module, "cs_clouds_around"),
            wrap: device.create_sampler(&linear),
            field_sampler: device.create_sampler(&wgpu::SamplerDescriptor { address_mode_w: wgpu::AddressMode::ClampToEdge, ..linear }),
            clamped: device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                ..linear
            }),
        }
    }
}

/// What the march reads from the frame's atmosphere, and writes.
pub struct MarchTargets<'a> {
    pub air: &'a wgpu::Buffer,
    pub transmittance: &'a wgpu::TextureView,
    pub table_sampler: &'a wgpu::Sampler,
    pub irradiance: &'a wgpu::TextureView,
    pub air_light: &'a wgpu::TextureView,
    pub light: &'a wgpu::TextureView,
    pub through: &'a wgpu::TextureView,
    /// The quarter-sized grid's size.
    pub size: [u32; 2],
}

/// What laying the clouds over the surroundings reads, and writes.
pub struct AroundTargets<'a> {
    pub air: &'a wgpu::Buffer,
    pub transmittance: &'a wgpu::TextureView,
    pub table_sampler: &'a wgpu::Sampler,
    pub irradiance: &'a wgpu::TextureView,
    /// The surroundings, and the same with the clouds (as large).
    pub input: &'a wgpu::TextureView,
    pub output: &'a wgpu::TextureView,
    pub size: [u32; 2],
}

/// One view's clouds: the uniforms, the textures and the density field.
pub struct Clouds {
    uniforms: wgpu::Buffer,
    field: wgpu::TextureView,
    noise: wgpu::TextureView,
    profile: wgpu::TextureView,
    maps: [wgpu::TextureView; 2],
    textures: Option<Arc<CloudTextures>>,
    /// The cloud map pair the field was made from (names), if it was.
    /// The map pair and the cover (its bits) the field was made from.
    field_made: Option<([String; 2], u32)>,
    /// The uniforms last written (their bits), for [`Clouds::around_key`].
    written: Vec<u32>,
}

impl Clouds {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Clouds {
        let field = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cloud density field"),
            size: wgpu::Extent3d { width: FIELD_SIDE, height: FIELD_SIDE, depth_or_array_layers: FIELD_SLICES },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let empty = || flat(device, queue, "no cloud texture", 1, 1, &[vec![0; 4]]);
        Clouds {
            uniforms: device.create_buffer(&wgpu::BufferDescriptor { label: Some("clouds"), size: (UNIFORM_FLOATS * 4) as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
            field: field.create_view(&wgpu::TextureViewDescriptor::default()),
            noise: volume(device, queue, "no cloud noise", 1, &[vec![0; 4]]),
            profile: empty(),
            maps: [empty(), empty()],
            textures: None,
            field_made: None,
            written: Vec::new(),
        }
    }

    /// What the clouds laid over the surroundings depend on: the uniforms
    /// and whether the field is made (the clouds do not move with time
    /// yet, so the same key draws the same clouds).
    pub fn around_key(&self) -> (Vec<u32>, bool) {
        (self.written.clone(), self.field_made.is_some())
    }

    /// Lays the clouds over the sky of `targets.input` (the surroundings)
    /// into `targets.output`, as the last frame's field and uniforms give
    /// them.
    pub fn around(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, programs: &Programs, targets: &AroundTargets) {
        use wgpu::BindingResource as R;
        let entries = [
            (0, R::Buffer(targets.air.as_entire_buffer_binding())),
            (1, R::TextureView(targets.transmittance)),
            (3, R::Sampler(targets.table_sampler)),
            (9, R::TextureView(targets.irradiance)),
            (30, R::Buffer(self.uniforms.as_entire_buffer_binding())),
            (31, R::TextureView(&self.field)),
            (32, R::TextureView(&self.noise)),
            (37, R::Sampler(&programs.wrap)),
            (41, R::Sampler(&programs.field_sampler)),
            (42, R::TextureView(targets.input)),
            (43, R::TextureView(targets.output)),
        ];
        let bind = bind(device, &programs.around, &entries);
        run(encoder, &programs.around, &bind, [targets.size[0].div_ceil(8), targets.size[1].div_ceil(8), 1]);
    }

    /// Takes the title's cloud textures (the field is made again).
    pub fn set_textures(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, textures: Arc<CloudTextures>) {
        let levels = &textures.noise[..textures.noise.len().min(NOISE_LEVELS as usize)];
        self.noise = volume(device, queue, "cloud noise", textures.noise_side, levels);
        self.profile = flat(device, queue, "cloud profiles", textures.profile.width, textures.profile.height, &textures.profile.levels[..1]);
        self.textures = Some(textures);
        self.field_made = None;
    }

    /// Before the march: writes the uniforms for the weather's clouds
    /// (`None`: no clouds) and makes the field again where the weather's
    /// cloud map pair changed.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, programs: &Programs, weather: Option<&vg_content::timecycle::Clouds>) {
        let drawn = weather.filter(|_| self.textures.is_some());
        let floats = uniform_floats(drawn);
        queue.write_buffer(&self.uniforms, 0, super::bytes_of(&floats));
        self.written = floats.iter().map(|v| v.to_bits()).collect();
        let Some(weather) = drawn else {
            return;
        };
        let made_from = (weather.maps.clone(), weather.cover.to_bits());
        if self.field_made.as_ref() == Some(&made_from) {
            return;
        }
        let Some(textures) = &self.textures else {
            return;
        };
        for (slot, name) in self.maps.iter_mut().zip(&weather.maps) {
            *slot = match textures.maps.get(&name.to_lowercase()) {
                Some(map) => flat(device, queue, "cloud map", map.width, map.height, &map.levels[..1]),
                None => flat(device, queue, "no cloud map", 1, 1, &[vec![0; 4]]),
            };
        }
        use wgpu::BindingResource as R;
        let target = self.field.clone();
        let entries = [
            (3, R::Sampler(&programs.clamped)),
            (30, R::Buffer(self.uniforms.as_entire_buffer_binding())),
            (33, R::TextureView(&self.profile)),
            (35, R::TextureView(&self.maps[0])),
            (36, R::TextureView(&self.maps[1])),
            (37, R::Sampler(&programs.wrap)),
            (38, R::TextureView(&target)),
        ];
        let bind = bind(device, &programs.field, &entries);
        run(encoder, &programs.field, &bind, [FIELD_SIDE / 8, FIELD_SIDE / 8, FIELD_SLICES]);
        self.field_made = Some(made_from);
    }

    /// Marches the quarter-sized grid's rays (every frame: off, it writes
    /// no cloud).
    pub fn march(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, programs: &Programs, targets: &MarchTargets) {
        use wgpu::BindingResource as R;
        let entries = [
            (0, R::Buffer(targets.air.as_entire_buffer_binding())),
            (1, R::TextureView(targets.transmittance)),
            (3, R::Sampler(targets.table_sampler)),
            (9, R::TextureView(targets.irradiance)),
            (17, R::TextureView(targets.air_light)),
            (30, R::Buffer(self.uniforms.as_entire_buffer_binding())),
            (31, R::TextureView(&self.field)),
            (32, R::TextureView(&self.noise)),
            (37, R::Sampler(&programs.wrap)),
            (39, R::TextureView(targets.light)),
            (40, R::TextureView(targets.through)),
            (41, R::Sampler(&programs.field_sampler)),
        ];
        let bind = bind(device, &programs.march, &entries);
        run(encoder, &programs.march, &bind, [targets.size[0].div_ceil(8), targets.size[1].div_ceil(8), 1]);
    }
}

/// A target of the quarter-sized grid (`size`), written then read.
pub fn grid_target(device: &wgpu::Device, label: &str, size: [u32; 2]) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: GRID_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// The uniforms (`Clouds` of `clouds.wgsl`) for `weather`'s clouds, off
/// for none.
fn uniform_floats(weather: Option<&vg_content::timecycle::Clouds>) -> Vec<f32> {
    let (on, cover, softness, base, top) = weather.map_or((0.0, 0.0, 0.0, 200.0, 1500.0), |w| (1.0, w.cover, w.softness, w.base, w.top));
    let mut floats = vec![base, top, 1.0 / (top - base).max(1.0), CLOUD_PLANET_RADIUS];
    floats.extend([on, cover, softness, 0.0]);
    floats.extend([FIELD_SHEAR[0], FIELD_SHEAR[1], 0.0, 0.0]);
    floats.extend([NOISE_FREQUENCIES[0], NOISE_FREQUENCIES[1], NOISE_FREQUENCIES[2], DROPLET_DIAMETER]);
    // The noises' scrolls: still (the wind does not move the clouds yet).
    floats.extend([0.0; 12]);
    floats.extend([1.0, 0.0, 0.0, 0.0]);
    for layer in &LAYERS {
        floats.extend(layer.low);
        floats.extend(layer.high);
        floats.extend(layer.shape);
        floats.extend([layer.bias[0], layer.bias[1], 0.0, 0.0]);
        floats.extend([layer.weights[0][0], layer.weights[0][1], layer.weights[1][0], layer.weights[1][1]]);
        floats.extend([layer.weights[2][0], layer.weights[2][1], 0.0, 0.0]);
    }
    floats
}

fn bind(device: &wgpu::Device, pipeline: &wgpu::ComputePipeline, entries: &[(u32, wgpu::BindingResource)]) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> = entries.iter().map(|(binding, resource)| wgpu::BindGroupEntry { binding: *binding, resource: resource.clone() }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("clouds"), layout: &pipeline.get_bind_group_layout(0), entries: &entries })
}

fn run(encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, bind: &wgpu::BindGroup, groups: [u32; 3]) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("clouds"), timestamp_writes: None });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind, &[]);
    pass.dispatch_workgroups(groups[0], groups[1], groups[2]);
}

/// A 2D texture of RGBA texels with its levels from the largest.
fn flat(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, width: u32, height: u32, levels: &[Vec<u8>]) -> wgpu::TextureView {
    upload(device, queue, label, [width, height, 1], wgpu::TextureDimension::D2, levels)
}

/// A volume of RGBA texels `side` a side with its levels from the largest.
fn volume(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, side: u32, levels: &[Vec<u8>]) -> wgpu::TextureView {
    upload(device, queue, label, [side, side, side], wgpu::TextureDimension::D3, levels)
}

fn upload(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, size: [u32; 3], dimension: wgpu::TextureDimension, levels: &[Vec<u8>]) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: size[2] },
        mip_level_count: levels.len().max(1) as u32,
        sample_count: 1,
        dimension,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let volume = dimension == wgpu::TextureDimension::D3;
    for (level, texels) in levels.iter().enumerate() {
        let side = |v: u32| (v >> level).max(1);
        let (w, h) = (side(size[0]), side(size[1]));
        let depth = if volume { side(size[2]) } else { 1 };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            texels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: depth },
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uniforms_fill_the_programs_struct() {
        let weather = vg_content::timecycle::Clouds { cover: 0.5, softness: 0.2, base: 400.0, top: 1040.0, maps: Default::default() };
        let floats = uniform_floats(Some(&weather));
        assert_eq!(floats.len(), UNIFORM_FLOATS);
        assert_eq!(floats[..4], [400.0, 1040.0, 1.0 / 640.0, CLOUD_PLANET_RADIUS]);
        assert_eq!(floats[4], 1.0);
        // Off, the program writes no cloud.
        assert_eq!(uniform_floats(None)[4], 0.0);
    }
}

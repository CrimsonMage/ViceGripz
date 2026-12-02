//! A region drawn by the title's own programs into a G-buffer of the
//! title's formats: the pairs' pipelines, each part's raw geometry and
//! material on the GPU, a draw per part and placement, and the targets
//! read back.

use std::collections::HashMap;

use eframe::egui_wgpu::wgpu;

use super::bindings::Shape;
use super::camera::{self, TRANSFORM_SLOT};
use super::emulate::{Feed, Stage};
use super::pipeline::{self, Bound, PairKey, PairPipeline};
use super::resources::{self, HEAP, Shared, Uploaded};

/// One part to draw: its pair, its geometry on the GPU, its material.
pub struct Part {
    pub pair: PairKey,
    pub vertex_block: wgpu::Buffer,
    pub meshlet_group: wgpu::Buffer,
    pub meshlets: u32,
    pub triangles: u32,
    pub material: usize,
}

/// One material on the GPU: its constants, and the key of its texture at
/// each table place (`None` where it has none or the texture is not
/// found).
pub struct Material {
    pub constants: wgpu::Buffer,
    pub textures: Vec<Option<u64>>,
}

/// One draw: a part at a placement (its transforms' slot).
#[derive(Debug, Clone, Copy)]
pub struct Draw {
    pub part: usize,
    pub slot: u32,
}

/// What a frame binds and draws.
pub struct Scene {
    pub parts: Vec<Part>,
    pub materials: Vec<Material>,
    pub textures: HashMap<u64, Uploaded>,
    pub draws: Vec<Draw>,
    pub transforms: wgpu::Buffer,
    pub camera: wgpu::Buffer,
}

/// The G-buffer's targets and the depth.
pub struct Targets {
    pub colour: Vec<(u32, wgpu::Texture)>,
    pub depth: wgpu::Texture,
}

impl Targets {
    /// Targets for the locations the pairs write.
    pub fn new(device: &wgpu::Device, size: [u32; 2], locations: &[u32]) -> Targets {
        let make = |format: wgpu::TextureFormat, label: &str| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        Targets {
            colour: locations.iter().map(|&l| (l, make(pipeline::GBUFFER[l as usize], "title gbuffer"))).collect(),
            depth: make(pipeline::DEPTH, "title depth"),
        }
    }
}

/// The bind groups of one pair, made as they are first wanted.
#[derive(Default)]
struct Groups {
    view_info: Option<wgpu::BindGroup>,
    by_part: HashMap<usize, wgpu::BindGroup>,
    by_material: HashMap<usize, wgpu::BindGroup>,
}

/// The binding resource of a group-0 binding for `part`.
fn part_resource<'a>(bound: &Bound, shared: &'a Shared, scene: &'a Scene, part: &'a Part) -> wgpu::BindingResource<'a> {
    match bound.feed {
        Feed::UserData => shared.user_data.as_entire_binding(),
        Feed::VertexBlock => part.vertex_block.as_entire_binding(),
        Feed::MeshletGroup => part.meshlet_group.as_entire_binding(),
        Feed::Camera => scene.camera.as_entire_binding(),
        Feed::Material => scene.materials[part.material].constants.as_entire_binding(),
        Feed::Transforms => wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &scene.transforms, offset: 0, size: wgpu::BufferSize::new(TRANSFORM_SLOT as u64) }),
        Feed::WordTable => shared.word_table.as_entire_binding(),
        Feed::UvTransforms => shared.uv_transforms.as_entire_binding(),
        Feed::Sampler { words } => wgpu::BindingResource::Sampler(shared.made_sampler(words, matches!(bound.slot.shape, Shape::Sampler { comparison: true }))),
        Feed::DefaultSamplers => wgpu::BindingResource::Sampler(if matches!(bound.slot.shape, Shape::Sampler { comparison: true }) { &shared.default_comparison } else { &shared.default_sampler }),
        _ => match bound.slot.shape {
            Shape::Texture { dimension, depth, .. } => wgpu::BindingResource::TextureView(shared.blank(dimension, depth)),
            // Pairs with storage textures are not drawn (`PairPipeline::unsupported`).
            Shape::StorageTexture { dimension } => wgpu::BindingResource::TextureView(shared.blank(dimension, false)),
            _ => shared.zeros.as_entire_binding(),
        },
    }
}

/// The views of a heap of textures of `dimension` for `material`: element
/// `k` its texture at table place `k`.
fn heap_views<'a>(shared: &'a Shared, scene: &'a Scene, material: &Material, dimension: wgpu::TextureViewDimension) -> Vec<&'a wgpu::TextureView> {
    (0..HEAP)
        .map(|place| {
            let uploaded = material.textures.get(place).copied().flatten().and_then(|key| scene.textures.get(&key));
            let view = match (uploaded, dimension) {
                (Some(u), wgpu::TextureViewDimension::D2) => Some(&u.plain),
                (Some(u), wgpu::TextureViewDimension::D2Array) => Some(&u.layered),
                (Some(u), wgpu::TextureViewDimension::D1) => u.row.as_ref(),
                _ => None,
            };
            view.unwrap_or_else(|| shared.blank(dimension, false))
        })
        .collect()
}

/// The pair's group-1 bind group: each program's `view_info`, the
/// strides of its views by its own binding numbers.
fn view_info_group(device: &wgpu::Device, pair: &PairPipeline) -> wgpu::BindGroup {
    let buffers: Vec<(u32, wgpu::Buffer)> = pair
        .bound
        .iter()
        .filter(|b| b.slot.group == 1)
        .map(|b| {
            let mut strides = vec![0u32; 128];
            for other in pair.bound.iter().filter(|o| o.stage == b.stage && o.slot.group != 1) {
                if let Some(s) = strides.get_mut(other.own_binding as usize) {
                    *s = other.stride;
                }
            }
            let bytes: Vec<u8> = strides.iter().flat_map(|s| s.to_le_bytes()).collect();
            (b.slot.binding, resources::buffer(device, "title view info", &bytes))
        })
        .collect();
    let entries: Vec<wgpu::BindGroupEntry> = buffers.iter().map(|(binding, buffer)| wgpu::BindGroupEntry { binding: *binding, resource: buffer.as_entire_binding() }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("title view info"), layout: &pair.layouts[1], entries: &entries })
}

/// The pair's group-0 bind group for `part`.
fn part_group(device: &wgpu::Device, pair: &PairPipeline, shared: &Shared, scene: &Scene, part: &Part) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> = pair.bound.iter().filter(|b| b.slot.group == 0).map(|b| wgpu::BindGroupEntry { binding: b.slot.binding, resource: part_resource(b, shared, scene, part) }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("title part"), layout: &pair.layouts[0], entries: &entries })
}

/// The pair's group-2 bind group (the heaps) for `material`.
fn material_group(device: &wgpu::Device, pair: &PairPipeline, shared: &Shared, scene: &Scene, material: &Material) -> wgpu::BindGroup {
    let heaps: Vec<(&Bound, Vec<&wgpu::TextureView>)> = pair
        .bound
        .iter()
        .filter(|b| b.slot.group == 2)
        .map(|b| match b.slot.shape {
            Shape::Texture { dimension, .. } => (b, heap_views(shared, scene, material, dimension)),
            _ => (b, Vec::new()),
        })
        .collect();
    let samplers: Vec<&wgpu::Sampler> = vec![&shared.default_sampler; HEAP];
    let comparisons: Vec<&wgpu::Sampler> = vec![&shared.default_comparison; HEAP];
    let zeros: Vec<wgpu::BufferBinding> = (0..HEAP).map(|_| shared.zeros.as_entire_buffer_binding()).collect();
    let entries: Vec<wgpu::BindGroupEntry> = heaps
        .iter()
        .map(|(b, views)| wgpu::BindGroupEntry {
            binding: b.slot.binding,
            resource: match b.slot.shape {
                Shape::Texture { .. } => wgpu::BindingResource::TextureViewArray(views),
                Shape::Sampler { comparison: true } => wgpu::BindingResource::SamplerArray(&comparisons),
                Shape::Sampler { comparison: false } => wgpu::BindingResource::SamplerArray(&samplers),
                _ => wgpu::BindingResource::BufferArray(&zeros),
            },
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("title heaps"), layout: &pair.layouts[2], entries: &entries })
}

/// Records the G-buffer pass: every draw of `scene` whose pair has a
/// pipeline. Returns the triangles drawn.
pub fn encode(device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, pairs: &HashMap<PairKey, PairPipeline>, shared: &Shared, scene: &Scene, targets: &Targets) -> u64 {
    let mut groups: HashMap<PairKey, Groups> = HashMap::new();
    for draw in &scene.draws {
        let part = &scene.parts[draw.part];
        let Some(pair) = pairs.get(&part.pair) else { continue };
        let g = groups.entry(part.pair).or_default();
        if g.view_info.is_none() {
            g.view_info = Some(view_info_group(device, pair));
        }
        g.by_part.entry(draw.part).or_insert_with(|| part_group(device, pair, shared, scene, part));
        g.by_material.entry(part.material).or_insert_with(|| material_group(device, pair, shared, scene, &scene.materials[part.material]));
    }
    let views: Vec<(u32, wgpu::TextureView)> = targets.colour.iter().map(|(l, t)| (*l, t.create_view(&Default::default()))).collect();
    let highest = views.iter().map(|(l, _)| *l).max().unwrap_or(0);
    let attachments: Vec<Option<wgpu::RenderPassColorAttachment>> = (0..=highest)
        .map(|l| {
            views.iter().find(|(v, _)| *v == l).map(|(_, view)| wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })
        })
        .collect();
    let depth = targets.depth.create_view(&Default::default());
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("title gbuffer"),
        color_attachments: &attachments,
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let mut triangles = 0u64;
    let mut current: Option<PairKey> = None;
    for draw in &scene.draws {
        let part = &scene.parts[draw.part];
        let (Some(pair), Some(g)) = (pairs.get(&part.pair), groups.get(&part.pair)) else { continue };
        if current != Some(part.pair) {
            pass.set_pipeline(&pair.pipeline);
            if let Some(view_info) = &g.view_info {
                pass.set_bind_group(1, view_info, &[]);
            }
            current = Some(part.pair);
        }
        let offsets = vec![draw.slot * TRANSFORM_SLOT as u32; pair.dynamic()];
        pass.set_bind_group(0, &g.by_part[&draw.part], &offsets);
        pass.set_bind_group(2, &g.by_material[&part.material], &[]);
        pass.draw_mesh_tasks(part.meshlets, 1, 1);
        triangles += u64::from(part.triangles);
    }
    triangles
}

/// The camera buffer and the transforms of every draw.
pub fn frame_buffers(device: &wgpu::Device, view: &vg_content::raster::Camera, aspect: f32, placements: &[[[f32; 4]; 3]]) -> (wgpu::Buffer, wgpu::Buffer) {
    let camera_buffer = resources::buffer(device, "title camera", &camera::buffer(view, aspect));
    let mut transforms = Vec::with_capacity(placements.len().max(1) * TRANSFORM_SLOT);
    for matrix in placements {
        transforms.extend(camera::transforms(matrix, view.eye));
    }
    transforms.resize(transforms.len().max(TRANSFORM_SLOT), 0);
    (camera_buffer, resources::buffer(device, "title transforms", &transforms))
}

/// A target's texels read back, as RGBA8 (half floats mapped from -1..1
/// to 0..255 in red and green).
pub fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Result<vg_content::pixels::Image, String> {
    let (width, height) = (texture.width(), texture.height());
    let texel = texture.format().block_copy_size(None).unwrap_or(4);
    let row = (width * texel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("title read back"), size: u64::from(row * height), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(height) } },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
    let data = buffer.slice(..).get_mapped_range().map_err(|e| format!("{e:?}"))?;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let line = &data[(y * row) as usize..(y * row + width * texel) as usize];
        for texel_bytes in line.chunks(texel as usize) {
            rgba.extend(match texel {
                4 => [texel_bytes[0], texel_bytes[1], texel_bytes[2], 255],
                _ => {
                    let half = |at: usize| f16_to_f32(u16::from_le_bytes([texel_bytes[at], texel_bytes[at + 1]]));
                    let byte = |v: f32| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                    [byte(half(0)), byte(half(2)), 128, 255]
                }
            });
        }
    }
    Ok(vg_content::pixels::Image { width, height, rgba })
}

/// A half float's value.
fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);
    match exponent {
        0 => sign * mantissa * 2f32.powi(-24),
        31 => sign * f32::INFINITY,
        e => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(e - 15),
    }
}

/// The stage a draw's binding is seen by, for the report.
pub fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Mesh => "mesh",
        Stage::Pixel => "pixel",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn half_floats_read() {
        assert_eq!(super::f16_to_f32(0x3c00), 1.0);
        assert_eq!(super::f16_to_f32(0xc000), -2.0);
        assert_eq!(super::f16_to_f32(0x3800), 0.5);
        assert_eq!(super::f16_to_f32(0), 0.0);
    }
}

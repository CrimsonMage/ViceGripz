//! A view's frame on the GPU: uploads, its targets, the passes, and the
//! picture put on the window. egui-wgpu calls the callback's `prepare`
//! before it paints the window (our passes go into its encoder) and its
//! `paint` while it does (the picture, over the backdrop egui painted).

use std::sync::{Arc, Mutex};
use std::sync::atomic::Ordering;

use eframe::egui;
use eframe::egui_wgpu::{self, wgpu};
use wgpu::util::DeviceExt as _;
use vg_content::look::{Family, tint};
use vg_content::pixels::Image;

use super::device::{self, Pass, Shared};
use super::{CpuModel, FLAT_VERTEX, Frame, Gpu, GpuModel, GpuTexture, INSTANCE, Part, STUDIO, UPLOAD_PER_FRAME, UPLOAD_TIME, bytes_of, coverage_mips, cuts_holes};

/// One part of a model drawn for a run of instances: the model, the
/// part's number, the instances, the textures bound and the flags.
#[derive(Clone, Copy)]
struct Draw {
    key: u64,
    part: usize,
    first: u32,
    count: u32,
    ids: [u64; 6],
    flags: u32,
}

/// The targets and buffers of one view.
pub struct ViewTargets {
    size: [u32; 2],
    colour: wgpu::TextureView,
    resolved: wgpu::TextureView,
    depth: wgpu::TextureView,
    composite: wgpu::BindGroup,
    frame: wgpu::Buffer,
    frame_bind: wgpu::BindGroup,
    instances: wgpu::Buffer,
}

fn target(device: &wgpu::Device, label: &str, size: [u32; 2], format: wgpu::TextureFormat, samples: u32, usage: wgpu::TextureUsages) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn instance_buffer(device: &wgpu::Device, bytes: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("instances"),
        size: bytes.max(device::INSTANCE_BYTES * 64),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl ViewTargets {
    fn new(device: &wgpu::Device, shared: &Shared, size: [u32; 2]) -> ViewTargets {
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let colour = target(device, "view colour", size, device::HDR, device::SAMPLES, attachment);
        let resolved = target(device, "view resolved", size, device::HDR, 1, attachment | wgpu::TextureUsages::TEXTURE_BINDING);
        let depth = target(device, "view depth", size, device::DEPTH, device::SAMPLES, attachment);
        let composite = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite"),
            layout: &shared.composite_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&resolved) }],
        });
        let frame = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size: device::FRAME_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &shared.frame_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: frame.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&shared.sampler) },
            ],
        });
        ViewTargets { size, colour, resolved, depth, composite, frame, frame_bind, instances: instance_buffer(device, 0) }
    }
}

/// A part's values for the program (`PartUniforms`).
fn part_bytes(tint: [f32; 4], family: u32, flags: u32, pass: u32, wire: u32) -> [u8; device::PART_BYTES as usize] {
    let mut out = [0u8; device::PART_BYTES as usize];
    for (k, v) in tint.iter().enumerate() {
        out[4 * k..4 * k + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (k, v) in [family, flags, pass, wire].iter().enumerate() {
        out[16 + 4 * k..20 + 4 * k].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// The frame's values for the program (`FrameUniforms`): the matrix in
/// columns with its depth reversed (1 near, 0 far: the depth row becomes
/// w minus depth), the eye, the sun, the switches.
fn frame_bytes(frame: &Frame, studio: bool, lights: bool, dirt: f32) -> Vec<u8> {
    let m = frame.clip;
    let reversed = [m[0], m[1], std::array::from_fn(|c| m[3][c] - m[2][c]), m[3]];
    let sun = vg_content::raster::SUN;
    let length = (sun[0] * sun[0] + sun[1] * sun[1] + sun[2] * sun[2]).sqrt();
    let mut floats: Vec<f32> = (0..4).flat_map(|c| (0..4).map(move |r| reversed[r][c])).collect();
    floats.extend([frame.eye[0], frame.eye[1], frame.eye[2], 1.0]);
    floats.extend([sun[0] / length, sun[1] / length, sun[2] / length, 0.0]);
    floats.extend([f32::from(u8::from(studio)), f32::from(u8::from(lights)), dirt, f32::from(u8::from(frame.flat))]);
    bytes_of(&floats).to_vec()
}

impl Gpu {
    fn upload_texture(device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &Shared, image: &Image) -> wgpu::TextureView {
        let (width, height) = (image.width.max(1), image.height.max(1));
        let levels = 32 - width.max(height).leading_zeros();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("material"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let write = |level: u32, image: &Image| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &image.rgba,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * image.width), rows_per_image: Some(image.height) },
                wgpu::Extent3d { width: image.width, height: image.height, depth_or_array_layers: 1 },
            );
        };
        write(0, image);
        if cuts_holes(image) {
            for (n, mip) in coverage_mips(image).iter().enumerate().take(levels as usize - 1) {
                write(n as u32 + 1, mip);
            }
        } else {
            shared.make_mips(device, encoder, &texture);
        }
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    }

    fn upload_model(device: &wgpu::Device, model: &CpuModel) -> GpuModel {
        let buffer = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| {
            // An empty model still gets a buffer the size of a vertex.
            let contents = if contents.is_empty() { &[0u8; 64][..] } else { contents };
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage })
        };
        GpuModel {
            stride: model.stride,
            vertices: buffer("vertices", bytes_of(&model.vertices), wgpu::BufferUsages::VERTEX),
            indices: buffer("indices", bytes_of(&model.indices), wgpu::BufferUsages::INDEX),
            parts: model.parts.clone(),
            bytes: model.bytes(),
        }
    }

    /// Moves waiting models and textures to the GPU, a bounded amount.
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &Shared) {
        let mut budget = UPLOAD_PER_FRAME as isize;
        let started = std::time::Instant::now();
        let time_left = || started.elapsed() < UPLOAD_TIME;
        while budget > 0 && time_left() && !self.waiting_textures.is_empty() {
            let (id, image) = self.waiting_textures.remove(0);
            let bytes = image.rgba.len() * 4 / 3;
            budget -= bytes as isize;
            crate::gui::frames::uploaded(bytes);
            let view = Self::upload_texture(device, queue, encoder, shared, &image);
            self.texture_bytes += bytes;
            if let Some(old) = self.textures.insert(id, GpuTexture { view, bytes }) {
                self.texture_bytes -= old.bytes;
                self.materials.clear();
            }
        }
        while budget > 0 && time_left() && !self.waiting_models.is_empty() {
            let (key, model) = self.waiting_models.remove(0);
            budget -= model.bytes() as isize;
            crate::gui::frames::uploaded(model.bytes());
            let model = Self::upload_model(device, &model);
            self.model_bytes += model.bytes;
            if let Some(old) = self.models.insert(key, model) {
                self.model_bytes -= old.bytes;
            }
        }
    }

    /// The textures a part is drawn with, by the ids of those on the GPU
    /// (0 where none is bound), and its flags for the program.
    fn bound(&self, part: &Part, frame: &Frame, studio: bool) -> ([u64; 6], u32) {
        let on = |id: Option<u64>| id.filter(|_| frame.textured && !frame.wire).filter(|id| self.textures.contains_key(id));
        let look = &part.look;
        let colour = on(look.colour);
        let (layer, dirt) = if colour.is_some() { (on(look.layer), on(look.dirt)) } else { (None, None) };
        let (normal, specular, emissive) = if studio { (on(look.normal), on(look.specular), on(look.emissive)) } else { (None, None, None) };
        let ids = [colour, layer, dirt, normal, specular, emissive];
        let flags = ids.iter().enumerate().fold(0u32, |f, (bit, id)| f | (u32::from(id.is_some()) << bit));
        (ids.map(|id| id.unwrap_or(0)), flags)
    }

    /// Makes the bind group of the textures `ids` if it is not made yet.
    fn material(&mut self, device: &wgpu::Device, shared: &Shared, ids: [u64; 6]) {
        if self.materials.contains_key(&ids) {
            return;
        }
        if self.materials.len() > 8192 {
            self.materials.clear();
        }
        let views: Vec<&wgpu::TextureView> = ids.iter().map(|id| self.textures.get(id).map_or(&shared.blank, |t| &t.view)).collect();
        let entries: Vec<wgpu::BindGroupEntry> =
            views.iter().enumerate().map(|(k, view)| wgpu::BindGroupEntry { binding: k as u32, resource: wgpu::BindingResource::TextureView(view) }).collect();
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("material"), layout: &shared.material_layout, entries: &entries });
        self.materials.insert(ids, bind);
    }

    /// The tint a part is drawn with: (rgb, whether it applies).
    fn tint(&self, part: &Part, frame: &Frame) -> [f32; 4] {
        if frame.wire {
            return [0.12, 0.12, 0.12, 0.0];
        }
        if part.look.tint != tint::NONE {
            let [r, g, b] = self.shading.tints[usize::from(part.look.tint).min(tint::COUNT - 1)];
            return [r, g, b, 1.0];
        }
        [0.78, 0.78, 0.78, 0.0]
    }

    /// What `frame` draws, part by part: the solid parts (and hair's solid
    /// pass), and the blended ones farthest first.
    fn plan(&self, frame: &Frame, studio: bool) -> (Vec<Draw>, Vec<Draw>) {
        let mut solid = Vec::new();
        let mut blended: Vec<(f32, Draw)> = Vec::new();
        for &(key, first, count) in &frame.draws {
            let Some(model) = self.models.get(&key) else {
                continue;
            };
            for (n, part) in model.parts.iter().enumerate() {
                let (ids, flags) = self.bound(part, frame, studio);
                let draw = Draw { key, part: n, first, count, ids, flags };
                if studio && part.look.family.blended() {
                    let row = |r: usize| &frame.instances[first as usize * INSTANCE + r * 4..][..4];
                    let at: [f32; 3] = std::array::from_fn(|r| {
                        let m = row(r);
                        m[0] * part.centre[0] + m[1] * part.centre[1] + m[2] * part.centre[2] + m[3]
                    });
                    blended.push(((0..3).map(|i| (at[i] - frame.eye[i]).powi(2)).sum::<f32>(), draw));
                    if part.look.family != Family::Hair {
                        continue;
                    }
                }
                solid.push(draw);
            }
        }
        // The farthest first; a long list is drawn as it comes (sorting it
        // each frame would cost more than it shows).
        if blended.len() <= 4096 {
            blended.sort_by(|a, b| b.0.total_cmp(&a.0));
        }
        (solid, blended.into_iter().map(|(_, d)| d).collect())
    }

    /// Records `draws` into `pass` as `kind`; the triangles drawn.
    fn record(&self, pass: &mut wgpu::RenderPass, shared: &Shared, frame: &Frame, draws: &[Draw], kind: Pass) -> u64 {
        let mut triangles = 0;
        let mut bound_model = None;
        for d in draws {
            let Some(model) = self.models.get(&d.key) else {
                continue;
            };
            let part = &model.parts[d.part];
            let points = model.stride == FLAT_VERTEX;
            // A model of points alone has no normals: always drawn flat.
            let kind = if frame.wire { Pass::Wire } else if frame.flat || points { Pass::Flat } else { kind };
            let pipelines = if points { &shared.points } else { &shared.full };
            pass.set_pipeline(pipelines.get(kind));
            if bound_model != Some(d.key) {
                pass.set_vertex_buffer(0, model.vertices.slice(..));
                pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint32);
                bound_model = Some(d.key);
            }
            if let Some(bind) = self.materials.get(&d.ids) {
                pass.set_bind_group(1, bind, &[]);
            }
            let values = part_bytes(self.tint(part, frame), part.look.family as u32, d.flags, u32::from(kind == Pass::Blended), u32::from(frame.wire));
            pass.set_immediates(0, &values);
            pass.draw_indexed(part.first..part.first + part.count, 0, d.first..d.first + d.count);
            triangles += u64::from(part.count / 3) * u64::from(d.count);
        }
        triangles
    }

    /// Draws `frame` into the view's targets: the solid parts, then the
    /// blended ones farthest first. The triangles and instances drawn.
    fn encode(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame) -> (u64, u64) {
        let studio = STUDIO.load(Ordering::Relaxed) && !frame.flat && !frame.wire;
        let (solid, blended) = self.plan(frame, studio);
        // The bind groups, made before the pass borrows them.
        for d in solid.iter().chain(&blended) {
            self.material(device, shared, d.ids);
        }
        let Some(view) = &self.view else {
            return (0, 0);
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("view"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view.colour,
                depth_slice: None,
                resolve_target: Some(&view.resolved),
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Discard },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &view.frame_bind, &[]);
        pass.set_vertex_buffer(1, view.instances.slice(..));
        let triangles = self.record(&mut pass, shared, frame, &solid, Pass::Opaque) + self.record(&mut pass, shared, frame, &blended, Pass::Blended);
        let instances = frame.draws.iter().filter(|(key, ..)| self.models.contains_key(key)).map(|&(_, _, count)| u64::from(count)).sum();
        (triangles, instances)
    }

    /// Uploads what waits, sizes the targets to `size` pixels and draws
    /// `frame` into them.
    fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, size: [u32; 2]) {
        // `VG_SHADING=simple` starts with the plain path (to measure it).
        static FROM_ENV: std::sync::Once = std::sync::Once::new();
        FROM_ENV.call_once(|| {
            if std::env::var("VG_SHADING").is_ok_and(|v| v == "simple") {
                STUDIO.store(false, Ordering::Relaxed);
            }
        });
        if self.clear {
            self.drop_all();
        }
        let started = std::time::Instant::now();
        self.drop_evicted();
        self.upload(device, queue, encoder, shared);
        crate::gui::frames::note(crate::gui::frames::Part::Upload, started);
        let started = std::time::Instant::now();
        if self.view.as_ref().is_none_or(|v| v.size != size) {
            let instances = self.view.take().map(|v| v.instances);
            let mut view = ViewTargets::new(device, shared, size);
            if let Some(instances) = instances {
                view.instances = instances;
            }
            self.view = Some(view);
        }
        let Some(view) = &mut self.view else {
            return;
        };
        let studio = STUDIO.load(Ordering::Relaxed) && !frame.flat && !frame.wire;
        queue.write_buffer(&view.frame, 0, &frame_bytes(frame, studio, self.shading.lights, self.shading.dirt));
        let bytes = bytes_of(&frame.instances);
        if bytes.len() as u64 > view.instances.size() {
            view.instances = instance_buffer(device, (bytes.len() as u64).next_power_of_two());
        }
        if !bytes.is_empty() {
            queue.write_buffer(&view.instances, 0, bytes);
        }
        self.drawn = self.encode(device, encoder, shared, frame);
        crate::gui::frames::note(crate::gui::frames::Part::Draw, started);
    }
}

/// The callback that draws one view's frame.
pub struct ViewCallback {
    pub gpu: Arc<Mutex<Gpu>>,
    pub frame: Frame,
    /// The view's size in points.
    pub size: egui::Vec2,
}

impl egui_wgpu::CallbackTrait for ViewCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let (Some(shared), Ok(mut gpu)) = (resources.get::<Shared>(), self.gpu.lock()) else {
            return Vec::new();
        };
        let size = [
            ((self.size.x * screen.pixels_per_point).round() as u32).clamp(1, 8192),
            ((self.size.y * screen.pixels_per_point).round() as u32).clamp(1, 8192),
        ];
        gpu.prepare(device, queue, encoder, shared, &self.frame, size);
        Vec::new()
    }

    fn paint(&self, _info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let (Some(shared), Ok(gpu)) = (resources.get::<Shared>(), self.gpu.lock()) else {
            return;
        };
        if let Some(view) = &gpu.view {
            pass.set_pipeline(&shared.composite);
            pass.set_bind_group(0, &view.composite, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

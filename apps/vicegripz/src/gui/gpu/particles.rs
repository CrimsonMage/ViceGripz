//! The title's ptx sprite renderer (`particles.wgsl`) for the points the
//! CPU simulation writes (`crate::ptx`, handed over in
//! [`super::Frame::particles`]): ordered within each batch by its rule's
//! sort mode ([`crate::ptx::point::SortMode`]),
//! the farthest batch first, packed into a storage buffer and drawn as
//! quads pulled from it, one draw per batch, into the timecycle's exposed
//! light after the atmosphere (`atmosphere.rs`), before its exposure is
//! metered. Without the timecycle's atmosphere nothing is drawn.
//!
//! A batch's texture is chosen from its particle rule's slots by what is
//! there (`look_of`): the colour texture, else the shape atlas read
//! through the colour ramp (fire), else the alpha atlas (smoke whose
//! colour texture is in no database), else the emissive sprite (embers).
//! A colour texture with an alpha atlas beside it takes its alpha, and
//! its flipbook's frames, from the atlas: the exhausts' smoke names the
//! title's 4 by 4 white stand-in as its colour, and read alone that draws
//! each puff as an opaque square. An atlas of one channel (BC4) gives its
//! red, one of four (BC7) its alpha.
//! Distortion-only sprites (heat haze) are not drawn, nor are rules whose
//! only texture is that 4 by 4 stand-in (`draws_a_picture`: the glows
//! that carry a light). The textures come
//! from the world's feeder ([`super::Gpu::add_sprite_texture`]); a batch
//! waits until the one it reads is there.

use std::collections::HashMap;
use std::time::Instant;

use eframe::egui_wgpu::wgpu;
use vg_content::pixels::Image;

use super::program_cache::ProgramCache;
use super::upload::{self, PlainTexture};
use crate::ptx::point::{Batch, BlendMode, DrawList, Lighting, Point};

mod clock;

/// The renderer's source, after the shared air (`sources.rs`).
pub use super::sources::PARTICLES_WGSL;

/// Bytes of a packed point (`SpritePoint` of `particles.wgsl`).
const POINT_BYTES: u64 = 96;
/// Bytes of the frame's sprite view (`SpriteView`).
const VIEW_BYTES: u64 = 48;
/// What an emissive brightness of 1 is, in cd/m². Read: the title's
/// sprite pixel program sends texture x colour x the point's emissive
/// (the draw-batch program's random pick between the rule's emissive
/// keys, unscaled) x two per-draw factors found 1 in every captured draw,
/// times the second word of the lux compression record (1/lux), which the
/// composite multiplies back by lux: one unit of the title's lit light per
/// unit of emissive, and the timecycle's `particle_emissive_intensity_mult`
/// is 1 in every cycle at every hour. That the title's lit light is in
/// cd/m², as ours, is inferred from its sky (thousands by day, as ours).
const EMISSIVE_NITS: f32 = 1.0;
/// The depth gap soft sprites fade over (metres). (inferred: the title's
/// constants are per effect, feed 50 §3.4.3, and not read)
const SOFT_RANGE: f32 = 0.5;
/// The distance from the eye sprites have faded in by (metres; they start
/// at half of it). (inferred)
const NEAR_FADE: f32 = 0.5;

// The flags of a packed point (`particles.wgsl`'s `FLAG_`, `TEXTURE_`).
const LIGHTING_TRANSLUCENT: u32 = 1;
const LIGHTING_EMISSIVE: u32 = 2;
const FLAG_ADDITIVE: u32 = 4;
const FLAG_SOFT: u32 = 8;
const TEXTURE_SHIFT: u32 = 4;
const FLAG_ALPHA_ATLAS: u32 = 128;
const FLAG_ALPHA_RED: u32 = 256;

/// How a batch's texture is read (`particles.wgsl`'s `TEXTURE_`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Colour = 0,
    ShapeRamp = 1,
    Alpha = 2,
    Emissive = 3,
}

/// Texture slots of a particle rule (`TEXTURE_SLOT_ROLES`).
const SLOT_COLOUR: usize = 0;
const SLOT_EMISSIVE: usize = 5;
const SLOT_SHAPE: usize = 6;
const SLOT_RAMP: usize = 7;
const SLOT_ALPHA: usize = 9;

/// The slots a batch may read, the feeder's to fetch.
pub const SPRITE_SLOTS: [usize; 5] = [SLOT_COLOUR, SLOT_EMISSIVE, SLOT_SHAPE, SLOT_RAMP, SLOT_ALPHA];

/// A particle texture as read: plain mips, or pixels.
pub enum SpriteImage {
    Plain(PlainTexture),
    Rgba(Image),
}

/// Where a texture stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// No id, or one that could not be read.
    Absent,
    /// Asked for, not there yet.
    Waiting,
    Ready,
}

/// A batch's choice: the texture it reads, its ramp, the alpha atlas
/// under its colour, how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Look {
    texture: u64,
    ramp: Option<u64>,
    alpha: Option<u64>,
    mode: Mode,
}

/// The look of `batch` by where its textures stand; `None` while the one
/// it would read is on its way, or where it has none it can draw.
fn look_of(batch: &Batch, slot: impl Fn(u64) -> Slot) -> Option<Look> {
    let slot = |id: u64| if id == 0 { Slot::Absent } else { slot(id) };
    let ids = &batch.textures;
    let order = [(SLOT_COLOUR, Mode::Colour), (SLOT_SHAPE, Mode::ShapeRamp), (SLOT_ALPHA, Mode::Alpha), (SLOT_EMISSIVE, Mode::Emissive)];
    for (index, mode) in order {
        let texture = ids[index];
        let partner = match mode {
            Mode::ShapeRamp => ids[SLOT_RAMP],
            Mode::Colour => ids[SLOT_ALPHA],
            Mode::Alpha | Mode::Emissive => 0,
        };
        match slot(texture) {
            Slot::Absent => continue,
            Slot::Waiting => return None,
            Slot::Ready => {
                let partner = match slot(partner) {
                    Slot::Waiting => return None,
                    Slot::Ready => Some(partner),
                    Slot::Absent => None,
                };
                let (ramp, alpha) = if mode == Mode::ShapeRamp { (partner, None) } else { (None, partner) };
                return Some(Look { texture, ramp, alpha, mode });
            }
        }
    }
    None
}

/// The side, in texels, a colour texture is no picture at or under.
const STAND_IN_SIDE: u32 = 4;

/// Whether `batch` drawn with `look` (its texture `size` texels) has a
/// picture to draw. A rule whose only texture is a colour of 4 by 4
/// texels names the title's white stand-in and nothing else: 110 of the
/// library's 245 rules with a light are such (the nitrous flame's, fires'
/// and explosions' glows), and drawn they are bare squares metres wide,
/// so their sprites are not drawn; what they carry is their light
/// (`ptxu_Light`, which the simulation does not play yet). (inferred: no
/// recorded frame shows these draws; the rest of the white stand-in's
/// rules read it under an alpha atlas)
fn draws_a_picture(batch: &Batch, look: &Look, size: [u32; 2]) -> bool {
    let alone = look.mode == Mode::Colour && look.alpha.is_none() && batch.textures.iter().enumerate().all(|(slot, id)| slot == SLOT_COLOUR || *id == 0);
    !(alone && size[0] <= STAND_IN_SIDE && size[1] <= STAND_IN_SIDE)
}

/// The flags of a point of `batch` drawn with `look`; `single` says
/// whether a texture has one channel.
fn flags(batch: &Batch, look: &Look, single: impl Fn(u64) -> bool) -> u32 {
    let lighting = match batch.lighting {
        Lighting::Lit => 0,
        Lighting::Translucent => LIGHTING_TRANSLUCENT,
        Lighting::Emissive => LIGHTING_EMISSIVE,
    };
    let additive = if batch.blend == BlendMode::Additive { FLAG_ADDITIVE } else { 0 };
    let soft = if batch.soft { FLAG_SOFT } else { 0 };
    let atlas = if look.alpha.is_some() { FLAG_ALPHA_ATLAS } else { 0 };
    let red = if single(look.alpha.unwrap_or(look.texture)) { FLAG_ALPHA_RED } else { 0 };
    lighting | additive | soft | atlas | red | ((look.mode as u32) << TEXTURE_SHIFT)
}

/// `point` packed as `SpritePoint`, with its grid and flags.
fn pack(point: &Point, grid: (u32, u32), flags: u32, out: &mut Vec<u32>) {
    let floats = [
        point.position[0],
        point.position[1],
        point.position[2],
        point.rotation,
        point.colour[0],
        point.colour[1],
        point.colour[2],
        point.colour[3],
        point.extents[0],
        point.extents[1],
        point.extents[2],
        point.extents[3],
        point.direction[0],
        point.direction[1],
        point.direction[2],
        point.stretch,
        point.frame_a as f32,
        point.frame_b as f32,
        point.frame_blend,
        point.emissive,
    ];
    out.extend(floats.map(f32::to_bits));
    out.extend([grid.0, grid.1, flags, 0]);
}

/// The programs every view shares.
pub struct Programs {
    pipeline: wgpu::RenderPipeline,
    /// Trilinear, clamped.
    sampler: wgpu::Sampler,
}

impl Programs {
    pub fn new(device: &wgpu::Device, programs: &ProgramCache) -> Programs {
        let module = programs.module(device, "particles", PARTICLES_WGSL);
        let blend = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
        let target = wgpu::ColorTargetState { format: super::device::HDR, blend: Some(wgpu::BlendState { color: blend, alpha: blend }), write_mask: wgpu::ColorWrites::COLOR };
        let pipeline = programs.render(device, &wgpu::RenderPipelineDescriptor {
            label: Some("particles"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_sprite"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_sprite"), compilation_options: Default::default(), targets: &[Some(target)] }),
            multiview_mask: None,
            cache: programs.cache(),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Programs { pipeline, sampler }
    }
}

/// A particle texture on the GPU: its view (colour through sRGB), size
/// and whether it has one channel.
struct SpriteTexture {
    view: wgpu::TextureView,
    size: [u32; 2],
    single: bool,
}

/// What the sprites draw into and read, from the atmosphere
/// (`Atmosphere::lit_targets`) and the view.
pub struct Targets<'a> {
    pub air: &'a wgpu::Buffer,
    pub transmittance: &'a wgpu::TextureView,
    pub table_sampler: &'a wgpu::Sampler,
    pub irradiance: &'a wgpu::TextureView,
    pub exposure: &'a wgpu::Buffer,
    /// The exposed light the sprites are drawn over.
    pub lit: &'a wgpu::TextureView,
    /// The scene's depth (many-sampled, reversed).
    pub depth: &'a wgpu::TextureView,
    /// The sun's shadow cascades and their comparison sampler.
    pub shadow: &'a wgpu::TextureView,
    pub compare: &'a wgpu::Sampler,
    /// A white texel: the ramp of a batch that has none.
    pub white: &'a wgpu::TextureView,
}

/// The frame bind group and what it was made from.
struct Bound {
    lit: wgpu::TextureView,
    depth: wgpu::TextureView,
    shadow: wgpu::TextureView,
    points: wgpu::Buffer,
    group: wgpu::BindGroup,
}

/// One view's sprites: their textures, buffers and bind groups.
#[derive(Default)]
pub struct Particles {
    /// Textures waiting to be uploaded (`None`: could not be read).
    waiting: Vec<(u64, Option<SpriteImage>)>,
    known: HashMap<u64, Option<SpriteTexture>>,
    /// Bind groups by (texture, ramp, alpha atlas) ids.
    groups: HashMap<Group, wgpu::BindGroup>,
    points: Option<wgpu::Buffer>,
    view: Option<wgpu::Buffer>,
    bound: Option<Bound>,
    clock: Option<clock::Clock>,
    packed: Vec<u32>,
}

/// A bind group's texture ids: texture, ramp, alpha atlas (0: none).
type Group = (u64, u64, u64);

/// One batch's run of the packed points.
struct Run {
    first: u32,
    count: u32,
    group: Group,
}

impl Particles {
    /// Has texture `id` drawn with from the next frame (`None`: it could
    /// not be read, so batches choose another).
    pub fn add_texture(&mut self, id: u64, image: Option<SpriteImage>) {
        self.waiting.push((id, image));
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        for (id, image) in std::mem::take(&mut self.waiting) {
            let texture = image.and_then(|image| upload_sprite(device, queue, &image));
            self.known.insert(id, texture);
        }
    }

    fn slot(&self, id: u64) -> Slot {
        match self.known.get(&id) {
            _ if id == 0 => Slot::Absent,
            Some(Some(_)) => Slot::Ready,
            Some(None) => Slot::Absent,
            None => Slot::Waiting,
        }
    }

    /// The points of `list`, sorted and packed per batch, and the runs to
    /// draw (the farthest batch first).
    fn pack_runs(&mut self, list: &DrawList, eye: [f32; 3], forward: [f32; 3]) -> Vec<Run> {
        let by_batch = sorted_by_batch(list, eye);
        let depth = |n: usize| (0..3).map(|k| (list.points[n].position[k] - eye[k]) * forward[k]).sum::<f32>();
        let mut order: Vec<(f32, usize)> = Vec::new();
        for (batch, points) in by_batch.iter().enumerate() {
            let farthest = points.iter().map(|&(_, n)| depth(n)).reduce(f32::max);
            if let Some(farthest) = farthest {
                order.push((farthest, batch));
            }
        }
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.packed.clear();
        let mut runs = Vec::new();
        for (_, batch_number) in order {
            let batch = &list.batches[batch_number];
            let Some(look) = look_of(batch, |id| self.slot(id)) else {
                continue;
            };
            let Some(Some(texture)) = self.known.get(&look.texture) else {
                continue;
            };
            if !draws_a_picture(batch, &look, texture.size) {
                continue;
            }
            let frames = look.alpha.and_then(|id| self.known.get(&id)).and_then(Option::as_ref).unwrap_or(texture);
            let grid = crate::ptx::rules::flipbook_grid(batch.frame_count, frames.size[0], frames.size[1]);
            let first = (self.packed.len() as u64 * 4 / POINT_BYTES) as u32;
            let flags = flags(batch, &look, |id| self.known.get(&id).and_then(Option::as_ref).is_some_and(|t| t.single));
            for &(_, n) in &by_batch[batch_number] {
                pack(&list.points[n], grid, flags, &mut self.packed);
            }
            let count = by_batch[batch_number].len() as u32;
            runs.push(Run { first, count, group: (look.texture, look.ramp.unwrap_or(0), look.alpha.unwrap_or(0)) });
        }
        runs
    }

    /// The bind group of textures `(texture, ramp, alpha atlas)`, made
    /// where missing.
    fn ensure_group(&mut self, device: &wgpu::Device, programs: &Programs, ids: Group, white: &wgpu::TextureView) {
        if self.groups.contains_key(&ids) {
            return;
        }
        let view = |id: u64| self.known.get(&id).and_then(Option::as_ref).map_or(white, |t| &t.view);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sprite textures"),
            layout: &programs.pipeline.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view(ids.0)) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view(ids.1)) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&programs.sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(view(ids.2)) },
            ],
        });
        self.groups.insert(ids, group);
    }

    /// The points buffer, grown to hold `bytes`.
    fn ensure_points(&mut self, device: &wgpu::Device, bytes: u64) -> wgpu::Buffer {
        if let Some(buffer) = self.points.as_ref().filter(|b| b.size() >= bytes) {
            return buffer.clone();
        }
        let size = bytes.next_power_of_two().max(POINT_BYTES * 256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("sprite points"), size, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        self.points = Some(buffer.clone());
        buffer
    }

    /// The frame bind group for `targets` and `points`, made again where
    /// any changed.
    fn frame_group(&mut self, device: &wgpu::Device, programs: &Programs, targets: &Targets, points: &wgpu::Buffer) -> wgpu::BindGroup {
        if let Some(bound) = self.bound.as_ref().filter(|b| &b.lit == targets.lit && &b.depth == targets.depth && &b.shadow == targets.shadow && &b.points == points) {
            return bound.group.clone();
        }
        let view = self.view.get_or_insert_with(|| device.create_buffer(&wgpu::BufferDescriptor { label: Some("sprite view"), size: VIEW_BYTES, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }));
        use wgpu::BindingResource as R;
        let entries = [
            (0, R::Buffer(targets.air.as_entire_buffer_binding())),
            (1, R::TextureView(targets.transmittance)),
            (3, R::Sampler(targets.table_sampler)),
            (5, R::TextureView(targets.depth)),
            (6, R::TextureView(targets.shadow)),
            (7, R::Sampler(targets.compare)),
            (9, R::TextureView(targets.irradiance)),
            (10, R::Buffer(targets.exposure.as_entire_buffer_binding())),
            (30, R::Buffer(points.as_entire_buffer_binding())),
            (31, R::Buffer(view.as_entire_buffer_binding())),
        ];
        let entries: Vec<wgpu::BindGroupEntry> = entries.into_iter().map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource }).collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("sprites"), layout: &programs.pipeline.get_bind_group_layout(0), entries: &entries });
        self.bound = Some(Bound { lit: targets.lit.clone(), depth: targets.depth.clone(), shadow: targets.shadow.clone(), points: points.clone(), group: group.clone() });
        group
    }

    /// Draws `frame`'s points over `targets.lit`.
    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, programs: &Programs, targets: &Targets, frame: &super::Frame) {
        let clock = self.clock.get_or_insert_with(|| clock::Clock::new(device, queue));
        clock.collect();
        self.upload(device, queue);
        let Some(list) = frame.particles.as_ref().filter(|l| !l.points.is_empty()) else {
            return;
        };
        let started = Instant::now();
        let runs = self.pack_runs(list, frame.eye, frame.axes[2]);
        if runs.is_empty() {
            return;
        }
        for run in &runs {
            self.ensure_group(device, programs, run.group, targets.white);
        }
        let points = self.ensure_points(device, self.packed.len() as u64 * 4);
        queue.write_buffer(&points, 0, super::bytes_of(&self.packed));
        let [right, up, forward] = frame.axes;
        let view_floats = [right[0], right[1], right[2], EMISSIVE_NITS, up[0], up[1], up[2], SOFT_RANGE, forward[0], forward[1], forward[2], NEAR_FADE];
        let group = self.frame_group(device, programs, targets, &points);
        if let Some(view) = &self.view {
            queue.write_buffer(view, 0, super::bytes_of(&view_floats));
        }
        let cpu = started.elapsed();
        let clock = self.clock.as_ref().expect("made above");
        let timestamp_writes = clock.pass_writes();
        let timed = timestamp_writes.is_some();
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particles"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: targets.lit,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                timestamp_writes,
                ..Default::default()
            });
            pass.set_pipeline(&programs.pipeline);
            pass.set_bind_group(0, &group, &[]);
            for run in &runs {
                pass.set_bind_group(1, &self.groups[&run.group], &[]);
                pass.draw(run.first * 6..(run.first + run.count) * 6, 0..1);
            }
        }
        let clock = self.clock.as_mut().expect("made above");
        clock.after_pass(encoder, timed);
        clock.note(cpu, list.points.len());
    }
}

/// Per batch of `list` its points' numbers, each with its key by the
/// batch's sort mode, from the least key up (a stable sort: unsorted
/// batches keep their order).
fn sorted_by_batch(list: &DrawList, eye: [f32; 3]) -> Vec<Vec<(f32, usize)>> {
    let mut by_batch: Vec<Vec<(f32, usize)>> = vec![Vec::new(); list.batches.len()];
    for (n, point) in list.points.iter().enumerate() {
        let Some(batch) = list.batches.get(point.batch as usize) else {
            continue;
        };
        let distance = (0..3).map(|k| (point.position[k] - eye[k]).powi(2)).sum::<f32>().sqrt();
        by_batch[point.batch as usize].push((batch.sort.key(distance, point.age, point.pick), n));
    }
    for points in &mut by_batch {
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    by_batch
}

/// A particle texture onto the GPU (colour formats viewed through sRGB);
/// `None` where the device cannot take it.
fn upload_sprite(device: &wgpu::Device, queue: &wgpu::Queue, image: &SpriteImage) -> Option<SpriteTexture> {
    match image {
        SpriteImage::Plain(plain) => {
            if !upload::can_upload(device, plain.format, plain.width, plain.height) {
                return None;
            }
            let uploaded = upload::create(device, queue, plain);
            let top = plain.mips.iter().map(|m| m.level).min().unwrap_or(0);
            let (_, srgb) = upload::views(&uploaded.texture, plain.format, top);
            Some(SpriteTexture { view: srgb, size: [plain.width, plain.height], single: matches!(plain.format, upload::PlainFormat::Bc4 { .. }) })
        }
        SpriteImage::Rgba(image) => {
            let plain = upload::PlainTexture {
                format: upload::PlainFormat::Rgba8,
                width: image.width,
                height: image.height,
                levels: 1,
                mips: vec![upload::PlainMip { level: 0, width: image.width, height: image.height, row_bytes: image.width * 4, rows: image.height, bytes: image.rgba.clone() }],
            };
            let uploaded = upload::create(device, queue, &plain);
            Some(SpriteTexture { view: uploaded.srgb, size: [image.width, image.height], single: false })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ptx::point::SortMode;

    fn batch(textures: [(usize, u64); 2]) -> Batch {
        let mut ids = [0u64; 11];
        for (slot, id) in textures {
            ids[slot] = id;
        }
        Batch { particle_rule: 1, textures: ids, frame_count: 1, blend: BlendMode::Alpha, lighting: Lighting::Lit, soft: false, sort: SortMode::default() }
    }

    #[test]
    fn a_batch_reads_the_first_texture_it_has_and_waits_for_one_coming() {
        let fire = batch([(SLOT_SHAPE, 6), (SLOT_RAMP, 7)]);
        let ready = |_| Slot::Ready;
        assert_eq!(look_of(&fire, ready), Some(Look { texture: 6, ramp: Some(7), alpha: None, mode: Mode::ShapeRamp }));
        assert_eq!(look_of(&fire, |id| if id == 7 { Slot::Waiting } else { Slot::Ready }), None);
        let smoke = batch([(SLOT_COLOUR, 1), (SLOT_ALPHA, 9)]);
        let colour_unread = |id| match id {
            1 => Slot::Absent,
            0 => Slot::Absent,
            _ => Slot::Ready,
        };
        assert_eq!(look_of(&smoke, colour_unread), Some(Look { texture: 9, ramp: None, alpha: None, mode: Mode::Alpha }));
        assert_eq!(look_of(&smoke, |id| if id == 1 { Slot::Waiting } else { Slot::Ready }), None);
        assert_eq!(look_of(&smoke, ready), Some(Look { texture: 1, ramp: None, alpha: Some(9), mode: Mode::Colour }));
        assert_eq!(look_of(&smoke, |id| if id == 9 { Slot::Waiting } else { Slot::Ready }), None);
        let haze = batch([(8, 5), (0, 0)]);
        assert_eq!(look_of(&haze, |id| if id == 0 { Slot::Absent } else { Slot::Ready }), None);
    }

    #[test]
    fn a_colour_over_an_atlas_takes_the_atlas_alpha_by_its_channels() {
        let smoke = batch([(SLOT_COLOUR, 1), (SLOT_ALPHA, 9)]);
        let look = Look { texture: 1, ramp: None, alpha: Some(9), mode: Mode::Colour };
        assert_eq!(flags(&smoke, &look, |id| id == 9), FLAG_ALPHA_ATLAS | FLAG_ALPHA_RED);
        assert_eq!(flags(&smoke, &look, |_| false), FLAG_ALPHA_ATLAS);
        let alone = Look { texture: 9, ramp: None, alpha: None, mode: Mode::Alpha };
        assert_eq!(flags(&smoke, &alone, |id| id == 9), FLAG_ALPHA_RED | ((Mode::Alpha as u32) << TEXTURE_SHIFT));
    }

    #[test]
    fn a_tiny_colour_alone_is_no_picture() {
        let glow = batch([(SLOT_COLOUR, 1), (SLOT_COLOUR, 1)]);
        let look = Look { texture: 1, ramp: None, alpha: None, mode: Mode::Colour };
        assert!(!draws_a_picture(&glow, &look, [4, 4]));
        assert!(draws_a_picture(&glow, &look, [64, 64]));
        let smoke = batch([(SLOT_COLOUR, 1), (SLOT_ALPHA, 9)]);
        assert!(draws_a_picture(&smoke, &Look { alpha: Some(9), ..look }, [4, 4]));
        let normal_beside = batch([(SLOT_COLOUR, 1), (1, 3)]);
        assert!(draws_a_picture(&normal_beside, &look, [4, 4]));
    }

    #[test]
    fn a_point_packs_into_the_programs_record() {
        let mut out = Vec::new();
        pack(&Point { frame_a: 3, ..Point::default() }, (8, 4), 9, &mut out);
        assert_eq!(out.len() as u64 * 4, POINT_BYTES);
        assert_eq!(f32::from_bits(out[16]), 3.0);
        assert_eq!(&out[20..], &[8, 4, 9, 0]);
    }

    #[test]
    fn each_batch_is_drawn_from_the_least_key_of_its_sort_mode() {
        let at = |x: f32, age: f32, batch: u32| Point { position: [x, 0.0, 0.0], age, batch, ..Point::default() };
        let mut far_first = batch([(0, 0), (0, 0)]);
        far_first.sort = SortMode::NegatedDistance;
        let mut young_first = batch([(0, 0), (0, 0)]);
        young_first.sort = SortMode::Age;
        let list = DrawList {
            points: vec![at(1.0, 3.0, 0), at(5.0, 1.0, 0), at(3.0, 2.0, 0), at(1.0, 3.0, 1), at(5.0, 1.0, 1), at(3.0, 2.0, 1)],
            batches: vec![far_first, young_first],
        };
        let order: Vec<Vec<usize>> = sorted_by_batch(&list, [0.0; 3]).iter().map(|b| b.iter().map(|&(_, n)| n).collect()).collect();
        assert_eq!(order, [vec![1, 2, 0], vec![4, 5, 3]]);
    }
}

//! A view's targets and buffers: its colour, depth, occlusion, shadow,
//! ray-mask and window-light textures, the frame's uniform and light buffers, and the
//! bind groups that hold them, made again when the view's size changes.

use eframe::egui_wgpu::wgpu;

use super::super::device::{self, CASCADES, SHADOW_SIZE, Shared, Sky};
use super::super::{Frame, bytes_of};

/// The targets and buffers of one view.
pub struct ViewTargets {
    pub(super) size: [u32; 2],
    pub(super) colour: wgpu::TextureView,
    pub(super) resolved: wgpu::TextureView,
    /// The resolved picture itself, which the reflections' history is
    /// copied from (`reflect.rs`).
    pub(super) resolved_texture: wgpu::Texture,
    pub(super) reflections: super::super::reflect::Reflections,
    pub(super) depth: wgpu::TextureView,
    pub(super) composite: wgpu::BindGroup,
    pub(super) frame: wgpu::Buffer,
    /// The frame's bind group, and one without the shadow map and the
    /// occlusion (for the passes that write them).
    pub(super) frame_bind: wgpu::BindGroup,
    pub(super) frame_bare: wgpu::BindGroup,
    pub(super) shadow_layers: Vec<wgpu::TextureView>,
    /// The cascades as one array (what the atmosphere's shafts read).
    pub(super) shadow_all: wgpu::TextureView,
    /// Whether the frame binds the timecycle's own light on surfaces.
    pub(super) timecycle_sky: bool,
    pub(super) occlusion: wgpu::Buffer,
    pub(super) occlusion_bind: wgpu::BindGroup,
    pub(super) blur_bind: wgpu::BindGroup,
    pub(super) instances: wgpu::Buffer,
    /// The lights near the eye (`Frame::lights`), and which reach which
    /// part of the view (`light_grid.rs`).
    pub(super) lights: wgpu::Buffer,
    pub(super) light_grid: wgpu::Buffer,
    /// The frame's lights last sent (the address of their `Arc`).
    pub(super) lights_sent: usize,
    /// The rooms' light (`Frame::rooms`, `rooms_bytes`).
    pub(super) rooms: wgpu::Buffer,
    /// The vehicle's paint records and the words last sent
    /// (`vehicle_records.rs`).
    pub(super) vehicle_records: super::super::vehicle_records::Records,
    /// The ground tiles' table (`ground.rs`).
    pub(super) ground: super::super::ground::Buffer,
    /// The ray-traced shadows' mask, where the device traces rays
    /// (`raytrace.rs`).
    pub(super) ray_mask: Option<wgpu::TextureView>,
    /// The grown strands' visibility target (`hair_vis.rs`).
    pub(super) hair: super::super::hair_vis::Targets,
    /// The night's window light (`windows.rs`).
    pub(super) windows: super::super::windows::Targets,
    pub(super) frames: u32,
    /// The frame's projection as every pass draws with it (rows first,
    /// depth reversed, moved by the jitter), the jitter in pixels, and
    /// whether the temporal resolve runs this frame (`temporal.rs`).
    pub(super) screen_clip: [[f32; 4]; 4],
    pub(super) jitter: [f32; 2],
    pub(super) resolving: bool,
    /// The temporal resolve's history.
    pub(super) temporal: super::super::temporal::Temporal,
}

fn target(device: &wgpu::Device, label: &str, size: [u32; 2], layers: u32, format: wgpu::TextureFormat, samples: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: layers },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

pub(super) fn instance_buffer(device: &wgpu::Device, bytes: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("instances"),
        size: bytes.max(device::INSTANCE_BYTES * 64),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Sends the frame's lights to the GPU (unless they are the last frame's,
/// the same `Arc`: the view keeps them while it does not move) and their
/// grid (`light_grid.rs`, made each frame for the camera).
pub(super) fn send_lights(queue: &wgpu::Queue, view: &mut ViewTargets, frame: &Frame) {
    let lights = &frame.lights[..frame.lights.len().min(device::MAX_LIGHTS as usize)];
    let sent = std::sync::Arc::as_ptr(&frame.lights) as usize;
    if !lights.is_empty() && view.lights_sent != sent {
        queue.write_buffer(&view.lights, 0, bytes_of(lights.as_flattened()));
    }
    view.lights_sent = sent;
    let seen_by = super::super::light_grid::View { eye: frame.eye, axes: frame.axes, tan_half: frame.tan_half, aspect: frame.aspect, near: frame.near };
    queue.write_buffer(&view.light_grid, 0, bytes_of(&super::super::light_grid::grid(lights, &seen_by)));
}

/// The buffers a frame's bind group binds besides its textures.
struct FrameBuffers<'a> {
    frame: &'a wgpu::Buffer,
    lights: &'a wgpu::Buffer,
    grid: &'a wgpu::Buffer,
    rooms: &'a wgpu::Buffer,
    vehicle_records: &'a wgpu::Buffer,
    ground: &'a wgpu::Buffer,
}

fn uniform(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
}

fn frame_bind(device: &wgpu::Device, shared: &Shared, sky: &Sky, buffers: &FrameBuffers, shadow: &wgpu::TextureView, (occlusion, ray_mask, reflections, windows): (&wgpu::TextureView, &wgpu::TextureView, &wgpu::TextureView, &wgpu::TextureView)) -> wgpu::BindGroup {
    let FrameBuffers { frame, lights, grid, rooms, vehicle_records, ground } = buffers;
    use wgpu::BindingResource as R;
    let entries = [
        wgpu::BindGroupEntry { binding: 0, resource: frame.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 1, resource: R::Sampler(&shared.repeat) },
        wgpu::BindGroupEntry { binding: 2, resource: R::Sampler(&shared.clamp) },
        wgpu::BindGroupEntry { binding: 3, resource: R::Sampler(&shared.compare) },
        wgpu::BindGroupEntry { binding: 4, resource: R::TextureView(shadow) },
        wgpu::BindGroupEntry { binding: 5, resource: R::TextureView(&sky.irradiance) },
        wgpu::BindGroupEntry { binding: 6, resource: R::TextureView(&sky.prefiltered) },
        wgpu::BindGroupEntry { binding: 7, resource: R::TextureView(&sky.table) },
        wgpu::BindGroupEntry { binding: 8, resource: R::TextureView(occlusion) },
        wgpu::BindGroupEntry { binding: 9, resource: lights.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 10, resource: rooms.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 11, resource: grid.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 12, resource: R::TextureView(&shared.hair.longitudinal) },
        wgpu::BindGroupEntry { binding: 13, resource: R::TextureView(&shared.hair.azimuthal) },
        wgpu::BindGroupEntry { binding: 14, resource: R::TextureView(&shared.hair.surface) },
        wgpu::BindGroupEntry { binding: 15, resource: R::TextureView(&shared.hair.scattering) },
        wgpu::BindGroupEntry { binding: 16, resource: R::TextureView(ray_mask) },
        wgpu::BindGroupEntry { binding: 17, resource: R::TextureView(reflections) },
        wgpu::BindGroupEntry { binding: 18, resource: R::TextureView(windows) },
        wgpu::BindGroupEntry { binding: 19, resource: vehicle_records.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 20, resource: ground.as_entire_binding() },
    ];
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("frame"), layout: &shared.frame_layout, entries: &entries })
}

impl ViewTargets {
    /// `timecycle_sky`: the light on surfaces of the timecycle's sky
    /// (else the shared procedural one).
    pub(super) fn new(device: &wgpu::Device, shared: &Shared, size: [u32; 2], timecycle_sky: Option<&Sky>) -> ViewTargets {
        let sky = timecycle_sky.unwrap_or(&shared.sky);
        use wgpu::TextureUsages as U;
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let colour = view(&target(device, "view colour", size, 1, device::HDR, device::SAMPLES, U::RENDER_ATTACHMENT));
        let resolved_texture = target(device, "view resolved", size, 1, device::HDR, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC);
        let resolved = view(&resolved_texture);
        let depth = view(&target(device, "view depth", size, 1, device::DEPTH, device::SAMPLES, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING));
        let occlusion_format = wgpu::TextureFormat::R32Float;
        let raw = view(&target(device, "occlusion raw", size, 1, occlusion_format, 1, U::STORAGE_BINDING | U::TEXTURE_BINDING));
        let ao = view(&target(device, "occlusion", size, 1, occlusion_format, 1, U::STORAGE_BINDING | U::TEXTURE_BINDING));
        let shadow_map = target(device, "shadow cascades", [SHADOW_SIZE; 2], CASCADES, device::DEPTH, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
        let shadow_all = shadow_map.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        let shadow_layers = (0..CASCADES)
            .map(|layer| {
                shadow_map.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let composite = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite"),
            layout: &shared.composite_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&resolved) }],
        });
        let frame = uniform(device, "frame", device::FRAME_BYTES);
        let occlusion = uniform(device, "occlusion", device::SSAO_BYTES);
        let tv = wgpu::BindingResource::TextureView;
        let occlusion_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("occlusion"),
            layout: &shared.occlusion.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: occlusion.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: tv(&depth) },
                wgpu::BindGroupEntry { binding: 2, resource: tv(&raw) },
            ],
        });
        let blur_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blur"),
            layout: &shared.blur.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 1, resource: tv(&depth) },
                wgpu::BindGroupEntry { binding: 3, resource: tv(&raw) },
                wgpu::BindGroupEntry { binding: 4, resource: tv(&ao) },
            ],
        });
        let lights = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lights"),
            size: device::LIGHT_BYTES * device::MAX_LIGHTS,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let rooms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rooms"),
            size: 16 * device::ROOM_VECTORS,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let light_grid = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light grid"),
            size: 4 * super::super::light_grid::WORDS as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vehicle_records = super::super::vehicle_records::Records::new(device);
        let ground = super::super::ground::Buffer::new(device);
        let buffers = FrameBuffers { frame: &frame, lights: &lights, grid: &light_grid, rooms: &rooms, vehicle_records: &vehicle_records.buffer, ground: &ground.buffer };
        let ray_mask = shared.raytrace.as_ref().map(|_| view(&target(device, "ray mask", size, 1, wgpu::TextureFormat::R32Float, 1, U::STORAGE_BINDING | U::TEXTURE_BINDING)));
        let reflections = super::super::reflect::Reflections::new(device, &shared.reflect, &shared.clamp, size, &depth);
        let windows = super::super::windows::Targets::new(device, &shared.windows, size, &depth, &lights);
        let hair = super::super::hair_vis::Targets::new(device, &shared.hair_vis, size, &depth);
        ViewTargets {
            frame_bind: frame_bind(device, shared, sky, &buffers, &shadow_all, (&ao, ray_mask.as_ref().unwrap_or(&shared.no_occlusion), &reflections.result, &windows.light)),
            frame_bare: frame_bind(device, shared, sky, &buffers, &shared.no_shadow, (&shared.no_occlusion, &shared.no_occlusion, &shared.no_reflections, &shared.windows.none)),
            windows,
            reflections,
            resolved_texture,
            ray_mask,
            shadow_all,
            timecycle_sky: timecycle_sky.is_some(),
            lights,
            light_grid,
            lights_sent: 0,
            rooms,
            vehicle_records,
            ground,
            size,
            colour,
            resolved,
            depth,
            composite,
            frame,
            shadow_layers,
            occlusion,
            occlusion_bind,
            blur_bind,
            instances: instance_buffer(device, 0),
            hair,
            frames: 0,
            screen_clip: [[0.0; 4]; 4],
            jitter: [0.0; 2],
            resolving: false,
            temporal: super::super::temporal::Temporal::new(device, size),
        }
    }
}

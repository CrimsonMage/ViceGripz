//! The World view's title path, after the G-buffer: its targets at the
//! view's size, and the two full-screen programs of `title_light.wgsl`
//! that join it to the view's own passes: its depth into the view's depth
//! (in the depth pass, so the ambient occlusion and the families' parts
//! meet it), and its pixels lit by the scene's lighting into the colour
//! pass (tested against that depth).

use eframe::egui_wgpu::wgpu;

use super::draw::Targets;
use super::pipeline::GBUFFER;
use crate::gui::gpu::device::{DEPTH, HDR, SAMPLES, TITLE_LIGHT_WGSL};
use crate::gui::gpu::program_cache::ProgramCache;

/// The full-screen programs and their layout.
pub struct Light {
    layout: wgpu::BindGroupLayout,
    depth: wgpu::RenderPipeline,
    light: wgpu::RenderPipeline,
}

/// The G-buffer at one size and what the programs bind of it.
pub struct Frame {
    pub size: [u32; 2],
    pub targets: Targets,
    unclip: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}

/// The colour pass's program: the lit G-buffer, or a target shown unlit
/// where the diagnostic `VG_TITLE_SHOW` asks (`albedo`: the colour target,
/// `normal`: the decoded normal), to tell the G-buffer from its lighting.
fn show_entry() -> &'static str {
    match std::env::var("VG_TITLE_SHOW").as_deref() {
        Ok("albedo") => "fs_title_albedo",
        Ok("normal") => "fs_title_normal",
        _ => "fs_title_light",
    }
}

impl Light {
    /// The programs, their group 0 the view's frame group (`frame_layout`).
    pub fn new(device: &wgpu::Device, programs: &ProgramCache, frame_layout: &wgpu::BindGroupLayout) -> Light {
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("title light"),
            entries: &[
                texture_entry(0, float),
                texture_entry(1, float),
                texture_entry(2, float),
                texture_entry(3, wgpu::TextureSampleType::Depth),
                texture_entry(5, float),
                wgpu::BindGroupLayoutEntry { binding: 4, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
            ],
        });
        let module = programs.module(device, "title light", TITLE_LIGHT_WGSL);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("title light"), bind_group_layouts: &[Some(frame_layout), Some(&layout)], immediate_size: 0 });
        let made = |label: &str, entry: &str, targets: &[Option<wgpu::ColorTargetState>], compare: wgpu::CompareFunction, write: bool| {
            programs.render(
                device,
                &wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_title_full"), compilation_options: Default::default(), buffers: &[] },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(write), depth_compare: Some(compare), stencil: Default::default(), bias: Default::default() }),
                    multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                    fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(entry), compilation_options: Default::default(), targets }),
                    multiview_mask: None,
                    cache: programs.cache(),
                },
            )
        };
        // The depth pass has no colour; the colour pass one HDR target,
        // its depth already holding the G-buffer's (equal where nothing
        // nearer was drawn since).
        let depth = made("title depth", "fs_title_depth", &[], wgpu::CompareFunction::Greater, true);
        let light = made("title light", show_entry(), &[Some(wgpu::ColorTargetState { format: HDR, blend: None, write_mask: wgpu::ColorWrites::ALL })], wgpu::CompareFunction::GreaterEqual, false);
        Light { layout, depth, light }
    }

    /// The G-buffer and its bind group at `size`.
    pub fn frame(&self, device: &wgpu::Device, size: [u32; 2]) -> Frame {
        let locations: Vec<u32> = (0..GBUFFER.len() as u32).collect();
        let targets = Targets::new(device, size, &locations);
        let unclip = device.create_buffer(&wgpu::BufferDescriptor { label: Some("title unclip"), size: 64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let colour: Vec<wgpu::TextureView> = targets.colour.iter().take(3).map(|(_, t)| view(t)).collect();
        let depth = view(&targets.depth);
        let room = targets.colour.iter().find(|(l, _)| *l == super::room::ROOM_TARGET).map(|(_, t)| view(t)).unwrap_or_else(|| colour[0].clone());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("title light"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&colour[0]) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&colour[1]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&colour[2]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&depth) },
                wgpu::BindGroupEntry { binding: 4, resource: unclip.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&room) },
            ],
        });
        Frame { size, targets, unclip, bind }
    }

    /// Draws the G-buffer's depth into the depth pass `pass`, whose frame
    /// group is `frame_bind`.
    pub fn depth_into(&self, pass: &mut wgpu::RenderPass, frame: &Frame, frame_bind: &wgpu::BindGroup) {
        self.full_screen(pass, &self.depth, frame, frame_bind);
    }

    /// Lights the G-buffer into the colour pass `pass`.
    pub fn light_into(&self, pass: &mut wgpu::RenderPass, frame: &Frame, frame_bind: &wgpu::BindGroup) {
        self.full_screen(pass, &self.light, frame, frame_bind);
    }

    fn full_screen(&self, pass: &mut wgpu::RenderPass, pipeline: &wgpu::RenderPipeline, frame: &Frame, frame_bind: &wgpu::BindGroup) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, frame_bind, &[]);
        pass.set_bind_group(1, &frame.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Frame {
    /// Writes the inverse of the frame's clip matrix (rows first, depth
    /// reversed), for the world position of a pixel.
    pub fn set_unclip(&self, queue: &wgpu::Queue, unclip: &[[f32; 4]; 4]) {
        let columns: Vec<u8> = (0..4).flat_map(|c| (0..4).map(move |r| unclip[r][c])).flat_map(f32::to_le_bytes).collect();
        queue.write_buffer(&self.unclip, 0, &columns);
    }
}

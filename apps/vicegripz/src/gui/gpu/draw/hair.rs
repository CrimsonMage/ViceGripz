//! The grown strands' two passes over the hair's visibility buffer
//! (`gpu/hair_vis.rs`): which of a frame's draws are grown strands, the
//! visibility pass after the depth pass, the resolve inside the colour
//! pass, after the solid parts, and the hair blur after the colour pass.

use std::hash::{Hash, Hasher};

use eframe::egui_wgpu::wgpu;

use super::super::Frame;
use super::super::device::{Pass, Shared};
use super::targets::ViewTargets;
use super::{Draw, Gpu, lamp_switched, more_values, part_bytes};

/// The most grown-strand parts a frame draws through the visibility
/// buffer: the texel's slot is a byte, 0 meaning none.
const MOST_GROWN_PARTS: usize = 255;

/// Whether `frame` draws its grown strands through the visibility buffer:
/// not in the flat and wire modes, where they are drawn as other parts.
pub(super) fn through_visibility(frame: &Frame) -> bool {
    !frame.flat && !frame.wire
}

/// Whether the visibility buffer draws a part of `kind` instead: a grown
/// strand's solid and blended draws, where `frame` draws through it.
pub(super) fn drawn_through_visibility(kind: Pass, grown: bool, frame: &Frame) -> bool {
    grown && matches!(kind, Pass::Opaque | Pass::Blended) && through_visibility(frame)
}

impl Gpu {
    /// The grown strands among `solid` (at most [`MOST_GROWN_PARTS`]), in
    /// the order their slots number them.
    pub(super) fn grown_draws(&self, solid: &[Draw], frame: &Frame) -> Vec<Draw> {
        if !through_visibility(frame) {
            return Vec::new();
        }
        solid.iter().filter(|d| self.models.get(&d.key).is_some_and(|model| model.parts[d.part].look.grown)).take(MOST_GROWN_PARTS).copied().collect()
    }

    /// The visibility pass: every grown strand into the view's visibility
    /// target, its slot in the texel, the nearest kept.
    pub(super) fn visibility_pass(&self, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, view: &ViewTargets, grown: &[Draw]) {
        if grown.is_empty() {
            return;
        }
        shared.hair_vis.mark(encoder, 0);
        self.record_visibility(encoder, shared, frame, view, grown);
        shared.hair_vis.mark(encoder, 1);
    }

    /// The visibility pass's commands.
    fn record_visibility(&self, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, view: &ViewTargets, grown: &[Draw]) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("hair visibility"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view.hair.ids,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view.hair.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&shared.hair_vis.vis);
        pass.set_bind_group(0, &view.frame_bare, &[]);
        if let Some(table) = self.materials.table() {
            pass.set_bind_group(1, table, &[]);
        }
        pass.set_vertex_buffer(1, view.instances.slice(..));
        // The frame's number for the keep noise, in the pass word.
        let frame_number = view.hair.next_frame();
        for (slot, d) in grown.iter().enumerate() {
            let Some(model) = self.models.get(&d.key) else {
                continue;
            };
            let part = &model.parts[d.part];
            pass.set_vertex_buffer(0, model.vertices.slice(..));
            pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint32);
            self.bind_grown(&mut pass, shared, frame, (d, slot), frame_number);
            pass.draw_indexed(part.first..part.first + part.count, 0, d.first..d.first + d.count);
        }
    }

    /// The resolve, in the colour pass: per grown part one triangle over
    /// the view, its pixels shaded once (`fs_hair_resolve`). Instances
    /// after a draw's first share its constants.
    pub(super) fn resolve_grown(&self, pass: &mut wgpu::RenderPass, shared: &Shared, frame: &Frame, view: &ViewTargets, grown: &[Draw]) {
        if grown.is_empty() {
            return;
        }
        pass.set_pipeline(&shared.hair_vis.resolve);
        pass.set_bind_group(2, &view.hair.bind, &[]);
        for (slot, d) in grown.iter().enumerate() {
            self.bind_grown(pass, shared, frame, (d, slot), 0);
            pass.draw(0..3, d.first..d.first + 1);
        }
    }

    /// The hair blur after the colour pass (`fs_hair_blur`): the resolved
    /// picture copied aside, averaged with the still frames before it
    /// near the hair and blurred back there, the average kept for the
    /// next frame.
    pub(super) fn blur_grown(encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, view: &ViewTargets, grown: &[Draw]) {
        if grown.is_empty() {
            return;
        }
        shared.hair_vis.mark(encoder, 2);
        let weight = view.hair.average_weight(shown(frame, grown));
        encoder.copy_texture_to_texture(view.resolved_texture.as_image_copy(), view.hair.blur_source.as_image_copy(), view.hair.blur_source.size());
        let attachment = |target| {
            Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hair blur"),
                color_attachments: &[attachment(&view.resolved), attachment(&view.hair.average_view)],
                ..Default::default()
            });
            pass.set_pipeline(&shared.hair_vis.blur);
            pass.set_bind_group(2, &view.hair.blur_bind, &[]);
            let mut immediates = [0u8; 16];
            immediates[..4].copy_from_slice(&weight.to_le_bytes());
            pass.set_immediates(0, &immediates);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_texture(view.hair.average.as_image_copy(), view.hair.history.as_image_copy(), view.hair.history.size());
        shared.hair_vis.mark(encoder, 3);
    }

    /// Binds a grown part's material and values, its `slot` in bits 16
    /// to 23 of the wire word (`hair.wgsl`, `hair_slot`), `pass_word` in
    /// the pass word (the visibility pass's frame number).
    fn bind_grown(&self, pass: &mut wgpu::RenderPass, shared: &Shared, frame: &Frame, (d, slot): (&Draw, usize), pass_word: u32) {
        let Some(part) = self.models.get(&d.key).map(|model| &model.parts[d.part]) else {
            return;
        };
        self.bind_material(pass, shared, d.material, &mut None);
        let words = [part.look.family as u32, d.flags, pass_word, u32::from(part.look.stack) << 8 | (slot as u32) << 16];
        pass.set_immediates(0, &part_bytes(self.tint(part, frame), part.look.values.floats(), words, lamp_switched(more_values(part), part, self.shading.lamps)));
    }
}

/// A hash of what `frame` shows of its grown strands: the camera, and each
/// strand part's model, part and placing instance. The hair's average
/// starts again when it changes.
fn shown(frame: &Frame, grown: &[Draw]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    frame.clip.iter().flatten().for_each(|v| v.to_bits().hash(&mut hasher));
    for d in grown {
        (d.key, d.part, d.first, d.count).hash(&mut hasher);
        let at = d.first as usize * super::super::INSTANCE;
        if let Some(instance) = frame.instances.get(at..at + super::super::INSTANCE) {
            instance.iter().for_each(|v| v.to_bits().hash(&mut hasher));
        }
    }
    hasher.finish()
}

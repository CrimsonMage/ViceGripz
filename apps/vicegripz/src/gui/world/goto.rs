//! What other views ask of the world: its data once it is open, opening
//! it again after more archives were scanned, and going to the nearest
//! placement of a model.

use std::sync::Arc;

use eframe::egui;

use super::{Data, Mode, Tab, WorldView};

impl WorldView {
    /// The world's data, once it is open; reads what the opening thread
    /// sent.
    pub(in crate::gui) fn data(&mut self) -> Option<Arc<Data>> {
        self.poll_index();
        self.data.clone()
    }

    /// Whether the world is being opened.
    pub(in crate::gui) fn opening(&self) -> bool {
        self.task.is_some()
    }

    /// How far the opening is, from 0 to 1.
    pub(in crate::gui) fn progress(&self) -> f32 {
        self.task.as_ref().map_or(0.0, |t| t.done.load(std::sync::atomic::Ordering::Acquire) as f32 / 1000.0)
    }

    /// Drops the world and opens it again (after archives were scanned).
    pub(in crate::gui) fn reopen(&mut self, ctx: &egui::Context) {
        if self.task.is_some() {
            return;
        }
        if let Ok(mut gpu) = self.view.gpu.lock() {
            gpu.clear();
        }
        self.shown = None;
        self.data = None;
        self.map_view = super::map::MapView::default();
        self.start(ctx);
    }

    /// Shows the placement of the model `name` (the hash placements
    /// name it by) nearest to the middle of the map, picked, in a region
    /// about it; the placement's number, if there is one.
    pub(in crate::gui) fn go_to_model(&mut self, ctx: &egui::Context, name: u32, across: f32) -> Option<u32> {
        let data = self.data.clone()?;
        let centre = self.centre;
        let far = |p: [f32; 3]| (p[0] - centre[0]).powi(2) + (p[1] - centre[1]).powi(2);
        let (n, p) = data
            .world
            .index
            .placements
            .iter()
            .enumerate()
            .filter(|(_, p)| p.model == name)
            .min_by(|a, b| far(a.1.position).total_cmp(&far(b.1.position)))?;
        let at = p.position;
        self.set_centre([at[0], at[1]]);
        self.radius = (across * 2.0).clamp(60.0, 600.0);
        self.then_pick = Some(n as u32);
        self.view.set_mode(Mode::Orbit);
        self.load_region(ctx);
        self.view.look_at(at, (across * 1.6).max(12.0));
        self.tab = Tab::Region;
        Some(n as u32)
    }
}

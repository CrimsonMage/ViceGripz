//! The world's lights for the World view: read once, on a thread of
//! their own, when the view first turns to night (every archive's
//! distant lights, `vg_content::lights`: about half a minute for the
//! levels' archive the first time, kept in the cache folder after), and
//! those about the region handed to the view (`lamps.rs` chooses the
//! nearest each frame).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use eframe::egui;
use vg_content::lights::Light;

use super::Data;
use crate::gui::view3d::View3d;

/// Lights this far beyond the region's circle are handed to the view
/// too (their glows show over the edge).
const BEYOND: f32 = 500.0;

#[derive(Default)]
pub(super) struct WorldLights {
    all: Option<Arc<Vec<Light>>>,
    reading: Option<Receiver<Vec<Light>>>,
    /// The circle the view's lights were chosen for.
    chosen_for: Option<([f32; 2], f32)>,
}

impl WorldLights {
    /// At night, starts reading the lights once and hands the view those
    /// about `circle` (middle and radius, seen from above) once read.
    pub(super) fn feed(&mut self, view: &mut View3d, data: &Arc<Data>, cache: &Path, circle: ([f32; 2], f32), ctx: &egui::Context) {
        if !view.night {
            return;
        }
        if self.all.is_none() && self.reading.is_none() {
            self.reading = Some(read(Arc::clone(data), cache.to_path_buf(), ctx.clone()));
        }
        if let Some(reading) = &self.reading {
            match reading.try_recv() {
                Ok(lights) => {
                    self.all = Some(Arc::new(lights));
                    self.reading = None;
                    self.chosen_for = None;
                }
                Err(_) => return,
            }
        }
        let Some(all) = &self.all else {
            return;
        };
        if self.chosen_for == Some(circle) {
            return;
        }
        let ([x, y], radius) = circle;
        let reach = radius + BEYOND;
        view.lights = all.iter().filter(|l| (l.position[0] - x).hypot(l.position[1] - y) < reach).copied().collect();
        self.chosen_for = Some(circle);
    }

    /// Whether no lights are being read.
    pub(super) fn settled(&self) -> bool {
        self.reading.is_none()
    }
}

/// Reads every archive's distant lights on a thread of its own.
fn read(data: Arc<Data>, cache: PathBuf, ctx: egui::Context) -> Receiver<Vec<Light>> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        for archive in &data.archives {
            match vg_content::lights::kept(&cache, &archive.path, archive.file.bytes(), &archive.items) {
                Ok(lights) => all.extend(lights),
                Err(e) => eprintln!("lights of {}: {e}", archive.path.display()),
            }
        }
        let _ = send.send(all);
        ctx.request_repaint();
    });
    receive
}

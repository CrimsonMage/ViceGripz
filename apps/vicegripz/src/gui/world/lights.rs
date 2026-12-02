//! The world's lights for the World view: read once, on a thread of
//! their own, when the view first turns to night (every archive's
//! distant lights and light effects, `vg_content::lights`: about half a
//! minute for the levels' archive the first time, kept in the cache
//! folder after), and those about the region handed to the view, the
//! archetypes' light effects at their placements (`lamps.rs` chooses the
//! nearest each frame).

use std::collections::HashMap;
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
    all: Option<Arc<Read>>,
    reading: Option<Receiver<Read>>,
    /// The circle the view's lights were chosen for.
    chosen_for: Option<([f32; 2], f32)>,
}

/// What is read of every archive's lights: those in the world (the
/// distant lists, the map entities' light effects) and the archetypes'
/// light effects in their own space, by the archetype's name.
#[derive(Default)]
struct Read {
    placed: Vec<Light>,
    archetypes: HashMap<u32, Vec<Light>>,
}

/// The lights about the circle (middle `[x, y]`, `reach`): those in the
/// world, and the archetypes' lights where their placements stand.
fn about(all: &Read, data: &Data, [x, y]: [f32; 2], reach: f32) -> Vec<Light> {
    let near = |p: [f32; 3]| (p[0] - x).hypot(p[1] - y) < reach;
    let mut out: Vec<Light> = all.placed.iter().filter(|l| near(l.position)).copied().collect();
    if all.archetypes.is_empty() {
        return out;
    }
    for placement in data.world.index.placements.iter().filter(|p| near(p.position)) {
        if let Some(lights) = all.archetypes.get(&placement.model) {
            out.extend(lights.iter().map(|l| l.placed(placement)));
        }
    }
    out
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
        let (middle, radius) = circle;
        view.lights = about(all, data, middle, radius + BEYOND);
        self.chosen_for = Some(circle);
    }

    /// Whether no lights are being read, nor wanted (at night) and not
    /// read yet: a picture of the night waits for them.
    pub(super) fn settled(&self, night: bool) -> bool {
        self.reading.is_none() && (!night || self.all.is_some())
    }
}

/// Reads every archive's lights on a thread of its own.
fn read(data: Arc<Data>, cache: PathBuf, ctx: egui::Context) -> Receiver<Read> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Read::default();
        for archive in &data.archives {
            match vg_content::lights::kept(&cache, &archive.path, archive.file.bytes(), &archive.items) {
                Ok(found) => {
                    all.placed.extend(found.distant);
                    all.placed.extend(found.effects.placed);
                    for (archetype, light) in found.effects.archetypes {
                        all.archetypes.entry(archetype).or_default().push(light);
                    }
                }
                Err(e) => eprintln!("lights of {}: {e}", archive.path.display()),
            }
        }
        let _ = send.send(all);
        ctx.request_repaint();
    });
    receive
}

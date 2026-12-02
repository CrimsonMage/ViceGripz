//! The world's lights for the World view: read once, on a thread of
//! their own, when the view first turns to night (every archive's
//! distant lights and light effects, `vg_content::lights`: about half a
//! minute for the levels' archive the first time, kept in the cache
//! folder after; the archetypes' lights that hang on a bone moved to it
//! by their models' skeletons), and those about the region handed to the
//! view, the archetypes' light effects at their placements (`lamps.rs`
//! chooses the nearest each frame).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use eframe::egui;
use vg_content::lights::Light;

use super::Data;
use crate::gui::view3d::View3d;

/// Light effects this far beyond the region's circle are handed to the
/// view too (their light and coronas show over the edge), and the
/// distant lists' lights this far (they are drawn to the horizon, as
/// the title draws them: `lamps::FARTHEST`).
const BEYOND: f32 = 500.0;
const DISTANT_BEYOND: f32 = 3000.0;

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

/// The lights about the circle (middle `[x, y]`, `radius`): the distant
/// lists' within [`DISTANT_BEYOND`] of it, the light effects within
/// [`BEYOND`] (the map entities', and the archetypes' where their
/// placements stand), each once (a model placed twice at the same place,
/// as some maps do, would light it twice).
fn about(all: &Read, data: &Data, [x, y]: [f32; 2], radius: f32) -> Vec<Light> {
    let within = |p: [f32; 3], reach: f32| (p[0] - x).hypot(p[1] - y) < radius + reach;
    let mut out: Vec<Light> = all.placed.iter().filter(|l| within(l.position, if l.distant { DISTANT_BEYOND } else { BEYOND })).copied().collect();
    for placement in data.world.index.placements.iter().filter(|p| within(p.position, BEYOND)) {
        if let Some(lights) = all.archetypes.get(&placement.model) {
            out.extend(lights.iter().map(|l| l.placed(placement)));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|l| seen.insert((l.position.map(|v| (v * 100.0).round() as i32), l.colour, l.intensity.to_bits())));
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
        view.lights = about(all, data, middle, radius);
        self.chosen_for = Some(circle);
    }

    /// Whether no lights are being read, nor wanted (at night) and not
    /// read yet: a picture of the night waits for them.
    pub(super) fn settled(&self, night: bool) -> bool {
        self.reading.is_none() && (!night || self.all.is_some())
    }
}

/// The skeleton of the model placed by the name `archetype`, if it has one.
fn skeleton_of(data: &Data, archetype: u32) -> Option<vg_content::skeleton::Skeleton> {
    let model = data.world.model(archetype)?;
    let archive = data.archives.get(usize::from(model.archive))?;
    let system = vg_content::image::load_system(archive.file.bytes(), &archive.items, model.item as usize).ok()??;
    vg_content::skeleton::read(&system, model.at as usize)
}

/// Reads every archive's lights on a thread of its own.
fn read(data: Arc<Data>, cache: PathBuf, ctx: egui::Context) -> Receiver<Read> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Read::default();
        for archive in &data.archives {
            match vg_content::lights::kept(&cache, &archive.path, archive.file.bytes(), &archive.items) {
                Ok(mut found) => {
                    all.placed.extend(found.distant);
                    all.placed.extend(found.effects.placed);
                    vg_content::lights::on_bones(&mut found.effects.archetypes, |archetype| skeleton_of(&data, archetype));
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

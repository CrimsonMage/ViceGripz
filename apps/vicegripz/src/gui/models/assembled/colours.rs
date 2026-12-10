//! The assembled vehicle's colours from the title's presets
//! (`vg_content::vehicle_colours`): the vehicle metadata is read once,
//! on a thread, through the native tables (it needs
//! `VG_RPF9_WORKSPACE`); a vehicle shows its first preset, and the panel
//! steps through the others. A preset's primary and secondary body
//! colours become the paint pickers' colours (sRGB to linear); the
//! pickers stay, to change them by hand. The preset's window tint and
//! palette rows are shown and kept ([`ColourState::resolved`]) for the
//! vehicle shader's paint records.
//!
//! Self-test step: `preset:<n>` (from 0).

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use eframe::egui;
use vg_content::look::tint;
use vg_content::vehicle_colours::{self, Database, PresetColours};
use vg_content::look::paint::built::BuiltSlots;

use super::super::super::kit;
use super::build::Kind;
use super::{Assembled, Context};

/// The packs archive, whose nested vehicle metadata holds the presets.
const PACKS_ARCHIVE: &str = "packs.rpf";

/// The presets' state in the Assembled view.
#[derive(Default)]
pub(super) struct ColourState {
    loading: Option<Receiver<Option<Database>>>,
    pub(super) database: Option<Arc<Database>>,
    failed: bool,
    /// The preset shown (its number among the vehicle's), and what was
    /// applied last (vehicle, preset).
    preset: usize,
    applied: Option<(String, usize)>,
    /// What the preset shown resolves to, and how many the vehicle has.
    pub resolved: Option<PresetColours>,
    /// The paints its slot table builds per part (`paint::built`).
    pub built: Option<Arc<BuiltSlots>>,
    count: usize,
}

impl ColourState {
    /// Whether nothing is being read.
    pub(super) fn settled(&self) -> bool {
        self.loading.is_none()
    }

    fn poll(&mut self, cx: &Context, ctx: &egui::Context) {
        if self.database.is_some() || self.failed {
            return;
        }
        let Some(workspace) = vg_content::sealed::workspace() else {
            self.failed = true;
            return;
        };
        let loading = self.loading.get_or_insert_with(|| {
            let (send, receive) = std::sync::mpsc::channel();
            let (cache, packs, ctx) = (cx.cache.to_path_buf(), cx.root.join(PACKS_ARCHIVE), ctx.clone());
            std::thread::spawn(move || {
                let started = Instant::now();
                let database = vehicle_colours::find_native(&cache, &workspace, &packs);
                match &database {
                    Some(d) => eprintln!(
                        "colours: {} images, {} presets, {} mods, {} palette colours, {} tint colours read in {:.2} s",
                        d.images,
                        d.presets.len(),
                        d.mods.len(),
                        d.palettes.len(),
                        d.tints.len(),
                        started.elapsed().as_secs_f64()
                    ),
                    None => eprintln!("colours: no vehicle metadata found in {}", packs.display()),
                }
                let _ = send.send(database);
                ctx.request_repaint();
            });
            receive
        });
        if let Ok(read) = loading.try_recv() {
            self.loading = None;
            match read {
                Some(database) => self.database = Some(Arc::new(database)),
                None => self.failed = true,
            }
        }
    }
}

/// A palette colour as the pickers hold it (linear light).
fn picked(colours: &PresetColours, slot: usize) -> Option<[f32; 3]> {
    colours.body[slot].as_ref().map(|p| vehicle_colours::linear_rgb(p.colour))
}

impl Assembled {
    /// Once a frame: reads the presets once, and applies the vehicle's
    /// preset where the vehicle or the preset changed.
    pub(super) fn colours_tick(&mut self, cx: &Context, ctx: &egui::Context) {
        if self.kind != Kind::Vehicle || self.vehicle.is_none() {
            return;
        }
        self.colours.poll(cx, ctx);
        let (Some(database), Some(name)) = (self.colours.database.clone(), self.current_name()) else {
            return;
        };
        let state = &mut self.colours;
        if state.applied.as_ref().is_some_and(|(n, p)| *n == name && *p == state.preset) {
            return;
        }
        if state.applied.as_ref().is_none_or(|(n, _)| *n != name) && state.applied.is_some() {
            state.preset = 0;
        }
        let presets = database.presets_for(vehicle_colours::key(&name));
        state.count = presets.len();
        state.preset = state.preset.min(presets.len().saturating_sub(1));
        state.applied = Some((name.clone(), state.preset));
        let Some(preset) = presets.get(state.preset) else {
            state.resolved = None;
            state.built = None;
            eprintln!("colours: {name} has no preset");
            return;
        };
        let colours = database.resolve(preset);
        let primary = picked(&colours, 0);
        let secondary = picked(&colours, 1).or(primary);
        if let Some(c) = primary {
            self.shading.tints[usize::from(tint::PRIMARY)] = c;
        }
        if let Some(c) = secondary {
            self.shading.tints[usize::from(tint::SECONDARY)] = c;
        }
        let words: Vec<String> = colours.body.iter().map(|p| p.as_ref().map_or("-".into(), |p| format!("{:08x}", p.colour))).collect();
        eprintln!("colours: {name} preset {} of {} ({:08x}): body {words:?}, window tint {:?}", state.preset, presets.len(), preset.name, colours.window_tint.as_ref().map(|t| t.let_through));
        let built = super::paint::built(&database, preset, &colours);
        eprintln!("colours: {name} slot table: {} slots, {} parts set", built.paints.len(), built.set.iter().filter(|&&s| s).count());
        state.built = Some(Arc::new(built));
        state.resolved = Some(colours);
    }

    /// The preset row of the panel's paint section.
    pub(super) fn preset_row(&mut self, ui: &mut egui::Ui) {
        let state = &mut self.colours;
        if state.failed {
            kit::note(ui, "Presets need the native tables: set VG_RPF9_WORKSPACE");
            return;
        }
        if state.database.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                kit::note(ui, "Reading the vehicles' presets \u{2026}");
            });
            return;
        }
        if state.count == 0 {
            kit::note(ui, "No preset names this vehicle");
            return;
        }
        let mut at = Some(state.preset);
        kit::label(ui, "Preset");
        if Assembled::stepper(ui, "assembled-preset", &mut at, state.count, false, |k| format!("{} of {}", k + 1, state.count)) {
            state.preset = at.unwrap_or(0);
        }
        if let Some(tint) = state.resolved.as_ref().and_then(|r| r.window_tint.as_ref()) {
            let [r, g, b, _] = vehicle_colours::rgba(tint.let_through);
            kit::note(ui, &format!("Window tint lets through ({r}, {g}, {b}); for the vehicle shader's glass, not drawn yet"));
        }
    }

    /// The self-test's `preset:<n>` step.
    pub(super) fn preset_step(&mut self, value: &str) {
        self.colours.preset = value.parse().unwrap_or(0);
    }
}

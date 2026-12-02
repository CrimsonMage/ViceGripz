//! The title's timecycle for the World view: its weathers read once, on
//! a thread of their own, from the dump's scanned archives
//! (`vg_content::timecycle::load_all`: under a second) with its
//! modifiers, and handed to the view, which is lit by them from then on
//! (`daylight.rs`).
//! `VG_TIMECYCLE=off` leaves them unread (the fixed day and night, to
//! compare and to measure against).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use eframe::egui;
use vg_content::timecycle::{Cycle, Modifiers};

use crate::gui::view3d::View3d;

#[derive(Default)]
pub(super) struct Timecycle {
    reading: Option<Receiver<(Vec<Cycle>, Modifiers)>>,
    read: bool,
}

impl Timecycle {
    /// Starts reading the weathers once, and hands them to `view` once
    /// read, with the level's visible water quads (`water`).
    pub(super) fn feed(&mut self, view: &mut View3d, (root, cache): (&Path, &Path), water: &vg_content::water::Water, ctx: &egui::Context) {
        if self.read {
            return;
        }
        if view.water.is_empty() {
            view.water = water.quads.iter().filter(|q| !q.invisible).copied().collect();
        }
        if std::env::var("VG_TIMECYCLE").is_ok_and(|v| v == "off") {
            self.read = true;
            return;
        }
        let reading = self.reading.get_or_insert_with(|| read(root.to_path_buf(), cache.to_path_buf(), ctx.clone()));
        if let Ok((cycles, modifiers)) = reading.try_recv() {
            if !cycles.is_empty() {
                view.daylight.set_cycles(Arc::new(cycles));
                view.daylight.set_modifiers(Arc::new(modifiers));
            }
            self.reading = None;
            self.read = true;
        }
    }

    /// Whether the weathers are not being read.
    pub(super) fn settled(&self) -> bool {
        self.reading.is_none()
    }
}

fn read(root: PathBuf, cache: PathBuf, ctx: egui::Context) -> Receiver<(Vec<Cycle>, Modifiers)> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let cycles = vg_content::timecycle::load_all(&cache, &root).unwrap_or_else(|e| {
            eprintln!("timecycle: {e}");
            (Vec::new(), Modifiers::default())
        });
        let _ = send.send(cycles);
        ctx.request_repaint();
    });
    receive
}

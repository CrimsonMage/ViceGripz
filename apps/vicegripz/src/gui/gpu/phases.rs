//! Where a view's draw step spends its time on the CPU, phase by phase,
//! summed over a steady flight's frames and written with the frame log
//! (`frames.rs`, `VG_FRAMES`): to find which part of the draw step grows.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// The phases of `draw.rs`'s `encode`, in order.
#[derive(Debug, Clone, Copy)]
pub enum Phase {
    /// The parts in view sorted into solid and blended draws.
    Plan,
    /// The shadow cascades and what each draws.
    Shadows,
    /// The bind groups the draws need, made where missing.
    Materials,
    /// The frame's uniforms, rooms, instances and lights written.
    Writes,
    /// The atmosphere's tables.
    Atmosphere,
    /// The shadow passes recorded.
    ShadowPasses,
    /// The depth pass and the ambient occlusion recorded.
    Depth,
    /// The colour pass recorded.
    Colour,
    /// The atmosphere's passes after the colour pass.
    After,
}

const NAMES: [&str; 9] = ["plan", "shadows", "materials", "writes", "atmosphere", "shadow passes", "depth", "colour", "after"];
static TOTALS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
static FRAMES: AtomicU64 = AtomicU64::new(0);
/// The window thread's building of the frame for the GPU (`view3d.rs`:
/// culling, instances, lights), summed during a steady flight.
static BUILT: AtomicU64 = AtomicU64::new(0);

/// Adds the time since `since` as the frame's building.
pub fn frame_built(since: Instant) {
    if crate::gui::frames::CRUISING.load(Ordering::Relaxed) {
        BUILT.fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
    }
}

/// A frame's laps: each phase's time from the end of the one before.
pub struct Laps {
    last: Instant,
    on: bool,
}

impl Laps {
    /// Starts a frame's laps (summed only during a steady flight).
    pub fn start() -> Laps {
        let on = crate::gui::frames::CRUISING.load(Ordering::Relaxed);
        if on {
            FRAMES.fetch_add(1, Ordering::Relaxed);
        }
        Laps { last: Instant::now(), on }
    }

    /// Ends phase `phase`.
    pub fn lap(&mut self, phase: Phase) {
        let now = Instant::now();
        if self.on {
            TOTALS[phase as usize].fetch_add(now.duration_since(self.last).as_micros() as u64, Ordering::Relaxed);
        }
        self.last = now;
    }
}

/// Parts of the window's own work (its `ui`) in the world view, timed
/// the same way: which panels cost what.
#[derive(Debug, Clone, Copy)]
pub enum UiPart {
    /// The tabs and region controls above the view.
    Controls,
    /// The side panel (flight, interior, categories, lists).
    Inspector,
    /// Its categories section alone (inside the side panel's time).
    Categories,
    /// The view's own controls (modes, look).
    ViewControls,
    /// The 3D view: its frame built and handed to the GPU.
    View,
    /// The minimap and compass over the view.
    Minimap,
}

const UI_NAMES: [&str; 6] = ["controls", "side panel", "(categories)", "view controls", "3D view", "minimap"];
static UI_TOTALS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Adds the time since `since` to `part`, during a steady flight.
pub fn ui_part(part: UiPart, since: Instant) {
    if crate::gui::frames::CRUISING.load(Ordering::Relaxed) {
        UI_TOTALS[part as usize].fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
    }
}

/// The mean time of each phase per frame of the flight, a line of text
/// (empty if no frame was summed).
pub fn report() -> String {
    let frames = FRAMES.load(Ordering::Relaxed);
    if frames == 0 {
        return String::new();
    }
    let parts: Vec<String> = NAMES.iter().zip(&TOTALS).map(|(name, total)| format!("{name} {:.2}", total.load(Ordering::Relaxed) as f64 / frames as f64 / 1000.0)).collect();
    let built = BUILT.load(Ordering::Relaxed) as f64 / frames as f64 / 1000.0;
    let ui: Vec<String> = UI_NAMES.iter().zip(&UI_TOTALS).map(|(name, total)| format!("{name} {:.2}", total.load(Ordering::Relaxed) as f64 / frames as f64 / 1000.0)).collect();
    format!("draw phases (ms a frame, {frames} frames): frame built {built:.2}, {}\nwindow parts (ms a frame): {}\n", parts.join(", "), ui.join(", "))
}

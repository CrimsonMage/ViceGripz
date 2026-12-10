//! The wind of a 3D view: its switch and its clock. Off by default, so a
//! view stands still and pictures compare; on, the plants sway, the
//! particles drift and the water's waves run by the clock. What blows is
//! the title's wind table (`crate::wind_table`) made each frame from the
//! weather (`vg_content::timecycle::WeatherWind`; without the timecycle,
//! the wind the evaluator measured in the title's frame).

use std::time::Instant;

use eframe::egui;
use vg_content::timecycle::WeatherWind;

use crate::wind_table::{self, WindTable};

/// The wind of one view.
#[derive(Debug, Clone, Copy)]
pub struct Wind {
    /// Whether the plants sway.
    pub on: bool,
    /// The clock the sway runs by.
    start: Instant,
    /// A fixed moment in seconds instead of the clock (the self-test's
    /// `windat:<seconds>`, so its pictures do not depend on timing).
    frozen: Option<f32>,
}

impl Default for Wind {
    fn default() -> Wind {
        Wind { on: false, start: Instant::now(), frozen: None }
    }
}

impl Wind {
    /// The seconds the sway is at.
    pub fn seconds(&self) -> f32 {
        self.frozen.unwrap_or_else(|| self.start.elapsed().as_secs_f32())
    }

    /// Whether the picture changes by itself (the view must be drawn
    /// again every frame).
    pub fn live(&self) -> bool {
        self.on && self.frozen.is_none()
    }

    /// Holds the sway at `seconds` (and turns the wind on).
    pub fn freeze_at(&mut self, seconds: f32) {
        self.on = true;
        self.frozen = Some(seconds);
    }

    /// Lets the sway run by the clock again.
    pub fn run(&mut self) {
        self.on = true;
        self.frozen = None;
    }

    /// The frame's wind table for `weather` (the measured wind where
    /// `None`) with the camera at `around`: at the clock while on; while
    /// off, still (the clock at 0, nothing moved by it) but with the
    /// weather's sea, so the water keeps its waves' shape.
    pub fn table(&self, weather: Option<&WeatherWind>, around: [f32; 3]) -> WindTable {
        let fallback = WeatherWind::default();
        let weather = weather.unwrap_or(&fallback);
        if !self.on {
            return WindTable { on: false,..wind_table::fill(weather, 0.0, around) };
        }
        wind_table::fill(weather, self.seconds(), around)
    }

    /// A self-test step about the wind, if `step` is one: `wind` (by the
    /// clock), `calm`, `windat:<seconds>`. Whether it was.
    pub fn step(&mut self, step: &str) -> bool {
        match step.split_once(':') {
            Some(("windat", seconds)) => self.freeze_at(seconds.parse().unwrap_or(0.0)),
            _ if step == "wind" => self.run(),
            _ if step == "calm" => self.on = false,
            _ => return false,
        }
        true
    }

    /// The switch in a view's row of controls.
    pub fn switch(&mut self, ui: &mut egui::Ui) {
        let mut on = self.on;
        if super::kit::toggle(ui, &mut on, super::kit::glyph::WIND, "Wind", "Wind: trees, grass and cables sway, the water's waves run (off: as modelled)") {
            if on { self.run() } else { self.on = false }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_calm_view_moves_nothing_but_keeps_its_sea() {
        let table = Wind::default().table(None, [0.0; 3]);
        assert!(!table.on && table.clock == 0.0);
        assert_eq!(table.at([0.0; 3]), [0.0; 3]);
        assert_eq!(table.sea.beaufort, WeatherWind::default().beaufort);
    }

    #[test]
    fn a_frozen_wind_holds_its_moment() {
        let mut wind = Wind::default();
        assert!(wind.step("windat:12.5"));
        let weather = WeatherWind { toward: [0.0, 1.0],..WeatherWind::default() };
        let table = wind.table(Some(&weather), [0.0; 3]);
        assert!(table.on && table.clock == 12.5);
        assert!(table.direction[1] > 0.99);
        assert_eq!(table, wind.table(Some(&weather), [0.0; 3]));
        assert!(!wind.live());
        assert!(wind.step("calm"));
        assert!(!wind.table(None, [0.0; 3]).on);
        assert!(!wind.step("night"));
    }
}

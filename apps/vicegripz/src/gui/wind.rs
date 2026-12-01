//! The wind a 3D view's trees, grass and cables sway in
//! (`gpu/families/flora.wgsl`): off by default, so a view stands still
//! and pictures compare; on, the plants move by the clock. The title
//! takes the wind's direction and strength from its weather (and a
//! field of it about the camera); here they are a steady breeze of 4 m/s
//! along the world's x axis.

use std::time::Instant;

use eframe::egui;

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
    /// The direction the wind blows toward (across the ground) and its
    /// speed in metres a second (4: a breeze).
    pub direction: [f32; 2],
    pub strength: f32,
}

impl Default for Wind {
    fn default() -> Wind {
        Wind { on: false, start: Instant::now(), frozen: None, direction: [1.0, 0.0], strength: 4.0 }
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

    /// The values the scene program takes (`FrameUniforms::wind`): the
    /// direction scaled by the strength, the seconds, and 1 when on (all
    /// zero when off: the plants stand as modelled).
    pub fn uniform(&self) -> [f32; 4] {
        if !self.on {
            return [0.0; 4];
        }
        let [x, y] = self.direction;
        let length = (x * x + y * y).sqrt().max(1e-6);
        [x / length * self.strength, y / length * self.strength, self.seconds(), 1.0]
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
        if super::kit::toggle(ui, &mut on, super::kit::glyph::WIND, "Wind", "Wind: trees, grass and cables sway (off: as modelled)") {
            if on { self.run() } else { self.on = false }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_calm_view_gives_no_wind() {
        assert_eq!(Wind::default().uniform(), [0.0; 4]);
    }

    #[test]
    fn a_frozen_wind_holds_its_moment_and_direction() {
        let mut wind = Wind { direction: [0.0, 2.0], strength: 0.5, ..Wind::default() };
        assert!(wind.step("windat:12.5"));
        assert_eq!(wind.uniform(), [0.0, 0.5, 12.5, 1.0]);
        assert!(!wind.live());
        assert!(wind.step("calm"));
        assert_eq!(wind.uniform(), [0.0; 4]);
        assert!(!wind.step("night"));
    }
}

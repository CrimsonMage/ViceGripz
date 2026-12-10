//! The time of day and the weather a 3D view is lit by: the title's
//! timecycle (`vg_content::timecycle`), once read from the dump, at the
//! hour and in the weather chosen in the view's toolbar (a slider and a
//! list) or by the self-test (`time:<hour>`, `weather:<name>`,
//! `timecycle:off` and `timecycle:on` to compare with the fixed light in
//! one run, `modifier:<name>` to apply one of the timecycle's modifiers
//! as a script would, `modifier:off`). Without the timecycle a view keeps the fixed day and night.

use std::sync::Arc;

use eframe::egui;
use vg_content::timecycle::{Conditions, Cycle, LATITUDE, SUMMER_DAY};

/// The weather chosen first, if the dump has it.
const FIRST_WEATHER: &str = "Sunny";
/// The hour shown first: mid-afternoon.
const FIRST_HOUR: f32 = 16.0;
/// The hours [`Daylight::set_night`] goes to.
const NIGHT_HOUR: f32 = 23.0;
const DAY_HOUR: f32 = 13.0;

/// The timecycle's weathers and the hour and weather chosen.
pub struct Daylight {
    cycles: Arc<Vec<Cycle>>,
    pub hour: f32,
    pub weather: String,
    /// Off: the fixed day and night though the timecycle is read.
    off: bool,
    /// The conditions last made, and for what (weather, hour's bits, the
    /// room's and the script's modifiers).
    made: Option<(String, u32, [u32; 2], Conditions)>,
    /// The timecycle's modifiers, and the one that applies where the eye
    /// is (an interior room's, by the hash of its name; 0 for none): its
    /// values take the place of the cycle's, its exposure curve the place
    /// of the cycle's power curve.
    modifiers: Arc<vg_content::timecycle::Modifiers>,
    pub modifier: u32,
    /// A modifier applied over that one as the title's scripts apply
    /// theirs (`modifier:<name>`; 0 for none).
    script: u32,
    /// The title's visual settings (its stars, its exposure curve).
    settings: Arc<vg_content::timecycle::VisualSettings>,
}

impl Default for Daylight {
    fn default() -> Daylight {
        Daylight { cycles: Arc::default(), hour: FIRST_HOUR, weather: FIRST_WEATHER.to_string(), off: false, made: None, modifiers: Arc::default(), modifier: 0, script: 0, settings: Arc::default() }
    }
}

impl Daylight {
    /// Takes the weathers read from the dump.
    pub fn set_cycles(&mut self, cycles: Arc<Vec<Cycle>>) {
        self.cycles = cycles;
        self.made = None;
    }

    /// Takes the timecycle's modifiers read from the dump.
    pub fn set_modifiers(&mut self, modifiers: Arc<vg_content::timecycle::Modifiers>) {
        self.modifiers = modifiers;
    }

    /// Takes the visual settings read from the dump.
    pub fn set_settings(&mut self, settings: Arc<vg_content::timecycle::VisualSettings>) {
        self.settings = settings;
        self.made = None;
    }

    /// Whether the timecycle is there to light the view.
    pub fn ready(&self) -> bool {
        !self.cycles.is_empty() && !self.off
    }

    fn cycle(&self) -> Option<&Cycle> {
        let named = self.cycles.iter().find(|c| c.name.eq_ignore_ascii_case(&self.weather));
        named.or_else(|| self.cycles.iter().find(|c| c.name.eq_ignore_ascii_case(FIRST_WEATHER))).or(self.cycles.first())
    }

    /// The weather at the hour, if the timecycle is there.
    pub fn conditions(&mut self) -> Option<Conditions> {
        if self.off {
            return None;
        }
        let key = self.hour.to_bits();
        let applied = [self.modifier, self.script];
        if let Some((weather, hour, modifiers, conditions)) = &self.made
            && *weather == self.weather
            && *hour == key
            && *modifiers == applied
        {
            return Some(conditions.clone());
        }
        let mut values = self.modifiers.values(self.modifier);
        values.extend(self.modifiers.values(self.script));
        let mut conditions = Conditions::modified(self.cycle()?, "GLOBAL", (self.hour, SUMMER_DAY, LATITUDE), &values, &self.settings);
        conditions.exposure.curve = self.modifiers.exposure_curve(self.script).or_else(|| self.modifiers.exposure_curve(self.modifier));
        self.made = Some((self.weather.clone(), key, applied, conditions.clone()));
        Some(conditions)
    }

    /// The modifiers applied: the room's and the script's (0 for none).
    pub fn applied(&self) -> [u32; 2] {
        [self.modifier, self.script]
    }

    /// Whether the sun is down at the hour (the lamps are lit).
    pub fn night(&self) -> bool {
        vg_content::timecycle::sun_direction(self.hour, SUMMER_DAY, LATITUDE)[2] < -0.02
    }

    /// The night switch: to the night's hour or the day's.
    pub fn set_night(&mut self, night: bool) {
        self.hour = if night { NIGHT_HOUR } else { DAY_HOUR };
    }

    /// The self-test's steps: `time:<hour>`, `weather:<name>`. Whether
    /// `step` was one.
    pub fn step(&mut self, step: &str) -> bool {
        if let Some(hour) = step.strip_prefix("time:").and_then(|h| h.parse::<f32>().ok()) {
            self.hour = hour.rem_euclid(24.0);
            return true;
        }
        if let Some(name) = step.strip_prefix("weather:") {
            self.weather = name.to_string();
            return true;
        }
        if let Some(name) = step.strip_prefix("modifier:") {
            self.script = if name == "off" { 0 } else { vg_content::schema::hash_lower(name) };
            return true;
        }
        match step {
            "timecycle:off" => self.off = true,
            "timecycle:on" => self.off = false,
            _ => return false,
        }
        true
    }

    /// The hour as a clock's.
    fn clock(&self) -> String {
        let minutes = (self.hour * 60.0).round() as u32 % (24 * 60);
        format!("{:02}:{:02}", minutes / 60, minutes % 60)
    }

    /// The hour's slider and the weather's list, in a view's toolbar.
    pub fn controls(&mut self, ui: &mut egui::Ui) {
        if !self.ready() {
            return;
        }
        let clock = self.clock();
        ui.add(egui::Slider::new(&mut self.hour, 0.0..=23.99).show_value(false).step_by(0.25))
            .on_hover_text(format!("The time of day: {clock} (the title's timecycle)"));
        ui.label(egui::RichText::new(clock).monospace());
        let names: Vec<String> = self.cycles.iter().map(|c| c.name.clone()).collect();
        let shown = self.cycle().map_or_else(String::new, |c| c.name.clone());
        egui::ComboBox::from_id_salt(("weather", ui.scope_id()))
            .selected_text(shown)
            .width(130.0)
            .show_ui(ui, |ui| {
                for name in names {
                    let chosen = name.eq_ignore_ascii_case(&self.weather);
                    if ui.selectable_label(chosen, &name).clicked() {
                        self.weather = name;
                    }
                }
            })
            .response
            .on_hover_text("The weather (the title's timecycle)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_set_the_hour_and_the_weather() {
        let mut daylight = Daylight::default();
        assert!(!daylight.ready() && daylight.conditions().is_none());
        assert!(daylight.step("time:19.5") && daylight.hour == 19.5);
        assert!(daylight.step("time:25") && daylight.hour == 1.0);
        assert!(daylight.step("weather:Fog") && daylight.weather == "Fog");
        assert!(daylight.step("modifier:Some_Mission") && daylight.script == vg_content::schema::hash_lower("some_mission"));
        assert!(daylight.step("modifier:off") && daylight.script == 0);
        assert!(!daylight.step("night"));
        assert!(daylight.night());
        daylight.set_night(false);
        assert!(!daylight.night());
        assert_eq!(daylight.clock(), "13:00");
        let cycle = |name: &str| Cycle { name: name.to_string(), ..Cycle::default() };
        daylight.set_cycles(Arc::new(vec![cycle("Fog"), cycle("Sunny")]));
        assert_eq!(daylight.cycle().unwrap().name, "Fog");
        daylight.weather = "nothing".into();
        assert_eq!(daylight.cycle().unwrap().name, "Sunny");
        assert!(daylight.conditions().is_some_and(|c| c.sun[2] > 0.9));
        assert!(daylight.step("timecycle:off") && !daylight.ready() && daylight.conditions().is_none());
        assert!(daylight.step("timecycle:on") && daylight.ready());
    }
}

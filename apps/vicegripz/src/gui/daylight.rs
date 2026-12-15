//! The time of day and the weather a 3D view is lit by: the title's
//! timecycle (`vg_content::timecycle`), once read from the dump, at the
//! hour and in the weather chosen in the view's toolbar (a slider and a
//! list) or by the self-test (`time:<hour>`, `weather:<name>`,
//! `timecycle:off` and `timecycle:on` to compare with the fixed light in
//! one run, `modifier:<name>` to apply one of the timecycle's modifiers
//! as a script would, `modifier:off`). Without the timecycle a view keeps the fixed day and night.
//!
//! A weather is a cycle by its name, or a composed weather of the
//! weathers' file (`AM_Clear`, `AM_Thunder_Storm`, ...: the cycle it is
//! built on with its wind, fetch and precipitation modules applied over
//! it, as modifiers). A cycle chosen by its own name takes the modules of the
//! first composed weather built on it (inferred: the title always plays a
//! composed weather; which one a bare cycle stands for is a guess).

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui;
use vg_content::schema::hash_lower;
use vg_content::timecycle::{Composed, Conditions, Cycle, LATITUDE, SUMMER_DAY};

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

    /// The cycle and the composed weather chosen (by its name, else the
    /// first built on the cycle chosen).
    fn cycle(&self) -> Option<(&Cycle, Option<&Composed>)> {
        let named_composed = self.cycles.iter().find_map(|c| c.weather.composed.iter().find(|w| w.name.eq_ignore_ascii_case(&self.weather)).map(|w| (c, w)));
        if let Some((cycle, chosen)) = named_composed {
            return Some((cycle, Some(chosen)));
        }
        let named = self.cycles.iter().find(|c| c.name.eq_ignore_ascii_case(&self.weather));
        let cycle = named.or_else(|| self.cycles.iter().find(|c| c.name.eq_ignore_ascii_case(FIRST_WEATHER))).or(self.cycles.first())?;
        Some((cycle, cycle.weather.composed.first()))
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
        let (cycle, composed) = self.cycle()?;
        let mut values = HashMap::new();
        if let Some(composed) = composed {
            values.extend(self.modifiers.values(hash_lower(&composed.wind)));
            values.extend(self.modifiers.values(hash_lower(&composed.fetch)));
            values.extend(self.modifiers.values(hash_lower(&composed.precipitation)));
        }
        values.extend(self.modifiers.values(self.modifier));
        values.extend(self.modifiers.values(self.script));
        let mut conditions = Conditions::modified(cycle, "GLOBAL", (self.hour, SUMMER_DAY, LATITUDE), &values, &self.settings);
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
            self.script = if name == "off" { 0 } else { hash_lower(name) };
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
        // The cycles, then the weathers composed of them and their wind.
        let composed = self.cycles.iter().flat_map(|c| c.weather.composed.iter().map(|w| w.name.clone()));
        let names: Vec<String> = self.cycles.iter().map(|c| c.name.clone()).chain(composed).collect();
        let shown = match self.cycle() {
            Some((_, Some(weather))) if weather.name.eq_ignore_ascii_case(&self.weather) => {
                weather.name.clone()
            }
            Some((cycle, _)) => cycle.name.clone(),
            None => String::new(),
        };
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
        assert_eq!(daylight.cycle().unwrap().0.name, "Fog");
        daylight.weather = "nothing".into();
        assert_eq!(daylight.cycle().unwrap().0.name, "Sunny");
        assert!(daylight.conditions().is_some_and(|c| c.sun[2] > 0.9));
        assert!(daylight.step("timecycle:off") && !daylight.ready() && daylight.conditions().is_none());
        assert!(daylight.step("timecycle:on") && daylight.ready());
    }

    #[test]
    fn a_composed_weather_picks_its_cycle_and_modules() {
        let mut daylight = Daylight::default();
        let calm = Composed { name: "AM_Calm".into(), wind: "W_MOD_wind_a".into(), fetch: "W_MOD_fetch_a".into(), precipitation: String::new() };
        let storm = Composed { name: "AM_Storm".into(), wind: "W_MOD_wind_b".into(), fetch: String::new(), precipitation: "W_MOD_precip_100_rain".into() };
        let mut clear = Cycle { name: "CLEAR".into(),..Cycle::default() };
        clear.weather.composed = vec![calm.clone()];
        let mut heavy = Cycle { name: "HEAVY".into(),..Cycle::default() };
        heavy.weather.composed = vec![storm.clone()];
        daylight.set_cycles(Arc::new(vec![clear, heavy]));
        daylight.weather = "am_storm".into();
        let (cycle, composed) = daylight.cycle().unwrap();
        assert_eq!((cycle.name.as_str(), composed), ("HEAVY", Some(&storm)));
        daylight.weather = "CLEAR".into();
        assert_eq!(daylight.cycle().unwrap().1, Some(&calm));
    }
}

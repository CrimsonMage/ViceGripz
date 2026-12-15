//! The wind and the sea a weather sets, as the title's timecycle gives
//! them (the evaluator's feed 54 item 3 and feed 53 section 4.1).
//!
//! Three sources, in the order they win:
//!
//! - a composed weather's wind module (`W_MOD_wind_*`, a timecycle
//!   modifier named by the weathers' file's `WeatherTypes` entry,
//!   `<ModWind>`; READ), applied over the cycle as any modifier is: the
//!   prevailing speeds near the ground and aloft (km/h), the height they
//!   ramp over, the gusts' speeds and durations and the sea's Beaufort
//!   number. Its fetch module (`W_MOD_fetch_*`, `<ModFetch>`) sets the
//!   fetch;
//! - the cycle's own variables of the same names (READ; their prevailing
//!   speeds are 0 in every cycle file, so a cycle alone has no wind of
//!   its own), its sea (`water_ocean_beaufort_scale`, `water_ocean_fetch`,
//!   `water_ocean_tidal_offset`) and its gusts' channel scales;
//! - the weather's record in the weathers' file (`WeatherTypeDatas`:
//!   `WindMin`, `WindMax`, `WindAngle`, `WindGusts*`; READ), which gives
//!   the direction always and the speeds where nothing else does.
//!
//! Units: the modules' speeds are km/h by their names; the record's
//! speeds are taken as metres a second and its gusts' speeds as km/h
//! (inferred: a hurricane's 26 to 32 fits m/s against its module's 80 to
//! 150 km/h, its gusts' 9 to 15 do not).

use super::Weather;

/// Kilometres an hour to metres a second.
const KMH: f32 = 1.0 / 3.6;

/// The wind the evaluator measured in the title's frame (feed 54, the
/// per-frame wind table of the captured frame, MEASURED): toward 130
/// degrees from east, 5.55 m/s near the ground, 23.29 m/s aloft over 500
/// m, gusts of 5 to 13 km/h lasting 10 to 20 s (the `lightGusty` module
/// it matches). Used where the timecycle is not read.
const MEASURED_ANGLE: f32 = 130.0;
const MEASURED_LOW: f32 = 5.550_29;
const MEASURED_HIGH: f32 = 23.291_2;

/// Aloft over near the ground, where only the weather's record gives a
/// speed (inferred: the measured frame's 23.29 over 5.55).
const HIGH_OVER_LOW: f32 = MEASURED_HIGH / MEASURED_LOW;

/// The height the prevailing speed ramps from its low to its high value
/// over (metres), where nothing sets it (the modules' 500, READ; the
/// table's ramp 0.002 per metre is one over it).
const FALLOFF_HEIGHT: f32 = 500.0;

/// What the weathers' file's record of a weather says of its wind
/// (`WeatherTypeDatas`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RecordWind {
    /// `WindMin`, `WindMax` (metres a second, inferred).
    pub speed: [f32; 2],
    /// `WindAngle` (degrees).
    pub angle: f32,
    /// `WindGustsChance` (per cent).
    pub gust_chance: f32,
    /// `WindGustsSpeedMin`, `Max` (km/h, inferred).
    pub gust_speed: [f32; 2],
    /// `WindGustsDurationMin`, `Max` (seconds).
    pub gust_duration: [f32; 2],
    /// `WindGustsFadeInRatioMin`, `Max` and `FadeOutRatio...`: the shares of
    /// a gust's life it fades in over and from which it fades out.
    pub gust_fade_in: [f32; 2],
    pub gust_fade_out: [f32; 2],
}

/// A composed weather of the weathers' file's `WeatherTypes` (the `AM_*`
/// weathers): its name and the wind, fetch and precipitation modules it
/// applies over its cycle (timecycle modifiers, by name; the
/// precipitation module's rain probability and rain map rates are where
/// its rain comes from, not the cycle's `Rain`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Composed {
    pub name: String,
    pub wind: String,
    pub fetch: String,
    pub precipitation: String,
}

/// The wind and the sea of a weather at an hour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeatherWind {
    /// The unit direction the wind blows toward across the ground (x
    /// east, y north): the record's `WindAngle` read as degrees from east
    /// toward north (inferred; the evaluator found the convention not
    /// determined), or the cycle's `wind_prevailing_wind_angle` where its
    /// `wind_override_prevailing_wind_angle` is set.
    pub toward: [f32; 2],
    /// The prevailing speed near the ground and aloft: the least and the
    /// greatest the title picks between (metres a second), times the
    /// cycle's `wind_speed_mult`.
    pub low: [f32; 2],
    pub high: [f32; 2],
    /// The height the speed ramps from low to high over (metres).
    pub falloff_height: f32,
    /// The gusts: their speeds (metres a second), how long they last
    /// (seconds), the shares of their lives they fade in over and from
    /// which they fade out, the chance a gust blows (0 to 1), the channel
    /// scales of their strength (`wind_gust_channel_scale_r`, `_g`, `_b`).
    pub gust_speed: [f32; 2],
    pub gust_duration: [f32; 2],
    pub gust_fade_in: [f32; 2],
    pub gust_fade_out: [f32; 2],
    pub gust_chance: f32,
    pub gust_channels: [f32; 3],
    /// The sea: the Beaufort number, the fetch (as the files give it:
    /// 2 to 800; read as kilometres, inferred) and the tide's offset
    /// (metres).
    pub beaufort: f32,
    pub fetch: f32,
    pub tide: f32,
    /// Whether the speeds came from a wind module or the cycle (else
    /// from the weather's record, or the measured frame).
    pub from_module: bool,
}

impl Default for WeatherWind {
    /// The measured frame's wind, a clear sea (Beaufort 2, fetch 100).
    fn default() -> WeatherWind {
        WeatherWind {
            toward: toward_angle(MEASURED_ANGLE),
            low: [MEASURED_LOW; 2],
            high: [MEASURED_HIGH; 2],
            falloff_height: FALLOFF_HEIGHT,
            gust_speed: [5.0 * KMH, 13.0 * KMH],
            gust_duration: [10.0, 20.0],
            gust_fade_in: [0.1, 0.25],
            gust_fade_out: [0.6, 0.75],
            gust_chance: 0.5,
            gust_channels: [1.0; 3],
            beaufort: 2.0,
            fetch: 100.0,
            tide: 0.0,
            from_module: false,
        }
    }
}

/// The unit vector `degrees` from east toward north.
fn toward_angle(degrees: f32) -> [f32; 2] {
    let r = degrees.to_radians();
    [r.cos(), r.sin()]
}

/// A pair of variables `min` and `max` (either missing: `None`), each
/// times `scale`.
fn pair(get: &impl Fn(&str) -> Option<f32>, (min, max): (&str, &str), scale: f32) -> Option<[f32; 2]> {
    Some([get(min)? * scale, get(max)? * scale])
}

/// The wind and the sea of a weather: `get` the variable of that name as
/// the cycle at the hour holds it with its modules' values over it (None
/// where neither has it), `record` the weathers' file's record of it.
pub fn weather_wind(get: impl Fn(&str) -> Option<f32>, record: &Weather) -> WeatherWind {
    let fallback = WeatherWind::default();
    let wind = &record.wind;
    let low = pair(&get, ("wind_prevailing_speed_min_at_bottom_falloff_kmh", "wind_prevailing_speed_max_at_bottom_falloff_kmh"), KMH).filter(|p| p[1] > 0.0);
    let high = pair(&get, ("wind_prevailing_speed_min_at_top_falloff_kmh", "wind_prevailing_speed_max_at_top_falloff_kmh"), KMH).filter(|p| p[1] > 0.0);
    let from_record = (wind.speed[1] > 0.0).then_some(wind.speed);
    let from_module = low.is_some();
    let low = low.or(from_record).unwrap_or(fallback.low);
    let high = high.unwrap_or_else(|| low.map(|v| v * HIGH_OVER_LOW));
    let mult = get("wind_speed_mult").unwrap_or(1.0);
    let overridden = get("wind_override_prevailing_wind_angle").is_some_and(|v| v > 0.5);
    let angle = if overridden { get("wind_prevailing_wind_angle").unwrap_or(wind.angle) } else { wind.angle };
    let gust_speed = pair(&get, ("wind_gust_speed_min_kmh", "wind_gust_speed_max_kmh"), KMH).filter(|p| p[1] > 0.0);
    let record_gusts = (wind.gust_speed[1] > 0.0).then(|| wind.gust_speed.map(|v| v * KMH));
    // A record read from the file names its cycle.
    let has_record = (!record.cycle.is_empty()).then_some(wind);
    WeatherWind {
        toward: if has_record.is_some() || overridden { toward_angle(angle) } else { fallback.toward },
        low: low.map(|v| v * mult),
        high: high.map(|v| v * mult),
        falloff_height: get("wind_prevailing_speed_falloff_height_kmh").filter(|&h| h > 0.0).unwrap_or(FALLOFF_HEIGHT),
        gust_speed: gust_speed.or(record_gusts).unwrap_or(fallback.gust_speed),
        gust_duration: pair(&get, ("wind_gust_duration_min", "wind_gust_duration_max"), 1.0).filter(|p| p[1] > 0.0).unwrap_or(if wind.gust_duration[1] > 0.0 { wind.gust_duration } else { fallback.gust_duration }),
        gust_fade_in: has_record.map_or(fallback.gust_fade_in, |w| w.gust_fade_in),
        gust_fade_out: has_record.map_or(fallback.gust_fade_out, |w| w.gust_fade_out),
        gust_chance: has_record.map_or(fallback.gust_chance, |w| w.gust_chance * 0.01),
        gust_channels: [get("wind_gust_channel_scale_r"), get("wind_gust_channel_scale_g"), get("wind_gust_channel_scale_b")].map(|v| v.unwrap_or(1.0)),
        beaufort: get("water_ocean_beaufort_scale").unwrap_or(fallback.beaufort),
        fetch: get("water_ocean_fetch").unwrap_or(fallback.fetch),
        tide: get("water_ocean_tidal_offset").unwrap_or(0.0),
        from_module,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn record(speed: [f32; 2], angle: f32) -> Weather {
        Weather { cycle: "RAIN".into(), wind: RecordWind { speed, angle, gust_chance: 50.0, gust_speed: [9.0, 15.0], gust_duration: [8.0, 15.0], gust_fade_in: [0.1, 0.2], gust_fade_out: [0.6, 0.7] }, ..Weather::default() }
    }

    #[test]
    fn a_module_sets_the_speeds_in_kmh_and_the_record_the_direction() {
        let values: HashMap<&str, f32> = [
            ("wind_prevailing_speed_min_at_bottom_falloff_kmh", 18.0),
            ("wind_prevailing_speed_max_at_bottom_falloff_kmh", 36.0),
            ("wind_prevailing_speed_min_at_top_falloff_kmh", 72.0),
            ("wind_prevailing_speed_max_at_top_falloff_kmh", 108.0),
            ("wind_prevailing_speed_falloff_height_kmh", 400.0),
            ("water_ocean_beaufort_scale", 6.0),
            ("water_ocean_fetch", 400.0),
            ("wind_speed_mult", 0.5),
        ]
        .into_iter()
        .collect();
        let wind = weather_wind(|name| values.get(name).copied(), &record([1.0, 2.0], 90.0));
        assert!(wind.from_module);
        assert!((wind.low[0] - 2.5).abs() < 1e-5 && (wind.low[1] - 5.0).abs() < 1e-5, "{:?}", wind.low);
        assert!((wind.high[1] - 15.0).abs() < 1e-4);
        assert_eq!((wind.falloff_height, wind.beaufort, wind.fetch), (400.0, 6.0, 400.0));
        assert!(wind.toward[0].abs() < 1e-6 && (wind.toward[1] - 1.0).abs() < 1e-6);
        assert!((wind.gust_speed[1] - 15.0 / 3.6).abs() < 1e-5);
        assert!((wind.gust_chance - 0.5).abs() < 1e-6);
    }

    #[test]
    fn without_a_module_the_record_gives_the_speeds_and_without_either_the_measured_frame() {
        let wind = weather_wind(|_| None, &record([4.0, 6.0], 180.0));
        assert!(!wind.from_module);
        assert_eq!(wind.low, [4.0, 6.0]);
        assert!((wind.high[0] - 4.0 * HIGH_OVER_LOW).abs() < 1e-4);
        assert!((wind.toward[0] + 1.0).abs() < 1e-6);
        let none = weather_wind(|_| None, &Weather::default());
        assert_eq!(none, WeatherWind::default());
        assert!((none.toward[0] + 0.6428).abs() < 1e-3 && (none.toward[1] - 0.766).abs() < 1e-3);
    }

    #[test]
    fn a_cycles_override_turns_the_wind() {
        let values: HashMap<&str, f32> = [("wind_override_prevailing_wind_angle", 1.0), ("wind_prevailing_wind_angle", 270.0)].into_iter().collect();
        let wind = weather_wind(|name| values.get(name).copied(), &record([1.0, 2.0], 0.0));
        assert!(wind.toward[0].abs() < 1e-5 && (wind.toward[1] + 1.0).abs() < 1e-5);
    }
}

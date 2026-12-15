//! The title's time of day and weather (its "timecycle"): plain XML
//! payloads (`timecycle_keyframe_data`), one per weather (`w_sunny.xml`,
//! `w_fog.xml`, ...), found by the archives' scan without their table of
//! contents. A file holds one `cycle` named for its weather, with regions
//! (`GLOBAL`, `URBAN`) of variables, each with [`KEYFRAMES`] values
//! through the day:
//!
//! ```text
//! <timecycle_keyframe_data version="2.000000">
//!   <cycle name="Sunny" description="" regions="2">
//!     <region name="GLOBAL">
//!       <light_dir_col_r> 0.4258 0.4700 ... </light_dir_col_r>
//! ```
//!
//! The hours the keyframes stand for are not in the files (the title's
//! code holds them); [`KEYFRAME_HOURS`] is read from the values
//! themselves: which keyframes have a moon for a light, which a low sun
//! (`sun.rs` for where the sun is; `conditions.rs` for what the renderer
//! takes from a cycle at an hour).

use std::collections::HashMap;
use std::path::Path;

use crate::Error;
use crate::scan::{self, Kind};

mod conditions;
pub mod modifiers;
pub mod settings;
mod sun;
mod wind;

pub use conditions::{Atmosphere, Clouds, Conditions, Exposure, ExposureCurve, Fog, LocalExposure, SkyLook, Stars, Tonemap};
pub use modifiers::Modifiers;
pub use settings::VisualSettings;
pub use sun::{LATITUDE, SUMMER_DAY, moon_direction, sun_direction};
pub use wind::{Composed, RecordWind, WeatherWind};

/// Values a variable has through the day.
pub const KEYFRAMES: usize = 13;

/// The hour of each keyframe (assumed: the files do not say). Read from
/// the values: keyframes 0 to 2 and 11 and 12 light the world by the
/// moon (a blue light colour, the moon's multiplier up); 2 and 10 are the
/// twilights (the sky's fill light up tenfold, the sun at half); 3 has a
/// dawn's blue sky colour and morning mist; 8 to 10 warm the sun step by
/// step to the orange of 9. With the sun of `sun.rs` (rising at 06:20,
/// setting at 19:40 in summer) these hours put each keyframe's look under
/// a sun at the height it was made for.
pub const KEYFRAME_HOURS: [f32; KEYFRAMES] = [0.0, 3.0, 5.0, 6.0, 7.0, 10.0, 13.0, 16.0, 18.0, 19.0, 20.0, 21.0, 23.0];

/// One region of a cycle: its variables by name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Region {
    pub name: String,
    pub values: HashMap<String, [f32; KEYFRAMES]>,
}

/// A weather's cycle: its name and regions, its single values before the
/// keyframes (`High_Level_Vars`: `cloud_cover`, `cloud_type`, `gradient`,
/// ...), and what the weathers' file (`CContentsOfWeatherXmlFile`) says
/// of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cycle {
    pub name: String,
    pub regions: Vec<Region>,
    pub high: HashMap<String, f32>,
    pub weather: Weather,
}

/// A weather's record in the weathers' file: its name (`Name`), its
/// cycle's name (`TimeCycleName`), how hard it rains (`Rain`, 0 to 1),
/// its clouds' kind (`CloudType`, 0 to 1), the two textures its cloud
/// map's five channels are drawn from (`CloudMapA`: three, `CloudMapB`:
/// two; names of a shared texture dictionary), its wind (`Wind*`), and
/// the composed weathers built on it (`WeatherTypes` entries whose
/// `DataName` is its name, in the file's order).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Weather {
    pub name: String,
    pub cycle: String,
    pub rain: f32,
    pub cloud_type: f32,
    pub cloud_maps: [String; 2],
    pub wind: RecordWind,
    pub composed: Vec<Composed>,
}

/// Where `hour` falls among the keyframes: the keyframe before it, the
/// one after (the first again after the last, round midnight) and how far
/// between them it is.
pub fn keyframe_span(hour: f32) -> (usize, usize, f32) {
    let hour = hour.rem_euclid(24.0);
    let after = KEYFRAME_HOURS.iter().position(|&h| h > hour).unwrap_or(0);
    let before = (after + KEYFRAMES - 1) % KEYFRAMES;
    let (from, to) = (KEYFRAME_HOURS[before], KEYFRAME_HOURS[after]);
    let length = (to - from).rem_euclid(24.0).max(1e-3);
    let into = (hour - from).rem_euclid(24.0);
    (before, after, (into / length).clamp(0.0, 1.0))
}

impl Region {
    /// The variable `name` at `hour` (0 to 24), linear between keyframes.
    pub fn at(&self, name: &str, hour: f32) -> Option<f32> {
        let values = self.values.get(name)?;
        let (before, after, t) = keyframe_span(hour);
        Some(values[before] + (values[after] - values[before]) * t)
    }
}

impl Cycle {
    /// The region named `name` (any case), else the first.
    pub fn region(&self, name: &str) -> Option<&Region> {
        self.regions.iter().find(|r| r.name.eq_ignore_ascii_case(name)).or(self.regions.first())
    }
}

/// The text between `open` and the next `close` in `text` after `from`:
/// (start of the text inside, the index after `close`).
fn between(text: &str, from: usize, open: &str, close: &str) -> Option<(usize, usize)> {
    let start = text[from..].find(open)? + from + open.len();
    let end = text[start..].find(close)? + start;
    Some((start, end + close.len()))
}

/// The value of attribute `name` in the tag `tag` (its text from `<` to `>`).
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let (start, end) = between(tag, 0, &key, "\"")?;
    Some(&tag[start..end - 1])
}

/// A region's variables: each `<name> v0 v1 ... </name>` with exactly
/// [`KEYFRAMES`] numbers (other elements are left out).
fn variables(body: &str) -> HashMap<String, [f32; KEYFRAMES]> {
    let mut out = HashMap::new();
    let mut at = 0;
    while let Some(open) = body[at..].find('<').map(|i| i + at) {
        let Some(close) = body[open..].find('>').map(|i| i + open) else {
            break;
        };
        let name = &body[open + 1..close];
        at = close + 1;
        if name.starts_with('/') || name.contains(' ') || name.is_empty() {
            continue;
        }
        let end_tag = format!("</{name}>");
        let Some(end) = body[at..].find(&end_tag).map(|i| i + at) else {
            continue;
        };
        let numbers: Vec<f32> = body[at..end].split_whitespace().filter_map(|w| w.parse().ok()).collect();
        if let Ok(values) = <[f32; KEYFRAMES]>::try_from(numbers.as_slice()) {
            out.insert(name.to_string(), values);
        }
        at = end + end_tag.len();
    }
    out
}

/// Reads a `timecycle_keyframe_data` file; `None` for any other text.
pub fn parse(bytes: &[u8]) -> Option<Cycle> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.find("<timecycle_keyframe_data")?;
    let (cycle_tag, _) = between(text, 0, "<cycle ", ">")?;
    let tag_end = text[cycle_tag..].find('>')? + cycle_tag;
    let name = attribute(&text[cycle_tag..tag_end], "name")?.to_string();
    let mut regions = Vec::new();
    let mut at = tag_end;
    while let Some((start, after)) = between(text, at, "<region ", "</region>") {
        let head_end = text[start..].find('>')? + start;
        let region_name = attribute(&text[start..head_end], "name").unwrap_or("").to_string();
        let body = &text[head_end + 1..after - "</region>".len()];
        regions.push(Region { name: region_name, values: variables(body) });
        at = after;
    }
    let high = between(text, 0, "<High_Level_Vars>", "</High_Level_Vars>").map_or_else(HashMap::new, |(start, end)| single_values(&text[start..end]));
    Some(Cycle { name, regions, high, weather: Weather::default() })
}

/// Each `<name> v </name>` of one number.
fn single_values(body: &str) -> HashMap<String, f32> {
    let mut out = HashMap::new();
    let mut at = 0;
    while let Some((start, end)) = between(body, at, "<", ">") {
        let name = &body[start..end - 1];
        at = end;
        if name.starts_with('/') || name.contains(' ') || name.is_empty() {
            continue;
        }
        let end_tag = format!("</{name}>");
        let Some(close) = body[at..].find(&end_tag).map(|i| i + at) else {
            continue;
        };
        if let Ok(value) = body[at..close].trim().parse::<f32>() {
            out.insert(name.to_string(), value);
        }
        at = close + end_tag.len();
    }
    out
}

/// The weathers' file (`CContentsOfWeatherXmlFile`): each weather's
/// record ([`Weather`]) with the composed weathers built on it; those
/// without a cycle's name or a `Rain` are left out.
pub fn weathers(bytes: &[u8]) -> Vec<Weather> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    if !text.contains("<CContentsOfWeatherXmlFile") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut composed = Vec::new();
    let mut at = 0;
    while let Some((start, end)) = between(text, at, "<Item>", "</Item>") {
        let item = &text[start..end];
        if let Some(weather) = weather_record(item) {
            out.push(weather);
        } else if let Some(entry) = composed_entry(item) {
            composed.push(entry);
        }
        at = end;
    }
    for (data, entry) in composed {
        if let Some(weather) = out.iter_mut().find(|w| w.name.eq_ignore_ascii_case(&data)) {
            weather.composed.push(entry);
        }
    }
    out
}

/// The text of element `tag` in `item`, trimmed.
fn element_text(item: &str, tag: &str) -> Option<String> {
    let close = format!("</{tag}>");
    between(item, 0, &format!("<{tag}>"), &close).map(|(s, e)| item[s..e - close.len()].trim().to_string())
}

/// The number of element `tag` (`<tag value="..." />`) in `item`.
fn element_value(item: &str, tag: &str) -> Option<f32> {
    between(item, 0, &format!("<{tag} value=\""), "\"").and_then(|(s, e)| item[s..e - 1].parse::<f32>().ok())
}

/// A `WeatherTypeDatas` record, if `item` is one (it names a cycle and
/// its rain).
fn weather_record(item: &str) -> Option<Weather> {
    let cycle = element_text(item, "TimeCycleName")?;
    let rain = element_value(item, "Rain")?;
    let value = |tag: &str| element_value(item, tag).unwrap_or(0.0);
    let range = |min: &str, max: &str| [value(min), value(max)];
    let wind = RecordWind {
        speed: range("WindMin", "WindMax"),
        angle: value("WindAngle"),
        gust_chance: value("WindGustsChance"),
        gust_speed: range("WindGustsSpeedMin", "WindGustsSpeedMax"),
        gust_duration: range("WindGustsDurationMin", "WindGustsDurationMax"),
        gust_fade_in: range("WindGustsFadeInRatioMin", "WindGustsFadeInRatioMax"),
        gust_fade_out: range("WindGustsFadeOutRatioMin", "WindGustsFadeOutRatioMax"),
    };
    Some(Weather {
        name: element_text(item, "Name").unwrap_or_default(),
        cycle,
        rain,
        cloud_type: value("CloudType"),
        cloud_maps: [element_text(item, "CloudMapA").unwrap_or_default(), element_text(item, "CloudMapB").unwrap_or_default()],
        wind,
        composed: Vec::new(),
    })
}

/// A `WeatherTypes` entry that composes a weather with a wind module, if
/// `item` is one: the name of the record it is built on (`DataName`) and
/// the entry.
fn composed_entry(item: &str) -> Option<(String, Composed)> {
    let wind = element_text(item, "ModWind").filter(|w| !w.is_empty())?;
    let data = element_text(item, "DataName")?;
    let name = element_text(item, "Name")?;
    let module = |tag: &str| element_text(item, tag).unwrap_or_default();
    Some((data, Composed { name, wind, fetch: module("ModFetch"), precipitation: module("ModPrecipitation") }))
}

/// The bytes of an XML payload read before deciding whether it is a cycle.
const HEAD: usize = 512;
/// Bytes of a cycle read at most.
const LIMIT: usize = 8 << 20;

/// What the timecycle's files give: the weathers' cycles, the modifiers
/// and the visual settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub cycles: Vec<Cycle>,
    pub modifiers: Modifiers,
    pub settings: VisualSettings,
}

/// What one XML or text payload holds of the timecycle: a weather's
/// cycle, the weathers' rain, modifiers, or the visual settings.
fn take_payload(bytes: &[u8], item: &scan::Item, (read, weathers): (&mut Read, &mut Vec<Weather>)) -> Result<(), Error> {
    let head = scan::start(bytes, item, HEAD)?;
    let has = |tag: &[u8]| head.windows(tag.len()).any(|w| w == tag);
    if item.kind == Kind::Text {
        if has(settings::MARK) {
            read.settings.0.extend(settings::parse(&scan::read(bytes, item, LIMIT)?).0);
        }
        return Ok(());
    }
    let (cycles, modifiers) = (&mut read.cycles, &mut read.modifiers);
    if has(b"<CContentsOfWeatherXmlFile") {
        weathers.extend(self::weathers(&scan::read(bytes, item, LIMIT)?));
    }
    if has(b"<timecycle_modifier_data") {
        for (name, modifier) in modifiers::parse(&scan::read(bytes, item, LIMIT)?) {
            modifiers.0.entry(name).or_insert(modifier);
        }
    }
    if has(b"<timecycle_keyframe_data")
        && let Some(cycle) = parse(&scan::read(bytes, item, LIMIT)?)
    {
        cycles.push(cycle);
    }
    Ok(())
}

/// Every weather's cycle in the scanned archives of `dump` (indexes
/// under `cache`), by name; archives not scanned are passed over.
pub fn load(cache: &Path, dump: &Path) -> Result<Vec<Cycle>, Error> {
    load_all(cache, dump).map(|read| read.cycles)
}

/// As [`load`], with the timecycle's modifiers (`modifiers.rs`) and the
/// visual settings (`settings.rs`).
pub fn load_all(cache: &Path, dump: &Path) -> Result<Read, Error> {
    let mut read = Read::default();
    let mut weathers = Vec::new();
    for entry in std::fs::read_dir(dump)? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("rpf")) {
            continue;
        }
        let Some(index) = scan::load(cache, &path)? else {
            continue;
        };
        let file = crate::map::Mapped::open(&path)?;
        for item in index.items.iter().filter(|i| matches!(i.kind, Kind::Xml | Kind::Text)) {
            take_payload(file.bytes(), item, (&mut read, &mut weathers))?;
        }
    }
    for cycle in &mut read.cycles {
        cycle.weather = weathers.iter().find(|w| w.cycle.eq_ignore_ascii_case(&cycle.name)).cloned().unwrap_or_default();
    }
    read.cycles.sort_by_key(|c| c.name.to_lowercase());
    read.cycles.dedup_by(|a, b| a.name == b.name);
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up cycle in the files' form.
    pub(super) fn sample(name: &str) -> String {
        let row = |values: &str| values.to_string();
        format!(
            "<?xml version=\"1.0\"?>\n<timecycle_keyframe_data version=\"2.000000\">\n  <High_Level_Vars>\n    <mist> 0.5</mist>\n  </High_Level_Vars>\n  \
             <cycle name=\"{name}\" description=\"\" regions=\"2\">\n    <region name=\"GLOBAL\">\n      \
             <ramp> {}</ramp>\n      <short> 1 2 3</short>\n    </region>\n    <region name=\"URBAN\">\n      <ramp> {}</ramp>\n    </region>\n  </cycle>\n</timecycle_keyframe_data>\n",
            row("0 1 2 3 4 5 6 7 8 9 10 11 12"),
            row("1 1 1 1 1 1 1 1 1 1 1 1 1"),
        )
    }

    #[test]
    fn a_cycle_is_read_with_its_regions_and_full_rows() {
        let cycle = parse(sample("Sunny").as_bytes()).unwrap();
        assert_eq!(cycle.name, "Sunny");
        assert_eq!(cycle.regions.len(), 2);
        let global = cycle.region("global").unwrap();
        assert_eq!(global.values["ramp"][12], 12.0);
        // A row without a value per keyframe, and the high-level values
        // outside the regions, are left out.
        assert!(!global.values.contains_key("short") && !global.values.contains_key("mist"));
        assert_eq!(cycle.region("URBAN").unwrap().values["ramp"], [1.0; KEYFRAMES]);
        assert_eq!(cycle.region("nowhere").unwrap().name, "GLOBAL");
        assert!(parse(b"<other_data><cycle name=\"x\"></cycle></other_data>").is_none());
    }

    #[test]
    fn values_are_linear_between_keyframes_and_wrap_round_midnight() {
        let cycle = parse(sample("Sunny").as_bytes()).unwrap();
        let global = cycle.region("GLOBAL").unwrap();
        // On a keyframe's hour, its value.
        for (k, &hour) in KEYFRAME_HOURS.iter().enumerate() {
            assert!((global.at("ramp", hour).unwrap() - k as f32).abs() < 1e-4, "{k}");
        }
        // Half-way between 10:00 (5) and 13:00 (6).
        assert!((global.at("ramp", 11.5).unwrap() - 5.5).abs() < 1e-4);
        // After the last keyframe (23:00, 12) toward the first (00:00, 0).
        assert!((global.at("ramp", 23.5).unwrap() - 6.0).abs() < 1e-4);
        assert!((global.at("ramp", 24.0).unwrap()).abs() < 1e-4);
        assert!(global.at("missing", 3.0).is_none());
        assert_eq!(keyframe_span(-1.0).0, 12);
    }

    /// On a real dump (`VG_DUMP`, scanned into the default cache): the
    /// weathers are found, each with a sun colour per keyframe.
    #[test]
    #[ignore]
    fn a_dump_has_its_weathers() {
        let dump = std::path::PathBuf::from(std::env::var("VG_DUMP").expect("VG_DUMP"));
        let cycles = load(&scan::default_cache().unwrap(), &dump).unwrap();
        assert!(cycles.len() > 5);
        assert!(cycles.iter().all(|c| c.region("GLOBAL").is_some_and(|r| r.values.contains_key("light_dir_col_r"))));
    }

    #[test]
    fn the_weathers_file_gives_each_cycle_its_rain_and_clouds() {
        let xml = "<CContentsOfWeatherXmlFile><WeatherTypeDatas><Item><Name>Rain</Name><Rain value=\"0.600000\" /><CloudType value=\"0.3\" /><TimeCycleName>RAIN</TimeCycleName><CloudMapA>map_A</CloudMapA><CloudMapB>map_B</CloudMapB></Item><Item><Name>SUNNY</Name><Rain value=\"0.0\" /><TimeCycleName>SUNNY</TimeCycleName></Item></WeatherTypeDatas></CContentsOfWeatherXmlFile>";
        let rain = Weather { name: "Rain".into(), cycle: "RAIN".into(), rain: 0.6, cloud_type: 0.3, cloud_maps: ["map_A".into(), "map_B".into()],..Weather::default() };
        let sunny = Weather { name: "SUNNY".into(), cycle: "SUNNY".into(),..Weather::default() };
        assert_eq!(weathers(xml.as_bytes()), vec![rain, sunny]);
        assert!(weathers(b"<other/>").is_empty());
    }

    #[test]
    fn the_weathers_file_gives_each_record_its_wind_and_composed_weathers() {
        let xml = "<CContentsOfWeatherXmlFile><WeatherTypeDatas><Item><Name>CLEAR</Name><WindMin value=\"0.5\" /><WindMax value=\"2.0\" /><WindAngle value=\"140\" /><WindGustsSpeedMin value=\"9\" /><WindGustsSpeedMax value=\"15\" /><Rain value=\"0\" /><TimeCycleName>CLOUDSCAPE_CLEAR</TimeCycleName></Item></WeatherTypeDatas>\
                   <WeatherTypes><Item><Name>CLEAR</Name><DataName>CLEAR</DataName><ModWind /><ModFetch /></Item><Item><Name>AM_Clear</Name><DataName>clear</DataName><ModWind>W_MOD_wind_mid</ModWind><ModFetch>W_MOD_fetch_High</ModFetch><ModPrecipitation>W_MOD_precip_60_rain</ModPrecipitation></Item></WeatherTypes></CContentsOfWeatherXmlFile>";
        let read = weathers(xml.as_bytes());
        assert_eq!(read.len(), 1);
        let clear = &read[0];
        assert_eq!((clear.wind.speed, clear.wind.angle, clear.wind.gust_speed), ([0.5, 2.0], 140.0, [9.0, 15.0]));
        assert_eq!(clear.composed, vec![Composed { name: "AM_Clear".into(), wind: "W_MOD_wind_mid".into(), fetch: "W_MOD_fetch_High".into(), precipitation: "W_MOD_precip_60_rain".into() }]);
    }

    #[test]
    fn a_cycles_single_values_are_read_before_its_keyframes() {
        let row = "1 1 1 1 1 1 1 1 1 1 1 1 1";
        let xml = format!("<timecycle_keyframe_data><High_Level_Vars>\n <cloud_cover> 0.45 </cloud_cover>\n <Fog> x </Fog>\n</High_Level_Vars><cycle name=\"CLOUDS\" regions=\"1\"><region name=\"GLOBAL\"><light_dir_mult> {row} </light_dir_mult></region></cycle></timecycle_keyframe_data>");
        let cycle = parse(xml.as_bytes()).unwrap();
        assert_eq!(cycle.high.get("cloud_cover"), Some(&0.45));
        assert!(!cycle.high.contains_key("Fog"));
        assert!(cycle.region("GLOBAL").unwrap().values.contains_key("light_dir_mult"));
    }

    #[test]
    fn keyframe_hours_rise_through_the_day() {
        assert!(KEYFRAME_HOURS.windows(2).all(|w| w[0] < w[1]));
        const { assert!(KEYFRAME_HOURS[0] >= 0.0 && KEYFRAME_HOURS[KEYFRAMES - 1] < 24.0) };
    }
}

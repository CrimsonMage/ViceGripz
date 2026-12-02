//! The timecycle's modifiers (`timecycle_modifier_data`, plain XML
//! payloads beside the weathers): named sets of variables that override
//! the cycle where they apply, an interior's rooms naming theirs by the
//! hash of its name (`rooms::Room::timecycle`). A modifier lists its
//! variables (each two numbers: the value, then a second not used here)
//! and may name others it takes in turn (`submodifiers`):
//!
//! ```text
//! <modifier
//!     name="..."
//!     groupApplyTag="INTERIOR"
//!   >
//!     <submodifiers>
//!       <item>EXP_Generic_Mid</item>
//!     </submodifiers>
//!     <postfx_exposure_max>3.000000 0.000000</postfx_exposure_max>
//! </modifier>
//! ```
//!
//! Read here: the exposure's compensation curve, seven control points
//! (`postfx_exposure_compensation_ev_cp0_x` to `cp6_y`), which the
//! cycles' own files do not hold.

use std::collections::HashMap;

/// Control points of a compensation curve: (scene stops, compensation).
pub const CURVE_POINTS: usize = 7;
/// Submodifiers followed at most deep (they may name each other).
const DEPTH: usize = 4;

/// One modifier: its variables' values and the modifiers it takes in
/// turn, by the hash of their names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Modifier {
    pub values: HashMap<String, f32>,
    pub submodifiers: Vec<u32>,
}

/// Every modifier read, by the hash of its name in lower case.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Modifiers(pub HashMap<u32, Modifier>);

/// The text between `open` and `close` after `from`: where it starts and
/// where the closing tag ends.
fn span(text: &str, from: usize, open: &str, close: &str) -> Option<(usize, usize)> {
    let start = text[from..].find(open)? + from + open.len();
    let end = text[start..].find(close)? + start;
    Some((start, end))
}

/// A modifier's body: its `<name> value second </name>` elements and its
/// submodifiers' names.
fn modifier_of(body: &str) -> Modifier {
    let mut out = Modifier::default();
    if let Some((start, end)) = span(body, 0, "<submodifiers>", "</submodifiers>") {
        let mut at = start;
        while let Some((item, item_end)) = span(&body[..end], at, "<item>", "</item>") {
            out.submodifiers.push(crate::schema::hash_lower(body[item..item_end].trim()));
            at = item_end;
        }
    }
    let mut at = 0;
    while let Some(open) = body[at..].find('<').map(|i| i + at) {
        let Some(close) = body[open..].find('>').map(|i| i + open) else {
            break;
        };
        let name = &body[open + 1..close];
        at = close + 1;
        if name.is_empty() || name.starts_with('/') || name.contains(char::is_whitespace) || name == "submodifiers" || name == "item" {
            continue;
        }
        let end_tag = format!("</{name}>");
        let Some(end) = body[at..].find(&end_tag).map(|i| i + at) else {
            continue;
        };
        if let Some(value) = body[at..end].split_whitespace().next().and_then(|w| w.parse().ok()) {
            out.values.insert(name.to_string(), value);
        }
        at = end + end_tag.len();
    }
    out
}

/// The modifiers of a `timecycle_modifier_data` file (none for any other
/// text), by the hash of their names in lower case.
pub fn parse(bytes: &[u8]) -> Vec<(u32, Modifier)> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    if !text.contains("<timecycle_modifier_data") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find("<modifier").map(|i| i + at) {
        let after = start + "<modifier".len();
        at = after;
        if !text[after..].starts_with(char::is_whitespace) {
            continue;
        }
        let Some(tag_end) = text[after..].find('>').map(|i| i + after) else {
            break;
        };
        let end = text[tag_end..].find("</modifier>").map_or(text.len(), |i| i + tag_end);
        let tag = &text[start..tag_end];
        if let Some((name, name_end)) = span(tag, 0, "name=\"", "\"") {
            out.push((crate::schema::hash_lower(&tag[name..name_end]), modifier_of(&text[tag_end + 1..end])));
        }
        at = end;
    }
    out
}

impl Modifiers {
    /// Every variable the modifier named by `name` (a hash) sets: its
    /// submodifiers' first, in their order and followed in turn, then its
    /// own over them (empty for a name not read).
    pub fn values(&self, name: u32) -> HashMap<String, f32> {
        let mut out = HashMap::new();
        self.gather(name, DEPTH, &mut out);
        out
    }

    fn gather(&self, name: u32, depth: usize, out: &mut HashMap<String, f32>) {
        let Some(modifier) = self.0.get(&name) else {
            return;
        };
        if let Some(depth) = depth.checked_sub(1) {
            for &sub in &modifier.submodifiers {
                self.gather(sub, depth, out);
            }
        }
        out.extend(modifier.values.iter().map(|(k, v)| (k.clone(), *v)));
    }

    /// The compensation curve the modifier named by `name` (a hash) gives:
    /// its own seven control points, else the first of its submodifiers'
    /// (in their order, followed in turn).
    pub fn exposure_curve(&self, name: u32) -> Option<[[f32; 2]; CURVE_POINTS]> {
        self.curve_at(name, DEPTH)
    }

    fn curve_at(&self, name: u32, depth: usize) -> Option<[[f32; 2]; CURVE_POINTS]> {
        let modifier = self.0.get(&name)?;
        let point = |k: usize| {
            let get = |axis: &str| modifier.values.get(&format!("postfx_exposure_compensation_ev_cp{k}_{axis}")).copied();
            Some([get("x")?, get("y")?])
        };
        let own: Option<Vec<[f32; 2]>> = (0..CURVE_POINTS).map(point).collect();
        if let Some(points) = own.and_then(|p| <[[f32; 2]; CURVE_POINTS]>::try_from(p).ok()) {
            return Some(points);
        }
        let depth = depth.checked_sub(1)?;
        modifier.submodifiers.iter().find_map(|&sub| self.curve_at(sub, depth))
    }
}

/// The compensation of a curve of control points `points` at `ev` scene
/// stops: the points read as a Bézier curve's (two of the title's curves
/// have a control point's x behind the one before it, which a line
/// through the points could not be), the curve's x met by halving.
pub fn curve_at(points: &[[f32; 2]; CURVE_POINTS], ev: f32) -> f32 {
    let along = |t: f32| {
        let mut p = *points;
        for level in (1..CURVE_POINTS).rev() {
            for k in 0..level {
                p[k] = [p[k][0] + (p[k + 1][0] - p[k][0]) * t, p[k][1] + (p[k + 1][1] - p[k][1]) * t];
            }
        }
        p[0]
    };
    let ev = ev.clamp(points[0][0], points[CURVE_POINTS - 1][0]);
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..32 {
        let middle = 0.5 * (low + high);
        if along(middle)[0] < ev {
            low = middle;
        } else {
            high = middle;
        }
    }
    along(0.5 * (low + high))[1]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> String {
        let mut points = String::new();
        for k in 0..CURVE_POINTS {
            points.push_str(&format!(
                "    <postfx_exposure_compensation_ev_cp{k}_x>{} 0.000000</postfx_exposure_compensation_ev_cp{k}_x>\r\n    <postfx_exposure_compensation_ev_cp{k}_y>{} 0.000000</postfx_exposure_compensation_ev_cp{k}_y>\r\n",
                -12.0 + 4.0 * k as f32,
                2.0 - k as f32
            ));
        }
        format!(
            "<?xml version=\"1.0\"?>\r\n<timecycle_modifier_data version=\"1.000000\">\r\n  <modifier\r\n    name=\"Room_Cells\"\r\n    groupApplyTag=\"INTERIOR\"\r\n  >\r\n    <submodifiers>\r\n      <item>Sub_PostFx</item>\r\n      <item>EXP_Mid</item>\r\n    </submodifiers>\r\n  </modifier>\r\n  <modifier\r\n    name=\"Sub_PostFx\"\r\n  >\r\n    <postfx_exposure_max>3.000000 0.000000</postfx_exposure_max>\r\n  </modifier>\r\n  <modifier\r\n    name=\"EXP_Mid\"\r\n  >\r\n{points}  </modifier>\r\n</timecycle_modifier_data>\r\n"
        )
    }

    #[test]
    fn modifiers_are_read_with_their_values_and_submodifiers() {
        let read = parse(sample().as_bytes());
        assert_eq!(read.len(), 3);
        let (name, cells) = &read[0];
        assert_eq!(*name, crate::schema::hash_lower("room_cells"));
        assert_eq!(cells.submodifiers, vec![crate::schema::hash_lower("Sub_PostFx"), crate::schema::hash_lower("EXP_Mid")]);
        assert_eq!(read[1].1.values.get("postfx_exposure_max"), Some(&3.0));
        assert!(parse(b"<timecycle_keyframe_data/>").is_empty());
    }

    #[test]
    fn a_rooms_curve_is_found_through_its_submodifiers() {
        let modifiers = Modifiers(parse(sample().as_bytes()).into_iter().collect());
        let curve = modifiers.exposure_curve(crate::schema::hash_lower("Room_Cells")).expect("a curve");
        assert_eq!(curve[0], [-12.0, 2.0]);
        assert_eq!(curve[6], [12.0, -4.0]);
        assert_eq!(modifiers.exposure_curve(crate::schema::hash_lower("Sub_PostFx")), None);
    }

    #[test]
    fn a_modifiers_values_take_its_submodifiers_under_its_own() {
        let mut modifiers = Modifiers(parse(sample().as_bytes()).into_iter().collect());
        let cells = crate::schema::hash_lower("Room_Cells");
        let values = modifiers.values(cells);
        assert_eq!(values.get("postfx_exposure_max"), Some(&3.0));
        assert_eq!(values.get("postfx_exposure_compensation_ev_cp6_x"), Some(&12.0));
        modifiers.0.get_mut(&cells).unwrap().values.insert("postfx_exposure_max".into(), 5.0);
        assert_eq!(modifiers.values(cells).get("postfx_exposure_max"), Some(&5.0));
        assert!(modifiers.values(7).is_empty());
    }

    #[test]
    fn a_curve_of_points_on_a_line_is_that_line() {
        let points: [[f32; 2]; CURVE_POINTS] = std::array::from_fn(|k| [-12.0 + 4.0 * k as f32, 2.0 - 0.5 * k as f32]);
        for ev in [-12.0f32, -3.0, 0.0, 7.5, 12.0] {
            let expected = 2.0 - 0.5 * (ev + 12.0) / 4.0;
            assert!((curve_at(&points, ev) - expected).abs() < 1e-3, "{ev}");
        }
        // Beyond its ends it keeps its end values.
        assert!((curve_at(&points, 40.0) + 1.0).abs() < 1e-3);
    }
}

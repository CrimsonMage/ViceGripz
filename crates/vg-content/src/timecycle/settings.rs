//! The title's visual settings (`visualsettings.dat`, a plain text payload
//! of the common archive marked `# Visual Configuration Table`): one
//! setting a line, a dotted name and a number, `#` and `//` lines
//! comments.
//!
//! ```text
//! stars.dense.tiling    2.0
//! Exposure.curve.scale  -1.0
//! ```
//!
//! Read here for the sky's stars and the exposure's curve; every name is
//! looked up as the title's file spells it.

use std::collections::HashMap;

/// What marks the settings' payload near its start.
pub const MARK: &[u8] = b"Visual Configuration Table";

/// Every setting read, by name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VisualSettings(pub HashMap<String, f32>);

impl VisualSettings {
    /// The setting `name`, else `default`.
    pub fn get(&self, name: &str, default: f32) -> f32 {
        self.0.get(name).copied().unwrap_or(default)
    }

    /// The settings `<prefix>.x`, `.y`, `.z` (or another three suffixes).
    pub fn triple(&self, prefix: &str, suffixes: [&str; 3], default: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| self.get(&format!("{prefix}.{}", suffixes[i]), default[i]))
    }
}

/// The settings of a text payload: each line's first word and the number
/// after it (lines that are comments or have no number are passed over).
pub fn parse(bytes: &[u8]) -> VisualSettings {
    let text = String::from_utf8_lossy(bytes);
    let mut out = VisualSettings::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let mut words = line.split_whitespace();
        let (Some(name), Some(value)) = (words.next(), words.next()) else {
            continue;
        };
        if let Ok(value) = value.parse::<f32>() {
            out.0.insert(name.to_string(), value);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_read_by_name_with_comments_passed_over() {
        let text = b"# Visual Configuration Table\n#Name\tValue\nstars.dense.tiling \t\t\t3.0\n// a comment 3\nExposure.curve.scale\t   -2.5\nnot.a.number\tred\nstars.galaxyAxis.x 0.0\nstars.galaxyAxis.y 1.0\n";
        let settings = parse(text);
        assert_eq!(settings.get("stars.dense.tiling", 0.0), 3.0);
        assert_eq!(settings.get("Exposure.curve.scale", 0.0), -2.5);
        assert_eq!(settings.get("not.a.number", 7.0), 7.0);
        assert_eq!(settings.triple("stars.galaxyAxis", ["x", "y", "z"], [9.0; 3]), [0.0, 1.0, 9.0]);
    }
}

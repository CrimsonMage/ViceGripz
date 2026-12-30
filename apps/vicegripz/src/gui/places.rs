//! Finding one's way in the world view: places to jump to (typed, or
//! kept as bookmarks in the user's configuration folder) and the models
//! of the region by the names their own images state, with a filter.
//!
//! Nothing here is kept in the repository: the names are read from the
//! dump when the window runs, and bookmarks are the user's file.

use std::path::{Path, PathBuf};

/// A place kept by name: where the view looked and how wide.
#[derive(Debug, Clone, PartialEq)]
pub struct Bookmark {
    pub name: String,
    pub at: [f32; 3],
    pub radius: f32,
}

/// Where bookmarks are kept: `vicegripz/bookmarks.txt` under
/// `$XDG_CONFIG_HOME`, or `~/.config` (on Windows, where those are not
/// set, `%APPDATA%`).
pub fn bookmarks_path() -> Option<PathBuf> {
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let home_config = || absolute("HOME").map(|home| home.join(".config"));
    let base = absolute("XDG_CONFIG_HOME").or_else(|| if cfg!(windows) { absolute("APPDATA").or_else(home_config) } else { home_config() })?;
    Some(base.join("vicegripz").join("bookmarks.txt"))
}

/// Bookmarks as text: a line each, `x y z radius name`.
pub fn bookmarks_text(marks: &[Bookmark]) -> String {
    marks
        .iter()
        .map(|m| format!("{} {} {} {} {}\n", m.at[0], m.at[1], m.at[2], m.radius, m.name))
        .collect()
}

/// The bookmarks of a text; lines that do not read are left out.
pub fn parse_bookmarks(text: &str) -> Vec<Bookmark> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(5, ' ');
            let mut number = || parts.next()?.parse::<f32>().ok();
            let (x, y, z, radius) = (number()?, number()?, number()?, number()?);
            let name = parts.next().unwrap_or("").trim().to_owned();
            Some(Bookmark {
                name,
                at: [x, y, z],
                radius,
            })
        })
        .collect()
}

pub fn load_bookmarks(path: &Path) -> Vec<Bookmark> {
    std::fs::read_to_string(path).map(|t| parse_bookmarks(&t)).unwrap_or_default()
}

pub fn save_bookmarks(path: &Path, marks: &[Bookmark]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bookmarks_text(marks))
}

/// A place typed as `x, y` or `x, y, z`.
pub fn parse_place(text: &str) -> Option<[f32; 3]> {
    let parts: Vec<f32> = text
        .split([',', ' '])
        .filter(|p| !p.trim().is_empty())
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    match parts[..] {
        [x, y] => Some([x, y, f32::NAN]),
        [x, y, z] => Some([x, y, z]),
        _ => None,
    }
}

/// Whether a model's line matches the filter: every word of it in the
/// name (or the hash written in hex), any case.
pub fn matches(filter: &str, name: Option<&str>, hash: u32) -> bool {
    let text = format!("{} {hash:08x}", name.unwrap_or("")).to_lowercase();
    filter.to_lowercase().split_whitespace().all(|word| text.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmarks_are_lines_that_read_back() {
        let marks = vec![
            Bookmark {
                name: "a square with trees".into(),
                at: [-12.5, 300.0, 4.25],
                radius: 150.0,
            },
            Bookmark {
                name: String::new(),
                at: [1.0, 2.0, 3.0],
                radius: 10.0,
            },
        ];
        assert_eq!(parse_bookmarks(&bookmarks_text(&marks)), marks);
        assert!(parse_bookmarks("not a bookmark\n1 2").is_empty());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deeper").join("bookmarks.txt");
        save_bookmarks(&path, &marks).unwrap();
        assert_eq!(load_bookmarks(&path), marks);
    }

    #[test]
    fn places_and_filters_read_as_typed() {
        let p = parse_place("-12, 34").unwrap();
        assert_eq!((p[0], p[1]), (-12.0, 34.0));
        assert!(p[2].is_nan());
        assert_eq!(parse_place("1 2 3"), Some([1.0, 2.0, 3.0]));
        assert_eq!(parse_place("1, x"), None);
        assert!(matches("Lamp post", Some("street_LAMP_post_01"), 0xabcd));
        assert!(matches("abcd", None, 0xabcd));
        assert!(!matches("bench", Some("lamp"), 1));
    }
}

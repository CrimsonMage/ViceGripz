//! The cache folder's first run. ViceGripz was split from Vulkan-Victory's
//! `victory-view`, whose cache folder (`victory-view` beside this one, under
//! the user's cache folder) holds the same files in the same formats. When
//! this folder is empty or missing and that one exists, its indexes, world
//! indexes and dictionaries of names are **copied** (never moved: the old
//! viewer keeps its own), so the dump need not be scanned again.
//!
//! A file is copied only if it starts with the magic of the format this
//! version reads for its ending; anything else is left where it is. The
//! window's state (`window-state`, the folder last open, the export folder
//! and the theme) comes along too.

use std::path::{Path, PathBuf};

use crate::{interior, names, scan, world};

/// The old cache folder's name, beside the default one.
pub const OLD_NAME: &str = "victory-view";

/// What a file must start with to be copied, by its ending.
const FORMATS: [(&str, &[u8; 8]); 4] = [
    ("index", scan::INDEX_MAGIC),
    ("world", world::MAGIC),
    ("interiors", interior::MAGIC),
    ("dict", names::MAGIC),
];

/// The window's state: plain `key=value` lines, the same keys.
const STATE: &str = "window-state";

/// What a first run copied.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub from: PathBuf,
    pub files: usize,
    pub bytes: u64,
    /// Files of a known ending whose format is not this version's.
    pub skipped: usize,
}

/// The old cache folder for `cache`: `victory-view` beside it.
pub fn old_cache(cache: &Path) -> Option<PathBuf> {
    Some(cache.parent()?.join(OLD_NAME))
}

/// Copies the old cache folder's files into `cache` if `cache` is empty
/// or missing and the old folder exists; `None` when there was nothing to
/// do. A file that fails to copy is removed again, so a later run finds
/// the folder as it was or with whole files only.
pub fn adopt_old_cache(cache: &Path, old: &Path) -> std::io::Result<Option<Copied>> {
    if !old.is_dir() || is_occupied(cache)? {
        return Ok(None);
    }
    std::fs::create_dir_all(cache)?;
    let mut copied = Copied {
        from: old.to_path_buf(),
        ..Copied::default()
    };
    let mut entries: Vec<_> = std::fs::read_dir(old)?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .collect();
    entries.sort();
    for from in entries {
        let Some(name) = from.file_name() else {
            continue;
        };
        let wanted = match wanted(&from) {
            Some(true) => true,
            Some(false) => {
                copied.skipped += 1;
                false
            }
            None => name == STATE,
        };
        if !wanted {
            continue;
        }
        let to = cache.join(name);
        match std::fs::copy(&from, &to) {
            Ok(bytes) => {
                copied.files += 1;
                copied.bytes += bytes;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&to);
                return Err(e);
            }
        }
    }
    Ok(Some(copied))
}

/// Whether `cache` exists and holds anything.
fn is_occupied(cache: &Path) -> std::io::Result<bool> {
    match std::fs::read_dir(cache) {
        Ok(mut entries) => Ok(entries.next().is_some()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// For a file of a known ending, whether it is in this version's format;
/// `None` for any other file.
fn wanted(path: &Path) -> Option<bool> {
    let ending = path.extension()?.to_str()?;
    let (_, magic) = FORMATS.iter().find(|(e, _)| *e == ending)?;
    let mut start = [0u8; 8];
    let ok = std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut start))
        .is_ok();
    Some(ok && &start == *magic)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, bytes: &[u8]) {
        std::fs::write(dir.join(name), bytes).unwrap();
    }

    #[test]
    fn copies_known_formats_into_an_empty_folder_and_leaves_the_old_one() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join(OLD_NAME);
        let new = root.path().join("vicegripz");
        std::fs::create_dir(&old).unwrap();
        write(&old, "a.rpf-0000000000000001.index", b"VVINDEX1 rest");
        write(&old, "a.rpf-0000000000000001.world", b"VVWORLD4 rest");
        write(&old, "a.rpf-0000000000000001.interiors", b"VVINTER5 rest");
        write(&old, "names-0000000000000002.dict", b"VVNAMES1 rest");
        write(&old, "window-state", b"theme=sunset\n");
        // An older format, a file too short to tell, and a stranger.
        write(&old, "b.rpf-0000000000000003.world", b"VVWORLD3 rest");
        write(&old, "c.rpf-0000000000000004.index", b"VV");
        write(&old, "playing.wav", b"RIFF");

        assert_eq!(old_cache(&new), Some(old.clone()));
        let copied = adopt_old_cache(&new, &old).unwrap().unwrap();
        assert_eq!((copied.files, copied.skipped), (5, 2));
        assert_eq!(copied.bytes, 4 * 13 + 13);
        let mut names: Vec<_> = std::fs::read_dir(&new)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "a.rpf-0000000000000001.index",
                "a.rpf-0000000000000001.interiors",
                "a.rpf-0000000000000001.world",
                "names-0000000000000002.dict",
                "window-state"
            ]
        );
        // Copied, not moved.
        assert_eq!(std::fs::read_dir(&old).unwrap().count(), 8);
        // A second run finds the folder occupied and does nothing.
        assert_eq!(adopt_old_cache(&new, &old).unwrap(), None);
    }

    #[test]
    fn does_nothing_without_an_old_folder_or_with_an_occupied_one() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join(OLD_NAME);
        let new = root.path().join("vicegripz");
        assert_eq!(adopt_old_cache(&new, &old).unwrap(), None);
        assert!(!new.exists());
        std::fs::create_dir(&old).unwrap();
        write(&old, "x.index", b"VVINDEX1");
        std::fs::create_dir(&new).unwrap();
        write(&new, "y.index", b"VVINDEX1");
        assert_eq!(adopt_old_cache(&new, &old).unwrap(), None);
        assert!(!new.join("x.index").exists());
    }
}

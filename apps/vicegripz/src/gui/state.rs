//! What the window remembers between runs (the folder last opened, the
//! folder last exported to) and where exports go.

use std::path::{Path, PathBuf};

/// Kept as two lines in a file in the cache folder.
pub struct State {
    file: PathBuf,
    /// The dump's folder last browsed.
    pub folder: Option<PathBuf>,
    /// The folder last exported to, as typed.
    pub export: String,
    /// The theme's name.
    pub theme: String,
    /// The dump's files at the left unfolded, once the user chose.
    pub files: Option<bool>,
    /// The views' side panels unfolded, once the user chose.
    pub side: Option<bool>,
}

impl State {
    pub fn load(cache: &Path) -> State {
        let file = cache.join("window-state");
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let line = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .filter(|v| !v.is_empty())
        };
        State {
            folder: line("folder").map(PathBuf::from),
            export: line("export").unwrap_or_default().to_owned(),
            theme: line("theme").unwrap_or_default().to_owned(),
            files: line("files").map(|v| v == "open"),
            side: line("side").map(|v| v == "open"),
            file,
        }
    }

    /// Writes the state; a cache folder that cannot be written only
    /// forgets.
    pub fn save(&self) {
        let folder = self.folder.as_deref().map(|p| p.display().to_string());
        let text = format!(
            "folder={}\nexport={}\ntheme={}\nfiles={}\nside={}\n",
            folder.unwrap_or_default(),
            self.export,
            self.theme,
            self.files.map_or("", |open| if open { "open" } else { "folded" }),
            self.side.map_or("", |open| if open { "open" } else { "folded" })
        );
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.file, text);
    }

    /// The file `name` in the export folder, which must be named and lie
    /// outside the repository.
    pub fn target(&self, name: &str) -> Result<PathBuf, String> {
        if self.export.trim().is_empty() {
            return Err("Name a folder to export to.".into());
        }
        let dir = PathBuf::from(self.export.trim());
        vg_content::ensure_outside_repo(&dir).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        self.save();
        Ok(dir.join(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_is_kept_and_exports_need_a_folder_outside_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::load(dir.path());
        assert!(state.folder.is_none() && state.export.is_empty());
        assert!(state.target("a.png").is_err());

        state.folder = Some(PathBuf::from("/somewhere/dump"));
        state.export = dir.path().join("out").display().to_string();
        let target = state.target("a.png").unwrap();
        assert_eq!(target, dir.path().join("out/a.png"));
        assert!(dir.path().join("out").is_dir());

        let again = State::load(dir.path());
        assert_eq!(again.folder.as_deref(), Some(Path::new("/somewhere/dump")));
        assert_eq!(again.export, state.export);
        assert_eq!(again.side, None);
        state.side = Some(false);
        state.save();
        assert_eq!(State::load(dir.path()).side, Some(false));

        // A folder inside this source tree is refused.
        state.export = concat!(env!("CARGO_MANIFEST_DIR"), "/exports").to_owned();
        assert!(state.target("a.png").is_err());
    }
}

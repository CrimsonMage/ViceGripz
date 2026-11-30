//! What the window remembers between runs (the folder last opened, the
//! folder last exported to), where exports go, and playing a sound.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use eframe::egui;

/// Kept as two lines in a file in the cache folder.
pub struct State {
    file: PathBuf,
    /// The dump's folder last browsed.
    pub folder: Option<PathBuf>,
    /// The folder last exported to, as typed.
    pub export: String,
    /// The theme's name.
    pub theme: String,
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
            file,
        }
    }

    /// Writes the state; a cache folder that cannot be written only
    /// forgets.
    pub fn save(&self) {
        let folder = self.folder.as_deref().map(|p| p.display().to_string());
        let text = format!(
            "folder={}\nexport={}\ntheme={}\n",
            folder.unwrap_or_default(),
            self.export,
            self.theme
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

    /// A field for the export folder and a button; whether it was clicked.
    pub fn export_row(&mut self, ui: &mut egui::Ui, what: &str) -> bool {
        ui.horizontal(|ui| {
            let clicked = ui.button(format!("Export {what}")).clicked();
            ui.label("to folder");
            ui.add(egui::TextEdit::singleline(&mut self.export).desired_width(360.0));
            clicked
        })
        .inner
    }
}

/// A sound playing through the system's player program.
#[derive(Default)]
pub struct Player {
    child: Option<Child>,
}

/// Player programs tried in turn: PipeWire's, PulseAudio's, ALSA's.
const PLAYERS: [&str; 3] = ["pw-play", "paplay", "aplay"];

impl Player {
    /// Plays the WAV file at `path`, stopping what plays.
    pub fn play(&mut self, path: &Path) -> Result<(), String> {
        self.stop();
        for program in PLAYERS {
            let spawned = Command::new(program)
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if let Ok(child) = spawned {
                self.child = Some(child);
                return Ok(());
            }
        }
        Err(format!("no player program found ({})", PLAYERS.join(", ")))
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn playing(&mut self) -> bool {
        let running = self
            .child
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !running {
            self.child = None;
        }
        running
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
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

        // A folder inside this source tree is refused.
        state.export = concat!(env!("CARGO_MANIFEST_DIR"), "/exports").to_owned();
        assert!(state.target("a.png").is_err());
    }

    #[test]
    fn a_player_that_is_not_started_is_not_playing() {
        let mut player = Player::default();
        assert!(!player.playing());
        player.stop();
    }
}

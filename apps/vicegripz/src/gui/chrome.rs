//! The window's frame around the views: the app bar, one row (the mark,
//! the open file, the views as one segmented choice, the theme, settings
//! and help) and the status bar (the state's dot, a short line whose
//! whole text is its tooltip, the frame time in mono).

use eframe::egui;

use super::kit::{self, glyph};
use super::theme;
use super::{App, Content, PaneTab};

/// The longest status line shown; the rest is in its tooltip.
const SHORT: usize = 96;

/// The first part of a long line: up to its first full stop, semicolon
/// or colon after a few words, and never longer than [`SHORT`]
/// characters (cut at a word, with an ellipsis).
pub fn short(line: &str) -> String {
    let line = line.trim();
    let mut cut = line.len();
    for stop in [". ", "; ", ": ", " ("] {
        if let Some(at) = line.find(stop)
            && at >= 12
        {
            cut = cut.min(at);
        }
    }
    let head = &line[..cut];
    if head.chars().count() <= SHORT {
        let more = cut < line.len();
        return if more { format!("{head} \u{2026}") } else { head.to_owned() };
    }
    let end = head.char_indices().nth(SHORT).map_or(head.len(), |(i, _)| i);
    let end = head[..end].rfind(' ').unwrap_or(end);
    format!("{} \u{2026}", &head[..end])
}

/// The keys of the window, for the help: the keys (`{cmd}` stands for
/// the platform's command key, Ctrl or Cmd), and what they do.
const KEYS: [(&str, &str); 14] = [
    ("{cmd}+B", "Fold or unfold the dump's files"),
    ("{cmd}+Shift+B", "Fold or unfold the view's side panel"),
    ("W A S D", "Fly forward, left, back, right"),
    ("Q E", "Fly down, up"),
    ("Shift", "Fly four times as fast"),
    ("Ctrl", "Fly at a quarter of the speed"),
    ("Wheel + \u{2212}", "Fly speed; zoom on the map and minimap"),
    ("Drag", "Look (fly) or turn about the middle (orbit)"),
    ("Click", "Pick a placement; with {cmd} or Shift, add or take out"),
    ("M", "Hide or show the minimap (pointer over the view)"),
    ("Double-click", "Zoom in on the map"),
    ("Gizmo drag", "Move along an axis, turn about the up axis"),
    ("Enter", "Go to the place typed"),
    ("Esc", "Close a pop-up"),
];

/// `text` with `{cmd}` named for the platform the window runs on.
fn with_command_key(text: &str, ctx: &egui::Context) -> String {
    text.replace("{cmd}", kit::command_key(ctx))
}

impl App {
    /// The app bar across the top.
    pub(super) fn app_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("appbar").frame(theme::bar_frame()).show_separator_line(false).show(ui, |ui| {
            theme::bar_background(ui.painter(), ui.max_rect().expand2(egui::vec2(14.0, 6.0)));
            let full = ui.available_rect_before_wrap();
            ui.horizontal(|ui| {
                ui.set_min_height(32.0);
                kit::logo(ui, "ViceGripz");
                ui.add_space(kit::GAP * 2.0);
                self.file_chip(ui);
                self.tabs(ui, full);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.help(ui);
                    self.settings(ui);
                    self.theme_switch(ui);
                });
            });
        });
    }

    /// The open file's name, and its header in a pop-up for an archive.
    fn file_chip(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette();
        let name = self.selected.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let Some(name) = name else {
            ui.label(egui::RichText::new("No file open").color(p.dim));
            return;
        };
        let (at, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
        kit::icon(ui.painter(), at, kit::Icon::Folder, p.muted);
        ui.label(egui::RichText::new(name).color(p.muted))
            .on_hover_text(self.selected.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
        if let Content::Archive(pane) = &self.content {
            let info = kit::icon_button(ui, glyph::INFO, "The archive's header and table of contents");
            egui::Popup::from_toggle_button_response(&info).show(|ui| {
                theme::caption(ui, "Archive");
                pane.records.header(ui);
            });
        }
    }

    /// The views as one segmented choice, in the middle of the bar.
    fn tabs(&mut self, ui: &mut egui::Ui, full: egui::Rect) {
        let (first, items, records) = match &self.content {
            Content::Archive(pane) => ("Payloads", pane.items.has_items(), pane.records.has_records()),
            Content::Textures(_) => ("Textures", false, false),
            _ => ("Files", false, false),
        };
        let open = matches!(self.content, Content::Archive(_) | Content::Textures(_));
        let mut tab = match &self.content {
            Content::Archive(pane) => pane.tab,
            _ => PaneTab::Payloads,
        };
        let options = [
            (PaneTab::Payloads, first, "What the file holds"),
            (PaneTab::Records, "Shaders", "The shader records found in the archive, and their programs as text"),
            (PaneTab::World, "World", "The map and the world in 3D: regions, a flight over the whole map"),
            (PaneTab::Models, "Models", "Every model in a list, one at a time or assembled"),
        ];
        let enabled = [open, records, items, items];
        // In the middle of the bar, where there is room for it.
        let width = 360.0;
        let at = egui::pos2((full.center().x - width * 0.5).max(ui.cursor().left() + kit::GAP), ui.cursor().top());
        let rect = egui::Rect::from_min_size(at, egui::vec2(width, 32.0));
        let changed = ui
            .scope_builder(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                kit::segmented_enabled(ui, &mut tab, &options, &enabled)
            })
            .inner;
        ui.advance_cursor_after_rect(rect);
        if changed && let Content::Archive(pane) = &mut self.content {
            if tab == PaneTab::World {
                pane.open_world(ui.ctx());
            } else {
                pane.tab = tab;
            }
        }
    }

    /// The theme's switch: Sunset, Neon Night, Ocean Dusk (remembered).
    fn theme_switch(&mut self, ui: &mut egui::Ui) {
        let mut chosen = theme::current();
        egui::ComboBox::from_id_salt("theme")
            .selected_text(theme::THEMES[chosen].name)
            .width(130.0)
            .show_ui(ui, |ui| {
                for (n, t) in theme::THEMES.iter().enumerate() {
                    ui.selectable_value(&mut chosen, n, t.name);
                }
            })
            .response
            .on_hover_text("The look of the window");
        if chosen != theme::current() {
            theme::set(ui.ctx(), chosen);
            self.state.theme = theme::THEMES[chosen].name.to_owned();
            self.state.save();
        }
    }

    /// Settings in a pop-up: the export folder, the shading, the frame
    /// times.
    fn settings(&mut self, ui: &mut egui::Ui) {
        let button = kit::icon_button(ui, glyph::SETTINGS, "Settings");
        egui::Popup::from_toggle_button_response(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(320.0);
                theme::caption(ui, "Settings");
                kit::label(ui, "Export folder");
                if kit::field(ui, &mut self.state.export, "Folder outside the repository", 300.0).lost_focus() {
                    self.state.save();
                }
                ui.add_space(kit::GAP);
                let mut studio = super::gpu::STUDIO.load(std::sync::atomic::Ordering::Relaxed);
                if kit::toggle(ui, &mut studio, glyph::LIGHT, "Studio shading", "Shading by the materials' families (paint, glass, skin and the rest); off: the plain path") {
                    super::gpu::STUDIO.store(studio, std::sync::atomic::Ordering::Relaxed);
                }
                kit::toggle(ui, &mut self.show_frames, "", "Frame times in the status bar", "The last frames' times at the right of the status bar");
            });
    }

    /// The keys in a pop-up.
    fn help(&mut self, ui: &mut egui::Ui) {
        let button = kit::icon_button(ui, glyph::HELP, "Keys and help");
        egui::Popup::from_toggle_button_response(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(420.0);
                theme::caption(ui, "Keys");
                ui.add_space(4.0);
                let ctx = ui.ctx().clone();
                egui::Grid::new("keys").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    for (keys, what) in KEYS {
                        kit::keycap(ui, &with_command_key(keys, &ctx));
                        ui.label(egui::RichText::new(with_command_key(what, &ctx)).color(theme::palette().muted));
                        ui.end_row();
                    }
                });
                ui.add_space(kit::GAP);
                kit::note(ui, "Nothing is written to the dump. Indexes go to the cache folder, exports to the folder in Settings.");
            });
    }

    /// The status bar along the bottom.
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui, settled: bool) {
        egui::Panel::bottom("status").frame(theme::status_frame()).show_separator_line(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(24.0);
                theme::status_pill(ui, if settled { "Ready" } else { "Working" }, !settled);
                ui.add_space(4.0);
                let p = theme::palette();
                let right = if self.show_frames { 200.0 } else { 0.0 };
                let width = (ui.available_width() - right).max(80.0);
                let line = short(&self.status);
                let response = ui
                    .allocate_ui_with_layout(egui::vec2(width, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(line).color(p.muted).size(theme::SMALL)).truncate())
                    })
                    .inner;
                if self.status.len() > SHORT / 2 {
                    response.on_hover_text(self.status.as_str());
                }
                if self.show_frames {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let median = self.frames.split_whitespace().nth(1).unwrap_or("");
                        kit::figure(ui, &format!("{median} ms")).on_hover_text(self.frames.as_str());
                    });
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_is_cut_at_its_first_stop_or_a_word() {
        assert_eq!(short("Ready."), "Ready.");
        assert_eq!(short("Region loaded: 12 models; 3 failed"), "Region loaded \u{2026}");
        assert_eq!(short("Every mip of this texture is read."), "Every mip of this texture is read.");
        let long = "word ".repeat(40);
        let cut = short(&long);
        assert!(cut.chars().count() <= SHORT + 2 && cut.ends_with('\u{2026}'));
    }
}

//! The World view's controls: the toolbar of the map and the region,
//! the toolbar over the 3D view, and the inspector at the right of a
//! region (flying, what is picked and its edits, the categories, the
//! patches, places and the region's models), as collapsible sections.

use std::collections::HashMap;

use eframe::egui;
use vg_content::category::{self, Category};
use vg_content::world::Placement;

use crate::gui::kit::{self, Value, glyph};
use crate::gui::theme;

use super::{Data, Edit, Mode, Tab, WorldView, edit_line, key, named, places, yawed};
use vg_content::world::ModelEntry;

/// What the main segmented choice of the World view says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Where {
    Map,
    Region,
    Fly,
}

/// A line of `Label: value` sentences as rows of a property grid: each
/// sentence's words before its first colon (if short) are the label,
/// else its first word.
pub(super) fn rows_of(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        for sentence in line.split(". ").map(|s| s.trim().trim_end_matches('.')).filter(|s| !s.is_empty()) {
            let (label, value) = match sentence.find(": ") {
                Some(at) if at <= 32 => (&sentence[..at], &sentence[at + 2..]),
                _ => match sentence.split_once(' ') {
                    Some((first, rest)) => (first, rest),
                    None => ("", sentence),
                },
            };
            out.push((label.to_owned(), value.to_owned()));
        }
    }
    out
}

/// What a placement is, as rows: its category, archetype and where its
/// record lies.
fn placement_rows(data: &Data, p: &Placement, terrain: bool, name: Option<&String>, gathered: Option<&named::Gathered>) -> Vec<(&'static str, Value)> {
    let what = category::of(&data.world, p, terrain, gathered.map(|g| &g.uses));
    let archetype = data.world.archetype(p.model);
    let kind = archetype.map_or("no definition found", |a| match a.kind {
        1 => "time archetype",
        2 => "interior's archetype",
        _ => "archetype",
    });
    let model = data.world.model(p.model);
    let archive = data.archives.get(usize::from(p.archive)).and_then(|a| a.path.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut rows = vec![
        ("Name", Value::Text(name.cloned().unwrap_or_else(|| "not named".into()))),
        ("Category", Value::Text(what.name().to_owned())),
        ("Archetype", Value::Tag(format!("{:08x}", p.model))),
        ("Kind", Value::Text(kind.to_owned())),
        ("Exists", Value::Text(category::hours_text(category::hours(&data.world, p)))),
        ("Entity", Value::Text(format!("{} of {}", p.ordinal, if p.inside != 0 { "the interior" } else { "the map" }))),
        ("Record", Value::Text(format!("payload {} of {archive}", p.item))),
        ("Position", Value::Mono(format!("{:.2}, {:.2}, {:.2}", p.position[0], p.position[1], p.position[2]))),
        ("Turn", Value::Mono(format!("{:.3}, {:.3}, {:.3}, {:.3}", p.rotation[0], p.rotation[1], p.rotation[2], p.rotation[3]))),
        ("Scale", Value::Mono(format!("{} across, {} up", p.scale[0], p.scale[1]))),
        ("LOD", Value::Mono(p.level.to_string())),
        ("Model", Value::Text(model.map_or_else(|| "no image names it".to_owned(), |m| format!("a {:?}, payload {}", m.root, m.item)))),
    ];
    if let Some(t) = named::interactable_text(data, gathered, p, what) {
        rows.push(("Interactable", Value::Text(t.trim_start_matches("Player interactable: ").to_owned())));
    }
    if let Some(t) = gathered.and_then(|g| named::extensions_text(g, p.model)) {
        rows.push(("Extensions", Value::Text(t)));
    }
    rows
}

impl WorldView {
    /// The toolbar of the World view: map, region or flight; the middle,
    /// radius and budget; levels of detail; the two main actions.
    pub(super) fn controls(&mut self, ui: &mut egui::Ui) {
        kit::toolbar(ui, |ui| {
            let flying = self.tab == Tab::Region && self.follow && self.view.mode == Mode::Fly;
            let now = match self.tab {
                Tab::Map => Where::Map,
                Tab::Region if flying => Where::Fly,
                Tab::Region => Where::Region,
            };
            let mut chosen = now;
            let options = [
                (Where::Map, "Map", "The placements from above; a click picks the middle"),
                (Where::Region, "Region", "The region about the middle in 3D"),
                (Where::Fly, "Fly", "Fly the whole map from the middle (W A S D, Q E, Shift)"),
            ];
            if kit::segmented(ui, &mut chosen, &options) {
                match chosen {
                    Where::Map => self.tab = Tab::Map,
                    Where::Region => {
                        self.tab = Tab::Region;
                        if now == Where::Fly {
                            self.view.set_mode(Mode::Orbit);
                        }
                    }
                    Where::Fly => {
                        let centre = self.centre;
                        self.start_fly(ui.ctx(), centre, None);
                    }
                }
            }
            kit::divider(ui);
            kit::label(ui, "Middle");
            if kit::field(ui, &mut self.centre_text, "x, y", 120.0).on_hover_text("The middle of the region, in metres: x, y").changed() {
                let parts: Vec<f32> = self.centre_text.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                if let [x, y] = parts[..] {
                    self.centre = [x, y];
                }
            }
            kit::label(ui, "Radius");
            ui.add(egui::DragValue::new(&mut self.radius).range(10.0..=4000.0).speed(5.0).suffix(" m")).on_hover_text("How far about the middle the region reaches");
            kit::label(ui, "Budget");
            ui.add(egui::DragValue::new(&mut self.budget).range(0.5..=24.0).speed(0.1).suffix(" M tris")).on_hover_text("Millions of triangles loaded at most");
            self.streaming_menu(ui);
            kit::divider(ui);
            if theme::primary(ui, "Load region").on_hover_text("Load the region about the middle").clicked() {
                self.load_region(ui.ctx());
            }
            if kit::button(ui, "\u{2708}", "Fly the whole map", "From the middle picked on the map: flat colours by category, levels of detail by distance, regions streamed in and out about the eye").clicked() {
                let centre = self.centre;
                self.start_fly(ui.ctx(), centre, None);
            }
            if !self.message.is_empty() {
                kit::message(ui, &self.message);
            }
        });
    }

    /// The region's streaming choices in the toolbar's overflow menu:
    /// levels of detail by distance, and following the eye.
    fn streaming_menu(&mut self, ui: &mut egui::Ui) {
        kit::overflow(ui, "Streaming: levels of detail by distance, following the eye", |ui| {
            kit::label(ui, "Streaming");
            kit::toggle(
                ui,
                &mut self.by_distance,
                "",
                "LOD by distance",
                "Far things from their coarse models, as the files' distances say, seen from the eye; the radius is then how far the eye sees at most, times four",
            );
            kit::toggle(
                ui,
                &mut self.follow,
                "",
                "Follow eye",
                "With LOD by distance: what is drawn is chosen again as the eye moves (a tenth of the radius); models left behind are dropped, the farthest first",
            );
        });
    }

    /// The toolbar floating over the 3D view's bottom-left corner (the
    /// compass is along the top, the minimap at the bottom right): the
    /// view's controls, the minimap and the compass; in its overflow
    /// menu the view's rarer controls, the minimap's turning and the
    /// physics.
    pub(super) fn view_controls(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        kit::floating_toolbar(ui, "world-view", rect, egui::Align2::LEFT_BOTTOM, |ui| {
            if let Some(look) = self.view.controls(ui) {
                let flat = look == super::super::view3d::Look::Flat;
                if flat != self.flat {
                    self.set_flat(flat);
                    self.view.set_look(look);
                    self.choose(ui.ctx());
                }
            }
            kit::divider(ui);
            kit::toggle(ui, &mut self.minimap.shown, "\u{1f5fa}", "", "Minimap (M): the map about the eye, in the corner; a click goes there, the wheel zooms, the corner resizes");
            kit::toggle(ui, &mut self.compass, "\u{2316}", "", "Compass: the heading along the top of the view");
            kit::overflow(ui, "More: shading, rays, the sun, the minimap's turning, physics", |ui| {
                self.view.more_controls(ui);
                kit::label(ui, "Minimap");
                kit::toggle_enabled(ui, self.minimap.shown, &mut self.minimap.rotate, glyph::TURN, "Turn with view", "The minimap turns with the view, else north is up");
                kit::label(ui, "Physics");
                ui.horizontal_wrapped(|ui| self.physics_toolbar(ui));
            });
        });
    }

    /// The inspector at the right of a region.
    pub(super) fn inspector(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if theme::chevron(ui, "\u{203a}", &format!("Fold the side panel ({})", kit::shortcut(ui.ctx(), true, "B"))) {
                self.side_open = false;
            }
            theme::heading(ui, if self.view.mode == Mode::Fly { "Fly" } else { "Region" });
            theme::badge(ui, if self.view.mode == Mode::Fly { "flying" } else { "orbit" });
            if self.flat {
                theme::badge(ui, "flat colours");
            }
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical().id_salt("world-inspector").auto_shrink([false, false]).show(ui, |ui| {
            kit::section(ui, "world-fly", "Flight", "", true, |ui| self.fly_section(ui));
            self.picked_section(ui);
            let rooms = self.inside.as_ref().and_then(|i| self.data.as_ref()?.world.layout(i.instance)).map_or(String::new(), |l| l.rooms.len().to_string());
            // Opened once as an interior is entered.
            let force = self.inside.as_mut().filter(|i| !i.opened).map(|i| {
                i.opened = true;
                true
            });
            kit::section_forced(ui, "world-interior", "Interior", &rooms, false, force, |ui| self.interior_section(ui));
            let started = std::time::Instant::now();
            kit::section(ui, "world-categories", "Categories", "", true, |ui| self.category_section(ui));
            crate::gui::gpu::phases::ui_part(crate::gui::gpu::phases::UiPart::Categories, started);
            kit::section(ui, "world-traffic", "Vehicles and traffic", "", false, |ui| self.traffic_section(ui));
            kit::section(ui, "world-hour", "Time and look", "", false, |ui| self.hour_section(ui));
            let edits = self.edits.len();
            kit::section(ui, "world-edits", "Edits and patches", &edits.to_string(), false, |ui| self.edits_section(ui));
            let open = std::mem::take(&mut self.lists_open).then_some(true);
            let marks = self.bookmarks.len();
            kit::section_forced(ui, "world-places", "Places", &marks.to_string(), false, open, |ui| self.places_section(ui));
            let models = self.shown.as_ref().map_or(0, |s| s.loading.region.models.len());
            let flown = kit::section_forced(ui, "world-models", "Models of the region", &models.to_string(), false, open, |ui| self.model_list(ui)).flatten();
            if let Some((at, placement)) = flown {
                self.view.look_at(at, 25.0);
                if let Some(shown) = &mut self.shown {
                    shown.selected = shown.placements.iter().position(|&p| p == placement).into_iter().collect();
                }
            }
        });
    }

    /// Teleport, speed, where the eye is.
    fn fly_section(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let field = kit::field(ui, &mut self.teleport, "Teleport to x, y[, z]", (ui.available_width() - 40.0).max(120.0));
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (kit::icon_button(ui, glyph::GO, "Go there (Enter)").clicked() || entered)
                && let Some(at) = places::parse_place(&self.teleport)
            {
                self.teleport_to(ui.ctx(), at);
            }
        });
        let eye = self.view.camera().eye;
        ui.horizontal(|ui| {
            kit::label(ui, "Eye");
            ui.label(egui::RichText::new(format!("{:.0}, {:.0}, {:.0}", eye[0], eye[1], eye[2])).monospace());
            ui.add_space(kit::GAP);
            kit::label(ui, "Speed");
            ui.add(egui::DragValue::new(&mut self.view.speed).range(0.0..=5000.0).suffix(" m/s")).on_hover_text("Metres a second; wheel or + and - while flying, down to 0.1 (0 follows the orbit's distance). Hold Shift for four times as fast, Ctrl for a quarter");
        });
        let keys = format!(
            "W A S D to fly, Q E down and up; Shift four times as fast, Ctrl a quarter; wheel or + and \u{2212} the speed; drag to look; M the minimap; {} the files, {} this panel",
            kit::shortcut(ui.ctx(), false, "B"),
            kit::shortcut(ui.ctx(), true, "B")
        );
        kit::note(ui, &keys);
    }

    /// What is picked: a scenario point, or a placement with its edit.
    fn picked_section(&mut self, ui: &mut egui::Ui) {
        let picked = self.picked().first().copied();
        if let (Some(n), Some(data)) = (self.picked_point(), self.data.clone()) {
            let p = data.world.index.points[n];
            if self.point_details.as_ref().is_none_or(|d| d.0 != n) {
                self.point_details = Some((n, named::details(&data, &p)));
            }
            let details = self.point_details.as_ref().and_then(|d| d.1.as_ref());
            let text = named::point_text(&data, self.gathered.as_deref(), n, &p, details);
            kit::section(ui, "world-picked", "Scenario point", "", true, |ui| {
                let rows = rows_of(&text);
                let rows: Vec<(&str, Value)> = rows.iter().map(|(l, v)| (l.as_str(), Value::Text(v.clone()))).collect();
                kit::props(ui, "point", &rows);
            });
        } else if let (Some(placement), Some(data)) = (picked, self.data.clone()) {
            let now = self.effective(&data, placement);
            let model = data.world.model(now.model).map(key);
            let terrain = model.is_some_and(|k| self.terrain.contains(&k));
            let name = model.and_then(|k| self.names.get(&k)).cloned().or_else(|| named::model_name(self.gathered.as_deref(), now.model));
            let count = self.picked().len();
            kit::section(ui, "world-picked", "Picked", &if count > 1 { format!("{count} picked") } else { String::new() }, true, |ui| {
                kit::props(ui, "placement", &placement_rows(&data, &now, terrain, name.as_ref(), self.gathered.as_deref()));
                self.sets_panel(ui, &data, now.inside);
                ui.add_space(kit::GAP);
                self.edit_panel(ui, placement);
            });
        }
    }

    /// The optional sets of the interior the picked entity stands in (its
    /// instance `inside`): which are shown, switched one by one. An
    /// instance shows the sets it names from the start, else its first.
    fn sets_panel(&mut self, ui: &mut egui::Ui, data: &Data, inside: u32) {
        let Some(sets) = data.world.instance_sets(inside).filter(|s| !s.names.is_empty()) else {
            return;
        };
        ui.add_space(kit::GAP);
        theme::caption(ui, "Optional sets of this interior").on_hover_text("States of its rooms the title switches on and off (CMloEntitySet); the instance's defaultEntitySets are shown from the start, else the first set.");
        let shown = data.world.sets_shown(inside);
        let mut wanted = shown;
        for (k, &name) in sets.names.iter().enumerate().take(64) {
            let mut on = (shown >> k) & 1 == 1;
            let label = named::model_name(self.gathered.as_deref(), name).unwrap_or_else(|| format!("{name:08x}"));
            let default = if sets.defaults.contains(&name) { " (default)" } else { "" };
            if ui.checkbox(&mut on, format!("{label}{default}")).changed() {
                wanted ^= 1 << k;
            }
        }
        if wanted != shown {
            data.world.show_sets(inside, wanted);
            self.choose(ui.ctx());
        }
    }

    /// The fields of the placements picked (the first one's numbers):
    /// place, a turn about the up axis, scale, deleting, the steps back
    /// and again.
    fn edit_panel(&mut self, ui: &mut egui::Ui, placement: u32) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let now = self.effective(&data, placement);
        let picked = self.picked();
        if now.inside != 0 {
            kit::note(ui, "An entity of an interior: its record is the interior's own and stands in every copy of it; not edited here");
        }
        ui.add_enabled_ui(now.inside == 0, |ui| self.fields(ui, placement, &now, &picked));
        ui.horizontal(|ui| {
            if kit::button_enabled(ui, !self.undo.is_empty(), glyph::UNDO, "Undo", "Take the last edit back").clicked() {
                self.step_back();
            }
            if kit::button_enabled(ui, !self.redo.is_empty(), glyph::REDO, "Redo", "Do the edit taken back again").clicked() {
                self.step_again();
            }
            if picked.len() > 1 {
                kit::label(ui, &format!("{} picked: moved together", picked.len()));
            }
        });
    }

    /// The number fields of the first placement picked (the others are
    /// moved, turned and scaled by as much) and its Delete button.
    fn fields(&mut self, ui: &mut egui::Ui, placement: u32, now: &Placement, picked: &[u32]) {
        let mut position = now.position;
        let mut dragging = false;
        ui.horizontal(|ui| {
            kit::label(ui, "Move");
            for (axis, name) in ["x", "y", "z"].iter().enumerate() {
                dragging |= ui.add(egui::DragValue::new(&mut position[axis]).speed(0.05).prefix(format!("{name} "))).dragged();
            }
        });
        if position != now.position {
            self.move_picked(std::array::from_fn(|i| position[i] - now.position[i]), dragging);
        }
        let mut turn = 0.0f32;
        let mut scale = now.scale;
        let (field, across, up) = ui
            .horizontal(|ui| {
                kit::label(ui, "Turn");
                let field = ui.add(egui::DragValue::new(&mut turn).speed(1.0).suffix("\u{b0}")).on_hover_text("Drag to turn about the up axis");
                kit::label(ui, "Scale");
                let across = ui.add(egui::DragValue::new(&mut scale[0]).speed(0.01).range(0.01..=100.0).prefix("\u{2194} "));
                let up = ui.add(egui::DragValue::new(&mut scale[1]).speed(0.01).range(0.01..=100.0).prefix("\u{2195} "));
                (field, across, up)
            })
            .inner;
        if turn != 0.0 {
            self.change(picked, field.dragged(), |edit, p| edit.rotation = Some(yawed(p.rotation, turn)));
        }
        if scale != now.scale && now.scale[0] != 0.0 && now.scale[1] != 0.0 {
            let factor = [scale[0] / now.scale[0], scale[1] / now.scale[1]];
            self.change(picked, across.dragged() || up.dragged(), |edit, p| {
                edit.scale = Some([p.scale[0] * factor[0], p.scale[1] * factor[1]]);
            });
        }
        let deleted = self.edits.get(&placement).is_some_and(|e| e.deleted);
        let tip = "Hidden here; written back as a scale of nothing, untested with the game: no flag is known to hide an entity, no shipped entity has a scale or a draw distance of nothing (none states one under 5 m).";
        if kit::button(ui, if deleted { glyph::UNDO } else { glyph::DELETE }, if deleted { "Restore" } else { "Delete" }, tip).clicked() {
            self.change(picked, false, |edit, _| edit.deleted = !deleted);
        }
    }

    /// The categories: per category a row (swatch, name, count, eye, go
    /// to), the points' groups, only the picked point's type.
    fn category_section(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if kit::button(ui, glyph::EYE, "All", "Show every category").clicked() {
                self.view.hidden = 0;
            }
            if kit::button(ui, "\u{2014}", "None", "Hide every category").clicked() {
                self.view.hidden = u64::MAX;
            }
        });
        if let Some(task) = &self.naming {
            kit::note(ui, &named::progress_text(task));
        }
        let mut jump = None;
        let mut jump_group = None;
        for what in Category::ALL {
            match what {
                Category::Door => {
                    ui.add_space(4.0);
                    theme::caption(ui, "Player interactables").on_hover_text("Firm where data defines it (an extension, an interaction file), a data mark where an extension or scenario points mark it and its name says what, a guess where only its name does. Picking one says which.");
                }
                Category::Timed => {
                    ui.add_space(4.0);
                    theme::caption(ui, "Everything else");
                }
                _ => {}
            }
            if self.category_row(ui, what) {
                jump = Some(what);
            }
            if what == Category::Point {
                jump_group = named::legend(ui, self.gathered.as_deref(), &mut self.view.hidden, &self.view.seen_by);
                self.only_type_switch(ui);
            }
        }
        if let Some(what) = jump {
            self.jump(ui.ctx(), what);
        }
        if let Some(group) = jump_group {
            self.jump_group(ui.ctx(), group);
        }
    }

    /// A category's row: its eye (for the scenario points every group's),
    /// its colour, its name, how many are in view, and the arrow that
    /// flies to the next. Whether the arrow was clicked.
    fn category_row(&mut self, ui: &mut egui::Ui, what: Category) -> bool {
        let bits = if what == Category::Point { named::point_bits() } else { 1u64 << what as u8 };
        let count: usize = (0..64).filter(|b| bits >> b & 1 != 0).map(|b| self.view.seen_by.get(b).copied().unwrap_or(0)).sum();
        let mut shown = self.view.hidden & bits != bits;
        let (flipped, next) = category_line(ui, what.colour(), what.name(), what.source(), count, &mut shown, what != Category::Terrain, "Fly to the next one in the world, the nearest first");
        if flipped {
            self.view.hidden = if shown { self.view.hidden & !bits } else { self.view.hidden | bits };
        }
        next
    }

    /// "Only this type": of the scenario points, those of the picked
    /// one's type alone.
    fn only_type_switch(&mut self, ui: &mut egui::Ui) {
        let picked = self.picked_point().and_then(|n| self.data.as_ref().map(|d| d.world.index.points[n].scenario));
        let Some(kind) = self.view.only_kind.or(picked) else {
            ui.horizontal(|ui| {
                ui.add_space(26.0);
                kit::note(ui, "Pick a point to show only its type");
            });
            return;
        };
        let name = self.gathered.as_ref().map_or_else(|| format!("{kind:08x}"), |g| g.name(kind));
        ui.horizontal(|ui| {
            ui.add_space(26.0);
            let mut only = self.view.only_kind.is_some();
            if kit::toggle(ui, &mut only, "", &format!("Only {name}"), "Of the scenario points, only those of the picked one's type") {
                self.view.only_kind = only.then_some(kind);
                self.jumps.retain(|k, _| *k != Category::Point as u8 && *k < 100);
            }
        });
    }

    /// The hour of the day and the flat colours.
    fn hour_section(&mut self, ui: &mut egui::Ui) {
        let mut by_hour = self.view.hour.is_some();
        let mut hour = self.view.hour.unwrap_or(12);
        ui.horizontal(|ui| {
            kit::toggle(ui, &mut by_hour, "\u{1f552}", "At hour", "Only what exists then: time archetypes by their timeFlags, scenario points by their components' time windows");
            ui.add_enabled(by_hour, egui::Slider::new(&mut hour, 0..=23).suffix(":00"));
        });
        self.view.hour = by_hour.then_some(hour);
        let mut flat = self.flat;
        if kit::toggle(ui, &mut flat, "", "Flat colours by category", "One colour per object by its category, lit by the face; no textures. Changing it loads the models again") {
            self.set_flat(flat);
            self.view.set_look(if flat { super::super::view3d::Look::Flat } else { super::super::view3d::Look::Textured });
            self.choose(ui.ctx());
        }
    }

    /// The folder of the patches, and the list of edits with a way back
    /// for each.
    fn edits_section(&mut self, ui: &mut egui::Ui) {
        kit::field(ui, &mut self.patch_dir, "Patches folder (beside the dump, never in it)", ui.available_width());
        ui.horizontal(|ui| {
            if kit::button(ui, glyph::SAVE, "Save", "Write the edits as patch files into the folder").clicked() {
                self.save_patches();
            }
            if kit::button(ui, glyph::OPEN, "Load", "Read the patch files of the folder").clicked() {
                self.load_patches();
            }
        });
        let Some(data) = self.data.clone() else {
            return;
        };
        let mut revert = None;
        let mut edits: Vec<(&u32, &Edit)> = self.edits.iter().collect();
        edits.sort_by_key(|e| *e.0);
        egui::ScrollArea::vertical().max_height(160.0).id_salt("edits").show(ui, |ui| {
            for (&placement, edit) in edits {
                let p = &data.world.index.placements[placement as usize];
                ui.horizontal(|ui| {
                    if kit::row_icon(ui, glyph::UNDO, "Revert this edit").clicked() {
                        revert = Some(placement);
                    }
                    ui.add(egui::Label::new(egui::RichText::new(edit_line(&data, p, edit)).size(12.0)).truncate()).on_hover_text(edit_line(&data, p, edit));
                });
            }
        });
        if let Some(placement) = revert {
            self.change(&[placement], false, |edit, _| *edit = Edit::default());
        }
    }

    /// Places to go to: a place typed, the bookmarks.
    fn places_section(&mut self, ui: &mut egui::Ui) {
        let mut go: Option<([f32; 3], f32)> = None;
        ui.horizontal(|ui| {
            let field = kit::field(ui, &mut self.goto, "Go to x, y[, z]", (ui.available_width() - 40.0).max(120.0));
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (kit::icon_button(ui, glyph::GO, "Load the region about it (Enter)").clicked() || entered)
                && let Some(at) = places::parse_place(&self.goto)
            {
                go = Some((at, self.radius));
            }
        });
        ui.horizontal(|ui| {
            kit::field(ui, &mut self.mark_name, "Name", (ui.available_width() - 90.0).max(100.0));
            if kit::button(ui, glyph::BOOKMARK, "Keep", "Bookmark where the view looks").clicked() {
                let at = self.view.camera().target;
                self.bookmarks.push(places::Bookmark { name: std::mem::take(&mut self.mark_name), at, radius: self.radius });
                self.keep_bookmarks();
            }
        });
        let mut gone = None;
        for (n, mark) in self.bookmarks.iter().enumerate() {
            ui.horizontal(|ui| {
                if kit::row_icon(ui, glyph::GO, "Go there").clicked() {
                    go = Some((mark.at, mark.radius));
                }
                ui.label(&mark.name);
                ui.label(egui::RichText::new(format!("{:.0}, {:.0}, {:.0}  r {:.0}", mark.at[0], mark.at[1], mark.at[2], mark.radius)).monospace().size(11.5).color(theme::palette().dim));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::row_icon(ui, glyph::CLOSE, "Forget this bookmark").clicked() {
                        gone = Some(n);
                    }
                });
            });
        }
        if let Some(n) = gone {
            self.bookmarks.remove(n);
            self.keep_bookmarks();
        }
        if let Some((at, radius)) = go {
            self.go_to(ui.ctx(), at, radius);
        }
    }

    /// The models of the region as rows (name, placements here and in
    /// the world); a click flies to the next of its placements here.
    fn model_list(&mut self, ui: &mut egui::Ui) -> Option<([f32; 3], u32)> {
        let (shown, data) = (self.shown.as_ref()?, self.data.as_ref()?);
        kit::search(ui, &mut self.filter, "Filter by name or hash", ui.available_width());
        let region = &shown.loading.region;
        let mut here: HashMap<u64, Vec<usize>> = HashMap::new();
        for (n, instance) in shown.instances.iter().enumerate() {
            here.entry(instance.model).or_default().push(n);
        }
        let mut rows: Vec<(u64, &ModelEntry, Option<&String>)> = region
            .models
            .iter()
            .map(|m| (key(m), m, self.names.get(&key(m))))
            .filter(|(_, m, name)| places::matches(&self.filter, name.map(String::as_str), m.name))
            .collect();
        // Named ones first, by name.
        rows.sort_by(|a, b| (a.2.is_none(), a.2).cmp(&(b.2.is_none(), b.2)).then(a.1.name.cmp(&b.1.name)));
        let columns = [kit::col("Model", 120.0), kit::num("Here", 50.0), kit::num("World", 64.0)];
        kit::header(ui, &columns, None, 0.0);
        let mut flown = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().max_height(220.0).id_salt("model-rows").show_rows(ui, kit::LIST_ROW, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (k, &(key, m, name)) in rows[range.clone()].iter().enumerate() {
                let instances = here.get(&key).map_or(&[][..], Vec::as_slice);
                let label = name.map_or_else(|| format!("{:08x}", m.name), String::clone);
                let cells = [label.as_str(), &instances.len().to_string(), &data.counts.get(&m.name).copied().unwrap_or(0).to_string()];
                let response = kit::row(ui, range.start + k, false, &columns, &cells, None).on_hover_text("Fly to the next of its placements here");
                if response.clicked() && !instances.is_empty() {
                    let next = self.visited.get(&key).map_or(0, |v| (v + 1) % instances.len());
                    self.visited.insert(key, next);
                    let n = instances[next];
                    let matrix = shown.instances[n].matrix;
                    flown = Some(([matrix[0][3], matrix[1][3], matrix[2][3]], shown.placements[n]));
                }
            }
        });
        flown
    }
}

/// A row of a legend: an eye, a swatch, a name with its tooltip, the
/// count right-aligned and, if `go`, an arrow. Whether the eye flipped,
/// and whether the arrow was clicked.
#[allow(clippy::too_many_arguments)]
pub(super) fn category_line(ui: &mut egui::Ui, colour: [f32; 4], name: &str, tip: &str, count: usize, shown: &mut bool, go: bool, go_tip: &str) -> (bool, bool) {
    let p = theme::palette();
    ui.horizontal(|ui| {
        ui.set_min_height(kit::LIST_ROW);
        let flipped = kit::eye(ui, shown, "Show or hide");
        let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
        let [r, g, b, _] = colour.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8);
        ui.painter().rect_filled(rect, 3.0, egui::Color32::from_rgb(r, g, b));
        let text = egui::RichText::new(name).color(if *shown { p.text } else { p.dim });
        ui.label(text).on_hover_text(tip);
        let next = ui
            .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let next = go && kit::row_icon(ui, glyph::GO, go_tip).clicked();
                if !go {
                    ui.add_space(24.0);
                }
                ui.label(egui::RichText::new(count.to_string()).monospace().size(12.0).color(p.muted)).on_hover_text("In view at the last frame");
                next
            })
            .inner;
        (flipped, next)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_become_labelled_rows() {
        let rows = rows_of("Scenario type: a bench (1234abcd); 3 points.\nActivity group: Sit (by name). Scenario point 5 of the directory.");
        assert_eq!(rows[0], ("Scenario type".to_owned(), "a bench (1234abcd); 3 points".to_owned()));
        assert_eq!(rows[1], ("Activity group".to_owned(), "Sit (by name)".to_owned()));
        assert_eq!(rows[2], ("Scenario".to_owned(), "point 5 of the directory".to_owned()));
    }
}

//! Flying the whole map: the flat mode, the categories' side panel,
//! scenario points as markers, the jump to the next of a category, and
//! the self-test's steps of a flight.

use std::sync::atomic::Ordering;

use eframe::egui;
use vg_content::category::{self, Category};
use vg_content::world::Placement;

use crate::gui::theme;

use super::{Data, FLY_HEIGHT, FLY_RADIUS, FLY_SPEED, Instance, Mode, POINT_BASE, Tab, WorldView, ground, named, places};
use vg_content::activity::Group;

/// What a jump looks at.
#[derive(Clone, Copy)]
enum Target<'a> {
    Point(&'a vg_content::marks::Point),
    Placement(&'a Placement),
}

/// What a placement is, in a line: its category, its archetype, where
/// its record lies and what it says.
pub(super) fn selection(data: &Data, p: &Placement, terrain: bool, name: Option<&String>, gathered: Option<&named::Gathered>) -> String {
    let what = category::of(&data.world, p, terrain, gathered.map(|g| &g.uses));
    let archetype = data.world.archetype(p.model);
    let kind = archetype.map_or("no archetype definition found", |a| match a.kind {
        1 => "a time archetype",
        2 => "an interior's archetype",
        _ => "an archetype",
    });
    let name = name.map_or_else(String::new, |n| format!(" ({n})"));
    let line = format!(
        "Category: {}. Archetype {:08x}{name}, {kind}; exists {}. ",
        what.name(),
        p.model,
        category::hours_text(category::hours(&data.world, p))
    );
    let usable = named::interactable_text(data, gathered, p, what).map_or_else(String::new, |t| format!("\n{t}"));
    line + &placement_line(data, p) + &usable
}


fn placement_line(data: &Data, p: &Placement) -> String {
    let model = data.world.model(p.model);
    let image = model.map_or_else(
        || "no image names its model".to_owned(),
        |m| format!("its model is a {:?} in the image at payload {}", m.root, m.item),
    );
    let archive = data
        .archives
        .get(usize::from(p.archive))
        .and_then(|a| a.path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let whose = if p.inside != 0 { "the interior" } else { "the map" };
    format!(
        "Entity {} of {whose} at payload {} of {archive}: at ({:.2}, {:.2}, {:.2}), turn ({:.3}, {:.3}, {:.3}, {:.3}), scale {} across and {} up, level of detail {}; {image}.",
        p.ordinal,
        p.item,
        p.position[0],
        p.position[1],
        p.position[2],
        p.rotation[0],
        p.rotation[1],
        p.rotation[2],
        p.rotation[3],
        p.scale[0],
        p.scale[1],
        p.level
    )
}


impl WorldView {
    /// The category and hours of a placement drawn now.
    pub(super) fn classify(&self, data: &Data, placement: u32, model: u64) -> (u8, u32) {
        let p = self.effective(data, placement);
        let what = category::of(&data.world, &p, self.terrain.contains(&model), self.gathered.as_ref().map(|g| &g.uses));
        (what as u8, category::hours(&data.world, &p))
    }

    /// Flies over the whole map from (x, y), at `z` or above the ground
    /// there: the flat mode, levels of detail by distance, the eye
    /// followed.
    pub(super) fn start_fly(&mut self, ctx: &egui::Context, at: [f32; 2], z: Option<f32>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if !self.flat {
            self.set_flat(true);
        }
        self.by_distance = true;
        self.follow = true;
        self.radius = FLY_RADIUS;
        self.budget = self.budget.max(12.0);
        self.set_centre(at);
        let height = z.unwrap_or_else(|| ground(&data.world, at, 300.0) + FLY_HEIGHT);
        self.view.mode = Mode::Fly;
        self.view.eye = [at[0], at[1], height];
        self.view.turn = 0.0;
        self.view.tilt = 0.45;
        self.view.distance = 250.0;
        self.view.speed = FLY_SPEED;
        self.tab = Tab::Region;
        self.choose(ctx);
    }

    /// Goes to the place typed: flies there, or loads the region about it.
    pub(super) fn teleport_to(&mut self, ctx: &egui::Context, at: [f32; 3]) {
        let z = at[2].is_finite().then_some(at[2]);
        if self.view.mode == Mode::Fly {
            let Some(data) = self.data.clone() else {
                return;
            };
            let height = z.unwrap_or_else(|| ground(&data.world, [at[0], at[1]], 300.0) + FLY_HEIGHT);
            self.view.eye = [at[0], at[1], height];
            self.set_centre([at[0], at[1]]);
            self.choose(ctx);
        } else {
            self.start_fly(ctx, [at[0], at[1]], z);
        }
    }

    /// Changes between the flat mode and textures: the models on the GPU
    /// are of one or the other, so they are dropped and loaded again.
    pub(super) fn set_flat(&mut self, flat: bool) {
        self.flat = flat;
        self.view.flat = flat;
        if let Ok(mut gpu) = self.view.gpu.lock() {
            gpu.clear();
        }
        if let Some(shown) = &self.shown {
            shown.loading.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Flies to the next placement of `what` in the whole world (the
    /// nearest first, from where the first jump was asked) and picks it.
    /// Terrain is known only once loaded and is not searched.
    pub(super) fn jump(&mut self, ctx: &egui::Context, what: Category) {
        let uses = self.gathered.clone();
        let only = self.view.only_kind;
        self.jump_to(ctx, what as u8, what.name(), |n, data| match n {
            Target::Point(p) => what == Category::Point && only.is_none_or(|k| k == p.scenario),
            Target::Placement(p) => what != Category::Point && category::of(&data.world, p, false, uses.as_ref().map(|g| &g.uses)) == what,
        });
    }

    /// Flies to the next scenario point of an activity group.
    pub(super) fn jump_group(&mut self, ctx: &egui::Context, group: Group) {
        let gathered = self.gathered.clone();
        let only = self.view.only_kind;
        self.jump_to(ctx, 100 + group as u8, group.name(), |n, _| match n {
            Target::Point(p) => gathered.as_ref().is_some_and(|g| g.group(p.scenario) == group) && only.is_none_or(|k| k == p.scenario),
            Target::Placement(_) => false,
        });
    }

    /// Flies to the next of what `wanted` takes (kept by `key`, nearest
    /// first from where the first jump was asked) and picks it.
    fn jump_to(&mut self, ctx: &egui::Context, key: u8, label: &str, wanted: impl Fn(Target, &Data) -> bool) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let eye = self.view.camera().eye;
        let far = |p: [f32; 3]| (p[0] - eye[0]).powi(2) + (p[1] - eye[1]).powi(2);
        let (list, next) = self.jumps.entry(key).or_insert_with(|| {
            let points = data.world.index.points.iter().enumerate();
            let mut found: Vec<(f32, u32)> = points.filter(|(_, p)| wanted(Target::Point(p), &data)).map(|(n, p)| (far(p.position), POINT_BASE | n as u32)).collect();
            let placements = data.world.index.placements.iter().enumerate();
            found.extend(placements.filter(|(_, p)| wanted(Target::Placement(p), &data)).map(|(n, p)| (far(p.position), n as u32)));
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            (found.into_iter().map(|f| f.1).collect(), 0)
        });
        let Some(&target) = list.get(*next % list.len().max(1)) else {
            self.message = format!("No {} found in the world.", label.to_lowercase());
            return;
        };
        *next += 1;
        let at = if target >= POINT_BASE {
            data.world.index.points[(target - POINT_BASE) as usize].position
        } else {
            self.effective(&data, target).position
        };
        if !self.flat || self.view.mode != Mode::Fly {
            self.start_fly(ctx, [at[0], at[1]], Some(at[2] + 15.0));
        }
        // Looking north at it from 30 m south and 15 m up.
        self.view.eye = [at[0], at[1] - 30.0, at[2] + 15.0];
        self.view.turn = 0.0;
        self.view.tilt = 0.46;
        self.set_centre([at[0], at[1]]);
        self.then_pick = Some(target);
        self.choose(ctx);
    }

    /// The side panel's top: how to fly, the place to teleport to, the
    /// speed, where the eye is; the chevron that folds the panel; and
    /// the keys, M (the minimap) and Ctrl+B / Ctrl+Shift+B (the panels).
    fn fly_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if theme::chevron(ui, "\u{203a}", "Fold the side panel (Ctrl+Shift+B)") {
                self.side_open = false;
            }
            theme::heading(ui, "Fly");
            theme::badge(ui, if self.view.mode == Mode::Fly { "flying" } else { "orbit" });
            if self.flat {
                theme::badge(ui, "flat colours");
            }
        });
        ui.horizontal(|ui| {
            ui.label("Teleport to");
            let field = ui.add(egui::TextEdit::singleline(&mut self.teleport).hint_text("x, y[, z]").desired_width(120.0));
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Go").clicked() || entered)
                && let Some(at) = places::parse_place(&self.teleport)
            {
                self.teleport_to(ui.ctx(), at);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Speed");
            ui.add(egui::DragValue::new(&mut self.view.speed).range(0.0..=5000.0).suffix(" m/s"));
        });
        let eye = self.view.camera().eye;
        ui.weak(format!("Eye at {:.0}, {:.0}, {:.0}", eye[0], eye[1], eye[2]));
        ui.weak("W A S D, Q E down and up, Shift four times as fast; drag to look; wheel or + and - for the speed. M the minimap; Ctrl+B folds the files, Ctrl+Shift+B this panel.");
        ui.separator();
    }

    /// The side panel: per category a switch, its colour and how many are
    /// in view; the hour of the day; how to fly.
    pub(super) fn category_panel(&mut self, ui: &mut egui::Ui) {
        self.fly_panel(ui);
        theme::heading(ui, "Categories");
        ui.horizontal(|ui| {
            if ui.small_button("All").clicked() {
                self.view.hidden = 0;
            }
            if ui.small_button("None").clicked() {
                self.view.hidden = u64::MAX;
            }
        });
        if let Some(task) = &self.naming {
            ui.weak(named::progress_text(task));
        }
        let mut jump = None;
        let mut jump_group = None;
        for what in Category::ALL {
            match what {
                Category::Door => {
                    ui.separator();
                    theme::caption(ui, "Player interactables").on_hover_text("Firm where data defines it (an extension, an interaction file), a data mark where an extension or scenario points mark it and its name says what, a guess where only its name does. Picking one says which.");
                }
                Category::Timed => {
                    ui.separator();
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
        ui.separator();
        let mut by_hour = self.view.hour.is_some();
        let mut hour = self.view.hour.unwrap_or(12);
        ui.checkbox(&mut by_hour, "Only what exists at")
            .on_hover_text("Time archetypes by their timeFlags, scenario points by their components' time windows.");
        ui.add_enabled(by_hour, egui::Slider::new(&mut hour, 0..=23).suffix(":00"));
        self.view.hour = by_hour.then_some(hour);
        ui.separator();
        let mut flat = self.flat;
        if ui.checkbox(&mut flat, "Flat colours").on_hover_text("One colour per object by its category, lit by the face; no textures. Changing it loads the models again.").changed() {
            self.set_flat(flat);
            self.choose(ui.ctx());
        }
    }

    /// A category's row: its switch (for the scenario points every
    /// group's), its colour, next, its name and how many are in view.
    /// Whether next was clicked.
    fn category_row(&mut self, ui: &mut egui::Ui, what: Category) -> bool {
        let bits = if what == Category::Point { named::point_bits() } else { 1u64 << what as u8 };
        ui.horizontal(|ui| {
            let mut shown = self.view.hidden & bits != bits;
            if ui.checkbox(&mut shown, "").changed() {
                self.view.hidden = if shown { self.view.hidden & !bits } else { self.view.hidden | bits };
            }
            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            let [r, g, b, _] = what.colour().map(|c| (c * 255.0) as u8);
            ui.painter().rect_filled(rect, 2.0, egui::Color32::from_rgb(r, g, b));
            let count: usize = (0..64).filter(|b| bits >> b & 1 != 0).map(|b| self.view.seen_by.get(b).copied().unwrap_or(0)).sum();
            let next = what != Category::Terrain && ui.small_button("next").on_hover_text("Fly to the next one in the world, the nearest first").clicked();
            ui.label(format!("{} ({count})", what.name())).on_hover_text(what.source());
            next
        })
        .inner
    }

    /// The self-test's steps of the points' groups and of a steady
    /// flight; whether `what` was one.
    fn smoke_points_step(&mut self, ctx: &egui::Context, what: &str, value: &str) -> bool {
        let group = Group::ALL.into_iter().find(|g| g.short() == value);
        match what {
            "cruise" => {
                let v: Vec<f32> = value.split(':').filter_map(|n| n.parse().ok()).collect();
                if let [speed, seconds] = v[..] {
                    self.view.set_mode(Mode::Fly);
                    self.cruise = Some((speed, seconds));
                }
            }
            "nextgroup" => {
                if let Some(g) = group {
                    self.jump_group(ctx, g);
                }
            }
            "hidegroup" => self.view.hidden |= group.map_or(0, named::group_bits),
            "onlygroup" => self.view.hidden = !(group.map_or(0, named::group_bits) | 1 << Category::Point as u8) & named::point_bits() | self.view.hidden & !named::point_bits(),
            "onlytype" => {
                let picked = self.picked_point().and_then(|n| self.data.as_ref().map(|d| d.world.index.points[n].scenario));
                self.view.only_kind = picked;
            }
            _ => return false,
        }
        true
    }

    /// "Only this type": of the scenario points, those of the picked
    /// one's type alone.
    fn only_type_switch(&mut self, ui: &mut egui::Ui) {
        let picked = self.picked_point().and_then(|n| self.data.as_ref().map(|d| d.world.index.points[n].scenario));
        let Some(kind) = self.view.only_kind.or(picked) else {
            ui.weak("    Pick a point to show only its type.");
            return;
        };
        let name = self.gathered.as_ref().map_or_else(|| format!("{kind:08x}"), |g| g.name(kind));
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            let mut only = self.view.only_kind.is_some();
            if ui.checkbox(&mut only, format!("Only this type: {name}")).changed() {
                self.view.only_kind = only.then_some(kind);
                self.jumps.retain(|k, _| *k != Category::Point as u8 && *k < 100);
            }
        });
    }

    /// The self-test's steps of a flight and of the side panel:
    /// `flymap`, `forward:<m>`, `up:<m>`, `turn:<degrees>`,
    /// `tilt:<degrees>`, `teleport:x:y[:z]`, `hide:<category>`,
    /// `show:<category>`, `only:<category>`, `hour:<h>`, `pickpoint`,
    /// `nextgroup:<group>`, `hidegroup:<group>`, `onlygroup:<group>`,
    /// `onlytype` (the picked point's), `waitnames` (until the names
    /// are there), `cruise:<m/s>:<seconds>` (a steady flight).
    pub(super) fn smoke_fly_step(&mut self, ctx: &egui::Context, step: &str) {
        let (what, value) = step.split_once(':').unwrap_or((step, ""));
        if self.smoke_points_step(ctx, what, value) {
            return;
        }
        let number = value.parse::<f32>().unwrap_or(0.0);
        let category = Category::ALL.into_iter().find(|c| c.short() == value);
        let bit = match category {
            Some(Category::Point) => named::point_bits(),
            Some(c) => 1u64 << c as u8,
            None => 0,
        };
        match what {
            "flymap" => {
                let centre = self.centre;
                self.start_fly(ctx, centre, None);
            }
            "forward" | "up" => {
                let forward = self.view.camera().axes()[2];
                let flat = (forward[0].powi(2) + forward[1].powi(2)).sqrt().max(1e-3);
                if what == "up" {
                    self.view.eye[2] += number;
                } else {
                    for i in 0..2 {
                        self.view.eye[i] += forward[i] / flat * number;
                    }
                }
                self.choose(ctx);
            }
            "eye" => {
                // eye:x:y:z:turn:tilt, turn and tilt in degrees: the
                // camera set outright, for pictures that can be compared.
                let v: Vec<f32> = value.split(':').filter_map(|n| n.parse().ok()).collect();
                if let [x, y, z, turn, tilt] = v[..] {
                    self.view.set_mode(Mode::Fly);
                    self.view.eye = [x, y, z];
                    self.view.turn = turn.to_radians();
                    self.view.tilt = tilt.to_radians().clamp(-1.55, 1.55);
                    self.choose(ctx);
                }
            }
            "turn" => self.view.turn += number.to_radians(),
            "tilt" => self.view.tilt = (self.view.tilt + number.to_radians()).clamp(-1.55, 1.55),
            "teleport" => {
                let place = value.replace(':', ",");
                if let Some(at) = places::parse_place(&place) {
                    self.teleport_to(ctx, at);
                }
            }
            "next" => {
                if let Some(what) = category {
                    self.jump(ctx, what);
                }
            }
            "hide" => self.view.hidden |= bit,
            "show" => self.view.hidden &= !bit,
            "only" => self.view.hidden = !bit,
            "hour" => self.view.hour = value.parse().ok().filter(|h| *h < 24),
            "pickpoint" => {
                // The scenario point nearest the middle of the view.
                let camera = self.view.camera();
                let view = &self.view;
                if let Some(shown) = &mut self.shown {
                    let [right, up, forward] = camera.axes();
                    let off_axis = |i: &Instance| {
                        let d: [f32; 3] = std::array::from_fn(|a| i.matrix[a][3] - camera.eye[a]);
                        let ahead = (0..3).map(|a| d[a] * forward[a]).sum::<f32>();
                        let side = (0..3).map(|a| d[a] * right[a]).sum::<f32>().hypot((0..3).map(|a| d[a] * up[a]).sum::<f32>());
                        if ahead > 0.0 { side / ahead } else { f32::MAX }
                    };
                    let best = (0..shown.instances.len())
                        .filter(|&n| shown.placements[n] >= POINT_BASE && view.shows(&shown.instances[n]))
                        .min_by(|&a, &b| off_axis(&shown.instances[a]).total_cmp(&off_axis(&shown.instances[b])));
                    shown.selected = best.into_iter().collect();
                }
            }
            _ => {}
        }
    }
}

//! Inside an interior: one placed interior entered (by hand, or the one
//! the eye stands in), its rooms listed and shown or hidden, and what is
//! drawn cut down to the rooms seen from the eye's room through the
//! portals (`vg_content::rooms::seen_from`); the world about it only
//! where a portal to the outside is seen, and only through that part of
//! the screen, as the title draws it (the buildings about the rooms hold
//! copies of them for being seen from outside, which would otherwise be
//! drawn over the rooms).

use std::collections::HashSet;

use eframe::egui;
use vg_content::rooms;

use super::*;
use crate::gui::kit;

/// An interior entered.
pub(super) struct Inside {
    /// The instance's number in the world's instances.
    pub(super) instance: usize,
    /// Rooms hidden by hand.
    pub(super) hidden: HashSet<u16>,
    /// Draw only the rooms seen through the portals (else every room).
    pub(super) portals: bool,
    /// The room the eye stands in (none: outside the rooms), and the
    /// rooms seen from there this frame (the first the outside).
    pub(super) eye_room: Option<u16>,
    pub(super) seen: Vec<bool>,
    /// The inspector's section was opened for it.
    pub(super) opened: bool,
    /// Entered because the eye stands in it (left again when it is out
    /// of its rooms), not by hand.
    pub(super) auto: bool,
    /// From one of its rooms, the part of the screen the outside is seen
    /// through (`rooms::Seen::outside`); `None` draws the outside whole.
    pub(super) outside: Option<rooms::Rect>,
}

impl Inside {
    fn new(instance: usize, auto: bool) -> Inside {
        Inside { instance, hidden: HashSet::new(), portals: true, eye_room: None, seen: Vec::new(), opened: false, auto, outside: None }
    }
}

/// How far from the eye an interior is entered at most, without one
/// picked (metres).
const ENTER_REACH: f32 = 80.0;

impl WorldView {
    /// The instance to enter: the picked placement's interior, else the
    /// one the eye stands in, else the nearest to the eye.
    fn instance_to_enter(&self, data: &Data) -> Option<usize> {
        let world = &data.world;
        let picked = self.picked().first().map(|&p| world.index.placements[p as usize].inside).filter(|&i| i != 0);
        if let Some(i) = picked {
            return Some(i as usize - 1);
        }
        let eye = self.view.camera().eye;
        if let Some(at) = world.room_at(eye) {
            return Some(at.instance);
        }
        let far = |p: &Placement| (0..3).map(|a| (p.position[a] - eye[a]).powi(2)).sum::<f32>();
        world.index.instances.iter().enumerate().filter(|(n, p)| world.layout(*n).is_some() && far(p) < ENTER_REACH * ENTER_REACH).min_by(|a, b| far(a.1).total_cmp(&far(b.1))).map(|(n, _)| n)
    }

    /// Enters the interior to enter (the eye stays where it is unless
    /// `go_in`: then it stands in the middle of its largest room).
    pub(super) fn enter_interior(&mut self, go_in: bool) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let Some(instance) = self.instance_to_enter(&data) else {
            self.message = "No interior picked or near the eye.".into();
            return;
        };
        if go_in && let Some(layout) = data.world.layout(instance) {
            let volume = |r: &rooms::Room| (0..3).map(|a| (r.high[a] - r.low[a]).max(0.0)).product::<f32>();
            if let Some(room) = layout.rooms.iter().skip(1).max_by(|a, b| volume(a).total_cmp(&volume(b))) {
                let middle: [f32; 3] = std::array::from_fn(|a| (room.low[a] + room.high[a]) * 0.5);
                let at = rooms::world_of(&data.world.index.instances[instance], middle);
                self.view.mode = super::super::view3d::Mode::Fly;
                self.view.eye = at;
            }
        }
        self.inside = Some(Inside::new(instance, false));
    }

    /// Enters the interior the eye stands in, and leaves one entered so
    /// once the eye is out of its rooms; one left by hand is not entered
    /// again until the eye has been out of it.
    pub(super) fn auto_enter(&mut self) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let at = data.world.room_at(self.view.camera().eye).map(|r| r.instance);
        if at.is_none() {
            self.left_interior = None;
        }
        match (&self.inside, at) {
            (None, Some(i)) if self.left_interior != Some(i) => self.inside = Some(Inside::new(i, true)),
            (Some(inside), Some(i)) if inside.auto && inside.instance != i => self.inside = Some(Inside::new(i, true)),
            (Some(inside), None) if inside.auto => self.inside = None,
            _ => {}
        }
    }

    /// Leaves the interior entered, not to be entered again by itself
    /// until the eye has been out of it.
    pub(super) fn leave_interior(&mut self) {
        self.left_interior = self.inside.take().map(|i| i.instance);
    }

    /// What the eye sees of the interior entered this frame: its room
    /// and the rooms seen from there.
    pub(super) fn inside_frame(&mut self, rect: egui::Rect) {
        let (Some(inside), Some(data)) = (&mut self.inside, &self.data) else {
            return;
        };
        let Some(layout) = data.world.layout(inside.instance) else {
            return;
        };
        let instance = &data.world.index.instances[inside.instance];
        let camera = self.view.camera();
        inside.eye_room = layout.room_at(rooms::local(instance, camera.eye));
        let aspect = rect.width() / rect.height().max(1.0);
        let project = |p: [f32; 3]| camera.project(rooms::world_of(instance, p), aspect).map(|s| [s[0], s[1]]);
        if inside.portals {
            let seen = rooms::seen_from(layout, inside.eye_room.unwrap_or(0), &project);
            inside.seen = seen.rooms;
            inside.outside = seen.outside.filter(|_| inside.eye_room.is_some());
        } else {
            inside.seen = vec![true; layout.rooms.len().max(1)];
            inside.outside = None;
        }
    }

    /// The instances to draw while an interior is entered: of its
    /// entities those of the rooms seen and not hidden; of the rest of
    /// the world what stands outside if the outside is seen; whether it
    /// is. `None` when none is entered.
    pub(super) fn inside_drawn(&self, shown: &Shown) -> Option<(Vec<Instance>, Vec<Instance>, bool)> {
        let (inside, data) = (self.inside.as_ref()?, self.data.as_ref()?);
        let outside = inside.seen.first().copied().unwrap_or(true) && !inside.hidden.contains(&0);
        let mine = inside.instance as u32 + 1;
        let room_seen = |p: &Placement| inside.seen.get(usize::from(p.room)).copied().unwrap_or(true) && !inside.hidden.contains(&p.room);
        let (mut rooms, mut world) = (Vec::new(), Vec::new());
        for (instance, n) in shown.instances.iter().zip(&shown.placements) {
            match data.world.index.placements.get(*n as usize) {
                Some(p) if p.inside == mine => {
                    if room_seen(p) {
                        rooms.push(*instance);
                    }
                }
                _ if outside => world.push(*instance),
                _ => {}
            }
        }
        Some((rooms, world, outside))
    }

    /// Draws the region's layers (cut down to what an interior entered
    /// shows), noting whether its loading is idle; `None` without a
    /// region.
    pub(super) fn show_region_layers(&mut self, ui: &mut egui::Ui) -> Option<egui::Response> {
        self.auto_enter();
        if let Some(rect) = self.last_rect {
            self.inside_frame(rect);
        }
        let inside_drawn = self.shown.as_ref().and_then(|s| self.inside_drawn(s));
        let shown = self.shown.as_ref()?;
        let idle = shown.loading.running.load(Ordering::Acquire) == 0 && self.planning.is_none();
        crate::gui::frames::REGION_IDLE.store(idle, Ordering::Relaxed);
        // The world about the interior (the second layer on) through the
        // part of the screen it is seen through.
        self.view.outside_cut = self.inside.as_ref().and_then(|i| i.outside).map(|rect| (rect, 1));
        Some(match inside_drawn {
            Some((rooms, world, outside)) => {
                let props: &[Instance] = if outside { &shown.props } else { &[] };
                let started = std::time::Instant::now();
                let response = self.view.show_layers(ui, &[&rooms, &world, props, self.traffic.instances(), self.people.instances()]);
                crate::gui::gpu::phases::ui_part(crate::gui::gpu::phases::UiPart::View, started);
                response
            }
            None => {
                let started = std::time::Instant::now();
                // The region's own instances keep their runs of a model
                // while they stand (not while the plan before is drawn
                // on with them); the traffic's and the people's change
                // every frame.
                let drawn = shown.drawn();
                let world_key = matches!(drawn, std::borrow::Cow::Borrowed(_)).then_some(shown.models_key);
                let keys = [world_key, Some(shown.models_key), None, None];
                let response = self.view.show_layers_kept(ui, &[&drawn, &shown.props, self.traffic.instances(), self.people.instances()], &keys);
                crate::gui::gpu::phases::ui_part(crate::gui::gpu::phases::UiPart::View, started);
                response
            }
        })
    }

    /// The interior section of the inspector: every optional set shown or
    /// the defaults, enter or leave, the rooms with their entities, the
    /// eye's room, the culling by portals, the entered interior's sets.
    pub(super) fn interior_section(&mut self, ui: &mut egui::Ui) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let mut every = data.world.shows_every_set();
        let tip = "Show all the optional sets of every interior (a gym's gear, a flat's furniture), which the title switches on by script; some are other states of the same rooms and overlap. A set switched by hand keeps its choice.";
        if kit::toggle(ui, &mut every, "\u{25a6}", "Every optional set", tip) {
            self.show_every_set(ui.ctx(), every);
        }
        let Some(inside) = &mut self.inside else {
            self.enter_buttons(ui);
            return;
        };
        let Some(layout) = data.world.layout(inside.instance) else {
            self.inside = None;
            return;
        };
        let instance = &data.world.index.instances[inside.instance];
        let dictionary = self.gathered.as_ref().map(|g| &g.names.dictionary);
        let name = dictionary.and_then(|d| d.lower(instance.model)).map_or_else(|| format!("{:08x}", instance.model), str::to_owned);
        let eye = inside.eye_room.map_or("outside the rooms".to_owned(), |r| format!("room {r}"));
        kit::note(ui, &format!("{name}: {} rooms, {} portals; the eye is {eye}.", layout.rooms.len(), layout.portals.len()));
        let mut leave = false;
        ui.horizontal(|ui| {
            kit::toggle(ui, &mut inside.portals, "\u{25a3}", "Through portals", "Draw only the rooms seen from the eye's room through the portals (else every room)");
            leave = kit::button(ui, "\u{2715}", "Leave", "Draw everything again").clicked();
        });
        let mine = inside.instance as u32 + 1;
        let mut counts = vec![0usize; layout.rooms.len()];
        for p in data.world.index.placements.iter().filter(|p| p.inside == mine) {
            if let Some(c) = counts.get_mut(usize::from(p.room)) {
                *c += 1;
            }
        }
        for (n, room) in layout.rooms.iter().enumerate() {
            room_row(ui, inside, (n as u16, room, counts[n]), dictionary);
        }
        self.sets_panel(ui, &data, mine);
        if leave {
            self.leave_interior();
        }
    }

    /// Shows every optional set of every interior (`on`), or each
    /// instance's defaults, and plans the region again.
    pub(super) fn show_every_set(&mut self, ctx: &egui::Context, on: bool) {
        if let Some(data) = &self.data {
            data.world.show_every_set(on);
        }
        self.choose(ctx);
    }

    /// Enter and Go in, with a line on what they do.
    fn enter_buttons(&mut self, ui: &mut egui::Ui) {
        kit::note(ui, "Enter the interior picked, or the one about the eye; its rooms are listed here and what is drawn is cut to the rooms seen through its portals");
        ui.horizontal(|ui| {
            if kit::button(ui, "\u{1f6aa}", "Enter", "Enter the interior picked or nearest, where the eye is").clicked() {
                self.enter_interior(false);
            }
            if kit::button(ui, "\u{2192}", "Go in", "Enter it and stand in its largest room").clicked() {
                self.enter_interior(true);
            }
        });
    }
}

/// A room's line: shown or hidden, its number and name, its entities,
/// whether it is seen and its timecycle modifier.
fn room_row(ui: &mut egui::Ui, inside: &mut Inside, (n, room, entities): (u16, &rooms::Room, usize), dictionary: Option<&vg_content::names::Dictionary>) {
    let mut shown = !inside.hidden.contains(&n);
    let seen = inside.seen.get(usize::from(n)).copied().unwrap_or(true);
    ui.horizontal(|ui| {
        if kit::eye(ui, &mut shown, "Show or hide this room") {
            if shown {
                inside.hidden.remove(&n);
            } else {
                inside.hidden.insert(n);
            }
        }
        let label = dictionary.and_then(|d| d.lower(room.name)).map_or_else(|| if n == 0 { "outside".to_owned() } else { format!("room {n}") }, str::to_owned);
        let tc = dictionary.and_then(|d| d.lower(room.timecycle)).map_or(String::new(), |t| format!(", {t}"));
        let text = format!("{n}. {label}: {entities} entities{}{tc}", if seen { "" } else { ", not seen" });
        ui.label(egui::RichText::new(text).color(if seen { theme::palette().text } else { theme::palette().dim }))
            .on_hover_text(format!("Flags {:#x}, floor {}, {} portals; timecycle modifiers {:08x} / {:08x}", room.flags, room.floor, room.portals, room.timecycle, room.timecycle2));
    });
}

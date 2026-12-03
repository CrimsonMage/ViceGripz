//! The self-test's steps of the World view (`--smoke`): each is what a
//! hand would do in the window, done once the region is loaded.

use std::sync::atomic::Ordering;

use eframe::egui;
use vg_content::patch::Edit;

use super::{Mode, Tab, WorldView, pick, yawed};

impl WorldView {
    /// The steady flight of `cruise:<m/s>:<seconds>`: level, ahead, by
    /// the frame's time (at most a tenth of a second a frame, so a stalled
    /// frame loses distance), what is drawn following the eye as in a
    /// flight by hand; the frames' times are measured meanwhile
    /// (`frames.rs`).
    pub(super) fn cruise(&mut self, ctx: &egui::Context) {
        let Some((speed, left)) = self.cruise else {
            return;
        };
        // Along one path, for comparing frames between runs: a fixed step
        // a frame (`VG_CRUISE_STEP`, seconds), and with `VG_CRUISE_WAIT`
        // no step while the region loads (a reference with nothing
        // missing).
        let fixed = std::env::var("VG_CRUISE_STEP").ok().and_then(|v| v.parse::<f32>().ok());
        if std::env::var_os("VG_CRUISE_WAIT").is_some() && !crate::gui::frames::REGION_IDLE.load(Ordering::Relaxed) {
            ctx.request_repaint();
            return;
        }
        let dt = fixed.unwrap_or_else(|| ctx.input(|i| i.unstable_dt).clamp(0.0, 0.1));
        crate::gui::frames::CRUISE_STEPS.fetch_add(1, Ordering::Relaxed);
        let forward = self.view.camera().axes()[2];
        let flat = (forward[0].powi(2) + forward[1].powi(2)).sqrt().max(1e-3);
        for i in 0..2 {
            self.view.eye[i] += forward[i] / flat * speed * dt;
        }
        let left = left - dt;
        self.cruise = (left > 0.0).then_some((speed, left));
        crate::gui::frames::CRUISING.store(self.cruise.is_some(), Ordering::Relaxed);
        ctx.request_repaint();
    }

    /// The next step waits: during a steady flight, at `waitnames`
    /// while the names are not there, and at a picture while the lights
    /// or the timecycle are being read or the exposure adapts.
    fn waiting(&self, ctx: &egui::Context) -> bool {
        let names = self.naming.is_some() || (self.gathered.is_none() && !self.naming_failed);
        let lit = self.lights.settled(self.view.night || self.view.indoors) && self.timecycle.settled() && (self.tab != Tab::Region || self.view.steady());
        let picture = self.smoke.first().is_some_and(|s| crate::gui::snap::name(s).is_some());
        let waiting = self.cruise.is_some() || (self.smoke.first().is_some_and(|s| s == "waitnames") && names) || (picture && !lit) || self.physics_waiting();
        if waiting {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        waiting
    }

    /// `enter`, `goin`, `leave`; `room:hide:<n>`, `room:show:<n>`,
    /// `room:only:<n>` (and the outside), `portals:on|off` in the
    /// interior entered. Whether the step is one of them.
    fn smoke_room_step(&mut self, step: &str) -> bool {
        match step {
            "enter" => self.enter_interior(false),
            "goin" => self.enter_interior(true),
            "leave" => self.leave_interior(),
            _ if step.starts_with("room:") || step.starts_with("portals:") => self.smoke_room_change(step),
            _ => return false,
        }
        true
    }

    fn smoke_room_change(&mut self, step: &str) {
        let Some(inside) = &mut self.inside else {
            return;
        };
        let words: Vec<&str> = step.split(':').collect();
        let room = words.get(2).and_then(|w| w.parse::<u16>().ok());
        match (words.as_slice(), room) {
            (["portals", on], _) => inside.portals = *on == "on",
            (["room", "hide", _], Some(r)) => {
                inside.hidden.insert(r);
            }
            (["room", "show", _], Some(r)) => {
                inside.hidden.remove(&r);
            }
            (["room", "only", _], Some(r)) => {
                let count = self.data.as_ref().and_then(|d| d.world.layout(inside.instance)).map_or(0, |l| l.rooms.len());
                inside.hidden = (0..count as u16).filter(|&n| n != r && n != 0).collect();
            }
            _ => {}
        }
    }

    /// Does the self-test's steps once the region is loaded: each is
    /// what a hand would do in the window.
    pub(super) fn smoke_steps(&mut self, ctx: &egui::Context, rect: egui::Rect) {
        let idle = self.shown.as_ref().is_some_and(|s| s.loading.running.load(Ordering::Acquire) == 0);
        if !idle || self.snap.is_some() || self.smoke.is_empty() || self.waiting(ctx) {
            return;
        }
        let step = self.smoke.remove(0);
        let pick_at = |view: &mut Self, at: egui::Pos2, add: bool| {
            let (origin, direction) = view.view.ray(rect, at);
            let looked = &view.view;
            if let Some(shown) = &mut view.shown
                && let Some(n) = pick(&shown.instances, origin, direction, |i| looked.shows(i))
            {
                if !add {
                    shown.selected.clear();
                }
                if !shown.selected.contains(&n) {
                    shown.selected.push(n);
                }
            }
        };
        match step.as_str() {
            s if crate::gui::snap::name(s).is_some() => {
                // The camera and the view's size in pixels, so an offscreen
                // picture (`title-render --eye`) can be matched to it.
                let camera = self.view.camera();
                let pixels = rect.size() * ctx.pixels_per_point();
                println!("snap camera: eye {:.3?}, looking at {:.3?}, {:.3} rad from top to bottom, view {}x{} px", camera.eye, camera.target, camera.angle, pixels.x.round(), pixels.y.round());
                self.snap = crate::gui::snap::name(s).map(str::to_owned);
            }
            "wire" => self.view.wire = true,
            "night" => self.view.set_night(true),
            // The title path on or off (`gpu/title/live.rs`).
            "title" | "wgsl" => crate::gui::gpu::TITLE.store(step == "title", Ordering::Relaxed),
            "day" => self.view.set_night(false),
            s if self.view.wind.step(s) => {}
            "lists" => self.lists_open = true,
            "lod" | "finest" => {
                self.by_distance = step == "lod";
                self.load_region(ctx);
            }
            "fly" => {
                self.view.set_mode(Mode::Fly);
                // Half the way toward what is looked at.
                let forward = self.view.camera().axes()[2];
                for i in 0..3 {
                    self.view.eye[i] += forward[i] * self.view.distance * 0.5;
                }
            }
            "stream" => {
                // On past the region, level, by one and a half radii.
                self.view.set_mode(Mode::Fly);
                let forward = self.view.camera().axes()[2];
                let flat = (forward[0].powi(2) + forward[1].powi(2)).sqrt().max(1e-3);
                for i in 0..2 {
                    self.view.eye[i] += forward[i] / flat * self.radius * 1.5;
                }
                self.choose(ctx);
            }
            "pick" => pick_at(self, rect.center(), false),
            "select2" => {
                pick_at(self, rect.center(), false);
                pick_at(self, rect.center() + egui::vec2(rect.width() * 0.12, 0.0), true);
            }
            "move" => {
                let picked = self.picked();
                self.change(&picked, false, |edit, p| {
                    edit.position = Some([p.position[0], p.position[1], p.position[2] + 10.0]);
                    edit.rotation = Some(yawed(p.rotation, 45.0));
                });
            }
            "gizmo" => {
                // A drag of the x arrow by its own length, in two moves:
                // one step.
                let at = self.picked().first().and_then(|&p| Some(self.effective(self.data.as_ref()?, p).position));
                if let Some(gizmo) = at.and_then(|at| self.view.gizmo(rect, at))
                    && let Some(end) = gizmo.ends[0]
                {
                    let half = (end - gizmo.centre) * 0.5;
                    for same in [false, true] {
                        let by = gizmo.along(0, half);
                        self.move_picked([by, 0.0, 0.0], same);
                    }
                }
            }
            "scale" => {
                let picked = self.picked();
                self.change(&picked, false, |edit, p| edit.scale = Some([p.scale[0] * 2.0, p.scale[1] * 2.0]));
            }
            "revert" => {
                if let Some(&first) = self.edits.keys().min() {
                    self.change(&[first], false, |edit, _| *edit = Edit::default());
                }
            }
            "save" => self.save_patches(),
            "load" => self.load_patches(),
            "textured" => {
                self.set_flat(false);
                self.choose(ctx);
            }
            "flat" => {
                self.set_flat(true);
                self.choose(ctx);
            }
            "waitnames" => {}
            "tab:map" => self.tab = Tab::Map,
            other if self.traffic_smoke_step(other) => {}
            other if self.smoke_room_step(other) => {}
            other if self.physics_smoke_step(other) => {}
            other if other.starts_with("minimap") || other.starts_with("compass") => self.smoke_overlay_step(ctx, rect, other),
            other => self.smoke_fly_step(ctx, other),
        }
        ctx.request_repaint();
    }

    /// The self-test's steps of the minimap and the compass:
    /// `minimap:on|off|rotate|north`, `minimap:size:<points>`,
    /// `minimap:span:<metres>`, `minimapclick:fx:fy` (a click at that
    /// share of the minimap: a flight goes there, an orbit turns about
    /// it), `compass:on|off`.
    fn smoke_overlay_step(&mut self, ctx: &egui::Context, view: egui::Rect, step: &str) {
        let parts: Vec<&str> = step.split(':').collect();
        let number = |n: usize| parts.get(n).and_then(|v| v.parse::<f32>().ok());
        match parts[..] {
            ["minimap", "on"] => self.minimap.shown = true,
            ["minimap", "off"] => self.minimap.shown = false,
            ["minimap", "rotate"] => self.minimap.rotate = true,
            ["minimap", "north"] => self.minimap.rotate = false,
            ["minimap", "size", _] => self.minimap.size = number(2).unwrap_or(self.minimap.size),
            ["minimap", "span", _] => self.minimap.span = number(2).unwrap_or(self.minimap.span),
            ["minimapclick", _, _] => {
                if let (Some(fx), Some(fy)) = (number(1), number(2)) {
                    self.minimap_click(ctx, view, [fx, fy]);
                }
            }
            ["compass", on] => self.compass = on == "on",
            _ => {}
        }
    }
}

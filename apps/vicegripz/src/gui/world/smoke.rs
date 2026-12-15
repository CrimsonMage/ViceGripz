//! The self-test's steps of the World view (`--smoke`): each is what a
//! hand would do in the window, done once the region is loaded.

use std::sync::atomic::Ordering;

use eframe::egui;
use vg_content::patch::Edit;

use super::{Mode, Tab, WorldView, pick, yawed};

impl WorldView {
    /// Prints the models of the region whose names hold `text`, with how
    /// many placements each has there (the self-test's `hidename`).
    fn print_placed_named(&self, text: &str) {
        let Some(shown) = &self.shown else {
            return;
        };
        let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for instance in shown.drawn().iter().chain(&shown.props) {
            if let Some(name) = self.names.get(&instance.model).filter(|name| name.to_lowercase().contains(text)) {
                *counts.entry(name.as_str()).or_default() += 1;
            }
        }
        for (name, count) in counts {
            println!("  {count:>5} {name}");
        }
    }

    /// Prints, for the self-test (`pickat`), the instances drawn whose box
    /// the ray from `origin` along `direction` passes through, the
    /// smallest first (at most [`UNDER`]): each model's name, place and
    /// box, and its parts as the GPU draws them.
    /// Prints, for the self-test (`lightsnear`), the lights the view holds
    /// within the step's distance of the eye: where, colour, intensity,
    /// reach, kind, cone, corona, hours, whether a distant list's.
    fn print_lights_near(&self, step: &str) {
        let within = step["lightsnear:".len()..].parse::<f32>().unwrap_or(30.0);
        let eye = self.view.eye;
        let distance = |l: &vg_content::lights::Light| (0..3).map(|a| (l.position[a] - eye[a]).powi(2)).sum::<f32>().sqrt();
        let mut near: Vec<_> = self.view.lights.iter().filter(|l| distance(l) <= within).collect();
        near.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
        println!("{step}: {} of {} lights", near.len(), self.view.lights.len());
        for l in near {
            println!(
                "- at {:.1?} ({:.1} m): colour {:?}, intensity {}, reach {}, kind {}, cone {:.3}, corona {:?}, hours {:08x}, distant {}, category {}",
                l.position,
                distance(l),
                l.colour,
                l.intensity,
                l.reach,
                l.kind,
                l.cone,
                l.corona,
                l.hours,
                l.distant,
                l.category
            );
        }
    }

    fn print_under(&self, step: &str, origin: [f32; 3], direction: [f32; 3]) {
        const UNDER: usize = 6;
        let Some(shown) = &self.shown else {
            return;
        };
        let drawn = shown.drawn();
        let mut hit: Vec<&crate::gui::view3d::Instance> = drawn.iter().chain(&shown.props).filter(|i| crate::gui::view3d::enters(i, origin, direction).is_some()).collect();
        hit.sort_by(|a, b| crate::gui::view3d::box_size(a).total_cmp(&crate::gui::view3d::box_size(b)));
        println!("{step}: {} instances under the point", hit.len());
        let Ok(gpu) = self.view.gpu.lock() else {
            return;
        };
        for instance in hit.into_iter().take(UNDER) {
            let name = self.names.get(&instance.model).map_or("not named", String::as_str);
            let place = [instance.matrix[0][3], instance.matrix[1][3], instance.matrix[2][3]];
            // The length of each of the matrix's axes: its scale along them.
            let scale: [f32; 3] = std::array::from_fn(|column| (0..3).map(|row| instance.matrix[row][column].powi(2)).sum::<f32>().sqrt());
            println!("- {name} (model {:016x}) at {place:.1?}, box {:.1?} to {:.1?}, scale {scale:.2?}, category {}, tint row {}", instance.model, instance.low, instance.high, instance.category, instance.tint);
            println!("  rows {:.3?}", instance.matrix);
            println!("{}", gpu.describe(instance.model).unwrap_or_else(|| "  not on the GPU".into()));
        }
    }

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

    /// Whether a `wait:<seconds>` step holds the self-test: from when it
    /// is first the next step until its seconds have passed (frames keep
    /// drawing meanwhile, for timings).
    pub(super) fn timed_wait(&mut self) -> bool {
        let Some(seconds) = self.smoke.first().and_then(|s| s.strip_prefix("wait:")).and_then(|v| v.parse::<f32>().ok()) else {
            self.smoke_until = None;
            return false;
        };
        let until = *self.smoke_until.get_or_insert_with(|| std::time::Instant::now() + std::time::Duration::from_secs_f32(seconds.max(0.0)));
        let holding = std::time::Instant::now() < until;
        if !holding {
            self.smoke_until = None;
        }
        holding
    }

    /// The next step waits: during a steady flight, at `waitnames`
    /// while the names are not there, at `waitrays` while the ray-traced
    /// shadows' structures are being built, at `wait:<seconds>` for that
    /// long, and at a picture while the lights or the timecycle are being
    /// read or the exposure adapts.
    fn waiting(&mut self, ctx: &egui::Context) -> bool {
        let names = self.naming.is_some() || (self.gathered.is_none() && !self.naming_failed);
        let lit = self.lights.settled_for(self.tab == Tab::Region) && self.timecycle.settled() && self.particles.settled() && (self.tab != Tab::Region || self.view.steady());
        let picture = self.smoke.first().is_some_and(|s| crate::gui::snap::name(s).is_some());
        let rays = self.smoke.first().is_some_and(|s| s == "waitrays") && self.view.gpu.lock().is_ok_and(|gpu| gpu.rays_building());
        let timed = self.timed_wait();
        let waiting = self.cruise.is_some() || (self.smoke.first().is_some_and(|s| s == "waitnames") && names) || rays || timed || (picture && !lit) || self.physics_waiting();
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
            "day" => self.view.set_night(false),
            s if self.diagnostic_step(rect, s) => {}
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
            other if self.people_smoke_step(other) => {}
            other if self.smoke_room_step(other) => {}
            other if self.physics_smoke_step(other) => {}
            other if self.particles.smoke_step(other) => {}
            other if other.starts_with("minimap") || other.starts_with("compass") => self.smoke_overlay_step(ctx, rect, other),
            other => self.smoke_fly_step(ctx, other),
        }
        ctx.request_repaint();
    }

    /// The self-test's steps for finding what draws something; whether
    /// `step` was one: `rays`/`norays` (the ray-traced shadows on or off,
    /// `gpu/raytrace.rs`), `waitrays` (held in `waiting` until their
    /// structures are built, then what they hold), `wait:<seconds>` (held
    /// in `waiting`, `timed_wait`), `hidename:<text>`/`showname:<text>`
    /// (the placements of models whose names hold the text hidden, or
    /// shown again), `pickat:fx:fy` (the placements under that share
    /// of the view's width and height, their models' parts as drawn) and
    /// `lightsnear:<metres>` (the lights the view holds within that
    /// distance of the eye, nearest first).
    fn diagnostic_step(&mut self, rect: egui::Rect, step: &str) -> bool {
        match step {
            "rays" | "norays" => crate::gui::gpu::raytrace::RAYTRACE.store(step == "rays", Ordering::Relaxed),
            "waitrays" => {
                if let Ok(gpu) = self.view.gpu.lock() {
                    println!("waitrays: {}", gpu.rays_report());
                }
            }
            s if s.starts_with("wait:") => {}
            s if s.starts_with("hidename:") || s.starts_with("showname:") => self.hide_named(s),
            s if s.starts_with("lightsnear:") => self.print_lights_near(s),
            s if s.starts_with("pickat:") => {
                let mut fractions = s["pickat:".len()..].split(':').filter_map(|v| v.parse::<f32>().ok());
                if let (Some(fx), Some(fy)) = (fractions.next(), fractions.next()) {
                    let (origin, direction) = self.view.ray(rect, rect.min + egui::vec2(rect.width() * fx, rect.height() * fy));
                    self.print_under(s, origin, direction);
                }
            }
            _ => return false,
        }
        true
    }

    /// `hidename:<text>` or `showname:<text>`: hides the placements of the
    /// models whose names hold the text (and lists them), or shows them
    /// again.
    fn hide_named(&mut self, step: &str) {
        let (hide, text) = step.split_once(':').map(|(what, text)| (what == "hidename", text.to_lowercase())).unwrap_or_default();
        let keys = self.names.iter().filter(|(_, name)| name.to_lowercase().contains(&text)).map(|(&key, _)| key);
        if hide {
            self.view.hidden_models.extend(keys);
        } else {
            for key in keys {
                self.view.hidden_models.remove(&key);
            }
        }
        println!("{step}: {} models hidden", self.view.hidden_models.len());
        if hide {
            self.print_placed_named(&text);
        }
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

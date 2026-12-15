//! The traffic in the World view's window: its section of the side
//! panel, the spawn points' markers and the road paths drawn over the 3D
//! view, and its self-test steps.

use eframe::egui;
use vg_content::roads::{Link, Way};

use super::super::WorldView;
use crate::gui::kit;

/// How high a spawn point's marker stands and how long its arrow is.
const MARKER_HEIGHT: f32 = 1.8;
const MARKER_ARROW: f32 = 1.6;
/// The road paths are drawn within this many metres of the eye.
const ROAD_LINES: f32 = 200.0;

/// The road paths' colours: roads, water, tracks.
const WAY_COLOURS: [egui::Color32; 3] = [egui::Color32::from_rgb(235, 225, 190), egui::Color32::from_rgb(90, 160, 255), egui::Color32::from_gray(150)];

/// The links within [`ROAD_LINES`] of `eye` by way (as [`WAY_COLOURS`]),
/// each two-way link once.
fn road_lines(roads: &vg_content::roads::Roads, eye: [f32; 3]) -> [Vec<([f32; 3], [f32; 3])>; 3] {
    let mut by_way: [Vec<([f32; 3], [f32; 3])>; 3] = Default::default();
    for n in roads.within([eye[0], eye[1]], ROAD_LINES) {
        let a = roads.nodes[n as usize];
        let way = match a.way() {
            Way::Road => 0,
            Way::Water => 1,
            Way::Track => 2,
        };
        for l in roads.links_of(n).iter().filter(|l| l.to != Link::NOWHERE && (l.to > n || l.against == 0)) {
            by_way[way].push((a.position, roads.nodes[l.to as usize].position));
        }
    }
    by_way
}

/// A spawn point's marker: a post and an arrow the way it faces.
fn marker(at: [f32; 3], heading: f32) -> [([f32; 3], [f32; 3]); 4] {
    let top = [at[0], at[1], at[2] + MARKER_HEIGHT];
    let (sin, cos) = heading.sin_cos();
    let tip = [top[0] - sin * MARKER_ARROW, top[1] + cos * MARKER_ARROW, top[2]];
    let wing = |side: f32| [tip[0] + (sin - side * cos) * 0.4, tip[1] + (-cos - side * sin) * 0.4, tip[2]];
    [(at, top), (top, tip), (tip, wing(1.0)), (tip, wing(-1.0))]
}

impl WorldView {
    /// Once a frame, in the region: the traffic's reading, choosing and
    /// laying out (see `Traffic::update`).
    pub(in crate::gui::world) fn traffic_frame(&mut self, ctx: &egui::Context) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let eye = self.view.camera().eye;
        let gathered = self.gathered.clone();
        self.drive_by_keys(ctx);
        self.traffic.update(ctx, &data, gathered.as_ref(), (&self.root, &self.cache), (&self.view.gpu, &self.physics.physics), eye);
        if let Some(at) = self.traffic.driven_at(&self.physics.physics) {
            let distance = self.view.distance.clamp(6.0, 30.0);
            self.view.look_at([at[0], at[1], at[2] + 1.0], distance);
            ctx.request_repaint();
        }
    }

    /// The keys drive the driven vehicle: W or Up the throttle, S or Down
    /// back (a brake while moving forward), A D or Left Right the
    /// steering, Space the brakes. Not while a field takes the keys or a
    /// self-test's driver holds the controls.
    fn drive_by_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let keys = ctx.input(|i| {
            let down = |a: egui::Key, b: egui::Key| i.key_down(a) || i.key_down(b);
            let axis = |plus: bool, minus: bool| f32::from(u8::from(plus)) - f32::from(u8::from(minus));
            (
                axis(down(egui::Key::W, egui::Key::ArrowUp), down(egui::Key::S, egui::Key::ArrowDown)),
                axis(down(egui::Key::A, egui::Key::ArrowLeft), down(egui::Key::D, egui::Key::ArrowRight)),
                i.key_down(egui::Key::Space),
            )
        });
        self.traffic.drive_keys(keys.0, keys.1, keys.2);
    }

    /// Starts driving at the place the view looks at.
    fn start_driving_here(&mut self, name: Option<&str>) {
        let camera = self.view.camera();
        let forward = camera.axes()[2];
        let at: [f32; 3] = std::array::from_fn(|k| camera.eye[k] + forward[k] * self.view.distance);
        if let Err(e) = self.traffic.start_driving(&mut self.physics.physics, at, name) {
            self.traffic.message = format!("Not driving: {e}.");
        }
    }

    /// The side panel's section: what is shown, the budget, what was read.
    pub(in crate::gui::world) fn traffic_section(&mut self, ui: &mut egui::Ui) {
        let t = &mut self.traffic;
        ui.horizontal_wrapped(|ui| {
            kit::toggle(ui, &mut t.parked_on, "\u{1f697}", "Parked", "Vehicles at the title's vehicle spawn points about the eye");
            kit::toggle(ui, &mut t.moving_on, "\u{27a4}", "Traffic", "Cars that drive the road paths at their speed limits (held while the world is frozen)");
            kit::toggle(ui, &mut t.markers, "\u{2316}", "Spawn markers", "A post and an arrow at each vehicle spawn point about the eye");
            kit::toggle(ui, &mut t.roads, "\u{2504}", "Road paths", "The road paths' links about the eye: roads light, water blue, tracks grey");
            let mut exhausts = !t.exhausts_off;
            kit::toggle(ui, &mut exhausts, "\u{2601}", "Exhausts", "The vehicles' exhaust smoke within its range of the eye");
            t.exhausts_off = !exhausts;
        });
        ui.horizontal(|ui| {
            kit::label(ui, "Within");
            ui.add(egui::DragValue::new(&mut t.budget.radius).range(30.0..=600.0).suffix(" m"));
            kit::label(ui, "Parked");
            ui.add(egui::DragValue::new(&mut t.budget.parked).range(0..=200));
            kit::label(ui, "Cars");
            ui.add(egui::DragValue::new(&mut t.budget.cars).range(0..=100));
        });
        let mut drive = false;
        let mut stop = false;
        ui.horizontal(|ui| {
            drive = kit::button(ui, "\u{1f3ce}", "Drive", "Drive a vehicle on the road nearest the view's middle, on the physics: W S throttle and back, A D steer, Space brakes").clicked();
            stop = kit::button(ui, "\u{2715}", "Stop driving", "Take the driven vehicle away").clicked();
        });
        if !t.message.is_empty() {
            kit::note(ui, &t.message);
        }
        kit::note(ui, &format!("Untraced stand-ins: {}.", super::physical::untraced().join("; ")));
        kit::note(ui, &format!("{} vehicles drawn, {} cars driving.", t.vehicles_drawn(), t.cars.len()));
        if let Some(line) = t.driven_text() {
            kit::note(ui, &line);
        }
        if drive {
            self.start_driving_here(None);
        }
        if stop {
            self.traffic.stop_driving(&mut self.physics.physics);
        }
    }

    /// The markers and road paths over the 3D view in `rect`.
    pub(in crate::gui::world) fn traffic_overlay(&self, ui: &egui::Ui, rect: egui::Rect) {
        let t = &self.traffic;
        let (Some(facts), Some(data)) = (t.facts.as_ref(), self.data.as_ref()) else {
            return;
        };
        let eye = self.view.camera().eye;
        if t.roads {
            for (lines, colour) in road_lines(&facts.roads, eye).iter().zip(WAY_COLOURS) {
                self.view.lines(ui, rect, lines, egui::Stroke::new(1.5, colour));
            }
        }
        if t.markers {
            let points = &data.world.index.points;
            let near = |k: &&u32| {
                let p = points[**k as usize].position;
                (p[0] - eye[0]).hypot(p[1] - eye[1]) <= t.budget.radius
            };
            let posts: Vec<([f32; 3], [f32; 3])> = facts.spawns.iter().filter(near).flat_map(|&k| marker(points[k as usize].position, points[k as usize].heading)).collect();
            self.view.lines(ui, rect, &posts, egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 170, 30)));
        }
    }

    /// The traffic's self-test steps; whether `step` is one of them:
    /// `parked:on|off`, `traffic:on|off`, `traffic:<cars>`,
    /// `markers:on|off`, `roadlines:on|off`, `exhausts:on|off`,
    /// `vehiclepaint:on|off` (the presets' paints, or the view's),
    /// `vehicles:<radius>`,
    /// `drive[:<name>]` (on the road nearest the view's middle; after
    /// `waitcollision`), `hold:<throttle>:<steering>:<seconds>` (the
    /// driver holds them for that long of the physics' time, then
    /// brakes), `stopdriving`,
    /// `waitvehicles` (until the vehicles about are assembled),
    /// `frames:<n>` (n frames pass), `lookcar[:<distance>]` and
    /// `lookparked[:<distance>]` (the orbit looks at the first car, or the
    /// nearest parked vehicle).
    pub(in crate::gui::world) fn traffic_smoke_step(&mut self, step: &str) -> bool {
        let (what, value) = step.split_once(':').unwrap_or((step, ""));
        let on = value != "off";
        let number = value.parse::<f32>().ok();
        let t = &mut self.traffic;
        match what {
            "parked" => t.parked_on = on,
            "traffic" => match number {
                Some(n) => {
                    t.moving_on = true;
                    t.budget.cars = n as usize;
                }
                None => t.moving_on = on,
            },
            "markers" => t.markers = on,
            "roadlines" => t.roads = on,
            "exhausts" => t.exhausts_off = !on,
            "vehiclepaint" => t.paint_off = !on,
            "vehicles" => t.budget.radius = number.unwrap_or(t.budget.radius),
            "waitvehicles" if !t.settled() => self.smoke.insert(0, step.to_owned()),
            "waitvehicles" => {}
            "frames" => {
                if let Some(n) = number.filter(|&n| n >= 1.0) {
                    self.smoke.insert(0, format!("frames:{}", n as u32 - 1));
                }
            }
            "drive" => {
                let name = (!value.is_empty()).then(|| value.to_owned());
                self.start_driving_here(name.as_deref());
            }
            "stopdriving" => self.traffic.stop_driving(&mut self.physics.physics),
            "hold" => {
                let v: Vec<f32> = value.split(':').filter_map(|v| v.parse().ok()).collect();
                if let [throttle, steering, seconds] = v[..] {
                    self.traffic.hold(throttle, steering, seconds);
                }
            }
            "lookcar" | "lookparked" => {
                let at = if what == "lookcar" { t.first_car() } else { t.nearest_parked(self.view.camera().eye) };
                if let Some(at) = at {
                    self.view.look_at([at[0], at[1], at[2] + 1.0], number.unwrap_or(14.0));
                }
            }
            _ => return false,
        }
        true
    }
}

impl super::Traffic {
    /// Vehicles drawn last frame.
    pub(super) fn vehicles_drawn(&self) -> usize {
        let parked = if self.parked_on { self.parked.iter().take(self.budget.parked).filter(|p| self.shop.any(&p.name).is_some()).count() } else { 0 };
        parked + self.cars.len()
    }

    /// Whether what is asked is read and assembled (the self-test waits).
    fn settled(&self) -> bool {
        let read = self.facts.is_some() || (self.reading.is_none() && !self.message.is_empty() && self.message.starts_with("Vehicle data not read"));
        let vehicles = !(self.parked_on || self.moving_on) || (self.planning.is_none() && self.planned_at.is_some() && self.shop.pending() == 0);
        read && vehicles && self.cars_settled()
    }

    /// Whether the traffic's cars are there: off, driving, none of their
    /// kinds could be assembled, or no road about the eye starts one.
    pub(super) fn cars_settled(&self) -> bool {
        !self.moving_on || !self.cars.is_empty() || self.roadless || self.kinds().iter().all(|k| self.shop.failed(k))
    }

    /// Where the first car stands.
    fn first_car(&self) -> Option<[f32; 3]> {
        let facts = self.facts.as_ref()?;
        super::drive::stand(&facts.roads, self.cars.first()?).map(|s| s.position)
    }

    /// Where the parked vehicle nearest `eye` stands (of those drawn).
    fn nearest_parked(&self, eye: [f32; 3]) -> Option<[f32; 3]> {
        self.parked
            .iter()
            .filter(|p| self.shop.any(&p.name).is_some())
            .map(|p| p.position)
            .min_by(|a, b| (a[0] - eye[0]).hypot(a[1] - eye[1]).total_cmp(&(b[0] - eye[0]).hypot(b[1] - eye[1])))
    }
}

impl super::Traffic {
    /// The keys' throttle, steering and brake for the driven vehicle,
    /// unless a self-test's driver holds the controls.
    fn drive_keys(&mut self, throttle: f32, steering: f32, brake: bool) {
        if let Some(d) = self.driven.as_mut().filter(|d| d.held.is_none()) {
            d.driver = super::physical::Driver { throttle, steering, brake: if brake { 1.0 } else { 0.0 } };
        }
    }

    /// A self-test's driver: these controls for `seconds` of the physics'
    /// time, then the brakes.
    fn hold(&mut self, throttle: f32, steering: f32, seconds: f32) {
        if let Some(d) = &mut self.driven {
            d.driver = super::physical::Driver { throttle, steering, brake: 0.0 };
            d.held = Some(seconds);
        }
    }

    /// Where the driven vehicle is.
    fn driven_at(&self, physics: &crate::physics::Physics) -> Option<[f32; 3]> {
        self.driven.as_ref()?.vehicle.pose(physics).map(|p| p.position)
    }

    /// The driven vehicle in a line: its name, speed and wheels down.
    fn driven_text(&self) -> Option<String> {
        let d = self.driven.as_ref()?;
        let wheels = d.vehicle.wheels().len();
        Some(format!("Driving {}: {:.1} m/s, {} of {wheels} wheels on the ground.", d.name, d.vehicle.speed(), d.vehicle.grounded()))
    }
}

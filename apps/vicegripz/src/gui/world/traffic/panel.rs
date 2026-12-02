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

impl WorldView {
    /// Once a frame, in the region: the traffic's reading, choosing and
    /// laying out (see `Traffic::update`).
    pub(in crate::gui::world) fn traffic_frame(&mut self, ctx: &egui::Context) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let eye = self.view.camera().eye;
        let gathered = self.gathered.clone();
        self.traffic.update(ctx, &data, gathered.as_ref(), (&self.root, &self.cache), &self.view.gpu, eye);
    }

    /// The side panel's section: what is shown, the budget, what was read.
    pub(in crate::gui::world) fn traffic_section(&mut self, ui: &mut egui::Ui) {
        let t = &mut self.traffic;
        ui.horizontal_wrapped(|ui| {
            kit::toggle(ui, &mut t.parked_on, "\u{1f697}", "Parked", "Vehicles at the title's vehicle spawn points about the eye");
            kit::toggle(ui, &mut t.moving_on, "\u{27a4}", "Traffic", "Cars that drive the road paths at their speed limits (held while the world is frozen)");
            kit::toggle(ui, &mut t.markers, "\u{2316}", "Spawn markers", "A post and an arrow at each vehicle spawn point about the eye");
            kit::toggle(ui, &mut t.roads, "\u{2504}", "Road paths", "The road paths' links about the eye: roads light, water blue, tracks grey");
        });
        ui.horizontal(|ui| {
            kit::label(ui, "Within");
            ui.add(egui::DragValue::new(&mut t.budget.radius).range(30.0..=600.0).suffix(" m"));
            kit::label(ui, "Parked");
            ui.add(egui::DragValue::new(&mut t.budget.parked).range(0..=200));
            kit::label(ui, "Cars");
            ui.add(egui::DragValue::new(&mut t.budget.cars).range(0..=100));
        });
        if !t.message.is_empty() {
            kit::note(ui, &t.message);
        }
        kit::note(ui, &format!("{} vehicles drawn, {} cars driving.", t.vehicles_drawn(), t.cars.len()));
    }

    /// The markers and road paths over the 3D view in `rect`.
    pub(in crate::gui::world) fn traffic_overlay(&self, ui: &egui::Ui, rect: egui::Rect) {
        let t = &self.traffic;
        let (Some(facts), Some(data)) = (t.facts.as_ref(), self.data.as_ref()) else {
            return;
        };
        let eye = self.view.camera().eye;
        let near = |p: [f32; 3], r: f32| (p[0] - eye[0]).hypot(p[1] - eye[1]) <= r;
        if t.roads {
            let roads = &facts.roads;
            let mut by_way: [Vec<([f32; 3], [f32; 3])>; 3] = Default::default();
            for n in roads.within([eye[0], eye[1]], ROAD_LINES) {
                let a = roads.nodes[n as usize];
                for l in roads.links_of(n).iter().filter(|l| l.to != Link::NOWHERE && (l.to > n || l.against == 0)) {
                    let b = roads.nodes[l.to as usize].position;
                    let way = match a.way() {
                        Way::Road => 0,
                        Way::Water => 1,
                        Way::Track => 2,
                    };
                    by_way[way].push((a.position, b));
                }
            }
            let colours = [egui::Color32::from_rgb(235, 225, 190), egui::Color32::from_rgb(90, 160, 255), egui::Color32::from_gray(150)];
            for (lines, colour) in by_way.iter().zip(colours) {
                self.view.lines(ui, rect, lines, egui::Stroke::new(1.5, colour));
            }
        }
        if t.markers {
            let points = &data.world.index.points;
            let mut posts = Vec::new();
            for &k in &facts.spawns {
                let p = points[k as usize];
                if !near(p.position, t.budget.radius) {
                    continue;
                }
                let top = [p.position[0], p.position[1], p.position[2] + MARKER_HEIGHT];
                let (sin, cos) = p.heading.sin_cos();
                let tip = [top[0] - sin * MARKER_ARROW, top[1] + cos * MARKER_ARROW, top[2]];
                let wing = |side: f32| [tip[0] + (sin - side * cos) * 0.4, tip[1] + (-cos - side * sin) * 0.4, tip[2]];
                posts.extend([(p.position, top), (top, tip), (tip, wing(1.0)), (tip, wing(-1.0))]);
            }
            self.view.lines(ui, rect, &posts, egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 170, 30)));
        }
    }

    /// The traffic's self-test steps; whether `step` is one of them:
    /// `parked:on|off`, `traffic:on|off`, `traffic:<cars>`,
    /// `markers:on|off`, `roadlines:on|off`, `vehicles:<radius>`,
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
            "vehicles" => t.budget.radius = number.unwrap_or(t.budget.radius),
            "waitvehicles" if !t.settled() => self.smoke.insert(0, step.to_owned()),
            "waitvehicles" => {}
            "frames" => {
                if let Some(n) = number.filter(|&n| n >= 1.0) {
                    self.smoke.insert(0, format!("frames:{}", n as u32 - 1));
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
    fn vehicles_drawn(&self) -> usize {
        let parked = if self.parked_on { self.parked.iter().take(self.budget.parked).filter(|p| self.shop.ready.contains_key(&p.name)).count() } else { 0 };
        parked + self.cars.len()
    }

    /// Whether what is asked is read and assembled (the self-test waits).
    fn settled(&self) -> bool {
        let read = self.facts.is_some() || (self.reading.is_none() && !self.message.is_empty() && self.message.starts_with("Vehicle data not read"));
        let vehicles = !(self.parked_on || self.moving_on) || (self.planning.is_none() && self.planned_at.is_some() && self.shop.pending() == 0);
        let cars = !self.moving_on || !self.cars.is_empty() || self.kinds().iter().all(|k| self.shop.failed(k));
        read && vehicles && cars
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
            .filter(|p| self.shop.ready.contains_key(&p.name))
            .map(|p| p.position)
            .min_by(|a, b| (a[0] - eye[0]).hypot(a[1] - eye[1]).total_cmp(&(b[0] - eye[0]).hypot(b[1] - eye[1])))
    }
}

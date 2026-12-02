//! Vehicles in the World view: parked vehicles at the title's vehicle
//! spawn points, traffic that drives the road paths, the spawn points'
//! markers and the roads drawn over the view (`traffic/panel.rs`).
//!
//! The spawn points are the world's scenario points of the types a
//! `CScenarioVehicleInfo` defines; each names a model set, whose models
//! are vehicles with a handling entry (`traffic/facts.rs`). The vehicles
//! are assembled as the Models view assembles them (`traffic/models.rs`),
//! at most [`Budget::types`] kinds at once and within
//! [`Budget::radius`] of the eye. The traffic drives the title's road
//! paths at their speed limits (`traffic/drive.rs`), moved by the
//! physics' fixed steps: a frozen world holds it.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};

use eframe::egui;
use vg_content::assembly::{self, Matrix};

use super::Data;
use super::named::Gathered;
use crate::gui::gpu::Gpu;
use crate::gui::view3d::Instance;
use crate::physics::Physics;

mod drive;
mod facts;
mod models;
mod panel;

use drive::Car;
use facts::{Facts, Parked};
use models::{Assembled, Shop};

/// How much of the world gets vehicles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Budget {
    /// Metres from the eye (seen from above) parked vehicles stand within
    /// and traffic drives within.
    pub radius: f32,
    /// Parked vehicles at most, the nearest.
    pub parked: usize,
    /// Cars driving at most.
    pub cars: usize,
    /// Kinds of vehicle assembled at most.
    pub types: usize,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget { radius: 150.0, parked: 40, cars: 16, types: 8 }
    }
}

/// The eye moves this far (metres) before the parked vehicles about it
/// are chosen again.
const REPLAN: f32 = 40.0;
/// Traffic farther than this past the radius is taken away (and new cars
/// start nearer).
const FAR: f32 = 1.4;

/// The vehicles of the World view.
#[derive(Default)]
pub(super) struct Traffic {
    /// What is shown: the spawn points' markers, the road paths, the
    /// parked vehicles, the traffic.
    pub markers: bool,
    pub roads: bool,
    pub parked_on: bool,
    pub moving_on: bool,
    pub budget: Budget,
    facts: Option<Arc<Facts>>,
    reading: Option<Receiver<Result<Facts, String>>>,
    planning: Option<Receiver<Vec<Parked>>>,
    /// Where the parked vehicles were chosen about.
    planned_at: Option<[f32; 2]>,
    parked: Vec<Parked>,
    /// The traffic's cars and the vehicle each is (by name).
    cars: Vec<Car>,
    car_names: Vec<String>,
    shop: Shop,
    instances: Vec<Instance>,
    /// Steps the traffic was moved by (the self-test counts them).
    pub steps: u64,
    pub message: String,
}

impl Traffic {
    /// Whether anything of it is asked for.
    fn wanted(&self) -> bool {
        self.markers || self.roads || self.parked_on || self.moving_on
    }

    /// The instances of the vehicles to draw this frame.
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    /// Once a frame: reads what is missing, chooses the parked vehicles
    /// about `eye`, starts and ends cars, assembles the vehicles wanted
    /// and lays out the instances.
    pub fn update(&mut self, ctx: &egui::Context, data: &Arc<Data>, names: Option<&Arc<Gathered>>, (root, cache): (&std::path::Path, &std::path::Path), gpu: &std::sync::Mutex<Gpu>, eye: [f32; 3]) {
        if !self.wanted() {
            self.instances.clear();
            return;
        }
        let Some(names) = names else {
            self.message = "Vehicles wait for the names to be gathered.".into();
            return;
        };
        self.read_facts(ctx, data, names, root, cache);
        let Some(facts) = self.facts.clone() else {
            return;
        };
        self.plan_parked(ctx, data, &facts, [eye[0], eye[1]]);
        self.keep_cars(&facts, eye);
        self.order_models(data, names);
        self.shop.check(gpu);
        if self.shop.poll(gpu) || self.shop.pending() > 0 {
            ctx.request_repaint();
        }
        self.lay_out(&facts);
    }

    fn read_facts(&mut self, ctx: &egui::Context, data: &Arc<Data>, names: &Arc<Gathered>, root: &std::path::Path, cache: &std::path::Path) {
        if self.facts.is_some() {
            return;
        }
        if let Some(reading) = &self.reading {
            match reading.try_recv() {
                Ok(Ok(facts)) => {
                    self.message = format!(
                        "{} handling entries, {} model sets, {} vehicle spawn points, {} road nodes.",
                        facts.vehicles.handling_entries(),
                        facts.vehicles.sets.len(),
                        facts.spawns.len(),
                        facts.roads.nodes.len()
                    );
                    self.facts = Some(Arc::new(facts));
                    self.reading = None;
                }
                Ok(Err(e)) => {
                    self.message = format!("Vehicle data not read: {e}");
                    self.reading = None;
                }
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            }
            return;
        }
        if !self.message.starts_with("Vehicle data not read") {
            self.message = "Reading the vehicle data and the road paths...".into();
            let (send, receive) = sync_channel(1);
            let (data, names, root, cache, ctx) = (Arc::clone(data), Arc::clone(names), root.to_path_buf(), cache.to_path_buf(), ctx.clone());
            std::thread::spawn(move || {
                let _ = send.send(facts::read(&data, &names, &root, &cache));
                ctx.request_repaint();
            });
            self.reading = Some(receive);
        }
    }

    /// Chooses the parked vehicles again once the eye has moved
    /// [`REPLAN`] metres, on a thread (each point's model set is read off
    /// its map).
    fn plan_parked(&mut self, ctx: &egui::Context, data: &Arc<Data>, facts: &Arc<Facts>, centre: [f32; 2]) {
        if let Some(planning) = &self.planning
            && let Ok(parked) = planning.try_recv()
        {
            self.parked = parked;
            self.planning = None;
        }
        let moved = self.planned_at.is_none_or(|at| (at[0] - centre[0]).hypot(at[1] - centre[1]) > REPLAN);
        if !(self.parked_on || self.moving_on) || self.planning.is_some() || !moved {
            return;
        }
        self.planned_at = Some(centre);
        let (send, receive) = sync_channel(1);
        let (data, facts, ctx, radius, most) = (Arc::clone(data), Arc::clone(facts), ctx.clone(), self.budget.radius, self.budget.parked * 3);
        std::thread::spawn(move || {
            let _ = send.send(facts::parked(&data, &facts, centre, radius, most));
            ctx.request_repaint();
        });
        self.planning = Some(receive);
    }

    /// The kinds of vehicle wanted: the most parked about, which the
    /// traffic drives too.
    fn kinds(&self) -> Vec<String> {
        facts::local_mix(&self.parked, self.budget.types)
    }

    fn order_models(&mut self, data: &Arc<Data>, names: &Arc<Gathered>) {
        for name in self.kinds() {
            self.shop.order(&name, data, names, true);
        }
    }

    /// Takes away the cars far from `eye` and starts new ones on the
    /// roads about it, up to the budget, of the kinds assembled.
    fn keep_cars(&mut self, facts: &Facts, eye: [f32; 3]) {
        if !self.moving_on {
            self.cars.clear();
            return;
        }
        let far = self.budget.radius * FAR;
        let roads = &facts.roads;
        let near = |car: &Car| drive::stand(roads, car).is_some_and(|s| (s.position[0] - eye[0]).hypot(s.position[1] - eye[1]) <= far);
        self.cars.retain(near);
        let kinds: Vec<String> = self.kinds().into_iter().filter(|k| self.shop.ready.contains_key(k)).collect();
        if kinds.is_empty() || self.cars.len() >= self.budget.cars {
            return;
        }
        let seed = drive::mix(self.steps as u32, self.cars.len() as u32);
        let wanted = self.budget.cars - self.cars.len();
        for (n, (node, link)) in drive::starts(roads, [eye[0], eye[1]], self.budget.radius, wanted, 25.0, seed).into_iter().enumerate() {
            let name = &kinds[drive::mix(seed, n as u32) as usize % kinds.len()];
            let model = self.car_names.iter().position(|c| c == name).unwrap_or_else(|| {
                self.car_names.push(name.clone());
                self.car_names.len() - 1
            });
            let length = self.shop.ready.get(name).map_or(4.5, |a| a.high[1] - a.low[1]);
            self.cars.push(Car { model, length, from: node, link, along: 0.0, speed: 0.0, seed: drive::mix(seed, node) });
        }
    }

    /// The physics' fixed step: the traffic drives on by `dt` seconds.
    pub fn step(&mut self, _physics: &mut Physics, dt: f32) {
        let Some(facts) = self.facts.clone() else {
            return;
        };
        self.steps += 1;
        drive::step(&facts.roads, &mut self.cars, dt);
    }

    /// The instances of every vehicle whose model is assembled.
    fn lay_out(&mut self, facts: &Facts) {
        self.instances.clear();
        if self.parked_on {
            for p in self.parked.iter().take(self.budget.parked) {
                let Some(a) = self.shop.ready.get(&p.name) else {
                    continue;
                };
                let forward = [-p.heading.sin(), p.heading.cos(), 0.0];
                push_vehicle(&mut self.instances, a, p.position, forward);
            }
        }
        for car in &self.cars {
            let (Some(name), Some(stand)) = (self.car_names.get(car.model), drive::stand(&facts.roads, car)) else {
                continue;
            };
            if let Some(a) = self.shop.ready.get(name) {
                push_vehicle(&mut self.instances, a, stand.position, stand.forward);
            }
        }
        // The view draws a model's instances as one run.
        self.instances.sort_by_key(|i| i.model);
    }
}

/// The frame of a vehicle standing at `ground` (its wheels on it) facing
/// `forward`: its model's +y along the way, +z up.
pub fn frame(a: &Assembled, ground: [f32; 3], forward: [f32; 3]) -> Matrix {
    let length = (forward[0].powi(2) + forward[1].powi(2) + forward[2].powi(2)).sqrt().max(1e-6);
    let f = forward.map(|v| v / length);
    // right = forward × up, up = right × forward.
    let r = {
        let (x, y) = (f[1], -f[0]);
        let n = x.hypot(y).max(1e-6);
        [x / n, y / n, 0.0]
    };
    let u = [r[1] * f[2] - r[2] * f[1], r[2] * f[0] - r[0] * f[2], r[0] * f[1] - r[1] * f[0]];
    let lift = -a.low[2];
    let at: [f32; 3] = std::array::from_fn(|k| ground[k] + u[k] * lift);
    [[r[0], f[0], u[0], at[0]], [r[1], f[1], u[1], at[1]], [r[2], f[2], u[2], at[2]]]
}

/// The instances of vehicle `a` standing at `ground` facing `forward`.
fn push_vehicle(out: &mut Vec<Instance>, a: &Assembled, ground: [f32; 3], forward: [f32; 3]) {
    let whole = frame(a, ground, forward);
    for (matrix, subs) in &a.pieces {
        let m = assembly::mul(&whole, matrix);
        for sub in subs {
            out.push(Instance { category: vg_content::category::Category::Dynamic as u8, ..Instance::plain(sub.key, m, sub.low, sub.high) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assembled() -> Assembled {
        Assembled { pieces: Vec::new(), low: [-1.0, -2.0, -0.5], high: [1.0, 2.0, 1.0], wheels: Vec::new(), wheel_radius: 0.3 }
    }

    #[test]
    fn a_vehicle_faces_its_way_with_its_wheels_on_the_ground() {
        let m = frame(&assembled(), [10.0, 20.0, 5.0], [1.0, 0.0, 0.0]);
        // Its +y along +x, its +x to the right (-y), lifted by its box's bottom.
        assert_eq!([m[0][1], m[1][1], m[2][1]], [1.0, 0.0, 0.0]);
        assert_eq!([m[0][0], m[1][0], m[2][0]], [0.0, -1.0, 0.0]);
        assert_eq!([m[0][3], m[1][3], m[2][3]], [10.0, 20.0, 5.5]);
    }

    #[test]
    fn on_a_slope_the_vehicle_leans_with_the_road() {
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let m = frame(&assembled(), [0.0; 3], [0.0, s, s]);
        assert!((m[2][1] - s).abs() < 1e-6);
        // Up leans back against the slope.
        assert!(m[1][2] < 0.0 && m[2][2] > 0.0);
    }
}

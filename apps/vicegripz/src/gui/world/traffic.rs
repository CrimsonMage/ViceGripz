//! Vehicles in the World view: parked vehicles at the title's vehicle
//! spawn points, traffic that drives the road paths, the spawn points'
//! markers and the roads drawn over the view (`traffic/panel.rs`).
//!
//! The spawn points are the world's scenario points of the types a
//! `CScenarioVehicleInfo` defines; each names a model set, whose models
//! are vehicles with a handling entry (`traffic/facts.rs`). The vehicles
//! are assembled as the Models view assembles them (`traffic/models.rs`),
//! once per kind and detail and shared by every vehicle of it (each an
//! instance of its models), at most [`Budget::types`] kinds wanted at
//! once and within [`Budget::radius`] of the eye. The traffic drives the title's road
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
use crate::physics::vehicle::Vehicle;
use crate::physics::{Physics, Pose, groups};

mod drive;
mod facts;
mod models;
mod paint;
mod panel;
mod physical;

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

/// How often what the traffic holds and costs is written to standard
/// error.
const REPORT_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// The eye moves this far (metres) before the parked vehicles about it
/// are chosen again.
const REPLAN: f32 = 40.0;
/// Traffic farther than this past the radius is taken away (and new cars
/// start nearer).
const FAR: f32 = 1.4;

/// A vehicle driven on the physics: its body and wheels, its handling,
/// what its driver does, and for how many seconds more a self-test's
/// driver holds the controls (none: the keys drive).
struct Driven {
    vehicle: Vehicle,
    name: String,
    handling: vg_content::vehicles::Handling,
    driver: physical::Driver,
    held: Option<f32>,
}

/// The vehicles of the World view.
#[derive(Default)]
pub(super) struct Traffic {
    /// What is shown: the spawn points' markers, the road paths, the
    /// parked vehicles, the traffic.
    pub markers: bool,
    pub roads: bool,
    pub parked_on: bool,
    pub moving_on: bool,
    /// The vehicles' exhausts held off (`particles/exhausts.rs`).
    pub exhausts_off: bool,
    /// The vehicles' presets' paints held off (all take the view's
    /// records; `paint`).
    pub paint_off: bool,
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
    /// The roads about the eye gave no place to start a car last time
    /// cars were wanted (a gated street, the open country).
    roadless: bool,
    shop: Shop,
    /// The vehicles' paint records (`paint`).
    paints: paint::Paints,
    instances: Vec<Instance>,
    /// The vehicle driven by hand (or by the self-test), on the physics.
    driven: Option<Driven>,
    /// Steps the traffic was moved by (the self-test counts them).
    pub steps: u64,
    /// The CPU time spent and frames since the last report.
    cost: (std::time::Duration, u32, Option<std::time::Instant>),
    pub message: String,
}

impl Traffic {
    /// Whether anything of it is asked for.
    fn wanted(&self) -> bool {
        self.markers || self.roads || self.parked_on || self.moving_on
    }

    /// The models of the vehicle kinds resident: the world keeps them on
    /// the GPU, the traffic's budget drops them (`models::Shop`).
    pub fn model_keys(&self) -> Vec<u64> {
        self.shop.model_keys()
    }

    /// The instances of the vehicles to draw this frame.
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    /// Once a frame: reads what is missing, chooses the parked vehicles
    /// about `eye`, starts and ends cars, assembles the vehicles wanted
    /// and lays out the instances.
    pub fn update(&mut self, ctx: &egui::Context, data: &Arc<Data>, names: Option<&Arc<Gathered>>, (root, cache): (&std::path::Path, &std::path::Path), (gpu, physics): (&std::sync::Mutex<Gpu>, &Physics), eye: [f32; 3]) {
        if !self.wanted() && self.driven.is_none() {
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
        let started = std::time::Instant::now();
        self.order_models();
        self.shop.check(gpu);
        let came = self.shop.poll(gpu);
        self.lay_out(&facts, physics, eye);
        if !self.paint_off
            && let Ok(mut gpu) = gpu.lock()
        {
            let dirt = gpu.shading.dirt;
            self.paints.settle((root, cache), ctx, &mut gpu.shading.paint, dirt);
        }
        self.shop.start(data, names);
        self.shop.drop_stale(gpu);
        if came || self.shop.pending() > 0 {
            ctx.request_repaint();
        }
        self.note(started.elapsed());
    }

    /// Adds a frame's CPU time; writes what the traffic holds and costs
    /// when it is time.
    fn note(&mut self, spent: std::time::Duration) {
        self.cost.0 += spent;
        self.cost.1 += 1;
        let since = *self.cost.2.get_or_insert_with(std::time::Instant::now);
        if since.elapsed() < REPORT_EVERY {
            return;
        }
        let (kinds, model_bytes, texture_bytes) = self.shop.resident();
        let mib = |b: usize| b as f64 / 1048576.0;
        eprintln!(
            "traffic: {} vehicles shown, {} instances; {kinds} kinds resident ({:.1} MiB of models, {:.1} MiB of textures given), {} assemblies and {} kinds dropped so far; CPU {:.3} ms a frame over {} frames",
            self.vehicles_drawn(),
            self.instances.len(),
            mib(model_bytes),
            mib(texture_bytes),
            self.shop.assemblies,
            self.shop.dropped,
            self.cost.0.as_secs_f64() * 1e3 / f64::from(self.cost.1.max(1)),
            self.cost.1
        );
        let (made, laid, words) = self.paints.held();
        eprintln!("traffic: paint records: {made} blocks made, {laid} laid ({:.2} MiB)", mib(4 * words));
        self.cost = (std::time::Duration::ZERO, 0, Some(std::time::Instant::now()));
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
                    eprintln!("traffic: {}", self.message);
                    self.facts = Some(Arc::new(facts));
                    self.reading = None;
                }
                Ok(Err(e)) => {
                    self.message = format!("Vehicle data not read: {e}");
                    eprintln!("traffic: {}", self.message);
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
            let kinds = facts::local_mix(&parked, self.budget.types);
            eprintln!("traffic: {} parked vehicles about {:.0},{:.0}; kinds {kinds:?}", parked.len(), centre[0], centre[1]);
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

    /// Asks for the far models of the kinds wanted, so cars can start
    /// as soon as they are read (the nearer details are asked for by the
    /// vehicles that stand near, `lay_out`).
    fn order_models(&mut self) {
        for name in self.kinds() {
            self.shop.get(&name, models::Detail::Far);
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
        let kinds: Vec<String> = self.kinds().into_iter().filter(|k| self.shop.any(k).is_some()).collect();
        if kinds.is_empty() || self.cars.len() >= self.budget.cars {
            return;
        }
        let seed = drive::mix(self.steps as u32, self.cars.len() as u32);
        let wanted = self.budget.cars - self.cars.len();
        let starts = drive::starts(roads, [eye[0], eye[1]], self.budget.radius, wanted, 25.0, seed);
        self.roadless = starts.is_empty() && self.cars.is_empty();
        for (n, (node, link)) in starts.into_iter().enumerate() {
            let name = &kinds[drive::mix(seed, n as u32) as usize % kinds.len()];
            let model = self.car_names.iter().position(|c| c == name).unwrap_or_else(|| {
                self.car_names.push(name.clone());
                self.car_names.len() - 1
            });
            let length = self.shop.any(name).map_or(4.5, |a| a.high[1] - a.low[1]);
            let start = drive::mix(seed, node);
            self.cars.push(Car { model, length, from: node, link, along: 0.0, speed: 0.0, seed: start, spawn: start });
        }
    }

    /// The physics' fixed step: the traffic drives on by `dt` seconds;
    /// the driven vehicle's wheels push its body (before the solver's
    /// step).
    pub fn step(&mut self, physics: &mut Physics, dt: f32) {
        let Some(facts) = self.facts.clone() else {
            return;
        };
        self.steps += 1;
        drive::step(&facts.roads, &mut self.cars, dt);
        let Some(d) = &mut self.driven else {
            return;
        };
        if let Some(left) = &mut d.held {
            *left -= dt;
            if *left <= 0.0 {
                d.held = None;
                d.driver = physical::Driver { brake: 1.0, ..physical::Driver::default() };
            }
        }
        let radius = self.shop.any(&d.name).map_or(0.33, |a| a.wheel_radius);
        let controls = physical::controls(&d.handling, d.driver, d.vehicle.speed(), radius, d.vehicle.wheels().len(), dt);
        d.vehicle.update(physics, controls, dt);
    }

    /// Starts driving vehicle `name` (else the first kind assembled with
    /// a handling entry) on the road nearest `near`, facing along it; the
    /// road must have collision under it.
    pub fn start_driving(&mut self, physics: &mut Physics, near: [f32; 3], name: Option<&str>) -> Result<(), String> {
        let facts = self.facts.clone().ok_or("the vehicle data is not read yet")?;
        let names: Vec<String> = name.map(str::to_owned).into_iter().chain(self.kinds()).collect();
        let (name, assembled, handling) = names
            .iter()
            .find_map(|n| Some((n.clone(), self.shop.any(n)?.clone(), facts.vehicles.handling(vg_content::schema::hash_lower(n))?)))
            .ok_or("no vehicle with a handling entry is assembled yet")?;
        let roads = &facts.roads;
        let (node, link) = drive::starts(roads, [near[0], near[1]], 80.0, 64, 0.0, 1)
            .into_iter()
            .min_by(|a, b| distance(roads.nodes[a.0 as usize].position, near).total_cmp(&distance(roads.nodes[b.0 as usize].position, near)))
            .ok_or("no road near")?;
        let car = Car { model: 0, length: 0.0, from: node, link, along: 0.0, speed: 0.0, seed: 0, spawn: 0 };
        let stand = drive::stand(roads, &car).ok_or("no road near")?;
        let p = stand.position;
        let hit = physics.cast_ray([p[0], p[1], p[2] + 20.0], [0.0, 0.0, -1.0], 60.0, groups::STATIC_WORLD, None).ok_or("no collision under the road yet")?;
        let yaw = (-stand.forward[0]).atan2(stand.forward[1]);
        let lift = -assembled.low[2] + 0.15;
        let pose = Pose { position: [p[0], p[1], hit.point[2] + lift], rotation: [0.0, 0.0, (yaw * 0.5).sin(), (yaw * 0.5).cos()] };
        if let Some(old) = self.driven.take() {
            old.vehicle.remove(physics);
        }
        let vehicle = Vehicle::add(physics, &physical::spec(&handling, &assembled, pose));
        self.driven = Some(Driven { vehicle, name, handling, driver: physical::Driver::default(), held: None });
        Ok(())
    }

    /// Stops driving: the vehicle leaves the world.
    pub fn stop_driving(&mut self, physics: &mut Physics) {
        if let Some(d) = self.driven.take() {
            d.vehicle.remove(physics);
        }
    }

    /// The instances of every vehicle whose model is assembled; the
    /// driven one where its body stands in `physics`.
    /// Lays out the instances of the vehicles shown, each of its kind at
    /// the detail its distance from `eye` asks (`models::Detail`), and
    /// so asks for the details wanted.
    fn lay_out(&mut self, facts: &Facts, physics: &Physics, eye: [f32; 3]) {
        self.instances.clear();
        let shop = &mut self.shop;
        let mut paints = (!self.paint_off).then_some(&mut self.paints);
        let mut tint_of = |name: &str, spawn: u32| paints.as_mut().map_or([0; 4], |p| p.tint_of(name, spawn));
        let mut at = |name: &str, place: [f32; 3]| shop.at(name, distance(place, eye));
        if let Some(d) = &self.driven
            && let Some(pose) = d.vehicle.pose(physics)
            && let Some(a) = at(&d.name, pose.position)
        {
            push_posed(&mut self.instances, &a, posed(pose), tint_of(&d.name, 0));
        }
        if self.parked_on {
            for p in self.parked.iter().take(self.budget.parked) {
                let Some(a) = at(&p.name, p.position) else {
                    continue;
                };
                let forward = [-p.heading.sin(), p.heading.cos(), 0.0];
                push_vehicle(&mut self.instances, &a, (p.position, forward), tint_of(&p.name, p.point));
            }
        }
        for car in &self.cars {
            let (Some(name), Some(stand)) = (self.car_names.get(car.model), drive::stand(&facts.roads, car)) else {
                continue;
            };
            if let Some(a) = at(name, stand.position) {
                push_vehicle(&mut self.instances, &a, (stand.position, stand.forward), tint_of(name, car.spawn));
            }
        }
        // The view draws a model's instances as one run.
        self.instances.sort_by_key(|i| i.model);
    }
}

/// The keys of the exhausts' sources: a kind in the high bits (driving,
/// driven), the car's number below.
const CAR_SOURCE: u64 = 2 << 40;
const DRIVEN_SOURCE: u64 = 3 << 40;

impl Traffic {
    /// The vehicles shown whose models are assembled, as the exhausts'
    /// sources (`particles/exhausts.rs`): the driven one and the traffic;
    /// none with the exhausts held off. A parked vehicle stands at its
    /// spawn point with no driver, its engine off.
    pub fn exhaust_sources(&self, physics: &Physics) -> Vec<super::particles::ExhaustSource> {
        if self.exhausts_off {
            return Vec::new();
        }
        let source = |key: u64, name: &str, frame: Matrix, speed: f32| {
            let a = self.shop.any(name)?;
            Some(super::particles::ExhaustSource { key, name: name.to_owned(), frame, pipes: Arc::clone(&a.pipes), speed })
        };
        let mut out = Vec::new();
        if let Some(d) = &self.driven
            && let Some(pose) = d.vehicle.pose(physics)
        {
            out.extend(source(DRIVEN_SOURCE, &d.name, posed(pose), d.vehicle.speed().abs()));
        }
        let Some(facts) = &self.facts else {
            return out;
        };
        for car in &self.cars {
            let (Some(name), Some(stand)) = (self.car_names.get(car.model), drive::stand(&facts.roads, car)) else {
                continue;
            };
            let Some(a) = self.shop.any(name) else {
                continue;
            };
            out.extend(source(CAR_SOURCE | u64::from(car.seed), name, frame(a, stand.position, stand.forward), car.speed));
        }
        out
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

/// The instances of vehicle `a` standing at `ground` facing `forward`,
/// its paint records named by `records` (`paint::Paints::tint_of`).
fn push_vehicle(out: &mut Vec<Instance>, a: &Assembled, (ground, forward): ([f32; 3], [f32; 3]), records: [u8; 4]) {
    push_posed(out, a, frame(a, ground, forward), records);
}

/// A body's pose as a frame: its turn's matrix and its place.
fn posed(pose: Pose) -> Matrix {
    let [x, y, z, w] = pose.rotation;
    let p = pose.position;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w), p[0]],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w), p[1]],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y), p[2]],
    ]
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The instances of vehicle `a` in the frame `whole`, its paint records'
/// first word in their tint bytes (`records`).
fn push_posed(out: &mut Vec<Instance>, a: &Assembled, whole: Matrix, records: [u8; 4]) {
    for (matrix, subs) in &a.pieces {
        let m = assembly::mul(&whole, matrix);
        for sub in subs {
            out.push(Instance { category: vg_content::category::Category::Dynamic as u8, tint_colour: records, ..Instance::plain(sub.key, m, sub.low, sub.high) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assembled() -> Assembled {
        Assembled { pieces: Vec::new(), low: [-1.0, -2.0, -0.5], high: [1.0, 2.0, 1.0], wheels: Vec::new(), wheel_radius: 0.3, pipes: Arc::default(), switches: models::Switches::default() }
    }

    #[test]
    fn traffic_where_no_road_starts_a_car_is_settled_without_cars() {
        let parked = facts::Parked { point: 0, position: [0.0; 3], heading: 0.0, name: "made_up".into() };
        let mut traffic = Traffic { moving_on: true, parked: vec![parked], ..Traffic::default() };
        // A kind wanted, not failed, no car: waiting for one to start.
        assert!(!traffic.cars_settled());
        traffic.roadless = true;
        assert!(traffic.cars_settled());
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

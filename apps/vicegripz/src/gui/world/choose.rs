//! Choosing what is drawn from where the eye is: the region about it
//! with its levels of detail, each placement's category and hours, the
//! scenario points about it as markers (a [`Snapshot`] of what that
//! needs, planned on any thread), then on the window's thread what is
//! loaded and what dropped.
//!
//! While the eye moves the plan is made on a thread of its own and the
//! old set is drawn until the new one is there (choosing over millions
//! of placements takes most of a second), so a flight does not stop
//! every few tens of metres; a jump, a teleport or a region asked for
//! is chosen at once.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};

use eframe::egui;
use vg_content::category;
use vg_content::marks::Point;
use vg_content::patch::Edit;
use vg_content::scene::{self, Region, Rule};
use vg_content::world::{FINEST, Placement};

use super::{
    CpuModel, Data, FOLLOW_SLACK, FOLLOW_STEP, Instance, Loading, loaders, MARKER, MARKER_SIZE, MODEL_BYTES, Mode, POINT_BASE, POINT_RANGE, Shown, texture_budget,
    WorldView, ground, key, named,
};

/// How far ahead the eye's way is planned, in seconds; for the ground,
/// which a flight misses most, farther.
const LEAD: f32 = 1.5;
const GROUND_LEAD: f32 = 3.5;
/// The underlay of coarse ground reaches this many radii about the eye,
/// at most this many stand-ins.
const UNDERLAY_REACH: f32 = 2.0;
const UNDERLAY_MOST: usize = 64;
/// Below this speed (metres a second) nothing is planned ahead.
const MOVING: f32 = 2.0;
/// How much of each frame's speed the smoothed speed takes.
const SMOOTHING: f32 = 0.2;

/// What choosing needs of the view, taken at one moment.
pub(super) struct Snapshot {
    data: Arc<Data>,
    eye: [f32; 3],
    target: [f32; 3],
    by_distance: bool,
    radius: f32,
    centre: [f32; 2],
    shown: bool,
    before: HashSet<u32>,
    edits: HashMap<u32, Edit>,
    terrain: HashSet<u64>,
    gathered: Option<Arc<named::Gathered>>,
    /// Where the eye will be in a moment and a while later (for the
    /// ground), if it is moving.
    ahead: Option<([f32; 3], [f32; 3])>,
}

/// What is to be drawn: the region and its instances (each with its
/// placement's number), sorted by model.
pub(super) struct Plan {
    eye: [f32; 3],
    /// The circle chosen from, seen from above: its middle and radius.
    circle: ([f32; 2], f32),
    region: Region,
    instances: Vec<Instance>,
    numbers: Vec<u32>,
    /// The props of instance lists (`props.rs`).
    props: Vec<Instance>,
    /// The ground's underlay (`scene::add_underlay`), sorted by model:
    /// drawn only while the plan's models load (`Shown::drawn`).
    underlay: Vec<Instance>,
    /// The rooms of the indoor placements (`room_light.rs`).
    rooms: (Vec<crate::gui::gpu::RoomLight>, super::room_light::RoomNumbers),
}

/// A plan being made on a thread of its own.
pub(super) struct Planning {
    result: Receiver<Plan>,
}

impl Snapshot {
    fn effective(&self, placement: u32) -> Placement {
        let base = self.data.world.index.placements[placement as usize];
        self.edits.get(&placement).map_or(base, |e| e.applied(&base))
    }

    /// The region and its instances, the scenario points as markers.
    pub(super) fn plan(self) -> Plan {
        let world = &self.data.world;
        let (mut region, circle) = if self.by_distance {
            let mut region = scene::region(world, self.eye, self.radius * 4.0, Rule::Kept(&self.before, FOLLOW_SLACK));
            scene::add_underlay(world, &mut region, self.eye, self.radius * UNDERLAY_REACH, UNDERLAY_MOST);
            scene::add_grass(world, &mut region, self.eye);
            if let Some((ahead, far_ahead)) = self.ahead {
                region.prefetch = scene::ahead(world, &region, ahead, self.radius * 4.0);
                // The ground farther ahead than the rest.
                let have: HashSet<u64> = region.prefetch.iter().map(key).collect();
                let ground = scene::ahead(world, &region, far_ahead, self.radius * 4.0).into_iter().filter(|m| scene::looks_like_ground(m) && !have.contains(&key(m)));
                region.prefetch.extend(ground);
            }
            (region, ([self.eye[0], self.eye[1]], self.radius * 4.0))
        } else if self.shown {
            let mut region = scene::region(world, [self.target[0], self.target[1], 0.0], self.radius, Rule::Levels(&FINEST));
            scene::add_grass(world, &mut region, [self.target[0], self.target[1], 0.0]);
            (region, ([self.target[0], self.target[1]], self.radius))
        } else {
            let height = ground(world, self.centre, self.radius.min(500.0));
            let mut region = scene::region(world, [self.centre[0], self.centre[1], height], self.radius, Rule::Levels(&FINEST));
            scene::add_grass(world, &mut region, [self.centre[0], self.centre[1], height]);
            (region, (self.centre, self.radius))
        };
        let uses = self.gathered.as_ref().map(|g| &g.uses);
        let underlay: HashSet<u32> = region.underlay.iter().copied().collect();
        let mut placed: Vec<(Instance, u32)> = region
            .instances
            .iter()
            .map(|&(slot, placement)| {
                let entry = &region.models[slot as usize];
                let model = key(entry);
                let p = self.effective(placement);
                let what = category::of(world, &p, self.terrain.contains(&model), uses);
                let mut matrix = p.matrix();
                if underlay.contains(&placement) {
                    matrix[2][3] -= scene::UNDERLAY_DROP;
                }
                let instance = Instance {
                    category: what as u8,
                    hours: category::hours(world, &p),
                    tint: p.tint,
                    indoors: p.indoors(),
                    ..Instance::plain(model, matrix, entry.low, entry.high)
                };
                (instance, placement)
            })
            .collect();
        let rooms = super::room_light::assign(world, &mut placed, |n| self.effective(n));
        // Scenario points about the eye (or the middle), as markers.
        let (from, range) = if self.by_distance {
            (self.eye, (self.radius * 4.0).min(POINT_RANGE))
        } else {
            ([self.target[0], self.target[1], self.eye[2]], self.radius)
        };
        let gathered = self.gathered.as_deref();
        let marker = |p: &Point| {
            let s = MARKER_SIZE;
            let matrix = [[s, 0.0, 0.0, p.position[0]], [0.0, s, 0.0, p.position[1]], [0.0, 0.0, s, p.position[2]]];
            Instance {
                category: named::slot(gathered, p),
                hours: p.hours,
                kind: p.scenario,
                ..Instance::plain(MARKER, matrix, [-0.25, -0.25, 0.0], [0.25, 0.25, 1.0])
            }
        };
        let near = |p: &&Point| (p.position[0] - from[0]).powi(2) + (p.position[1] - from[1]).powi(2) <= range * range;
        // The objects the points stand with, as their points: shown,
        // hidden and picked with them, and drawn in place of their markers.
        if let Some(gathered) = gathered {
            scene::add_point_props(world, &gathered.names, &mut region, [from[0], from[1]], range);
        }
        let with_object: HashSet<u32> = region.point_props.iter().map(|prop| prop.point).collect();
        let points = world.index.points.iter().enumerate().filter(|(n, _)| !with_object.contains(&(*n as u32)));
        placed.extend(points.filter(|(_, p)| near(p)).map(|(n, p)| (marker(p), POINT_BASE | n as u32)));
        placed.extend(region.point_props.iter().map(|prop| {
            let entry = &region.models[prop.slot as usize];
            let p = &world.index.points[prop.point as usize];
            let instance = Instance { category: named::slot(gathered, p), hours: p.hours, ..Instance::plain(key(entry), prop.matrix, entry.low, entry.high) };
            (instance, POINT_BASE | prop.point)
        }));
        placed.sort_by_key(|(i, _)| i.model);
        // The underlay fills the ground while finer models load; once they
        // are there it is not drawn (a city block's stand-in, a little
        // lower, would show through what stands on its roofs).
        let (underlay, placed): (Vec<_>, Vec<_>) = placed.into_iter().partition(|(_, n)| underlay.contains(n));
        let underlay = underlay.into_iter().map(|(i, _)| i).collect();
        let (instances, numbers) = placed.into_iter().unzip();
        let props = super::props::instances(&region);
        Plan { eye: self.eye, circle, region, instances, numbers, props, underlay, rooms }
    }
}

impl WorldView {
    /// What choosing needs now.
    fn snapshot(&self) -> Option<Snapshot> {
        let eye = self.view.camera().eye;
        Some(Snapshot {
            data: self.data.clone()?,
            eye,
            target: match self.view.mode {
                Mode::Orbit => self.view.target,
                Mode::Fly => eye,
            },
            by_distance: self.by_distance,
            radius: self.radius,
            centre: self.centre,
            shown: self.shown.is_some(),
            before: self.shown.iter().flat_map(|s| s.placements.iter().copied()).collect(),
            edits: self.edits.clone(),
            terrain: self.terrain.clone(),
            gathered: self.gathered.clone(),
            ahead: self.ahead(),
        })
    }

    /// Where the eye will be [`LEAD`] and [`GROUND_LEAD`] seconds from now
    /// at its speed, if it moves faster than [`MOVING`].
    fn ahead(&self) -> Option<([f32; 3], [f32; 3])> {
        // `VG_NO_AHEAD`: no streaming ahead (to measure against).
        if std::env::var_os("VG_NO_AHEAD").is_some() {
            return None;
        }
        let speed = self.velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
        let eye = self.view.camera().eye;
        let at = |lead: f32| std::array::from_fn(|a| eye[a] + self.velocity[a] * lead);
        (speed > MOVING).then(|| (at(LEAD), at(GROUND_LEAD)))
    }

    /// Follows how fast the eye moves (smoothed over a few frames).
    fn track_motion(&mut self) {
        let eye = self.view.camera().eye;
        let now = std::time::Instant::now();
        if let Some((before, then)) = self.motion {
            let dt = now.duration_since(then).as_secs_f32();
            if dt > 1e-3 {
                for a in 0..3 {
                    let v = (eye[a] - before[a]) / dt;
                    self.velocity[a] = self.velocity[a] * (1.0 - SMOOTHING) + v * SMOOTHING;
                }
            }
        }
        self.motion = Some((eye, now));
    }

    /// Chooses what is drawn from where the eye is, at once, and loads
    /// what of it is not on the GPU. Chosen again as the eye moves, a
    /// placement drawn before stays drawn a little past its range, and
    /// of the models no longer drawn the farthest are dropped while the
    /// GPU holds more than half of what it may.
    pub(super) fn choose(&mut self, ctx: &egui::Context) {
        let started = std::time::Instant::now();
        self.planning = None;
        if let Some(snapshot) = self.snapshot() {
            let plan = snapshot.plan();
            self.apply(ctx, plan);
        }
        crate::gui::frames::note(crate::gui::frames::Part::Choose, started);
    }

    /// Chooses again, on a thread of its own, once the eye has moved a
    /// tenth of the radius; takes the plan when it is made.
    pub(super) fn follow_eye(&mut self, ctx: &egui::Context) {
        self.track_motion();
        if let Some(plan) = self.planning.as_ref().and_then(|p| p.result.try_recv().ok()) {
            self.planning = None;
            let started = std::time::Instant::now();
            self.apply(ctx, plan);
            crate::gui::frames::note(crate::gui::frames::Part::Choose, started);
        }
        let Some(shown) = &self.shown else {
            return;
        };
        if !self.follow || !self.by_distance || self.planning.is_some() {
            return;
        }
        let eye = self.view.camera().eye;
        let moved: f32 = (0..3).map(|i| (eye[i] - shown.chosen_at[i]).powi(2)).sum::<f32>().sqrt();
        if moved <= (self.radius * FOLLOW_STEP).max(10.0) {
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        let (send, result) = sync_channel(1);
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(snapshot.plan());
            wake.request_repaint();
        });
        self.planning = Some(Planning { result });
    }

    /// Draws what a plan says: the picked stay picked, models no longer
    /// drawn are dropped as the GPU fills, the new ones are loaded.
    fn apply(&mut self, ctx: &egui::Context, plan: Plan) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if self.view.streamer.is_none() {
            self.view.streamer = Some(crate::gui::view_textures::streamer(Arc::clone(&data), ctx));
        }
        let Plan { eye, circle, region, instances, numbers, mut props, underlay, rooms } = plan;
        for (&model, &tree) in &self.imposter_boxes {
            super::props::give_box(&mut props, model, tree);
        }
        self.view.rooms = std::sync::Arc::new(rooms.0);
        self.view.room_numbers = std::sync::Arc::new(rooms.1);
        if instances.iter().any(|i| i.model == MARKER)
            && let Ok(mut gpu) = self.view.gpu.lock()
            && !gpu.has_or_waits(MARKER)
        {
            gpu.add_model(MARKER, CpuModel::marker());
        }
        // The picked placements stay picked where they are still drawn.
        let picked: Vec<u32> = self.shown.as_ref().map(|s| s.selected.iter().map(|&n| s.placements[n]).collect()).unwrap_or_default();
        let place: HashMap<u32, usize> = numbers.iter().enumerate().map(|(n, &p)| (p, n)).collect();
        let mut selected: Vec<usize> = picked.iter().filter_map(|p| place.get(p).copied()).collect();
        if let Some(wanted) = self.then_pick.take() {
            selected = place.get(&wanted).copied().into_iter().collect();
        }
        // What is wanted soon is kept on the GPU as what is drawn is; the
        // traffic's vehicles and the people are kept (and dropped) by
        // their own budgets.
        let moving = self.traffic.model_keys().into_iter().chain(self.people.model_keys());
        let wanted: HashSet<u64> = instances.iter().chain(&props).chain(&underlay).map(|i| i.model).chain(region.prefetch.iter().map(key)).chain(moving).collect();
        let outgoing = self.outgoing(&numbers);
        let (present, asked, texture_bytes, dropped) = self.make_room(&wanted, eye);
        let new = wanted.iter().filter(|k| !present.contains(k) && **k != MARKER).count();
        let already = region.models.iter().filter(|m| present.contains(&key(m))).count();
        let point_count = numbers.iter().zip(&instances).filter(|&(&n, i)| n >= POINT_BASE && i.model == MARKER).count();
        let count = |n: usize| crate::gui::kit::thousands(n as u64);
        self.message = format!(
            "{} placements, {} scattered props, {} scenario points and {} objects at them of {} models ({} on the GPU already, {} to load, {} dropped); not drawn: {} whose model no image names, {} of other levels of detail",
            count(instances.len() - point_count - region.point_props.len()),
            count(props.len()),
            count(point_count),
            count(region.point_props.len()),
            count(region.models.len()),
            count(present.len()),
            count(new),
            count(dropped),
            count(region.unresolved),
            count(region.other_levels)
        );
        let threads = loaders();
        let loading = Arc::new(Loading {
            data,
            region,
            next: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            triangles: AtomicU64::new(0),
            model_bytes: AtomicU64::new(0),
            texture_bytes: AtomicU64::new(texture_bytes),
            textures_smaller: AtomicU64::new(0),
            textures_left: AtomicU64::new(0),
            budget: (self.budget * 1e6) as u64,
            asked: Mutex::new(asked),
            present,
            running: AtomicUsize::new(threads),
            flat: self.flat,
            started: std::time::Instant::now(),
            threads,
            eye: [eye[0], eye[1]],
            ground_sent: AtomicBool::new(false),
        });
        // A short queue: the threads wait while the GPU takes what came.
        let (send, incoming) = sync_channel(16);
        for _ in 0..threads {
            let (loading, send, ctx) = (Arc::clone(&loading), send.clone(), ctx.clone());
            std::thread::spawn(move || {
                crate::gui::background::lower_priority();
                loading.run(&send, &ctx);
            });
        }
        self.shown = Some(Shown {
            loading,
            incoming,
            instances,
            placements: numbers,
            selected,
            chosen_at: eye,
            circle,
            loaded: 0,
            already,
            failed: 0,
            outgoing,
            props,
            underlay,
            models_key: crate::gui::view3d::layer_key(),
        });
    }

    /// What the plan drawn now draws and a plan of the placements
    /// `numbers` does not, to draw on while the new plan loads (not the
    /// scenario points' markers), with what it still drew on itself.
    fn outgoing(&self, numbers: &[u32]) -> Vec<Instance> {
        let Some(old) = &self.shown else {
            return Vec::new();
        };
        let kept: HashSet<u32> = numbers.iter().copied().collect();
        let mut out: Vec<Instance> = old.instances.iter().zip(&old.placements).filter(|&(i, p)| *p < POINT_BASE && i.model != MARKER && !kept.contains(p)).map(|(i, _)| *i).collect();
        // What the plan before that left, if its models are not all there
        // yet either (plans may come faster than models load).
        if old.loading.running.load(std::sync::atomic::Ordering::Acquire) > 0 {
            out.extend_from_slice(&old.outgoing);
        }
        out
    }

    /// Drops the models on the GPU no longer wanted, the farthest from
    /// the eye first, while it holds more than half of the model or the
    /// texture bytes it may: the
    /// models present, the textures asked for, their bytes, how many
    /// were dropped.
    fn make_room(&self, wanted: &HashSet<u64>, eye: [f32; 3]) -> (HashSet<u64>, HashSet<u64>, u64, usize) {
        let Ok(mut gpu) = self.view.gpu.lock() else {
            return (HashSet::new(), HashSet::new(), 0, 0);
        };
        // How near the eye each model on the GPU but no longer drawn was
        // placed.
        let mut near: HashMap<u64, f32> = HashMap::new();
        if let Some(old) = &self.shown {
            for i in &old.instances {
                let far: f32 = (0..3).map(|a| (i.matrix[a][3] - eye[a]).powi(2)).sum::<f32>().sqrt();
                let d = near.entry(i.model).or_insert(f32::MAX);
                *d = d.min(far);
            }
        }
        let mut unwanted: Vec<(f32, u64, usize)> = gpu
            .models()
            .filter(|(k, _)| !wanted.contains(k))
            .map(|(k, bytes)| (near.get(&k).copied().unwrap_or(f32::MAX), k, bytes))
            .collect();
        unwanted.sort_by(|a, b| b.0.total_cmp(&a.0));
        // While models take more than half their bytes, or textures more
        // than half theirs (a dropped model's textures go with the last
        // model that uses them, so how much is freed is not known here:
        // dropping goes on while the models dropped hold as many bytes as
        // textures are over).
        let mut held = gpu.model_bytes;
        let texture_over = (gpu.texture_bytes as u64).saturating_sub(texture_budget() / 2) as usize;
        let mut freed = 0;
        let mut dropped = Vec::new();
        for (_, k, bytes) in unwanted {
            if held <= MODEL_BYTES as usize / 2 && freed >= texture_over {
                break;
            }
            held -= bytes;
            freed += bytes;
            dropped.push(k);
        }
        let count = dropped.len();
        gpu.evict(dropped);
        let present = gpu.models().map(|m| m.0).filter(|k| wanted.contains(k)).collect();
        (present, gpu.texture_ids().collect(), gpu.texture_bytes as u64, count)
    }
}

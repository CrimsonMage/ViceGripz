//! The World view's physics: the simulation stepped at a fixed rate
//! beside the frames (`crate::physics`), frozen and unfrozen from the
//! toolbar, the title's collision streamed about the eye
//! (`vg_content::collision`), and the camera's Walk mode and Fly with
//! collision, which ride Fly's own motion through a walking capsule.
//!
//! Collision needs the owner's reader of the archives' native tables
//! (`VG_RPF9_WORKSPACE`); without it the simulation runs on nothing.

mod broken;
mod dynamic;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use eframe::egui;
use vg_content::collision::{self, Entry, Index};

use super::super::kit;
use super::WorldView;
use crate::physics::collision::{Colliders, Transform, colliders};
use crate::physics::{ColliderId, Material, Owner, Physics, Walker, fall_speed};

/// Collision is kept about the eye within this distance across...
const KEEP: f32 = 160.0;
/// ...and dropped past this one.
const DROP: f32 = 260.0;
/// Asked again once the eye has moved this far.
const REPLAN: f32 = 24.0;
/// Members whose colliders are put into the world in one frame.
const ADDED_PER_FRAME: usize = 6;
/// A move of the eye in one frame longer than this is a jump (a
/// teleport, a click on the map): the walker is set down there afresh.
const JUMP: f32 = 25.0;

/// A collision member placed: the index's entry, and the interior
/// instance placing it (`u32::MAX` for the world's own).
type Key = (usize, u32);

/// A member to read and where it stands.
struct Request {
    key: Key,
    entry: Entry,
    placed: Transform,
}

/// A member read, as colliders.
struct Loaded {
    key: Key,
    colliders: Option<Colliders>,
    seconds: f32,
}

/// What the opening thread reads: the collision index, the surfaces'
/// materials and the standard ped's capsule.
struct Opened {
    index: Index,
    materials: Vec<vg_content::physdata::Material>,
    ped: Option<vg_content::physdata::PedCapsule>,
}

/// The collision index being opened, opened, or not to be had.
enum IndexState {
    Idle,
    Opening(Receiver<Result<Option<Opened>, String>>),
    Ready(Arc<Index>),
    Unavailable(String),
}

/// What collision is loaded and on the way.
struct Streaming {
    requests: Sender<Request>,
    loaded: Receiver<Loaded>,
    pending: HashSet<Key>,
    placed: HashMap<Key, Vec<ColliderId>>,
    /// Where the members were last chosen about.
    chosen_at: Option<[f32; 2]>,
}

/// Totals for the status line and the log.
#[derive(Default, Clone, Copy)]
struct Totals {
    members: usize,
    colliders: usize,
    triangles: usize,
    primitives: usize,
    read_seconds: f32,
    add_seconds: f32,
}

/// The walking camera: where its feet are and how fast it falls.
struct Walking {
    feet: [f32; 3],
    fall: f32,
}

/// The World view's physics.
pub(super) struct WorldPhysics {
    pub(super) physics: Physics,
    index: IndexState,
    streaming: Option<Streaming>,
    totals: Totals,
    /// The walker, of the title's standard ped capsule; `None` until it
    /// is read (or where it cannot be).
    walker: Option<Walker>,
    /// The surface every collider is given: the title's `DEFAULT`
    /// material (which material a bound's polygons name is not traced).
    material: Material,
    walking: Option<Walking>,
    /// Fly stops at walls (the walker's capsule swept without gravity).
    fly_collides: bool,
    /// The eye at the end of the last frame: Fly's move since is what
    /// Walk and the colliding Fly carry out.
    last_eye: Option<[f32; 3]>,
    last_frame: Option<Instant>,
    /// A steady walk of the self-test: metres a second, seconds left.
    stroll: Option<(f32, f32)>,
    logged: bool,
    /// The movable props about the eye, once the collision under them is
    /// in (`physics/dynamic.rs`).
    dynamic: Option<dynamic::Dynamic>,
    /// Where the props were last chosen about.
    props_chosen_at: Option<[f32; 2]>,
    /// A click in the view shoves (by this change of speed, m/s) or breaks
    /// the prop under it.
    shove_by_click: bool,
    break_by_click: bool,
    shove_speed: f32,
    /// The longest a frame's stepping took, seconds (for `where`).
    step_seconds: f32,
    /// The whole of the physics' share of each frame (streaming, walking,
    /// props, stepping), seconds: its sum, the largest, the frames.
    frame_seconds: (f64, f32, u64),
}

impl Default for WorldPhysics {
    fn default() -> Self {
        WorldPhysics {
            physics: Physics::new(),
            index: IndexState::Idle,
            streaming: None,
            totals: Totals::default(),
            walker: None,
            material: Material::default(),
            walking: None,
            fly_collides: false,
            last_eye: None,
            last_frame: None,
            stroll: None,
            logged: false,
            dynamic: None,
            props_chosen_at: None,
            shove_by_click: false,
            break_by_click: false,
            shove_speed: 3.0,
            step_seconds: 0.0,
            frame_seconds: (0.0, 0.0, 0),
        }
    }
}

/// Opens the collision index of `archives`, and reads the materials and
/// the ped capsule of the dump in `dump`, on a thread of its own.
fn open_index(cache: PathBuf, dump: PathBuf, archives: Vec<PathBuf>) -> IndexState {
    let Some(workspace) = vg_content::sealed::workspace() else {
        return IndexState::Unavailable("no collision: VG_RPF9_WORKSPACE is not set".into());
    };
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let opened = vg_content::rpf9::Reader::open(&workspace).map_err(|e| e.to_string()).and_then(|reader| {
            let index = collision::open(&cache, &reader, &archives, &|_, _, _| true).map_err(|e| e.to_string())?;
            let materials = vg_content::physdata::materials(&reader, &dump);
            let ped = vg_content::physdata::standard_ped(&reader, &dump);
            Ok(index.map(|index| Opened { index, materials, ped }))
        });
        let _ = send.send(opened);
    });
    IndexState::Opening(receive)
}

/// The thread that reads members and makes their colliders.
fn start_streaming(index: &Index, material: Material) -> Option<Streaming> {
    let workspace = vg_content::sealed::workspace()?;
    let reader = vg_content::rpf9::Reader::open(&workspace).ok()?;
    let mut loader = collision::Loader::new(reader, index);
    let (requests, incoming) = channel::<Request>();
    let (send, loaded) = channel();
    std::thread::spawn(move || {
        for request in incoming {
            let start = Instant::now();
            let made = loader.load(&request.entry).map(|bound| colliders(&bound, &request.placed, material));
            if send.send(Loaded { key: request.key, colliders: made, seconds: start.elapsed().as_secs_f32() }).is_err() {
                break;
            }
        }
    });
    Some(Streaming { requests, loaded, pending: HashSet::new(), placed: HashMap::new(), chosen_at: None })
}

/// An interior instance's placing: its turn as stored (not inverted, as
/// the interiors' boxes say) and its place.
fn instance_transform(instance: &vg_content::world::Placement) -> Transform {
    Transform { rotation: instance.rotation, position: instance.position }
}

impl WorldView {
    /// Once a frame: opens and streams the collision about the eye, steps
    /// the simulation by the frame's time (nothing while frozen), and
    /// carries out a walking or colliding flight.
    pub(super) fn physics_frame(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let dt = self.physics.last_frame.map_or(0.0, |t| (now - t).as_secs_f32()).min(0.25);
        self.physics.last_frame = Some(now);
        self.poll_collision_index();
        self.stream_collision();
        self.physics_stroll(dt);
        self.carry_out_motion(dt);
        self.stream_props();
        self.click_props(ctx);
        let start = Instant::now();
        // traffic hook: the traffic drives on in the fixed steps.
        let (physics, traffic) = (&mut self.physics.physics, &mut self.traffic);
        let stepped = physics.advance(dt, &mut |phys, dt| traffic.step(phys, dt));
        self.physics.step_seconds = self.physics.step_seconds.max(start.elapsed().as_secs_f32());
        self.draw_props();
        let spent = now.elapsed().as_secs_f32();
        let (sum, most, frames) = &mut self.physics.frame_seconds;
        (*sum, *most, *frames) = (*sum + f64::from(spent), most.max(spent), *frames + 1);
        if stepped > 0 || self.physics.walking.is_some() || self.physics.streaming.as_ref().is_some_and(|s| !s.pending.is_empty()) {
            ctx.request_repaint();
        }
    }

    fn poll_collision_index(&mut self) {
        match &self.physics.index {
            IndexState::Idle => {
                let Some(data) = &self.data else {
                    return;
                };
                let archives = data.archives.iter().map(|a| a.path.clone()).collect();
                self.physics.index = open_index(self.cache.clone(), self.root.clone(), archives);
            }
            IndexState::Opening(receive) => {
                let Ok(opened) = receive.try_recv() else {
                    return;
                };
                self.physics.index = match opened {
                    Ok(Some(opened)) => self.physics_opened(opened),
                    Ok(None) => IndexState::Unavailable("the collision pass was stopped".into()),
                    Err(e) => IndexState::Unavailable(format!("no collision: {e}")),
                };
            }
            IndexState::Ready(_) | IndexState::Unavailable(_) => {}
        }
    }

    /// Takes in what the opening thread read: the walker of the standard
    /// ped, the `DEFAULT` material for the colliders, the index streamed.
    fn physics_opened(&mut self, opened: Opened) -> IndexState {
        let default = opened.materials.iter().find(|m| m.name == "DEFAULT");
        if let Some(m) = default {
            self.physics.material = Material { friction: m.friction, restitution: m.elasticity, density: m.density };
        }
        self.physics.walker = opened.ped.as_ref().map(Walker::from_ped);
        eprintln!(
            "physics: collision index of {} members; {} materials (DEFAULT {:?}); standard ped capsule {:?}",
            opened.index.entries.len(),
            opened.materials.len(),
            default.map(|m| (m.friction, m.elasticity, m.density)),
            opened.ped
        );
        let index = Arc::new(opened.index);
        self.physics.streaming = start_streaming(&index, self.physics.material);
        IndexState::Ready(index)
    }

    /// The members about the eye: the world's by their boxes, the
    /// interiors' by the instances near (named through the names
    /// gathered).
    fn wanted_collision(&self, index: &Index, eye: [f32; 3], radius: f32) -> Vec<(Key, Transform)> {
        let mut wanted: Vec<(Key, Transform)> = index.within([eye[0], eye[1]], radius).into_iter().map(|i| ((i, u32::MAX), Transform::IDENTITY)).collect();
        let (Some(data), Some(gathered)) = (&self.data, &self.gathered) else {
            return wanted;
        };
        for (number, instance) in data.world.index.instances.iter().enumerate() {
            let away = (instance.position[0] - eye[0]).hypot(instance.position[1] - eye[1]);
            if away > radius + 100.0 {
                continue;
            }
            let Some(name) = gathered.names.dictionary.lower(instance.model) else {
                continue;
            };
            if let Some(entry) = index.named(vg_content::rpf9::name_hash64(name)) {
                wanted.push(((entry, number as u32), instance_transform(instance)));
            }
        }
        wanted
    }

    fn stream_collision(&mut self) {
        let IndexState::Ready(index) = &self.physics.index else {
            return;
        };
        let index = Arc::clone(index);
        let eye = self.view.camera().eye;
        let moved = self.physics.streaming.as_ref().and_then(|s| s.chosen_at).is_none_or(|at| (at[0] - eye[0]).hypot(at[1] - eye[1]) > REPLAN);
        if moved {
            let keep: HashSet<Key> = self.wanted_collision(&index, eye, DROP).into_iter().map(|(k, _)| k).collect();
            let wanted = self.wanted_collision(&index, eye, KEEP);
            let Some(streaming) = &mut self.physics.streaming else {
                return;
            };
            streaming.chosen_at = Some([eye[0], eye[1]]);
            for (key, placed) in wanted {
                if streaming.placed.contains_key(&key) || !streaming.pending.insert(key) {
                    continue;
                }
                let _ = streaming.requests.send(Request { key, entry: index.entries[key.0].clone(), placed });
            }
            let gone: Vec<Key> = streaming.placed.keys().filter(|k| !keep.contains(k)).copied().collect();
            for key in gone {
                for id in streaming.placed.remove(&key).unwrap_or_default() {
                    self.physics.physics.remove_collider(id);
                }
                self.physics.totals.members -= 1;
            }
        }
        self.add_loaded_collision();
    }

    /// Puts what the reading thread made into the world, a few members a
    /// frame.
    fn add_loaded_collision(&mut self) {
        let WorldPhysics { physics, streaming, totals, logged, .. } = &mut self.physics;
        let Some(streaming) = streaming else {
            return;
        };
        for loaded in streaming.loaded.try_iter().take(ADDED_PER_FRAME) {
            streaming.pending.remove(&loaded.key);
            let Some(made) = loaded.colliders else {
                continue;
            };
            let start = Instant::now();
            let ids: Vec<ColliderId> = made.colliders.iter().filter_map(|c| physics.add_static(c, Owner::Region)).collect();
            totals.add_seconds += start.elapsed().as_secs_f32();
            totals.read_seconds += loaded.seconds;
            totals.members += 1;
            totals.colliders += ids.len();
            totals.triangles += made.triangles;
            totals.primitives += made.primitives;
            streaming.placed.insert(loaded.key, ids);
            *logged = false;
        }
        if streaming.pending.is_empty() && !*logged {
            *logged = true;
            eprintln!(
                "physics: {} collision members about the eye, {} colliders ({} triangles, {} primitives); read and made in {:.2} s on the loader, put in the world in {:.3} s",
                totals.members, totals.colliders, totals.triangles, totals.primitives, totals.read_seconds, totals.add_seconds
            );
        }
    }

    /// Whether collision about the eye is in: nothing near on the way and
    /// something placed.
    fn collision_settled(&self) -> bool {
        self.physics.streaming.as_ref().is_some_and(|s| s.pending.is_empty() && !s.placed.is_empty())
    }

    /// Walk and the colliding Fly: the eye's move since the last frame
    /// (Fly's own) is carried out by the walker instead.
    fn carry_out_motion(&mut self, dt: f32) {
        let eye = self.view.eye;
        let last = self.physics.last_eye.replace(eye);
        let walking = self.physics.walking.is_some();
        let Some(walker) = self.physics.walker.filter(|_| walking || self.physics.fly_collides) else {
            return;
        };
        let Some(last) = last.filter(|l| (0..3).map(|k| (eye[k] - l[k]).powi(2)).sum::<f32>().sqrt() < JUMP) else {
            if walking {
                self.set_down_walker();
            }
            return;
        };
        let delta = [eye[0] - last[0], eye[1] - last[1], eye[2] - last[2]];
        let feet = [last[0], last[1], last[2] - walker.eye_height];
        let settled = self.collision_settled();
        let moved = match &mut self.physics.walking {
            Some(walking) => {
                // No fall until the ground about the eye is in.
                walking.fall = if settled { fall_speed(walking.fall, false, dt) } else { 0.0 };
                let desired = [delta[0], delta[1], walking.fall * dt];
                let moved = self.physics.physics.move_walker(&walker, walking.feet, desired, dt, true);
                walking.fall = if moved.grounded { 0.0 } else { walking.fall };
                walking.feet = moved.feet;
                moved.feet
            }
            None => self.physics.physics.move_walker(&walker, feet, delta, dt, false).feet,
        };
        self.view.eye = [moved[0], moved[1], moved[2] + walker.eye_height];
        self.physics.last_eye = Some(self.view.eye);
    }

    /// Puts the walker's feet on what is under the eye (or where the eye
    /// is less the eye's height, over nothing).
    fn set_down_walker(&mut self) {
        let eye = self.view.eye;
        let Some(walker) = self.physics.walker else {
            return;
        };
        let below = self.physics.physics.cast_ray(eye, [0.0, 0.0, -1.0], 200.0, walker.filter, None);
        let feet = below.map_or([eye[0], eye[1], eye[2] - walker.eye_height], |hit| hit.point);
        if let Some(walking) = &mut self.physics.walking {
            walking.feet = feet;
            walking.fall = 0.0;
        }
        self.view.eye = [feet[0], feet[1], feet[2] + walker.eye_height];
        self.physics.last_eye = Some(self.view.eye);
    }

    /// Starts or stops walking: the camera flies (at the flight's speed),
    /// its feet set down under the eye. Not before the ped capsule is read.
    fn set_walking(&mut self, on: bool) {
        if on && self.physics.walker.is_some() && self.physics.walking.is_none() {
            self.view.set_mode(super::Mode::Fly);
            self.physics.walking = Some(Walking { feet: self.view.eye, fall: 0.0 });
            self.set_down_walker();
        } else if !on {
            self.physics.walking = None;
        }
    }

    /// The self-test's steady walk: ahead, level, by the frame's time.
    fn physics_stroll(&mut self, dt: f32) {
        let Some((speed, left)) = self.physics.stroll else {
            return;
        };
        let forward = self.view.camera().axes()[2];
        let flat = forward[0].hypot(forward[1]).max(1e-3);
        for k in 0..2 {
            self.view.eye[k] += forward[k] / flat * speed * dt;
        }
        let left = left - dt;
        self.physics.stroll = (left > 0.0).then_some((speed, left));
    }

    /// The movable props about the eye: started once the collision about
    /// the eye is in, chosen again as the eye moves, made bodies as their
    /// physics is read.
    fn stream_props(&mut self) {
        if !self.collision_settled() {
            return;
        }
        let Some(data) = self.data.clone() else {
            return;
        };
        let material = self.physics.material;
        let dynamic = self.physics.dynamic.get_or_insert_with(|| dynamic::Dynamic::new(Arc::clone(&data), material));
        let eye = self.view.camera().eye;
        let moved = self.physics.props_chosen_at.is_none_or(|at| (at[0] - eye[0]).hypot(at[1] - eye[1]) > REPLAN * 0.25);
        if moved && let Some(shown) = &self.shown {
            self.physics.props_chosen_at = Some([eye[0], eye[1]]);
            dynamic.choose(&mut self.physics.physics, &data, &shown.placements, eye);
        }
        dynamic.add_made(&mut self.physics.physics, &data, material);
    }

    /// The props' instances drawn where the simulation has them.
    fn draw_props(&mut self) {
        let (Some(dynamic), Some(shown)) = (&mut self.physics.dynamic, &mut self.shown) else {
            return;
        };
        let gpu = &self.view.gpu;
        let on_gpu = |key: u64| gpu.lock().is_ok_and(|g| g.has_or_waits(key));
        let (posed, evict) = dynamic.draw_moved(&self.physics.physics, &shown.placements, &mut shown.instances, &on_gpu);
        if dynamic.take_models_changed() {
            shown.models_key = crate::gui::view3d::layer_key();
        }
        if posed.is_empty() && evict.is_empty() {
            return;
        }
        if let Ok(mut gpu) = self.view.gpu.lock() {
            gpu.evict(evict);
            for (key, model) in posed {
                gpu.add_model(key, model);
            }
        }
    }

    /// A click in the view with Shove or Break on: the prop under the
    /// pointer is pushed or parted.
    fn click_props(&mut self, ctx: &egui::Context) {
        if !self.physics.shove_by_click && !self.physics.break_by_click {
            return;
        }
        let (Some(rect), Some(at)) = (self.last_rect, ctx.input(|i| i.pointer.primary_clicked().then(|| i.pointer.interact_pos()).flatten())) else {
            return;
        };
        if rect.contains(at) {
            let (origin, direction) = self.view.ray(rect, at);
            self.act_on_prop(origin, direction);
        }
    }

    /// Shoves or breaks (as switched) the prop along a ray.
    fn act_on_prop(&mut self, origin: [f32; 3], direction: [f32; 3]) -> bool {
        let WorldPhysics { physics, dynamic, shove_by_click, break_by_click, shove_speed, .. } = &mut self.physics;
        let Some(dynamic) = dynamic else {
            return false;
        };
        let broke = *break_by_click && dynamic.break_apart(physics, origin, direction);
        let shoved = *shove_by_click && dynamic.shove(physics, origin, direction, *shove_speed);
        broke || shoved
    }

    /// Turns the view to the prop nearest the eye (the self-test's
    /// `lookprop`).
    fn look_at_prop(&mut self) {
        let eye = self.view.eye;
        let Some(at) = self.physics.dynamic.as_ref().and_then(|d| d.nearest(&self.physics.physics, eye)) else {
            eprintln!("physics: lookprop found no prop");
            return;
        };
        let d = [at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]];
        // Turned about the up axis from north (+y) toward east (+x), tilted down.
        self.view.turn = d[0].atan2(d[1]);
        self.view.tilt = (-d[2]).atan2(d[0].hypot(d[1])).clamp(-1.55, 1.55);
        eprintln!("physics: lookprop at {at:?}, {:.1} m away", (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
    }

    /// The ray from the eye through the middle of the view.
    fn middle_ray(&self) -> ([f32; 3], [f32; 3]) {
        let camera = self.view.camera();
        (camera.eye, camera.axes()[2])
    }

    /// The toolbar's physics switches: freeze, walk, fly into walls.
    pub(super) fn physics_toolbar(&mut self, ui: &mut egui::Ui) {
        let mut frozen = self.physics.physics.frozen();
        if kit::toggle(ui, &mut frozen, "\u{2744}", "Freeze", "Freeze the world: nothing is simulated, everything holds its pose") {
            self.physics.physics.set_frozen(frozen);
        }
        let mut walking = self.physics.walking.is_some();
        let can_walk = self.physics.walker.is_some();
        if kit::toggle_enabled(ui, can_walk, &mut walking, "\u{1f6b6}", "Walk", "Walk on the title's collision as its standard ped's capsule: W A S D, gravity, steps and stairs") {
            self.set_walking(walking);
        }
        kit::toggle_enabled(ui, can_walk, &mut self.physics.fly_collides, "\u{25a6}", "Solid", "Flying stops at walls and floors");
        kit::toggle(ui, &mut self.physics.shove_by_click, "\u{270b}", "Shove", "A click pushes the movable prop under the pointer");
        kit::toggle(ui, &mut self.physics.break_by_click, "\u{1f4a5}", "Break", "A click parts the movable prop under the pointer into its groups of pieces");
        if let IndexState::Unavailable(why) = &self.physics.index {
            ui.weak(why.as_str());
        }
    }

    /// The self-test's physics steps: `freeze`, `unfreeze`, `step:<n>`
    /// (fixed steps by hand), `walk`, `walk:off`, `solid:on|off`,
    /// `stroll:<m/s>:<seconds>` (a steady walk ahead), `lookprop` (turn to
    /// the nearest prop), `waitcollision`
    /// (until the collision about the eye is in), `where` (the eye, the
    /// walker and the simulation to the error stream). Whether the step
    /// is one of them.
    pub(super) fn physics_smoke_step(&mut self, step: &str) -> bool {
        let parts: Vec<&str> = step.split(':').collect();
        let number = |n: usize| parts.get(n).and_then(|v| v.parse::<f32>().ok());
        match parts[..] {
            ["freeze"] => self.physics.physics.set_frozen(true),
            ["unfreeze"] => self.physics.physics.set_frozen(false),
            ["step", _] => {
                let (physics, traffic) = (&mut self.physics.physics, &mut self.traffic);
                physics.step_fixed(number(1).unwrap_or(1.0) as u32, &mut |phys, dt| traffic.step(phys, dt));
            }
            ["walk"] => self.set_walking(true),
            ["walk", "off"] => self.set_walking(false),
            ["solid", on] => self.physics.fly_collides = on == "on",
            ["stroll", _, _] => self.physics.stroll = number(1).zip(number(2)),
            ["waitcollision"] => {}
            ["where"] => self.physics_report(),
            ["shove", _] => {
                self.physics.shove_speed = number(1).unwrap_or(self.physics.shove_speed);
                let (origin, direction) = self.middle_ray();
                let shove = std::mem::replace(&mut self.physics.shove_by_click, true);
                let broke = std::mem::replace(&mut self.physics.break_by_click, false);
                let done = self.act_on_prop(origin, direction);
                (self.physics.shove_by_click, self.physics.break_by_click) = (shove, broke);
                eprintln!("physics: shove {}", if done { "pushed a prop" } else { "met no prop" });
            }
            ["break"] => {
                let (origin, direction) = self.middle_ray();
                let flags = (std::mem::replace(&mut self.physics.shove_by_click, false), std::mem::replace(&mut self.physics.break_by_click, true));
                let done = self.act_on_prop(origin, direction);
                (self.physics.shove_by_click, self.physics.break_by_click) = flags;
                eprintln!("physics: break {}", if done { "parted a prop" } else { "met no prop with groups" });
            }
            ["waitprops"] => {}
            ["lookprop"] => self.look_at_prop(),
            _ => return false,
        }
        true
    }

    /// Where the eye and the walker are and what the simulation holds,
    /// to the error stream (for the self-test's logs).
    fn physics_report(&self) {
        let (bodies, colliders) = self.physics.physics.counts();
        let walking = self.physics.walking.as_ref().map(|w| (w.feet, w.fall));
        let props = self.physics.dynamic.as_ref().map(dynamic::Dynamic::counts);
        eprintln!(
            "physics: eye {:?}, walking {walking:?}, frozen {}, {} steps, {bodies} bodies, {colliders} colliders, props (and parts) {props:?}, longest stepping in a frame {:.2} ms, physics a frame {:.3} ms on average and {:.2} ms at most over {} frames, quarantined {:?}",
            self.view.eye,
            self.physics.physics.frozen(),
            self.physics.physics.steps(),
            self.physics.step_seconds * 1000.0,
            self.physics.frame_seconds.0 * 1000.0 / self.physics.frame_seconds.2.max(1) as f64,
            self.physics.frame_seconds.1 * 1000.0,
            self.physics.frame_seconds.2,
            self.physics.physics.quarantined()
        );
    }

    /// The next self-test step waits: during a stroll, and at
    /// `waitcollision` while the collision about the eye is on the way.
    pub(super) fn physics_waiting(&self) -> bool {
        let unavailable = matches!(self.physics.index, IndexState::Unavailable(_));
        let collision = self.smoke.first().is_some_and(|s| s == "waitcollision") && !self.collision_settled() && !unavailable;
        let props = self.smoke.first().is_some_and(|s| s == "waitprops") && !unavailable && self.physics.dynamic.as_ref().is_none_or(dynamic::Dynamic::busy);
        self.physics.stroll.is_some() || collision || props
    }
}

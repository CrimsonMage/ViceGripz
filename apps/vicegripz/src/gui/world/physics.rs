//! The World view's physics: the simulation stepped at a fixed rate
//! beside the frames (`crate::physics`), frozen and unfrozen from the
//! toolbar, the title's collision streamed about the eye
//! (`vg_content::collision`), and the camera's Walk mode and Fly with
//! collision, which ride Fly's own motion through a walking capsule.
//!
//! Collision needs the owner's reader of the archives' native tables
//! (`VG_RPF9_WORKSPACE`); without it the simulation runs on nothing.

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
/// How fast a walker walks, metres a second.
const WALKING_SPEED: f32 = 4.0;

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

/// The collision index being opened, opened, or not to be had.
enum IndexState {
    Idle,
    Opening(Receiver<Result<Option<Index>, String>>),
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
    /// The flight speed to give back when walking stops.
    flight_speed: f32,
}

/// The World view's physics.
pub(super) struct WorldPhysics {
    pub(super) physics: Physics,
    index: IndexState,
    streaming: Option<Streaming>,
    totals: Totals,
    walker: Walker,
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
}

impl Default for WorldPhysics {
    fn default() -> Self {
        WorldPhysics {
            physics: Physics::new(),
            index: IndexState::Idle,
            streaming: None,
            totals: Totals::default(),
            walker: Walker::default(),
            walking: None,
            fly_collides: false,
            last_eye: None,
            last_frame: None,
            stroll: None,
            logged: false,
        }
    }
}

/// Opens the collision index of `archives` on a thread of its own.
fn open_index(cache: PathBuf, archives: Vec<PathBuf>) -> IndexState {
    let Some(workspace) = vg_content::sealed::workspace() else {
        return IndexState::Unavailable("no collision: VG_RPF9_WORKSPACE is not set".into());
    };
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let opened = vg_content::rpf9::Reader::open(&workspace)
            .map_err(|e| e.to_string())
            .and_then(|reader| collision::open(&cache, &reader, &archives, &|_, _, _| true).map_err(|e| e.to_string()));
        let _ = send.send(opened);
    });
    IndexState::Opening(receive)
}

/// The thread that reads members and makes their colliders.
fn start_streaming(index: &Index) -> Option<Streaming> {
    let workspace = vg_content::sealed::workspace()?;
    let reader = vg_content::rpf9::Reader::open(&workspace).ok()?;
    let mut loader = collision::Loader::new(reader, index);
    let (requests, incoming) = channel::<Request>();
    let (send, loaded) = channel();
    std::thread::spawn(move || {
        for request in incoming {
            let start = Instant::now();
            let made = loader.load(&request.entry).map(|bound| colliders(&bound, &request.placed, Material::default()));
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
        // traffic hook
        let stepped = self.physics.physics.advance(dt, &mut |_, _| {});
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
                self.physics.index = open_index(self.cache.clone(), archives);
            }
            IndexState::Opening(receive) => {
                let Ok(opened) = receive.try_recv() else {
                    return;
                };
                self.physics.index = match opened {
                    Ok(Some(index)) => {
                        eprintln!("physics: collision index of {} members", index.entries.len());
                        let index = Arc::new(index);
                        self.physics.streaming = start_streaming(&index);
                        IndexState::Ready(index)
                    }
                    Ok(None) => IndexState::Unavailable("the collision pass was stopped".into()),
                    Err(e) => IndexState::Unavailable(format!("no collision: {e}")),
                };
            }
            IndexState::Ready(_) | IndexState::Unavailable(_) => {}
        }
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
        if !walking && !self.physics.fly_collides {
            return;
        }
        let Some(last) = last.filter(|l| (0..3).map(|k| (eye[k] - l[k]).powi(2)).sum::<f32>().sqrt() < JUMP) else {
            if walking {
                self.set_down_walker();
            }
            return;
        };
        let walker = self.physics.walker;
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
        let walker = self.physics.walker;
        let below = self.physics.physics.cast_ray(eye, [0.0, 0.0, -1.0], 200.0, walker.filter, None);
        let feet = below.map_or([eye[0], eye[1], eye[2] - walker.eye_height], |hit| hit.point);
        if let Some(walking) = &mut self.physics.walking {
            walking.feet = feet;
            walking.fall = 0.0;
        }
        self.view.eye = [feet[0], feet[1], feet[2] + walker.eye_height];
        self.physics.last_eye = Some(self.view.eye);
    }

    /// Starts or stops walking: the camera flies, at a walking speed,
    /// its feet set down under the eye.
    fn set_walking(&mut self, on: bool) {
        match (on, self.physics.walking.take()) {
            (true, None) => {
                self.view.set_mode(super::Mode::Fly);
                self.physics.walking = Some(Walking { feet: self.view.eye, fall: 0.0, flight_speed: self.view.speed });
                self.view.speed = WALKING_SPEED;
                self.set_down_walker();
            }
            (true, Some(walking)) => self.physics.walking = Some(walking),
            (false, Some(walking)) => self.view.speed = walking.flight_speed,
            (false, None) => {}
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

    /// The toolbar's physics switches: freeze, walk, fly into walls.
    pub(super) fn physics_toolbar(&mut self, ui: &mut egui::Ui) {
        kit::divider(ui);
        let mut frozen = self.physics.physics.frozen();
        if kit::toggle(ui, &mut frozen, "\u{2744}", "Freeze", "Freeze the world: nothing is simulated, everything holds its pose") {
            self.physics.physics.set_frozen(frozen);
        }
        let mut walking = self.physics.walking.is_some();
        if kit::toggle(ui, &mut walking, "\u{1f6b6}", "Walk", "Walk on the title's collision: W A S D, gravity, steps and stairs") {
            self.set_walking(walking);
        }
        kit::toggle(ui, &mut self.physics.fly_collides, "\u{1f9f1}", "Solid", "Flying stops at walls and floors");
        if let IndexState::Unavailable(why) = &self.physics.index {
            ui.weak(why.as_str());
        }
    }

    /// The self-test's physics steps: `freeze`, `unfreeze`, `step:<n>`
    /// (fixed steps by hand), `walk`, `walk:off`, `solid:on|off`,
    /// `stroll:<m/s>:<seconds>` (a steady walk ahead), `waitcollision`
    /// (until the collision about the eye is in). Whether the step is one
    /// of them.
    pub(super) fn physics_smoke_step(&mut self, step: &str) -> bool {
        let parts: Vec<&str> = step.split(':').collect();
        let number = |n: usize| parts.get(n).and_then(|v| v.parse::<f32>().ok());
        match parts[..] {
            ["freeze"] => self.physics.physics.set_frozen(true),
            ["unfreeze"] => self.physics.physics.set_frozen(false),
            ["step", _] => self.physics.physics.step_fixed(number(1).unwrap_or(1.0) as u32, &mut |_, _| {}),
            ["walk"] => self.set_walking(true),
            ["walk", "off"] => self.set_walking(false),
            ["solid", on] => self.physics.fly_collides = on == "on",
            ["stroll", _, _] => self.physics.stroll = number(1).zip(number(2)),
            ["waitcollision"] => {}
            _ => return false,
        }
        true
    }

    /// The next self-test step waits: during a stroll, and at
    /// `waitcollision` while the collision about the eye is on the way.
    pub(super) fn physics_waiting(&self) -> bool {
        let unavailable = matches!(self.physics.index, IndexState::Unavailable(_));
        let collision = self.smoke.first().is_some_and(|s| s == "waitcollision") && !self.collision_settled() && !unavailable;
        self.physics.stroll.is_some() || collision
    }
}

//! The vehicles' models in the world: each vehicle is assembled as the
//! Models view assembles it (`models::assembled::build`: the body, its
//! parts, the suggested rims and tyres, the paint's shading), once per
//! vehicle name, on a thread of its own; the GPU gets the result in the
//! window's thread. The vehicles' parts are found by the names the
//! dictionary holds (`<vehicle>_...`, `rim_...`, `tyre_...`) joined to
//! the world's models by their hashes, as the Models view joins the
//! names the images state.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vg_content::assembly::{self, Entry, Matrix, Role, VehicleChoice};
use vg_content::model::Root;
use vg_content::names::Dictionary;
use vg_content::pose::Stance;

use super::super::Data;
use super::super::named::Gathered;
use crate::gui::gpu::Gpu;
use crate::gui::models::assembled::build::{self, Kind, Sub, TextureCache};

/// Bytes of decoded textures the vehicles' reads keep for each other.
const TEXTURE_CACHE: usize = 256 << 20;

/// A vehicle assembled: its pieces where they stand in its space, its
/// box, its wheels and their radius.
pub struct Assembled {
    pub pieces: Vec<(Matrix, Vec<Sub>)>,
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// The wheels' middles in the vehicle's space, and their radius.
    pub wheels: Vec<[f32; 3]>,
    pub wheel_radius: f32,
    /// The exhaust bones' frames in the vehicle's space
    /// (`ptx::exhaust::pipes_of`).
    pub pipes: Arc<Vec<Matrix>>,
    /// Where its details end, by its bodies' drawables.
    pub switches: Switches,
}

impl Assembled {
    /// One of its keys: gone from the GPU means all of them are (the
    /// World view clears the GPU when it loads a region anew).
    fn first_key(&self) -> Option<u64> {
        self.keys().next()
    }

    /// Its models' keys on the GPU.
    fn keys(&self) -> impl Iterator<Item = u64> + '_ {
        self.pieces.iter().flat_map(|(_, subs)| subs).map(|s| s.key)
    }
}

/// Which of a vehicle's models a kind is assembled from, by how far it
/// stands from the eye: its `_hi` models near, its `_mid` models at
/// their finest level then at their coarsest (the feed on the vehicle
/// shaders, 9.7: the cabin drops to the lod shader at the mid model's
/// level 1), its far model (`<name>`, one lod-shaded body) beyond. An
/// assembly holds one level of each drawable (`build::Request::low`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Detail {
    Near,
    Mid,
    MidCoarse,
    Far,
}

impl Detail {
    pub const ALL: [Detail; 4] = [Detail::Near, Detail::Mid, Detail::MidCoarse, Detail::Far];

    /// The others, nearest in look first: what stands in while it is
    /// read.
    fn stand_ins(self) -> [Detail; 3] {
        match self {
            Detail::Near => [Detail::Mid, Detail::MidCoarse, Detail::Far],
            Detail::Mid => [Detail::MidCoarse, Detail::Near, Detail::Far],
            Detail::MidCoarse => [Detail::Mid, Detail::Far, Detail::Near],
            Detail::Far => [Detail::MidCoarse, Detail::Mid, Detail::Near],
        }
    }
}

/// Where the `_hi` models hand over to the `_mid` and the `_mid` to the
/// far model, where the drawables state none (metres from the eye, seen
/// from above). Ours: the title keeps its model switches in the
/// vehicle's config floats, not read (feed on the vehicle shaders, 9.7,
/// open).
const NEAR_ENDS: f32 = 25.0;
const MID_ENDS: f32 = 80.0;

/// Where a kind's details end (metres from the eye, seen from above).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Switches {
    pub near_ends: f32,
    pub mid_fine_ends: f32,
    pub mid_ends: f32,
}

impl Default for Switches {
    fn default() -> Switches {
        Switches { near_ends: NEAR_ENDS, mid_fine_ends: MID_ENDS, mid_ends: MID_ENDS }
    }
}

/// A drawable's level distances and which levels hold geometry
/// (`build::levels_of`).
type Levels = ([f32; vg_content::model::LEVELS], [bool; vg_content::model::LEVELS]);

impl Switches {
    /// From the `_hi` and `_mid` bodies' drawables: where one holds a
    /// coarser level and states how far its finest is drawn, its finest
    /// ends there (the distances read; that the `_hi` model hands over to
    /// the `_mid` where its finest level would end is inferred); the
    /// `_mid` model ends at [`MID_ENDS`] (ours), or at the farthest its
    /// drawable states.
    pub fn of(hi: Option<Levels>, mid: Option<Levels>) -> Switches {
        let finest_ends = |levels: Option<Levels>| levels.and_then(|(d, has)| (has.iter().filter(|h| **h).count() > 1 && d[0] < vg_content::model::ALWAYS).then_some(d[0]));
        let last_stated = |levels: Option<Levels>| levels.and_then(|(d, _)| d.into_iter().filter(|&x| x < vg_content::model::ALWAYS).reduce(f32::max));
        let near_ends = finest_ends(hi).unwrap_or(NEAR_ENDS);
        let mid_ends = last_stated(mid).unwrap_or(MID_ENDS).max(near_ends);
        let mid_fine_ends = finest_ends(mid).map_or(mid_ends, |d| d.clamp(near_ends, mid_ends));
        Switches { near_ends, mid_fine_ends, mid_ends }
    }

    /// The detail a vehicle `distance` metres from the eye is drawn at.
    pub fn detail(&self, distance: f32) -> Detail {
        if distance <= self.near_ends {
            Detail::Near
        } else if distance <= self.mid_fine_ends {
            Detail::Mid
        } else if distance <= self.mid_ends {
            Detail::MidCoarse
        } else {
            Detail::Far
        }
    }
}

/// A kind of vehicle at a detail: what is assembled once and shared by
/// every vehicle of it (their instances share its models and textures).
pub type KindKey = (String, Detail);

/// What a read sends back: the kind, and the assembly with what goes to
/// the GPU, or nothing where the vehicle is not found.
type Read = (KindKey, Option<(Assembled, build::Built)>);

/// The kinds resident at most (ours: the title's vehicle streaming
/// budget is not read; eight kinds at four details), how long a kind no
/// vehicle wants stays, and how lately wanted a kind is kept even past
/// the most (one in use is never dropped: dropping it read it again
/// the next frame, and the busiest traffic read 1,200 kinds a minute).
const MOST_RESIDENT: usize = 32;
const STALE: Duration = Duration::from_secs(20);
const IN_USE: Duration = Duration::from_secs(2);
/// Assemblies read at once at most (ours): each holds its decoded models
/// and textures until the GPU takes them.
const MOST_AT_ONCE: usize = 2;

/// A kind resident: its assembly, when a vehicle last wanted it, and
/// the bytes it gave the GPU (models, textures; those it shares with
/// kinds read before it are not counted again).
struct Resident {
    assembled: Arc<Assembled>,
    wanted: Instant,
    bytes: (usize, usize),
}

/// The vehicles assembled, being assembled, or not found: one assembly
/// per kind and detail, shared by every vehicle of it, at most
/// [`MOST_RESIDENT`], those no vehicle wanted for [`STALE`] dropped.
pub struct Shop {
    ready: HashMap<KindKey, Resident>,
    pending: HashSet<KindKey>,
    /// Kinds asked for, waiting for a free reader.
    queue: Vec<KindKey>,
    /// Each vehicle's switch distances, once one of its details is read.
    switches: HashMap<String, Switches>,
    failed: HashSet<KindKey>,
    send: Sender<Read>,
    receive: Receiver<Read>,
    cache: Arc<Mutex<TextureCache>>,
    on_gpu: HashSet<u64>,
    textures_on_gpu: HashSet<u64>,
    /// Assemblies made, and kinds dropped, since the start.
    pub assemblies: usize,
    pub dropped: usize,
}

impl Default for Shop {
    fn default() -> Shop {
        let (send, receive) = channel();
        Shop {
            ready: HashMap::new(),
            pending: HashSet::new(),
            queue: Vec::new(),
            switches: HashMap::new(),
            failed: HashSet::new(),
            send,
            receive,
            cache: Arc::new(Mutex::new(TextureCache::with_budget(TEXTURE_CACHE))),
            on_gpu: HashSet::new(),
            textures_on_gpu: HashSet::new(),
            assemblies: 0,
            dropped: 0,
        }
    }
}

impl Shop {
    /// Whether vehicle `name` is known not to assemble from its far
    /// models (those every kind wanted is read at first).
    pub fn failed(&self, name: &str) -> bool {
        self.failed.contains(&(name.to_owned(), Detail::Far))
    }

    /// How many are being read or wait to be.
    pub fn pending(&self) -> usize {
        self.pending.len() + self.queue.len()
    }

    /// Kinds resident, and the bytes they gave the GPU (models, textures).
    pub fn resident(&self) -> (usize, usize, usize) {
        self.ready.values().fold((0, 0, 0), |(n, m, t), r| (n + 1, m + r.bytes.0, t + r.bytes.1))
    }

    /// The models of the kinds resident.
    pub fn model_keys(&self) -> Vec<u64> {
        self.ready.values().flat_map(|r| r.assembled.keys().collect::<Vec<_>>()).collect()
    }

    /// Vehicle `name` at `detail`, else at another detail while that one
    /// is read; marks the one asked for as wanted.
    pub fn get(&mut self, name: &str, detail: Detail) -> Option<Arc<Assembled>> {
        let now = Instant::now();
        let key = (name.to_owned(), detail);
        if let Some(r) = self.ready.get_mut(&key) {
            r.wanted = now;
            return Some(Arc::clone(&r.assembled));
        }
        self.ask(key);
        // The stand-in is in use too.
        let found = detail.stand_ins().into_iter().map(|d| (name.to_owned(), d)).find(|k| self.ready.contains_key(k))?;
        let stand_in = self.ready.get_mut(&found)?;
        stand_in.wanted = now;
        Some(Arc::clone(&stand_in.assembled))
    }

    /// Vehicle `name` standing `distance` metres from the eye, at the
    /// detail its switches give (`Switches::default` until one of its
    /// details is read).
    pub fn at(&mut self, name: &str, distance: f32) -> Option<Arc<Assembled>> {
        let detail = self.switches.get(name).copied().unwrap_or_default().detail(distance);
        self.get(name, detail)
    }

    /// Vehicle `name` at any detail resident, the nearest first (for its
    /// size, wheels and pipes, which all its details share).
    pub fn any(&self, name: &str) -> Option<&Arc<Assembled>> {
        Detail::ALL.iter().find_map(|&d| self.ready.get(&(name.to_owned(), d))).map(|r| &r.assembled)
    }

    /// Asks for `key` unless it is ready, under way or failed.
    fn ask(&mut self, key: KindKey) {
        if self.ready.contains_key(&key) || self.pending.contains(&key) || self.failed.contains(&key) || self.queue.contains(&key) {
            return;
        }
        self.queue.push(key);
    }

    /// Starts reading the kinds asked for while readers are free.
    pub fn start(&mut self, data: &Arc<Data>, names: &Arc<Gathered>) {
        while self.pending.len() < MOST_AT_ONCE && !self.queue.is_empty() {
            let key = self.queue.remove(0);
            self.pending.insert(key.clone());
            let (data, names, cache, send) = (Arc::clone(data), Arc::clone(names), Arc::clone(&self.cache), self.send.clone());
            let on = (self.on_gpu.clone(), self.textures_on_gpu.clone());
            std::thread::spawn(move || {
                let read = assemble(&data, &names.names.dictionary, &cache, &key.0, key.1, on);
                let _ = send.send((key, read));
            });
        }
    }

    /// Takes what the threads read; the GPU gets the models and
    /// textures. Whether anything came.
    pub fn poll(&mut self, gpu: &Mutex<Gpu>) -> bool {
        let mut any = false;
        while let Ok((key, read)) = self.receive.try_recv() {
            any = true;
            self.pending.remove(&key);
            let Some((assembled, built)) = read else {
                eprintln!("traffic: {} ({:?}) did not assemble", key.0, key.1);
                self.failed.insert(key);
                continue;
            };
            self.assemblies += 1;
            self.switches.insert(key.0.clone(), assembled.switches);
            let model_bytes: usize = built.gpu.iter().map(|(_, m)| m.bytes()).sum();
            let texture_bytes: usize = built.textures.iter().map(|(_, t)| t.bytes()).sum();
            eprintln!(
                "traffic: {} ({:?}) assembled, {} pieces, {} wheels; gave the GPU {:.1} MiB of models and {:.1} MiB of textures; switches {:?}",
                key.0,
                key.1,
                assembled.pieces.len(),
                assembled.wheels.len(),
                model_bytes as f64 / 1048576.0,
                texture_bytes as f64 / 1048576.0,
                assembled.switches
            );
            if let Ok(mut gpu) = gpu.lock() {
                for (id, decoded) in built.textures {
                    self.textures_on_gpu.insert(id);
                    decoded.give(&mut gpu, id);
                }
                for (key, model) in built.gpu {
                    self.on_gpu.insert(key);
                    gpu.add_model(key, model);
                }
            }
            self.ready.insert(key, Resident { assembled: Arc::new(assembled), wanted: Instant::now(), bytes: (model_bytes, texture_bytes) });
        }
        any
    }

    /// Forgets the vehicles whose models the GPU no longer holds, so they
    /// are read again when wanted. Models given but still waiting for
    /// their upload count as held: the uploads are paced a frame at a
    /// time behind the world's, so a vehicle just given was otherwise
    /// forgotten, read again and given again while its first copy still
    /// waited, the copies piling up in the queue (the World view's memory
    /// grew past 8 GB with the traffic on, at HEAD as here).
    pub fn check(&mut self, gpu: &Mutex<Gpu>) {
        let Ok(gpu) = gpu.lock() else {
            return;
        };
        let before = self.ready.len();
        self.ready.retain(|_, r| r.assembled.first_key().is_none_or(|k| gpu.has_or_waits(k)));
        if self.ready.len() == before {
            return;
        }
        self.on_gpu.retain(|&k| gpu.has_or_waits(k));
        // Textures are dropped with the models (`Gpu::clear`).
        self.textures_on_gpu.clear();
    }

    /// Drops the kinds no vehicle wanted for [`STALE`], and the least
    /// lately wanted past [`MOST_RESIDENT`] but those in use (wanted
    /// within [`IN_USE`]); the GPU drops their models
    /// that no kind left uses (wheels are shared between kinds), and with
    /// them the textures no model uses.
    pub fn drop_stale(&mut self, gpu: &Mutex<Gpu>) {
        let now = Instant::now();
        let mut by_age: Vec<(Instant, KindKey)> = self.ready.iter().map(|(k, r)| (r.wanted, k.clone())).collect();
        by_age.sort_by_key(|(wanted, _)| std::cmp::Reverse(*wanted));
        let idle = |wanted: &Instant, past: Duration| now.duration_since(*wanted) > past;
        let gone: Vec<KindKey> = by_age.into_iter().enumerate().filter(|(n, (wanted, _))| (*n >= MOST_RESIDENT && idle(wanted, IN_USE)) || idle(wanted, STALE)).map(|(_, (_, k))| k).collect();
        if gone.is_empty() {
            return;
        }
        let mut keys: HashSet<u64> = HashSet::new();
        for key in &gone {
            if let Some(r) = self.ready.remove(key) {
                keys.extend(r.assembled.keys());
                eprintln!("traffic: {} ({:?}) dropped", key.0, key.1);
            }
        }
        self.dropped += gone.len();
        for r in self.ready.values() {
            for k in r.assembled.keys() {
                keys.remove(&k);
            }
        }
        let Ok(mut gpu) = gpu.lock() else {
            return;
        };
        self.on_gpu.retain(|k| !keys.contains(k));
        gpu.evict(keys);
        let kept: HashSet<u64> = gpu.texture_ids().collect();
        self.textures_on_gpu.retain(|id| kept.contains(id));
    }
}

/// The models that may make up vehicle `name`: those the dictionary
/// names `<name>_...` and every rim and tyre, as the grouping takes them.
fn entries<'a>(data: &Data, dictionary: &'a Dictionary, name: &str) -> Vec<Entry<'a>> {
    let own = format!("{name}_");
    let wanted: HashMap<u32, &'a str> = dictionary
        .lower_names()
        .filter(|n| n.starts_with(&own) || n.starts_with("rim_") || n.starts_with("tyre_"))
        .map(|n| (vg_content::schema::hash_lower(n), n))
        .collect();
    let mut out = Vec::new();
    for (k, m) in data.world.index.models.iter().enumerate() {
        let Some(&found) = wanted.get(&m.name) else {
            continue;
        };
        // Only a fragment can be a vehicle's body or part (the grouping
        // skips the rest), and a wheel's bones are not asked.
        let wheel = found.starts_with("rim_") || found.starts_with("tyre_");
        let fragment = m.root == Root::Fragment;
        let bones = if wheel || !fragment { 0 } else { build::skeleton_of(data, k as u32).map_or(0, |s| s.bones.len() as u16) };
        out.push(Entry { model: k as u32, name: found, bones, fragment, bytes: 0 });
    }
    out
}

/// Reads vehicle `name` assembled.
fn assemble(data: &Data, dictionary: &Dictionary, cache: &Mutex<TextureCache>, name: &str, detail: Detail, on: (HashSet<u64>, HashSet<u64>)) -> Option<(Assembled, build::Built)> {
    let entries = entries(data, dictionary, name);
    let garage = assembly::garage(&entries);
    let vehicle = garage.vehicles.iter().find(|v| v.name == name)?;
    let mut choice = VehicleChoice::first(&garage, vehicle);
    choice.high = detail == Detail::Near;
    choice.distant = detail == Detail::Far;
    let levels = |m: Option<u32>| m.and_then(|m| build::levels_of(data, m));
    let switches = Switches::of(levels(vehicle.body.hi), levels(vehicle.body.mid));
    let models = &data.world.index.models;
    let (placed, wheel_radius) = assembly::plan_vehicle(&garage, vehicle, &choice, |m| build::skeleton_of(data, m), |m| models.get(m as usize).map(|e| (e.low, e.high)));
    let wheels = placed.iter().filter(|p| p.role == Role::Wheel).map(|p| [p.matrix[0][3], p.matrix[1][3], p.matrix[2][3]]).collect();
    let pipes = placed
        .iter()
        .find(|p| p.role == Role::Body)
        .and_then(|body| Some((body.matrix, build::skeleton_of(data, body.model)?)))
        .map(|(matrix, skeleton)| crate::ptx::exhaust::pipes_of(&skeleton).into_iter().map(|(_, m)| assembly::mul(&matrix, &m)).collect())
        .unwrap_or_default();
    let request = build::Request {
        kind: Kind::Vehicle,
        placed,
        low: matches!(detail, Detail::MidCoarse | Detail::Far),
        slot_tints: Vec::new(),
        palette_rows: HashMap::new(),
        skeleton: None,
        stance: Stance::Bind,
        clip: None,
        shells_skeleton: None,
        face: Vec::new(),
        state_textures: Vec::new(),
        face_motion: None,
        hair: Default::default(),
        panels: Default::default(),
        hidden_extras: Vec::new(),
        on_gpu: on.0,
        textures_on_gpu: on.1,
    };
    let built = build::read(data, cache, &request);
    let pieces: Vec<(Matrix, Vec<Sub>)> = built.pieces.iter().map(|p| (p.placed.matrix, p.subs.clone())).collect();
    let (low, high) = bounds(&pieces)?;
    Some((Assembled { pieces, low, high, wheels, wheel_radius, pipes: Arc::new(pipes), switches }, built))
}

/// The box of the pieces' geometries where they stand.
fn bounds(pieces: &[(Matrix, Vec<Sub>)]) -> Option<([f32; 3], [f32; 3])> {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for (m, subs) in pieces {
        for s in subs {
            for corner in 0..8 {
                let p: [f32; 3] = std::array::from_fn(|a| if corner >> a & 1 == 0 { s.low[a] } else { s.high[a] });
                let q = assembly::apply(m, p);
                for a in 0..3 {
                    low[a] = low[a].min(q[a]);
                    high[a] = high[a].max(q[a]);
                }
            }
        }
    }
    (low[0] <= high[0]).then_some((low, high))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::gpu::CpuModel;

    /// A vehicle of one geometry, keyed `key` on the GPU.
    fn assembled(key: u64) -> Assembled {
        let sub = Sub { key, material: 0, shader: 0, family: Default::default(), triangles: 1, low: [0.0; 3], high: [1.0; 3] };
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        Assembled { pieces: vec![(identity, vec![sub])], low: [0.0; 3], high: [1.0; 3], wheels: Vec::new(), wheel_radius: 0.3, pipes: Arc::new(Vec::new()), switches: Switches::default() }
    }

    #[test]
    fn a_vehicle_whose_models_wait_for_their_upload_is_kept() {
        let gpu = Mutex::new(Gpu::default());
        gpu.lock().expect("gpu").add_model(7, CpuModel::marker());
        let mut shop = Shop::default();
        shop.put("car", Detail::Near, assembled(7));
        shop.put("van", Detail::Near, assembled(8));
        shop.check(&gpu);
        assert!(shop.any("car").is_some(), "its model waits for the upload");
        assert!(shop.any("van").is_none(), "its model is gone");
    }

    impl Shop {
        fn put(&mut self, name: &str, detail: Detail, a: Assembled) {
            self.ready.insert((name.to_owned(), detail), Resident { assembled: Arc::new(a), wanted: Instant::now(), bytes: (0, 0) });
        }
    }

    #[test]
    fn a_vehicle_stands_in_at_another_detail_while_its_own_is_read() {
        let mut shop = Shop::default();
        shop.put("car", Detail::Far, assembled(1));
        assert!(shop.get("car", Detail::Near).is_some(), "the far one stands in");
        assert_eq!(shop.queue, [("car".to_owned(), Detail::Near)], "the near one is asked for, once");
        shop.get("car", Detail::Near);
        assert_eq!(shop.queue.len(), 1);
    }

    #[test]
    fn kinds_past_the_budget_are_dropped_with_the_models_no_kind_shares() {
        let gpu = Mutex::new(Gpu::default());
        let mut shop = Shop::default();
        for n in 0..=MOST_RESIDENT as u64 {
            gpu.lock().expect("gpu").add_model(n, CpuModel::marker());
            shop.put(&format!("car{n}"), Detail::Far, assembled(n));
        }
        // The first is the least lately wanted.
        shop.ready.get_mut(&("car0".to_owned(), Detail::Far)).expect("car0").wanted -= IN_USE * 2;
        shop.drop_stale(&gpu);
        assert_eq!(shop.resident().0, MOST_RESIDENT);
        assert!(shop.any("car0").is_none() && shop.any("car1").is_some());
        assert_eq!(shop.dropped, 1);
        // Past the most, but every one in use: none is dropped.
        gpu.lock().expect("gpu").add_model(99, CpuModel::marker());
        shop.put("car99", Detail::Far, assembled(99));
        shop.drop_stale(&gpu);
        assert_eq!(shop.resident().0, MOST_RESIDENT + 1);
    }

    #[test]
    fn the_detail_follows_the_distance() {
        let s = Switches::default();
        assert_eq!([s.detail(10.0), s.detail(50.0), s.detail(200.0)], [Detail::Near, Detail::Mid, Detail::Far]);
    }

    #[test]
    fn the_switches_follow_the_drawables_levels() {
        const ALWAYS: f32 = vg_content::model::ALWAYS;
        // A `_hi` body of two levels switching at 18 m, a `_mid` of two
        // switching at 40 m and drawn out to 120 m.
        let hi = ([18.0, ALWAYS, ALWAYS, ALWAYS], [true, true, false, false]);
        let mid = ([40.0, 120.0, ALWAYS, ALWAYS], [true, true, false, false]);
        let s = Switches::of(Some(hi), Some(mid));
        assert_eq!((s.near_ends, s.mid_fine_ends, s.mid_ends), (18.0, 40.0, 120.0));
        assert_eq!([s.detail(10.0), s.detail(30.0), s.detail(100.0), s.detail(200.0)], [Detail::Near, Detail::Mid, Detail::MidCoarse, Detail::Far]);
        // One level each, no distance stated: ours.
        let one = ([ALWAYS; 4], [true, false, false, false]);
        assert_eq!(Switches::of(Some(one), Some(one)), Switches::default());
    }
}

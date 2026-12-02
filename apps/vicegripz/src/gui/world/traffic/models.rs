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
}

impl Assembled {
    /// One of its keys: gone from the GPU means all of them are (the
    /// World view clears the GPU when it loads a region anew).
    fn first_key(&self) -> Option<u64> {
        self.pieces.iter().flat_map(|(_, subs)| subs).map(|s| s.key).next()
    }
}

/// What a read sends back: the name, and the assembly with what goes to
/// the GPU, or nothing where the vehicle is not found.
type Read = (String, Option<(Assembled, build::Built)>);

/// The vehicles assembled, being assembled, or not found.
pub struct Shop {
    pub ready: HashMap<String, Arc<Assembled>>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    send: Sender<Read>,
    receive: Receiver<Read>,
    cache: Arc<Mutex<TextureCache>>,
    on_gpu: HashSet<u64>,
    textures_on_gpu: HashSet<u64>,
}

impl Default for Shop {
    fn default() -> Shop {
        let (send, receive) = channel();
        Shop {
            ready: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            send,
            receive,
            cache: Arc::new(Mutex::new(TextureCache::with_budget(TEXTURE_CACHE))),
            on_gpu: HashSet::new(),
            textures_on_gpu: HashSet::new(),
        }
    }
}

impl Shop {
    /// Whether `name` is known not to assemble.
    pub fn failed(&self, name: &str) -> bool {
        self.failed.contains(name)
    }

    /// How many are being read.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Starts assembling `name` unless it is ready, under way or failed.
    pub fn order(&mut self, name: &str, data: &Arc<Data>, names: &Arc<Gathered>, high: bool) {
        if self.ready.contains_key(name) || self.pending.contains(name) || self.failed.contains(name) {
            return;
        }
        self.pending.insert(name.to_owned());
        let (data, names, cache, send) = (Arc::clone(data), Arc::clone(names), Arc::clone(&self.cache), self.send.clone());
        let (on_gpu, textures_on_gpu) = (self.on_gpu.clone(), self.textures_on_gpu.clone());
        let name = name.to_owned();
        std::thread::spawn(move || {
            let read = assemble(&data, &names.names.dictionary, &cache, &name, high, (on_gpu, textures_on_gpu));
            let _ = send.send((name, read));
        });
    }

    /// Takes what the threads read; the GPU gets the models and
    /// textures. Whether anything came.
    pub fn poll(&mut self, gpu: &Mutex<Gpu>) -> bool {
        let mut any = false;
        while let Ok((name, read)) = self.receive.try_recv() {
            any = true;
            self.pending.remove(&name);
            let Some((assembled, built)) = read else {
                eprintln!("traffic: {name} did not assemble");
                self.failed.insert(name);
                continue;
            };
            eprintln!("traffic: {name} assembled, {} pieces, {} wheels", assembled.pieces.len(), assembled.wheels.len());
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
            self.ready.insert(name, Arc::new(assembled));
        }
        any
    }

    /// Forgets the vehicles whose models the GPU no longer holds, so they
    /// are read again when wanted.
    pub fn check(&mut self, gpu: &Mutex<Gpu>) {
        let Ok(gpu) = gpu.lock() else {
            return;
        };
        let gone: Vec<String> = self.ready.iter().filter(|(_, a)| a.first_key().is_some_and(|k| !gpu.has_model(k))).map(|(n, _)| n.clone()).collect();
        if gone.is_empty() {
            return;
        }
        for name in gone {
            self.ready.remove(&name);
        }
        self.on_gpu.retain(|&k| gpu.has_model(k));
        // Textures are dropped with the models (`Gpu::clear`).
        self.textures_on_gpu.clear();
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
fn assemble(data: &Data, dictionary: &Dictionary, cache: &Mutex<TextureCache>, name: &str, high: bool, on: (HashSet<u64>, HashSet<u64>)) -> Option<(Assembled, build::Built)> {
    let entries = entries(data, dictionary, name);
    let garage = assembly::garage(&entries);
    let vehicle = garage.vehicles.iter().find(|v| v.name == name)?;
    let mut choice = VehicleChoice::first(&garage, vehicle);
    choice.high = high;
    let models = &data.world.index.models;
    let (placed, wheel_radius) = assembly::plan_vehicle(&garage, vehicle, &choice, |m| build::skeleton_of(data, m), |m| models.get(m as usize).map(|e| (e.low, e.high)));
    let wheels = placed.iter().filter(|p| p.role == Role::Wheel).map(|p| [p.matrix[0][3], p.matrix[1][3], p.matrix[2][3]]).collect();
    let request = build::Request {
        kind: Kind::Vehicle,
        placed,
        low: !high,
        slot_tints: Vec::new(),
        palette_rows: HashMap::new(),
        skeleton: None,
        stance: Stance::Bind,
        clip: None,
        shells_skeleton: None,
        face: Vec::new(),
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
    Some((Assembled { pieces, low, high, wheels, wheel_radius }, built))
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

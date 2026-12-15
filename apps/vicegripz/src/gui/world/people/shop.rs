//! The people's models: each person (a character in an outfit) is
//! assembled as the Models view assembles a character
//! (`models::assembled::build`: its parts posed in the relaxed stance,
//! its garments' looks), once, on a thread of its own, and shared by
//! every point it stands at; the GPU gets the result in the window's
//! thread. The parts worn are the outfit's, as the Models view wears an
//! outfit (`outfit::worn_parts`), with the head the outfit names.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vg_content::assembly::{self, Matrix};
use vg_content::people::Person;
use vg_content::pose::Stance;

use super::super::Data;
use super::facts::Facts;
use crate::gui::gpu::Gpu;
use crate::gui::models::assembled::build::{self, Kind, Sub, TextureCache};
use crate::gui::models::assembled::{outfit, slot_tints};

/// Bytes of decoded textures the people's reads keep for each other.
const TEXTURE_CACHE: usize = 256 << 20;
/// Assemblies read at once at most (ours).
const MOST_AT_ONCE: usize = 2;
/// How long a person nobody stands as stays resident.
const STALE: Duration = Duration::from_secs(20);

/// A person assembled: its pieces where they stand in its space, and
/// the low corner of its box (its feet).
pub struct Assembled {
    pub pieces: Vec<(Matrix, Vec<Sub>)>,
    pub low: [f32; 3],
}

impl Assembled {
    /// Its models' keys on the GPU.
    fn keys(&self) -> impl Iterator<Item = u64> + '_ {
        self.pieces.iter().flat_map(|(_, subs)| subs).map(|s| s.key)
    }
}

/// What a read sends back: the person, and the assembly with what goes
/// to the GPU, or nothing where it did not assemble.
type Read = (Person, Option<(Assembled, build::Built)>);

struct Resident {
    assembled: Arc<Assembled>,
    wanted: Instant,
}

/// The people assembled, being assembled, or not found.
pub struct Shop {
    ready: HashMap<Person, Resident>,
    pending: HashSet<Person>,
    queue: Vec<Person>,
    failed: HashSet<Person>,
    send: Sender<Read>,
    receive: Receiver<Read>,
    cache: Arc<Mutex<TextureCache>>,
    on_gpu: HashSet<u64>,
    textures_on_gpu: HashSet<u64>,
    /// Assemblies made, and bytes given the GPU (models, textures), since
    /// the start.
    pub assemblies: usize,
    pub bytes: (usize, usize),
}

impl Default for Shop {
    fn default() -> Shop {
        let (send, receive) = channel();
        Shop {
            ready: HashMap::new(),
            pending: HashSet::new(),
            queue: Vec::new(),
            failed: HashSet::new(),
            send,
            receive,
            cache: Arc::new(Mutex::new(TextureCache::with_budget(TEXTURE_CACHE))),
            on_gpu: HashSet::new(),
            textures_on_gpu: HashSet::new(),
            assemblies: 0,
            bytes: (0, 0),
        }
    }
}

impl Shop {
    /// How many are being read or wait to be.
    pub fn pending(&self) -> usize {
        self.pending.len() + self.queue.len()
    }

    /// People resident.
    pub fn resident(&self) -> usize {
        self.ready.len()
    }

    /// Whether `person` did not assemble.
    pub fn failed(&self, person: &Person) -> bool {
        self.failed.contains(person)
    }

    /// The models of the people resident.
    pub fn model_keys(&self) -> Vec<u64> {
        self.ready.values().flat_map(|r| r.assembled.keys().collect::<Vec<_>>()).collect()
    }

    /// `person` assembled, if it is; asks for it if not, and marks it
    /// wanted.
    pub fn get(&mut self, person: &Person) -> Option<Arc<Assembled>> {
        if let Some(r) = self.ready.get_mut(person) {
            r.wanted = Instant::now();
            return Some(Arc::clone(&r.assembled));
        }
        if !self.pending.contains(person) && !self.failed.contains(person) && !self.queue.contains(person) {
            self.queue.push(person.clone());
        }
        None
    }

    /// Starts reading the people asked for while readers are free.
    pub fn start(&mut self, data: &Arc<Data>, facts: &Arc<Facts>) {
        while self.pending.len() < MOST_AT_ONCE && !self.queue.is_empty() {
            let person = self.queue.remove(0);
            self.pending.insert(person.clone());
            let (data, facts, cache, send) = (Arc::clone(data), Arc::clone(facts), Arc::clone(&self.cache), self.send.clone());
            let on = (self.on_gpu.clone(), self.textures_on_gpu.clone());
            std::thread::spawn(move || {
                let read = assemble(&data, &facts, &cache, &person, on);
                let _ = send.send((person, read));
            });
        }
    }

    /// Takes what the threads read; the GPU gets the models and
    /// textures. Whether anything came.
    pub fn poll(&mut self, gpu: &Mutex<Gpu>) -> bool {
        let mut any = false;
        while let Ok((person, read)) = self.receive.try_recv() {
            any = true;
            self.pending.remove(&person);
            let Some((assembled, built)) = read else {
                eprintln!("people: {} in outfit {:08x} did not assemble", person.character(), person.outfit);
                self.failed.insert(person);
                continue;
            };
            self.assemblies += 1;
            self.bytes.0 += built.gpu.iter().map(|(_, m)| m.bytes()).sum::<usize>();
            self.bytes.1 += built.textures.iter().map(|(_, t)| t.bytes()).sum::<usize>();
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
            self.ready.insert(person, Resident { assembled: Arc::new(assembled), wanted: Instant::now() });
        }
        any
    }

    /// Forgets the people whose models the GPU no longer holds (the
    /// World view clears it when it loads a region anew), so they are
    /// read again when wanted.
    pub fn check(&mut self, gpu: &Mutex<Gpu>) {
        let Ok(gpu) = gpu.lock() else {
            return;
        };
        let before = self.ready.len();
        self.ready.retain(|_, r| r.assembled.keys().next().is_none_or(|k| gpu.has_or_waits(k)));
        if self.ready.len() == before {
            return;
        }
        self.on_gpu.retain(|&k| gpu.has_or_waits(k));
        self.textures_on_gpu.clear();
    }

    /// Drops the people nobody stood as for [`STALE`], and those past
    /// `most` not wanted this frame; the GPU drops their models no person
    /// left uses.
    pub fn drop_stale(&mut self, gpu: &Mutex<Gpu>, most: usize) {
        let now = Instant::now();
        let mut by_age: Vec<(Instant, Person)> = self.ready.iter().map(|(k, r)| (r.wanted, k.clone())).collect();
        by_age.sort_by_key(|(wanted, _)| std::cmp::Reverse(*wanted));
        let idle = |wanted: &Instant, past: Duration| now.duration_since(*wanted) > past;
        let gone: Vec<Person> = by_age.into_iter().enumerate().filter(|(n, (wanted, _))| (*n >= most && idle(wanted, Duration::from_secs(1))) || idle(wanted, STALE)).map(|(_, (_, k))| k).collect();
        if gone.is_empty() {
            return;
        }
        let mut keys: HashSet<u64> = gone.iter().filter_map(|k| self.ready.remove(k)).flat_map(|r| r.assembled.keys().collect::<Vec<_>>()).collect();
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

/// The parts `person` wears: its outfit's, its head the one the outfit
/// names, the body sections cut to fit (`dress::covered`).
fn worn(facts: &Facts, ped: usize, person: &Person, drawables: &[u64]) -> assembly::PedChoice {
    let character = &facts.peds[ped];
    let mut choice = outfit::worn_parts(character, &facts.keys[ped], drawables, assembly::first_choice(character));
    if let Some((slot, drawable, variant)) = facts.head_of(ped, &person.head) {
        choice[slot] = Some((drawable, variant));
    }
    vg_content::dress::covered(character, &choice)
}

/// Reads `person` assembled.
fn assemble(data: &Data, facts: &Facts, cache: &Mutex<TextureCache>, person: &Person, on: (HashSet<u64>, HashSet<u64>)) -> Option<(Assembled, build::Built)> {
    let ped = facts.ped_of(person)?;
    let character = &facts.peds[ped];
    let appearance = facts.wardrobe.outfits.appearance(person.outfit, &facts.library);
    let choice = worn(facts, ped, person, &appearance.drawables);
    let request = build::Request {
        kind: Kind::Ped,
        placed: assembly::plan_ped(character, &choice),
        low: false,
        slot_tints: slot_tints(character, &choice),
        palette_rows: HashMap::new(),
        skeleton: character.skeleton,
        stance: Stance::Relaxed,
        clip: None,
        shells_skeleton: character.shells_skeleton,
        face: Vec::new(),
        state_textures: appearance.state_textures,
        face_motion: None,
        hair: Default::default(),
        panels: Default::default(),
        hidden_extras: Vec::new(),
        on_gpu: on.0,
        textures_on_gpu: on.1,
    };
    let built = build::read(data, cache, &request);
    let pieces: Vec<(Matrix, Vec<Sub>)> = built.pieces.iter().map(|p| (p.placed.matrix, p.subs.clone())).collect();
    let (low, _) = bounds(&pieces)?;
    Some((Assembled { pieces, low }, built))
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

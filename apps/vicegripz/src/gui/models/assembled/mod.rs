//! The Models view's **Assembled** mode: a vehicle with its wheels and
//! parts, a weapon with its attachments, a character or an animal from
//! its parts (`vg_content::assembly` says what joins them and how
//! firm each rule is). Paint, a garment's colours and a weapon's finish
//! are in data not read, so they are colours picked here; a character's
//! skin tone and hair colour set come from the outfit worn (`outfit.rs`)
//! where the catalogue offers one; textures are drawn wherever a
//! database holds them.

pub(in crate::gui) mod build;
mod clips;
mod colours;
mod exhaust;
mod face;
mod hair;
mod layers;
mod network;
mod outfit;
pub(crate) mod paint;
mod smoke;
mod speech;
mod vehicle;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use eframe::egui;
use vg_content::assembly::{self, Armoury, Entry, Fitting, Garage, Matrix, Ped, PedChoice, Placed, VehicleChoice, WeaponChoice};
use vg_content::catalogue::{Category, Facts};
use vg_content::look::{Family, tint};
use vg_content::model::Root;
use vg_content::pose::Stance;

use super::super::gpu::Shading;
use super::super::kit;
use super::super::theme;
use super::super::state::State;
use super::super::view3d::{Instance, View3d};
use super::super::world::Data;
use build::Kind;

/// Colours of the materials in the flat mode.
const PALETTE: [[f32; 4]; 8] = [
    [0.85, 0.45, 0.35, 1.0],
    [0.4, 0.7, 0.45, 1.0],
    [0.4, 0.55, 0.9, 1.0],
    [0.9, 0.8, 0.35, 1.0],
    [0.7, 0.45, 0.85, 1.0],
    [0.35, 0.8, 0.85, 1.0],
    [0.75, 0.75, 0.72, 1.0],
    [0.9, 0.6, 0.2, 1.0],
];
/// A character's slots' first colours.
const GARMENTS: [[f32; 3]; 8] = [
    [0.16, 0.22, 0.38],
    [0.62, 0.6, 0.55],
    [0.12, 0.12, 0.13],
    [0.45, 0.12, 0.1],
    [0.25, 0.32, 0.2],
    [0.75, 0.72, 0.66],
    [0.35, 0.24, 0.16],
    [0.1, 0.28, 0.4],
];

/// A slot's first colour: denim for what is worn on the legs, dark
/// leather for shoes (their colours are in data that is not read, and
/// most of their textures are in no database), the rest by turns.
fn first_colour(slot: assembly::Slot, k: usize) -> [f32; 3] {
    match slot {
        assembly::Slot::Bottoms => [0.16, 0.22, 0.38],
        assembly::Slot::Shoes => [0.13, 0.08, 0.05],
        _ => GARMENTS[k % GARMENTS.len()],
    }
}

/// Every vehicle, weapon and character the names put together.
pub struct Catalog {
    pub garage: Garage,
    pub armoury: Armoury,
    pub peds: Vec<Ped>,
    /// The strand grooms of the archives that hold the characters.
    pub grooms: Vec<vg_content::groom::Entry>,
    /// Members by the hash of their names, as (archive, item), where the
    /// archives' tables are read (`vg_content::groom::named`): a hair
    /// drawable's own grooms.
    pub named: Arc<HashMap<u64, (u8, u32)>>,
    /// The outfits the characters are offered (`outfit.rs`).
    pub outfits: outfit::Outfits,
}

impl Catalog {
    /// Groups the models by the names their images state; characters
    /// among the people's, animals' and unknown models.
    pub fn new(data: &Data, facts: &[Option<Facts>], categories: &[Category], cache: &std::path::Path) -> Catalog {
        let models = &data.world.index.models;
        let entry = |n: usize| -> Option<Entry<'_>> {
            let f = facts.get(n)?.as_ref()?;
            Some(Entry { model: n as u32, name: f.name.as_deref()?, bones: f.bones, fragment: models[n].root == Root::Fragment, bytes: f.bytes })
        };
        let all: Vec<Entry> = (0..models.len()).filter_map(entry).collect();
        let people: Vec<Entry> = all
            .iter()
            .copied()
            .filter(|e| matches!(categories.get(e.model as usize), Some(Category::Human | Category::Animal | Category::Unknown)))
            .collect();
        // Grooms are looked for only in the archives the characters' parts are in.
        let mut holding: Vec<u8> = people.iter().filter_map(|e| models.get(e.model as usize)).map(|m| m.archive).collect();
        holding.sort_unstable();
        holding.dedup();
        let grooms = holding
            .iter()
            .filter_map(|&n| Some((n, data.archives.get(usize::from(n))?)))
            .flat_map(|(n, a)| vg_content::groom::catalogue(a.file.bytes(), &a.items, n))
            .collect();
        let named = holding
            .iter()
            .filter_map(|&n| Some((n, data.archives.get(usize::from(n))?)))
            .flat_map(|(n, a)| vg_content::groom::named::named_items(cache, &a.path, &a.items).into_iter().map(move |(h, item)| (h, (n, item))))
            .collect();
        let peds = assembly::peds(&people);
        let outfits = outfit::Outfits::read(data, &peds, facts);
        Catalog { garage: assembly::garage(&all), armoury: assembly::armoury(&all), peds, grooms, named: Arc::new(named), outfits }
    }

    fn names(&self, kind: Kind) -> Vec<String> {
        match kind {
            Kind::Vehicle => self.garage.vehicles.iter().map(|v| v.name.clone()).collect(),
            Kind::Weapon => self.armoury.weapons.iter().map(|w| w.name.clone()).collect(),
            Kind::Ped | Kind::Animal => self.peds.iter().map(|p| if p.animal { format!("{} (animal)", p.name) } else { p.name.clone() }).collect(),
        }
    }
}

/// What the view needs of the Models view around it.
pub struct Context<'a> {
    pub data: &'a Arc<Data>,
    pub facts: &'a [Option<Facts>],
    pub categories: Option<&'a [Category]>,
    pub shaders: &'a HashMap<u32, String>,
    /// The cache folder and the dump's folder (for the animation archive).
    pub cache: &'a std::path::Path,
    pub root: &'a std::path::Path,
}

/// What the worker found besides the pieces.
#[derive(Default)]
struct Found {
    radius: f32,
    fittings: BTreeMap<String, Vec<Fitting>>,
    slots: Vec<String>,
}

/// A small random number source (the Random button and its self-test
/// step need no more).
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }

    fn colour(&mut self) -> [f32; 3] {
        std::array::from_fn(|_| (self.next() % 1000) as f32 / 1000.0)
    }
}

pub struct Assembled {
    pub kind: Kind,
    catalog: Option<Arc<Catalog>>,
    catalog_reading: Option<Receiver<Catalog>>,
    filter: String,
    pub vehicle: Option<usize>,
    pub vchoice: VehicleChoice,
    /// The rims listed: of this family only, or all.
    rim_family: Option<String>,
    pub weapon: Option<usize>,
    pub wchoice: WeaponChoice,
    pub ped: Option<usize>,
    pub pchoice: PedChoice,
    /// Body sections are cut to fit what is worn over them
    /// (`vg_content::dress`).
    pub dress: bool,
    /// How a character stands (`vg_content::pose`).
    pub stance: Stance,
    /// The style worn as strands (`hair::StyleChoice`), its layers left
    /// out (by groom item), whether the groom's curls are applied, and
    /// whether the dense counts are grown (`hair::HairRequest::dense`).
    pub style: hair::StyleChoice,
    pub hidden_layers: HashSet<u32>,
    pub curls: bool,
    pub dense_strands: bool,
    /// The rows of each character slot's tint palette, where picked
    /// (`build::Request::palette_rows`).
    pub palette_rows: HashMap<usize, [u8; 3]>,
    /// The styles that fit the last character read, and its strands.
    head_styles: Vec<vg_content::groom::Style>,
    strands: Option<hair::Grown>,
    found: Found,
    pub low: bool,
    pub view: View3d,
    pub shading: Shading,
    reading: Option<Receiver<(build::Built, Found)>>,
    /// The assembly changed while one was being read.
    stale: bool,
    pieces: Vec<build::Piece>,
    skeleton: Option<vg_content::skeleton::Skeleton>,
    families: HashMap<Family, usize>,
    on_gpu: HashSet<u64>,
    cache: Arc<Mutex<build::TextureCache>>,
    /// The title's hair library and its styles' sets, read once
    /// (`hair::HairRequest::styles`).
    hair_styles: Arc<std::sync::OnceLock<vg_content::groom::library::StyleLibrary>>,
    pub bones: bool,
    pub turntable: bool,
    /// The side panel (the list and the controls) unfolded; folded, a
    /// rail at the left.
    pub side_open: bool,
    started: std::time::Instant,
    exporting: Option<Receiver<String>>,
    message: String,
    dice: Dice,
    /// Steps of the self-test, done one at a time once idle.
    pub smoke: Vec<String>,
    /// The animation archive's clips (`clips.rs`), being opened, and
    /// whether opening was tried; the idles offered to the character
    /// shown (by its number); whether the stance was picked by hand.
    clips: Option<Arc<clips::Clips>>,
    clips_reading: Option<Receiver<Option<clips::Clips>>>,
    clips_tried: bool,
    offered: Vec<clips::Offered>,
    offered_for: Option<usize>,
    stance_by_hand: bool,
    /// A named character's head painted from the picture of its face
    /// its low-detail head carries.
    own_face: bool,
    /// The picture a self-test step waits for (`snap.rs`).
    pub snap: Option<String>,
    /// The face in motion (`face.rs`).
    face: face::FaceState,
    /// The outfit worn (`outfit.rs`).
    outfit: outfit::OutfitState,
    /// The vehicle's exhaust effects (`exhaust.rs`).
    exhaust: exhaust::ExhaustState,
    /// The vehicle's colour presets (`colours.rs`).
    colours: colours::ColourState,
}

fn identity() -> Matrix {
    assembly::IDENTITY
}

/// A turn by `angle` about the up axis through `middle`.
fn turned(angle: f32, middle: [f32; 3]) -> Matrix {
    let (s, c) = angle.sin_cos();
    [
        [c, -s, 0.0, middle[0] - (c * middle[0] - s * middle[1])],
        [s, c, 0.0, middle[1] - (s * middle[0] + c * middle[1])],
        [0.0, 0.0, 1.0, 0.0],
    ]
}

/// The box of a sub placed by `m`, as a box in the assembly's space.
fn placed_box(m: &Matrix, low: [f32; 3], high: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for c in 0..8 {
        let p: [f32; 3] = std::array::from_fn(|a| if c >> a & 1 == 0 { low[a] } else { high[a] });
        let q = assembly::apply(m, p);
        for a in 0..3 {
            lo[a] = lo[a].min(q[a]);
            hi[a] = hi[a].max(q[a]);
        }
    }
    (lo, hi)
}

impl Assembled {
    pub fn new() -> Assembled {
        Assembled {
            kind: Kind::Vehicle,
            catalog: None,
            catalog_reading: None,
            filter: String::new(),
            vehicle: None,
            vchoice: VehicleChoice::default(),
            rim_family: None,
            weapon: None,
            wchoice: WeaponChoice { high: true, ..WeaponChoice::default() },
            ped: None,
            pchoice: Vec::new(),
            dress: true,
            stance: Stance::Relaxed,
            style: hair::StyleChoice::Default,
            hidden_layers: HashSet::new(),
            curls: true,
            dense_strands: false,
            palette_rows: HashMap::new(),
            head_styles: Vec::new(),
            strands: None,
            found: Found::default(),
            low: false,
            view: View3d { palette: PALETTE.to_vec(), ..View3d::new() },
            shading: Shading::default(),
            reading: None,
            stale: false,
            pieces: Vec::new(),
            skeleton: None,
            families: HashMap::new(),
            on_gpu: HashSet::new(),
            cache: Arc::new(Mutex::new(build::TextureCache::new())),
            hair_styles: Arc::default(),
            bones: false,
            turntable: false,
            side_open: true,
            started: std::time::Instant::now(),
            exporting: None,
            message: String::new(),
            dice: Dice(0x9e37_79b9_7f4a_7c15),
            smoke: Vec::new(),
            clips: None,
            clips_reading: None,
            clips_tried: false,
            offered: Vec::new(),
            offered_for: None,
            stance_by_hand: false,
            own_face: true,
            snap: None,
            face: face::FaceState::new(),
            outfit: outfit::OutfitState::default(),
            exhaust: exhaust::ExhaustState::default(),
            colours: colours::ColourState::default(),
        }
    }

    /// Nothing is being read, exported or uploaded, and no step is left.
    pub fn settled(&self) -> bool {
        let uploaded = self.view.gpu.lock().is_ok_and(|gpu| gpu.settled());
        self.catalog.is_some() && self.reading.is_none() && self.clips_reading.is_none() && !self.stale && self.exporting.is_none() && uploaded && self.smoke.is_empty() && self.exhaust.settled()
    }

    fn catalog_ready(&mut self, cx: &Context, ctx: &egui::Context) -> bool {
        if self.catalog.is_some() {
            return true;
        }
        if let Some(found) = self.catalog_reading.as_ref().and_then(|r| r.try_recv().ok()) {
            self.catalog = Some(Arc::new(found));
            self.catalog_reading = None;
            return true;
        }
        if self.catalog_reading.is_none()
            && let Some(categories) = cx.categories
        {
            let (data, facts, categories, cache) = (Arc::clone(cx.data), cx.facts.to_vec(), categories.to_vec(), cx.cache.to_path_buf());
            let (send, receive) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = send.send(Catalog::new(&data, &facts, &categories, &cache));
                ctx.request_repaint();
            });
            self.catalog_reading = Some(receive);
        }
        false
    }

    /// The pieces' boxes together, in the assembly's space.
    fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for piece in &self.pieces {
            for sub in &piece.subs {
                let (l, h) = placed_box(&piece.placed.matrix, sub.low, sub.high);
                for a in 0..3 {
                    lo[a] = lo[a].min(l[a]);
                    hi[a] = hi[a].max(h[a]);
                }
            }
        }
        (lo[0] <= hi[0]).then_some((lo, hi))
    }

    pub fn frame(&mut self) {
        if let Some((low, high)) = self.bounds() {
            let middle: [f32; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
            let diagonal = (0..3).map(|a| (high[a] - low[a]).powi(2)).sum::<f32>().sqrt();
            self.view.look_at(middle, diagonal.max(0.05) * 1.15);
        }
    }

    fn turn(&self) -> Matrix {
        match (self.turntable, self.bounds()) {
            (true, Some((low, high))) => {
                let middle: [f32; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
                turned(self.started.elapsed().as_secs_f32() * 0.6, middle)
            }
            _ => identity(),
        }
    }

    // ------------------------------------------------------------------
    // Choosing

    pub fn pick(&mut self, index: usize) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        match self.kind {
            Kind::Vehicle => {
                if let Some(v) = catalog.garage.vehicles.get(index) {
                    self.vehicle = Some(index);
                    self.vchoice = VehicleChoice::first(&catalog.garage, v);
                    self.vchoice.high = !self.low;
                }
            }
            Kind::Weapon => {
                if index < catalog.armoury.weapons.len() {
                    self.weapon = Some(index);
                    self.wchoice = WeaponChoice { high: !self.low, ..WeaponChoice::default() };
                    self.found = Found::default();
                }
            }
            Kind::Ped | Kind::Animal => {
                if let Some(p) = catalog.peds.get(index) {
                    self.ped = Some(index);
                    self.pchoice = assembly::first_choice(p);
                    for (k, slot) in p.slots.iter().enumerate() {
                        self.shading.tints[usize::from(tint::SLOTS) + k.min(tint::COUNT - 1 - usize::from(tint::SLOTS))] = first_colour(slot.slot, k);
                    }
                    self.wear_first_outfit();
                }
            }
        }
        self.pieces.clear();
        self.stale = true;
        self.message.clear();
    }

    /// The index of the entry named `name` of the current kind.
    pub fn find(&self, name: &str) -> Option<usize> {
        let catalog = self.catalog.as_ref()?;
        let names = catalog.names(self.kind);
        names.iter().position(|n| n == name).or_else(|| names.iter().position(|n| n.starts_with(name)))
    }

    /// Picks at random: an entry of the current kind, its parts, colours.
    pub fn random(&mut self, seed: Option<u64>) {
        if let Some(seed) = seed {
            self.dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        }
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let count = catalog.names(self.kind).len();
        if count == 0 {
            return;
        }
        let index = self.dice.below(count);
        self.pick(index);
        match self.kind {
            Kind::Vehicle => {
                let garage = &catalog.garage;
                self.vchoice.rim = Some(self.dice.below(garage.rims.len()));
                self.shading.tints[usize::from(tint::PRIMARY)] = self.dice.colour();
                self.shading.tints[usize::from(tint::SECONDARY)] = self.dice.colour();
            }
            Kind::Weapon => {
                self.shading.tints[usize::from(tint::FINISH)] = self.dice.colour().map(|c| c * 0.5);
                // The fittings are known once the weapon is read: chosen
                // then (`randomize_fittings`).
                self.wchoice.picks.insert("__random".into(), None);
            }
            Kind::Ped | Kind::Animal => {
                let Some(p) = self.ped.and_then(|i| catalog.peds.get(i)) else {
                    return;
                };
                for (k, slot) in p.slots.iter().enumerate() {
                    if self.pchoice[k].is_some() || (!p.animal && self.dice.below(4) == 0 && !slot.drawables.is_empty() && matches!(slot.slot, assembly::Slot::Hat | assembly::Slot::Glasses | assembly::Slot::Outer | assembly::Slot::Neck)) {
                        let d = self.dice.below(slot.drawables.len());
                        let v = self.dice.below(slot.drawables[d].variants.len());
                        self.pchoice[k] = Some((d, v));
                        let at = usize::from(tint::SLOTS) + k.min(tint::COUNT - 1 - usize::from(tint::SLOTS));
                        self.shading.tints[at] = self.dice.colour();
                    }
                }
                self.shading.tints[usize::from(tint::SKIN)] = [0.35 + 0.5 * (self.dice.below(100) as f32 / 100.0), 0.25 + 0.35 * (self.dice.below(100) as f32 / 100.0), 0.18 + 0.3 * (self.dice.below(100) as f32 / 100.0)];
                self.shading.tints[usize::from(tint::HAIR)] = self.dice.colour().map(|c| c * 0.6);
            }
        }
    }

    fn randomize_fittings(&mut self) {
        if self.wchoice.picks.remove("__random").is_none() {
            return;
        }
        for slot in self.found.slots.clone() {
            let options = assembly::candidates(&self.found.fittings, &slot);
            let pick = self.dice.below(options.len() + 1);
            self.wchoice.picks.insert(slot, options.get(pick).copied());
        }
        self.stale = true;
    }

    // ------------------------------------------------------------------
    // Reading

    /// Starts reading the assembly chosen, if it changed and nothing is
    /// being read.
    fn rebuild(&mut self, cx: &Context, ctx: &egui::Context) {
        if !self.stale || self.reading.is_some() {
            return;
        }
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        self.stale = false;
        let animal = self.kind == Kind::Ped && self.ped.and_then(|p| catalog.peds.get(p)).is_some_and(|p| p.animal);
        let kind = if animal { Kind::Animal } else { self.kind };
        let low = self.low;
        type Plan = (Vec<Placed>, Vec<u8>, Option<u32>, Found);
        let plan: Box<dyn FnOnce(&Data) -> Plan + Send> = match kind {
            Kind::Vehicle => {
                let Some(v) = self.vehicle else {
                    return;
                };
                let mut choice = self.vchoice.clone();
                choice.high = !low;
                Box::new(move |data: &Data| {
                    let vehicle = &catalog.garage.vehicles[v];
                    let models = &data.world.index.models;
                    let (placed, radius) = assembly::plan_vehicle(
                        &catalog.garage,
                        vehicle,
                        &choice,
                        |m| skeleton_of(data, m),
                        |m| models.get(m as usize).map(|e| (e.low, e.high)),
                    );
                    (placed, Vec::new(), None, Found { radius, ..Found::default() })
                })
            }
            Kind::Weapon => {
                let Some(w) = self.weapon else {
                    return;
                };
                let mut choice = self.wchoice.clone();
                choice.high = !low;
                choice.picks.remove("__random");
                Box::new(move |data: &Data| {
                    let weapon = &catalog.armoury.weapons[w];
                    let fittings = assembly::fittings(&catalog.armoury, weapon, |m| skeleton_of(data, m).and_then(|s| assembly::anchor(&s)));
                    let (placed, slots) = assembly::plan_weapon(&catalog.armoury, weapon, &fittings, &choice, |m| skeleton_of(data, m));
                    (placed, Vec::new(), None, Found { fittings, slots, ..Found::default() })
                })
            }
            Kind::Ped | Kind::Animal => {
                let Some(p) = self.ped else {
                    return;
                };
                let chosen = self.pchoice.clone();
                let dress = self.dress;
                Box::new(move |_: &Data| {
                    let ped = &catalog.peds[p];
                    let choice = if dress { vg_content::dress::covered(ped, &chosen) } else { chosen };
                    let placed = assembly::plan_ped(ped, &choice);
                    // Each piece's cloth takes its slot's tint.
                    let tints = ped
                        .slots
                        .iter()
                        .enumerate()
                        .zip(&choice)
                        .filter(|(_, c)| c.is_some())
                        .map(|((k, _), _)| tint::SLOTS + k.min(tint::COUNT - 1 - usize::from(tint::SLOTS)) as u8)
                        .collect();
                    (placed, tints, ped.skeleton, Found::default())
                })
            }
        };
        let stance = self.stance;
        let clip = self.clip_asked();
        let face_motion = if kind == Kind::Ped { self.face.request() } else { None };
        let shells_skeleton = match self.kind {
            Kind::Ped => self.ped.and_then(|p| self.catalog.as_ref()?.peds.get(p)?.shells_skeleton),
            _ => None,
        };
        let face = match self.kind {
            Kind::Ped if self.own_face => self.ped.and_then(|p| Some(self.catalog.as_ref()?.peds.get(p)?.face_stand_ins.clone())).unwrap_or_default(),
            _ => Vec::new(),
        };
        // The maps the worn outfit's item states name (the body's own
        // parts are drawn with them, `build::skin_maps`).
        let state_textures = match self.kind {
            Kind::Ped => self.outfit.appearance.as_ref().map(|a| a.state_textures.clone()).unwrap_or_default(),
            _ => Vec::new(),
        };
        let hair = hair::HairRequest {
            grooms: if matches!(kind, Kind::Ped | Kind::Animal) { self.catalog.as_ref().map(|c| c.grooms.clone()).unwrap_or_default() } else { Vec::new() },
            named: self.catalog.as_ref().map(|c| Arc::clone(&c.named)).unwrap_or_default(),
            choice: self.style,
            hidden: self.hidden_layers.clone(),
            curls: self.curls,
            dense: self.dense_strands,
            styles: Arc::clone(&self.hair_styles),
            cache: std::path::PathBuf::from(cx.cache),
            worn_colour: self.outfit.hair_colour_set(),
        };
        let panels = self.vchoice.panels;
        let palette_rows = self.palette_rows.iter().map(|(&k, &rows)| (tint::SLOTS + k.min(tint::COUNT - 1 - usize::from(tint::SLOTS)) as u8, rows)).collect();
        let hidden_extras = self.vchoice.hidden_extras.clone();
        let on_gpu = self.on_gpu.clone();
        let textures_on_gpu: HashSet<u64> = self.view.gpu.lock().map(|g| g.texture_ids().collect()).unwrap_or_default();
        let data = Arc::clone(cx.data);
        if self.view.streamer.is_none() {
            self.view.streamer = Some(crate::gui::view_textures::streamer(Arc::clone(&data), ctx));
        }
        let cache = Arc::clone(&self.cache);
        let (send, result) = std::sync::mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let (placed, slot_tints, skeleton, found) = plan(&data);
            let request = build::Request { kind, placed, low, slot_tints, palette_rows, skeleton, stance, clip, shells_skeleton, face, state_textures, face_motion, hair, panels, hidden_extras, on_gpu, textures_on_gpu };
            let built = build::read(&data, &cache, &request);
            let _ = send.send((built, found));
            ctx2.request_repaint();
        });
        self.reading = Some(result);
    }

    fn poll(&mut self) {
        if let Some(line) = self.exporting.as_ref().and_then(|r| r.try_recv().ok()) {
            self.message = line;
            self.exporting = None;
        }
        let Some(Ok((built, found))) = self.reading.as_ref().map(Receiver::try_recv) else {
            return;
        };
        self.reading = None;
        self.found = found;
        let needed: HashSet<u64> = built.pieces.iter().flat_map(|p| p.subs.iter().map(|s| s.key)).collect();
        if let Ok(mut gpu) = self.view.gpu.lock() {
            let gone: Vec<u64> = self.on_gpu.iter().filter(|k| !needed.contains(k)).copied().collect();
            gpu.evict(gone.iter().copied());
            for k in gone {
                self.on_gpu.remove(&k);
            }
            for (id, decoded) in built.textures {
                decoded.give(&mut gpu, id);
            }
            for (key, model) in built.gpu {
                self.on_gpu.insert(key);
                gpu.add_model(key, model);
            }
        }
        let first = self.pieces.is_empty();
        self.pieces = built.pieces;
        self.skeleton = built.skeleton;
        self.families = built.families;
        self.head_styles = built.styles;
        self.strands = built.strands;
        self.face_built(built.face);
        if first {
            self.started = std::time::Instant::now();
            self.frame();
        }
        if self.kind == Kind::Weapon {
            self.randomize_fittings();
        }
    }

    fn instances(&self) -> Vec<Instance> {
        let turn = self.turn();
        let mut out: Vec<Instance> = self
            .pieces
            .iter()
            .flat_map(|piece| {
                let matrix = assembly::mul(&turn, &piece.placed.matrix);
                piece.subs.iter().map(move |sub| Instance { category: (sub.material % PALETTE.len()) as u8, ..Instance::plain(sub.key, matrix, sub.low, sub.high) })
            })
            .collect();
        // The view draws a model's instances as one run.
        out.sort_by_key(|i| i.model);
        out
    }

    // ------------------------------------------------------------------
    // Drawing

    /// Draws the mode; a line for the status bar.
    pub fn show(&mut self, ui: &mut egui::Ui, cx: &Context, state: &mut State) -> Option<String> {
        let ctx = ui.ctx().clone();
        if !self.catalog_ready(cx, &ctx) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Assembling waits for every model's name and category (the pass over the images).");
            });
            return Some("Assembled: waiting for the models' names.".into());
        }
        self.poll();
        self.clips_tick(cx, &ctx);
        self.speech_tick(cx, &ctx);
        self.network_tick(cx, &ctx);
        self.face_tick(&ctx);
        self.smoke_step(cx, state, &ctx);
        self.rebuild(cx, &ctx);
        self.exhaust_tick(cx, &ctx);
        self.colours_tick(cx, &ctx);
        if let Ok(mut gpu) = self.view.gpu.lock() {
            gpu.shading = self.shading.clone();
            gpu.shading.paint = paint::inputs(self.colours.database.as_deref(), self.colours.resolved.as_ref(), self.colours.built.as_ref(), self.shading.paint.clone());
        }
        if !self.side_open {
            egui::Panel::left("assembled-side-folded").exact_size(30.0).resizable(false).frame(theme::strip_frame()).show(ui, |ui| {
                let tip = format!("Show the list and the controls ({})", kit::shortcut(ui.ctx(), true, "B"));
                if theme::folded_strip(ui, "\u{203a}", kind_plural(self.kind), &tip) {
                    self.side_open = true;
                }
            });
            egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 0, top: 0, bottom: 0 })).show(ui, |ui| self.view_pane(ui));
            return Some(self.status());
        }
        egui::Panel::left("assembled-side").resizable(true).default_size(360.0).size_range(280.0..=640.0).frame(kit::panel_frame()).show(ui, |ui| {
            self.list(ui);
            ui.add_space(kit::GAP);
            egui::ScrollArea::vertical().id_salt("assembled-controls").auto_shrink([false, false]).show(ui, |ui| {
                match self.kind {
                    Kind::Vehicle => self.vehicle_controls(ui),
                    Kind::Weapon => self.weapon_controls(ui),
                    Kind::Ped | Kind::Animal => self.ped_controls(ui),
                }
                self.pieces_list(ui, cx.shaders);
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 0, top: 0, bottom: 0 })).show(ui, |ui| self.view_pane(ui));
        Some(self.status())
    }

    /// The mode's controls in the Models view's toolbar: the kind,
    /// Random, the level of detail, and export (its folder in a pop-up).
    pub fn top_row(&mut self, ui: &mut egui::Ui, cx: &Context, state: &mut State) {
        {
            let mut kind = if self.kind == Kind::Animal { Kind::Ped } else { self.kind };
            let changed = kit::segmented(
                ui,
                &mut kind,
                &[
                    (Kind::Vehicle, "Vehicles", "A vehicle with its wheels and parts"),
                    (Kind::Weapon, "Weapons", "A weapon with its attachments"),
                    (Kind::Ped, "Characters", "A character or an animal from its parts"),
                ],
            );
            if changed {
                self.kind = kind;
                self.pieces.clear();
                self.stale = true;
            }
            if kit::button(ui, kit::glyph::RANDOM, "Random", "A vehicle, weapon or character at random, with random parts and colours").clicked() {
                self.random(None);
            }
            kit::divider(ui);
            let mut low = self.low;
            if kit::segmented(ui, &mut low, &[(false, "High", "The finest level of detail"), (true, "Low", "A coarse level of detail")]) {
                self.low = low;
                self.stale = true;
            }
            kit::divider(ui);
            if kit::export(ui, &mut state.export, "Export .glb", "The assembly as one .glb model, into the folder named") {
                let name = format!("{}.glb", self.current_name().unwrap_or_else(|| "assembly".into()).replace([' ', '(', ')'], ""));
                match state.target(&name) {
                    Ok(out) => self.export_to(cx, out, ui.ctx()),
                    Err(e) => self.message = e,
                }
            }
            if self.reading.is_some() || self.exporting.is_some() {
                ui.spinner();
            }
            if !self.message.is_empty() {
                kit::message(ui, &self.message);
            }
        }
    }

    fn current_name(&self) -> Option<String> {
        let catalog = self.catalog.as_ref()?;
        let index = match self.kind {
            Kind::Vehicle => self.vehicle,
            Kind::Weapon => self.weapon,
            Kind::Ped | Kind::Animal => self.ped,
        }?;
        catalog.names(self.kind).get(index).cloned()
    }

    pub fn placed(&self) -> Vec<Placed> {
        self.pieces.iter().map(|p| p.placed.clone()).collect()
    }

    pub fn export_to(&mut self, cx: &Context, out: std::path::PathBuf, ctx: &egui::Context) {
        if let Err(e) = vg_content::ensure_outside_repo(&out) {
            self.message = e.to_string();
            return;
        }
        let placed = self.placed();
        if placed.is_empty() {
            self.message = "Nothing is assembled.".into();
            return;
        }
        let (data, low) = (Arc::clone(cx.data), self.low);
        let (send, result) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let written = build::merged(&data, &placed, low).and_then(|loaded| {
                crate::world::model_glb(&loaded, data.library.as_ref(), &out).map_err(|e| format!("{e:#}"))?;
                Ok(format!("{} pieces, {} triangles written to {}", placed.len(), kit::thousands(loaded.triangles() as u64), out.display()))
            });
            let _ = send.send(written.unwrap_or_else(|e| format!("Not written: {e}")));
            ctx.request_repaint();
        });
        self.exporting = Some(result);
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let names = catalog.names(self.kind);
        ui.horizontal(|ui| {
            let tip = format!("Fold the list and the controls ({})", kit::shortcut(ui.ctx(), true, "B"));
            if theme::chevron(ui, "\u{2039}", &tip) {
                self.side_open = false;
            }
            kit::search(ui, &mut self.filter, "Filter by name", (ui.available_width() - 64.0).max(120.0));
            kit::figure(ui, &kit::thousands(names.len() as u64)).on_hover_text("In all");
        });
        ui.add_space(4.0);
        let needle = self.filter.to_ascii_lowercase();
        let rows: Vec<usize> = (0..names.len()).filter(|&i| needle.is_empty() || names[i].to_ascii_lowercase().contains(&needle)).collect();
        let current = match self.kind {
            Kind::Vehicle => self.vehicle,
            Kind::Weapon => self.weapon,
            Kind::Ped | Kind::Animal => self.ped,
        };
        let mut picked = None;
        egui::Frame::new().fill(theme::palette().well()).corner_radius(theme::RADIUS_CONTROL + 2).inner_margin(2).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().id_salt("assembled-list").max_height(220.0).auto_shrink([false, true]).show_rows(ui, kit::LIST_ROW, rows.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (k, &i) in rows[range.clone()].iter().enumerate() {
                    if kit::text_row(ui, range.start + k, current == Some(i), &names[i]).clicked() {
                        picked = Some(i);
                    }
                }
            });
        });
        if let Some(i) = picked {
            self.pick(i);
        }
    }

    /// A combo with previous and next buttons over `count` options (and
    /// none, if `none`); whether it changed.
    fn stepper(ui: &mut egui::Ui, id: &str, value: &mut Option<usize>, count: usize, none: bool, label: impl Fn(usize) -> String) -> bool {
        let before = *value;
        ui.horizontal(|ui| {
            let step = |v: Option<usize>, forward: bool| -> Option<usize> {
                let total = count + usize::from(none);
                if total == 0 {
                    return v;
                }
                let at = match v {
                    Some(k) => k + usize::from(none),
                    None => 0,
                };
                let next = if forward { (at + 1) % total } else { (at + total - 1) % total };
                if none { next.checked_sub(1) } else { Some(next) }
            };
            if kit::icon_button(ui, kit::glyph::PREV, "Previous").clicked() {
                *value = step(*value, false);
            }
            let text = value.map_or_else(|| "none".to_owned(), &label);
            let width = (ui.available_width() - kit::ROW - 16.0).clamp(120.0, 260.0);
            egui::ComboBox::from_id_salt(id).selected_text(text).width(width).height(400.0).show_ui(ui, |ui| {
                if none {
                    ui.selectable_value(value, None, "none");
                }
                for k in 0..count {
                    ui.selectable_value(value, Some(k), label(k));
                }
            });
            if kit::icon_button(ui, kit::glyph::NEXT, "Next").clicked() {
                *value = step(*value, true);
            }
        });
        before != *value
    }

    /// The name of what is assembled, as a title, and a note on it.
    fn title(ui: &mut egui::Ui, name: &str, note: &str) {
        ui.add(egui::Label::new(egui::RichText::new(name).family(theme::medium()).size(theme::HEADING).color(theme::palette().text)).wrap());
        kit::note(ui, note);
        ui.add_space(4.0);
    }

    fn vehicle_controls(&mut self, ui: &mut egui::Ui) {
        let (Some(catalog), Some(v)) = (self.catalog.clone(), self.vehicle) else {
            kit::note(ui, "Pick a vehicle from the list");
            return;
        };
        let garage = &catalog.garage;
        let vehicle = &garage.vehicles[v];
        Self::title(ui, &vehicle.name, &format!("A body of {} bones; {} parts by name.", vehicle.bones, vehicle.parts.len()));
        let mut changed = false;
        kit::section(ui, "asm-paint", "Paint and lights", "", true, |ui| {
            self.preset_row(ui);
            ui.horizontal(|ui| {
                let tip = "The paint is in no texture database: its materials name a colour texture none holds (the most named one primary, the rest secondary)";
                kit::colour(ui, &mut self.shading.tints[usize::from(tint::PRIMARY)], "Primary", tip);
                ui.add_space(kit::GAP);
                kit::colour(ui, &mut self.shading.tints[usize::from(tint::SECONDARY)], "Secondary", tip);
            });
            ui.horizontal(|ui| {
                kit::toggle(ui, &mut self.shading.lights, kit::glyph::LIGHT, "Lights on", "The lamps lit (their emissive maps)");
                kit::label(ui, "Dirt");
                ui.add(egui::Slider::new(&mut self.shading.dirt, 0.0..=1.0).fixed_decimals(2)).on_hover_text("How much of the grime map shows");
            });
            ui.horizontal_wrapped(|ui| {
                // Each light by the bone its lamps ride on (`look::vehicle::LampGroup`).
                for group in vg_content::look::vehicle::LampGroup::ALL {
                    let mut on = self.shading.lamps & 1 << group as u32 != 0;
                    if kit::toggle(ui, &mut on, kit::glyph::LIGHT, group.name(), "This light's lamps lit when the lights are on") {
                        let bit = 1 << group as u32;
                        self.shading.lamps = if on { self.shading.lamps | bit } else { self.shading.lamps & !bit };
                    }
                }
            });
        });
        kit::section(ui, "asm-wheels", "Wheels", "", false, |ui| {
            changed |= self.rim_controls(ui, garage);
            kit::label(ui, "Tyre");
            changed |= Self::stepper(ui, "assembled-tyre", &mut self.vchoice.tyre, garage.tyres.len(), true, |k| garage.tyres[k].name.clone());
            let mut radius = self.vchoice.radius.unwrap_or(self.found.radius);
            ui.horizontal(|ui| {
                kit::label(ui, "Radius");
                if ui
                    .add(egui::Slider::new(&mut radius, 0.2..=0.8).suffix(" m").fixed_decimals(2))
                    .on_hover_text("Guessed from the distance between the axles; the tyre's size is in data not read")
                    .changed()
                {
                    self.vchoice.radius = Some(radius);
                    changed = true;
                }
            });
        });
        kit::section(ui, "asm-panels", "Doors and wheels", "", false, |ui| {
            kit::note(ui, "Turns the bones of the doors, bonnet and boot about their hinges, and the front hubs about theirs; each point of the body rides on a bone");
            let panels = &mut self.vchoice.panels;
            for (label, value, range, tip) in [
                ("Doors", &mut panels.doors, 0.0..=75.0, "The side doors swung out"),
                ("Bonnet", &mut panels.bonnet, 0.0..=70.0, "The bonnet lifted"),
                ("Boot", &mut panels.boot, 0.0..=70.0, "The boot lifted"),
                ("Steer", &mut panels.steer, -35.0..=35.0, "The front wheels turned, to the left above 0"),
            ] {
                ui.horizontal(|ui| {
                    kit::label(ui, label);
                    changed |= ui.add(egui::Slider::new(value, range).suffix("°").fixed_decimals(0)).on_hover_text(tip).changed();
                });
            }
        });
        changed |= self.extras(ui);
        changed |= self.vehicle_parts(ui, vehicle);
        if changed {
            self.stale = true;
        }
        self.exhaust_controls(ui);
    }

    /// The rim, from the rims of one family (`uni`, `race`, `street`...,
    /// the word after `rim_`) or of all; whether it changed.
    fn rim_controls(&mut self, ui: &mut egui::Ui, garage: &assembly::Garage) -> bool {
        let mut families: Vec<&str> = garage.rims.iter().map(|r| r.family.as_str()).collect();
        families.sort_unstable();
        families.dedup();
        kit::label(ui, "Rim family");
        let mut family = self.rim_family.as_ref().and_then(|f| families.iter().position(|g| g == f));
        if Self::stepper(ui, "assembled-rim-family", &mut family, families.len(), true, |k| families[k].to_owned()) {
            self.rim_family = family.map(|k| families[k].to_owned());
        }
        let list: Vec<usize> = (0..garage.rims.len()).filter(|&k| self.rim_family.as_ref().is_none_or(|f| garage.rims[k].family == *f)).collect();
        kit::label(ui, "Rim");
        let mut at = self.vchoice.rim.and_then(|r| list.iter().position(|&k| k == r));
        let changed = Self::stepper(ui, "assembled-rim", &mut at, list.len(), true, |k| garage.rims[list[k]].name.clone());
        if changed {
            self.vchoice.rim = at.map(|k| list[k]);
        }
        changed
    }

    /// The body's optional fittings its skeleton has, each with an eye;
    /// whether one changed.
    fn extras(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(body) = self.pieces.iter().find(|p| p.placed.role == assembly::Role::Body).and_then(|p| p.skeleton.as_ref()) else {
            return false;
        };
        let present: Vec<&str> = vg_content::rigid::EXTRAS.iter().map(|(name, _)| *name).filter(|name| !vg_content::rigid::extra_bones(body, name).is_empty()).collect();
        if present.is_empty() {
            return false;
        }
        let mut changed = false;
        kit::section(ui, "asm-extras", "Fittings", &kit::thousands(present.len() as u64), false, |ui| {
            kit::note(ui, "Fittings on the body, by their bones' names; hidden, the body's points on them are left out");
            for name in present {
                let mut on = !self.vchoice.hidden_extras.iter().any(|h| h == name);
                ui.horizontal(|ui| {
                    if kit::eye(ui, &mut on, "Show or hide these fittings") {
                        if on {
                            self.vchoice.hidden_extras.retain(|h| h != name);
                        } else {
                            self.vchoice.hidden_extras.push(name.to_owned());
                        }
                        changed = true;
                    }
                    ui.label(name);
                });
            }
        });
        changed
    }

    /// A vehicle's parts by slot, each with an eye; whether one changed.
    /// Of a livery, or of one panel's damaged versions, one at a time.
    fn vehicle_parts(&mut self, ui: &mut egui::Ui, vehicle: &assembly::Vehicle) -> bool {
        let mut changed = false;
        let mut by_slot: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (k, p) in vehicle.parts.iter().enumerate() {
            by_slot.entry(p.slot.as_str()).or_default().push(k);
        }
        kit::section(ui, "asm-parts", "Parts", &kit::thousands(vehicle.parts.len() as u64), false, |ui| {
            kit::note(ui, "Placed at their slot's bone where its name is known; else in the body's space, a guess");
            for (slot, parts) in by_slot {
                let on_count = parts.iter().filter(|k| self.vchoice.parts.contains(k)).count();
                kit::section(ui, &format!("asm-slot-{slot}"), slot, &format!("{on_count} / {}", parts.len()), false, |ui| {
                    for k in parts {
                        let mut on = self.vchoice.parts.contains(&k);
                        ui.horizontal(|ui| {
                            if kit::eye(ui, &mut on, "Show or hide this part") {
                                self.show_part(vehicle, k, on);
                                changed = true;
                            }
                            ui.label(&vehicle.parts[k].name);
                        });
                    }
                });
            }
        });
        changed
    }

    /// Part `k` of `vehicle` shown or hidden; shown, the others it
    /// excludes ([`assembly::VehiclePart::exclusive`]) go.
    fn show_part(&mut self, vehicle: &assembly::Vehicle, k: usize, on: bool) {
        self.vchoice.parts.retain(|&p| p != k);
        if on {
            if let Some(group) = vehicle.parts[k].exclusive() {
                self.vchoice.parts.retain(|&p| vehicle.parts[p].exclusive().as_ref() != Some(&group));
            }
            self.vchoice.parts.push(k);
        }
    }

    fn weapon_controls(&mut self, ui: &mut egui::Ui) {
        let (Some(catalog), Some(w)) = (self.catalog.clone(), self.weapon) else {
            kit::note(ui, "Pick a weapon from the list");
            return;
        };
        let armoury = &catalog.armoury;
        let weapon = &armoury.weapons[w];
        Self::title(ui, &weapon.name, &format!("{} attachments of its own, {} shared; each joins where its AAP bone meets a WAP bone of the same slot.", weapon.parts.len(), armoury.shared.len()));
        kit::section(ui, "asm-finish", "Finish", "", true, |ui| {
            ui.horizontal(|ui| {
                kit::colour(ui, &mut self.shading.tints[usize::from(tint::FINISH)], "Finish", "The finish's colour (a material's value, not read)");
                ui.add_space(kit::GAP);
                kit::toggle(ui, &mut self.shading.lights, kit::glyph::LIGHT, "Sights lit", "The sights' emissive maps lit");
            });
        });
        let mut changed = false;
        let slots = self.found.slots.clone();
        kit::section(ui, "asm-fittings", "Attachments", &kit::thousands(slots.len() as u64), false, |ui| {
            for slot in slots {
                let options = assembly::candidates(&self.found.fittings, &slot);
                let current = match self.wchoice.picks.get(&slot) {
                    Some(p) => *p,
                    None => options.iter().copied().find(|f| matches!(f, Fitting::Own(_))),
                };
                let mut at = current.and_then(|c| options.iter().position(|&o| o == c));
                kit::label(ui, &slot);
                if Self::stepper(ui, &format!("assembled-fit-{slot}"), &mut at, options.len(), true, |k| armoury.fitting(weapon, options[k]).name.clone()) {
                    self.wchoice.picks.insert(slot.clone(), at.map(|k| options[k]));
                    changed = true;
                }
            }
        });
        if changed {
            self.stale = true;
        }
    }

    fn ped_controls(&mut self, ui: &mut egui::Ui) {
        let (Some(catalog), Some(p)) = (self.catalog.clone(), self.ped) else {
            kit::note(ui, "Pick a character or an animal from the list");
            return;
        };
        let ped = &catalog.peds[p];
        Self::title(
            ui,
            &ped.name,
            if ped.animal {
                "An animal: its parts by name (body, head, eyes, fur, ...), all on its base's skeleton."
            } else {
                "A body type's parts (or a named character's, with the body type's for the rest), skinned to one skeleton. Slots by the garment word of the names: a guess."
            },
        );
        if !ped.animal {
            kit::section(ui, "asm-outfit", "Outfit", &kit::thousands(catalog.outfits.offered(p).len() as u64), true, |ui| self.outfit_controls(ui));
        }
        kit::section(ui, "asm-tints", if ped.animal { "Fur" } else { "Skin and hair" }, "", false, |ui| {
            ui.horizontal(|ui| {
                if !ped.animal {
                    kit::colour(ui, &mut self.shading.tints[usize::from(tint::SKIN)], "Skin", "The skin tone, a tint only where a skin has no colour texture");
                    ui.add_space(kit::GAP);
                }
                kit::colour(ui, &mut self.shading.tints[usize::from(tint::HAIR)], if ped.animal { "Fur" } else { "Hair" }, "The hair's (or fur's) tint");
            });
            self.stance_controls(ui, ped.animal);
            if !ped.animal {
                self.person_controls(ui);
            }
        });
        let mut changed = false;
        kit::section(ui, "asm-slots", "Parts by slot", &kit::thousands(ped.slots.len() as u64), false, |ui| {
            for (k, slot) in ped.slots.iter().enumerate() {
                changed |= self.slot_row(ui, k, slot, ped.animal);
            }
        });
        if changed {
            self.stale = true;
        }
    }

    /// The stance: a person's relaxed or bind pose, an animal's bind pose,
    /// or an idle clip.
    fn stance_controls(&mut self, ui: &mut egui::Ui, animal: bool) {
        ui.horizontal(|ui| {
            kit::label(ui, "Stance");
            let relaxed = (Stance::Relaxed, "Relaxed", "Standing at ease: arms down at the sides, elbows and knees a little bent (the parts skinned to the posed skeleton)");
            let bind = (Stance::Bind, "Bind pose", "As the parts are stored: the skeleton's bind pose");
            let options: &[(Stance, &str, &str)] = if animal { &[bind] } else { &[relaxed, bind] };
            if kit::segmented(ui, &mut self.stance, options) {
                self.stance_by_hand = true;
                self.stale = true;
            }
        });
        self.clip_picker(ui);
    }

    /// A person's strands and dress.
    fn person_controls(&mut self, ui: &mut egui::Ui) {
        self.face_controls(ui);
        self.strands_row(ui);
        if kit::toggle(ui, &mut self.own_face, "", "Own face picture", "A named cutscene character's head painted from the picture of its face its low-detail head (`legacyheadcs`) carries: its brows, eyes, lips and skin, in place of the picked tone") {
            self.stale = true;
        }
        if kit::toggle(ui, &mut self.dress, "", "Hide skin under clothes", "The upper and lower body take the cut named for the garment over them (a t-shirt's, trousers'), so skin a garment hides is not drawn; long trousers over shoes hide the legs whole") {
            self.stale = true;
        }
    }

    /// The row of slot `k`'s tint palette, picked in place of the
    /// catalogue's (a layered garment's colour is read from its palette).
    fn palette_row(&mut self, ui: &mut egui::Ui, k: usize) -> bool {
        let mut row = self.palette_rows.get(&k).map_or(-1, |r| i32::from(r[0]));
        let picker = egui::DragValue::new(&mut row).range(-1..=255).custom_formatter(|v, _| if v < 0.0 { "no row".to_owned() } else { format!("row {v}") });
        let response = ui.add(picker).on_hover_text("The row of the garment's tint palette its colour is read from (a layered garment's colour texture says where in the row), in place of the catalogue's; \"no row\" keeps the catalogue's");
        if !response.changed() {
            return false;
        }
        match u8::try_from(row) {
            Ok(row) => self.palette_rows.insert(k, [row, u8::MAX, u8::MAX]),
            Err(_) => self.palette_rows.remove(&k),
        };
        true
    }

    /// A character's slot: its name and colour, the drawable and its
    /// variant. Whether the choice changed.
    fn slot_row(&mut self, ui: &mut egui::Ui, k: usize, slot: &assembly::PedSlot, animal: bool) -> bool {
        let tint_at = usize::from(tint::SLOTS) + k.min(tint::COUNT - 1 - usize::from(tint::SLOTS));
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&slot.label).strong());
            ui.label(egui::RichText::new(slot.drawables.len().to_string()).color(theme::palette().dim).size(11.5));
            if !animal {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.color_edit_button_rgb(&mut self.shading.tints[tint_at]).on_hover_text("The colour of this slot's cloth where no palette row is picked");
                    changed |= self.palette_row(ui, k);
                });
            }
        });
        let mut drawable = self.pchoice[k].map(|(d, _)| d);
        if Self::stepper(ui, &format!("assembled-slot-{k}"), &mut drawable, slot.drawables.len(), true, |d| slot.drawables[d].label.clone()) {
            self.pchoice[k] = drawable.map(|d| (d, 0));
            changed = true;
        }
        if let Some((d, v)) = self.pchoice[k]
            && slot.drawables[d].variants.len() > 1
        {
            let variants = &slot.drawables[d].variants;
            let mut variant = Some(v);
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                kit::label(ui, "variant");
            });
            ui.indent(("assembled-variant", k), |ui| {
                if Self::stepper(ui, &format!("assembled-variant-{k}"), &mut variant, variants.len(), false, |i| variants[i].0.clone()) {
                    self.pchoice[k] = Some((d, variant.unwrap_or(0)));
                    changed = true;
                }
            });
        }
        ui.add_space(4.0);
        changed
    }

    /// The pieces shown: each one's name, what it is, its meshes'
    /// shaders and the family each is shaded as.
    fn pieces_list(&self, ui: &mut egui::Ui, shaders: &HashMap<u32, String>) {
        let p = theme::palette();
        kit::section(ui, "asm-pieces", "Pieces", &kit::thousands(self.pieces.len() as u64), false, |ui| {
            for piece in &self.pieces {
                let role = match &piece.placed.role {
                    assembly::Role::Body => "body".to_owned(),
                    assembly::Role::Wheel => "rim".to_owned(),
                    assembly::Role::Tyre => "tyre".to_owned(),
                    assembly::Role::Part(p) => p.clone(),
                };
                let name = piece.name.clone().unwrap_or_else(|| format!("model {}", piece.placed.model));
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(role).color(p.muted).size(theme::SMALL));
                    ui.label(name);
                    if piece.unread > 0 {
                        ui.label(egui::RichText::new(format!("{} unread", piece.unread)).color(p.dim).size(11.5));
                    }
                });
                let mut seen: Vec<(u32, Family)> = piece.subs.iter().map(|s| (s.shader, s.family)).collect();
                seen.sort_by_key(|&(h, f)| (f, h));
                seen.dedup();
                for (shader, family) in seen {
                    let name = shaders.get(&shader).cloned().unwrap_or_else(|| format!("{shader:08x}"));
                    ui.horizontal(|ui| {
                        ui.add_space(18.0);
                        ui.label(egui::RichText::new(name).monospace().size(11.5).color(p.muted));
                        ui.label(egui::RichText::new(format!("\u{2192} {}", family.name())).size(11.5).color(p.dim));
                    });
                }
            }
        });
    }

    /// The 3D view with its floating toolbar over the bottom-left corner.
    fn view_pane(&mut self, ui: &mut egui::Ui) {
        let instances = self.instances();
        let response = self.view.show(ui, &instances);
        if self.bones {
            let turn = self.turn();
            let mut skeletons: Vec<(&vg_content::skeleton::Skeleton, Matrix)> = Vec::new();
            match (&self.skeleton, self.kind) {
                (Some(s), _) => skeletons.push((s, turn)),
                (None, Kind::Vehicle) => {
                    if let Some(body) = self.pieces.iter().find(|p| p.placed.role == assembly::Role::Body)
                        && let Some(s) = &body.skeleton
                    {
                        skeletons.push((s, assembly::mul(&turn, &body.placed.matrix)));
                    }
                }
                _ => skeletons.extend(self.pieces.iter().filter_map(|p| Some((p.skeleton.as_ref()?, assembly::mul(&turn, &p.placed.matrix))))),
            }
            super::bones::draw(&self.view, ui, response.rect, &skeletons);
        }
        if self.turntable {
            ui.ctx().request_repaint();
        }
        kit::floating_toolbar(ui, "assembled-view", response.rect, egui::Align2::LEFT_BOTTOM, |ui| {
            self.view.controls(ui);
            kit::divider(ui);
            kit::toggle(ui, &mut self.bones, kit::glyph::BONES, "", "Bones: the skeleton (a vehicle's body, a weapon's pieces, a character's whole skeleton)");
            kit::toggle(ui, &mut self.turntable, kit::glyph::TURN, "", "Turntable: turn the assembly slowly about its middle");
            if kit::icon_button(ui, kit::glyph::FRAME, "Frame the assembly: look at it whole").clicked() {
                self.frame();
            }
            kit::overflow(ui, "More: shading, rays, the sun, the backdrop", |ui| self.view.more_controls(ui));
        });
    }

    fn status(&self) -> String {
        let triangles: usize = self.pieces.iter().flat_map(|p| &p.subs).map(|s| s.triangles).sum();
        let mut families: Vec<(Family, usize)> = self.families.iter().map(|(f, n)| (*f, *n)).collect();
        families.sort();
        let families = families.iter().map(|(f, n)| format!("{} {n}", f.name())).collect::<Vec<_>>().join(", ");
        let cache = self.cache.lock().map_or(0, |c| c.bytes()) >> 20;
        let gpu = super::gpu_textures(&self.view.gpu);
        let (pieces, triangles) = (kit::thousands(self.pieces.len() as u64), kit::thousands(triangles as u64));
        format!("Assembled: {pieces} pieces, {triangles} triangles; meshes by family: {families}; textures cached {cache} MiB. {gpu}")
    }
}

/// What a kind's list is called (the folded rail's name).
fn kind_plural(kind: Kind) -> &'static str {
    match kind {
        Kind::Vehicle => "Vehicles",
        Kind::Weapon => "Weapons",
        Kind::Ped | Kind::Animal => "Characters",
    }
}

fn skeleton_of(data: &Data, model: u32) -> Option<vg_content::skeleton::Skeleton> {
    let entry = data.world.index.models.get(model as usize)?;
    let archive = data.archives.get(usize::from(entry.archive))?;
    let system = vg_content::image::load_system(archive.file.bytes(), &archive.items, entry.item as usize).ok()??;
    vg_content::skeleton::read(&system, entry.at as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_turned_stays_about_its_points() {
        let m = turned(std::f32::consts::FRAC_PI_2, [0.0; 3]);
        let (lo, hi) = placed_box(&m, [0.0, 0.0, 0.0], [2.0, 1.0, 1.0]);
        let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5);
        assert!(close(lo, [-1.0, 0.0, 0.0]) && close(hi, [0.0, 2.0, 1.0]), "{lo:?} {hi:?}");
    }

    #[test]
    fn dice_stay_in_range_and_repeat_from_a_seed() {
        let mut a = Dice(7);
        let mut b = Dice(7);
        for _ in 0..100 {
            let n = a.below(5);
            assert!(n < 5);
            assert_eq!(n, b.below(5));
        }
        assert_eq!(a.below(0), 0);
        assert!(a.colour().iter().all(|c| (0.0..1.0).contains(c)));
    }

    #[test]
    fn an_empty_assembly_shows_nothing() {
        let a = Assembled::new();
        assert!(a.instances().is_empty() && a.bounds().is_none() && !a.settled());
    }
}

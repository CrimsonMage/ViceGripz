//! The Models view's **Assembled** mode: a vehicle with its wheels and
//! parts, a weapon with its attachments, a character or an animal from
//! its parts (`vg_content::assembly` says what joins them and how
//! firm each rule is). Paint, a garment's colours, a skin's tone and a
//! weapon's finish are in data not read, so they are colours picked
//! here; textures are drawn wherever a database holds them.

mod build;
mod smoke;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use eframe::egui;
use vg_content::assembly::{self, Armoury, Entry, Fitting, Garage, Matrix, Ped, PedChoice, Placed, VehicleChoice, WeaponChoice};
use vg_content::catalogue::{Category, Facts};
use vg_content::look::{Family, tint};
use vg_content::model::Root;

use super::super::gpu::Shading;
use super::super::state::State;
use super::super::view3d::{Instance, View3d};
use super::super::world::Data;
use build::Kind;

/// Backgrounds to choose from (as the pane's).
const BACKGROUNDS: [(&str, [u8; 3]); 4] = [("sky", [150, 185, 225]), ("grey", [64, 64, 68]), ("black", [0, 0, 0]), ("white", [235, 235, 235])];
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

/// Every vehicle, weapon and character the names put together.
pub struct Catalog {
    pub garage: Garage,
    pub armoury: Armoury,
    pub peds: Vec<Ped>,
}

impl Catalog {
    /// Groups the models by the names their images state; characters
    /// among the people's, animals' and unknown models.
    pub fn new(data: &Data, facts: &[Option<Facts>], categories: &[Category]) -> Catalog {
        let models = &data.world.index.models;
        let entry = |n: usize| -> Option<Entry<'_>> {
            let f = facts.get(n)?.as_ref()?;
            Some(Entry { model: n as u32, name: f.name.as_deref()?, bones: f.bones, fragment: models[n].root == Root::Fragment })
        };
        let all: Vec<Entry> = (0..models.len()).filter_map(entry).collect();
        let people: Vec<Entry> = all
            .iter()
            .copied()
            .filter(|e| matches!(categories.get(e.model as usize), Some(Category::Human | Category::Animal | Category::Unknown)))
            .collect();
        Catalog { garage: assembly::garage(&all), armoury: assembly::armoury(&all), peds: assembly::peds(&people) }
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
    pub weapon: Option<usize>,
    pub wchoice: WeaponChoice,
    pub ped: Option<usize>,
    pub pchoice: PedChoice,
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
    pub bones: bool,
    pub turntable: bool,
    pub background: usize,
    started: std::time::Instant,
    exporting: Option<Receiver<String>>,
    message: String,
    dice: Dice,
    /// Steps of the self-test, done one at a time once idle.
    pub smoke: Vec<String>,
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
            weapon: None,
            wchoice: WeaponChoice { high: true, ..WeaponChoice::default() },
            ped: None,
            pchoice: Vec::new(),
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
            bones: false,
            turntable: false,
            background: 1,
            started: std::time::Instant::now(),
            exporting: None,
            message: String::new(),
            dice: Dice(0x9e37_79b9_7f4a_7c15),
            smoke: Vec::new(),
        }
    }

    /// Nothing is being read, exported or uploaded, and no step is left.
    pub fn settled(&self) -> bool {
        let uploaded = self.view.gpu.lock().is_ok_and(|gpu| gpu.settled());
        self.catalog.is_some() && self.reading.is_none() && !self.stale && self.exporting.is_none() && uploaded && self.smoke.is_empty()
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
            let (data, facts, categories) = (Arc::clone(cx.data), cx.facts.to_vec(), categories.to_vec());
            let (send, receive) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = send.send(Catalog::new(&data, &facts, &categories));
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
                    for (k, _) in p.slots.iter().enumerate() {
                        self.shading.tints[usize::from(tint::SLOTS) + k.min(tint::COUNT - 1 - usize::from(tint::SLOTS))] = GARMENTS[k % GARMENTS.len()];
                    }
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
                let choice = self.pchoice.clone();
                Box::new(move |_: &Data| {
                    let ped = &catalog.peds[p];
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
        let on_gpu = self.on_gpu.clone();
        let textures_on_gpu: HashSet<u64> = self.view.gpu.lock().map(|g| g.texture_ids().collect()).unwrap_or_default();
        let data = Arc::clone(cx.data);
        let cache = Arc::clone(&self.cache);
        let (send, result) = std::sync::mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let (placed, slot_tints, skeleton, found) = plan(&data);
            let request = build::Request { kind, placed, low, slot_tints, skeleton, on_gpu, textures_on_gpu };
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
            for (id, image) in built.textures {
                gpu.add_texture(id, image);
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
        self.smoke_step(cx, state, &ctx);
        self.rebuild(cx, &ctx);
        if let Ok(mut gpu) = self.view.gpu.lock() {
            gpu.shading = self.shading.clone();
        }
        self.top_row(ui, cx, state);
        egui::Panel::left("assembled-side").resizable(true).default_size(420.0).show(ui, |ui| {
            self.list(ui);
            ui.separator();
            egui::ScrollArea::vertical().id_salt("assembled-controls").show(ui, |ui| {
                match self.kind {
                    Kind::Vehicle => self.vehicle_controls(ui),
                    Kind::Weapon => self.weapon_controls(ui),
                    Kind::Ped | Kind::Animal => self.ped_controls(ui),
                }
                ui.separator();
                self.pieces_list(ui, cx.shaders);
            });
        });
        egui::CentralPanel::default().show(ui, |ui| self.view_pane(ui));
        Some(self.status())
    }

    fn top_row(&mut self, ui: &mut egui::Ui, cx: &Context, state: &mut State) {
        ui.horizontal_wrapped(|ui| {
            for (kind, label) in [(Kind::Vehicle, "Vehicles"), (Kind::Weapon, "Weapons"), (Kind::Ped, "Characters and animals")] {
                if ui.selectable_label(self.kind == kind, label).clicked() && self.kind != kind {
                    self.kind = kind;
                    self.pieces.clear();
                    self.stale = true;
                }
            }
            ui.separator();
            if ui.button("Random").on_hover_text("A vehicle, weapon or character at random, with random parts and colours").clicked() {
                self.random(None);
            }
            let before = self.low;
            egui::ComboBox::from_id_salt("assembled-lod").selected_text(if self.low { "LOD: low" } else { "LOD: high" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.low, false, "high");
                ui.selectable_value(&mut self.low, true, "low");
            });
            if before != self.low {
                self.stale = true;
            }
            ui.separator();
            let glb = ui.button("Export .glb").on_hover_text("The assembly as one model, into the folder named").clicked();
            ui.add(egui::TextEdit::singleline(&mut state.export).desired_width(200.0));
            if glb {
                let name = format!("{}.glb", self.current_name().unwrap_or_else(|| "assembly".into()).replace([' ', '(', ')'], ""));
                match state.target(&name) {
                    Ok(out) => self.export_to(cx, out, ui.ctx()),
                    Err(e) => self.message = e,
                }
            }
            if self.reading.is_some() || self.exporting.is_some() {
                ui.spinner();
            }
            ui.label(&self.message);
        });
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
                Ok(format!("{} pieces, {} triangles written to {}", placed.len(), loaded.triangles(), out.display()))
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
            ui.label("Filter");
            ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(180.0));
            ui.weak(format!("{} in all", names.len()));
        });
        let needle = self.filter.to_ascii_lowercase();
        let rows: Vec<usize> = (0..names.len()).filter(|&i| needle.is_empty() || names[i].to_ascii_lowercase().contains(&needle)).collect();
        let current = match self.kind {
            Kind::Vehicle => self.vehicle,
            Kind::Weapon => self.weapon,
            Kind::Ped | Kind::Animal => self.ped,
        };
        let height = ui.text_style_height(&egui::TextStyle::Body);
        let mut picked = None;
        egui::ScrollArea::vertical().id_salt("assembled-list").max_height(220.0).auto_shrink([false, true]).show_rows(ui, height, rows.len(), |ui, range| {
            for &i in &rows[range] {
                if ui.selectable_label(current == Some(i), &names[i]).clicked() {
                    picked = Some(i);
                }
            }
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
            if ui.small_button("<").clicked() {
                *value = step(*value, false);
            }
            if ui.small_button(">").clicked() {
                *value = step(*value, true);
            }
            let text = value.map_or_else(|| "none".to_owned(), &label);
            egui::ComboBox::from_id_salt(id).selected_text(text).width(220.0).height(400.0).show_ui(ui, |ui| {
                if none {
                    ui.selectable_value(value, None, "none");
                }
                for k in 0..count {
                    ui.selectable_value(value, Some(k), label(k));
                }
            });
        });
        before != *value
    }

    fn vehicle_controls(&mut self, ui: &mut egui::Ui) {
        let (Some(catalog), Some(v)) = (self.catalog.clone(), self.vehicle) else {
            ui.weak("Pick a vehicle.");
            return;
        };
        let garage = &catalog.garage;
        let vehicle = &garage.vehicles[v];
        ui.strong(&vehicle.name);
        ui.weak(format!("A body of {} bones; {} parts by name.", vehicle.bones, vehicle.parts.len()));
        ui.horizontal(|ui| {
            ui.label("Paint");
            ui.color_edit_button_rgb(&mut self.shading.tints[usize::from(tint::PRIMARY)]);
            ui.label("second");
            ui.color_edit_button_rgb(&mut self.shading.tints[usize::from(tint::SECONDARY)]);
        })
        .response
        .on_hover_text("The paint is in no texture database: its materials name a colour texture none holds (the most named one primary, the rest secondary).");
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.shading.lights, "Lights on");
            ui.add(egui::Slider::new(&mut self.shading.dirt, 0.0..=1.0).text("dirt"));
        });
        let mut changed = false;
        ui.label("Rim");
        changed |= Self::stepper(ui, "assembled-rim", &mut self.vchoice.rim, garage.rims.len(), true, |k| garage.rims[k].name.clone());
        ui.label("Tyre");
        changed |= Self::stepper(ui, "assembled-tyre", &mut self.vchoice.tyre, garage.tyres.len(), true, |k| garage.tyres[k].name.clone());
        let mut radius = self.vchoice.radius.unwrap_or(self.found.radius);
        if ui
            .add(egui::Slider::new(&mut radius, 0.2..=0.8).text("wheel radius (m)"))
            .on_hover_text("Guessed from the distance between the axles; the tyre's size is in data not read.")
            .changed()
        {
            self.vchoice.radius = Some(radius);
            changed = true;
        }
        ui.separator();
        ui.label("Parts (placed at their slot's bone where one is known by name, else in the body's space: a guess)");
        let mut by_slot: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (k, p) in vehicle.parts.iter().enumerate() {
            by_slot.entry(p.slot.as_str()).or_default().push(k);
        }
        for (slot, parts) in by_slot {
            egui::CollapsingHeader::new(format!("{slot} ({})", parts.len())).id_salt(("assembled-slot", slot)).show(ui, |ui| {
                for k in parts {
                    let mut on = self.vchoice.parts.contains(&k);
                    if ui.checkbox(&mut on, &vehicle.parts[k].name).changed() {
                        if on {
                            self.vchoice.parts.push(k);
                        } else {
                            self.vchoice.parts.retain(|&p| p != k);
                        }
                        changed = true;
                    }
                }
            });
        }
        if changed {
            self.stale = true;
        }
    }

    fn weapon_controls(&mut self, ui: &mut egui::Ui) {
        let (Some(catalog), Some(w)) = (self.catalog.clone(), self.weapon) else {
            ui.weak("Pick a weapon.");
            return;
        };
        let armoury = &catalog.armoury;
        let weapon = &armoury.weapons[w];
        ui.strong(&weapon.name);
        ui.weak(format!("{} attachments of its own, {} shared; each joins where its AAP bone meets a WAP bone of the same slot.", weapon.parts.len(), armoury.shared.len()));
        ui.horizontal(|ui| {
            ui.label("Finish");
            ui.color_edit_button_rgb(&mut self.shading.tints[usize::from(tint::FINISH)]);
            ui.checkbox(&mut self.shading.lights, "Sights lit");
        });
        let mut changed = false;
        for slot in self.found.slots.clone() {
            let options = assembly::candidates(&self.found.fittings, &slot);
            let current = match self.wchoice.picks.get(&slot) {
                Some(p) => *p,
                None => options.iter().copied().find(|f| matches!(f, Fitting::Own(_))),
            };
            let mut at = current.and_then(|c| options.iter().position(|&o| o == c));
            ui.label(&slot);
            if Self::stepper(ui, &format!("assembled-fit-{slot}"), &mut at, options.len(), true, |k| armoury.fitting(weapon, options[k]).name.clone()) {
                self.wchoice.picks.insert(slot.clone(), at.map(|k| options[k]));
                changed = true;
            }
        }
        if changed {
            self.stale = true;
        }
    }

    fn ped_controls(&mut self, ui: &mut egui::Ui) {
        let (Some(catalog), Some(p)) = (self.catalog.clone(), self.ped) else {
            ui.weak("Pick a character or an animal.");
            return;
        };
        let ped = &catalog.peds[p];
        ui.strong(&ped.name);
        ui.weak(if ped.animal {
            "An animal: its parts by name (body, head, eyes, fur, ...), all on its base's skeleton."
        } else {
            "A body type's parts (or a named character's, with the body type's for the rest), skinned to one skeleton and drawn in its bind pose. Slots by the garment word of the names: a guess."
        });
        ui.horizontal(|ui| {
            if ped.animal {
                ui.label("Fur");
            } else {
                ui.label("Skin");
                ui.color_edit_button_rgb(&mut self.shading.tints[usize::from(tint::SKIN)]);
                ui.label("hair");
            }
            ui.color_edit_button_rgb(&mut self.shading.tints[usize::from(tint::HAIR)]);
        })
        .response
        .on_hover_text("The skin tone where a skin has no colour texture; the hair's tint (the hair drawables are stand-ins of a few triangles: the title draws hair from another resource).");
        let mut changed = false;
        for (k, slot) in ped.slots.iter().enumerate() {
            let tint_at = usize::from(tint::SLOTS) + k.min(tint::COUNT - 1 - usize::from(tint::SLOTS));
            ui.horizontal(|ui| {
                ui.label(format!("{} ({})", slot.label, slot.drawables.len()));
                if !ped.animal {
                    ui.color_edit_button_rgb(&mut self.shading.tints[tint_at]).on_hover_text("The colour of this slot's cloth (its colours are a material's values, not read)");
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
                ui.indent(("assembled-variant", k), |ui| {
                    if Self::stepper(ui, &format!("assembled-variant-{k}"), &mut variant, variants.len(), false, |i| variants[i].0.clone()) {
                        self.pchoice[k] = Some((d, variant.unwrap_or(0)));
                        changed = true;
                    }
                });
            }
        }
        if changed {
            self.stale = true;
        }
    }

    /// The pieces shown: each one's name, what it is, its meshes'
    /// shaders and the family each is shaded as.
    fn pieces_list(&self, ui: &mut egui::Ui, shaders: &HashMap<u32, String>) {
        egui::CollapsingHeader::new(format!("Pieces ({})", self.pieces.len())).id_salt("assembled-pieces").show(ui, |ui| {
            for piece in &self.pieces {
                let role = match &piece.placed.role {
                    assembly::Role::Body => "body".to_owned(),
                    assembly::Role::Wheel => "rim".to_owned(),
                    assembly::Role::Tyre => "tyre".to_owned(),
                    assembly::Role::Part(p) => p.clone(),
                };
                let name = piece.name.clone().unwrap_or_else(|| format!("model {}", piece.placed.model));
                let unread = if piece.unread > 0 { format!(", {} unread", piece.unread) } else { String::new() };
                ui.label(format!("{role}: {name}{unread}"));
                let mut seen: Vec<(u32, Family)> = piece.subs.iter().map(|s| (s.shader, s.family)).collect();
                seen.sort_by_key(|&(h, f)| (f, h));
                seen.dedup();
                for (shader, family) in seen {
                    let name = shaders.get(&shader).cloned().unwrap_or_else(|| format!("{shader:08x}"));
                    ui.weak(format!("    {name} → {}", family.name()));
                }
            }
        });
    }

    fn view_pane(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            self.view.controls(ui);
            ui.checkbox(&mut self.view.flat, "Flat colours");
            ui.separator();
            ui.checkbox(&mut self.bones, "Bones").on_hover_text("The skeleton: a vehicle's body, a weapon's pieces, a character's whole skeleton");
            ui.checkbox(&mut self.turntable, "Turntable");
            egui::ComboBox::from_id_salt("assembled-bg").selected_text(BACKGROUNDS[self.background].0).show_ui(ui, |ui| {
                for (n, (name, _)) in BACKGROUNDS.iter().enumerate() {
                    ui.selectable_value(&mut self.background, n, *name);
                }
            });
            if ui.button("Frame").clicked() {
                self.frame();
            }
        });
        let [r, g, b] = BACKGROUNDS[self.background].1;
        self.view.background = Some(egui::Color32::from_rgb(r, g, b));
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
    }

    fn status(&self) -> String {
        let triangles: usize = self.pieces.iter().flat_map(|p| &p.subs).map(|s| s.triangles).sum();
        let mut families: Vec<(Family, usize)> = self.families.iter().map(|(f, n)| (*f, *n)).collect();
        families.sort();
        let families = families.iter().map(|(f, n)| format!("{} {n}", f.name())).collect::<Vec<_>>().join(", ");
        let cache = self.cache.lock().map_or(0, |c| c.bytes()) >> 20;
        format!("Assembled: {} pieces, {triangles} triangles; meshes by family: {families}; textures cached {cache} MiB.", self.pieces.len())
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

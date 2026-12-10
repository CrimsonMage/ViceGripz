//! A character's face in motion: the title's facial clips played through
//! the title's face rig programs (`vg_content::anim::rig`).
//!
//! What moves a face, from the data (`docs/vicegripz.md`, *Faces in
//! motion*): a face clip (`face@face_human@<who>@moods@base`, ...) animates
//! some ninety facial controls, never bones; the rig programs
//! `.../facial/LOD0_Face_Shapes_<Sex>` and `.../LOD3_Face_Shapes_<Sex>`
//! turn those controls into the turns and places of the face rig's
//! `FB_Retargeting_*` bones (jaw, lips, cheeks, nose, brows, lids). The
//! title's coarser heads are skinned to those bones; its detailed head
//! moves by a learned shape model instead (data not read). So the
//! detailed head either takes the coarser head's skin where that moves
//! (`Route::Carried`, a derived skin: `vg_content::face::carry_skin`) or
//! the coarser head is drawn in its place (`Route::Coarse`); the eye cap
//! takes the coarser head's skin either way.
//!
//! The relaxed face is the character's own `normal` mood (its named face
//! set, else the generic one of its sex), played over time. Blinks are as
//! the title's facial layering says (`vg_content::anim::facial`): the
//! last layer of the set whose base is that mood names the blink clip set
//! (`gm_full_01`, `gm_half_01`), the wait between blinks (1 to 6 seconds
//! for the story players' normal moods) and the rate they play at; a
//! blink is one of those clips at random, laid over the mood by how far
//! it moves each control from its first frame. Without that data there
//! are no blinks. The set's second and third layers play layering clips
//! the same way (`layers.rs`), and a spoken line takes the mood's place
//! while it plays (`speech.rs`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use vg_content::anim::{self, Clip, Pose, rig};
use vg_content::assembly::Matrix;
use vg_content::look::Look;
use vg_content::mesh::Mesh;
use vg_content::pose::{self, Rig};
use vg_content::scene::Loaded;

use super::super::super::gpu::CpuModel;
use super::super::super::world::Data;
use super::clips::Clips;
use super::layers::{Playing, RandomLayer, Schedule};

/// The face clips' dictionaries begin so; a face set's moods end so.
pub(super) const FACES: &str = "face@face_human@";
const MOODS: &str = "@moods@base";
const BLINKS: &str = "@blinks";
/// The face rig programs, by the end of their names, for a sex word
/// (`Female`, `Male`).
const PROGRAMS: [&str; 2] = ["facial/LOD0_Face_Shapes_", "facial/LOD3_Face_Shapes_"];
/// How often a face in motion is skinned and sent again (a second).
const RATE: f32 = 30.0;

/// A clip as read, with its dictionary's system segment.
pub struct Played {
    pub(super) system: Vec<u8>,
    pub(super) clip: Clip,
    /// `dictionary / clip`, shown.
    pub label: String,
}

impl Played {
    pub(super) fn controls(&self, time: f32) -> rig::Controls {
        anim::controls(&self.system, &self.clip, time)
    }
}

/// What moves a character's face: its mood, its blinks, its layering
/// clips (`layers.rs`) and the rig programs.
pub struct FacePlan {
    pub mood: Played,
    pub blinks: Option<RandomLayer>,
    pub layers: Vec<RandomLayer>,
    programs: Vec<rig::Program>,
    /// The bones the programs move, by the hashes of their names.
    pub moving: HashSet<u32>,
}

impl FacePlan {
    /// The controls at `time` seconds into the mood (repeated), with the
    /// layering clips playing `layers` (one for each of [`Self::layers`])
    /// and the blink `blink` laid over them.
    pub fn controls(&self, time: f32, blink: Option<Playing>, layers: &[Option<Playing>]) -> rig::Controls {
        let length = self.mood.clip.duration.max(1e-3);
        let mut out = self.mood.controls(time.rem_euclid(length));
        for (layer, playing) in self.layers.iter().zip(layers) {
            if let Some(playing) = playing {
                layer.lay_over(&mut out, *playing);
            }
        }
        if let (Some(blinks), Some(playing)) = (&self.blinks, blink) {
            blinks.lay_over(&mut out, playing);
        }
        out
    }

    /// The face rig bones' turns and places for `controls`: each program
    /// in turn, reading the bones as the ones before left them.
    pub fn pose(&self, rig: &Rig, controls: &rig::Controls) -> Pose {
        let mut pose = Pose::new();
        for program in &self.programs {
            let bound = |h: u32| {
                let (place, turn) = rig.bound_local(h)?;
                let set = pose.get(&h);
                Some((set.and_then(|s| s.place).unwrap_or(place), set.and_then(|s| s.turn).unwrap_or(turn)))
            };
            let Some(out) = program.evaluate(controls, &bound) else {
                continue;
            };
            for (bone, set) in out {
                let entry = pose.entry(bone).or_default();
                entry.place = set.place.or(entry.place);
                entry.turn = set.turn.or(entry.turn);
            }
        }
        pose
    }
}

impl Clips {
    /// The face plan of the character `person` (`player_story000_00 fr1`,
    /// `cs_someone mr1`, `fr1`): its face set's `normal` mood, the blink,
    /// the rig programs of its sex. `None` without a mood or programs.
    pub fn face_plan(&self, person: &str) -> Option<FacePlan> {
        let (owner, body) = person.rsplit_once(' ').unwrap_or(("", person));
        let female = body.starts_with('f');
        let sex = if female { "female" } else { "male" };
        let names: HashMap<&str, u32> = self.dictionaries().iter().map(|(item, name)| (name.as_str(), *item)).collect();
        let set = face_set(owner, sex, &names);
        let item = |name: String| names.get(name.as_str()).copied();
        let mood_item = item(format!("{FACES}{set}{MOODS}")).or_else(|| item(format!("{FACES}gen_{sex}{MOODS}")))?;
        let mood = self.played(mood_item, |c| relaxed_rank(c.short_name()))?;
        let face_sets = [set.as_str(), &format!("gen_{sex}")];
        let blinks = self.blinks(&mood.clip, face_sets);
        let layers = self.layering(&mood.clip, face_sets);
        let programs = self.face_programs(if female { "Female" } else { "Male" });
        if programs.is_empty() {
            return None;
        }
        let moving = programs.iter().flat_map(|p| p.outputs.iter().map(|o| o.hash)).collect();
        Some(FacePlan { mood, blinks, layers, programs, moving })
    }

    /// The blinks of the mood `mood` as the facial layering says: the last
    /// layer of the set whose base is the mood, its clip set's clips found
    /// in the blink dictionaries (`face_sets`' first, then any).
    fn blinks(&self, mood: &Clip, face_sets: [&str; 2]) -> Option<RandomLayer> {
        let facial = self.facial()?;
        let layer = *facial.playing(vg_content::schema::hash_lower(mood.short_name()))?.iter().rev().find(|l| l.clip == 0 && facial.clip_sets.contains_key(&l.clip_set))?;
        self.random_layer(&layer, face_sets, BLINKS)
    }

    /// The clip of the dictionary at `item` that ranks first by `rank`
    /// (lowest), of those a second long or more, or the blink's own.
    fn played(&self, item: u32, rank: impl Fn(&Clip) -> u8) -> Option<Played> {
        let (system, d) = self.read(item)?;
        let clip = d.clips.iter().filter(|c| c.duration > 0.1).min_by_key(|c| (rank(c), c.name.clone()))?.clone();
        let label = format!("{} / {}", d.name.trim_start_matches(FACES), clip.short_name());
        Some(Played { system, clip, label })
    }

    /// The face rig programs for the sex word `sex`, from the first rig
    /// dictionary that holds them.
    fn face_programs(&self, sex: &str) -> Vec<rig::Program> {
        for &item in self.rigs() {
            let Some(system) = self.system(item) else {
                continue;
            };
            let found: Vec<rig::Program> = PROGRAMS.iter().filter_map(|p| rig::Program::read(&system, rig::find(&system, &format!("{p}{sex}"))?)).collect();
            if !found.is_empty() {
                return found;
            }
        }
        Vec::new()
    }
}

/// The face set (`<who>` of `face@face_human@<who>@moods@base`) of a
/// character: a named character's own (`cs_<who>`); a story player's the
/// named set of its sex (one whose name also names a
/// `mega_<sex>_character@<who>@...` dictionary: the title's own
/// characters), else the generic one of its sex (`gen_<sex>`).
fn face_set(owner: &str, sex: &str, names: &HashMap<&str, u32>) -> String {
    let own = owner.strip_prefix("cs_").or_else(|| owner.strip_prefix("hc_")).filter(|o| !o.is_empty());
    if let Some(own) = own.filter(|o| names.contains_key(format!("{FACES}{o}{MOODS}").as_str())) {
        return own.to_owned();
    }
    if owner.starts_with("player_") {
        let character = format!("mega_{sex}_character@");
        let named = names
            .keys()
            .filter_map(|n| n.strip_prefix(FACES)?.strip_suffix(MOODS))
            .filter(|who| !who.starts_with("gen_") && names.keys().any(|n| n.strip_prefix(character.as_str()).is_some_and(|rest| rest.starts_with(&format!("{who}@")))))
            .min();
        if let Some(who) = named {
            return who.to_owned();
        }
    }
    format!("gen_{sex}")
}

/// How a mood clip ranks as the relaxed face: `normal` first, then
/// `contented`, then the rest.
fn relaxed_rank(clip: &str) -> u8 {
    if clip.contains("_normal_base") {
        0
    } else if clip.contains("_contented_base") {
        1
    } else {
        2
    }
}

/// How the detailed head follows the face rig.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    /// The detailed head with the coarser head's skin where it moves.
    #[default]
    Carried,
    /// The coarser head drawn in the detailed one's place.
    Coarse,
}

/// The coarser head a build skins the face from: its mesh and palette,
/// the bones that move, and the route.
pub struct Setup {
    pub coarse: (Mesh, Vec<u32>),
    pub moving: HashSet<u32>,
    pub route: Route,
}

/// What a build is asked for the face.
#[derive(Clone)]
pub struct FaceRequest {
    pub plan: Arc<FacePlan>,
    pub time: f32,
    pub blink: Option<Playing>,
    /// The layering clips playing, one for each of the plan's layers.
    pub layers: Vec<Option<Playing>>,
    pub route: Route,
}

/// The coarser head of the model `head`: another image of the same name
/// (the world index's), at the level whose skin weighs on bones in
/// `moving`, the one of most points.
pub fn coarse_head(data: &Data, head: u32, moving: &HashSet<u32>) -> Option<(Mesh, Vec<u32>)> {
    let models = &data.world.index.models;
    let name = models.get(head as usize)?.name;
    let mut best: Option<(Mesh, Vec<u32>)> = None;
    for entry in models.iter().filter(|e| e.name == name) {
        let Some(archive) = data.archives.get(usize::from(entry.archive)) else {
            continue;
        };
        let Ok(image) = vg_content::image::load(archive.file.bytes(), &archive.items, entry.item as usize) else {
            continue;
        };
        let Some(drawable) = vg_content::model::drawable(&image.system, entry.at as usize) else {
            continue;
        };
        for (level, geometries) in drawable.levels.iter().enumerate() {
            for g in geometries {
                let palette = vg_content::model::palette(&image.system, drawable.at, level, g.part);
                if !palette.iter().any(|h| moving.contains(h)) {
                    continue;
                }
                let Some(mesh) = vg_content::model::mesh(&image, g) else {
                    continue;
                };
                if best.as_ref().is_none_or(|(m, _)| mesh.points.len() > m.points.len()) {
                    best = Some((mesh, palette));
                }
            }
        }
    }
    best
}

/// How far a point of the detailed head (and of the eye cap) looks for
/// the coarser head's surface, in metres.
const HEAD_REACH: f32 = 0.01;
const EYECAP_REACH: f32 = 0.02;

/// A geometry's mesh and palette made to follow the face rig, for a
/// piece in `role` (`head` or `eyecap`); `false` where it does not take
/// part.
pub fn follow(setup: &Setup, role: &str, mesh: &mut Mesh, palette: &mut Vec<u32>) -> bool {
    let moving = |h: u32| setup.moving.contains(&h);
    match (role, setup.route) {
        ("head", Route::Coarse) => {
            *mesh = setup.coarse.0.clone();
            *palette = setup.coarse.1.clone();
        }
        ("head", Route::Carried) | ("eyecap", _) => {
            let reach = if role == "head" { HEAD_REACH } else { EYECAP_REACH };
            let (skin, carried) = vg_content::face::carry_skin(mesh, palette, &setup.coarse.0, &setup.coarse.1, &moving, reach);
            mesh.skin = skin;
            *palette = carried;
        }
        _ => return false,
    }
    true
}

/// A geometry of the face in motion: its key on the GPU, its mesh before
/// posing, its palette on the rig, and what its model is made from.
pub struct FacePart {
    pub key: u64,
    pub bind: Mesh,
    pub map: Vec<Option<usize>>,
    pub loaded: Loaded,
    pub looks: Vec<Look>,
    /// The head with its own skin, where it has a face network
    /// (`super::network`).
    pub network: Option<super::network::NetworkHead>,
}

/// A face groom that follows the face (brows, lashes): its key, its
/// strands in the rest pose, each strand's bones and shares on the rig,
/// and how it is drawn (`super::hair`).
pub struct FaceStrands {
    pub key: u64,
    pub rest: Vec<vg_content::groom::Strand>,
    pub parts: Vec<Vec<(usize, f32)>>,
    /// The head bone: what a strand none of whose bones the rig has
    /// moves with.
    pub head: Option<usize>,
    pub look: Look,
}

impl FaceStrands {
    /// The strands moved by the bones' moves `skins`.
    pub fn posed(&self, skins: &[Matrix]) -> Vec<vg_content::groom::Strand> {
        let head = self.head.and_then(|h| skins.get(h)).copied().unwrap_or(vg_content::assembly::IDENTITY);
        self.rest
            .iter()
            .zip(&self.parts)
            .map(|(strand, parts)| {
                let m = pose::weighted(skins, parts).unwrap_or(head);
                let mut moved = strand.clone();
                for p in &mut moved.points {
                    *p = vg_content::assembly::apply(&m, *p);
                }
                moved
            })
            .collect()
    }
}

/// A built character's face, ready to move: the rig (with the face rig),
/// the body's posed frames, and the parts and strands that follow the
/// face.
pub struct FaceAnim {
    pub rig: Rig,
    pub posed: Vec<Matrix>,
    pub parts: Vec<FacePart>,
    pub strands: Vec<FaceStrands>,
}

impl FaceAnim {
    /// The face parts' models posed by the face rig pose `pose`; the head
    /// that has a face network moved first by `network` (a move per
    /// point), on its own skin, where given.
    pub fn models(&self, pose: &Pose, network: Option<&[[f32; 3]]>) -> Vec<(u64, CpuModel)> {
        let skins = self.rig.skins(&self.rig.reposed(&self.posed, pose));
        let strands = self
            .strands
            .iter()
            .map(|s| (s.key, super::hair::facing_ribbons(&s.posed(&skins), s.look)));
        self.parts
            .iter()
            .map(|part| {
                let (mut mesh, map) = match (&part.network, network) {
                    (Some(head), Some(moves)) => (head.moved(moves), &head.map),
                    _ => (part.bind.clone(), &part.map),
                };
                pose::skin_mesh(&mut mesh, &self.rig, map, &skins, None);
                let mut loaded = part.loaded.clone();
                if let Some(first) = loaded.parts.first_mut() {
                    first.mesh = mesh;
                }
                (part.key, CpuModel::new(&loaded, &part.looks))
            })
            .chain(strands)
            .collect()
    }
}

/// When the face is: the mood's time (running, or held), the blink
/// (off, held at a share of the way through, or as the facial layering
/// says) and the layering clips (on or off).
pub struct FaceClock {
    started: Instant,
    pub held: Option<f32>,
    pub blink: Blink,
    /// Whether the layering clips play.
    pub layering: bool,
    /// When the blinks and each layer's clips play.
    blinks: Schedule,
    layers: Vec<Schedule>,
    seed: u64,
}

/// How the face blinks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Blink {
    Off,
    /// Held this share of the way through the first blink clip (a
    /// self-test's `blink:<0..1>`).
    Held(f32),
    /// As the facial layering says: a clip of its blinks at random, at a
    /// rate in its range, after a wait in its range.
    Live,
}

impl FaceClock {
    fn new() -> FaceClock {
        FaceClock { started: Instant::now(), held: None, blink: Blink::Live, layering: true, blinks: Schedule::default(), layers: Vec::new(), seed: 0x9e37_79b9_7f4a_7c15 }
    }

    /// The mood's time, the blink now and the layering clips now (one for
    /// each of `layers`), for `blinks`.
    fn now(&mut self, blinks: Option<&RandomLayer>, layers: &[RandomLayer]) -> (f32, Option<Playing>, Vec<Option<Playing>>) {
        let time = self.held.unwrap_or_else(|| self.started.elapsed().as_secs_f32());
        self.layers.resize(layers.len(), Schedule::default());
        let mut seed = self.seed;
        let mut random = || next_random(&mut seed);
        let playing = layers.iter().zip(&mut self.layers).map(|(layer, schedule)| if self.layering { schedule.at(time, layer, &mut random) } else { None }).collect();
        let blink = match (self.blink, blinks.filter(|b| !b.clips.is_empty())) {
            (_, None) | (Blink::Off, _) => None,
            (Blink::Held(share), Some(_)) => Some(Playing { clip: 0, share: share.clamp(0.0, 1.0), weight: 1.0 }),
            (Blink::Live, Some(blinks)) => self.blinks.at(time, blinks, &mut random),
        };
        self.seed = seed;
        (time, blink, playing)
    }
}

/// The next number in 0 to 1 of the 64-bit xorshift `seed`.
fn next_random(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 40) as f32 / (1u64 << 24) as f32
}

/// The face's state in the Characters panel.
pub struct FaceState {
    /// Whether the face moves (the panel's switch).
    pub on: bool,
    pub route: Route,
    pub plan: Option<Arc<FacePlan>>,
    pub plan_for: Option<usize>,
    /// The plan being found, off the window's thread.
    planning: Option<std::sync::mpsc::Receiver<Option<FacePlan>>>,
    pub anim: Option<FaceAnim>,
    pub clock: FaceClock,
    /// The face sent last: when, and its controls' fingerprint.
    sent: Option<(Instant, u64)>,
    /// A self-test holds the face still (at 0, no blink) unless its steps
    /// say otherwise, so the window settles between steps.
    held_for_test: bool,
    /// A spoken line playing on the face (`speech.rs`).
    pub speech: super::speech::Speech,
    /// The detailed head's face network (`network.rs`).
    pub network: super::network::NetworkState,
}

impl FaceState {
    pub fn new() -> FaceState {
        FaceState { on: true, route: Route::default(), plan: None, plan_for: None, planning: None, anim: None, clock: FaceClock::new(), sent: None, held_for_test: false, speech: super::speech::Speech::new(), network: super::network::NetworkState::new() }
    }

    /// Whether no plan is being found, no line read and no face network.
    pub fn settled(&self) -> bool {
        self.planning.is_none() && self.speech.settled() && self.network.settled()
    }

    /// What a build is asked for: the plan at the clock's time now.
    pub fn request(&mut self) -> Option<FaceRequest> {
        let plan = self.plan.clone().filter(|_| self.on)?;
        let (time, blink, layers) = self.clock.now(plan.blinks.as_ref(), &plan.layers);
        Some(FaceRequest { plan, time, blink, layers, route: self.route })
    }
}

/// A fingerprint of controls (to send a face only when it changed).
fn fingerprint(controls: &rig::Controls) -> u64 {
    let mut keys: Vec<(&u32, &[f32; 4])> = controls.iter().collect();
    keys.sort_by_key(|(k, _)| **k);
    keys.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, (k, v)| v.iter().fold((h ^ u64::from(**k)).wrapping_mul(0x100_0000_01b3), |h, x| (h ^ u64::from((x * 4096.0).round() as i32 as u32)).wrapping_mul(0x100_0000_01b3)))
}

impl super::Assembled {
    /// Once a frame: a character's face plan when one is picked, and the
    /// face in motion skinned and sent at [`RATE`] when it changed.
    pub(super) fn face_tick(&mut self, ctx: &egui::Context) {
        self.face_plan_tick(ctx);
        if !self.smoke.is_empty() && !self.face.held_for_test {
            self.face.held_for_test = true;
            self.face.clock.held.get_or_insert(0.0);
            self.face.clock.blink = Blink::Off;
            self.face.clock.layering = false;
        }
        let Some(request) = self.face.request() else {
            return;
        };
        let Some(anim) = self.face.anim.as_ref() else {
            return;
        };
        if self.face.sent.is_some_and(|(at, _)| at.elapsed().as_secs_f32() < 1.0 / RATE) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(1.0 / RATE));
            return;
        }
        // A line playing overrides the face in a slot of its own; the
        // blinks keep running under it (`speech.rs`).
        let mut controls = request.plan.controls(request.time, request.blink, &request.layers);
        if let Some((speech, weight)) = self.face.speech.now() {
            super::speech::speech_overrides(&mut controls, &speech, weight);
        }
        let live = self.face.clock.held.is_none() || self.face.speech.live();
        // A head that has a face network moves by it (`network.rs`).
        let network = self.face.network.moves(anim, &controls);
        let print = fingerprint(&controls) ^ u64::from(request.route == Route::Coarse) ^ u64::from(network.is_some()) << 1;
        if self.face.sent.is_some_and(|(_, p)| p == print) {
            if live {
                ctx.request_repaint_after(std::time::Duration::from_secs_f32(1.0 / RATE));
            }
            return;
        }
        let started = Instant::now();
        let models = anim.models(&request.plan.pose(&anim.rig, &controls), network.as_deref());
        self.face.network.note_mesh_time(started.elapsed().as_secs_f64() * 1e3);
        if let Ok(mut gpu) = self.view.gpu.lock() {
            for (key, model) in models {
                gpu.add_model(key, model);
            }
        }
        self.face.sent = Some((Instant::now(), print));
        if live {
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(1.0 / RATE));
        }
    }

    /// Finds the face plan of a character newly picked, on a thread of
    /// its own (the first time, the rig dictionaries are listed), and
    /// takes it when found.
    fn face_plan_tick(&mut self, ctx: &egui::Context) {
        match self.face.planning.as_ref().map(std::sync::mpsc::Receiver::try_recv) {
            Some(Ok(found)) => {
                self.face.plan = found.map(Arc::new);
                self.face.planning = None;
                self.stale = true;
            }
            // The thread ended without a plan (it failed): no face.
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => self.face.planning = None,
            _ => {}
        }
        let (Some(clips), Some(ped)) = (self.clips.clone(), self.ped) else {
            return;
        };
        if self.face.plan_for == Some(ped) || self.kind != super::Kind::Ped {
            return;
        }
        self.face.plan_for = Some(ped);
        self.face.plan = None;
        let Some(person) = self.catalog.as_ref().and_then(|c| c.peds.get(ped)).filter(|p| !p.animal).map(|p| p.name.clone()) else {
            return;
        };
        let (send, receive) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(clips.face_plan(&person));
            ctx.request_repaint();
        });
        self.face.planning = Some(receive);
    }

    /// A new build's face: kept for the ticks, sent again from the next.
    pub(super) fn face_built(&mut self, anim: Option<FaceAnim>) {
        self.face.anim = anim;
        self.face.sent = None;
    }

    /// The face sent again at the next tick (what moves it changed).
    pub(super) fn face_resend(&mut self) {
        self.face.sent = None;
    }

    /// The face's row of the Characters panel: moving or still, the
    /// route, and what plays.
    pub(super) fn face_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let mut on = self.face.on;
            if super::super::super::kit::toggle(ui, &mut on, "", "Face moves", "The character's own relaxed face (its mood clip) through the title's face rig programs, with blinks; the detailed head follows the face rig's bones by its coarser head's skin (derived)") {
                self.face.on = on;
                self.stale = true;
            }
            let options: &[(Route, &str, &str)] = &[
                (Route::Carried, "Detailed", "The detailed head, with the coarser head's skin where the face moves (a derived skin)"),
                (Route::Coarse, "Coarse", "The title's coarser head, skinned to the face rig as stored, in the detailed one's place"),
            ];
            if super::super::super::kit::segmented(ui, &mut self.face.route, options) {
                self.stale = true;
            }
        });
        let what = match &self.face.plan {
            Some(plan) => format!(
                "{}{}{}",
                plan.mood.label,
                plan.blinks.as_ref().map_or("; no blinks in the facial layering read".to_owned(), |b| format!(
                    "; blinks every {}-{} s at {}-{}: {}",
                    b.interval[0],
                    b.interval[1],
                    b.weight[0],
                    b.weight[1],
                    b.clips.iter().map(|c| c.clip.short_name()).collect::<Vec<_>>().join(", ")
                )),
                plan.layers.iter().map(|l| format!("; layering every {}-{} s at {}-{}: {} clips ({}...)", l.interval[0], l.interval[1], l.weight[0], l.weight[1], l.clips.len(), l.clips.iter().take(3).map(|c| c.clip.short_name()).collect::<Vec<_>>().join(", "))).collect::<String>()
            ),
            None if self.clips.is_none() => "the face waits for the animation archive".into(),
            None if !self.face.settled() => "finding the face's clips and rig (the first time, a pass over the animation archive)...".into(),
            None => "no face clip or rig found".into(),
        };
        ui.weak(what);
        self.network_controls(ui);
        self.speech_controls(ui);
    }

    /// The face's self-test steps: `face:on|off|<seconds>` (held at that
    /// time into the mood), `blink:<0..1>|off|live`, `layering:on|off`,
    /// `facemesh:detailed|coarse`.
    pub(super) fn face_step(&mut self, what: &str, value: &str) {
        if what == "layering" {
            self.face.clock.layering = value != "off";
            self.face.sent = None;
            return;
        }
        match what {
            "face" => match value {
                "on" => self.face.on = true,
                "off" => self.face.on = false,
                seconds => self.face.clock.held = seconds.parse().ok(),
            },
            "blink" => {
                self.face.clock.blink = match value {
                    "off" => Blink::Off,
                    "live" => Blink::Live,
                    share => share.parse().map_or(Blink::Off, Blink::Held),
                };
                // The face is sent again at the next tick; nothing is read.
                self.face.sent = None;
                return;
            }
            _ => self.face.route = if value == "coarse" { Route::Coarse } else { Route::Carried },
        }
        if what == "face" && !matches!(value, "on" | "off") {
            self.face.sent = None;
            return;
        }
        self.stale = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&'static str]) -> HashMap<&'static str, u32> {
        list.iter().enumerate().map(|(i, n)| (*n, i as u32)).collect()
    }

    #[test]
    fn a_character_takes_its_own_face_set_else_its_sexs() {
        let list = names(&[
            "face@face_human@someone@moods@base",
            "face@face_human@hero@moods@base",
            "face@face_human@gen_female@moods@base",
            "mega_female_character@hero@normal@standing@idle",
            "mega_male_character@other@normal@standing@idle",
        ]);
        assert_eq!(face_set("cs_someone", "male", &list), "someone");
        assert_eq!(face_set("player_story000_00", "female", &list), "hero");
        // A story player of the other sex: no named set of its sex.
        assert_eq!(face_set("player_story000_01", "male", &list), "gen_male");
        assert_eq!(face_set("", "female", &list), "gen_female");
        assert_eq!(face_set("cs_nobody", "female", &list), "gen_female");
    }

    #[test]
    fn the_relaxed_mood_is_the_normal_one() {
        assert!(relaxed_rank("lu_normal_base_01") < relaxed_rank("lu_contented_base_01"));
        assert!(relaxed_rank("lu_contented_base_01") < relaxed_rank("lu_panic_base_01"));
    }

    #[test]
    fn blinks_wait_as_the_layering_says() {
        let played = |duration: f32| Played { system: Vec::new(), clip: Clip { name: "pack:/blink.clip".into(), kind: 0, duration, played: Vec::new() }, label: String::new() };
        let blinks = RandomLayer { clips: vec![played(0.27), played(0.23)], interval: [1.0, 6.0], rate: [0.8, 1.2], weight: [1.0, 1.0] };
        let mut clock = FaceClock::new();
        let mut starts = Vec::new();
        let mut was = false;
        for step in 0..6000 {
            clock.held = Some(step as f32 * 0.01);
            let blinking = clock.now(Some(&blinks), &[]).1.is_some();
            if blinking && !was {
                starts.push(step as f32 * 0.01);
            }
            was = blinking;
        }
        assert!(starts.len() >= 8, "{starts:?}");
        for pair in starts.windows(2) {
            // A wait of 1 to 6 seconds after a blink of at most 0.27 / 0.8 s.
            let gap = pair[1] - pair[0];
            assert!((0.99..=6.36).contains(&gap), "{gap}");
        }
        clock.blink = Blink::Held(0.5);
        assert_eq!(clock.now(Some(&blinks), &[]).1, Some(Playing { clip: 0, share: 0.5, weight: 1.0 }));
        clock.blink = Blink::Off;
        assert_eq!(clock.now(Some(&blinks), &[]).1, None);
        assert_eq!(FaceClock::new().now(None, &[]).1, None);
        // The layering clips: one for each layer, none when switched off.
        let layers = [RandomLayer { clips: vec![played(0.5)], interval: [0.0, 0.0], rate: [1.0, 1.0], weight: [0.5, 0.5] }];
        let mut clock = FaceClock::new();
        clock.held = Some(0.25);
        assert_eq!(clock.now(None, &layers).2.len(), 1);
        clock.layering = false;
        assert_eq!(clock.now(None, &layers).2, vec![None]);
    }
}

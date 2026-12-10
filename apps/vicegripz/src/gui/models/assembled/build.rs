//! Reading an assembly's models off the window's thread: each placed
//! model's geometries at the level asked for, as models for the GPU with
//! the looks the families' shading takes (`look.rs`), the textures
//! through a cache with a budget, and the skeletons the overlay draws.
//!
//! What the assembly adds to a part's look, by its role:
//!
//! * a vehicle's material that names a colour no database holds is its
//!   **paint** (the most used such texture id the primary colour, the
//!   others the secondary: a guess, the paint's slots are in data not
//!   read); one with no texture at all is **glass** (the windows and
//!   lamp covers of the vehicles looked at have none);
//!   vehicles' and weapons' materials then take their shader program's
//!   shading (`vehicle.rs`, `vg_content::look::vehicle`);
//! * a weapon's `weapon` shader takes the finish's tint;
//! * a character's skin without a colour texture takes the skin tone,
//!   hair the hair tint, and cloth (its colours are a material's values,
//!   not read) the tint of its slot.
//!
//! A vehicle's body and damaged parts are posed on their bones as
//! `vg_content::rigid` does (doors, bonnet, boot open, the front wheels'
//! hubs turned), and a damaged part shown takes the intact panel's place:
//! the body's triangles on the bones the damaged part rides on go.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};


use vg_content::assembly::{Placed, Role};
use vg_content::look::{Family, Look, tint};
use vg_content::wardrobe::Variant;
use vg_content::model::{self, LEVELS};
use vg_content::scene::{Loaded, Part};
use vg_content::pose::{self, Rig, Stance};
use vg_content::rigid::{self, Panels};
use vg_content::skeleton::Skeleton;

use super::super::super::gpu::CpuModel;
use super::super::super::view_textures::{self, Decoded, Reach};
use super::super::super::world::Data;

/// What an assembly is, for the looks: a vehicle, a weapon, a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Vehicle,
    Weapon,
    Ped,
    /// An animal: as a character, its parts without a colour texture
    /// taking the fur's tint.
    Animal,
}

/// A geometry of a placed model on the GPU.
#[derive(Debug, Clone, Copy)]
pub struct Sub {
    pub key: u64,
    pub material: usize,
    /// The hash of its material's shader's name.
    pub shader: u32,
    pub family: Family,
    pub triangles: usize,
    pub low: [f32; 3],
    pub high: [f32; 3],
}

/// A placed model as read.
pub struct Piece {
    pub placed: Placed,
    pub name: Option<String>,
    pub subs: Vec<Sub>,
    pub skeleton: Option<Skeleton>,
    /// Geometries whose buffers did not read.
    pub unread: usize,
    /// Its geometries that follow the face rig (`super::face`).
    pub face_parts: Vec<super::face::FacePart>,
}

/// An assembly read: its pieces, what goes to the GPU, and how many
/// materials fell to each family.
pub struct Built {
    pub pieces: Vec<Piece>,
    pub gpu: Vec<(u64, CpuModel)>,
    pub textures: Vec<(u64, Decoded)>,
    pub families: HashMap<Family, usize>,
    /// The whole skeleton (a character's), in the stance asked for.
    pub skeleton: Option<Skeleton>,
    /// The hairstyles that fit the character's head (densest first), and
    /// what the one drawn as strands came to.
    pub styles: Vec<vg_content::groom::Style>,
    pub strands: Option<super::hair::Grown>,
    /// The roots of the strands' style's guides, in the bind pose: where
    /// the head's scalp is capped in the hair's colour.
    pub cap_roots: Vec<[f32; 3]>,
    /// The face, ready to move (`super::face`), and the face grooms that
    /// follow it (`super::hair::grow_face_hair`).
    pub face: Option<super::face::FaceAnim>,
    pub face_strands: Vec<super::face::FaceStrands>,
}

/// A character's pose for its parts: the rig, each bone's move from the
/// bind pose, and the stance (part of the GPU's keys: a part posed is
/// another model than the part as stored).
/// A vehicle's rigid parts as asked: each bone's move and the bones
/// whose intact panels are hidden (a damaged part shown on them).
struct Rigid {
    moves: HashMap<usize, vg_content::assembly::Matrix>,
    hidden: HashSet<usize>,
    /// The body's skeleton (a damaged part's panel is found in it by
    /// name).
    skeleton: Skeleton,
}

impl Rigid {
    /// Whether it changes nothing.
    fn is_rest(&self) -> bool {
        self.moves.is_empty() && self.hidden.is_empty()
    }

    /// A mesh of a piece `placed` posed: the body's without its hidden
    /// panels; a damaged part's (in its panel bone's frame, where it is
    /// placed) moved whole as that panel.
    fn pose(&self, mesh: &vg_content::mesh::Mesh, placed: &Placed) -> vg_content::mesh::Mesh {
        if !is_damage(&placed.role) {
            return rigid::posed(&rigid::without_bones(mesh, &self.hidden), &self.moves);
        }
        match damaged_panel(&placed.role, &self.skeleton).and_then(|b| self.moves.get(&b)) {
            Some(m) => {
                use vg_content::assembly::{inverse_rigid, mul, transformed};
                // In the part's own space: placed⁻¹ · move · placed.
                transformed(mesh, &mul(&inverse_rigid(&placed.matrix), &mul(m, &placed.matrix)))
            }
            None => mesh.clone(),
        }
    }
}

/// Whether a vehicle's part is a damaged panel (`dmg_bonnet_03`).
fn is_damage(role: &Role) -> bool {
    matches!(role, Role::Part(name) if name.starts_with("dmg"))
}

/// The rigid parts of a vehicle from `request`: the moves by the body's
/// skeleton, and the bones hidden with every bone under them: the panels
/// the damaged parts shown replace ([`damaged_panel`]) and the fittings
/// left out.
fn rigid(request: &Request, images: &[Option<Loaded3>]) -> Option<Rigid> {
    let body = request.placed.iter().zip(images).find(|(p, _)| p.role == Role::Body)?.1.as_ref()?;
    let skeleton = vg_content::skeleton::read(&body.0.system, body.1.at)?;
    // Which way each panel lies from its hinge, from the body's points.
    let level = level_of(&body.1.levels, request.low);
    let meshes: Vec<_> = body.1.levels[level].iter().filter_map(|g| model::mesh(&body.0, g)).collect();
    let moves = rigid::moves(&skeleton, &request.panels, &rigid::middles(&skeleton, &meshes));
    let mut hidden = HashSet::new();
    for placed in &request.placed {
        if let Some(panel) = damaged_panel(&placed.role, &skeleton) {
            hidden.extend(rigid::under(&skeleton, panel));
        }
    }
    for extra in &request.hidden_extras {
        for bone in rigid::extra_bones(&skeleton, extra) {
            hidden.extend(rigid::under(&skeleton, bone));
        }
    }
    // The body's root and shell carry everything else.
    hidden.retain(|&b| skeleton.bones.get(b).and_then(|b| b.name.as_deref()).is_some_and(|n| !matches!(n, "chassis" | "bodyshell")));
    Some(Rigid { moves, hidden, skeleton })
}

/// The body's bone of the panel a damaged part replaces
/// ([`vg_content::assembly::damaged_panel`]).
fn damaged_panel(role: &Role, body: &Skeleton) -> Option<usize> {
    let Role::Part(name) = role else {
        return None;
    };
    let panel = vg_content::assembly::damaged_panel(name)?;
    body.bones.iter().position(|b| b.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(panel)))
}

struct Posing {
    rig: Rig,
    /// Every bone's frame posed, and its move from the bind pose.
    posed: Vec<vg_content::assembly::Matrix>,
    skins: Vec<vg_content::assembly::Matrix>,
    /// The stance as the GPU's keys take it (a clip's by the clip).
    stance: Stance,
    /// The skin of the body sections, for garments to follow.
    body: pose::SkinField,
    /// The frames before the face rig's pose (the face moves over them).
    body_posed: Vec<vg_content::assembly::Matrix>,
}

/// Decoded textures kept between assemblies, the least recently used
/// dropped past a budget of bytes.
pub struct TextureCache {
    images: HashMap<u64, Arc<Decoded>>,
    order: VecDeque<u64>,
    bytes: usize,
    budget: usize,
}

/// Texels a side textures read as pixels are read at (those uploaded as
/// they are start with their base and stream the rest), and bytes of
/// them kept.
const SIDE: u32 = 1024;
const CACHE_BYTES: usize = 384 << 20;

impl TextureCache {
    pub fn new() -> TextureCache {
        TextureCache::with_budget(CACHE_BYTES)
    }

    pub fn with_budget(budget: usize) -> TextureCache {
        TextureCache { images: HashMap::new(), order: VecDeque::new(), bytes: 0, budget }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    fn get(&mut self, id: u64) -> Option<Arc<Decoded>> {
        let found = self.images.get(&id).cloned()?;
        self.order.retain(|&k| k != id);
        self.order.push_back(id);
        Some(found)
    }

    fn put(&mut self, id: u64, image: Decoded) -> Arc<Decoded> {
        let image = Arc::new(image);
        self.bytes += image.bytes();
        self.images.insert(id, Arc::clone(&image));
        self.order.push_back(id);
        while self.bytes > self.budget && self.order.len() > 1 {
            if let Some(old) = self.order.pop_front()
                && let Some(gone) = self.images.remove(&old)
            {
                self.bytes -= gone.bytes();
            }
        }
        image
    }
}

/// A geometry's key on the GPU: its model, level and number (the same
/// in every assembly, so a part met again is not read again).
pub fn key(model: u32, level: usize, sub: usize) -> u64 {
    1 << 63 | u64::from(model) << 24 | (level as u64) << 20 | sub as u64
}

/// [`key`] of a part posed in `stance` (the bind pose's is [`key`]'s):
/// bits 56 to 62 say the stance (1 relaxed, 2 and up a clip by its
/// number).
pub(super) fn posed_key(model: u32, level: usize, sub: usize, stance: Option<Stance>) -> u64 {
    let code = match stance {
        None | Some(Stance::Bind) => 0,
        Some(Stance::Relaxed) => 1,
        Some(Stance::Clip(n)) => 2 + u64::from(n) % 126,
    };
    key(model, level, sub) | code << 56
}

/// The level of a drawable read: the finest it has, or for `low` the
/// coarsest.
fn level_of(levels: &[Vec<model::Geometry>; LEVELS], low: bool) -> usize {
    let has = |l: usize| !levels[l].is_empty();
    if low { (0..LEVELS).rev().find(|&l| has(l)).unwrap_or(0) } else { (0..LEVELS).find(|&l| has(l)).unwrap_or(0) }
}

/// The colour texture a material names (`diffusetex` or the first
/// layer's), whether or not a database holds it.
fn named_colour(material: &model::Material) -> Option<u64> {
    use vg_content::look::Role as R;
    material.textures.iter().find(|t| matches!(R::of(t.parameter), R::Colour | R::Layer(0))).map(|t| t.id)
}

/// The paint slots of a vehicle's materials: each colour id no database
/// holds, the most used first (primary), the rest secondary. Where no
/// such id is a two-layer body material's (`standard_vehicle_2lyr`: a
/// body whose colour textures are all real, as the deviant's and the
/// stanier's), the most named colour of its body materials is the
/// primary instead: a stand-in for the title's slot maps, which say per
/// vertex which paint a part takes and are filled by its CPU from the
/// vehicle's part map (not traced; INFERRED).
fn paint_slots(materials: &[&model::Material], data: &Data) -> HashMap<u64, u8> {
    let held = |id: u64| data.library.as_ref().is_some_and(|l| l.find(id).is_some());
    let unheld = rank_paint(materials.iter().filter_map(|m| named_colour(m)).filter(|&id| !held(id)));
    let Some(library) = data.library.as_ref() else {
        return unheld;
    };
    let families = vg_content::look::shader_families(library);
    let body: Vec<&&model::Material> = materials.iter().filter(|m| families.name(m.shader) == Some(BODY_SHADER)).collect();
    if body.iter().any(|m| named_colour(m).is_some_and(|id| unheld.contains_key(&id))) {
        return unheld;
    }
    rank_paint(body.iter().filter_map(|m| named_colour(m))).into_iter().filter(|&(_, slot)| slot == tint::PRIMARY).collect()
}

/// The vehicle body's two-layer shader (its paint's).
const BODY_SHADER: &str = "standard_vehicle_2lyr";

/// Colour ids by how often they are named: the most the primary paint.
fn rank_paint(ids: impl Iterator<Item = u64>) -> HashMap<u64, u8> {
    let mut counts: HashMap<u64, usize> = HashMap::new();
    for id in ids {
        *counts.entry(id).or_default() += 1;
    }
    let mut ranked: Vec<(u64, usize)> = counts.into_iter().collect();
    ranked.sort_by_key(|&(id, n)| (std::cmp::Reverse(n), id));
    ranked.into_iter().enumerate().map(|(i, (id, _))| (id, if i == 0 { tint::PRIMARY } else { tint::SECONDARY })).collect()
}

/// A part's look as the assembly shades it.
fn assembled_look(mut look: Look, material: &model::Material, kind: Kind, role: &Role, paint: &HashMap<u64, u8>, slot_tint: u8, data: &Data) -> Look {
    let held = |id: u64| data.library.as_ref().is_some_and(|l| l.find(id).is_some());
    match kind {
        Kind::Vehicle => {
            // A lamp's cover, a decal or a sign keeps its shader's family.
            if let Some(&slot) = named_colour(material).and_then(|id| paint.get(&id)).filter(|_| look.family == Family::Plain) {
                look.family = Family::Paint;
                look.tint = slot;
                look.colour = None;
                look.layer = None;
            } else if material.textures.is_empty() && *role != Role::Tyre && look.family == Family::Plain {
                look.family = Family::Glass;
            } else if *role == Role::Tyre && look.family == Family::Plain {
                look.family = Family::Rubber;
            } else if *role == Role::Wheel && look.family == Family::Plain {
                look.family = Family::Chrome;
            }
            look = super::vehicle::shaded(look, material, data);
        }
        Kind::Weapon => {
            // A colour of a few texels is a placeholder (a weapon's main
            // body names 4 by 4 textures; its look is the finish's).
            let placeholder = look.colour.is_some_and(|id| data.library.as_ref().and_then(|l| l.find(id)).is_some_and(|(_, e)| e.width <= 8 && e.height <= 8));
            if placeholder {
                // The `weapon` shader's maps stay: its specular map's red is
                // the region ids (`look::vehicle`).
                look = Look { family: look.family, values: look.values, normal: look.normal, specular: look.specular, ..Look::default() };
            }
            if look.family == Family::Gun || (look.family == Family::Plain && look.colour.is_none()) {
                look.family = Family::Gun;
                look.tint = tint::FINISH;
            }
            look = super::vehicle::shaded(look, material, data);
        }
        Kind::Animal => {
            if look.colour.is_none() && !matches!(look.family, Family::Eye | Family::Glass) {
                look.tint = tint::HAIR;
            }
        }
        Kind::Ped => look = ped_look(look, material, role, slot_tint, held),
    }
    if kind == Kind::Ped
        && let Role::Part(slot) = role
    {
        look.stack = garment_layer(slot);
    }
    look
}

/// A character's part's look: the body's own slots are skin, teeth
/// enamel, a hair shell the hair's tint, cloth its slot's tint.
fn ped_look(mut look: Look, material: &model::Material, role: &Role, slot_tint: u8, held: impl Fn(u64) -> bool) -> Look {
    // A skin's colour map in no database (a body type's hands and feet, a
    // head's shared placeholder: maps the title paints per character at
    // run time) came out as the title's white: on skin it is no colour,
    // so the tone is drawn.
    let white = Some(vg_content::sources::TitleDefault::White.key());
    if look.colour == white && (look.family == Family::Skin || matches!(role, Role::Part(p) if matches!(p.as_str(), "head" | "body" | "hands" | "feet"))) {
        look.colour = None;
    }
    let slot = match role {
        Role::Part(p) => p.as_str(),
        _ => "",
    };
    match slot {
        // The body's own slots are skin, whatever their shader.
        "head" | "body" | "hands" | "feet" if look.colour.is_none() => {
            look.family = Family::Skin;
            look.tint = tint::SKIN;
        }
        // Teeth are enamel, not cloth: their own colour where a database
        // holds it, else a plain off-white (no slot's tint).
        "teeth" => {
            if look.family != Family::Eye {
                look.family = Family::Plain;
            }
            look.tint = tint::NONE;
        }
        // Eyes keep their shader's family.
        "eyes" if look.family == Family::Eye => {}
        // A hair's shell takes the hair's tint.
        "hair shell" => {
            look.family = Family::Hair;
            look.tint = tint::HAIR;
        }
        _ => match look.family {
            Family::Skin if look.colour.is_none() => look.tint = tint::SKIN,
            Family::Hair => look.tint = tint::HAIR,
            Family::Cloth | Family::Plain if look.colour.is_none() || named_colour(material).is_none_or(|id| !held(id)) => {
                look.family = Family::Cloth;
                look.tint = slot_tint;
            }
            _ => {}
        },
    }
    look
}

/// The layer of a character's slot: the body; shoes (a trouser's hem
/// goes over them, and boots that reach higher are covered by the
/// trousers rather than showing through them in patches); what is worn
/// on the body; what is worn over that (a jacket over a shirt).
fn garment_layer(slot: &str) -> u8 {
    match slot {
        "head" | "body" | "hands" | "feet" | "eyes" | "teeth" => 0,
        "shoes" => 1,
        "jacket" | "gloves" | "hat" | "glasses" | "mask" | "neck" | "bags" | "belts and gear" => 3,
        _ => 2,
    }
}

/// The catalogue variant a character's garment is worn in: the first
/// whose normal map a database holds (`vg_content::wardrobe`).
fn garment_variant(shade: &Shade, placed: &Placed, name: Option<&str>) -> Option<Variant> {
    let data = shade.data;
    // The body, the head and the hair keep their own shading.
    let worn = !matches!(&placed.role, Role::Part(p) if matches!(p.as_str(), "head" | "body" | "hands" | "feet" | "eyes" | "teeth" | "hair shell"));
    let name = name.filter(|_| shade.request.kind == Kind::Ped && worn)?;
    let library = data.library.as_ref()?;
    let archive = data.world.index.models.get(placed.model as usize)?.archive;
    let wardrobe = data.wardrobe(archive);
    wardrobe.of(vg_content::assembly::stem(name)).iter().find(|v| library.find(v.normal).is_some()).copied()
}

/// The colour and normal maps the title draws a character's own body
/// part (head, body, hands, feet) with: those the worn outfit's item
/// state names for its drawable (READ: in the live prologue frame the
/// protagonist's upper and lower body bind exactly these, and her head
/// the one her head drawable's catalogue states name, byte for byte),
/// else the first of the drawable's catalogue variants whose colour map
/// a database holds (which variant the title takes without an outfit is
/// not read: inferred). Its materials name placeholders no database
/// holds, so without this the skin tone stood in. `None` where neither
/// names a colour map a database holds.
fn skin_maps(data: &Data, request: &Request, placed: &Placed, name: Option<&str>) -> Option<SkinMaps> {
    let own = matches!(&placed.role, Role::Part(p) if matches!(p.as_str(), "head" | "body" | "hands" | "feet"));
    let name = name.filter(|_| request.kind == Kind::Ped && own)?;
    let library = data.library.as_ref()?;
    let held = |id: u64| id != 0 && library.find(id).is_some();
    let stem = vg_content::assembly::stem(name);
    let key = vg_content::wardrobe::asset_key(stem);
    if let Some(worn) = request.state_textures.iter().find(|t| t.drawable == key && held(t.albedo)) {
        return Some(SkinMaps { colour: worn.albedo, normal: Some(worn.normal).filter(|&n| held(n)) });
    }
    let archive = data.world.index.models.get(placed.model as usize)?.archive;
    let wardrobe = data.wardrobe(archive);
    let variant = wardrobe.of(stem).iter().find(|v| held(v.albedo))?;
    Some(SkinMaps { colour: variant.albedo, normal: Some(variant.normal).filter(|&n| held(n)) })
}

/// A body part's own maps (`skin_maps`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SkinMaps {
    colour: u64,
    normal: Option<u64>,
}

/// A body part's look with its own maps: drawn as skin from them, the
/// tone no longer standing in.
fn with_skin_maps(look: Look, maps: Option<SkinMaps>) -> Look {
    let Some(maps) = maps.filter(|_| look.family == Family::Skin) else {
        return look;
    };
    Look { colour: Some(maps.colour), normal: maps.normal.or(look.normal), ..look }
}

/// A garment's look with its variant's normal map (the drawable names a
/// stand-in) and, where it has a tint palette, its colour read through
/// it: the variant's albedo of a layered garment is the palette's
/// coordinates, not a colour (`vg_content::wardrobe`).
fn dressed(mut look: Look, variant: Option<&Variant>, palette: Option<([u8; 3], u64)>) -> Look {
    let Some(variant) = variant.filter(|_| matches!(look.family, Family::Cloth | Family::Plain)) else {
        return look;
    };
    look.normal = Some(variant.normal);
    if let Some((rows, palette)) = palette {
        look.colour = Some(variant.albedo);
        look.palette = Some(palette);
        look.palette_rows = Some(rows);
        look.tint = tint::NONE;
    }
    look
}

/// The rows and the texture of the tint palette a garment's variant is
/// read through: the catalogue item's (or its parents') `Palette` and
/// rows, else the albedo's `tintpalette` with the rows picked; the rows
/// picked replace the catalogue's. None (the slot's colour drawn) where
/// no row is picked and the catalogue's are none or all 0, or the
/// palette is in no dictionary. The catalogue's rows go to the program's
/// bytes in the item's order (read in the title's code).
fn garment_palette(shade: &Shade, placed: &Placed, variant: &Variant) -> Option<([u8; 3], u64)> {
    let data = shade.data;
    let library = data.library.as_ref()?;
    library.find(variant.albedo)?;
    let archive = data.world.index.models.get(placed.model as usize)?.archive;
    let wardrobe = data.wardrobe(archive);
    let (palette, rows) = wardrobe.palette_of(variant).or_else(|| Some((*wardrobe.palettes.get(&variant.albedo)?, [u8::MAX; 3])))?;
    // Rows all 0 on a palette are not authored (the title picks them per
    // character while it runs): the slot's colour stays, as with none.
    let authored = Some(rows).filter(|r| r[0] != u8::MAX && *r != [0; 3]);
    let rows = shade.palette_rows.or(authored)?;
    let key = library.key(&vg_content::model::TextureRef { parameter: 0, id: 0, name_hash: Some(palette) }, None)?;
    Some((rows, key))
}

/// What is asked: the models placed, the level, and per placed model the
/// tint its cloth takes (characters).
pub struct Request {
    pub kind: Kind,
    pub placed: Vec<Placed>,
    pub low: bool,
    pub slot_tints: Vec<u8>,
    /// The rows of the tint palette of a character slot's garment, by the
    /// slot's tint, where picked (in place of the catalogue's).
    pub palette_rows: HashMap<u8, [u8; 3]>,
    /// The model of the whole skeleton, if any.
    pub skeleton: Option<u32>,
    /// How a character stands.
    pub stance: Stance,
    /// The clip a clip stance stands in (`super::clips`).
    pub clip: Option<(Arc<super::clips::Clips>, super::clips::Offered)>,
    /// The skeleton a character's borrowed hair shells were made for.
    pub shells_skeleton: Option<u32>,
    /// The low-detail heads whose pictures of the face may be painted
    /// onto the worn head (`vg_content::face`), the nearest in shape taken.
    pub face: Vec<u32>,
    /// The textures the worn outfit's item states name for their
    /// drawables (`vg_content::appearance::StateTextures`): the maps the
    /// title draws the body's own parts with.
    pub state_textures: Vec<vg_content::appearance::StateTextures>,
    /// The face in motion, at the time asked (`super::face`).
    pub face_motion: Option<super::face::FaceRequest>,
    /// The hair as strands (`super::hair`): the grooms, the style asked
    /// for, its hidden layers, the curls.
    pub hair: super::hair::HairRequest,
    /// How far a vehicle's panels are open.
    pub panels: Panels,
    /// A vehicle's optional fittings hidden (`rigid::EXTRAS`).
    pub hidden_extras: Vec<String>,
    /// Keys and textures already on the GPU (not sent again).
    pub on_gpu: HashSet<u64>,
    pub textures_on_gpu: HashSet<u64>,
}

pub(in crate::gui) fn skeleton_of(data: &Data, model: u32) -> Option<Skeleton> {
    let entry = data.world.index.models.get(model as usize)?;
    let archive = data.archives.get(usize::from(entry.archive))?;
    let system = vg_content::image::load_system(archive.file.bytes(), &archive.items, entry.item as usize).ok()??;
    vg_content::skeleton::read(&system, entry.at as usize)
}

/// How far each level of model `model`'s drawable is drawn (the
/// drawable's own distances, `model::LEVEL_DISTANCES`; `model::ALWAYS`
/// past its last level) and which levels hold geometry, the finest first.
pub(in crate::gui) fn levels_of(data: &Data, model: u32) -> Option<([f32; LEVELS], [bool; LEVELS])> {
    let entry = data.world.index.models.get(model as usize)?;
    let archive = data.archives.get(usize::from(entry.archive))?;
    let system = vg_content::image::load_system(archive.file.bytes(), &archive.items, entry.item as usize).ok()??;
    let drawable = model::drawable(&system, entry.at as usize)?;
    Some((drawable.level_distances, std::array::from_fn(|l| !drawable.levels[l].is_empty())))
}

/// Reads the request's models.
pub fn read(data: &Data, cache: &Mutex<TextureCache>, request: &Request) -> Built {
    let images: Vec<Option<Loaded3>> = request.placed.iter().map(|p| load(data, p.model)).collect();
    let materials: Vec<&model::Material> = images.iter().flatten().filter(|_| request.kind == Kind::Vehicle).flat_map(|(_, d, _)| &d.materials).collect();
    let paint = paint_slots(&materials, data);
    let mut built = Built { pieces: Vec::new(), gpu: Vec::new(), textures: Vec::new(), families: HashMap::new(), skeleton: None, styles: Vec::new(), strands: None, cap_roots: Vec::new(), face: None, face_strands: Vec::new() };
    let whole = request.skeleton.and_then(|m| skeleton_of(data, m));
    let posing = whole.as_ref().filter(|_| matches!(request.kind, Kind::Ped | Kind::Animal)).map(|s| posing(s, request, &images));
    let rigid = if request.kind == Kind::Vehicle { rigid(request, &images).filter(|r| !r.is_rest()) } else { None };
    let follow = face_setup(data, request, posing.as_ref());
    if let Some(p) = posing.as_ref().filter(|_| request.kind == Kind::Ped) {
        let hair_name = request.placed.iter().zip(&images).find(|(placed, _)| placed.role == Role::Part("hair".into())).and_then(|(_, found)| {
            let (image, drawable, _) = found.as_ref()?;
            model::drawable_name(&image.system, drawable.at)
        });
        let scalp = scalp_of(request, &images, &p.rig);
        super::hair::grow_style(data, &request.hair, &p.rig, (p.stance, &p.skins), hair_name.as_deref(), &scalp, &request.on_gpu, &mut built);
        super::hair::grow_face_hair(data, &request.hair, &p.rig, (p.stance, &p.skins), follow.as_ref(), &request.on_gpu, &mut built);
    }
    let strands_drawn = built.strands.is_some();
    let cap_roots = std::mem::take(&mut built.cap_roots);
    let face = face_map(data, cache, request, &images);
    let mut ids = Vec::new();
    for (n, (placed, found)) in request.placed.iter().zip(&images).enumerate() {
        let Some(found) = found else {
            continue;
        };
        // Strands take the place of the hair's stand-in shell.
        if strands_drawn && placed.role == Role::Part("hair shell".into()) {
            continue;
        }
        let slot_tint = request.slot_tints.get(n).copied().unwrap_or(tint::NONE);
        let rigid = rigid.as_ref().filter(|_| placed.role == Role::Body || is_damage(&placed.role));
        let palette_rows = request.palette_rows.get(&slot_tint).copied();
        let shade = Shade { data, request, paint: &paint, slot_tint, palette_rows, posing: posing.as_ref(), rigid, cap_roots: &cap_roots, face, follow: follow.as_ref() };
        let piece = read_piece(&shade, placed, found, &mut built.gpu, &mut ids);
        for sub in &piece.subs {
            *built.families.entry(sub.family).or_default() += 1;
        }
        built.pieces.push(piece);
    }
    // An animal's fur grows from the grooms named for its fur drawables.
    if request.kind == Kind::Animal {
        let fur: Vec<String> = built.pieces.iter().filter_map(|p| p.name.clone()).filter(|n| n.contains("_fur_")).collect();
        let fur_posing = posing.as_ref().map(|p| (&p.rig, p.stance, p.skins.as_slice()));
        super::hair::grow_fur(data, &request.hair, &fur, fur_posing, &request.on_gpu, &mut built);
    }
    let face_parts: Vec<super::face::FacePart> = built.pieces.iter_mut().flat_map(|p| std::mem::take(&mut p.face_parts)).collect();
    let face_strands = std::mem::take(&mut built.face_strands);
    if let Some(p) = posing.as_ref().filter(|_| !face_parts.is_empty() || !face_strands.is_empty()) {
        built.face = Some(super::face::FaceAnim { rig: p.rig.clone(), posed: p.body_posed.clone(), parts: face_parts, strands: face_strands });
    }
    built.skeleton = match &posing {
        Some(p) => Some(p.rig.skeleton(&p.posed)),
        None => whole,
    };
    ids.sort_unstable();
    ids.dedup();
    // After any the hair pushed (its style's rows, `hair::rows_texture`).
    built.textures.extend(textures(data, cache, ids.into_iter().filter(|id| !request.textures_on_gpu.contains(id))));
    built
}

/// The head bone's place (y, z) in the bind pose.
fn head_place(rig: &Rig) -> Option<[f32; 2]> {
    rig.named("SKEL_Head").map(|h| [rig.bind[h][1][3], rig.bind[h][2][3]])
}

/// The worn head's scalp in the bind pose: its finest points more than
/// 5 cm over the head bone, the face left out (in front of the bone and
/// under 12 cm over it): where a hairstyle should grow.
fn scalp_of(request: &Request, images: &[Option<Loaded3>], rig: &Rig) -> Vec<[f32; 3]> {
    let Some(bone) = rig.named("SKEL_Head").map(|h| rig.bind[h]) else {
        return Vec::new();
    };
    let (head_y, head_z) = (bone[1][3], bone[2][3]);
    let found = request.placed.iter().zip(images).find(|(placed, _)| placed.role == Role::Part("head".into()));
    let Some((_, Some((image, drawable, _)))) = found else {
        return Vec::new();
    };
    let level = level_of(&drawable.levels, false);
    drawable.levels[level]
        .iter()
        .filter_map(|g| model::mesh(image, g))
        .flat_map(|m| m.points)
        .filter(|p| p[2] > head_z + 0.05 && (p[1] > head_y - 0.05 || p[2] > head_z + 0.12))
        .collect()
}

/// An image, its drawable and its root.
type Loaded3 = (vg_content::image::Image, model::Drawable, model::Root);

fn load(data: &Data, model: u32) -> Option<Loaded3> {
    let e = data.world.index.models.get(model as usize)?;
    let archive = data.archives.get(usize::from(e.archive))?;
    note_place(data, e);
    let image = vg_content::image::load(archive.file.bytes(), &archive.items, e.item as usize).ok()?;
    let drawable = model::drawable(&image.system, e.at as usize)?;
    Some((image, drawable, e.root))
}

/// With `VG_PIECES=<file>`, where each model read lies (its archive,
/// item and drawable), a line each, for looking into its records.
fn note_place(data: &Data, e: &vg_content::world::ModelEntry) {
    let Some(path) = std::env::var_os("VG_PIECES") else {
        return;
    };
    let path = std::path::PathBuf::from(path);
    if vg_content::ensure_outside_repo(&path).is_err() {
        return;
    }
    let file = data.archives.get(usize::from(e.archive)).map(|a| a.path.display().to_string()).unwrap_or_default();
    if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write as _;
        let _ = writeln!(out, "{file} {} {:#x}", e.item, e.at);
    }
}

/// The pose of a character's parts: the rig, the bones' moves, and the
/// body sections' skin (from `images`, as read for `request.placed`).
fn posing(whole: &Skeleton, request: &Request, images: &[Option<Loaded3>]) -> Posing {
    let mut rig = Rig::of(whole, 0.0);
    // The face rig (the eyes' own skeleton: eyeballs and `FB_Retargeting_*`)
    // hangs from the head, so the face's bones pose and skin as the body's.
    let face_rig = images.iter().flatten().filter_map(|(image, drawable, _)| vg_content::skeleton::read(&image.system, drawable.at)).find(|s| s.find("FB_RetargetingRoot").is_some());
    if let Some(face_rig) = face_rig.filter(|_| request.kind == Kind::Ped) {
        rig.attach(&face_rig, "SKEL_Head");
    }
    // A clip stance stands in its clip's first frame; where the clip does
    // not read, relaxed.
    let clip_pose = match (request.stance, &request.clip) {
        (Stance::Clip(_), Some((clips, offered))) => clips.pose(offered, 0.0),
        _ => None,
    };
    let posed = match (&clip_pose, request.stance) {
        (Some(pose), _) => rig.posed_by(pose),
        (None, Stance::Clip(_)) => rig.posed(Stance::Relaxed),
        (None, stance) => rig.posed(stance),
    };
    let body_posed = posed.clone();
    let posed = match &request.face_motion {
        Some(f) => rig.reposed(&posed, &f.plan.pose(&rig, &f.plan.controls(f.time, f.blink, &f.layers))),
        None => posed,
    };
    let skins = rig.skins(&posed);
    let mut body = pose::SkinField::default();
    for (placed, found) in request.placed.iter().zip(images) {
        let Some((image, drawable, _)) = found.as_ref().filter(|_| is_body_section(&placed.role)) else {
            continue;
        };
        let own = vg_content::skeleton::read(&image.system, drawable.at);
        let level = level_of(&drawable.levels, request.low);
        for geometry in &drawable.levels[level] {
            if let Some(mesh) = model::mesh(image, geometry) {
                let map = pose::map_palette(&rig, &model::palette(&image.system, drawable.at, level, geometry.part), own.as_ref(), true);
                body.add(&mesh, &map);
            }
        }
    }
    // The GPU's keys tell clips apart by the clip itself (two characters
    // share parts, and each stands in its own first clip).
    let stance = match (&clip_pose, &request.clip) {
        (Some(_), Some((_, offered))) => Stance::Clip((vg_content::schema::hash_lower(&offered.clip) ^ offered.item) as u16),
        (None, _) if matches!(request.stance, Stance::Clip(_)) => Stance::Relaxed,
        _ => request.stance,
    };
    Posing { rig, posed, skins, stance, body, body_posed }
}

/// What the head and eye cap follow the face rig by: the coarser head of
/// the worn head (`super::face::coarse_head`), when the face moves.
fn face_setup(data: &Data, request: &Request, posing: Option<&Posing>) -> Option<super::face::Setup> {
    let motion = request.face_motion.as_ref().filter(|_| posing.is_some())?;
    let head = request.placed.iter().find(|p| p.role == Role::Part("head".into()))?;
    let coarse = super::face::coarse_head(data, head.model, &motion.plan.moving)?;
    Some(super::face::Setup { coarse, moving: motion.plan.moving.clone(), route: motion.route })
}

/// Whether a character's piece is a section of the body itself (skin).
fn is_body_section(role: &Role) -> bool {
    matches!(role, Role::Part(p) if matches!(p.as_str(), "body" | "hands" | "feet"))
}

/// What a piece's looks are made from.
struct Shade<'a> {
    data: &'a Data,
    request: &'a Request,
    paint: &'a HashMap<u64, u8>,
    slot_tint: u8,
    /// The rows of this model's tint palette, where picked (in place of
    /// the catalogue's).
    palette_rows: Option<[u8; 3]>,
    posing: Option<&'a Posing>,
    /// A vehicle's body or damaged part posed, its hidden panels gone.
    rigid: Option<&'a Rigid>,
    /// Where the hair grows (`Built::cap_roots`).
    cap_roots: &'a [[f32; 3]],
    /// The worn head's painted colour map (`face_map`), by its id.
    face: Option<u64>,
    /// What the head and eye cap follow the face rig by, when it moves.
    follow: Option<&'a super::face::Setup>,
}

/// A mesh as an assembly draws it: no vertex colours as occlusion (the
/// first colour stream is the world's ambient occlusion; on a character's
/// head it holds something else, which came out as dark blotches), but a
/// vehicle's kept (`keep_colours`: its alpha says which paint slot each
/// point takes and its colour scales the wear layers, feed 75 §0-1; its
/// red is dark, so it is taken for no occlusion, `gpu.rs`), and
/// the faces' normals where the stored ones are not read right (a head's
/// agree within 30 degrees on a third of its triangles, a garment's, a
/// body's or a weapon's on nineteen in twenty).
fn tidied(mut mesh: vg_content::mesh::Mesh, keep_colours: bool) -> vg_content::mesh::Mesh {
    if !keep_colours {
        mesh.colours.clear();
    }
    let [faces, _, close] = vg_content::mesh::normal_agreement(&mesh);
    if faces > 0 && close * 10 < faces * 7 {
        mesh.normals = vg_content::mesh::face_normals(&mesh.points, &mesh.triangles);
    }
    mesh
}

/// A hair shell without its face: the distant stand-in is a shell over
/// the whole head, face and all, so the triangles in front of the head
/// and below the brow (a tenth of a metre over the head's bone) are left
/// out. The front is toward -y.
fn without_face(mut mesh: vg_content::mesh::Mesh, head: [f32; 3]) -> vg_content::mesh::Mesh {
    let points = mesh.points.clone();
    mesh.triangles.retain(|t| {
        let c: [f32; 3] = std::array::from_fn(|a| t.iter().map(|&i| points[i as usize][a]).sum::<f32>() / 3.0);
        c[2] > head[2] + 0.1 || c[1] > head[1] - 0.02
    });
    mesh
}

/// A hair shell made ready: moved by the difference of the heads when it
/// is borrowed from another body type, its face cut away, and hair
/// cards made over it (`vg_content::hair`) into `cards`.
fn hair_over_shell(shade: &Shade, p: &Posing, mut mesh: vg_content::mesh::Mesh, name: &str, cards: &mut Option<vg_content::mesh::Mesh>) -> vg_content::mesh::Mesh {
    let Some(head) = p.rig.named("SKEL_Head").map(|i| p.rig.bind[i]) else {
        return mesh;
    };
    let head = [head[0][3], head[1][3], head[2][3]];
    let theirs = shade.request.shells_skeleton.and_then(|m| skeleton_of(shade.data, m)).and_then(|s| {
        let rig = Rig::of(&s, 0.0);
        rig.named("SKEL_Head").map(|i| [rig.bind[i][0][3], rig.bind[i][1][3], rig.bind[i][2][3]])
    });
    if let Some(theirs) = theirs {
        for point in &mut mesh.points {
            for a in 0..3 {
                point[a] += head[a] - theirs[a];
            }
        }
    }
    let mesh = without_face(mesh, head);
    // The middle of the head: a little above and behind its bone.
    let middle = [head[0], head[1] + 0.01, head[2] + 0.06];
    let style = name.trim_start_matches("slod_hair");
    *cards = Some(vg_content::hair::cards(&mesh, middle, vg_content::hair::length_of(style)));
    mesh
}

/// Hair cards as a geometry of their own, drawn as strands in the hair's
/// tint.
fn push_cards(shade: &Shade, placed: &Placed, level: usize, k: usize, cards: vg_content::mesh::Mesh, piece: &mut Piece, gpu: &mut Vec<(u64, CpuModel)>) {
    let key = posed_key(placed.model, level, k | 0x8_0000, shade.posing.map(|p| p.stance));
    let (low, high) = cards.bounds();
    let loaded = Loaded { parts: vec![Part { mesh: cards, material: 0 }], ..Loaded::default() };
    let look = Look { family: Family::Hair, tint: tint::HAIR, strands: true, stack: 1, ..Look::default() };
    piece.subs.push(Sub { key, material: 0, shader: 0, family: Family::Hair, triangles: loaded.triangles(), low, high });
    if !shade.request.on_gpu.contains(&key) {
        gpu.push((key, CpuModel::new(&loaded, &[look])));
    }
}

/// How near a root a scalp point must lie to be capped.
const CAP_REACH: f32 = 0.015;
/// How far out of the skin the cap lies.
const CAP_LIFT: f32 = 0.0012;

/// The scalp's cap: the head's triangles all of whose points (in the bind
/// pose, `bind`) lie within [`CAP_REACH`] of a root of the hair or on the
/// back of the scalp (over and behind the head bone: `head` its y and z),
/// on the back half of the head only, taken
/// from the posed head (`posed`) and lifted a little out of the skin. The
/// title's heads carry their scalp's colour in their colour map, which is
/// not read; without it the skin showed bare between the strands' roots.
fn scalp_cap(bind: &vg_content::mesh::Mesh, posed: &vg_content::mesh::Mesh, roots: &[[f32; 3]], head: Option<[f32; 2]>) -> Option<vg_content::mesh::Mesh> {
    if roots.is_empty() {
        return None;
    }
    // The back of the scalp: strands of a long style pass over it with no
    // root near (a ponytail's back of head). Toward the face only near a
    // root, so the cap never shows past the hairline.
    let scalp = |p: [f32; 3]| head.is_some_and(|[y, z]| p[2] > z + 0.05 && p[1] > y);
    let cell = |p: [f32; 3]| p.map(|c| (c / CAP_REACH).floor() as i32);
    let mut grid: HashMap<[i32; 3], Vec<[f32; 3]>> = HashMap::new();
    for &r in roots {
        grid.entry(cell(r)).or_default().push(r);
    }
    let near = |p: [f32; 3]| {
        let c = cell(p);
        (-1..=1).any(|x| (-1..=1).any(|y| (-1..=1).any(|z| grid.get(&[c[0] + x, c[1] + y, c[2] + z]).is_some_and(|l| l.iter().any(|r| (0..3).map(|k| (r[k] - p[k]).powi(2)).sum::<f32>() <= CAP_REACH * CAP_REACH)))))
    };
    // Only the back half: toward the face the cap's whole triangles
    // showed as a dark saw-tooth past the hairline.
    let behind = |p: [f32; 3]| head.is_some_and(|[y, _]| p[1] > y - 0.03);
    let capped: Vec<bool> = bind.points.iter().map(|&p| behind(p) && (near(p) || scalp(p))).collect();
    let triangles: Vec<[u32; 3]> = posed.triangles.iter().copied().filter(|t| t.iter().all(|&i| capped[i as usize])).collect();
    if triangles.is_empty() {
        return None;
    }
    let normals = vg_content::mesh::face_normals(&posed.points, &posed.triangles);
    let points = posed.points.iter().zip(&normals).map(|(p, n)| std::array::from_fn(|a| p[a] + n[a] * CAP_LIFT)).collect();
    let mut cap = vg_content::mesh::Mesh::plain(points, triangles);
    cap.normals = normals;
    Some(cap)
}

/// The scalp's cap as a geometry of its own, in the hair's colour (the
/// shell of the hair family: its colour in shadow).
fn push_cap(shade: &Shade, placed: &Placed, level: usize, k: usize, cap: vg_content::mesh::Mesh, piece: &mut Piece, gpu: &mut Vec<(u64, CpuModel)>) {
    // Another style is another cap: the roots' count in the key.
    let style = shade.cap_roots.len() & 0x3fff;
    let key = posed_key(placed.model, level, 0x4_0000 | style << 2 | (k & 3), shade.posing.map(|p| p.stance));
    let (low, high) = cap.bounds();
    let loaded = Loaded { parts: vec![Part { mesh: cap, material: 0 }], ..Loaded::default() };
    let look = Look { family: Family::Hair, tint: tint::HAIR, stack: 0, ..Look::default() };
    piece.subs.push(Sub { key, material: 0, shader: 0, family: Family::Hair, triangles: loaded.triangles(), low, high });
    if !shade.request.on_gpu.contains(&key) {
        gpu.push((key, CpuModel::new(&loaded, &[look])));
    }
}

/// Where a geometry stands: its placed model, image and drawable, the
/// level read and its number in it.
struct At<'a> {
    placed: &'a Placed,
    image: &'a vg_content::image::Image,
    drawable: &'a model::Drawable,
    level: usize,
    k: usize,
    /// Its mark in the GPU's key where it follows the face rig (bits 22
    /// and 23, above the levels' two: it moves, and by the coarser head),
    /// so a face that moves is never taken for one that does not.
    face_mark: u64,
}

/// One placed model's geometries at the level asked for: its subs, and
/// the models and texture ids to send the GPU.
fn read_piece(shade: &Shade, placed: &Placed, (image, drawable, root): &Loaded3, gpu: &mut Vec<(u64, CpuModel)>, ids: &mut Vec<u64>) -> Piece {
    let fragment_name = || (*root == model::Root::Fragment).then(|| model::drawable_name(&image.system, 0)).flatten();
    let mut piece = Piece {
        placed: placed.clone(),
        name: model::drawable_name(&image.system, drawable.at).or_else(fragment_name),
        subs: Vec::new(),
        skeleton: vg_content::skeleton::read(&image.system, drawable.at),
        unread: 0,
        face_parts: Vec::new(),
    };
    let level = level_of(&drawable.levels, shade.request.low);
    for (k, geometry) in drawable.levels[level].iter().enumerate() {
        let Some(mut mesh) = model::mesh(image, geometry).map(|m| tidied(m, shade.request.kind == Kind::Vehicle)) else {
            piece.unread += 1;
            continue;
        };
        let follows = matches!(&placed.role, Role::Part(r) if r == "head" || r == "eyecap");
        let face_mark = shade.follow.filter(|_| follows).map_or(0, |f| 1 << 23 | u64::from(f.route == super::face::Route::Coarse) << 22);
        let at = At { placed, image, drawable, level, k, face_mark };
        let shell = placed.role == Role::Part("hair shell".into());
        let mut cards = None;
        if shell && let Some(p) = shade.posing {
            mesh = hair_over_shell(shade, p, mesh, piece.name.as_deref().unwrap_or_default(), &mut cards);
        }
        let face_bind = shade.posing.and_then(|p| pose_geometry(shade, p, &at, geometry, &mut mesh, &mut cards, &mut piece, gpu));
        if let Some(cards) = cards {
            push_cards(shade, placed, level, k, cards, &mut piece, gpu);
        }
        if let Some(r) = shade.rigid {
            mesh = r.pose(&mesh, placed);
        }
        let (key, loaded, looks) = push_geometry(shade, &at, geometry, mesh, &mut piece, gpu, ids);
        if let Some((bind, map, network)) = face_bind {
            piece.face_parts.push(super::face::FacePart { key, bind, map, loaded, looks, network });
        }
    }
    piece
}

/// A geometry (and the hair cards over it) skinned to the pose; a worn
/// head's scalp capped where the hair grows. A geometry that follows the
/// face rig (`super::face::follow`) gives back its mesh before posing and
/// its palette on the rig, to move again over time; a head that has a
/// face network, that too on its own skin (`super::network`).
#[allow(clippy::too_many_arguments)]
fn pose_geometry(
    shade: &Shade,
    p: &Posing,
    at: &At,
    geometry: &model::Geometry,
    mesh: &mut vg_content::mesh::Mesh,
    cards: &mut Option<vg_content::mesh::Mesh>,
    piece: &mut Piece,
    gpu: &mut Vec<(u64, CpuModel)>,
) -> Option<(vg_content::mesh::Mesh, Vec<Option<usize>>, Option<super::network::NetworkHead>)> {
    // A garment's own bones follow the body's skin beneath where there
    // is a body, else the main bone their name or their points say.
    let under = Some(&p.body).filter(|f| !f.is_empty() && !is_body_section(&at.placed.role));
    let mut palette = model::palette(&at.image.system, at.drawable.at, at.level, geometry.part);
    let role = match &at.placed.role {
        Role::Part(r) => r.as_str(),
        _ => "",
    };
    let carried = shade.follow.is_some_and(|f| f.route == super::face::Route::Carried);
    let ids = (at.placed.model, shade.data.world.index.models.get(at.placed.model as usize).map_or(0, |e| e.name));
    let network = (role == "head" && carried).then(|| super::network::NetworkHead::of(at.image, geometry, ids, mesh, &palette)).flatten();
    let network = network.map(|head| head.mapped(&p.rig, piece.skeleton.as_ref(), under.is_none()));
    let follows = shade.follow.is_some_and(|f| super::face::follow(f, role, mesh, &mut palette));
    let mut map = pose::map_palette(&p.rig, &palette, piece.skeleton.as_ref(), under.is_none());
    if under.is_none() {
        pose::settle_by_place(&mut map, &p.rig, mesh);
    }
    if let Some(cards) = cards.as_mut() {
        pose::skin_mesh(cards, &p.rig, &map, &p.skins, None);
    }
    let bind = mesh.clone();
    pose::skin_mesh(mesh, &p.rig, &map, &p.skins, under);
    if at.placed.role == Role::Part("head".into())
        && let Some(cap) = scalp_cap(&bind, mesh, shade.cap_roots, head_place(&p.rig))
    {
        push_cap(shade, at.placed, at.level, at.k, cap, piece, gpu);
    }
    follows.then_some((bind, map, network))
}

/// A geometry's sub, and its model (with its looks' texture ids) for the
/// GPU where it is not there already.
fn push_geometry(shade: &Shade, at: &At, geometry: &model::Geometry, mesh: vg_content::mesh::Mesh, piece: &mut Piece, gpu: &mut Vec<(u64, CpuModel)>, ids: &mut Vec<u64>) -> (u64, Loaded, Vec<Look>) {
    let (placed, drawable) = (at.placed, at.drawable);
    let data = shade.data;
    let own = data.world.index.models.get(placed.model as usize).and_then(|e| data.archives.get(usize::from(e.archive))).map(|a| a.path.clone());
    // A posed vehicle's pieces are sent each time (bit 62 marks them).
    let key = match shade.rigid {
        Some(_) => key(placed.model, at.level, at.k) | 1 << 62,
        None => posed_key(placed.model, at.level, at.k, shade.posing.map(|p| p.stance)),
    };
    let (low, high) = mesh.bounds();
    let loaded = Loaded { parts: vec![Part { mesh, material: geometry.material }], materials: drawable.materials.clone(), archive: own, ..Loaded::default() };
    let material = drawable.materials.get(geometry.material).cloned().unwrap_or_default();
    let variant = garment_variant(shade, placed, piece.name.as_deref());
    let palette = variant.as_ref().and_then(|v| garment_palette(shade, placed, v));
    // A garment read through its palette carries its rows in its look:
    // its own key (bit 61), sent each time as the rows may change.
    let key = key | u64::from(palette.is_some()) << 61;
    // The body's own part with the maps its catalogue state names is
    // another model (sub bit 18); a head painted with its character's
    // face (sub bit 17) is one only where the catalogue names no map.
    let skin = skin_maps(shade.data, shade.request, placed, piece.name.as_deref());
    let face = shade.face.filter(|_| skin.is_none() && placed.role == Role::Part("head".into()));
    let key = key | u64::from(face.is_some()) << 17 | u64::from(skin.is_some()) << 18 | at.face_mark;
    let looks: Vec<Look> = vg_content::scene::part_looks(&loaded, shade.data.library.as_ref())
        .into_iter()
        .map(|l| assembled_look(l, &material, shade.request.kind, &placed.role, shade.paint, shade.slot_tint, shade.data))
        .map(|l| dressed(l, variant.as_ref(), palette))
        .map(|l| super::vehicle::with_lamp_group(l, &loaded.parts[0].mesh, || model::part_bones(&at.image.system, drawable.at, at.level, geometry.part), piece.skeleton.as_ref()))
        .map(|l| with_skin_maps(l, skin))
        .map(|l| Look { colour: face.or(l.colour), ..l })
        .collect();
    let family = looks.first().map_or(Family::Plain, |l| l.family);
    piece.subs.push(Sub { key, material: geometry.material, shader: material.shader, family, triangles: loaded.triangles(), low, high });
    if shade.rigid.is_some() || palette.is_some() || !shade.request.on_gpu.contains(&key) {
        ids.extend(looks.iter().flat_map(Look::ids));
        gpu.push((key, CpuModel::new(&loaded, &looks)));
    }
    (key, loaded, looks)
}

/// The texels a side of a painted face's colour map.
const FACE_SIDE: u32 = 1024;
/// The parameter of a material's colour map (`diffusetex`).
const DIFFUSE: u32 = 0xc8e8_c282;

/// The worn head's colour map painted from the low-detail head of
/// `request.face` nearest its shape (`vg_content::face`), kept in the
/// texture cache under an id of its own (the high bits `0xface`, then the
/// two models); its id. `None` without a worn head or a stand-in, or
/// where the stand-in's picture does not read, or where the head has a
/// map of its own (`skin_maps`).
fn face_map(data: &Data, cache: &Mutex<TextureCache>, request: &Request, images: &[Option<Loaded3>]) -> Option<u64> {
    let at = request.placed.iter().position(|p| p.role == Role::Part("head".into()))?;
    let (image, drawable, _) = images[at].as_ref()?;
    // The title's own map of the head, where its catalogue names one, is
    // drawn instead (`skin_maps`).
    if skin_maps(data, request, &request.placed[at], model::drawable_name(&image.system, drawable.at).as_deref()).is_some() {
        return None;
    }
    let head = model::mesh(image, drawable.levels[0].first()?)?;
    let stand_ins: Vec<(u32, vg_content::mesh::Mesh, model::Drawable)> = request
        .face
        .iter()
        .filter_map(|&m| {
            let (legacy_image, legacy, _) = load(data, m)?;
            Some((m, model::mesh(&legacy_image, legacy.levels[0].first()?)?, legacy))
        })
        .collect();
    let (stand_in, stand_in_mesh, legacy) = stand_ins.into_iter().min_by(|a, b| vg_content::face::misfit(&head, &a.1).total_cmp(&vg_content::face::misfit(&head, &b.1)))?;
    let id = 0xface_u64 << 48 | u64::from(request.placed[at].model & 0xff_ffff) << 24 | u64::from(stand_in & 0xff_ffff);
    if cache.lock().ok()?.get(id).is_some() {
        return Some(id);
    }
    let picture_id = legacy.materials.first()?.textures.iter().find(|t| t.parameter == DIFFUSE)?.id;
    let picture = data.library.as_ref()?.decode(picture_id, 512).ok()?;
    let painted = vg_content::face::paint(&head, &stand_in_mesh, &picture, FACE_SIDE)?;
    cache.lock().ok()?.put(id, Decoded::Rgba(painted));
    Some(id)
}

/// The textures `ids` decoded, through the cache; those not kept are
/// read side by side.
fn textures(data: &Data, cache: &Mutex<TextureCache>, ids: impl Iterator<Item = u64>) -> Vec<(u64, Decoded)> {
    let mut out = Vec::new();
    let mut missing = Vec::new();
    for id in ids {
        match cache.lock().ok().and_then(|mut c| c.get(id)) {
            Some(kept) => out.push((id, (*kept).clone())),
            None => missing.push(id),
        }
    }
    let Some(library) = data.library.as_ref() else {
        return out;
    };
    for (id, decoded) in view_textures::decode_all(&missing, |id| view_textures::decode(library, id, SIDE, Reach::Base)) {
        if let Ok(mut kept) = cache.lock() {
            kept.put(id, decoded.clone());
        }
        out.push((id, decoded));
    }
    out
}

/// The pieces as one model each moved where it stands, merged (for an
/// export), with the paint and tints left out (glTF takes the colour
/// textures).
pub fn merged(data: &Data, placed: &[Placed], low: bool) -> Result<Loaded, String> {
    let mut pieces = Vec::new();
    for p in placed {
        let Some(entry) = data.world.index.models.get(p.model as usize) else {
            continue;
        };
        let Some(archive) = data.archives.get(usize::from(entry.archive)) else {
            continue;
        };
        let Ok(image) = vg_content::image::load(archive.file.bytes(), &archive.items, entry.item as usize) else {
            continue;
        };
        let Some(drawable) = model::drawable(&image.system, entry.at as usize) else {
            continue;
        };
        let level = level_of(&drawable.levels, low);
        if let Some(loaded) = vg_content::scene::drawable_level(&image, entry.at as usize, Some(level)) {
            pieces.push((Loaded { archive: Some(archive.path.clone()), ..loaded }, p.matrix));
        }
    }
    let out = vg_content::assembly::merge(pieces);
    if out.parts.is_empty() {
        return Err("nothing of the assembly reads".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_part_names_the_panel_it_replaces() {
        let bone = |name: &str| vg_content::skeleton::Bone { name: Some(name.into()), parent: None, at: [0.0; 3], turn: [0.0, 0.0, 0.0, 1.0] };
        let body = Skeleton { bones: vec![bone("chassis"), bone("bonnet"), bone("bumper_f")], signature: 0 };
        let part = |name: &str| Role::Part(name.into());
        assert_eq!(damaged_panel(&part("dmg_bonnet_03"), &body), Some(1));
        assert_eq!(damaged_panel(&part("dmg_bumper_f_02"), &body), Some(2));
        assert_eq!(damaged_panel(&part("bonnet_02"), &body), None);
        assert_eq!(damaged_panel(&Role::Body, &body), None);
    }

    #[test]
    fn a_body_parts_own_maps_replace_the_tone_on_skin_only() {
        let skin = Look { family: Family::Skin, tint: tint::SKIN, normal: Some(7), ..Look::default() };
        let maps = SkinMaps { colour: 0xa1b0, normal: None };
        let drawn = with_skin_maps(skin, Some(maps));
        assert_eq!((drawn.colour, drawn.normal), (Some(0xa1b0), Some(7)));
        let drawn = with_skin_maps(skin, Some(SkinMaps { normal: Some(9), ..maps }));
        assert_eq!(drawn.normal, Some(9));
        assert_eq!(with_skin_maps(skin, None), skin);
        // Teeth or eyes in a head's drawable keep their own look.
        let eye = Look { family: Family::Eye, ..Look::default() };
        assert_eq!(with_skin_maps(eye, Some(maps)), eye);
    }

    #[test]
    fn keys_tell_models_levels_and_geometries_apart() {
        assert_ne!(key(1, 0, 0), key(1, 1, 0));
        assert_ne!(key(1, 0, 1), key(2, 0, 1));
        assert!(key(0, 0, 0) >> 63 == 1);
    }

    #[test]
    fn the_cache_drops_the_least_recently_used_past_its_budget() {
        let mut cache = TextureCache::with_budget(10 * 4096);
        let image = || Decoded::Rgba(vg_content::pixels::Image { width: 32, height: 32, rgba: vec![0; 4096] });
        for id in 0..30 {
            cache.put(id, image());
            if id == 1 {
                assert!(cache.get(0).is_some());
            }
        }
        assert!(cache.bytes() <= 10 * 4096);
        assert!(cache.get(29).is_some() && cache.get(1).is_none());
    }

    #[test]
    fn the_most_used_missing_colour_is_the_primary_paint() {
        let slots = rank_paint([5, 7, 7, 9, 7].into_iter());
        assert_eq!((slots[&7], slots[&5], slots[&9]), (tint::PRIMARY, tint::SECONDARY, tint::SECONDARY));
    }

    #[test]
    fn the_level_read_is_the_finest_or_the_coarsest() {
        let levels = |low| level_of(&[vec![], vec![model::Geometry { vertices: model::Words { offset: 0, count: 0 }, triangles: model::Words { offset: 0, count: 0 }, material: 0, part: 0 }], vec![], vec![]], low);
        assert_eq!((levels(false), levels(true)), (1, 1));
    }
}

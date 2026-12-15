//! Models put together: a vehicle with its wheels and parts, a weapon
//! with its attachments, a character (or an animal) from its parts.
//!
//! What joins the pieces, and how firm each rule is:
//!
//! * **Names the images state** (read at run time, never kept). A
//!   vehicle's body is a fragment `<name>_hi` with a `<name>_mid` beside
//!   it and a skeleton of [`VEHICLE_BONES`] or more; the fragments named
//!   `<name>_<word>...` are its parts, `<word>` their slot (a guess from
//!   the names: `bumf`, `bonnet`, `pickup`, ...). Wheels are shared:
//!   `rim_<family>_<NNN>` and `tyre_<family>_<NNN>`, turned about x, of
//!   one size in their own space (a rim's damage bones stand half a
//!   unit from the axle, a car tyre reaches 0.79): scaled so that the
//!   tyre's own box reaches the wheel's radius.
//! * **Bone names, firm.** A vehicle's wheels stand at its bones
//!   `wheel_lf`, `wheel_rf`, ... A weapon's attachment has a root bone
//!   `AAP_<slot>` (an anchor), and what it attaches to has a bone
//!   `WAP_<slot>`: the receiver carries `WAP_Barrel`, the barrel
//!   `WAP_Muzzle`. The weapon is the tree these joins make.
//! * **A shared skeleton.** A character's parts are skinned to one
//!   skeleton and stored in its bind pose, so drawn together where they
//!   are they line up; nothing moves them.
//! * **Character parts by their names (a guess for the slots).** A part
//!   is `<garment>_<body>_<NNN>_<words>`, `<body>` the body type (`mr1`
//!   a man, `fr1` a woman, `mb1`, `mo1`, `fo1`, `mk1`, ...). The garment
//!   word says the slot ([`Slot::of`]); `<NNN>` with the garment is the
//!   drawable, the words after it the variant (fit, length, `full`,
//!   `alt_00`, `cull_00`). A named character's parts carry its name
//!   before the garment (`cs_<name>_head_mr1_...`). An animal is
//!   `cr<x>_<species>_<kind>_<sex>_<NN>`, its parts that name followed
//!   by the part (`_body_00`, `_head_00`, `_fur_body_short_00`).
//!
//! The title's own lists of which parts go together (a vehicle's kit, a
//! ped's variation data, a weapon's components) are not among the plain
//! payloads: the directories' types were checked by the hashes of their
//! usual names, and none of them is there.

use std::collections::{BTreeMap, HashMap};

use crate::mesh::Mesh;
use crate::scene::{Loaded, Part};
use crate::skeleton::Skeleton;

/// Rows of a 3 by 4 matrix: a point of a piece's space to the
/// assembly's.
pub type Matrix = [[f32; 4]; 3];

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

/// A vehicle body's skeleton has at least this many bones.
pub const VEHICLE_BONES: u16 = 40;

/// `a` after `b`: a point moved by `b`, then by `a`.
pub fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            let rotated: f32 = (0..3).map(|k| a[r][k] * b[k][c]).sum();
            if c == 3 { rotated + a[r][3] } else { rotated }
        })
    })
}

pub fn apply(m: &Matrix, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
}

/// A direction moved by `m` (no translation).
pub fn apply_direction(m: &Matrix, v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// A uniform scale.
pub fn scale(s: f32) -> Matrix {
    [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0]]
}

/// A turn by half a circle about the up axis.
pub const HALF_TURN: Matrix = [[-1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

/// The inverse of a matrix whose 3 by 3 part is a turn times a uniform
/// scale (what the joins here make).
pub fn inverse_rigid(m: &Matrix) -> Matrix {
    let s2: f32 = (0..3).map(|r| m[r][0] * m[r][0]).sum::<f32>().max(1e-20);
    let t: [[f32; 3]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| m[c][r] / s2));
    std::array::from_fn(|r| {
        let moved: f32 = (0..3).map(|k| t[r][k] * m[k][3]).sum();
        [t[r][0], t[r][1], t[r][2], -moved]
    })
}

fn determinant(m: &Matrix) -> f32 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// `mesh` moved by `m`: points, normals, tangents; a mirror turns the
/// triangles round so that they keep facing out.
pub fn transformed(mesh: &Mesh, m: &Matrix) -> Mesh {
    let unit = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 1e-20 { v.map(|c| c / l) } else { [0.0, 0.0, 1.0] }
    };
    let mirrored = determinant(m) < 0.0;
    let turned = |t: [f32; 4]| {
        let d = unit(apply_direction(m, [t[0], t[1], t[2]]));
        // A mirror turns the bitangent round as well.
        [d[0], d[1], d[2], if mirrored { -t[3] } else { t[3] }]
    };
    Mesh {
        points: mesh.points.iter().map(|&p| apply(m, p)).collect(),
        normals: mesh.normals.iter().map(|&n| unit(apply_direction(m, n))).collect(),
        tangents: mesh.tangents.iter().map(|&t| turned(t)).collect(),
        tangents2: mesh.tangents2.iter().map(|&t| turned(t)).collect(),
        triangles: if mirrored { mesh.triangles.iter().map(|t| [t[0], t[2], t[1]]).collect() } else { mesh.triangles.clone() },
        ..mesh.clone()
    }
}

/// Models placed by matrices merged into one model (for an export). It
/// keeps the archive the pieces were read from where they all agree
/// (whose texture dictionaries its textures are looked up in first).
pub fn merge(pieces: impl IntoIterator<Item = (Loaded, Matrix)>) -> Loaded {
    let mut out = Loaded::default();
    let mut archives = Vec::new();
    for (loaded, matrix) in pieces {
        let base = out.materials.len();
        out.parts.extend(loaded.parts.iter().map(|p| Part { mesh: transformed(&p.mesh, &matrix), material: p.material + base }));
        out.materials.extend(loaded.materials);
        out.unread += loaded.unread;
        out.name = out.name.or(loaded.name);
        archives.push(loaded.archive);
    }
    archives.dedup();
    if let [Some(archive)] = archives.as_slice() {
        out.archive = Some(archive.clone());
    }
    out
}

/// A name without the ending images give theirs (`.#ft`, `.#dr`).
pub fn stem(name: &str) -> &str {
    match name.rfind(".#") {
        Some(dot) if dot + 4 == name.len() => &name[..dot],
        _ => name,
    }
}

/// The level of detail a name's ending says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Plain,
    Hi,
    Mid,
}

/// A stem split into the name without its detail ending and the detail.
pub fn detail(stem: &str) -> (&str, Detail) {
    if let Some(base) = stem.strip_suffix("_hi") {
        (base, Detail::Hi)
    } else if let Some(base) = stem.strip_suffix("_mid") {
        (base, Detail::Mid)
    } else {
        (stem, Detail::Plain)
    }
}

/// What the grouping reads of a model.
#[derive(Debug, Clone, Copy)]
pub struct Entry<'a> {
    /// Its number in the world's list.
    pub model: u32,
    /// The name its image states.
    pub name: &'a str,
    pub bones: u16,
    pub fragment: bool,
    /// Bytes of its image (of images of one name a character takes the
    /// largest: the archive keeps a part three times, the finest second).
    pub bytes: u64,
}

/// The models of one name at each level of detail: `<name>_hi`,
/// `<name>_mid` and `<name>` (the first of each, in the list's order).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lods {
    pub hi: Option<u32>,
    pub mid: Option<u32>,
    pub plain: Option<u32>,
}

impl Lods {
    fn put(&mut self, detail: Detail, model: u32) {
        let slot = match detail {
            Detail::Hi => &mut self.hi,
            Detail::Mid => &mut self.mid,
            Detail::Plain => &mut self.plain,
        };
        slot.get_or_insert(model);
    }

    /// The model for the high detail (`_hi`, else the plain, else `_mid`)
    /// or the low (`_mid`, else the plain, else `_hi`).
    pub fn pick(&self, high: bool) -> Option<u32> {
        if high { self.hi.or(self.plain).or(self.mid) } else { self.mid.or(self.plain).or(self.hi) }
    }

    /// The model seen from afar: the plain (the far model: a vehicle's
    /// `<name>` is one lod-shaded body, the evaluator's feed on the
    /// vehicle shaders, 9.7), else `_mid`; never `_hi`.
    pub fn distant(&self) -> Option<u32> {
        self.plain.or(self.mid)
    }

    pub fn any(&self) -> bool {
        self.hi.is_some() || self.mid.is_some() || self.plain.is_some()
    }
}

/// Every name's models by detail, with the most bones any of them has
/// and whether one is a fragment.
fn by_base<'a>(entries: &[Entry<'a>]) -> BTreeMap<&'a str, (Lods, u16, bool)> {
    let mut out: BTreeMap<&str, (Lods, u16, bool)> = BTreeMap::new();
    for e in entries {
        let (base, d) = detail(stem(e.name));
        if base.is_empty() {
            continue;
        }
        let slot = out.entry(base).or_default();
        slot.0.put(d, e.model);
        slot.1 = slot.1.max(e.bones);
        slot.2 |= e.fragment;
    }
    out
}

// ----------------------------------------------------------------------
// Vehicles

/// A part of a vehicle: `<vehicle>_<slot>_<rest>`.
#[derive(Debug, Clone, PartialEq)]
pub struct VehiclePart {
    /// The name after the vehicle's.
    pub name: String,
    /// Its first word: what it is (a guess from the names).
    pub slot: String,
    pub lods: Lods,
    pub bones: u16,
}

impl VehiclePart {
    /// The parts of which one at a time is shown: the liveries, and the
    /// damaged versions of one panel (`dmg_bonnet_01` to `_05`); `None`
    /// for a part shown with any other.
    pub fn exclusive(&self) -> Option<String> {
        if self.slot == "livery" {
            return Some("livery".to_owned());
        }
        damaged_panel(&self.name).map(|panel| format!("dmg {panel}"))
    }

    /// A piece of the body (a pickup's bed with its lights and doors)
    /// rather than an optional extra: a skeleton of its own of many bones.
    pub fn is_body(&self) -> bool {
        self.bones >= 20
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vehicle {
    pub name: String,
    pub body: Lods,
    pub bones: u16,
    pub parts: Vec<VehiclePart>,
}

/// A rim or a tyre.
#[derive(Debug, Clone, PartialEq)]
pub struct Wheel {
    pub name: String,
    /// The word after `rim_` or `tyre_` (`sport`, `offroad`, `bicycle`).
    pub family: String,
    pub lods: Lods,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Garage {
    pub vehicles: Vec<Vehicle>,
    pub rims: Vec<Wheel>,
    pub tyres: Vec<Wheel>,
}

impl Garage {
    /// A rim (`rims`) or a tyre for a vehicle: of a family a word of the
    /// vehicle's parts or name says (most parts `offr`: offroad or truck; a
    /// bike: motorbike), else street rims and car tyres, else the first.
    pub fn suggest(list: &[Wheel], vehicle: &Vehicle, rims: bool) -> Option<usize> {
        let offroad = vehicle.parts.iter().filter(|p| p.name.contains("offr")).count() * 2 > vehicle.parts.len().max(1);
        let bike = vehicle.name.contains("bike");
        let plain: &[&str] = if rims { &["street", "sport"] } else { &["car"] };
        let wanted: &[&str] = if offroad {
            &["offroad", "truck"]
        } else if bike {
            &["motorbike"]
        } else {
            plain
        };
        let found = |family: &str| list.iter().position(|w| w.family == family);
        wanted.iter().chain(plain).find_map(|f| found(f)).or((!list.is_empty()).then_some(0))
    }
}

/// The wheels of `names`: `rim_...` and `tyre_...`.
fn wheels(bases: &BTreeMap<&str, (Lods, u16, bool)>, prefix: &str) -> Vec<Wheel> {
    bases
        .iter()
        .filter_map(|(base, (lods, _, _))| {
            let rest = base.strip_prefix(prefix)?;
            let family = rest.split('_').next().unwrap_or_default().to_owned();
            Some(Wheel { name: (*base).to_owned(), family, lods: *lods })
        })
        .collect()
}

/// Vehicles, rims and tyres among `entries`.
pub fn garage(entries: &[Entry]) -> Garage {
    let bases = by_base(entries);
    let is_body = |lods: &Lods, bones: u16, fragment: bool| lods.hi.is_some() && lods.mid.is_some() && bones >= VEHICLE_BONES && fragment;
    let bodies: Vec<&str> = bases.iter().filter(|(_, (l, b, f))| is_body(l, *b, *f)).map(|(n, _)| *n).collect();
    let mut vehicles: Vec<Vehicle> = bodies
        .iter()
        .map(|&name| {
            let (lods, bones, _) = bases[name];
            Vehicle { name: name.to_owned(), body: lods, bones, parts: Vec::new() }
        })
        .collect();
    let index: HashMap<&str, usize> = bodies.iter().enumerate().map(|(i, n)| (*n, i)).collect();
    for (base, (lods, bones, fragment)) in &bases {
        if index.contains_key(base) || !fragment {
            continue;
        }
        // The longest vehicle name this one starts with, then `_`.
        let mut owner = None;
        for (at, _) in base.match_indices('_') {
            if let Some(&v) = index.get(&base[..at]) {
                owner = Some((v, at));
            }
        }
        let Some((v, at)) = owner else {
            continue;
        };
        let name = base[at + 1..].to_owned();
        // A livery (`<place>_livery`: a golf cart's club colours) is a
        // part of its own slot, one at a time.
        let slot = if name.ends_with("_livery") { "livery".to_owned() } else { name.split('_').next().unwrap_or_default().to_owned() };
        vehicles[v].parts.push(VehiclePart { name, slot, lods: *lods, bones: *bones });
    }
    Garage { vehicles, rims: wheels(&bases, "rim_"), tyres: wheels(&bases, "tyre_") }
}

/// A wheel bone's name: `wheel_lf`, `wheel_rr`, `wheel_lm1`, `wheel_f`.
pub fn is_wheel_bone(name: &str) -> bool {
    let Some(rest) = name.to_ascii_lowercase().strip_prefix("wheel_").map(str::to_owned) else {
        return false;
    };
    let side = |c: u8| c == b'l' || c == b'r';
    let end = |c: u8| c == b'f' || c == b'r' || c == b'm';
    let b = rest.as_bytes();
    match b {
        [e] => *e == b'f' || *e == b'r',
        [s, e, digits @ ..] => side(*s) && end(*e) && digits.iter().all(u8::is_ascii_digit),
        _ => false,
    }
}

/// Whether a wheel bone is on the right (its wheel turned half a circle).
pub fn right_side(name: &str) -> bool {
    name.to_ascii_lowercase().strip_prefix("wheel_").is_some_and(|r| r.len() >= 2 && r.starts_with('r'))
}

/// Where each wheel of a vehicle stands: its bone's frame scaled by
/// `size`, turned half a circle on the right.
pub fn wheel_frames(skeleton: &Skeleton, size: f32) -> Vec<(String, Matrix)> {
    skeleton
        .bones
        .iter()
        .filter_map(|b| {
            let name = b.name.as_deref()?;
            if !is_wheel_bone(name) {
                return None;
            }
            let mut m = mul(&b.matrix(), &scale(size));
            if right_side(name) {
                m = mul(&m, &HALF_TURN);
            }
            Some((name.to_owned(), m))
        })
        .collect()
}

/// A wheel's radius from a vehicle's wheels: the distance from the front
/// axle to the rear times 0.07 and 0.12 m, within 0.28 to 0.55 m (a guess: the
/// tyre's size is in the title's vehicle data, which is not plain).
pub fn wheel_radius(frames: &[(String, Matrix)]) -> f32 {
    let ys: Vec<f32> = frames.iter().map(|(_, m)| m[1][3]).collect();
    let (lo, hi) = ys.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &y| (lo.min(y), hi.max(y)));
    if ys.len() < 2 {
        return 0.33;
    }
    (0.07 * (hi - lo) + 0.12).clamp(0.28, 0.55)
}

/// Bones of a vehicle a part of the slot `slot` is attached to, the first
/// found taken (a guess from the names; without one the part stands in
/// the vehicle's own space).
pub fn attach_bones(slot: &str) -> &'static [&'static str] {
    match slot {
        "bonnet" | "hood" => &["bonnet"],
        "pickup" | "truckbed" | "tb" | "bed" | "bumr" | "towbar" => &["mod_bed_attach", "boot"],
        "boot" | "spoiler" | "wing" => &["boot", "boot_spoiler_attach"],
        "bumf" | "bullbar" | "skidplate" => &["bumper_f"],
        "exhaust" => &["mod_attach_exhaust_rr", "exhaust"],
        "roof" | "aerial" => &["roof", "roof_accessories_attach"],
        _ => &[],
    }
}

// ----------------------------------------------------------------------
// Weapons

/// An attachment: `<weapon>_<slot>_<NN>`, or a shared one `w_at_...`.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponPart {
    pub name: String,
    /// The word after the weapon's name (`barrel`, `mag`, `sight`); for a
    /// shared one the word after `w_at_`. Which bone it joins is its own
    /// root bone's (`AAP_<slot>`), read when the weapon is put together.
    pub slot: String,
    pub lods: Lods,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Weapon {
    pub name: String,
    pub body: Lods,
    pub parts: Vec<WeaponPart>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Armoury {
    pub weapons: Vec<Weapon>,
    /// The shared attachments (`w_at_...`: optics, suppressors, lights).
    pub shared: Vec<WeaponPart>,
}

/// A weapon's name: `w_<class>_<name>_<NN>` (not ammunition).
fn is_weapon_name(base: &str) -> bool {
    let words: Vec<&str> = base.split('_').collect();
    words.len() == 4
        && words[0] == "w"
        && !matches!(words[1], "ammo" | "at")
        && words[3].len() == 2
        && words[3].bytes().all(|b| b.is_ascii_digit())
}

/// Weapons and their attachments among `entries`.
pub fn armoury(entries: &[Entry]) -> Armoury {
    let bases = by_base(entries);
    let mut weapons: Vec<Weapon> =
        bases.iter().filter(|(b, _)| is_weapon_name(b)).map(|(b, (lods, _, _))| Weapon { name: (*b).to_owned(), body: *lods, parts: Vec::new() }).collect();
    let index: HashMap<String, usize> = weapons.iter().enumerate().map(|(i, w)| (w.name.clone(), i)).collect();
    let mut shared = Vec::new();
    for (base, (lods, _, _)) in &bases {
        if let Some(rest) = base.strip_prefix("w_at_") {
            let slot = rest.split('_').find(|w| !matches!(*w, "ar" | "pi" | "sg" | "sr" | "smg" | "mg")).unwrap_or(rest).to_owned();
            shared.push(WeaponPart { name: (*base).to_owned(), slot, lods: *lods });
            continue;
        }
        let words: Vec<&str> = base.split('_').collect();
        if words.len() < 6 || words[0] != "w" {
            continue;
        }
        let owner = words[..4].join("_");
        if let Some(&w) = index.get(&owner) {
            let slot = words[4].to_owned();
            weapons[w].parts.push(WeaponPart { name: words[4..].join("_"), slot, lods: *lods });
        }
    }
    Armoury { weapons, shared }
}

/// The slot a root bone anchors: `AAP_Barrel` → `barrel`.
pub fn anchor(skeleton: &Skeleton) -> Option<String> {
    let root = skeleton.bones.first()?.name.as_deref()?;
    let rest = root.strip_prefix("AAP_").or_else(|| root.strip_prefix("aap_"))?;
    Some(rest.to_ascii_lowercase())
}

/// The attach points a skeleton offers: `WAP_<slot>` bones by slot.
pub fn attach_points(skeleton: &Skeleton) -> Vec<(String, Matrix)> {
    skeleton
        .bones
        .iter()
        .filter_map(|b| {
            let name = b.name.as_deref()?;
            let rest = name.strip_prefix("WAP_").or_else(|| name.strip_prefix("wap_"))?;
            Some((rest.to_ascii_lowercase(), b.matrix()))
        })
        .collect()
}

// ----------------------------------------------------------------------
// Characters and animals

/// A character's slot, told from the garment word (a guess from the
/// names; the title's variation data is not plain).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    Head,
    Eyes,
    Teeth,
    Hair,
    FacialHair,
    BodyHair,
    Body,
    Hands,
    Feet,
    Top,
    Outer,
    FullBody,
    Bottoms,
    Shoes,
    Hat,
    Glasses,
    Mask,
    Neck,
    Wrists,
    Piercings,
    Gloves,
    Bags,
    Gear,
    Other,
}

impl Slot {
    pub const ALL: [Slot; 24] = [
        Slot::Head,
        Slot::Eyes,
        Slot::Teeth,
        Slot::Hair,
        Slot::FacialHair,
        Slot::BodyHair,
        Slot::Body,
        Slot::Hands,
        Slot::Feet,
        Slot::Top,
        Slot::Outer,
        Slot::FullBody,
        Slot::Bottoms,
        Slot::Shoes,
        Slot::Hat,
        Slot::Glasses,
        Slot::Mask,
        Slot::Neck,
        Slot::Wrists,
        Slot::Piercings,
        Slot::Gloves,
        Slot::Bags,
        Slot::Gear,
        Slot::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Slot::Head => "head",
            Slot::Eyes => "eyes",
            Slot::Teeth => "teeth",
            Slot::Hair => "hair",
            Slot::FacialHair => "facial hair",
            Slot::BodyHair => "body hair",
            Slot::Body => "body",
            Slot::Hands => "hands",
            Slot::Feet => "feet",
            Slot::Top => "top",
            Slot::Outer => "jacket",
            Slot::FullBody => "full body",
            Slot::Bottoms => "legs",
            Slot::Shoes => "shoes",
            Slot::Hat => "hat",
            Slot::Glasses => "glasses",
            Slot::Mask => "mask",
            Slot::Neck => "neck",
            Slot::Wrists => "wrists",
            Slot::Piercings => "piercings",
            Slot::Gloves => "gloves",
            Slot::Bags => "bags",
            Slot::Gear => "belts and gear",
            Slot::Other => "other",
        }
    }

    /// The slot a garment word says, by the word it starts with.
    pub fn of(garment: &str) -> Slot {
        const WORDS: [(&str, Slot); 65] = [
            ("head", Slot::Head),
            // A shell over the head (the eyes' wet layer), not the eyes.
            ("eyecaps", Slot::Other),
            ("eyes", Slot::Eyes),
            ("teethaccs", Slot::Other),
            ("teeth", Slot::Teeth),
            ("hairaccs", Slot::Other),
            ("hair", Slot::Hair),
            ("beard", Slot::FacialHair),
            ("mustache", Slot::FacialHair),
            ("chops", Slot::FacialHair),
            ("chin", Slot::FacialHair),
            ("stubble", Slot::FacialHair),
            ("brows", Slot::FacialHair),
            ("lashes", Slot::FacialHair),
            ("bodyhair", Slot::BodyHair),
            ("chesthair", Slot::BodyHair),
            ("armpithair", Slot::BodyHair),
            ("leghair", Slot::BodyHair),
            ("genitalhair", Slot::BodyHair),
            ("bodypiercings", Slot::Piercings),
            ("bodychain", Slot::Neck),
            ("body", Slot::Body),
            ("hand", Slot::Hands),
            ("fingernails", Slot::Other),
            ("feet", Slot::Feet),
            ("basetops", Slot::Top),
            ("tshirt", Slot::Top),
            ("tanktop", Slot::Top),
            ("shirt", Slot::Top),
            // Before `bra`, which it starts with.
            ("bracelet", Slot::Wrists),
            ("bra", Slot::Top),
            ("bodice", Slot::Top),
            ("sweatshirt", Slot::Top),
            ("hoodie", Slot::Outer),
            ("jacket", Slot::Outer),
            ("coat", Slot::Outer),
            ("gilet", Slot::Outer),
            ("vest", Slot::Outer),
            ("dress", Slot::FullBody),
            ("fullbody", Slot::FullBody),
            ("swimsuit", Slot::FullBody),
            ("costume", Slot::FullBody),
            ("apron", Slot::FullBody),
            ("pants", Slot::Bottoms),
            ("shorts", Slot::Bottoms),
            ("skirt", Slot::Bottoms),
            ("basebottoms", Slot::Bottoms),
            ("undies", Slot::Bottoms),
            ("shoes", Slot::Shoes),
            ("boots", Slot::Shoes),
            ("socks", Slot::Shoes),
            ("hat", Slot::Hat),
            ("helmet", Slot::Hat),
            ("shades", Slot::Glasses),
            ("specs", Slot::Glasses),
            ("goggles", Slot::Glasses),
            ("masks", Slot::Mask),
            ("necklace", Slot::Neck),
            ("neckwear", Slot::Neck),
            ("watch", Slot::Wrists),
            ("rings", Slot::Wrists),
            ("piercing", Slot::Piercings),
            ("gloves", Slot::Gloves),
            ("backpack", Slot::Bags),
            ("bagstrap", Slot::Bags),
        ];
        const GEAR: [&str; 9] = ["belt", "armor", "holster", "badge", "patch", "pins", "gunstrap", "sling", "suspenders"];
        let g = garment.rsplit('_').next().unwrap_or(garment);
        if let Some((_, slot)) = WORDS.iter().find(|(w, _)| g.starts_with(w)) {
            return *slot;
        }
        if GEAR.iter().any(|w| g.starts_with(w)) {
            return Slot::Gear;
        }
        Slot::Other
    }

    /// Whether a character is shown with this slot filled at first.
    pub fn worn_at_first(self) -> bool {
        matches!(self, Slot::Head | Slot::Eyes | Slot::Teeth | Slot::Hair | Slot::Hands | Slot::Feet | Slot::Top | Slot::Bottoms | Slot::Shoes)
    }
}

/// One drawable of a slot and its variants.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawable {
    /// `tshirtcrewneck 000` (or an animal part's name).
    pub label: String,
    /// Each variant's words and model (the first image of that name: the
    /// one with the most detail, as the archive orders them).
    pub variants: Vec<(String, u32)>,
}

/// A slot of a character or animal: a slot of [`Slot`], or for an
/// animal the part's words.
#[derive(Debug, Clone, PartialEq)]
pub struct PedSlot {
    pub slot: Slot,
    /// The slot's name shown (the animal part's own words).
    pub label: String,
    pub drawables: Vec<Drawable>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ped {
    /// `mr1` (a body type), `cs_someone mr1` (a named character with its
    /// body type), or an animal's name.
    pub name: String,
    pub animal: bool,
    pub slots: Vec<PedSlot>,
    /// The model whose skeleton is the whole one the parts are skinned to
    /// (each part carries only its own few extra bones): for people the
    /// body type's `ambient_<sex>body` (a guess by the names: its 560 or
    /// 596 bones stand where the parts' meshes are), for an animal its
    /// base.
    pub skeleton: Option<u32>,
    /// Coarse shells of hair (`slod_hair<style>_<body>_<NNN>`, the
    /// distant stand-ins), by style word: the only hair geometry among
    /// the plain payloads (the hair drawables are placeholders of one
    /// triangle). Drawn where a hair is worn. An adult female body
    /// type without shells of its own borrows another's.
    pub hair_shells: Vec<(String, u32)>,
    /// The skeleton of the body type borrowed shells were made for (to
    /// move them by the difference of the heads); `None` for its own.
    pub shells_skeleton: Option<u32>,
    /// Eyes for a head that has none of its own (a named character's
    /// head without an `eyes` variant): the body type's eyes of a head of
    /// the same people (`lat`, `afr`, ...), else of its first head. The
    /// eyes sit in the shared skeleton's sockets, so they fit any head.
    pub spare_eyes: Option<u32>,
    /// The low-detail heads whose colour maps are pictures of this
    /// character's face (`face::paint`), not worn: a named character's
    /// own (`cs_<name>_legacyheadcs_...`); for a story player, every
    /// named character's of its body type, the one nearest its head's
    /// shape to be taken (its cutscene self).
    pub face_stand_ins: Vec<u32>,
}

/// The eyes a head drawable carries: its variant whose words name the
/// eyes (`m_eyes_full`), not the wet layer over them (`eyecap`).
pub fn eyes_variant(head: &Drawable) -> Option<u32> {
    variant_with(head, "eyes")
}

/// A head's variant whose words include `word`.
fn variant_with(head: &Drawable, word: &str) -> Option<u32> {
    head.variants.iter().find(|(words, _)| words.split('_').any(|w| w == word)).map(|(_, m)| *m)
}

/// [`Ped::spare_eyes`] for a character whose heads are `own` from the
/// body type's heads `generic`.
fn spare_eyes(own: &[Drawable], generic: &[Drawable]) -> Option<u32> {
    if own.iter().any(|d| eyes_variant(d).is_some()) {
        return None;
    }
    // The head's people: the word after its number (`head 000 lat`).
    let people = own.first().and_then(|d| d.label.split(' ').nth(2));
    let alike = generic.iter().filter(|d| people.is_some_and(|p| d.label.split(' ').nth(2) == Some(p)));
    alike.chain(generic).find_map(eyes_variant)
}

/// An adult female body type (`fr1`, `fb1`, `fo1`, `fsk1`; not a girl's
/// or an infant's): one that may wear another's hair shells.
fn adult_female(body: &str) -> bool {
    body.starts_with('f') && !matches!(body.get(1..2), Some("c" | "i" | "k"))
}

/// The model of the whole skeleton a body type's parts are skinned to:
/// `ambient_malebody` for `m..`, `ambient_femalebody` for `f..`, the big
/// bodies (`mb1`, `fb1`) `ambient_malebb` and `ambient_femalebb`, a kid's
/// (`mk1`, `mc1`, `fc1`) `ambient_kidbody`, an infant's `ambient_infantbody`.
pub fn skeleton_name(body: &str) -> &'static str {
    let male = body.starts_with('m');
    match &body[1..body.len().saturating_sub(1)] {
        "b" if male => "ambient_malebb",
        "b" => "ambient_femalebb",
        "k" | "c" => "ambient_kidbody",
        "i" => "ambient_infantbody",
        _ if male => "ambient_malebody",
        _ => "ambient_femalebody",
    }
}

/// A body type's word: `mr1`, `fr1`, `msk1`, `fc1`.
pub fn is_body_type(word: &str) -> bool {
    let b = word.as_bytes();
    (3..=4).contains(&b.len())
        && (b[0] == b'm' || b[0] == b'f')
        && b[1..b.len() - 1].iter().all(u8::is_ascii_lowercase)
        && b[b.len() - 1].is_ascii_digit()
}

/// A character part's name split: (owner, body type, garment, number,
/// the variant's words). The owner is a named character's name (`cs_x`,
/// `hc_x`) or empty.
pub fn split_part(stem: &str) -> Option<(String, &str, String, String, String)> {
    let words: Vec<&str> = stem.split('_').collect();
    let at = words.iter().position(|w| is_body_type(w))?;
    if at == 0 {
        return None;
    }
    // A head names its people before its number (`head_mr1_abc_000`):
    // that word belongs to the drawable.
    let digits = |n: &&str| n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit());
    let k = (at + 1..(at + 3).min(words.len())).find(|&k| digits(&words[k]))?;
    let number = if k == at + 1 { words[k].to_owned() } else { format!("{} {}", words[k], words[at + 1..k].join(" ")) };
    let named = matches!(words[0], "cs" | "hc") || player_owner(stem).is_some();
    let (owner, garment) = if named && at >= 3 { (words[..at - 1].join("_"), words[at - 1].to_owned()) } else { (String::new(), words[..at].join("_")) };
    if named && owner.is_empty() {
        return None;
    }
    Some((owner, words[at], garment, number, words[k + 1..].join("_")))
}

/// Parts of a character that are physics or stand-ins, not drawn.
fn left_out(stem: &str) -> bool {
    let player_story = player_owner(stem).is_some();
    ["char_", "slod_", "gore", "player_", "defaultmale", "defaultfemale", "a_head_base", "mannequin"].iter().any(|p| stem.starts_with(p)) && !player_story
}

/// The player character a part is of (`player_story000_00_head_fr1_...`
/// → `player_story000_00`): the story's protagonists' own parts, their
/// heads shaped to their likeness (the template moved by their face's
/// offsets) and their wardrobes.
fn player_owner(stem: &str) -> Option<&str> {
    let rest = stem.strip_prefix("player_story")?;
    let digits = |s: &str, n: usize| s.len() >= n && s.as_bytes()[..n].iter().all(u8::is_ascii_digit);
    // `storyNNN_NN_`: three digits, an underscore, two digits, an underscore.
    (digits(rest, 3) && rest.as_bytes().get(3) == Some(&b'_') && digits(&rest[4..], 2) && rest.as_bytes().get(6) == Some(&b'_')).then(|| &stem[..stem.len() - rest.len() + 6])
}

/// An animal's name and part: `crm_goat_wild_f_00_body_00` →
/// (`crm_goat_wild_f_00`, `body`). The base without a part is the animal
/// itself (its part `base`).
pub fn split_animal(stem: &str) -> Option<(String, String)> {
    let words: Vec<&str> = stem.split('_').collect();
    if words.first().is_none_or(|w| !(w.len() == 3 && w.starts_with("cr"))) {
        return None;
    }
    // The sex then a two-digit number end the animal's name.
    let at = (1..words.len().saturating_sub(1)).find(|&i| matches!(words[i], "m" | "f") && words[i + 1].len() == 2 && words[i + 1].bytes().all(|b| b.is_ascii_digit()))?;
    let base = words[..at + 2].join("_");
    let part = &words[at + 2..];
    let part = match part {
        [] => "base".to_owned(),
        [p @ .., last] if last.len() == 2 && last.bytes().all(|b| b.is_ascii_digit()) && !p.is_empty() => p.join("_"),
        p => p.join("_"),
    };
    Some((base, part))
}

/// A character's slots: slot → drawable label → variants.
type Slots = BTreeMap<Slot, BTreeMap<String, Vec<(String, u32)>>>;
/// An animal's slots: part → (part's words, model).
type Parts = BTreeMap<String, Vec<(String, u32)>>;

/// The people's parts by (owner, body type) and the animals' by animal,
/// and the models whose skeletons are the whole ones, by name.
#[derive(Default)]
struct Gathered<'a> {
    people: BTreeMap<(String, String), Slots>,
    animals: BTreeMap<String, Parts>,
    holders: HashMap<&'a str, u32>,
    /// Hair shells by body type: (style word, model).
    shells: BTreeMap<String, Vec<(String, u32)>>,
    /// The named characters' low-detail heads by (owner, body type).
    stand_ins: HashMap<(String, String), u32>,
}

impl<'a> Gathered<'a> {
    fn of(entries: &[Entry<'a>]) -> Gathered<'a> {
        let mut out = Gathered::default();
        let mut seen = std::collections::HashSet::new();
        // Of the images of one name, the largest.
        let mut best: HashMap<&str, (u32, u64)> = HashMap::new();
        for e in entries.iter().filter(|e| !e.fragment) {
            let b = best.entry(stem(e.name)).or_insert((e.model, e.bytes));
            if e.bytes > b.1 {
                *b = (e.model, e.bytes);
            }
        }
        for e in entries {
            let stem = stem(e.name);
            if stem.starts_with("ambient_") {
                out.holders.entry(stem).or_insert(e.model);
            }
            if let Some((_, body, garment, _, _)) = stem.strip_prefix("slod_").filter(|s| s.starts_with("hair")).and_then(split_part) {
                out.shells.entry(body.to_owned()).or_default().push((garment, e.model));
            }
            // The people's fragments are physics shapes (a biped's bounds,
            // a helmet's plane 25 m across), not parts to wear; an animal's
            // base is a fragment, the skeleton its parts are skinned to.
            let animal_base = e.fragment && split_animal(stem).is_some_and(|(_, part)| part == "base");
            if (!e.fragment || animal_base) && !stem.is_empty() && !left_out(stem) && seen.insert(stem) {
                out.add(stem, best.get(stem).map_or(e.model, |b| b.0));
            }
        }
        out
    }

    fn add(&mut self, stem: &str, model: u32) {
        if let Some((base, part)) = split_animal(stem) {
            // `fur_body_short` and `fur_body_rare` are two of one slot.
            let words: Vec<&str> = part.split('_').collect();
            let slot = if words.len() >= 3 { words[..2].join("_") } else { part.clone() };
            self.animals.entry(base).or_default().entry(slot).or_default().push((part, model));
        } else if let Some((owner, body, garment, number, rest)) = split_part(stem) {
            // A cutscene character's low-detail stand-ins (`legacyheadcs`,
            // `legacypedcs`, `legacyhaircs`) are not parts to wear; its
            // head's is kept for the picture of its face.
            if garment.starts_with("legacy") {
                if garment == "legacyheadcs" {
                    self.stand_ins.entry((owner, body.to_owned())).or_insert(model);
                }
                return;
            }
            let label = format!("{} {number}", garment.replace('_', " "));
            let variant = if rest.is_empty() { "plain".to_owned() } else { rest };
            let slots = self.people.entry((owner, body.to_owned())).or_default();
            slots.entry(Slot::of(&garment)).or_default().entry(label).or_default().push((variant, model));
        }
    }
}

/// A character's slots as shown: each drawable's variants with `full`
/// first (the whole garment, not one cut under another) and the fewest
/// words first (a head's own `m_full` before its eyes' `m_eyes_full`).
fn ped_slots(slots: Slots) -> Vec<PedSlot> {
    let order = |v: &String| (v.contains("tattoo") || v.contains("projection"), !v.ends_with("full"), v.contains("cull"), v.split('_').count(), v.clone());
    slots
        .into_iter()
        .map(|(slot, drawables)| PedSlot {
            slot,
            label: slot.name().to_owned(),
            drawables: drawables
                .into_iter()
                .map(|(label, mut variants)| {
                    variants.sort_by_key(|(v, _)| order(v));
                    Drawable { label, variants }
                })
                .collect(),
        })
        .collect()
}

/// An animal's slots: one per part word, each part a drawable.
fn animal_slots(parts: Parts) -> Vec<PedSlot> {
    parts
        .into_iter()
        .map(|(part, variants)| PedSlot {
            slot: Slot::Other,
            label: part,
            drawables: variants.into_iter().map(|(name, model)| Drawable { label: name, variants: vec![("plain".to_owned(), model)] }).collect(),
        })
        .collect()
}

/// Characters (one per body type, one per named character) and animals
/// among `entries`, which should be the people's and animals' models.
pub fn peds(entries: &[Entry]) -> Vec<Ped> {
    let gathered = Gathered::of(entries);
    let generic: HashMap<&String, &Slots> = gathered.people.iter().filter(|((o, _), _)| o.is_empty()).map(|((_, b), s)| (b, s)).collect();
    let mut out = Vec::new();
    for ((owner, body), slots) in &gathered.people {
        let mut slots = slots.clone();
        // A named character wears the body type's parts where it has none
        // of its own (hands, feet, eyes, teeth), and may wear the body
        // type's garments beside its own (a story player's wardrobe has
        // no boiler suit); its head stays its own.
        if let Some(base) = generic.get(body).filter(|_| !owner.is_empty()) {
            for (slot, drawables) in *base {
                let own = slots.entry(*slot).or_default();
                if own.is_empty() || *slot != Slot::Head {
                    for (label, variants) in drawables {
                        own.entry(label.clone()).or_insert_with(|| variants.clone());
                    }
                }
            }
        }
        let name = if owner.is_empty() { body.clone() } else { format!("{owner} {body}") };
        let borrowed = || gathered.shells.iter().find(|(b, _)| adult_female(b)).filter(|_| adult_female(body));
        let (hair_shells, shells_skeleton) = match (gathered.shells.get(body), borrowed()) {
            (Some(own), _) => (own.clone(), None),
            (None, Some((from, shells))) => (shells.clone(), gathered.holders.get(skeleton_name(from)).copied()),
            (None, None) => (Vec::new(), None),
        };
        let slots = ped_slots(slots);
        let heads = |slots: &[PedSlot]| slots.iter().find(|s| s.slot == Slot::Head).map(|s| s.drawables.clone()).unwrap_or_default();
        let generic_heads = generic.get(body).map(|s| heads(&ped_slots((*s).clone()))).unwrap_or_default();
        let spare_eyes = spare_eyes(&heads(&slots), &generic_heads);
        let face_stand_ins: Vec<u32> = if owner.starts_with("player_story") {
            gathered.stand_ins.iter().filter(|((_, b), _)| b == body).map(|(_, &m)| m).collect()
        } else {
            gathered.stand_ins.get(&(owner.clone(), body.clone())).copied().into_iter().collect()
        };
        out.push(Ped { name, animal: false, slots, skeleton: gathered.holders.get(skeleton_name(body)).copied(), hair_shells, shells_skeleton, spare_eyes, face_stand_ins });
    }
    for (base, parts) in gathered.animals {
        let skeleton = parts.get("base").and_then(|v| v.first()).map(|(_, m)| *m);
        out.push(Ped { name: base, animal: true, slots: animal_slots(parts), skeleton, hair_shells: Vec::new(), shells_skeleton: None, spare_eyes: None, face_stand_ins: Vec::new() });
    }
    out
}

/// What a character wears at first in a slot: the first drawable whose
/// garment starts with one of these words, else the first.
fn preferred(slot: Slot) -> &'static [&'static str] {
    match slot {
        Slot::Top => &["tshirt", "shirt"],
        Slot::Bottoms => &["pantsjeans", "pants"],
        Slot::Shoes => &["shoessneakers", "shoes"],
        Slot::Teeth => &["teeth 000"],
        _ => &[],
    }
}

/// Whether an animal's part is something it wears rather than its body
/// (a harness, a collar, a costume, a hat, ...): not worn at first, a
/// choice in its slot.
pub fn animal_accessory(part: &str) -> bool {
    // A word of the part's name begins or ends with one of these
    // (`collarharness`, `generic_harness`).
    const WORN: [&str; 21] = [
        "harness", "collar", "costume", "hat", "cape", "flower", "lace", "ribbon", "rope", "loop", "vest", "knife", "accessories", "tranquilizer", "bounds", "saddle", "blanket", "bridle", "reins", "bandana", "tag",
    ];
    part.split('_').any(|w| WORN.iter().any(|t| w.starts_with(t) || w.ends_with(t)))
}

/// The first variant of a drawable chosen for each slot worn at first
/// Whether an animal's part is a young one's (`fur_body_baby`): not
/// taken at first where a grown one's is offered.
pub fn animal_young(part: &str) -> bool {
    const YOUNG: [&str; 12] = ["baby", "young", "juvenile", "cub", "calf", "foal", "puppy", "kitten", "fawn", "chick", "piglet", "lamb"];
    part.split('_').any(|w| YOUNG.contains(&w))
}

/// The drawable an animal's slot shows at first: the first that is
/// neither worn (an accessory) nor a young one's, else the first not
/// worn; none where every one is worn, but for a body slot, which wears
/// the one of fewest accessory words all the same (a cat's one body is
/// `body_13_collarharness`).
fn animal_first(slot: &PedSlot) -> Option<usize> {
    let worn = |d: &Drawable| animal_accessory(&d.label);
    let grown = slot.drawables.iter().position(|d| !worn(d) && !animal_young(&d.label));
    let any = || slot.drawables.iter().position(|d| !worn(d));
    let body = || (slot.label.split('_').next() == Some("body")).then(|| (0..slot.drawables.len()).min_by_key(|&k| accessory_words(&slot.drawables[k].label))).flatten();
    grown.or_else(any).or_else(body)
}

/// How many of a part's words are an accessory's.
fn accessory_words(part: &str) -> usize {
    part.split('_').filter(|w| animal_accessory(w)).count()
}

/// (for an animal every part but its base, whose meshes the body
/// repeats).
pub fn first_choice(ped: &Ped) -> Vec<Option<(usize, usize)>> {
    ped.slots
        .iter()
        .map(|s| {
            if ped.animal {
                let worn = s.label != "base" && !animal_accessory(&s.label);
                return animal_first(s).filter(|_| worn).map(|first| (first, 0));
            }
            let worn = s.slot.worn_at_first();
            let first = preferred(s.slot).iter().find_map(|w| s.drawables.iter().position(|d| d.label.starts_with(w))).unwrap_or(0);
            (worn && !s.drawables.is_empty()).then_some((first, 0))
        })
        .collect()
}


// ----------------------------------------------------------------------
// Plans: which model stands where

/// What a placed model is in its assembly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    Body,
    /// A vehicle's part (its name), a weapon's attachment (its slot) or a
    /// character's slot.
    Part(String),
    Wheel,
    Tyre,
}

/// A model of an assembly where it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub model: u32,
    pub matrix: Matrix,
    pub role: Role,
}

/// How a vehicle is put together.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VehicleChoice {
    pub high: bool,
    /// The far models instead ([`Lods::distant`]; the body and the
    /// wheels fall back on any of theirs): a vehicle seen from afar.
    pub distant: bool,
    /// Its parts shown, by their number in [`Vehicle::parts`].
    pub parts: Vec<usize>,
    pub rim: Option<usize>,
    pub tyre: Option<usize>,
    /// The wheels' radius; the guess of [`wheel_radius`] if none.
    pub radius: Option<f32>,
    /// How far the doors, bonnet and boot are open, the front wheels
    /// turned ([`crate::rigid`]).
    pub panels: crate::rigid::Panels,
    /// The body's optional fittings hidden ([`crate::rigid::EXTRAS`], by
    /// name).
    pub hidden_extras: Vec<String>,
}


impl VehicleChoice {
    /// The model of `lods` it takes.
    fn model_of(&self, lods: &Lods) -> Option<u32> {
        if self.distant { lods.distant() } else { lods.pick(self.high) }
    }

    /// The body's own pieces, high detail, the suggested wheels.
    pub fn first(garage: &Garage, vehicle: &Vehicle) -> VehicleChoice {
        VehicleChoice {
            high: true,
            distant: false,
            parts: (0..vehicle.parts.len()).filter(|&p| vehicle.parts[p].is_body()).collect(),
            rim: Garage::suggest(&garage.rims, vehicle, true),
            tyre: Garage::suggest(&garage.tyres, vehicle, false),
            radius: None,
            panels: crate::rigid::Panels::default(),
            hidden_extras: Vec::new(),
        }
    }
}

/// The bone of the panel a damaged part replaces, by the part's name:
/// `dmg_<panel>_<NN>` (`dmg_bonnet_03`: `bonnet`, `dmg_bumper_f_02`:
/// `bumper_f`). A damaged part is stored in that bone's frame, and its
/// points name no bones (its skeleton is one bone named after it).
pub fn damaged_panel(part: &str) -> Option<&str> {
    let rest = part.strip_prefix("dmg_")?;
    Some(rest.rsplit_once('_').filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map_or(rest, |(p, _)| p))
}

/// Where a part of a vehicle stands: at the first of its slot's attach
/// bones the body has, else in the body's space. A part whose box is
/// even about x (a bumper, a bonnet) keeps x = 0: a bumper's bone may
/// stand at one end of it.
fn part_frame(slot: &str, body: &Skeleton, centred: bool) -> Matrix {
    for name in attach_bones(slot) {
        if let Some(bone) = body.find(name) {
            let mut m = bone.matrix();
            if centred {
                m[0][3] = 0.0;
            }
            return m;
        }
    }
    IDENTITY
}

/// The models of a vehicle put together as `choice` says, and the
/// wheels' radius used. `skeleton_of` reads a model's skeleton,
/// `box_of` a model's box (low, high corners).
pub fn plan_vehicle(
    garage: &Garage,
    vehicle: &Vehicle,
    choice: &VehicleChoice,
    skeleton_of: impl Fn(u32) -> Option<Skeleton>,
    box_of: impl Fn(u32) -> Option<([f32; 3], [f32; 3])>,
) -> (Vec<Placed>, f32) {
    let centred_of = |m: u32| box_of(m).is_some_and(|(low, high)| (low[0] + high[0]).abs() < 0.05);
    let mut out = Vec::new();
    let Some(body) = choice.model_of(&vehicle.body).or_else(|| vehicle.body.pick(choice.high)) else {
        return (out, 0.0);
    };
    out.push(Placed { model: body, matrix: IDENTITY, role: Role::Body });
    let skeleton = skeleton_of(body).or_else(|| vehicle.body.pick(!choice.high).and_then(&skeleton_of));
    let Some(skeleton) = skeleton else {
        return (out, 0.0);
    };
    for &p in &choice.parts {
        let Some(part) = vehicle.parts.get(p) else {
            continue;
        };
        if let Some(model) = choice.model_of(&part.lods) {
            // A damaged panel is stored in its panel bone's frame.
            let panel = damaged_panel(&part.name).and_then(|name| skeleton.find(name));
            let matrix = match panel {
                Some(bone) => {
                    let mut m = bone.matrix();
                    // As for a bumper of its slot: one even about x keeps x = 0.
                    if centred_of(model) {
                        m[0][3] = 0.0;
                    }
                    m
                }
                None => part_frame(&part.slot, &skeleton, centred_of(model)),
            };
            out.push(Placed { model, matrix, role: Role::Part(part.name.clone()) });
        }
    }
    let frames = wheel_frames(&skeleton, 1.0);
    let radius = choice.radius.unwrap_or_else(|| wheel_radius(&frames));
    // The tyre's own reach (a car tyre's 0.79) scaled to the radius.
    let tyre = choice.tyre.and_then(|k| garage.tyres.get(k)).and_then(|t| choice.model_of(&t.lods).or_else(|| t.lods.pick(false)));
    let reach = tyre.and_then(&box_of).map_or(0.79, |(_, high)| high[1].max(high[2])).max(0.05);
    for (name, frame) in &frames {
        // The front wheels turn with the steering.
        let front = name.to_ascii_lowercase().strip_prefix("wheel_").is_some_and(|r| r.as_bytes().get(1) == Some(&b'f'));
        let frame = if front { crate::rigid::steered(frame, choice.panels.steer) } else { *frame };
        let matrix = mul(&frame, &scale(radius / reach));
        for (list, pick, role) in [(&garage.rims, choice.rim, Role::Wheel), (&garage.tyres, choice.tyre, Role::Tyre)] {
            // Wheels seen from afar fall back on any of their models: few
            // have a far one, and every kind shares them.
            let wheel = pick.and_then(|k| list.get(k));
            if let Some(model) = wheel.and_then(|w| choice.model_of(&w.lods).or_else(|| w.lods.pick(false))) {
                out.push(Placed { model, matrix, role: role.clone() });
            }
        }
    }
    (out, radius)
}

/// A weapon's attachment that may fill a slot: the weapon's own (its
/// number in [`Weapon::parts`]) or a shared one (in [`Armoury::shared`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Fitting {
    Own(usize),
    Shared(usize),
}

/// How a weapon is put together: per slot (`barrel`, `muzzle`, ...) the
/// fitting chosen, `None` for an empty slot.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WeaponChoice {
    pub high: bool,
    pub picks: BTreeMap<String, Option<Fitting>>,
}

/// The fittings of a weapon by the slot their anchor bone names.
pub fn fittings(armoury: &Armoury, weapon: &Weapon, anchor_of: impl Fn(u32) -> Option<String>) -> BTreeMap<String, Vec<Fitting>> {
    let mut out: BTreeMap<String, Vec<Fitting>> = BTreeMap::new();
    for (k, part) in weapon.parts.iter().enumerate() {
        if let Some(slot) = part.lods.pick(true).and_then(&anchor_of) {
            out.entry(slot).or_default().push(Fitting::Own(k));
        }
    }
    for (k, part) in armoury.shared.iter().enumerate() {
        if let Some(slot) = part.lods.pick(true).and_then(&anchor_of) {
            out.entry(slot).or_default().push(Fitting::Shared(k));
        }
    }
    out
}

impl Armoury {
    pub fn fitting<'a>(&'a self, weapon: &'a Weapon, f: Fitting) -> &'a WeaponPart {
        match f {
            Fitting::Own(k) => &weapon.parts[k],
            Fitting::Shared(k) => &self.shared[k],
        }
    }
}

/// The anchors an attach point takes: its own slot's, and for a muzzle a
/// suppressor or a choke, for optics a scope (a guess from the names:
/// suppressors anchor at `AAP_Suppressor`, and no weapon offers a
/// `WAP_Suppressor`; optics anchor at `AAP_Scope`).
pub fn accepts(point: &str) -> Vec<&str> {
    match point {
        "muzzle" => vec!["muzzle", "suppressor", "choke"],
        "optics" => vec!["optics", "scope"],
        other => vec![other],
    }
}

/// The fittings an attach point of the slot `point` takes.
pub fn candidates(fittings: &BTreeMap<String, Vec<Fitting>>, point: &str) -> Vec<Fitting> {
    accepts(point).iter().filter_map(|s| fittings.get(*s)).flatten().copied().collect()
}

/// The models of a weapon put together: the body, then each slot an
/// attach point offers filled with the fitting chosen (the slot's first
/// own fitting where nothing is chosen; a slot only shared fittings fill
/// stays empty), placed so that its anchor meets the point. Also the
/// slots met, in the order met. `skeleton_of` reads a model's skeleton.
pub fn plan_weapon(
    armoury: &Armoury,
    weapon: &Weapon,
    fittings: &BTreeMap<String, Vec<Fitting>>,
    choice: &WeaponChoice,
    skeleton_of: impl Fn(u32) -> Option<Skeleton>,
) -> (Vec<Placed>, Vec<String>) {
    let mut out = Vec::new();
    let mut slots = Vec::new();
    let Some(body) = weapon.body.pick(choice.high) else {
        return (out, slots);
    };
    out.push(Placed { model: body, matrix: IDENTITY, role: Role::Body });
    // (model, its frame) whose attach points are still to be filled.
    let mut open = vec![(body, IDENTITY)];
    while let Some((model, frame)) = open.pop() {
        let Some(skeleton) = skeleton_of(model) else {
            continue;
        };
        for (slot, point) in attach_points(&skeleton) {
            if slots.contains(&slot) || out.len() > 64 {
                continue;
            }
            slots.push(slot.clone());
            let pick = match choice.picks.get(&slot) {
                Some(p) => *p,
                None => candidates(fittings, &slot).into_iter().find(|f| matches!(f, Fitting::Own(_))),
            };
            let Some(part) = pick.map(|f| armoury.fitting(weapon, f)) else {
                continue;
            };
            let Some(child) = part.lods.pick(choice.high) else {
                continue;
            };
            // The child's anchor (its root bone) meets the point.
            let anchor = skeleton_of(child).and_then(|s| s.bones.first().map(|b| b.matrix())).unwrap_or(IDENTITY);
            let matrix = mul(&mul(&frame, &point), &inverse_rigid(&anchor));
            out.push(Placed { model: child, matrix, role: Role::Part(slot.clone()) });
            open.push((child, matrix));
        }
    }
    (out, slots)
}

/// A character's choice: per slot of [`Ped::slots`] the drawable and
/// variant worn, if any.
pub type PedChoice = Vec<Option<(usize, usize)>>;

/// The models a character wears, each where it is stored (the bind
/// pose of the shared skeleton).
pub fn plan_ped(ped: &Ped, choice: &PedChoice) -> Vec<Placed> {
    let mut out: Vec<Placed> = ped
        .slots
        .iter()
        .zip(choice)
        .filter_map(|(slot, pick)| {
            let (d, v) = (*pick)?;
            let (_, model) = *slot.drawables.get(d)?.variants.get(v)?;
            Some(Placed { model, matrix: IDENTITY, role: Role::Part(slot.label.clone()) })
        })
        .collect();
    // A head worn wears its eyes (a variant of the head's drawable, so
    // never chosen beside it), else the character's spare eyes.
    let head = ped.slots.iter().zip(choice).find_map(|(s, c)| (s.slot == Slot::Head).then_some((s, (*c)?)).map(|(s, (d, _))| &s.drawables[d]));
    if let Some(model) = head.and_then(|h| eyes_variant(h).or(ped.spare_eyes)) {
        out.push(Placed { model, matrix: IDENTITY, role: Role::Part("eyes".into()) });
    }
    // And its eye cap where it has one (`m_eyecap`: a blended decal over
    // the eyes, its shader `ped_standard_eye_cap_decal`, which darkens
    // them under the lids).
    if let Some(model) = head.and_then(|h| variant_with(h, "eyecap")) {
        out.push(Placed { model, matrix: IDENTITY, role: Role::Part("eyecap".into()) });
    }
    // A hair worn: the shell of its style, else the first; a body type
    // with no hair to choose (its shells borrowed) wears the first.
    let worn = ped.slots.iter().zip(choice).find_map(|(s, c)| (s.slot == Slot::Hair).then_some((s, (*c)?)).map(|(s, (d, _))| s.drawables[d].label.as_str()));
    let no_hair_slot = !ped.slots.iter().any(|s| s.slot == Slot::Hair);
    if let Some(label) = worn.or(no_hair_slot.then_some("")) {
        let style = label.split(' ').next().unwrap_or_default();
        let shell = ped.hair_shells.iter().find(|(g, _)| g == style).or_else(|| ped.hair_shells.first());
        if let Some(&(_, model)) = shell {
            out.push(Placed { model, matrix: IDENTITY, role: Role::Part("hair shell".into()) });
        }
    }
    out
}

#[cfg(test)]
mod tests;

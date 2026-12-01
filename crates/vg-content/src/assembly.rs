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
    Mesh {
        points: mesh.points.iter().map(|&p| apply(m, p)).collect(),
        normals: mesh.normals.iter().map(|&n| unit(apply_direction(m, n))).collect(),
        tangents: mesh
            .tangents
            .iter()
            .map(|t| {
                let d = unit(apply_direction(m, [t[0], t[1], t[2]]));
                // A mirror turns the bitangent round as well.
                [d[0], d[1], d[2], if mirrored { -t[3] } else { t[3] }]
            })
            .collect(),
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
            ("bracelet", Slot::Wrists),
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
}

/// The eyes a head drawable carries: its variant whose words name the
/// eyes (`m_eyes_full`), not the wet layer over them (`eyecap`).
pub fn eyes_variant(head: &Drawable) -> Option<u32> {
    head.variants.iter().find(|(words, _)| words.split('_').any(|w| w == "eyes")).map(|(_, m)| *m)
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
    let named = matches!(words[0], "cs" | "hc");
    let (owner, garment) = if named && at >= 3 { (words[..at - 1].join("_"), words[at - 1].to_owned()) } else { (String::new(), words[..at].join("_")) };
    if named && owner.is_empty() {
        return None;
    }
    Some((owner, words[at], garment, number, words[k + 1..].join("_")))
}

/// Parts of a character that are physics or stand-ins, not drawn.
fn left_out(stem: &str) -> bool {
    ["char_", "slod_", "gore", "player_", "defaultmale", "defaultfemale", "a_head_base", "mannequin"].iter().any(|p| stem.starts_with(p))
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
            // a helmet's plane 25 m across), not parts to wear.
            if !e.fragment && !stem.is_empty() && !left_out(stem) && seen.insert(stem) {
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
        // of its own (hands, feet, eyes, teeth).
        if let Some(base) = generic.get(body).filter(|_| !owner.is_empty()) {
            for (slot, drawables) in *base {
                slots.entry(*slot).or_insert_with(|| drawables.clone());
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
        out.push(Ped { name, animal: false, slots, skeleton: gathered.holders.get(skeleton_name(body)).copied(), hair_shells, shells_skeleton, spare_eyes });
    }
    for (base, parts) in gathered.animals {
        let skeleton = parts.get("base").and_then(|v| v.first()).map(|(_, m)| *m);
        out.push(Ped { name: base, animal: true, slots: animal_slots(parts), skeleton, hair_shells: Vec::new(), shells_skeleton: None, spare_eyes: None });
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

/// The first variant of a drawable chosen for each slot worn at first
/// (for an animal every part but its base, whose meshes the body
/// repeats).
pub fn first_choice(ped: &Ped) -> Vec<Option<(usize, usize)>> {
    ped.slots
        .iter()
        .map(|s| {
            let worn = if ped.animal { s.label != "base" } else { s.slot.worn_at_first() };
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
    /// The body's own pieces, high detail, the suggested wheels.
    pub fn first(garage: &Garage, vehicle: &Vehicle) -> VehicleChoice {
        VehicleChoice {
            high: true,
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
    let Some(body) = vehicle.body.pick(choice.high) else {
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
        if let Some(model) = part.lods.pick(choice.high) {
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
    let tyre = choice.tyre.and_then(|k| garage.tyres.get(k)).and_then(|t| t.lods.pick(choice.high));
    let reach = tyre.and_then(&box_of).map_or(0.79, |(_, high)| high[1].max(high[2])).max(0.05);
    for (name, frame) in &frames {
        // The front wheels turn with the steering.
        let front = name.to_ascii_lowercase().strip_prefix("wheel_").is_some_and(|r| r.as_bytes().get(1) == Some(&b'f'));
        let frame = if front { crate::rigid::steered(frame, choice.panels.steer) } else { *frame };
        let matrix = mul(&frame, &scale(radius / reach));
        for (list, pick, role) in [(&garage.rims, choice.rim, Role::Wheel), (&garage.tyres, choice.tyre, Role::Tyre)] {
            if let Some(model) = pick.and_then(|k| list.get(k)).and_then(|w| w.lods.pick(choice.high)) {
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
mod tests {
    use super::*;

    #[test]
    fn liveries_and_one_panels_damage_exclude_each_other() {
        let part = |name: &str, slot: &str| VehiclePart { name: name.into(), slot: slot.into(), lods: Lods::default(), bones: 1 };
        assert_eq!(part("oceanbeach_livery", "livery").exclusive().as_deref(), Some("livery"));
        assert_eq!(part("dmg_bonnet_03", "dmg").exclusive().as_deref(), Some("dmg bonnet"));
        assert_eq!(part("bumf_offr_04", "bumf").exclusive(), None);
    }
    use crate::skeleton::Bone;

    fn entry(model: u32, name: &str, bones: u16, fragment: bool) -> Entry<'_> {
        Entry { model, name, bones, fragment, bytes: 0 }
    }

    #[test]
    fn matrices_compose_and_invert() {
        let t = [[0.0, -2.0, 0.0, 1.0], [2.0, 0.0, 0.0, 2.0], [0.0, 0.0, 2.0, 3.0]];
        let p = apply(&t, [1.0, 0.0, 0.0]);
        assert_eq!(p, [1.0, 4.0, 3.0]);
        let back = apply(&inverse_rigid(&t), p);
        assert!((0..3).all(|k| (back[k] - [1.0, 0.0, 0.0][k]).abs() < 1e-5), "{back:?}");
        assert_eq!(apply(&mul(&HALF_TURN, &t), [1.0, 0.0, 0.0]), [-1.0, -4.0, 3.0]);
        let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let mesh = Mesh::plain(vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![[0, 1, 2]]);
        let flipped = transformed(&mesh, &mirror);
        assert_eq!(flipped.triangles, [[0, 2, 1]]);
        assert_eq!(flipped.points[1], [-1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_merge_keeps_the_archive_its_pieces_agree_on() {
        const IDENTITY: Matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let piece = |archive: &str| Loaded { archive: Some(archive.into()), ..Loaded::default() };
        let same = merge([(piece("a.rpf"), IDENTITY), (piece("a.rpf"), IDENTITY)]);
        assert_eq!(same.archive, Some("a.rpf".into()));
        let mixed = merge([(piece("a.rpf"), IDENTITY), (piece("b.rpf"), IDENTITY)]);
        assert_eq!(mixed.archive, None);
    }

    #[test]
    fn names_split_into_stem_and_detail() {
        assert_eq!(stem("van_hi.#ft"), "van_hi");
        assert_eq!(stem("no_ending"), "no_ending");
        assert_eq!(detail("car_hi"), ("car", Detail::Hi));
        assert_eq!(detail("car_mid"), ("car", Detail::Mid));
        assert_eq!(detail("car"), ("car", Detail::Plain));
        let lods = Lods { hi: Some(1), mid: Some(2), plain: None };
        assert_eq!((lods.pick(true), lods.pick(false)), (Some(1), Some(2)));
    }

    #[test]
    fn a_vehicle_gathers_its_parts_and_the_shared_wheels() {
        let entries = [
            entry(0, "van.#ft", 120, true),
            entry(1, "van_hi", 120, true),
            entry(2, "van_mid.#ft", 120, true),
            entry(3, "van_bumf_02_hi.#ft", 1, true),
            entry(4, "van_bumf_02.#ft", 1, true),
            entry(5, "van_cargo_hi", 30, true),
            entry(6, "rim_sport_001_hi.#dr", 15, false),
            entry(7, "tyre_car_001.#dr", 15, false),
            entry(8, "lamp_hi", 3, true),
            entry(9, "lamp_mid", 3, true),
        ];
        let g = garage(&entries);
        assert_eq!(g.vehicles.len(), 1);
        let v = &g.vehicles[0];
        assert_eq!((v.name.as_str(), v.body.hi, v.body.mid, v.body.plain), ("van", Some(1), Some(2), Some(0)));
        let parts: Vec<_> = v.parts.iter().map(|p| (p.name.as_str(), p.slot.as_str(), p.is_body())).collect();
        assert_eq!(parts, [("bumf_02", "bumf", false), ("cargo", "cargo", true)]);
        assert_eq!(v.parts[0].lods, Lods { hi: Some(3), mid: None, plain: Some(4) });
        assert_eq!((g.rims[0].family.as_str(), g.tyres[0].family.as_str()), ("sport", "car"));
        assert_eq!(Garage::suggest(&g.rims, v, true), Some(0));
    }

    fn bone(name: &str, at: [f32; 3]) -> Bone {
        Bone { name: Some(name.into()), parent: None, at, turn: [0.0, 0.0, 0.0, 1.0] }
    }

    #[test]
    fn wheels_stand_at_their_bones_and_the_right_ones_are_turned() {
        assert!(is_wheel_bone("wheel_lf") && is_wheel_bone("wheel_rr") && is_wheel_bone("wheel_lm1") && is_wheel_bone("wheel_f"));
        assert!(!is_wheel_bone("wheel_lf_drive") && !is_wheel_bone("spacer_wheel_lf") && !is_wheel_bone("wheelie"));
        let skeleton = Skeleton {
            bones: vec![bone("chassis", [0.0; 3]), bone("wheel_lf", [-0.8, 1.5, -0.4]), bone("wheel_rr", [0.8, -1.5, -0.4])],
            signature: 0,
        };
        let frames = wheel_frames(&skeleton, 0.7);
        assert_eq!(frames.len(), 2);
        // A point on the rim's outer side (+x of a metre wide wheel)
        // stands outside on both sides.
        let left = apply(&frames[0].1, [0.1, 0.0, 0.0]);
        let right = apply(&frames[1].1, [0.1, 0.0, 0.0]);
        assert!((left[0] - (-0.8 + 0.07)).abs() < 1e-5 && (right[0] - (0.8 - 0.07)).abs() < 1e-5, "{left:?} {right:?}");
        assert!((wheel_radius(&frames) - 0.33).abs() < 1e-4);
    }

    #[test]
    fn a_vehicle_plan_puts_wheels_at_its_wheel_bones_and_parts_at_their_bones() {
        let entries = [
            entry(0, "van_hi", 120, true),
            entry(1, "van_mid", 120, true),
            entry(2, "van_bonnet_a_hi", 1, true),
            entry(3, "rim_sport_001", 15, false),
            entry(4, "tyre_car_001", 15, false),
        ];
        let g = garage(&entries);
        let v = &g.vehicles[0];
        let mut choice = VehicleChoice::first(&g, v);
        choice.parts = vec![0];
        let body = Skeleton {
            bones: vec![bone("chassis", [0.0; 3]), bone("bonnet", [0.3, 1.7, 0.3]), bone("wheel_lf", [-0.8, 1.5, -0.4]), bone("wheel_rf", [0.8, 1.5, -0.4])],
            signature: 0,
        };
        let (placed, radius) = plan_vehicle(&g, v, &choice, |m| (m == 0).then(|| body.clone()), |_| Some(([-0.5; 3], [0.5; 3])));
        let roles: Vec<_> = placed.iter().map(|p| (p.model, p.role.clone())).collect();
        assert_eq!(roles[0], (0, Role::Body));
        assert_eq!(roles[1], (2, Role::Part("bonnet_a".into())));
        // The bonnet even about x keeps x = 0.
        assert_eq!(apply(&placed[1].matrix, [0.0; 3]), [0.0, 1.7, 0.3]);
        assert_eq!(placed.iter().filter(|p| p.role == Role::Wheel).count(), 2);
        assert_eq!(placed.iter().filter(|p| p.role == Role::Tyre).count(), 2);
        assert!((radius - 0.28).abs() < 1e-5, "{radius}");
        // The tyre reaches 0.5 in its own space: scaled by radius / 0.5.
        // A rim point half a metre up (the rim's edge) stands a radius up.
        let wheel = placed.iter().find(|p| p.role == Role::Wheel).unwrap();
        let edge = apply(&wheel.matrix, [0.0, 0.0, 0.5]);
        assert!((edge[2] - (-0.4 + 0.28)).abs() < 1e-5, "{edge:?}");
    }

    #[test]
    fn a_weapon_plan_meets_anchors_with_attach_points() {
        let entries = [
            entry(0, "w_ar_test_01", 4, false),
            entry(1, "w_ar_test_01_barrel_01", 2, false),
            entry(2, "w_ar_test_01_barrel_02", 2, false),
            entry(3, "w_at_ar_suppressor_01", 1, false),
        ];
        assert_eq!(accepts("muzzle"), ["muzzle", "suppressor", "choke"]);
        let a = armoury(&entries);
        let w = &a.weapons[0];
        let skeleton = |m: u32| -> Option<Skeleton> {
            let bones = match m {
                0 => vec![bone("Wpn_Root", [0.0; 3]), bone("WAP_Barrel", [0.1, 0.0, 0.02])],
                1 | 2 => vec![bone("AAP_Barrel", [0.0; 3]), bone("WAP_Muzzle", [0.4, 0.0, 0.0])],
                _ => vec![bone("AAP_Suppressor", [0.0; 3])],
            };
            Some(Skeleton { bones, signature: 0 })
        };
        let anchor_of = |m: u32| skeleton(m).and_then(|s| anchor(&s));
        let fits = fittings(&a, w, anchor_of);
        assert_eq!(fits["barrel"], [Fitting::Own(0), Fitting::Own(1)]);
        assert_eq!(fits["suppressor"], [Fitting::Shared(0)]);
        assert_eq!(candidates(&fits, "muzzle"), [Fitting::Shared(0)]);
        let mut choice = WeaponChoice { high: true, ..WeaponChoice::default() };
        let (placed, slots) = plan_weapon(&a, w, &fits, &choice, skeleton);
        assert_eq!(slots, ["barrel", "muzzle"]);
        // The first barrel at the receiver's point; the muzzle left empty.
        assert_eq!(placed.len(), 2);
        assert_eq!(apply(&placed[1].matrix, [0.0; 3]), [0.1, 0.0, 0.02]);
        choice.picks.insert("muzzle".into(), Some(Fitting::Shared(0)));
        choice.picks.insert("barrel".into(), Some(Fitting::Own(1)));
        let (placed, _) = plan_weapon(&a, w, &fits, &choice, skeleton);
        assert_eq!(placed[1].model, 2);
        assert_eq!(placed[2].role, Role::Part("muzzle".into()));
        let tip = apply(&placed[2].matrix, [0.0; 3]);
        assert!((tip[0] - 0.5).abs() < 1e-6 && (tip[2] - 0.02).abs() < 1e-6, "{tip:?}");
    }

    #[test]
    fn weapons_gather_their_attachments_by_name() {
        let entries = [
            entry(0, "w_ar_test_01.#dr", 4, false),
            entry(1, "w_ar_test_01_barrel_01.#dr", 4, false),
            entry(2, "w_ar_test_01_barrel_01_hi.#dr", 4, false),
            entry(3, "w_ar_test_01_mag_02.#ft", 8, true),
            entry(4, "w_at_ar_suppressor_01.#dr", 2, false),
            entry(5, "w_ammo_9mm_01.#dr", 1, false),
        ];
        let a = armoury(&entries);
        assert_eq!(a.weapons.len(), 1);
        let parts: Vec<_> = a.weapons[0].parts.iter().map(|p| (p.name.as_str(), p.slot.as_str())).collect();
        assert_eq!(parts, [("barrel_01", "barrel"), ("mag_02", "mag")]);
        assert_eq!(a.shared[0].slot, "suppressor");
        let skeleton = Skeleton { bones: vec![bone("AAP_Barrel", [0.0; 3]), bone("WAP_Muzzle", [0.4, 0.0, 0.0])], signature: 0 };
        assert_eq!(anchor(&skeleton).as_deref(), Some("barrel"));
        assert_eq!(attach_points(&skeleton)[0].0, "muzzle");
        assert_eq!(attach_points(&skeleton)[0].1[0][3], 0.4);
    }

    #[test]
    fn a_head_without_eyes_borrows_the_body_types_of_its_people() {
        let head = |label: &str, variants: &[(&str, u32)]| Drawable { label: label.into(), variants: variants.iter().map(|(w, m)| ((*w).to_owned(), *m)).collect() };
        let generic = [head("head 000 afr", &[("m_full", 1), ("m_eyes_full", 2)]), head("head 000 lat", &[("m_full", 3), ("m_eyecap_full", 9), ("m_eyes_full", 4)])];
        assert_eq!(eyes_variant(&generic[1]), Some(4));
        assert_eq!(spare_eyes(&[head("head 000 lat", &[("y_full", 7)])], &generic), Some(4));
        assert_eq!(spare_eyes(&[head("head 000 xyz", &[("y_full", 7)])], &generic), Some(2));
        // A head with eyes of its own needs none.
        assert_eq!(spare_eyes(&[head("head 000 lat", &[("y_full", 7), ("y_eyes_full", 8)])], &generic), None);
    }

    #[test]
    fn character_parts_go_to_slots_by_their_words() {
        assert_eq!(Slot::of("tshirtcrewneck"), Slot::Top);
        assert_eq!(Slot::of("hairflow"), Slot::Hair);
        assert_eq!(Slot::of("hairaccsclip"), Slot::Other);
        assert_eq!(Slot::of("beltattachmentpolice"), Slot::Gear);
        assert!(is_body_type("mr1") && is_body_type("fsk1") && !is_body_type("m00") && !is_body_type("000"));
        let (owner, body, garment, number, rest) = split_part("tshirtcrewneck_mr1_000_slim_cc_tu_long_full").unwrap();
        assert_eq!((owner.as_str(), body, garment.as_str(), number.as_str(), rest.as_str()), ("", "mr1", "tshirtcrewneck", "000", "slim_cc_tu_long_full"));
        let (owner, _, garment, number, rest) = split_part("cs_someone_head_mr1_abc_001_m_full").unwrap();
        assert_eq!((owner.as_str(), garment.as_str(), number.as_str(), rest.as_str()), ("cs_someone", "head", "001 abc", "m_full"));
        assert!(split_part("prop_bin_01").is_none());
        let entries = [
            entry(0, "head_mr1_abc_000_m_full.#dr", 40, false),
            entry(1, "tshirtcrewneck_mr1_000_slim_cull_00.#dr", 9, false),
            entry(2, "tshirtcrewneck_mr1_000_slim_full.#dr", 51, false),
            entry(3, "tshirtcrewneck_mr1_000_slim_full.#dr", 51, false),
            entry(4, "hand_mr1_000_nude_cull.#dr", 20, false),
            entry(5, "cs_bob_head_mr1_abc_000_m_full.#dr", 40, false),
            entry(6, "char_bipedbounds_male.#ft", 10, true),
            entry(11, "armor_helmettactical_mr1_002_large_ws00_full.#ft", 2, true),
            entry(10, "ambient_malebody.#ft", 560, true),
            entry(7, "crm_goat_wild_f_00.#dr", 150, false),
            entry(8, "crm_goat_wild_f_00_body_00.#dr", 150, false),
            entry(9, "crm_goat_wild_f_00_fur_body_short_00.#dr", 150, false),
        ];
        let peds = peds(&entries);
        let names: Vec<_> = peds.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["mr1", "cs_bob mr1", "crm_goat_wild_f_00"]);
        let mr1 = &peds[0];
        let top = mr1.slots.iter().find(|s| s.slot == Slot::Top).unwrap();
        assert_eq!(top.drawables[0].label, "tshirtcrewneck 000");
        // The whole garment first, the same name once.
        assert_eq!(top.drawables[0].variants, [("slim_full".to_owned(), 2), ("slim_cull_00".to_owned(), 1)]);
        // The named character has its own head and the body type's hands.
        assert_eq!(mr1.skeleton, Some(10));
        assert_eq!((skeleton_name("fr1"), skeleton_name("mb1"), skeleton_name("mk1")), ("ambient_femalebody", "ambient_malebb", "ambient_kidbody"));
        let bob = &peds[1];
        let slots: Vec<_> = bob.slots.iter().map(|s| (s.slot, s.drawables[0].variants[0].1)).collect();
        assert!(slots.contains(&(Slot::Head, 5)) && slots.contains(&(Slot::Hands, 4)));
        let deer = &peds[2];
        assert_eq!(deer.skeleton, Some(7));
        let parts: Vec<_> = deer.slots.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(parts, ["base", "body", "fur_body"]);
        assert_eq!(deer.slots[2].drawables[0].label, "fur_body_short");
        assert_eq!(first_choice(deer), [None, Some((0, 0)), Some((0, 0))]);
        let placed = plan_ped(deer, &first_choice(deer));
        assert_eq!(placed.iter().map(|p| p.model).collect::<Vec<_>>(), [8, 9]);
        assert_eq!(split_animal("crm_goat_wild_f_00_fur_body_short_00"), Some(("crm_goat_wild_f_00".into(), "fur_body_short".into())));
    }
}

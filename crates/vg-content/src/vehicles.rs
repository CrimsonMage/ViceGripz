//! The title's vehicle data: how each vehicle handles, which vehicles a
//! spawn point may hold, and which scenario types are vehicle spawns.
//!
//! All of it is in plain `PSIN` payloads of the data archive, found by
//! the types they describe (their names are hashed in the archive's
//! table; the scan finds the payloads by their `PSIN` tag):
//!
//! - **Handling** (`data/vehiclehandling`): entries of a name, a parent
//!   entry's name and a list `HandlingData` of references to parts, each
//!   a struct of its own type (the body, the transmission, the brakes and
//!   steering, the axles' suspension, ...). Vehicle entries are named by
//!   the vehicle's model name and inherit from class entries (a car from
//!   `CAR`, which inherits from `VEHICLE`); a part an entry lacks is its
//!   parent's. The members read are found by the public handling names
//!   where one matches the hash (`fMass`, `fSteeringLock`,
//!   `fSuspensionCompDamp`, `fGearRatios`, ...), else by the hashes noted
//!   in [`member`], whose meaning is a reading of their values.
//! - **Model sets** (`CAmbientModelSets`): sets of a `Name` and a list of
//!   `Models`, each model named by [`crate::wardrobe::asset_key`] of its
//!   name with a probability; a vehicle set also states the vehicles'
//!   size.
//! - **Vehicle spawn types**: the scenario types a `CScenarioVehicleInfo`
//!   record defines (by its `Name`); a world point of such a type is a
//!   place a vehicle stands, of a model of the set its `ModelSet` names.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use vg_game::pso::{Pso, Struct, hash};

use crate::rpf9::{Archive as RpfArchive, Reader};
use crate::scan::{self, Kind};
use crate::world::Archive;

/// The native table's extension of metadata members, and the largest
/// read (the handling is 3.8 MB).
const METADATA: &str = "#mt";
const MAX_METADATA: u64 = 32 << 20;

/// Members no public name matches, by their hashes, and what the values
/// read as (one dump; the vehicles checked by hand: akane, CAR, VEHICLE).
pub mod member {
    /// The handling entry's own name and its parent's (32-bit hashes).
    pub const ENTRY_NAME: u32 = 0x93db_5464;
    pub const ENTRY_PARENT: u32 = 0x49a0_1a86;
    /// The body's centre of mass offset (akane: 0, 0.025, 0) and its
    /// inertia's multiplier (1.18, 1.485, 1.41): vectors beside `fMass`.
    pub const CENTRE_OF_MASS: u32 = 0x9044_a6a6;
    pub const INERTIA: u32 = 0x95d1_533a;
    /// The steering part's list of per-axle traction records.
    pub const TRACTION_AXLES: u32 = 0xbc17_4dc7;
    /// A traction record's two grip values (akane 1.59 and 1.28: the
    /// greatest and the least of the grip curve, as the old handling's
    /// `fTractionCurveMax` and `Min` were).
    pub const GRIP_MAX: u32 = 0xeec0_c4fa;
    pub const GRIP_MIN: u32 = 0x7ce6_4d35;
    /// The list of per-axle suspension records (a part of its own).
    pub const SUSPENSION_AXLES: u32 = 0xa749_4918;
    /// A vehicle model set's size of its vehicles (metres).
    pub const SET_SIZE: u32 = 0xfc79_a4b6;
    /// Read by their values only (untraced): beside `fOilVolume`, the
    /// engine's torque in newton metres and its highest revolutions a
    /// minute (akane 230 and 9,000, bison 400 and 6,200, bus 1,230 and
    /// 1,600); beside `fGearRatios`, the final drive's ratio (3.6, 3.5,
    /// 3.1) and the top speed in metres a second (63.2, 55.8, 40.9).
    pub const ENGINE_TORQUE: u32 = 0x81b3_22e1;
    pub const ENGINE_RPM: u32 = 0x17c1_8a65;
    pub const FINAL_DRIVE: u32 = 0x50fe_e6c4;
    pub const TOP_SPEED: u32 = 0xb52d_7a76;
}

/// Member types of the payloads.
mod kind {
    pub const F32: u8 = 0x21;
    pub const U32: u8 = 0x4a;
    pub const VEC3: u8 = 0x33;
    pub const FLAGS: u8 = 0x65;
    /// An array of 16 bytes: a reference, then a 16-bit count at +8.
    pub const ARRAY_16: u8 = 0x52;
    /// An array of 16 bytes: a 32-bit count, then a reference at +8.
    pub const ARRAY_COUNTED: u8 = 0x5c;
    pub const POINTER: u8 = 0x07;
    pub const STRUCT: u8 = 0x05;
}

/// One axle's suspension and grip.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Axle {
    /// Which wheels: the record's `Axles` bits (1 the front, 4 the rear
    /// on the cars read).
    pub mask: u32,
    pub compression_damping: f32,
    pub rebound_damping: f32,
    /// How far the wheel moves up and down from rest (metres; `lower` is
    /// negative).
    pub upper: f32,
    pub lower: f32,
    pub raise: f32,
    pub anti_roll: f32,
    /// The grip's greatest and least (see [`member::GRIP_MAX`]); 0 where
    /// no record names the axle.
    pub grip_max: f32,
    pub grip_min: f32,
}

/// What the physics takes of a vehicle's handling. A value no entry of
/// the chain holds stays at its default (0, or empty).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Handling {
    /// Kilograms.
    pub mass: f32,
    pub drag: f32,
    pub centre_of_mass: [f32; 3],
    pub inertia: [f32; 3],
    /// Radians.
    pub steering_lock: f32,
    pub brake_force: f32,
    pub hand_brake_force: f32,
    pub drive_bias_front: f32,
    pub drive_bias_rear: f32,
    /// The first ratio is reverse's (negative), then the forward gears.
    pub gear_ratios: Vec<f32>,
    /// Untraced readings (see [`member::ENGINE_TORQUE`]): newton metres,
    /// revolutions a minute, the final drive's ratio, metres a second.
    pub engine_torque: f32,
    pub engine_rpm: f32,
    pub final_drive: f32,
    pub top_speed: f32,
    pub axles: Vec<Axle>,
}

/// A model of a set: its name's key and how likely it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetModel {
    pub key: u64,
    pub probability: f32,
}

/// A model set: its models and, for vehicles, their size.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelSet {
    pub models: Vec<SetModel>,
    pub size: Option<[f32; 3]>,
}

/// One handling entry as stored: its parent and parts by type.
#[derive(Debug, Clone, Default)]
struct Entry {
    parent: u32,
    parts: Vec<Part>,
}

/// A handling part: its type and the values read off it.
#[derive(Debug, Clone)]
enum Part {
    Body { mass: f32, drag: f32, centre_of_mass: [f32; 3], inertia: [f32; 3] },
    Steering { lock: f32, brake: f32, hand_brake: f32, bias: [f32; 2], grip: Vec<(u32, f32, f32)> },
    Transmission { ratios: Vec<f32>, bias: [f32; 2], final_drive: f32, top_speed: f32 },
    Suspension(Vec<Axle>),
    Engine { torque: f32, rpm: f32 },
}

impl Part {
    fn slot(&self) -> usize {
        match self {
            Part::Body { .. } => 0,
            Part::Steering { .. } => 1,
            Part::Transmission { .. } => 2,
            Part::Suspension(_) => 3,
            Part::Engine { .. } => 4,
        }
    }
}

/// The vehicle data of a dump.
#[derive(Debug, Clone, Default)]
pub struct Vehicles {
    /// Handling entries by name hash (lower case): vehicles and classes.
    entries: HashMap<u32, Entry>,
    /// Model sets by name hash.
    pub sets: HashMap<u32, ModelSet>,
    /// The scenario types that are vehicle spawns.
    pub spawn_types: HashSet<u32>,
}

impl Vehicles {
    /// Whether an entry is named `name` (a vehicle's model name hash).
    pub fn has_handling(&self, name: u32) -> bool {
        self.entries.contains_key(&name)
    }

    /// How many handling entries were read.
    pub fn handling_entries(&self) -> usize {
        self.entries.len()
    }

    /// The handling of `name` with its classes' parts where it lacks
    /// them; `None` without an entry.
    pub fn handling(&self, name: u32) -> Option<Handling> {
        let mut chosen: [Option<&Part>; 5] = [None; 5];
        let mut at = name;
        for _ in 0..32 {
            let Some(entry) = self.entries.get(&at) else {
                break;
            };
            for part in &entry.parts {
                chosen[part.slot()].get_or_insert(part);
            }
            if entry.parent == 0 || entry.parent == at {
                break;
            }
            at = entry.parent;
        }
        self.entries.contains_key(&name).then(|| assemble(&chosen))
    }

    /// Reads the payloads of `archive` (the data archive) the scan found:
    /// every `PSIN` item is looked at; what is not vehicle data is
    /// skipped. The handling is among them; see [`Vehicles::add_native`]
    /// for the rest.
    pub fn read(archive: &Archive) -> Vehicles {
        let mut out = Vehicles::default();
        let bytes = archive.file.bytes();
        for item in archive.items.iter().filter(|i| i.kind == Kind::Tagged && i.head.starts_with(b"PSIN")) {
            let Ok(payload) = scan::read(bytes, item, usize::MAX) else {
                continue;
            };
            out.add(&payload);
        }
        out
    }

    /// Adds the metadata members of the data archive at `path` read
    /// through the native tables (the owner's reader, with its workspace):
    /// the model sets and the scenario info files are ciphered in the
    /// archive, so the scan does not find them as `PSIN` items.
    pub fn add_native(&mut self, workspace: &Path, path: &Path) {
        let Ok(reader) = Reader::open(workspace) else {
            return;
        };
        if let Ok(archive) = reader.archive_at(path) {
            self.add_members(&archive);
        }
    }

    fn add_members(&mut self, archive: &RpfArchive) {
        for e in archive.entries() {
            if e.is_archive() {
                if let Ok(child) = archive.open_child(e.slot) {
                    self.add_members(&child);
                }
                continue;
            }
            if e.resource_parts().is_some() || e.size > MAX_METADATA || e.type_extension() != METADATA {
                continue;
            }
            let mut bytes = Vec::new();
            if archive.copy_to(e.slot, &mut bytes).is_ok() && bytes.starts_with(b"PSIN") {
                self.add(&bytes);
            }
        }
    }

    /// Adds what the payload `bytes` holds of vehicle data.
    pub fn add(&mut self, bytes: &[u8]) {
        let Some(pso) = Pso::read(bytes) else {
            return;
        };
        if let Some(entry) = pso.structs.iter().find(|s| s.member("HandlingData").is_some()) {
            self.add_handling(&pso, entry);
        }
        for set in pso.structs.iter().filter(|s| s.has(&["Name", "Models"])) {
            self.add_sets(&pso, set);
        }
        if let Some(info) = pso.find(hash("CScenarioVehicleInfo")) {
            let name = info.member("Name").map_or(8, |m| m.offset);
            self.spawn_types.extend(pso.instances(info).into_iter().filter_map(|at| pso.u32_at(at + name)).filter(|&n| n != 0));
        }
    }

    fn add_handling(&mut self, pso: &Pso, entry: &Struct) {
        let (Some(name), Some(parent), Some(list)) = (by_hash(entry, member::ENTRY_NAME), by_hash(entry, member::ENTRY_PARENT), entry.member("HandlingData")) else {
            return;
        };
        for at in pso.instances(entry) {
            let parts = elements(pso, at + list.offset, list.kind, 8).into_iter().filter_map(|e| pso.u64_at(e).and_then(|r| pso.resolve(r))).filter_map(|p| part(pso, p)).collect();
            let Some(own) = pso.u32_at(at + name.offset) else {
                continue;
            };
            self.entries.insert(own, Entry { parent: pso.u32_at(at + parent.offset).unwrap_or(0), parts });
        }
    }

    fn add_sets(&mut self, pso: &Pso, set: &Struct) {
        let (Some(name), Some(models)) = (set.member("Name"), set.member("Models")) else {
            return;
        };
        let model = pso.find(hash("CAmbientModel"));
        let (model_size, probability) = (model.map_or(72, |m| m.size), model.and_then(|m| m.member("Probability")).map_or(16, |m| m.offset));
        let size = by_hash(set, member::SET_SIZE).filter(|m| m.kind == kind::VEC3);
        for at in pso.instances(set) {
            let list = elements(pso, at + models.offset, models.kind, model_size);
            let models = list.into_iter().filter_map(|m| Some(SetModel { key: pso.u64_at(m)?, probability: f32_at(pso, m + probability).unwrap_or(1.0) })).collect();
            let size = size.and_then(|s| vec3_at(pso, at + s.offset));
            if let Some(n) = pso.u32_at(at + name.offset) {
                self.sets.insert(n, ModelSet { models, size });
            }
        }
    }
}

/// A member by its hash.
fn by_hash(s: &Struct, name: u32) -> Option<&vg_game::pso::Member> {
    s.members.iter().find(|m| m.name == name)
}

fn f32_at(pso: &Pso, at: usize) -> Option<f32> {
    pso.u32_at(at).map(f32::from_bits)
}

fn vec3_at(pso: &Pso, at: usize) -> Option<[f32; 3]> {
    Some([f32_at(pso, at)?, f32_at(pso, at + 4)?, f32_at(pso, at + 8)?])
}

/// Where the elements of the array at `at` (of member type `of_kind`)
/// lie, `size` bytes apart.
fn elements(pso: &Pso, at: usize, of_kind: u8, size: usize) -> Vec<usize> {
    let (count, reference) = match of_kind {
        kind::ARRAY_16 => (pso.bytes.get(at + 8..at + 10).map_or(0, |c| usize::from(u16::from_le_bytes([c[0], c[1]]))), pso.u64_at(at)),
        kind::ARRAY_COUNTED => (pso.u32_at(at).unwrap_or(0) as usize, pso.u64_at(at + 8)),
        _ => return Vec::new(),
    };
    match reference.and_then(|r| pso.resolve(r)) {
        Some(first) => (0..count).map(|i| first + i * size).filter(|e| e + size <= pso.bytes.len()).collect(),
        None => Vec::new(),
    }
}

/// The structs of the array member `m` of the struct at `at`: their
/// types' structs and where they lie. An array's elements are described
/// by the member listed before it: structs in place, or pointers to them.
fn pointed<'a>(pso: &'a Pso, s: &Struct, m: &vg_game::pso::Member, at: usize) -> Vec<(&'a Struct, usize)> {
    let Some(element) = s.members.iter().take_while(|x| x.name != m.name).last() else {
        return Vec::new();
    };
    match element.kind {
        kind::STRUCT => {
            let Some(t) = pso.find(element.more) else {
                return Vec::new();
            };
            elements(pso, at + m.offset, m.kind, t.size).into_iter().map(|e| (t, e)).collect()
        }
        kind::POINTER => elements(pso, at + m.offset, m.kind, 8)
            .into_iter()
            .filter_map(|e| pso.u64_at(e).and_then(|r| pso.resolve(r)))
            .filter_map(|p| Some((pso.find(block_type(pso, p)?)?, p)))
            .collect(),
        _ => Vec::new(),
    }
}

/// The type of the block a place lies in.
fn block_type(pso: &Pso, at: usize) -> Option<u32> {
    pso.blocks.iter().find(|b| at >= b.start && at < b.start + b.size).map(|b| b.type_hash)
}

/// A float member by name, if the struct has it.
fn named_f32(pso: &Pso, s: &Struct, at: usize, name: &str) -> Option<f32> {
    s.member(name).filter(|m| m.kind == kind::F32).and_then(|m| f32_at(pso, at + m.offset))
}

/// The part at `at`, if its type is one the physics takes.
fn part(pso: &Pso, at: usize) -> Option<Part> {
    let s = pso.find(block_type(pso, at)?)?;
    let f = |name: &str| named_f32(pso, s, at, name);
    let vec = |name: u32| by_hash(s, name).filter(|m| m.kind == kind::VEC3).and_then(|m| vec3_at(pso, at + m.offset));
    if let Some(mass) = f("fMass") {
        return Some(Part::Body { mass, drag: f("fInitialDragCoeff").unwrap_or(0.0), centre_of_mass: vec(member::CENTRE_OF_MASS).unwrap_or_default(), inertia: vec(member::INERTIA).unwrap_or([1.0; 3]) });
    }
    let bias = [f("fDriveBiasFront").unwrap_or(0.0), f("fDriveBiasRear").unwrap_or(0.0)];
    if let Some(lock) = f("fSteeringLock") {
        let grip = by_hash(s, member::TRACTION_AXLES).map(|m| pointed(pso, s, m, at).into_iter().map(|(t, p)| grip_of(pso, t, p)).collect()).unwrap_or_default();
        return Some(Part::Steering { lock, brake: f("fBrakeForce").unwrap_or(0.0), hand_brake: f("fHandBrakeForce").unwrap_or(0.0), bias, grip });
    }
    let by_value = |name: u32| by_hash(s, name).filter(|m| m.kind == kind::F32).and_then(|m| f32_at(pso, at + m.offset)).unwrap_or(0.0);
    if let Some(ratios) = s.member("fGearRatios") {
        let ratios = elements(pso, at + ratios.offset, ratios.kind, 4).into_iter().filter_map(|e| f32_at(pso, e)).collect();
        return Some(Part::Transmission { ratios, bias, final_drive: by_value(member::FINAL_DRIVE), top_speed: by_value(member::TOP_SPEED) });
    }
    if f("fOilVolume").is_some() {
        return Some(Part::Engine { torque: by_value(member::ENGINE_TORQUE), rpm: by_value(member::ENGINE_RPM) });
    }
    let axles = by_hash(s, member::SUSPENSION_AXLES)?;
    let axles: Vec<Axle> = pointed(pso, s, axles, at).into_iter().filter_map(|(t, p)| suspension_of(pso, t, p)).collect();
    (!axles.is_empty()).then_some(Part::Suspension(axles))
}

/// An axle's mask (its `Axles` member) in the struct at `at`.
fn mask_of(pso: &Pso, s: &Struct, at: usize) -> u32 {
    s.member("Axles").filter(|m| matches!(m.kind, kind::FLAGS | kind::U32)).and_then(|m| pso.u32_at(at + m.offset)).unwrap_or(0)
}

fn grip_of(pso: &Pso, s: &Struct, at: usize) -> (u32, f32, f32) {
    let value = |name: u32| by_hash(s, name).filter(|m| m.kind == kind::F32).and_then(|m| f32_at(pso, at + m.offset)).unwrap_or(0.0);
    (mask_of(pso, s, at), value(member::GRIP_MAX), value(member::GRIP_MIN))
}

fn suspension_of(pso: &Pso, s: &Struct, at: usize) -> Option<Axle> {
    let f = |name: &str| named_f32(pso, s, at, name);
    Some(Axle {
        mask: mask_of(pso, s, at),
        compression_damping: f("fSuspensionCompDamp")?,
        rebound_damping: f("fSuspensionReboundDamp").unwrap_or(0.0),
        upper: f("fSuspensionUpperLimit").unwrap_or(0.0),
        lower: f("fSuspensionLowerLimit").unwrap_or(0.0),
        raise: f("fSuspensionRaise").unwrap_or(0.0),
        anti_roll: f("fAntiRollBarForce").unwrap_or(0.0),
        grip_max: 0.0,
        grip_min: 0.0,
    })
}

/// The handling the chosen parts give: the body, steering, transmission,
/// suspension and engine slots (see [`Part::slot`]).
fn assemble(chosen: &[Option<&Part>; 5]) -> Handling {
    let mut h = Handling { inertia: [1.0; 3], ..Handling::default() };
    if let Some(Part::Body { mass, drag, centre_of_mass, inertia }) = chosen[0] {
        (h.mass, h.drag, h.centre_of_mass, h.inertia) = (*mass, *drag, *centre_of_mass, *inertia);
    }
    let mut grip: &[(u32, f32, f32)] = &[];
    if let Some(Part::Steering { lock, brake, hand_brake, bias, grip: g }) = chosen[1] {
        (h.steering_lock, h.brake_force, h.hand_brake_force) = (*lock, *brake, *hand_brake);
        (h.drive_bias_front, h.drive_bias_rear) = (bias[0], bias[1]);
        grip = g;
    }
    if let Some(Part::Transmission { ratios, bias, final_drive, top_speed }) = chosen[2] {
        h.gear_ratios = ratios.clone();
        (h.final_drive, h.top_speed) = (*final_drive, *top_speed);
        if h.drive_bias_front + h.drive_bias_rear == 0.0 {
            (h.drive_bias_front, h.drive_bias_rear) = (bias[0], bias[1]);
        }
    }
    if let Some(Part::Suspension(axles)) = chosen[3] {
        h.axles = axles.clone();
    }
    if let Some(Part::Engine { torque, rpm }) = chosen[4] {
        (h.engine_torque, h.engine_rpm) = (*torque, *rpm);
    }
    for axle in &mut h.axles {
        if let Some((_, max, min)) = grip.iter().find(|g| g.0 & axle.mask != 0) {
            (axle.grip_max, axle.grip_min) = (*max, *min);
        }
    }
    h
}

#[cfg(test)]
mod tests;

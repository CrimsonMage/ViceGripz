//! The vehicles' effect info (`CVfxVehicleInfoMgr`): which particle
//! effects a vehicle's exhaust plays (its smoke, ignition, start-up,
//! stall, misfire, backfire, quick shift and nitrous), its engine
//! damage's ([`EngineDamage`], `vehicle_info/engine_damage.rs`), and its
//! wheels' and other effects' records. A `PSIN` payload (`vg_game::pso`)
//! of `packs.rpf`, ciphered there: it is read through the native tables
//! ([`find_native`]); the reading itself ([`read`]) is pure.
//!
//! The root (`CVfxVehicleInfoMgr`) holds 86 small maps, each of a key to
//! a record. Every map and record is kept ([`VehicleEffectInfo::maps`]:
//! each record's members by the payload's own schema, its bytes raw);
//! those of the exhaust are read by name (the hashes of the names below
//! match the payload's, case kept):
//!
//! ```text
//! vfxVehicleInfos              key (VFXVEHICLEINFO_<NAME>) -> CVfxVehicleInfo
//!   +0  vfxVehicleExhaustInfoHashName     +20 vfxVehicleWheelInfoHashName
//!   (17 more keys of other maps, kept by hash)
//! vfxVehicleExhaustInfos       key -> CVfxVehicleExhaustInfo
//!   +0  vfxVehicleExhaustSmokeInfoHashName +4  vfxVehicleNitrousInfoHashName
//!   +8  vfxVehicleIgnitionInfoHashName     +12 vfxVehicleEngineStartupInfoHashName
//!   +16 vfxVehicleEngineStallInfoHashName  +20 vfxVehicleMisfireInfoHashName
//!   +24 vfxVehicleBackfireInfoHashName     +28 vfxVehicleQuickShiftInfoHashName
//!   +32 ea5d16db (a key of an empty map)
//! vfxVehicleExhaustSmokeInfos  key -> CVfxVehicleExhaustSmokeInfo
//!   ptFxHashName ptFxCutOffSpeed ptFxRange ptFxScale ptFxSpeedEvoMin
//!   ptFxSpeedEvoMax ptFxTempEvoMin ptFxTempEvoMax ptFxThrottleEvoOnGearChange
//! vfxVehicle{Nitrous,Ignition,EngineStartup,EngineStall,Misfire,
//!   Backfire,QuickShift}Infos  key -> CVfxVehicle<...>Info: ptFxHashName,
//!   ptFxRange, and ptFxScale (nitrous) or four unnamed values (ignition)
//! ```
//!
//! The dump's (measured): 88 vehicle records, 13 exhaust records, 10
//! smoke records; every effect named is in the effect library. A
//! vehicle's record key is `VFXVEHICLEINFO_<name>` in lower case
//! ([`info_key`]); the names behind most keys are classes (`CAR`,
//! `CAR_SPORTS`, `TRUCK`, ...) a vehicle's model data names, which is not
//! among the plain payloads (see [`VehicleEffectInfo::for_vehicle`]).
//!
//! What the values mean is read off their names; how the title uses
//! them is inferred: the speed evolution runs from `ptFxSpeedEvoMin` to
//! `ptFxSpeedEvoMax` metres a second, the temperature's from
//! `ptFxTempEvoMin` to `ptFxTempEvoMax`, no smoke past
//! `ptFxCutOffSpeed`, each effect played within `ptFxRange` metres of the
//! eye, at `ptFxScale` times its size.

mod engine_damage;

pub use engine_damage::{DamageEntry, DamageParams, EngineDamage};

use std::path::Path;

use vg_game::pso::{Pso, Struct};

use crate::rpf9::{Archive as RpfArchive, Reader};
use crate::schema::{hash, hash_lower};

/// The root's struct and the maps read by name.
pub const ROOT: u32 = hash("CVfxVehicleInfoMgr");
pub const VEHICLE_INFOS: u32 = hash("vfxVehicleInfos");
pub const EXHAUST_INFOS: u32 = hash("vfxVehicleExhaustInfos");
pub const EXHAUST_SMOKE_INFOS: u32 = hash("vfxVehicleExhaustSmokeInfos");
pub const NITROUS_INFOS: u32 = hash("vfxVehicleNitrousInfos");
pub const IGNITION_INFOS: u32 = hash("vfxVehicleIgnitionInfos");
pub const ENGINE_STARTUP_INFOS: u32 = hash("vfxVehicleEngineStartupInfos");
pub const ENGINE_STALL_INFOS: u32 = hash("vfxVehicleEngineStallInfos");
pub const MISFIRE_INFOS: u32 = hash("vfxVehicleMisfireInfos");
pub const BACKFIRE_INFOS: u32 = hash("vfxVehicleBackfireInfos");
pub const QUICK_SHIFT_INFOS: u32 = hash("vfxVehicleQuickShiftInfos");

/// A vehicle record's keys.
pub const EXHAUST_INFO: u32 = hash("vfxVehicleExhaustInfoHashName");
pub const WHEEL_INFO: u32 = hash("vfxVehicleWheelInfoHashName");
/// An exhaust record's keys, one per map above.
pub const EXHAUST_SMOKE_INFO: u32 = hash("vfxVehicleExhaustSmokeInfoHashName");
pub const NITROUS_INFO: u32 = hash("vfxVehicleNitrousInfoHashName");
pub const IGNITION_INFO: u32 = hash("vfxVehicleIgnitionInfoHashName");
pub const ENGINE_STARTUP_INFO: u32 = hash("vfxVehicleEngineStartupInfoHashName");
pub const ENGINE_STALL_INFO: u32 = hash("vfxVehicleEngineStallInfoHashName");
pub const MISFIRE_INFO: u32 = hash("vfxVehicleMisfireInfoHashName");
pub const BACKFIRE_INFO: u32 = hash("vfxVehicleBackfireInfoHashName");
pub const QUICK_SHIFT_INFO: u32 = hash("vfxVehicleQuickShiftInfoHashName");

/// An effect record's members.
pub const PT_FX_HASH_NAME: u32 = hash("ptFxHashName");
pub const PT_FX_RANGE: u32 = hash("ptFxRange");
pub const PT_FX_SCALE: u32 = hash("ptFxScale");
pub const PT_FX_CUT_OFF_SPEED: u32 = hash("ptFxCutOffSpeed");
pub const PT_FX_SPEED_EVO_MIN: u32 = hash("ptFxSpeedEvoMin");
pub const PT_FX_SPEED_EVO_MAX: u32 = hash("ptFxSpeedEvoMax");
pub const PT_FX_TEMP_EVO_MIN: u32 = hash("ptFxTempEvoMin");
pub const PT_FX_TEMP_EVO_MAX: u32 = hash("ptFxTempEvoMax");
pub const PT_FX_THROTTLE_EVO_ON_GEAR_CHANGE: u32 = hash("ptFxThrottleEvoOnGearChange");

/// The member types of arrays (counted: a 32-bit count, then the
/// reference at +8; and one of a reference, then a 16-bit count at +8),
/// and where the second field lies.
const ARRAY: u8 = vg_game::pso::kind::ARRAY;
const ARRAY_16: u8 = 0x52;
const ARRAY_ITEMS: usize = 8;
/// Member types of an array's element description: a struct in place, a
/// reference to one.
const STRUCT: u8 = vg_game::pso::kind::STRUCT;
const POINTER: u8 = 0x07;
/// The member type of the root's maps (`vg_game::pso::kind::SMALL_MAP`).
const SMALL_MAP: u8 = vg_game::pso::kind::SMALL_MAP;
/// A small map's pair: the key (a u32, then 4 bytes) and a reference.
const MAP_PAIR: usize = 16;
const PAIR_ITEM: usize = 8;
/// Members without a name: a map's or an array's element descriptions.
const UNNAMED: u32 = 0x100;
/// Member types whose value is one 32-bit word, and one byte.
const WORD_KINDS: [u8; 4] = [0x4a, 0x21, 0x14, 0x15];
const BYTE_KINDS: [u8; 3] = [0x01, 0x10, 0x11];

/// One member of a record, by the payload's schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    /// The hash of its name.
    pub name: u32,
    /// Its type (`vg_game::pso`), and where it lies in the record.
    pub kind: u8,
    pub offset: usize,
    /// Its value where it is a word or a byte (a float's bits), else 0.
    pub bits: u32,
}

/// One record of a map (or an element of a record's array).
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// Its key in the map (0 for an array's element).
    pub key: u32,
    /// The hash of its struct's name.
    pub type_name: u32,
    pub members: Vec<Member>,
    /// Its arrays of records, by the hash of the member's name: each
    /// element read as a record of the struct its block is of (arrays of
    /// plain values are left out).
    pub arrays: Vec<(u32, Vec<Record>)>,
    /// Its bytes as they are.
    pub raw: Vec<u8>,
}

impl Record {
    /// The word member named `name` (a hash or a number).
    pub fn word(&self, name: u32) -> Option<u32> {
        self.members.iter().find(|m| m.name == name).map(|m| m.bits)
    }

    /// The float member named `name`.
    pub fn float(&self, name: u32) -> Option<f32> {
        self.members.iter().find(|m| m.name == name && m.kind == 0x21).map(|m| f32::from_bits(m.bits))
    }

    /// The three floats from the member named `name` on (a vector's
    /// lanes, read from the record's bytes).
    pub fn vector(&self, name: u32) -> Option<[f32; 3]> {
        let at = self.members.iter().find(|m| m.name == name)?.offset;
        let lane = |k: usize| self.raw.get(at + 4 * k..at + 4 * k + 4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        Some([lane(0)?, lane(1)?, lane(2)?])
    }

    /// The records of its array named `name` (none where it has none).
    pub fn array(&self, name: u32) -> &[Record] {
        self.arrays.iter().find(|(n, _)| *n == name).map_or(&[], |(_, elements)| elements.as_slice())
    }
}

/// One of the root's maps: its name's hash and its records.
#[derive(Debug, Clone, PartialEq)]
pub struct Map {
    pub name: u32,
    pub records: Vec<Record>,
}

impl Map {
    /// Its record keyed `key` (none for 0).
    pub fn get(&self, key: u32) -> Option<&Record> {
        (key != 0).then(|| self.records.iter().find(|r| r.key == key)).flatten()
    }
}

/// The vehicles' effect info as read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VehicleEffectInfo {
    /// The root's maps in order.
    pub maps: Vec<Map>,
}

/// An exhaust effect: the effect, how far from the eye it plays and its
/// size (1 where the record has no scale).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExhaustEffect {
    /// Its record's key.
    pub key: u32,
    /// `ptFxHashName`: the effect rule's key in the library.
    pub pt_fx_hash_name: u32,
    /// `ptFxRange`, metres.
    pub range: f32,
    /// `ptFxScale`.
    pub scale: f32,
}

/// The exhaust's smoke (`CVfxVehicleExhaustSmokeInfo`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExhaustSmoke {
    pub effect: ExhaustEffect,
    /// `ptFxCutOffSpeed`, metres a second.
    pub cut_off_speed: f32,
    /// `ptFxSpeedEvoMin`, `ptFxSpeedEvoMax`: the speeds the `speed`
    /// evolution runs between (metres a second; inferred).
    pub speed_evo: [f32; 2],
    /// `ptFxTempEvoMin`, `ptFxTempEvoMax`: the temperatures the `temp`
    /// evolution runs between (inferred).
    pub temp_evo: [f32; 2],
    /// `ptFxThrottleEvoOnGearChange`.
    pub throttle_evo_on_gear_change: bool,
}

/// What a vehicle's exhaust plays (`CVfxVehicleExhaustInfo`); none where
/// its record names none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleExhaust {
    /// The exhaust record's key.
    pub key: u32,
    pub smoke: Option<ExhaustSmoke>,
    pub nitrous: Option<ExhaustEffect>,
    pub ignition: Option<ExhaustEffect>,
    pub engine_startup: Option<ExhaustEffect>,
    pub engine_stall: Option<ExhaustEffect>,
    pub misfire: Option<ExhaustEffect>,
    pub backfire: Option<ExhaustEffect>,
    pub quick_shift: Option<ExhaustEffect>,
}

impl VehicleExhaust {
    /// Every effect it names, smoke first.
    pub fn effects(&self) -> impl Iterator<Item = ExhaustEffect> + '_ {
        let rest = [self.nitrous, self.ignition, self.engine_startup, self.engine_stall, self.misfire, self.backfire, self.quick_shift];
        self.smoke.map(|s| s.effect).into_iter().chain(rest.into_iter().flatten())
    }
}

/// The key of the vehicle record named `name` (`VFXVEHICLEINFO_<name>`,
/// in lower case).
pub fn info_key(name: &str) -> u32 {
    hash_lower(&format!("VFXVEHICLEINFO_{name}"))
}

/// Record names the code asks for by hash: the classes a vehicle falls
/// back on where no record carries its own name. (These are the engine's
/// names of records, found by their hashes; which vehicle is of which
/// class is in model data not read, so the choice between them is a
/// guess, [`VehicleEffectInfo::for_vehicle`].)
pub mod class {
    pub const CAR: &str = "CAR";
    pub const CAR_SPORTS: &str = "CAR_SPORTS";
    pub const CAR_ELECTRIC: &str = "CAR_ELECTRIC";
    pub const TRUCK: &str = "TRUCK";
    pub const VAN: &str = "VAN";
    pub const BUS: &str = "BUS";
    pub const TRACTOR: &str = "TRACTOR";
    pub const MONSTER_TRUCK: &str = "MONSTER_TRUCK";
    pub const BICYCLE: &str = "BICYCLE";
}

impl VehicleEffectInfo {
    /// The map named `name`.
    pub fn map(&self, name: u32) -> Option<&Map> {
        self.maps.iter().find(|m| m.name == name)
    }

    /// The record keyed `key` of the map named `map`.
    pub fn record(&self, map: u32, key: u32) -> Option<&Record> {
        self.map(map)?.get(key)
    }

    /// The vehicle records' keys.
    pub fn vehicle_keys(&self) -> Vec<u32> {
        self.map(VEHICLE_INFOS).map(|m| m.records.iter().map(|r| r.key).collect()).unwrap_or_default()
    }

    /// The vehicle record for a vehicle named `name`: its own where one
    /// is keyed by its name (read), else the first of the classes
    /// `classes` that has a record (the caller's guess at its class;
    /// inferred), else `CAR`'s.
    pub fn for_vehicle(&self, name: &str, classes: &[&str]) -> Option<u32> {
        let has = |key: u32| self.record(VEHICLE_INFOS, key).is_some();
        std::iter::once(name).chain(classes.iter().copied()).chain([class::CAR]).map(info_key).find(|&k| has(k))
    }

    fn effect(&self, map: u32, key: u32) -> Option<ExhaustEffect> {
        let record = self.record(map, key)?;
        let pt_fx_hash_name = record.word(PT_FX_HASH_NAME).filter(|&h| h != 0)?;
        Some(ExhaustEffect { key, pt_fx_hash_name, range: record.float(PT_FX_RANGE).unwrap_or(0.0), scale: record.float(PT_FX_SCALE).unwrap_or(1.0) })
    }

    fn smoke(&self, key: u32) -> Option<ExhaustSmoke> {
        let effect = self.effect(EXHAUST_SMOKE_INFOS, key)?;
        let record = self.record(EXHAUST_SMOKE_INFOS, key)?;
        let float = |name: u32| record.float(name).unwrap_or(0.0);
        Some(ExhaustSmoke {
            effect,
            cut_off_speed: float(PT_FX_CUT_OFF_SPEED),
            speed_evo: [float(PT_FX_SPEED_EVO_MIN), float(PT_FX_SPEED_EVO_MAX)],
            temp_evo: [float(PT_FX_TEMP_EVO_MIN), float(PT_FX_TEMP_EVO_MAX)],
            throttle_evo_on_gear_change: record.word(PT_FX_THROTTLE_EVO_ON_GEAR_CHANGE).is_some_and(|b| b != 0),
        })
    }

    /// The exhaust of vehicle record `key`, where it names one.
    pub fn exhaust(&self, key: u32) -> Option<VehicleExhaust> {
        let vehicle = self.record(VEHICLE_INFOS, key)?;
        let exhaust_key = vehicle.word(EXHAUST_INFO).filter(|&k| k != 0)?;
        let exhaust = self.record(EXHAUST_INFOS, exhaust_key)?;
        let key_of = |name: u32| exhaust.word(name).unwrap_or(0);
        Some(VehicleExhaust {
            key: exhaust_key,
            smoke: self.smoke(key_of(EXHAUST_SMOKE_INFO)),
            nitrous: self.effect(NITROUS_INFOS, key_of(NITROUS_INFO)),
            ignition: self.effect(IGNITION_INFOS, key_of(IGNITION_INFO)),
            engine_startup: self.effect(ENGINE_STARTUP_INFOS, key_of(ENGINE_STARTUP_INFO)),
            engine_stall: self.effect(ENGINE_STALL_INFOS, key_of(ENGINE_STALL_INFO)),
            misfire: self.effect(MISFIRE_INFOS, key_of(MISFIRE_INFO)),
            backfire: self.effect(BACKFIRE_INFOS, key_of(BACKFIRE_INFO)),
            quick_shift: self.effect(QUICK_SHIFT_INFOS, key_of(QUICK_SHIFT_INFO)),
        })
    }
}

/// The struct the block that holds `at` is of.
fn block_type(pso: &Pso, at: usize) -> Option<u32> {
    pso.blocks.iter().find(|b| (b.start..b.start + b.size).contains(&at)).map(|b| b.type_hash)
}

/// The members of record `described` at `at`, with their values.
fn members(pso: &Pso, described: &Struct, at: usize) -> Vec<Member> {
    let value = |m: &vg_game::pso::Member| {
        if WORD_KINDS.contains(&m.kind) {
            pso.u32_at(at + m.offset).unwrap_or(0)
        } else if BYTE_KINDS.contains(&m.kind) {
            u32::from(pso.bytes.get(at + m.offset).copied().unwrap_or(0))
        } else {
            0
        }
    };
    described.members.iter().filter(|m| m.name != UNNAMED).map(|m| Member { name: m.name, kind: m.kind, offset: m.offset, bits: value(m) }).collect()
}

/// The record a map's pair at `pair` leads to.
fn record(pso: &Pso, pair: usize) -> Option<Record> {
    let key = pso.u32_at(pair)?;
    let at = pso.resolve(pso.u64_at(pair + PAIR_ITEM)?)?;
    record_at(pso, key, at, ARRAY_DEPTH)
}

/// How deep arrays of records within records are followed.
const ARRAY_DEPTH: u32 = 2;

/// The record at `at` keyed `key`, of the struct its block is of, with
/// its arrays of records followed `depth` levels down.
fn record_at(pso: &Pso, key: u32, at: usize, depth: u32) -> Option<Record> {
    let type_name = block_type(pso, at)?;
    let described = pso.find(type_name)?;
    let raw = pso.bytes.get(at..at + described.size).unwrap_or_default().to_vec();
    let arrays = if depth == 0 { Vec::new() } else { arrays(pso, described, at, depth - 1) };
    Some(Record { key, type_name, members: members(pso, described, at), arrays, raw })
}

/// The arrays of records of record `described` at `at`. An array's
/// elements are described by the member listed before it: structs in
/// place (sized by their struct), or references to them.
fn arrays(pso: &Pso, described: &Struct, at: usize, depth: u32) -> Vec<(u32, Vec<Record>)> {
    let ms = &described.members;
    let elements = |k: usize| {
        let m = &ms[k];
        let (count, reference) = array_head(pso, at + m.offset, m.kind)?;
        let first = pso.resolve(reference)?;
        let element = k.checked_sub(1).map(|e| &ms[e]);
        let starts: Vec<usize> = if element.is_some_and(|e| e.kind == POINTER) {
            (0..count).filter_map(|n| pso.resolve(pso.u64_at(first + 8 * n)?)).collect()
        } else {
            let size = element.filter(|e| e.kind == STRUCT).and_then(|e| pso.find(e.more)).or_else(|| pso.find(block_type(pso, first)?))?.size;
            (0..count).map(|n| first + n * size).collect()
        };
        Some((m.name, starts.into_iter().filter_map(|e| record_at(pso, 0, e, depth)).collect()))
    };
    (0..ms.len()).filter(|&k| ms[k].name != UNNAMED && is_array(ms[k].kind)).filter_map(elements).collect()
}

/// Whether member type `kind` is an array.
fn is_array(kind: u8) -> bool {
    kind == ARRAY || kind == ARRAY_16
}

/// An array's count and the reference to its elements: a counted array
/// keeps its count first, the reference at +8; the other its reference
/// first, a 16-bit count at +8.
fn array_head(pso: &Pso, at: usize, kind: u8) -> Option<(usize, u64)> {
    match kind {
        ARRAY => Some((pso.u32_at(at)? as usize, pso.u64_at(at + ARRAY_ITEMS)?)),
        ARRAY_16 => {
            let count = pso.bytes.get(at + ARRAY_ITEMS..at + ARRAY_ITEMS + 2)?;
            Some((usize::from(u16::from_le_bytes([count[0], count[1]])), pso.u64_at(at)?))
        }
        _ => None,
    }
}

/// The vehicles' effect info of a `PSIN` payload; `None` if it is not it
/// (no root of its struct).
pub fn read(bytes: &[u8]) -> Option<VehicleEffectInfo> {
    let pso = Pso::read(bytes)?;
    let root_type = pso.find(ROOT)?;
    let root = *pso.instances(root_type).first()?;
    let maps = root_type
        .members
        .iter()
        .filter(|m| m.kind == SMALL_MAP)
        .map(|m| Map { name: m.name, records: pso.small_map(root + m.offset, MAP_PAIR).into_iter().filter_map(|pair| record(&pso, pair)).collect() })
        .collect();
    Some(VehicleEffectInfo { maps })
}

/// Whether a payload names the root's struct (a cheap look before it is
/// parsed).
fn names_root(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PSIN") && bytes.windows(4).any(|w| w == ROOT.to_le_bytes())
}

/// The native table's extension of metadata members, and the largest
/// member looked at (the info is 150 KB).
const METADATA: &str = "#mt";
const MAX_METADATA: u64 = 4 << 20;

/// What the cache folder keeps of which member held the info.
const FOUND: crate::cachekey::FoundItem = crate::cachekey::FoundItem { ending: "vfxvehicleinfo", magic: *b"VGVFXVI1" };

/// The info read from member `slot` of `archive`.
fn read_slot(archive: &RpfArchive, slot: usize) -> Option<VehicleEffectInfo> {
    let entry = archive.entries().get(slot)?;
    if entry.is_archive() || entry.resource_parts().is_some() || entry.size > MAX_METADATA || entry.type_extension() != METADATA {
        return None;
    }
    let mut bytes = Vec::new();
    archive.copy_to(slot, &mut bytes).ok()?;
    names_root(&bytes).then(|| read(&bytes)).flatten()
}

/// The vehicles' effect info among the top members of the archive at
/// `path` (the packs archive), read through the native tables of the
/// reader's workspace `workspace`: the first metadata member that reads
/// as it. Which member it was is kept under `cache` and read from there
/// next time.
pub fn find_native(cache: &Path, workspace: &Path, path: &Path) -> Option<VehicleEffectInfo> {
    let reader = Reader::open(workspace).ok()?;
    let archive = reader.archive_at(path).ok()?;
    let count = archive.entries().len();
    if let Some(slot) = crate::cachekey::found_item(cache, path, FOUND, count)
        && let Some(info) = read_slot(&archive, slot)
    {
        return Some(info);
    }
    let found = (0..count).find_map(|slot| read_slot(&archive, slot).map(|info| (slot, info)));
    let (slot, info) = found?;
    crate::cachekey::keep_found_item(cache, path, FOUND, count, slot);
    Some(info)
}

#[cfg(test)]
mod tests;

//! The entity effect info (`data/effects/vfxentityinfo`): a plain `PSIN`
//! payload of `data.rpf` (`vg_game::pso`) that turns a particle effect
//! extension's `fxName` into the effect it plays.
//!
//! Its root (struct 350c8e74, its name not known) holds 13 small maps,
//! each of a key (the `fxName` an extension holds) to a reference to an
//! entry. The maps stand in the root's order of `fxType` (inferred from
//! their sizes: ambient 276 entries, collision 48, shot 56, break 66,
//! destroy 175, anim 129, rayfire 1, in-water 14, then five small ones;
//! the join of the ambient map to the extensions of `fxType` 0 is
//! complete, measured).
//!
//! Every entry starts with the same members (offsets read from the
//! payload's own schema; names where a name's hash matched):
//!
//! ```text
//! +0  ptFxAssetName (the effect list's asset)  +4  ptFxHashName (the effect)
//! +8  07a4ae8f (a second effect, rarely set)   +12 95e0788a  +16 630e9bab
//! +20 minWindSpeed     +24..+28 five bytes     +32 array 0d3b315a of evolutions
//! +48 array d3046b57 of evolutions             +64 a small map, +88 a struct
//! ```
//!
//! An evolution (c2c61377, 12 bytes): `evoName`, a value (109d7d5e) and a
//! byte (dc85574f). The ambient entry (743c6b11, 312 bytes) goes on with
//! the culling distance at +136 (c93a00b0: moths 15 m, flies 10, leaves
//! 50, cigarette smoke 20, most 100) and four hours at +160 to +172
//! (7f97a600, 16595c89, 05482bcb, 6ab67f72: fade in from, to; fade out
//! from, to; the moths 19, 20, 5, 6, at night only; all 0 for always);
//! these meanings are inferred. The rest of it is kept raw.
//!
//! The effect (`ptFxHashName`) is the effect rule's key in the effect
//! lists (`Library::effect`).

use std::collections::HashMap;
use std::path::Path;

use vg_game::pso::{Member as PsoMember, Pso, Struct as PsoStruct};

use crate::scan::{self, Item, Kind};
use crate::schema;

/// The root's struct (its name not known).
pub const ROOT: u32 = 0x350c_8e74;
/// The ambient map's entry struct (its name not known), and its size.
pub const AMBIENT_ENTRY: u32 = 0x743c_6b11;
pub const AMBIENT_ENTRY_SIZE: usize = 312;
/// The member type of the root's maps (`vg_game::pso::kind::SMALL_MAP`).
const SMALL_MAP: u8 = vg_game::pso::kind::SMALL_MAP;
/// A small map's pair: the key (a u32, then 4 bytes) and a reference.
const MAP_PAIR: usize = 16;
const PAIR_ITEM: usize = 8;
/// An array of the payload's: a reference, then a u16 count at +8.
const ARRAY_COUNT: usize = 8;

/// A member as asked for: the hash of its name, and the offset measured
/// on the dump, taken where an entry's schema does not list it.
#[derive(Debug, Clone, Copy)]
struct Member {
    name: u32,
    measured: usize,
}

const fn named(name: &str, measured: usize) -> Member {
    Member { name: schema::hash(name), measured }
}

const fn hashed(name: u32, measured: usize) -> Member {
    Member { name, measured }
}

const PT_FX_ASSET_NAME: Member = named("ptFxAssetName", 0);
const PT_FX_HASH_NAME: Member = named("ptFxHashName", 4);
const SECOND_EFFECT: Member = hashed(0x07a4_ae8f, 8);
const BASE_FLOATS: [Member; 2] = [hashed(0x95e0_788a, 12), hashed(0x630e_9bab, 16)];
const MIN_WIND_SPEED: Member = named("minWindSpeed", 20);
const BASE_BYTES: [Member; 5] = [hashed(0xb76a_a1bb, 24), hashed(0x045d_2771, 25), hashed(0x7e9b_d3f8, 26), hashed(0x379d_88db, 27), hashed(0x03ea_1b2e, 28)];
const EVOLUTIONS: [Member; 2] = [hashed(0x0d3b_315a, 32), hashed(0xd304_6b57, 48)];
/// The ambient entry's: a range (flies 1, gutters 5, leaves 10), the
/// culling distance, the four hours.
const RANGE: Member = hashed(0x2956_2933, 100);
const CULLING_DISTANCE: Member = hashed(0xc93a_00b0, 136);
const HOURS: [Member; 4] = [hashed(0x7f97_a600, 160), hashed(0x1659_5c89, 164), hashed(0x0548_2bcb, 168), hashed(0x6ab6_7f72, 172)];

/// An evolution's members (struct c2c61377, 12 bytes).
const EVOLUTION_SIZE: usize = 12;
const EVOLUTION_NAME: Member = named("evoName", 0);
const EVOLUTION_VALUE: Member = hashed(0x109d_7d5e, 4);
const EVOLUTION_FLAG: Member = hashed(0xdc85_574f, 8);

/// What every map's entry starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntityInfoEntry {
    /// Its key: what an extension's `fxName` holds.
    pub key: u32,
    /// `ptFxAssetName`: the effect list's asset (not a reliable filter:
    /// the ambient effects say `ent_core` and lie in `ent_core_amb`).
    pub pt_fx_asset_name: u32,
    /// `ptFxHashName`: the effect rule's key.
    pub pt_fx_hash_name: u32,
    /// Member 07a4ae8f: a second effect's key, 0 for most.
    pub second_effect: u32,
}

/// An evolution an entry sets on its effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Evolution {
    /// `evoName`: the hash of the evolution's name.
    pub name: u32,
    /// Member 109d7d5e (a value: inferred) and member dc85574f.
    pub value: f32,
    pub flag: u8,
}

/// An entry of the ambient map.
#[derive(Debug, Clone, PartialEq)]
pub struct AmbientInfo {
    pub entry: EntityInfoEntry,
    /// Members 95e0788a and 630e9bab, raw (0.5 and 1.5 for most).
    pub base_floats: [f32; 2],
    pub min_wind_speed: f32,
    /// The five bytes at +24, raw.
    pub base_bytes: [u8; 5],
    /// The two arrays of evolutions.
    pub evolutions: [Vec<Evolution>; 2],
    /// Member 29562933: a range in metres (inferred).
    pub range: f32,
    /// How far from the eye it plays, in metres (inferred).
    pub culling_distance: f32,
    /// Fade in from, to; fade out from, to: hours of the day (all 0 for
    /// always; inferred).
    pub fade_hours: [f32; 4],
    /// The entry's bytes as they are.
    pub raw: Vec<u8>,
}

/// The entity effect info read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntityInfo {
    /// The root's maps in order (the map numbered `fxType`), each its
    /// entries' common members.
    pub maps: Vec<Vec<EntityInfoEntry>>,
    /// The ambient map's entries in full.
    pub ambient: Vec<AmbientInfo>,
    by_key: HashMap<u32, usize>,
}

impl EntityInfo {
    /// The ambient entry keyed `fx_name`.
    pub fn ambient(&self, fx_name: u32) -> Option<&AmbientInfo> {
        self.by_key.get(&fx_name).map(|&n| &self.ambient[n])
    }

    /// The entry keyed `fx_name` in the map of `fx_type`.
    pub fn entry(&self, fx_type: i32, fx_name: u32) -> Option<&EntityInfoEntry> {
        self.maps.get(usize::try_from(fx_type).ok()?)?.iter().find(|e| e.key == fx_name)
    }
}

/// Where an entry's members lie: as its schema says, else measured.
struct Resolved<'a>(Option<&'a PsoStruct>);

impl Resolved<'_> {
    fn at(&self, member: Member) -> usize {
        let listed = self.0.and_then(|s| s.members.iter().find(|m| m.name == member.name));
        listed.map_or(member.measured, |m| m.offset)
    }
}

/// The struct the block that holds `at` is of.
fn block_type(pso: &Pso, at: usize) -> Option<u32> {
    pso.blocks.iter().find(|b| (b.start..b.start + b.size).contains(&at)).map(|b| b.type_hash)
}

fn f32_at(pso: &Pso, at: usize) -> f32 {
    pso.u32_at(at).map_or(0.0, f32::from_bits)
}

fn byte_at(pso: &Pso, at: usize) -> u8 {
    pso.bytes.get(at).copied().unwrap_or(0)
}

/// The elements of the array at `at` (a reference, a u16 count),
/// `size` bytes apart.
fn array(pso: &Pso, at: usize, size: usize) -> Vec<usize> {
    let count = pso.bytes.get(at + ARRAY_COUNT..at + ARRAY_COUNT + 2).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    match pso.u64_at(at).and_then(|r| pso.resolve(r)) {
        Some(first) if count > 0 => (0..count).map(|i| first + i * size).filter(|&e| e + size <= pso.bytes.len()).collect(),
        _ => Vec::new(),
    }
}

/// The entries of the small map `map` of the root at `root`: each its
/// key and where its entry lies.
fn map_entries(pso: &Pso, root: usize, map: &PsoMember) -> Vec<(u32, usize)> {
    pso.small_map(root + map.offset, MAP_PAIR)
        .into_iter()
        .filter_map(|pair| Some((pso.u32_at(pair)?, pso.resolve(pso.u64_at(pair + PAIR_ITEM)?)?)))
        .collect()
}

fn entry_at(pso: &Pso, key: u32, at: usize) -> EntityInfoEntry {
    let r = Resolved(block_type(pso, at).and_then(|t| pso.find(t)));
    let word = |m: Member| pso.u32_at(at + r.at(m)).unwrap_or(0);
    EntityInfoEntry { key, pt_fx_asset_name: word(PT_FX_ASSET_NAME), pt_fx_hash_name: word(PT_FX_HASH_NAME), second_effect: word(SECOND_EFFECT) }
}

fn evolutions(pso: &Pso, at: usize) -> Vec<Evolution> {
    let r = Resolved(pso.find(0xc2c6_1377));
    array(pso, at, EVOLUTION_SIZE)
        .into_iter()
        .map(|e| Evolution { name: pso.u32_at(e + r.at(EVOLUTION_NAME)).unwrap_or(0), value: f32_at(pso, e + r.at(EVOLUTION_VALUE)), flag: byte_at(pso, e + r.at(EVOLUTION_FLAG)) })
        .collect()
}

fn ambient_at(pso: &Pso, key: u32, at: usize) -> AmbientInfo {
    let described = pso.find(AMBIENT_ENTRY);
    let r = Resolved(described);
    let size = described.map_or(AMBIENT_ENTRY_SIZE, |s| s.size);
    AmbientInfo {
        entry: entry_at(pso, key, at),
        base_floats: BASE_FLOATS.map(|m| f32_at(pso, at + r.at(m))),
        min_wind_speed: f32_at(pso, at + r.at(MIN_WIND_SPEED)),
        base_bytes: BASE_BYTES.map(|m| byte_at(pso, at + r.at(m))),
        evolutions: EVOLUTIONS.map(|m| evolutions(pso, at + r.at(m))),
        range: f32_at(pso, at + r.at(RANGE)),
        culling_distance: f32_at(pso, at + r.at(CULLING_DISTANCE)),
        fade_hours: HOURS.map(|m| f32_at(pso, at + r.at(m))),
        raw: pso.bytes.get(at..at + size).unwrap_or_default().to_vec(),
    }
}

/// The entity effect info of a `PSIN` payload; `None` if it is not it
/// (no root of its struct).
pub fn read(bytes: &[u8]) -> Option<EntityInfo> {
    let pso = Pso::read(bytes)?;
    let root_type = pso.find(ROOT)?;
    let root = *pso.instances(root_type).first()?;
    let mut out = EntityInfo::default();
    for (number, map) in root_type.members.iter().filter(|m| m.kind == SMALL_MAP).enumerate() {
        let entries = map_entries(&pso, root, map);
        out.maps.push(entries.iter().map(|&(key, at)| entry_at(&pso, key, at)).collect());
        if number == super::extension::fx_type::AMBIENT as usize {
            out.ambient = entries.iter().map(|&(key, at)| ambient_at(&pso, key, at)).collect();
        }
    }
    out.by_key = out.ambient.iter().enumerate().map(|(n, a)| (a.entry.key, n)).collect();
    Some(out)
}

/// Whether a payload's bytes name the root's struct (a cheap look before
/// it is parsed).
fn names_root(bytes: &[u8]) -> bool {
    let wanted = ROOT.to_le_bytes();
    bytes.windows(4).any(|w| w == wanted)
}

/// The entity effect info among the payloads a scan found in `data.rpf`
/// (at `archive`, its bytes and items): the first plain `PSIN` payload
/// that reads as it. Which payload it was is kept under `cache` and
/// read from there next time.
pub fn find(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item]) -> Option<EntityInfo> {
    let read_at = |at: usize| items.get(at).and_then(|item| scan::read(bytes, item, usize::MAX).ok()).and_then(|d| read(&d));
    if let Some(at) = crate::cachekey::found_item(cache, archive, FOUND, items.len())
        && let Some(info) = read_at(at)
    {
        return Some(info);
    }
    let candidates = items.iter().enumerate().filter(|(_, i)| i.kind == Kind::Tagged && i.head.starts_with(b"PSIN"));
    for (at, item) in candidates {
        let Ok(data) = scan::read(bytes, item, usize::MAX) else {
            continue;
        };
        if let Some(info) = names_root(&data).then(|| read(&data)).flatten() {
            crate::cachekey::keep_found_item(cache, archive, FOUND, items.len(), at);
            return Some(info);
        }
    }
    None
}

/// What the cache folder keeps of where the payload was found.
const FOUND: crate::cachekey::FoundItem = crate::cachekey::FoundItem { ending: "vfxentityinfo", magic: *b"VGVFXEI1" };

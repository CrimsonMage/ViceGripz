//! The people the title places at scenario points: which may stand at a
//! point, and what each wears (the evaluator's feed "peds at points",
//! 2026-12-15; member names READ where their hashes match, the rest
//! MEASURED on a dump).
//!
//! - **The people's model sets** (data archive, among the model sets
//!   `vehicles.rs` reads): a set's `Models` list holds 72-byte records
//!   whose model key at +0 is 0 for a person; the person is the
//!   `ProfileId` at +32 ([`PROFILE_ID`]), with its `Probability`.
//! - **The profiles** (one payload of the data archive, read through the
//!   native tables): a hash map by profile id of 296-byte profiles
//!   ([`PROFILE`]): +0 `Model`, the asset key of the ped model's name;
//!   `Outfits` ([`OUTFITS`]), the names of the model's choices it may
//!   wear (none: every one). 3,708 profiles; every person of the sets
//!   has one.
//! - **What a person wears** (the catalogue, `appearance`): the model
//!   info whose asset key is the profile's model gives the model's
//!   choices; each is a whole outfit. The outfit's `heads` item names
//!   no drawable, but its property [`HEAD_NAME`] is the hash of the head
//!   drawable's name (`head_mr1_...`, `cs_<x>_head_...`), whose body
//!   type and owner (`assembly::split_part`) say which character of the
//!   assembly the person is. Measured: 7,101 of the 7,102 people's
//!   entries reach a body type and a head this way; the 2,881 animals'
//!   entries are not read here.
//!
//! Which allowed outfit the title dresses a person in is not read in
//! its code: here one is picked by the point (inferred: the choices
//! carry no weights).

use std::collections::HashMap;
use std::path::Path;

use vg_game::pso::{Pso, Struct, kind};

use crate::appearance::Catalogue;
use crate::names::Dictionary;

/// A model record's person: its profile's id (member hash).
pub const PROFILE_ID: u32 = 0xcad4_fad7;
/// A profile's struct type, and its list of outfits allowed (member
/// `Outfits`, by hash).
pub const PROFILE: u32 = 0x2b83_6cda;
pub const OUTFITS: u32 = 0x7835_5e6e;
/// The catalogue category of heads, and the head item's property that
/// holds the hash of the head drawable's name (not named).
pub const HEADS: u32 = 0x378a_d10c;
pub const HEAD_NAME: u32 = 0x4bfd_27dd;

/// A list of `u32` with a 16-bit count after its reference.
const ARRAY_16: u8 = 0x52;

/// One person a model set may place, and how likely.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetPerson {
    pub profile: u32,
    pub probability: f32,
}

/// A profile: the asset key of its ped model's name, and the names of
/// the model's choices it may wear (empty: all of them).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Profile {
    pub model: u64,
    pub outfits: Vec<u32>,
}

/// The people's sets and profiles.
#[derive(Debug, Clone, Default)]
pub struct People {
    /// The people of each model set, by the set's name hash.
    pub sets: HashMap<u32, Vec<SetPerson>>,
    pub profiles: HashMap<u32, Profile>,
}

/// A person dressed: the character of the assembly (its owner, empty
/// for a body type's generic person, and body type), the outfit worn
/// and its head drawable's name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Person {
    pub owner: String,
    pub body: String,
    pub outfit: u32,
    pub head: String,
}

impl Person {
    /// The assembly's name of its character (`mr1`, `cs_x mr1`).
    pub fn character(&self) -> String {
        if self.owner.is_empty() { self.body.clone() } else { format!("{} {}", self.owner, self.body) }
    }
}

impl People {
    /// Reads what the data archive at `path` holds of people, through
    /// the native tables of `workspace`.
    pub fn read_native(workspace: &Path, path: &Path) -> People {
        let mut out = People::default();
        crate::sealed::each_payload(workspace, path, &mut |bytes| out.add(bytes));
        out
    }

    /// Adds what the plain payload `bytes` holds of people's sets and
    /// profiles.
    pub fn add(&mut self, bytes: &[u8]) {
        let Some(pso) = Pso::read(bytes) else {
            return;
        };
        self.add_sets(&pso);
        self.add_profiles(&pso);
    }

    fn add_sets(&mut self, pso: &Pso) {
        let Some(record) = pso.structs.iter().find(|s| s.members.iter().any(|m| m.name == PROFILE_ID)) else {
            return;
        };
        let profile_at = record.members.iter().find(|m| m.name == PROFILE_ID).map_or(0, |m| m.offset);
        let probability_at = record.member("Probability").map(|m| m.offset);
        for set in pso.structs.iter().filter(|s| lists(s, record.name)) {
            let (Some(name), Some(models)) = (set.member("Name"), set.member("Models")) else {
                continue;
            };
            for at in pso.instances(set) {
                let people: Vec<SetPerson> = elements(pso, at + models.offset, models.kind, record.size)
                    .into_iter()
                    .filter(|&e| pso.u64_at(e) == Some(0))
                    .filter_map(|e| {
                        let profile = pso.u32_at(e + profile_at).filter(|&p| p != 0)?;
                        let probability = probability_at.and_then(|p| pso.u32_at(e + p)).map_or(1.0, f32::from_bits);
                        Some(SetPerson { profile, probability })
                    })
                    .collect();
                if let Some(n) = pso.u32_at(at + name.offset).filter(|_| !people.is_empty()) {
                    self.sets.entry(n).or_insert(people);
                }
            }
        }
    }

    fn add_profiles(&mut self, pso: &Pso) {
        let Some(profile) = pso.find(PROFILE) else {
            return;
        };
        // The map's entries: a local struct of a `Key` and an `Item`
        // that is a profile.
        let Some(entry) = pso.structs.iter().find(|s| s.member("Key").is_some() && s.member("Item").is_some_and(|i| i.more == PROFILE)) else {
            return;
        };
        let (key_at, item_at) = (entry.member("Key").map_or(0, |m| m.offset), entry.member("Item").map_or(8, |m| m.offset));
        let model_at = profile.member("Model").map_or(0, |m| m.offset);
        let outfits = profile.members.iter().find(|m| m.name == OUTFITS);
        for owner in &pso.structs {
            // A map's value is described by the member its `more` names.
            let of_profiles = |m: &&vg_game::pso::Member| m.kind == kind::HASH_MAP && owner.members.get((m.more >> 16) as usize).is_some_and(|v| v.more == PROFILE);
            for map in owner.members.iter().filter(of_profiles) {
                for at in pso.instances(owner) {
                    for e in pso.hash_map(at + map.offset, entry.size) {
                        let (Some(key), Some(model)) = (pso.u32_at(e + key_at), pso.u64_at(e + item_at + model_at)) else {
                            continue;
                        };
                        let outfits = outfits.map(|o| elements(pso, e + item_at + o.offset, o.kind, 4).into_iter().filter_map(|v| pso.u32_at(v)).collect()).unwrap_or_default();
                        self.profiles.entry(key).or_insert(Profile { model, outfits });
                    }
                }
            }
        }
    }

    /// The person of `profile` dressed in one of its outfits, picked by
    /// `roll`: its model's choices allowed by the profile, each named by
    /// its head; `None` where the model, its choices or a named head is
    /// not found (the animals' outfits name no head).
    pub fn dress(&self, profile: u32, roll: u32, catalogue: &Catalogue, models: &ModelsByAsset, dictionary: &Dictionary) -> Option<Person> {
        let profile = self.profiles.get(&profile)?;
        let model = *models.0.get(&profile.model)?;
        let choices = catalogue.choices.get(&model)?;
        let allowed: Vec<u32> = choices.iter().filter(|c| profile.outfits.is_empty() || profile.outfits.contains(&c.name)).map(|c| c.outfit).collect();
        if allowed.is_empty() {
            return None;
        }
        let outfit = allowed[roll as usize % allowed.len()];
        let head_hash = catalogue.bag(outfit).of_category(HEADS, HEAD_NAME)?;
        let head = dictionary.lower(head_hash)?.to_owned();
        let (owner, body, ..) = crate::assembly::split_part(&head)?;
        Some(Person { owner, body: body.to_owned(), outfit, head })
    }
}

/// The catalogue's ped models by the asset key of their names (a
/// profile names its model so): the model name's hash.
#[derive(Debug, Clone, Default)]
pub struct ModelsByAsset(pub HashMap<u64, u32>);

impl ModelsByAsset {
    pub fn of(catalogue: &Catalogue) -> ModelsByAsset {
        ModelsByAsset(catalogue.models.values().map(|m| (m.asset, m.name)).collect())
    }
}

/// One of `people` by their probabilities, as `roll` falls.
pub fn pick(people: &[SetPerson], roll: u32) -> Option<SetPerson> {
    let total: f32 = people.iter().map(|p| p.probability.max(0.0)).sum();
    if total <= 0.0 {
        return people.get(roll as usize % people.len().max(1)).copied();
    }
    let mut at = roll as f32 / u32::MAX as f32 * total;
    for p in people {
        if at < p.probability.max(0.0) {
            return Some(*p);
        }
        at -= p.probability.max(0.0);
    }
    people.last().copied()
}

/// Whether `set` has a `Name` and a list `Models` of `record`s.
fn lists(set: &Struct, record: u32) -> bool {
    let Some(models) = set.member("Models").filter(|m| matches!(m.kind, ARRAY_16 | kind::ARRAY)) else {
        return false;
    };
    // The list's elements are described by the member listed before it.
    let element = set.members.iter().take_while(|m| m.name != models.name).last();
    set.member("Name").is_some() && element.is_some_and(|e| e.more == record)
}

/// Where the elements of the list at `at` (of member type `of_kind`)
/// lie, `size` bytes apart.
fn elements(pso: &Pso, at: usize, of_kind: u8, size: usize) -> Vec<usize> {
    let (count, reference) = match of_kind {
        ARRAY_16 => (pso.bytes.get(at + 8..at + 10).map_or(0, |c| usize::from(u16::from_le_bytes([c[0], c[1]]))), pso.u64_at(at)),
        kind::ARRAY => (pso.u32_at(at).unwrap_or(0) as usize, pso.u64_at(at + 8)),
        _ => return Vec::new(),
    };
    match reference.and_then(|r| pso.resolve(r)) {
        Some(first) => (0..count).map(|i| first + i * size).filter(|e| e + size <= pso.bytes.len()).collect(),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests;

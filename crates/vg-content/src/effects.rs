//! The title's particle effect library: the effect lists (`ptxFxList`,
//! `.#pt` resources) of `data/effects/ptfx/fxlists.rpf`, a nested archive
//! of `data.rpf` (147 lists in the dump surveyed), read into
//! renderer-neutral rules.
//!
//! A list is a memory image (`image.rs`). Its root:
//!
//! ```text
//! +0x08 page map           +0x10 pointer to its name
//! +0x20 pointer to a table of the GPU's keyframe slots (not read)
//! +0x28 effect rules       +0x30 emitter rules      +0x38 particle rules
//! ```
//!
//! each a dictionary (`pgDictionary`): +0x20 an array of u32 name hashes
//! (the names in lower case, [`crate::schema::hash_lower`]), +0x30 an
//! array of as many pointers to the rules. The rules ([`rules`],
//! [`particle`]) are described by keyframe properties ([`keyframe`]),
//! named by the hashes of [`properties`].
//!
//! An effect rule plays event emitters, each naming an emitter rule
//! (where particles start, where they head, how many) and a particle rule
//! (how they look and change) of the same list by hash. Names repeat
//! across lists (one effect can be in several): [`Library::effect`] takes
//! the first.
//!
//! The parsing ([`read_list`] and the submodules) is pure: byte slices of
//! an image's two segments in, rules out. [`read_archive`] finds the
//! lists among the items a scan found in an archive (`scan.rs`): the
//! table of contents is not read, so the nested archive whose first image
//! reads as an effect list is taken to be the library, and every image
//! after it, up to the next nested archive, that reads as one is a list.
//!
//! Where the world places effects: the particle effect extensions of
//! archetypes and entities ([`extension`], read over an archive by
//! [`extension_pass`]), the entity effect info that turns their keys into
//! effects ([`entity_info`]), and the two joined into the ambient effects
//! of a region ([`placed`]). Evolutions, the game values that move an
//! effect's curves, are [`evolution`]; the vehicles' effects (exhaust,
//! backfire, nitrous, ...) are named by [`vehicle_info`].

pub mod entity_info;
pub mod evolution;
pub mod extension;
pub mod extension_pass;
pub mod keyframe;
pub mod particle;
pub mod placed;
pub mod properties;
pub mod resource;
pub mod rules;
pub mod vehicle_info;

#[cfg(test)]
mod placement_tests;
#[cfg(test)]
mod tests;

pub use keyframe::{Keyframe, KeyframeProperty, KeyframeTexture};
pub use entity_info::{AmbientInfo, EntityInfo, EntityInfoEntry};
pub use evolution::{Evolution, EvolutionList, EvolutionSource, EvolvedCurve, EvolvedProperty};
pub use extension::{ParticleEffectExtension, ParticleEffectInstance};
pub use extension_pass::ParticleExtensions;
pub use particle::{Behaviour, DrawKind, ParticleRule, ShaderOption};
pub use placed::{PlacedEffect, Source, ambient_in_region};
pub use properties::BehaviourKind;
pub use resource::Resource;
pub use rules::{Domain, DomainShape, EffectRule, EmitterRule, EventEmitter};

use crate::image;
use crate::scan::{self, Item, Kind};

/// Bytes of a list's root read.
pub const ROOT_SIZE: usize = 0x40;
const LIST_NAME: usize = 0x10;
const EFFECT_RULES: usize = 0x28;
const EMITTER_RULES: usize = 0x30;
const PARTICLE_RULES: usize = 0x38;
/// A dictionary's hash array and pointer array.
const DICTIONARY_HASHES: usize = 0x20;
const DICTIONARY_ITEMS: usize = 0x30;

/// One effect list.
#[derive(Debug, Clone, PartialEq)]
pub struct FxList {
    /// Its name (an asset name: `core`, `ent_core_amb`, ...).
    pub name: String,
    /// Its rules in dictionary order; each keeps its dictionary key.
    pub effects: Vec<EffectRule>,
    pub emitters: Vec<EmitterRule>,
    pub particles: Vec<ParticleRule>,
    /// Dictionary entries whose rule did not read (left out above).
    pub unread: usize,
    /// The root's first [`ROOT_SIZE`] bytes as they are.
    pub root: Vec<u8>,
}

impl FxList {
    /// The effect rule keyed `hash`.
    pub fn effect(&self, hash: u32) -> Option<&EffectRule> {
        self.effects.iter().find(|r| r.name_hash == hash)
    }

    /// The emitter rule keyed `hash`.
    pub fn emitter(&self, hash: u32) -> Option<&EmitterRule> {
        self.emitters.iter().find(|r| r.name_hash == hash)
    }

    /// The particle rule keyed `hash`.
    pub fn particle(&self, hash: u32) -> Option<&ParticleRule> {
        self.particles.iter().find(|r| r.name_hash == hash)
    }
}

/// The (name hash, rule address) pairs of the dictionary the pointer at
/// `at` leads to; empty for a null pointer.
fn dictionary(resource: &Resource, at: usize) -> Option<Vec<(u32, usize)>> {
    if resource.u64(at)? == 0 {
        return Some(Vec::new());
    }
    let dictionary = resource.pointer(at)?;
    let (hashes, count) = resource.array(dictionary + DICTIONARY_HASHES)?;
    let (items, item_count) = resource.array(dictionary + DICTIONARY_ITEMS)?;
    if count != item_count {
        return None;
    }
    (0..count).map(|k| Some((resource.u32(hashes + 4 * k)?, resource.pointer(items + 8 * k)?))).collect()
}

/// The rules of the dictionary at `at`, read by `read`; how many did not
/// read is added to `unread`.
fn rules_of<T>(resource: &Resource, at: usize, unread: &mut usize, read: impl Fn(&Resource, usize, u32) -> Option<T>) -> Option<Vec<T>> {
    let entries = dictionary(resource, at)?;
    let rules: Vec<T> = entries.iter().filter_map(|&(hash, rule)| read(resource, rule, hash)).collect();
    *unread += entries.len() - rules.len();
    Some(rules)
}

/// The effect list of the image whose segments are `system` and
/// `graphics`; `None` if it is not one (its root's dictionaries do not
/// read, or its rules do not state the versions of effect and emitter
/// rules).
pub fn read_list(system: &[u8], graphics: &[u8]) -> Option<FxList> {
    let resource = Resource::new(system, graphics);
    let name = resource.text(LIST_NAME)?;
    let mut unread = 0;
    let effects = rules_of(&resource, EFFECT_RULES, &mut unread, rules::read_effect)?;
    let emitters = rules_of(&resource, EMITTER_RULES, &mut unread, rules::read_emitter)?;
    let particles = rules_of(&resource, PARTICLE_RULES, &mut unread, particle::read_particle)?;
    let versions = effects.iter().all(|r| r.version == rules::EFFECT_RULE_VERSION) && emitters.iter().all(|r| r.version == rules::EMITTER_RULE_VERSION);
    let any = !(effects.is_empty() && emitters.is_empty() && particles.is_empty());
    (versions && any).then(|| FxList { name, effects, emitters, particles, unread, root: system[..ROOT_SIZE.min(system.len())].to_vec() })
}

/// An effect list found in an archive, with the item its image starts
/// at.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundList {
    pub item: usize,
    pub list: FxList,
}

/// The effect lists of an archive.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    pub lists: Vec<FoundList>,
    /// Images in the library's archive that did not read as a list.
    pub unread_images: usize,
}

impl Library {
    /// The effect rule keyed `hash` in the first list that has it, with
    /// that list.
    pub fn effect(&self, hash: u32) -> Option<(&FxList, &EffectRule)> {
        self.lists.iter().find_map(|found| Some((&found.list, found.list.effect(hash)?)))
    }

    /// Effect, emitter and particle rules over all lists.
    pub fn totals(&self) -> [usize; 3] {
        self.lists.iter().fold([0; 3], |t, f| [t[0] + f.list.effects.len(), t[1] + f.list.emitters.len(), t[2] + f.list.particles.len()])
    }
}

/// The hash an effect is asked for by: 8 hex digits (with or without
/// `0x`) as they are, else the name's hash in lower case.
pub fn effect_key(text: &str) -> u32 {
    let hex = text.strip_prefix("0x").unwrap_or(text);
    match u32::from_str_radix(hex, 16) {
        Ok(hash) if hex.len() == 8 => hash,
        _ => crate::schema::hash_lower(text),
    }
}

/// Whether `root`, a root's first bytes, has a list's form: pointers into
/// the system segment for its name and three dictionaries.
fn looks_like_list(root: &[u8]) -> bool {
    let system = |at: usize| crate::model::u64_at(root, at).is_some_and(|v| v >> 28 == image::SYSTEM_BASE >> 28);
    [LIST_NAME, EFFECT_RULES, EMITTER_RULES, PARTICLE_RULES].into_iter().all(system)
}

/// The effect list of the image that starts at item `at`, if it is one.
fn list_at(bytes: &[u8], items: &[Item], at: usize) -> Option<FxList> {
    let root = scan::start(bytes, &items[at], ROOT_SIZE).ok()?;
    if !looks_like_list(&root) {
        return None;
    }
    let image = image::load(bytes, items, at).ok()?;
    read_list(&image.system, &image.graphics)
}

fn starts_image(item: &Item) -> bool {
    matches!(item.kind, Kind::Pages | Kind::Directory)
}

/// The effect lists among the items a scan found in an archive whose
/// bytes are `bytes`: the images after the first nested archive whose
/// first image is a list, up to the next nested archive.
pub fn read_archive(bytes: &[u8], items: &[Item]) -> Library {
    let archives: Vec<usize> = items.iter().enumerate().filter(|(_, i)| i.kind == Kind::Archive).map(|(n, _)| n).collect();
    for (k, &archive) in archives.iter().enumerate() {
        let end = archives.get(k + 1).copied().unwrap_or(items.len());
        let images: Vec<usize> = (archive + 1..end).filter(|&n| starts_image(&items[n])).collect();
        let Some(&first) = images.first() else {
            continue;
        };
        let Some(list) = list_at(bytes, items, first) else {
            continue;
        };
        let mut library = Library { lists: vec![FoundList { item: first, list }], unread_images: 0 };
        for &item in &images[1..] {
            match list_at(bytes, items, item) {
                Some(list) => library.lists.push(FoundList { item, list }),
                None => library.unread_images += 1,
            }
        }
        return library;
    }
    Library::default()
}

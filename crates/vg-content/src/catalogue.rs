//! Every model the scanned archives hold, with what its image says of it
//! and a category: buildings, terrain, interiors, props, doors, stand-ins,
//! vehicles, humans, animals, weapons, effects, or unknown.
//!
//! The facts come from one pass over the models' system segments (no
//! buffer is unpacked): the name a drawable states, its geometries per
//! level of detail, its materials and their textures, its skeleton's size
//! and signature. The categories come from those facts, the world's
//! placements and the texture databases, with no list of names:
//!
//! * **The folder of a model's textures.** The texture databases lie in
//!   folders named for what they hold (`peds`, `vehicles`, `weapons`,
//!   `props`, `maps`, `interiors`, `terrain`, `vfx`). A model's textures
//!   vote for their folders; a texture that more than [`SHARED`] of all
//!   models use is a stand-in shared everywhere (a flat normal, a white)
//!   and does not vote. The folder with the most votes wins; a tie gives
//!   none.
//! * **People against animals** (both texture from `peds`): a model
//!   whose material has a shader whose name (from the shader archive)
//!   says `animal`, or whose skeleton has the signature of such a model,
//!   or 90 to 400 bones (the measured animal bodies; human parts carry
//!   fewer, whole human skeletons more), is an animal; and in the order
//!   the archive keeps (a folder's files lie together), a model between
//!   two animals at most [`RUN`] models apart is one too.
//! * **Neighbours**: at most [`GAP`] unknown models in a row between two
//!   models of one category in the archive's order take that category.
//! * **The world** (`category.rs`): a model placed in the world takes
//!   its placements' category where that is a stand-in, an interior's or
//!   a door; else terrain by its textures; else a building at
//!   [`category::LARGE`] across or more, a prop under.

use std::collections::{HashMap, HashSet};

use crate::category;
use crate::model::Root;
use crate::textures::Library;
use crate::world::{Archive, ModelEntry, World};

/// The folders texture databases are named for, as a model's textures
/// vote.
pub const FOLDERS: [&str; 8] = ["peds", "vehicles", "weapons", "props", "maps", "interiors", "terrain", "vfx"];
const PEDS: usize = 0;
const VEHICLES: usize = 1;
const WEAPONS: usize = 2;
const PROPS: usize = 3;
const MAPS: usize = 4;
const INTERIORS: usize = 5;
const TERRAIN: usize = 6;
const VFX: usize = 7;

/// A texture used by more than this share of all models does not vote.
pub const SHARED: f64 = 0.005;
/// Animals this many models apart in an archive's order or fewer make
/// the models between them animals.
pub const RUN: usize = 200;
/// Unknown models this many in a row or fewer between two of one
/// category in an archive's order take that category.
pub const GAP: usize = 16;
/// Bones of the skeletons taken for an animal's body.
pub const ANIMAL_BONES: std::ops::Range<u16> = 90..400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Building,
    Terrain,
    Interior,
    Prop,
    Door,
    StandIn,
    Vehicle,
    Human,
    Animal,
    Weapon,
    Effect,
    Unknown,
}

impl Category {
    pub const ALL: [Category; 12] = [
        Category::Building,
        Category::Terrain,
        Category::Interior,
        Category::Prop,
        Category::Door,
        Category::StandIn,
        Category::Vehicle,
        Category::Human,
        Category::Animal,
        Category::Weapon,
        Category::Effect,
        Category::Unknown,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Category::Building => "Buildings and structures",
            Category::Terrain => "Terrain",
            Category::Interior => "Interiors",
            Category::Prop => "Props",
            Category::Door => "Doors",
            Category::StandIn => "LOD stand-ins",
            Category::Vehicle => "Vehicles",
            Category::Human => "Humans",
            Category::Animal => "Animals",
            Category::Weapon => "Weapons",
            Category::Effect => "Effects",
            Category::Unknown => "Unknown",
        }
    }

    /// A short name, for the self-test's steps.
    pub fn short(self) -> &'static str {
        match self {
            Category::Building => "building",
            Category::Terrain => "terrain",
            Category::Interior => "interior",
            Category::Prop => "prop",
            Category::Door => "door",
            Category::StandIn => "standin",
            Category::Vehicle => "vehicle",
            Category::Human => "human",
            Category::Animal => "animal",
            Category::Weapon => "weapon",
            Category::Effect => "effect",
            Category::Unknown => "unknown",
        }
    }

    /// Its colour (linear RGB, opaque).
    pub fn colour(self) -> [f32; 4] {
        let [r, g, b] = match self {
            Category::Building => [0.8, 0.78, 0.74],
            Category::Terrain => [0.42, 0.62, 0.3],
            Category::Interior => [0.85, 0.6, 0.45],
            Category::Prop => [0.55, 0.5, 0.45],
            Category::Door => [0.95, 0.25, 0.15],
            Category::StandIn => [0.55, 0.62, 0.75],
            Category::Vehicle => [0.25, 0.45, 0.95],
            Category::Human => [0.95, 0.75, 0.55],
            Category::Animal => [0.75, 0.45, 0.2],
            Category::Weapon => [0.35, 0.35, 0.38],
            Category::Effect => [1.0, 0.1, 0.8],
            Category::Unknown => [0.4, 0.4, 0.4],
        };
        [r, g, b, 1.0]
    }

    /// How it is told, in a line.
    pub fn source(self) -> &'static str {
        match self {
            Category::Building => "placed or textured from maps, 30 m across or more",
            Category::Terrain => "most of its textures from the terrain databases",
            Category::Interior => "placed in an interior, or textured from the interiors databases",
            Category::Prop => "placed or textured from maps or props, under 30 m across",
            Category::Door => "placed with a door extension",
            Category::StandIn => "placed only as a coarser level of detail",
            Category::Vehicle => "most of its textures from the vehicles databases",
            Category::Human => "textured from the peds databases, not an animal",
            Category::Animal => "peds textures and an animal shader, an animal's skeleton, or among animals in the archive's order",
            Category::Weapon => "most of its textures from the weapons databases",
            Category::Effect => "most of its textures from the vfx databases",
            Category::Unknown => "no texture votes and not placed",
        }
    }
}

/// What a model's image says of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    /// The name it states (never kept on disk).
    pub name: Option<String>,
    /// Geometries per level of detail, the finest first.
    pub levels: [u16; 4],
    pub materials: u16,
    /// Bones of its skeleton (0 without one) and the skeleton's
    /// signature.
    pub bones: u16,
    pub signature: u64,
    /// A material has a shader whose name says `animal`.
    pub animal_shader: bool,
    /// Its textures' ids, distinct.
    pub textures: Vec<u64>,
    /// Bytes of its image's payloads unpacked.
    pub bytes: u64,
}

impl Facts {
    /// Levels of detail it has.
    pub fn lods(&self) -> usize {
        self.levels.iter().filter(|&&n| n > 0).count()
    }
}

/// The facts of every model of the image at `item` of `archive` that
/// `entries` lists (their numbers in `models`), in that order; `None`
/// where the image or the drawable does not read.
pub fn image_facts(archive: &Archive, models: &[ModelEntry], entries: &[u32], animal: &HashSet<u32>) -> Vec<Option<Facts>> {
    let Some(first) = entries.first().map(|&n| models[n as usize]) else {
        return Vec::new();
    };
    let item = first.item as usize;
    let bytes = crate::image::group(&archive.items, item)
        .map_or(0, |range| archive.items[range].iter().map(|i| i.unpacked).sum());
    let system = crate::image::load_system(archive.file.bytes(), &archive.items, item);
    if let Some(range) = crate::image::group(&archive.items, item) {
        let (first, last) = (archive.items[range.start], archive.items[range.end - 1]);
        archive.file.release(first.offset, last.offset + last.size - first.offset);
    }
    let Ok(Some(system)) = system else {
        return vec![None; entries.len()];
    };
    entries
        .iter()
        .map(|&n| {
            let entry = &models[n as usize];
            let at = entry.at as usize;
            let drawable = crate::model::drawable(&system, at)?;
            let mut textures: Vec<u64> = drawable.materials.iter().flat_map(|m| m.textures.iter().map(|t| t.id)).collect();
            textures.sort_unstable();
            textures.dedup();
            let name = crate::model::drawable_name(&system, at)
                .or_else(|| (entry.root == Root::Fragment).then(|| crate::model::drawable_name(&system, 0)).flatten());
            let (bones, signature) = crate::skeleton::head(&system, at).map_or((0, 0), |(_, n, s)| (n as u16, s));
            Some(Facts {
                name,
                levels: drawable.levels.each_ref().map(|l| l.len().min(usize::from(u16::MAX)) as u16),
                materials: drawable.materials.len() as u16,
                bones,
                signature,
                animal_shader: drawable.materials.iter().any(|m| animal.contains(&m.shader)),
                textures,
                bytes,
            })
        })
        .collect()
}

/// The models' numbers grouped by the image they lie in, in the
/// archives' order.
pub fn images(models: &[ModelEntry]) -> Vec<Vec<u32>> {
    let mut order: Vec<u32> = (0..models.len() as u32).collect();
    order.sort_by_key(|&n| {
        let m = &models[n as usize];
        (m.archive, m.item, m.at)
    });
    order
        .chunk_by(|&a, &b| {
            let (a, b) = (&models[a as usize], &models[b as usize]);
            (a.archive, a.item) == (b.archive, b.item)
        })
        .map(<[u32]>::to_vec)
        .collect()
}

/// The facts of every model of `archives` (names left out), read on
/// `threads` threads.
pub fn read_all(archives: &[Archive], models: &[ModelEntry], animal: &HashSet<u32>, threads: usize) -> Vec<Option<Facts>> {
    let groups = images(models);
    let facts = std::sync::Mutex::new(vec![None; models.len()]);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                while let Some(group) = groups.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let archive = &archives[usize::from(models[group[0] as usize].archive)];
                    let found = image_facts(archive, models, group, animal);
                    if let Ok(mut facts) = facts.lock() {
                        for (&m, f) in group.iter().zip(found) {
                            facts[m as usize] = f.map(|f| Facts { name: None, ..f });
                        }
                    }
                }
            });
        }
    });
    facts.into_inner().unwrap_or_default()
}

/// The folder (a number in [`FOLDERS`]) of each texture database of
/// `library`, by the name of the folder it lies in.
pub fn folders(library: &Library) -> Vec<Option<u8>> {
    library
        .files()
        .iter()
        .map(|f| {
            let folder = f.path().parent()?.file_name()?.to_str()?.to_ascii_lowercase();
            FOLDERS.iter().position(|&n| n == folder).map(|n| n as u8)
        })
        .collect()
}

/// The folder each texture votes for: `folder_of(id)`.
pub fn folder_of<'a>(library: &'a Library, folders: &'a [Option<u8>]) -> impl Fn(u64) -> Option<u8> + 'a {
    move |id| {
        let (file, _) = library.find(id)?;
        let n = library.files().iter().position(|f| std::ptr::eq(f, file))?;
        folders.get(n).copied().flatten()
    }
}

/// What the world says of a model: its placements' category, if placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    No,
    As(category::Category),
}

/// The world's category of each model hash that is placed: of its first
/// placement.
pub fn placed(world: &World) -> HashMap<u32, category::Category> {
    let mut out = HashMap::new();
    for p in &world.index.placements {
        out.entry(p.model).or_insert_with(|| category::of(world, p, false, None));
    }
    out
}

fn across(m: &ModelEntry) -> f32 {
    (0..3).map(|a| (m.high[a] - m.low[a]).powi(2)).sum::<f32>().sqrt()
}

/// The folder most of `votes` name, if no other has as many.
fn winner(votes: &[u32; FOLDERS.len()]) -> Option<usize> {
    let (best, &count) = votes.iter().enumerate().max_by_key(|(_, v)| **v)?;
    let tied = votes.iter().filter(|&&v| v == count).count() > 1;
    (count > 0 && !tied).then_some(best)
}

/// The category by the world, the box and the folders, for a model that
/// none of the people, vehicles, weapons and effects rules took.
fn by_world(entry: &ModelEntry, placed: Placed, folder: Option<usize>) -> Category {
    use category::Category as W;
    let large = across(entry) >= category::LARGE;
    match (placed, folder) {
        (Placed::As(W::StandIn), _) => Category::StandIn,
        (Placed::As(W::Interior | W::Set), _) => Category::Interior,
        (Placed::As(W::Door), _) => Category::Door,
        (_, Some(TERRAIN)) => Category::Terrain,
        (Placed::As(W::Structure), _) => Category::Building,
        (Placed::As(_), _) if large => Category::Building,
        (Placed::As(_), _) => Category::Prop,
        (Placed::No, Some(INTERIORS)) => Category::Interior,
        (Placed::No, Some(MAPS | PROPS)) if large => Category::Building,
        (Placed::No, Some(MAPS | PROPS)) => Category::Prop,
        _ => Category::Unknown,
    }
}

/// The category of every model (`models[n]` with `facts[n]`, `None`
/// for one that did not read); `placed(n)` says what the world says,
/// `folder_of(id)` the folder of a texture.
pub fn categorize(models: &[ModelEntry], facts: &[Option<Facts>], placed: impl Fn(usize) -> Placed, folder_of: impl Fn(u64) -> Option<u8>) -> Vec<Category> {
    let mut uses: HashMap<u64, u32> = HashMap::new();
    for f in facts.iter().flatten() {
        for &id in &f.textures {
            *uses.entry(id).or_default() += 1;
        }
    }
    let limit = (models.len() as f64 * SHARED).max(8.0) as u32;
    let mut folder_cache: HashMap<u64, Option<u8>> = HashMap::new();
    let mut out: Vec<Category> = Vec::with_capacity(models.len());
    for (n, entry) in models.iter().enumerate() {
        let mut votes = [0u32; FOLDERS.len()];
        for &id in facts[n].iter().flat_map(|f| &f.textures) {
            if uses.get(&id).is_some_and(|&u| u > limit) {
                continue;
            }
            if let Some(f) = *folder_cache.entry(id).or_insert_with(|| folder_of(id)) {
                votes[usize::from(f)] += 1;
            }
        }
        let folder = winner(&votes);
        out.push(match folder {
            Some(PEDS) => Category::Human,
            Some(VEHICLES) => Category::Vehicle,
            Some(WEAPONS) => Category::Weapon,
            Some(VFX) => Category::Effect,
            _ => by_world(entry, placed(n), folder),
        });
    }
    animals(models, facts, &mut out);
    neighbours(models, &mut out);
    out
}

/// Gives a run of at most [`GAP`] unknown models the category of the
/// models on both sides of it in the archive's order, where those agree.
fn neighbours(models: &[ModelEntry], out: &mut [Category]) {
    let mut by_archive: HashMap<u8, Vec<usize>> = HashMap::new();
    for (n, m) in models.iter().enumerate() {
        by_archive.entry(m.archive).or_default().push(n);
    }
    for list in by_archive.values_mut() {
        list.sort_by_key(|&n| (models[n].item, models[n].at));
        let mut k = 0;
        while k < list.len() {
            if out[list[k]] != Category::Unknown {
                k += 1;
                continue;
            }
            let end = (k..list.len()).find(|&e| out[list[e]] != Category::Unknown).unwrap_or(list.len());
            let before = k.checked_sub(1).map(|b| out[list[b]]);
            let after = list.get(end).map(|&n| out[n]);
            if end - k <= GAP && before.is_some() && before == after {
                for &n in &list[k..end] {
                    out[n] = before.unwrap_or(Category::Unknown);
                }
            }
            k = end;
        }
    }
}

/// Turns the people that are animals into animals (see the module's
/// comment).
fn animals(models: &[ModelEntry], facts: &[Option<Facts>], out: &mut [Category]) {
    let signatures: HashSet<u64> = facts
        .iter()
        .zip(out.iter())
        .filter_map(|(f, c)| f.as_ref().filter(|f| *c == Category::Human && f.animal_shader && f.bones > 0).map(|f| f.signature))
        .collect();
    let seed = |f: &Facts| f.animal_shader || (f.bones > 0 && (signatures.contains(&f.signature) || ANIMAL_BONES.contains(&f.bones)));
    // The people of each archive in the archive's order.
    let mut people: HashMap<u8, Vec<usize>> = HashMap::new();
    for (n, c) in out.iter().enumerate() {
        if *c == Category::Human {
            people.entry(models[n].archive).or_default().push(n);
        }
    }
    for list in people.values_mut() {
        list.sort_by_key(|&n| (models[n].item, models[n].at));
        let seeds: Vec<usize> = (0..list.len()).filter(|&k| facts[list[k]].as_ref().is_some_and(seed)).collect();
        for &k in &seeds {
            out[list[k]] = Category::Animal;
        }
        for pair in seeds.windows(2) {
            if pair[1] - pair[0] <= RUN {
                for &n in &list[pair[0]..pair[1]] {
                    out[n] = Category::Animal;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(item: u32, size: f32) -> ModelEntry {
        ModelEntry {
            name: item,
            item,
            root: Root::Drawable,
            at: 0,
            sphere: [0.0; 4],
            low: [0.0; 3],
            high: [size, 0.0, 0.0],
            archive: 0,
        }
    }

    fn facts(textures: &[u64]) -> Option<Facts> {
        Some(Facts { textures: textures.to_vec(), levels: [1, 0, 0, 0], ..Facts::default() })
    }

    /// Texture ids 100.. lie in peds, 200.. in vehicles, 300.. weapons,
    /// 400.. maps, 500.. terrain; 999 everywhere.
    fn folder(id: u64) -> Option<u8> {
        Some(match id / 100 {
            1 => PEDS,
            2 => VEHICLES,
            3 => WEAPONS,
            4 => MAPS,
            5 => TERRAIN,
            9 => MAPS,
            _ => return None,
        } as u8)
    }

    #[test]
    fn textures_vote_and_the_world_decides_the_rest() {
        let mut models: Vec<ModelEntry> = (0..10).map(|i| entry(i, 5.0)).collect();
        models[4].high = [50.0, 0.0, 0.0];
        let mut all = vec![
            facts(&[201, 202, 101]),  // vehicle
            facts(&[301]),            // weapon
            facts(&[501, 502, 401]),  // terrain
            facts(&[401]),            // small, placed: prop
            facts(&[401]),            // large, unplaced, maps: building
            facts(&[401, 501]),       // a tie: by the world
            None,                     // unread
            facts(&[]),               // nothing: unknown
            facts(&[401]),            // placed as a stand-in
            facts(&[401]),            // placed as a door
        ];
        // A texture every model uses does not vote (here 999 would make
        // the weapon a building's).
        for f in all.iter_mut().flatten() {
            f.textures.push(999);
        }
        let placed = |n: usize| match n {
            3 | 5 => Placed::As(category::Category::Prop),
            8 => Placed::As(category::Category::StandIn),
            9 => Placed::As(category::Category::Door),
            _ => Placed::No,
        };
        let got = categorize(&models, &all, placed, folder);
        use Category::*;
        assert_eq!(got, [Vehicle, Weapon, Terrain, Prop, Building, Prop, Unknown, Unknown, StandIn, Door]);
    }

    #[test]
    fn unknown_runs_between_two_alike_take_their_category() {
        let models: Vec<ModelEntry> = (0..7).map(|i| entry(i, 1.0)).collect();
        use Category::*;
        let mut got = [Vehicle, Unknown, Unknown, Vehicle, Unknown, Weapon, Unknown];
        neighbours(&models, &mut got);
        assert_eq!(got, [Vehicle, Vehicle, Vehicle, Vehicle, Unknown, Weapon, Unknown]);
    }

    #[test]
    fn animals_are_told_by_shader_skeleton_and_their_neighbours() {
        let models: Vec<ModelEntry> = (0..8).map(|i| entry(i, 1.0)).collect();
        let ped = |shader: bool, bones: u16, signature: u64| {
            Some(Facts { textures: vec![101], animal_shader: shader, bones, signature, ..Facts::default() })
        };
        let all = vec![
            ped(false, 40, 1), // a human head
            ped(true, 20, 7),  // an animal by its shader
            ped(false, 0, 0),  // between two animals: an animal
            ped(false, 20, 7), // the animal's skeleton
            ped(false, 150, 3),// an animal's bone count
            ped(false, 60, 2), // after the last animal: human
            ped(false, 0, 0),
            ped(false, 500, 4),// a whole human skeleton
        ];
        let got = categorize(&models, &all, |_| Placed::No, folder);
        use Category::*;
        assert_eq!(got, [Human, Animal, Animal, Animal, Animal, Human, Human, Human]);
    }
}

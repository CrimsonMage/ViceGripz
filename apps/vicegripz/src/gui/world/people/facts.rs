//! What the people read of the dump, off the window's thread: the
//! people's model sets and profiles (`vg_content::people`, through the
//! native tables), the catalogue of outfits, the characters the
//! assembly groups from the characters' archive; and, as the eye moves,
//! who stands at the points about it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use vg_content::appearance::Library;
use vg_content::assembly::{self, Entry, Ped};
use vg_content::model::Root;
use vg_content::names::Dictionary;
use vg_content::people::{ModelsByAsset, People, Person};
use vg_content::wardrobe::{Wardrobe, asset_key};

use super::super::Data;
use crate::gui::models::assembled::outfit::keys_by_name;

/// What the people know of the dump.
pub struct Facts {
    pub people: People,
    /// The wardrobe of the characters' archive: its catalogue of outfits.
    pub wardrobe: Arc<Wardrobe>,
    pub models: ModelsByAsset,
    /// The appearance library of the data archive (skin tones, ...).
    pub library: Library,
    /// The characters (no animals), and each one's drawables by the
    /// asset keys of their names (`outfit::keys_by_name`).
    pub peds: Vec<Ped>,
    pub keys: Vec<HashMap<u64, (usize, usize, usize)>>,
}

impl Facts {
    /// The character `person` is, by its number among [`Facts::peds`].
    pub fn ped_of(&self, person: &Person) -> Option<usize> {
        let name = person.character();
        self.peds.iter().position(|p| p.name == name)
    }

    /// Where character `ped`'s head named `head` is: (slot, drawable,
    /// variant).
    pub fn head_of(&self, ped: usize, head: &str) -> Option<(usize, usize, usize)> {
        self.keys.get(ped)?.get(&asset_key(assembly::stem(head))).copied()
    }
}

/// The data archive's file name in the dump's folder.
const DATA_ARCHIVE: &str = "data.rpf";

/// Reads the facts: the sets and profiles need the native tables'
/// workspace (they are ciphered in the archive).
pub fn read(data: &Data, dictionary: &Dictionary, root: &Path) -> Result<Facts, String> {
    let workspace = vg_content::sealed::workspace().ok_or("the people's model sets are read through the native tables: no workspace is set (VG_RPF9_WORKSPACE)")?;
    let people = People::read_native(&workspace, &root.join(DATA_ARCHIVE));
    if people.sets.is_empty() || people.profiles.is_empty() {
        return Err("no model set of people or no profile was read".into());
    }
    let archive = characters_archive(data, dictionary).ok_or("no archive of character parts")?;
    let entries = entries(data, dictionary, archive);
    let peds: Vec<Ped> = assembly::peds(&entries).into_iter().filter(|p| !p.animal).collect();
    let name_of = |m: u32| data.world.index.models.get(m as usize).and_then(|e| dictionary.lower(e.name));
    let keys = peds.iter().map(|p| keys_by_name(p, name_of)).collect();
    let wardrobe = data.wardrobe(archive);
    let models = ModelsByAsset::of(&wardrobe.outfits);
    let library = data.archives.iter().find(|a| a.path.file_name().is_some_and(|n| n == DATA_ARCHIVE)).map(|a| Library::find(a.file.bytes(), &a.items)).unwrap_or_default();
    Ok(Facts { people, wardrobe, models, library, peds, keys })
}

/// The archive that holds the most character parts (by their names).
fn characters_archive(data: &Data, dictionary: &Dictionary) -> Option<u8> {
    let mut counts: HashMap<u8, usize> = HashMap::new();
    for m in &data.world.index.models {
        if dictionary.lower(m.name).is_some_and(|n| assembly::split_part(n).is_some()) {
            *counts.entry(m.archive).or_default() += 1;
        }
    }
    counts.into_iter().max_by_key(|&(archive, n)| (n, archive)).map(|(archive, _)| archive)
}

/// The named models of `archive` as the assembly groups them, each with
/// its image's bytes unpacked (of images of one name a character takes
/// the largest).
fn entries<'a>(data: &Data, dictionary: &'a Dictionary, archive: u8) -> Vec<Entry<'a>> {
    let Some(items) = data.archives.get(usize::from(archive)).map(|a| &a.items) else {
        return Vec::new();
    };
    let bytes = |item: u32| vg_content::image::group(items, item as usize).map_or(0, |range| items[range].iter().map(|i| i.unpacked).sum());
    data.world
        .index
        .models
        .iter()
        .enumerate()
        .filter(|(_, m)| m.archive == archive)
        .filter_map(|(k, m)| {
            let name = dictionary.lower(m.name)?;
            Some(Entry { model: k as u32, name, bones: 0, fragment: m.root == Root::Fragment, bytes: bytes(m.item) })
        })
        .collect()
}

/// A person standing at a scenario point.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    pub point: u32,
    pub position: [f32; 3],
    /// The way it faces (radians, as the point stores it).
    pub heading: f32,
    /// The hours its point is used at.
    pub hours: u32,
    pub person: Person,
}

/// Salts of the rolls: which of a set's people stands at a point, and
/// which allowed outfit it wears.
const WHO: u32 = 0x9e0b_1e5d;
const WEARS: u32 = 0x0c10_7e55;

/// The people at the points within `radius` of `centre` (seen from
/// above), nearest first, at most `most`: each point's model set's
/// person picked by the set's probabilities, dressed in one of its
/// allowed outfits (the same each time for a point). Points whose set
/// is no set of people, or whose person does not dress as a character
/// the assembly knows, stay empty; a point listed twice is taken once.
pub fn standing(data: &Data, facts: &Facts, dictionary: &Dictionary, centre: [f32; 2], radius: f32, most: usize) -> Vec<Standing> {
    let points = &data.world.index.points;
    let mut near: Vec<(f32, u32)> = points
        .iter()
        .enumerate()
        .map(|(k, p)| ((p.position[0] - centre[0]).powi(2) + (p.position[1] - centre[1]).powi(2), k as u32))
        .filter(|(d, _)| *d <= radius * radius)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut systems: HashMap<(u8, u32), Option<Vec<u8>>> = HashMap::new();
    let mut out: Vec<Standing> = Vec::new();
    for (_, k) in near {
        if out.len() >= most {
            break;
        }
        let p = &points[k as usize];
        if out.iter().any(|o| (o.position[0] - p.position[0]).hypot(o.position[1] - p.position[1]) < 0.5 && (o.position[2] - p.position[2]).abs() < 1.0) {
            continue;
        }
        let system = systems.entry((p.archive, p.item)).or_insert_with(|| {
            let archive = data.archives.get(usize::from(p.archive))?;
            vg_content::image::load_system(archive.file.bytes(), &archive.items, p.item as usize).ok()?
        });
        let Some(set) = system.as_deref().and_then(|s| vg_content::marks::point_details(s, p.position)).and_then(|d| facts.people.sets.get(&d.model_set)) else {
            continue;
        };
        let Some(chosen) = vg_content::people::pick(set, mix(k, WHO)) else {
            continue;
        };
        let Some(person) = facts.people.dress(chosen.profile, mix(k, WEARS), &facts.wardrobe.outfits, &facts.models, dictionary).filter(|p| facts.ped_of(p).is_some()) else {
            continue;
        };
        out.push(Standing { point: k, position: p.position, heading: p.heading, hours: p.hours, person });
    }
    out
}

/// A point's roll: its number and a salt mixed (a finaliser of the
/// MurmurHash family; any even spread will do).
pub fn mix(a: u32, b: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9e37_79b9) ^ b.wrapping_add(0x7f4a_7c15).rotate_left(13);
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^ (h >> 13)
}

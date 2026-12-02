//! What the traffic reads of the dump, off the window's thread: the
//! vehicle data of the data archive (`vg_content::vehicles`), the road
//! paths of the world's archives (`vg_content::roads`), the vehicles'
//! names by the keys model sets name them by; and, as the eye moves, the
//! parked vehicles of the spawn points about it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};


use vg_content::roads::Roads;
use vg_content::vehicles::Vehicles;

use super::super::Data;
use super::super::named::Gathered;
use super::drive::mix;

/// What the traffic knows of the dump.
pub struct Facts {
    pub vehicles: Vehicles,
    pub roads: Roads,
    /// The names of the vehicles with a handling entry, by the key model
    /// sets name their models by (`wardrobe::asset_key`).
    pub names: HashMap<u64, String>,
    /// The vehicle spawn points of the world (numbers in its points).
    pub spawns: Vec<u32>,
}

/// The data archive's file name in the dump's folder.
const DATA_ARCHIVE: &str = "data.rpf";

/// Reads the facts: about a second for the vehicle data, the roads of the
/// world archive from the cache (half a minute the first time).
pub fn read(data: &Data, names: &Gathered, root: &Path, cache: &Path) -> Result<Facts, String> {
    let vehicles = read_vehicles(root, cache)?;
    // The roads are the world archive's: the one most placements are in.
    let mut counts = vec![0usize; data.archives.len()];
    for p in &data.world.index.placements {
        if let Some(c) = counts.get_mut(usize::from(p.archive)) {
            *c += 1;
        }
    }
    let world = counts.iter().enumerate().max_by_key(|(_, c)| **c).map(|(k, _)| k);
    let roads = match world.and_then(|k| data.archives.get(k)) {
        Some(archive) => vg_content::roads::open(cache, archive, &mut |_| true).map_err(|e| e.to_string())?.unwrap_or_default(),
        None => Roads::default(),
    };
    let names = names
        .names
        .dictionary
        .lower_names()
        .filter(|n| vehicles.has_handling(vg_content::schema::hash_lower(n)))
        .map(|n| (vg_content::wardrobe::asset_key(n), n.to_owned()))
        .collect();
    let spawns = data.world.index.points.iter().enumerate().filter(|(_, p)| vehicles.spawn_types.contains(&p.scenario)).map(|(k, _)| k as u32).collect();
    Ok(Facts { vehicles, roads, names, spawns })
}

fn read_vehicles(root: &Path, cache: &Path) -> Result<Vehicles, String> {
    let path: PathBuf = root.join(DATA_ARCHIVE);
    let index = vg_content::scan::load(cache, &path).map_err(|e| e.to_string())?.ok_or_else(|| format!("{} is not scanned", path.display()))?;
    let file = vg_content::map::Mapped::open(&path).map_err(|e| e.to_string())?;
    let archive = vg_content::world::Archive { path: path.clone(), file, items: index.items };
    let mut vehicles = Vehicles::read(&archive);
    if let Some(workspace) = vg_content::sealed::workspace() {
        vehicles.add_native(&workspace, &path);
    }
    Ok(vehicles)
}

/// A parked vehicle: where it stands, the way it faces (radians, as the
/// point stores it) and its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Parked {
    pub point: u32,
    pub position: [f32; 3],
    pub heading: f32,
    pub name: String,
}

/// The vehicles parked at the spawn points within `radius` of `centre`
/// (seen from above), nearest first, at most `most`: each point's model
/// set's model picked by the set's probabilities (the same each time for
/// a point). Points whose set names no vehicle with handling stay empty;
/// a point listed twice is taken once.
pub fn parked(data: &Data, facts: &Facts, centre: [f32; 2], radius: f32, most: usize) -> Vec<Parked> {
    let points = &data.world.index.points;
    let mut near: Vec<(f32, u32)> = facts
        .spawns
        .iter()
        .map(|&k| {
            let p = points[k as usize].position;
            ((p[0] - centre[0]).powi(2) + (p[1] - centre[1]).powi(2), k)
        })
        .filter(|(d, _)| *d <= radius * radius)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    for (_, k) in near {
        if out.len() >= most {
            break;
        }
        let p = &points[k as usize];
        // The world lists some points twice (a map met in two places).
        if out.iter().any(|o: &Parked| (o.position[0] - p.position[0]).hypot(o.position[1] - p.position[1]) < 0.5 && (o.position[2] - p.position[2]).abs() < 1.0) {
            continue;
        }
        let Some(set) = super::super::named::details(data, p).and_then(|d| facts.vehicles.sets.get(&d.model_set)) else {
            continue;
        };
        let known: Vec<(f32, &String)> = set.models.iter().filter_map(|m| Some((m.probability.max(0.0), facts.names.get(&m.key)?))).collect();
        let Some(name) = pick(&known, mix(k, 0x5ca1_ab1e)) else {
            continue;
        };
        out.push(Parked { point: k, position: p.position, heading: p.heading, name: name.clone() });
    }
    out
}

/// One of `choices` by their weights, as `roll` falls.
fn pick<'a>(choices: &[(f32, &'a String)], roll: u32) -> Option<&'a String> {
    let total: f32 = choices.iter().map(|c| c.0).sum();
    if choices.is_empty() {
        return None;
    }
    if total <= 0.0 {
        return Some(choices[roll as usize % choices.len()].1);
    }
    let mut at = (roll as f32 / u32::MAX as f32) * total;
    for (weight, name) in choices {
        if at < *weight {
            return Some(name);
        }
        at -= weight;
    }
    choices.last().map(|c| c.1)
}

/// The names most parked, most first: what the traffic about drives.
pub fn local_mix(parked: &[Parked], most: usize) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for p in parked {
        *counts.entry(&p.name).or_default() += 1;
    }
    let mut ranked: Vec<(&str, usize)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    ranked.into_iter().take(most).map(|(n, _)| n.to_owned()).collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_follows_the_weights() {
        let (a, b) = ("a".to_owned(), "b".to_owned());
        let choices = [(1.0, &a), (3.0, &b)];
        assert_eq!(pick(&choices, 0), Some(&a));
        assert_eq!(pick(&choices, u32::MAX / 2), Some(&b));
        assert_eq!(pick(&[], 5), None);
        let none = [(0.0, &a), (0.0, &b)];
        assert_eq!(pick(&none, 3), Some(&b));
    }

    #[test]
    fn the_local_mix_ranks_the_most_parked_first() {
        let p = |name: &str| Parked { point: 0, position: [0.0; 3], heading: 0.0, name: name.to_owned() };
        let parked = [p("van"), p("taxi"), p("taxi"), p("bus")];
        assert_eq!(local_mix(&parked, 2), ["taxi", "bus"]);
    }
}

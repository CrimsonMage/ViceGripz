//! Levels of detail linked: each placement's coarser stand-in.
//!
//! An entity states its stand-in by a number (`parentIndex`) among the
//! entities of another map. That map is not the one `CMapData.parent`
//! names (set on 2,057 of 24,900 maps of the world archive) but one of the
//! maps the entity's map lists in the array at +88 of its `CMapData`
//! (member hash `75d16adf`, a list of names): of those, the one with an
//! entity of that number at a coarser level. Measured about the south
//! beach (400 m, 52,454 placements): 13,925 state a stand-in, 5,931 are
//! found so (42.6%), every one at a coarser level; the rest name maps no
//! archive holds (988) or numbers past the maps found (7,006). Finding
//! them by place instead (the nearest coarser entity of that number whose
//! model reaches the child) disagrees with the maps' links in a third of
//! the cases, so it is not used.
//!
//! The maps' names and lists are read once per archive, the sealed
//! directories' through the native table reader (`sealed.rs`), and kept
//! in the cache.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::image::{self, Segment};
use crate::scan::{self, Item, Kind};
use crate::world::{Archive, World};
use crate::{Error, schema};

const MAGIC: &[u8; 8] = b"VVMAPS01";

/// The member of `CMapData` that lists the maps it depends on.
const DEPENDS: u32 = 0x75d1_6adf;

/// Threads the pass runs on.
const THREADS: usize = 4;

/// A map's name and the names of the maps it depends on.
type Info = (u32, Vec<u32>);

/// The name and the dependencies the map directory `system` states.
fn info(system: &[u8]) -> Option<Info> {
    let map = schema::hash("CMapData");
    let (structs, blocks) = (schema::structs_in(system)?, image::blocks_in(system)?);
    let s = structs.iter().find(|s| s.name == map)?;
    let name_at = s.offset("name", schema::kind::NAME)?;
    let b = blocks.iter().find(|b| b.kind == map && b.segment == Segment::System)?;
    let word = |at: usize| system.get(at..at + 4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
    let name = word(b.offset + name_at)?;
    let depends = s.members.iter().find(|m| m.name == DEPENDS).and_then(|m| schema::array_at(system, b.offset + m.offset as usize));
    let depends = depends.map_or_else(Vec::new, |(_, start, count)| (0..count).filter_map(|k| word(start + 4 * k)).collect());
    Some((name, depends))
}

/// Items looked at between two calls of `progress`.
const CHUNK: usize = 20_000;

/// The maps of `archive` by item: read from the cache, or by one pass
/// over its directories (and its sealed ones) kept there. `progress`
/// hears how many items are done and stops the pass by returning `false`
/// (then nothing is kept).
pub fn maps(cache: &Path, archive: &Archive, progress: &mut dyn FnMut(usize) -> bool) -> Result<Option<HashMap<u32, Info>>, Error> {
    let path = crate::cachekey::archive_file(cache, &archive.path, "maps");
    let (size, modified) = crate::cachekey::stamp(&archive.path)?;
    if let Some(found) = load(&path, size, modified, archive.items.len()) {
        return Ok(Some(found));
    }
    let (bytes, items) = (archive.file.bytes(), &archive.items);
    let mut found = HashMap::new();
    for start in (0..items.len()).step_by(CHUNK) {
        let end = (start + CHUNK).min(items.len());
        found.extend(pass(bytes, items, start..end));
        if !progress(end) {
            return Ok(None);
        }
    }
    for (at, system) in crate::sealed::systems(cache, &archive.path, bytes, items, &mut |_| true)? {
        if let Some(i) = info(&system) {
            found.insert(at, i);
        }
    }
    save(&path, size, modified, items.len(), &found)?;
    Ok(Some(found))
}

/// The maps of the items `range`, read on a few threads.
fn pass(bytes: &[u8], items: &[Item], range: std::ops::Range<usize>) -> Vec<(u32, Info)> {
    let next = AtomicUsize::new(range.start);
    let found = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..THREADS {
            s.spawn(|| {
                let mut mine = Vec::new();
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    if at >= range.end {
                        break;
                    }
                    if let Some(i) = map_at(bytes, items, at) {
                        mine.push((at as u32, i));
                    }
                }
                if let Ok(mut f) = found.lock() {
                    f.extend(mine);
                }
            });
        }
    });
    found.into_inner().unwrap_or_default()
}

/// The map the directory at item `at` holds, if it is one that loads.
fn map_at(bytes: &[u8], items: &[Item], at: usize) -> Option<Info> {
    let item = &items[at];
    if item.kind != Kind::Directory || !item.packed {
        return None;
    }
    let first = scan::streams(bytes, &Item { count: 1, ..*item }).ok()?;
    if crate::world::has_entities(first.first().map_or(&[][..], Vec::as_slice)) == Some(false) {
        return None;
    }
    info(&image::load_system(bytes, items, at).ok()??)
}

fn load(path: &Path, size: u64, modified: u64, items: usize) -> Option<HashMap<u32, Info>> {
    let bytes = std::fs::read(path).ok()?;
    let rest = bytes.strip_prefix(&MAGIC[..])?;
    let words: Vec<u32> = rest.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
    let stamp = [size as u32, (size >> 32) as u32, modified as u32, (modified >> 32) as u32, items as u32];
    if words.get(..5)? != stamp {
        return None;
    }
    let mut out = HashMap::new();
    let mut at = 5;
    while at + 3 <= words.len() {
        let (item, name, count) = (words[at], words[at + 1], words[at + 2] as usize);
        let depends = words.get(at + 3..at + 3 + count)?.to_vec();
        out.insert(item, (name, depends));
        at += 3 + count;
    }
    Some(out)
}

fn save(path: &Path, size: u64, modified: u64, items: usize, maps: &HashMap<u32, Info>) -> std::io::Result<()> {
    let mut out = MAGIC.to_vec();
    let mut put = |w: u32| out.extend_from_slice(&w.to_le_bytes());
    for w in [size as u32, (size >> 32) as u32, modified as u32, (modified >> 32) as u32, items as u32] {
        put(w);
    }
    let mut sorted: Vec<_> = maps.iter().collect();
    sorted.sort_by_key(|(item, _)| **item);
    for (item, (name, depends)) in sorted {
        put(*item);
        put(*name);
        put(depends.len() as u32);
        depends.iter().for_each(|&d| put(d));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension(format!("maps-new-{}", std::process::id()));
    std::fs::write(&temporary, out)?;
    std::fs::rename(temporary, path)
}

/// No stand-in.
pub const NONE: u32 = u32::MAX;

/// Each placement's stand-in (its number among the world's placements;
/// [`NONE`] where none is stated or found), from the maps of each archive
/// (`maps[k]` the maps of the world's archive `k`).
pub fn stand_ins(world: &World, maps: &[HashMap<u32, Info>]) -> Vec<u32> {
    let placements = &world.index.placements;
    let mut by_name: HashMap<u32, Vec<(u8, u32)>> = HashMap::new();
    for (k, archive) in maps.iter().enumerate() {
        for (item, (name, _)) in archive {
            by_name.entry(*name).or_default().push((k as u8, *item));
        }
    }
    let mut at: HashMap<(u8, u32, u32), u32> = HashMap::new();
    for (n, p) in placements.iter().enumerate().filter(|(_, p)| p.inside == 0) {
        at.insert((p.archive, p.item, p.ordinal), n as u32);
    }
    placements
        .iter()
        .map(|p| {
            if p.parent < 0 || p.inside != 0 {
                return NONE;
            }
            let Some((_, depends)) = maps.get(usize::from(p.archive)).and_then(|m| m.get(&p.item)) else {
                return NONE;
            };
            let coarser = |q: &u32| {
                let level = placements[*q as usize].level;
                level != 5 && level > p.level
            };
            depends
                .iter()
                .filter_map(|d| by_name.get(d))
                .flatten()
                .filter_map(|(k, item)| at.get(&(*k, *item, p.parent as u32)))
                .find(|q| coarser(q))
                .copied()
                .unwrap_or(NONE)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Index, Placement};

    fn placed(item: u32, ordinal: u32, level: u8, parent: i32) -> Placement {
        Placement {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            model: 1,
            flags: 0,
            distance: 0.0,
            level,
            item,
            ordinal,
            children: 0,
            child_distance: 0.0,
            parent,
            archive: 0,
            inside: 0,
            marks: 0,
            tint: 0,
            set: 0,
            room: 0,
        }
    }

    #[test]
    fn a_stand_in_is_the_coarser_entity_of_that_number_in_a_map_depended_on() {
        // Map 10 depends on maps named 7 and 8 (items 20 and 30); entity 1
        // of map 30 is coarser, entity 1 of map 20 is not.
        let placements = vec![placed(10, 0, 0, 1), placed(20, 1, 0, -1), placed(30, 1, 1, -1), placed(10, 1, 0, 9), placed(10, 2, 0, -1)];
        let world = World::new(Index { placements, ..Index::default() });
        let maps = vec![HashMap::from([(10, (6, vec![7, 8, 99])), (20, (7, vec![])), (30, (8, vec![]))])];
        assert_eq!(stand_ins(&world, &maps), [2, NONE, NONE, NONE, NONE]);
    }

    #[test]
    fn maps_are_kept_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.maps");
        let maps = HashMap::from([(3, (5, vec![6, 7])), (9, (1, vec![]))]);
        save(&path, 10, 20, 30, &maps).unwrap();
        assert_eq!(load(&path, 10, 20, 30), Some(maps));
        assert_eq!(load(&path, 10, 20, 31), None);
    }
}

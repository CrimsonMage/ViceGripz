//! Levels of detail linked: each placement's coarser stand-in, and where
//! each instance list is drawn from.
//!
//! An entity states its stand-in by a number (`parentIndex`) in another
//! map: one of the maps its own map lists in the array at +88 of its
//! `CMapData` (member hash `75d16adf`, a list of names; `CMapData.parent`
//! is set on only 2,057 of 24,900 maps of the world archive). Which of
//! them is said by a signed byte of the entity (member hash `84799847`,
//! [`PARENT_MAP`]): the place in that list. In the map named there the
//! number counts its entities first, then its instance lists (struct
//! `rage__fwPropInstanceListDef`) after them, each in the order its
//! blocks hold them. An instance list states its own coarser list the
//! same way.
//!
//! Measured about the south beach (400 m, 17,546 entities that state a
//! stand-in): judged by name (a child `x` and a stand-in `x_lod`) the
//! byte's map is right 164 times of 164, where the first listed map with
//! a coarser entity of that number (the rule before) was right 108 times
//! of 165; 9,883 stand-ins are instance lists (the numbers past a map's
//! entities: by the lists counted from 0 instead, half of those lists'
//! models would not be the child's).
//!
//! The maps' names, lists and these links are read once per archive, the
//! sealed directories' through the native table reader (`sealed.rs`),
//! and kept in the cache.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::image::{self, Segment};
use crate::scan::{self, Item, Kind};
use crate::schema::kind;
use crate::world::{Archive, World};
use crate::{Error, schema};

const MAGIC: &[u8; 8] = b"VVMAPS02";

/// The member of `CMapData` that lists the maps it depends on.
const DEPENDS: u32 = 0x75d1_6adf;

/// The member of an entity and of an instance list that says in which of
/// its map's listed maps its `parentIndex` counts (a signed byte, its
/// place in the list).
pub const PARENT_MAP: u32 = 0x8479_9847;

/// Threads the pass runs on.
const THREADS: usize = 4;

/// A record's link to its stand-in: its `parentIndex` and the place of
/// the map it counts in among its map's listed maps (-1 for none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    pub parent: i16,
    pub map: i8,
}

/// A map's name, the maps it depends on, and its records' links.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapInfo {
    pub name: u32,
    pub depends: Vec<u32>,
    /// Per entity, in record order: the place of the map its
    /// `parentIndex` counts in (-1 for none).
    pub entity_maps: Vec<i8>,
    /// Per instance list, in record order: its link.
    pub lists: Vec<Link>,
}

/// The links of the records of the type `name` the directory holds, in
/// the order of its blocks.
fn links(system: &[u8], structs: &[schema::Struct], blocks: &[image::Block], name: u32) -> Vec<Link> {
    let Some(s) = structs.iter().find(|s| s.name == name) else {
        return Vec::new();
    };
    let parent_at = s.offset("parentIndex", kind::I16);
    let map_at = s.members.iter().find(|m| m.name == PARENT_MAP).map(|m| m.offset as usize);
    let size = s.size as usize;
    if size == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for block in blocks.iter().filter(|b| b.kind == name && b.segment == Segment::System) {
        let Some(bytes) = system.get(block.offset..block.offset + block.size as usize) else {
            continue;
        };
        for record in bytes.chunks_exact(size) {
            let parent = parent_at.and_then(|at| record.get(at..at + 2)).map_or(-1, |b| i16::from_le_bytes([b[0], b[1]]));
            let map = map_at.and_then(|at| record.get(at)).map_or(-1, |&b| b as i8);
            out.push(Link { parent, map });
        }
    }
    out
}

/// The name, the dependencies and the links the map directory `system`
/// states.
fn info(system: &[u8]) -> Option<MapInfo> {
    let map = schema::hash("CMapData");
    let (structs, blocks) = (schema::structs_in(system)?, image::blocks_in(system)?);
    let s = structs.iter().find(|s| s.name == map)?;
    let name_at = s.offset("name", schema::kind::NAME)?;
    let b = blocks.iter().find(|b| b.kind == map && b.segment == Segment::System)?;
    let word = |at: usize| system.get(at..at + 4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
    let name = word(b.offset + name_at)?;
    let depends = s.members.iter().find(|m| m.name == DEPENDS).and_then(|m| schema::array_at(system, b.offset + m.offset as usize));
    let depends = depends.map_or_else(Vec::new, |(_, start, count)| (0..count).filter_map(|k| word(start + 4 * k)).collect());
    let entity_maps = links(system, &structs, &blocks, schema::hash(crate::world::ENTITY)).iter().map(|l| l.map).collect();
    let lists = links(system, &structs, &blocks, schema::hash(crate::instanced::LIST_TYPE));
    Some(MapInfo { name, depends, entity_maps, lists })
}

/// Items looked at between two calls of `progress`.
const CHUNK: usize = 20_000;

/// The maps of `archive` by item: read from the cache, or by one pass
/// over its directories (and its sealed ones) kept there. `progress`
/// hears how many items are done and stops the pass by returning `false`
/// (then nothing is kept).
pub fn maps(cache: &Path, archive: &Archive, progress: &mut dyn FnMut(usize) -> bool) -> Result<Option<HashMap<u32, MapInfo>>, Error> {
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
fn pass(bytes: &[u8], items: &[Item], range: std::ops::Range<usize>) -> Vec<(u32, MapInfo)> {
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

/// The map the directory at item `at` holds, if it is one that loads: one
/// with entities, or one of instance lists only (a stand-in map of
/// batched props).
fn map_at(bytes: &[u8], items: &[Item], at: usize) -> Option<MapInfo> {
    let item = &items[at];
    if item.kind != Kind::Directory || !item.packed {
        return None;
    }
    let first = scan::streams(bytes, &Item { count: 1, ..*item }).ok()?;
    let first = first.first().map_or(&[][..], Vec::as_slice);
    let lists = schema::structs_in(first).is_some_and(|s| s.iter().any(|s| s.name == schema::hash(crate::instanced::LIST_TYPE)));
    if crate::world::has_entities(first) == Some(false) && !lists {
        return None;
    }
    info(&image::load_system(bytes, items, at).ok()??)
}

fn load(path: &Path, size: u64, modified: u64, items: usize) -> Option<HashMap<u32, MapInfo>> {
    let bytes = std::fs::read(path).ok()?;
    let rest = bytes.strip_prefix(&MAGIC[..])?;
    let words: Vec<u32> = rest.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
    let stamp = [size as u32, (size >> 32) as u32, modified as u32, (modified >> 32) as u32, items as u32];
    if words.get(..5)? != stamp {
        return None;
    }
    let mut out = HashMap::new();
    let mut reader = Words { words: &words, at: 5 };
    while reader.at < words.len() {
        let (item, info) = reader.map()?;
        out.insert(item, info);
    }
    Some(out)
}

/// The kept words of the maps, read in order.
struct Words<'a> {
    words: &'a [u32],
    at: usize,
}

impl Words<'_> {
    fn next(&mut self) -> Option<u32> {
        let word = *self.words.get(self.at)?;
        self.at += 1;
        Some(word)
    }

    fn take(&mut self, count: usize) -> Option<&[u32]> {
        let taken = self.words.get(self.at..self.at + count)?;
        self.at += count;
        Some(taken)
    }

    /// One map: its item, name and dependencies, its entities' map bytes
    /// four to a word, its lists' links one to a word.
    fn map(&mut self) -> Option<(u32, MapInfo)> {
        let (item, name, count) = (self.next()?, self.next()?, self.next()? as usize);
        let depends = self.take(count)?.to_vec();
        let entities = self.next()? as usize;
        let packed = self.take(entities.div_ceil(4))?;
        let entity_maps = (0..entities).map(|k| (packed[k / 4] >> (8 * (k % 4))) as u8 as i8).collect();
        let count = self.next()? as usize;
        let lists = self.take(count)?.iter().map(|&w| Link { parent: w as u16 as i16, map: (w >> 16) as u8 as i8 }).collect();
        Some((item, MapInfo { name, depends, entity_maps, lists }))
    }
}

fn save(path: &Path, size: u64, modified: u64, items: usize, maps: &HashMap<u32, MapInfo>) -> std::io::Result<()> {
    let mut out = MAGIC.to_vec();
    let mut put = |w: u32| out.extend_from_slice(&w.to_le_bytes());
    for w in [size as u32, (size >> 32) as u32, modified as u32, (modified >> 32) as u32, items as u32] {
        put(w);
    }
    let mut sorted: Vec<_> = maps.iter().collect();
    sorted.sort_by_key(|(item, _)| **item);
    for (item, info) in sorted {
        put(*item);
        put(info.name);
        put(info.depends.len() as u32);
        info.depends.iter().for_each(|&d| put(d));
        put(info.entity_maps.len() as u32);
        for four in info.entity_maps.chunks(4) {
            put(four.iter().enumerate().fold(0, |word, (k, &b)| word | u32::from(b as u8) << (8 * k)));
        }
        put(info.lists.len() as u32);
        info.lists.iter().for_each(|l| put(u32::from(l.parent as u16) | u32::from(l.map as u8) << 16));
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

/// A kept stand-in that is an instance list: this bit set, its store's
/// number above [`STORE_SHIFT`], its list's below.
const LIST_BIT: u32 = 1 << 31;
const STORE_SHIFT: u32 = 24;
const LIST_MASK: u32 = (1 << STORE_SHIFT) - 1;

/// What stands in for a placement when the eye is farther away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandIn {
    /// A coarser placement, by its number among the world's placements.
    Placement(u32),
    /// A coarser instance list: list `list` of the world's store `store`.
    List { store: usize, list: u32 },
}

impl StandIn {
    /// As kept in [`World::stand_ins`]: a placement's number, or an
    /// instance list's store and number marked by [`LIST_BIT`]; `None`
    /// for one past what the word holds.
    fn word(self) -> Option<u32> {
        match self {
            StandIn::Placement(n) => (n & LIST_BIT == 0).then_some(n),
            StandIn::List { store, list } => (store < 128 && list <= LIST_MASK).then_some(LIST_BIT | (store as u32) << STORE_SHIFT | list),
        }
    }

    fn of_word(word: u32) -> Option<StandIn> {
        match word {
            NONE => None,
            w if w & LIST_BIT != 0 => Some(StandIn::List { store: ((w & !LIST_BIT) >> STORE_SHIFT) as usize, list: w & LIST_MASK }),
            w => Some(StandIn::Placement(w)),
        }
    }
}

impl World {
    /// What stands in for the placement numbered `n`, if found.
    pub fn stand_in_of(&self, n: u32) -> Option<StandIn> {
        StandIn::of_word(*self.stand_ins.get(n as usize)?)
    }

    /// The coarser placement standing in for the placement numbered `n`,
    /// if found (not an instance list).
    pub fn stand_in(&self, n: u32) -> Option<u32> {
        match self.stand_in_of(n)? {
            StandIn::Placement(s) => Some(s),
            StandIn::List { .. } => None,
        }
    }
}

/// Where a link may lead: the maps by name, the placements and the
/// instance lists by map and number.
struct Targets<'a> {
    maps: &'a [HashMap<u32, MapInfo>],
    by_name: HashMap<u32, Vec<(u8, u32)>>,
    placements: HashMap<(u8, u32, u32), u32>,
    lists: HashMap<(u8, u32, u32), (usize, u32)>,
}

impl<'a> Targets<'a> {
    fn new(world: &World, maps: &'a [HashMap<u32, MapInfo>]) -> Targets<'a> {
        let mut by_name: HashMap<u32, Vec<(u8, u32)>> = HashMap::new();
        for (k, archive) in maps.iter().enumerate() {
            for (item, info) in archive {
                by_name.entry(info.name).or_default().push((k as u8, *item));
            }
        }
        let placements = world.index.placements.iter().enumerate().filter(|(_, p)| p.inside == 0).map(|(n, p)| ((p.archive, p.item, p.ordinal), n as u32)).collect();
        let mut lists = HashMap::new();
        for (s, store) in world.props.iter().enumerate() {
            for (n, list) in store.lists().iter().enumerate() {
                lists.insert((store.archive, list.item, list.record), (s, n as u32));
            }
        }
        Targets { maps, by_name, placements, lists }
    }

    /// The stand-in the record of the map at `item` of archive `archive`
    /// links to by `link`, the record being of the level `level`.
    fn resolve(&self, world: &World, archive: u8, item: u32, link: Link, level: u8) -> Option<StandIn> {
        let depends = &self.maps.get(usize::from(archive))?.get(&item)?.depends;
        let parent = u32::try_from(link.parent).ok()?;
        let coarser = |q: &u32| {
            let l = world.index.placements[*q as usize].level;
            l != 5 && l > level
        };
        let Ok(place) = usize::try_from(link.map) else {
            // No byte (a map whose entities lack the member): the first
            // listed map with a coarser entity of that number.
            return depends.iter().filter_map(|d| self.by_name.get(d)).flatten().filter_map(|(k, it)| self.placements.get(&(*k, *it, parent))).find(|q| coarser(q)).map(|&q| StandIn::Placement(q));
        };
        let targets = self.by_name.get(depends.get(place)?)?;
        targets.iter().find_map(|&(k, it)| {
            let entities = self.maps[usize::from(k)].get(&it)?.entity_maps.len() as u32;
            match parent.checked_sub(entities) {
                None => self.placements.get(&(k, it, parent)).filter(|q| coarser(q)).map(|&q| StandIn::Placement(q)),
                Some(list) => self.lists.get(&(k, it, list)).map(|&(store, list)| StandIn::List { store, list }),
            }
        })
    }
}

/// How near a coarse list's instance and a placement must be, each way,
/// for the instance to stand in for the placement ([`start_on_placements`]).
const COINCIDENT: f32 = 0.1;

/// Where the coarse lists (a level outside [`crate::world::FINEST`]) that
/// nothing links to are drawn from: as far as the placements under their
/// instances are drawn (the farthest, where several share a place), else
/// from the eye. Measured over the world: 94,053 coarse lists had no link;
/// 93,251 had every instance on a placement (within 0.1 m), 93% of them
/// an interior's (whose entities state no stand-in), and 92% of the lists
/// are named after that placement with a suffix (`_batchlod` 164,192 of
/// the instances, `_batch_slod`, `_batch_lod`, ...). Drawn from the eye,
/// a room's sofa, chairs and lamps had their batched stand-ins over them.
fn start_on_placements(world: &World, near: &mut [Vec<f32>]) {
    for (store, near) in world.props.iter().zip(near.iter_mut()) {
        for (n, list) in store.lists().iter().enumerate() {
            if near[n] > 0.0 || crate::world::FINEST.contains(&list.level) {
                continue;
            }
            near[n] = store.props(n as u32).map(|prop| drawn_under(world, list.archetype, &prop.matrix)).fold(0.0, f32::max);
        }
    }
}

/// How far the finest placements at the place of an instance of the model
/// `archetype` (its matrix `at`) are drawn, the farthest; 0 for none.
fn drawn_under(world: &World, archetype: u32, at: &[[f32; 4]; 3]) -> f32 {
    let placements = &world.index.placements;
    world
        .within([at[0][3], at[1][3]], COINCIDENT)
        .into_iter()
        .map(|i| &placements[i as usize])
        .filter(|p| p.model != archetype && crate::world::FINEST.contains(&p.level) && (p.position[2] - at[2][3]).abs() <= COINCIDENT)
        .map(|p| world.distance(p))
        .fold(0.0, f32::max)
}

/// Links the world's levels of detail by the maps of each archive
/// (`maps[k]` the maps of the world's archive `k`): each placement's
/// stand-in ([`World::stand_ins`]), and where each instance list is drawn
/// from (`List::near`: as far as the lists and placements it stands in
/// for are drawn; a coarse list nothing links to from where the
/// placements under it end, [`start_on_placements`]; else 0).
pub fn link(world: &mut World, maps: &[HashMap<u32, MapInfo>]) {
    let targets = Targets::new(world, maps);
    let stand_ins: Vec<u32> = world
        .index
        .placements
        .iter()
        .map(|p| {
            if p.parent < 0 || p.inside != 0 {
                return NONE;
            }
            let map = maps.get(usize::from(p.archive)).and_then(|m| m.get(&p.item)).and_then(|i| i.entity_maps.get(p.ordinal as usize)).copied().unwrap_or(-1);
            let link = Link { parent: p.parent as i16, map };
            targets.resolve(world, p.archive, p.item, link, p.level).and_then(StandIn::word).unwrap_or(NONE)
        })
        .collect();
    let mut near: Vec<Vec<f32>> = world.props.iter().map(|s| vec![0.0; s.lists().len()]).collect();
    let mut stretch = |target: Option<StandIn>, distance: f32| {
        if let Some(StandIn::List { store, list }) = target {
            let at = &mut near[store][list as usize];
            *at = at.max(distance);
        }
    };
    for store in &world.props {
        let infos = maps.get(usize::from(store.archive));
        for list in store.lists() {
            let link = infos.and_then(|m| m.get(&list.item)).and_then(|i| i.lists.get(list.record as usize));
            if let Some(&link) = link.filter(|l| l.parent >= 0) {
                stretch(targets.resolve(world, store.archive, list.item, link, list.level), list.distance);
            }
        }
    }
    for (p, &word) in world.index.placements.iter().zip(&stand_ins) {
        stretch(StandIn::of_word(word), world.distance(p));
    }
    start_on_placements(world, &mut near);
    for (store, near) in world.props.iter_mut().zip(near) {
        store.set_near(&near);
    }
    world.stand_ins = stand_ins;
}

#[cfg(test)]
mod tests;

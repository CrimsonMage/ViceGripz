//! The particle effect extensions of whole archives: a pass over an
//! archive's directories ([`super::extension::of_directory`] on each that
//! describes the record's type), kept in the cache folder
//! (`<archive>.particles`) after the first pass, as the lights are
//! (`lights.rs`); with those of its sealed directories where the owner's
//! reader is set up (`crate::sealed`). [`ParticleExtensions`] holds the
//! archives of a world together, ready for the placing
//! ([`super::placed`]).
//!
//! An archetype's definition is found in many directories, with the same
//! records in each (measured): the first is kept, as the world's index
//! keeps an archetype's first definition.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::Error;
use crate::scan::{self, Item, Kind};
use crate::world::{self, Placement};

use super::extension::{self, ParticleEffectExtension, ParticleEffectInstance};

/// What a pass over one archive found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// Archetypes' records, in each archetype's space, by its name's hash.
    pub archetypes: Vec<(u32, ParticleEffectExtension)>,
    /// Maps' entities' records, with each entity's placement.
    pub entities: Vec<(Placement, ParticleEffectExtension)>,
    /// Interiors' entities' records, in each entity's space, by the item
    /// of the interior's directory and the entity's number (as
    /// `world::Placement::item` and `ordinal` of an interior's entity).
    pub interior: Vec<(u32, u32, ParticleEffectExtension)>,
}

/// Whether the directory at item `at` may describe the record's type: a
/// look at its first page.
fn worth_loading(bytes: &[u8], items: &[Item], at: usize) -> bool {
    let item = &items[at];
    if item.kind != Kind::Directory || !item.packed {
        return false;
    }
    let first = scan::streams(bytes, &Item { count: 1, ..*item });
    let first = first.ok().and_then(|f| f.into_iter().next()).unwrap_or_default();
    extension::describes_particle_effects(&first) != Some(false)
}

/// The records of every directory of an archive.
pub fn scan(bytes: &[u8], items: &[Item]) -> Found {
    let systems = (0..items.len()).filter(|&n| worth_loading(bytes, items, n)).filter_map(|n| Some((n as u32, crate::image::load_system(bytes, items, n).ok()??)));
    of_systems(systems)
}

/// The records of the directories `systems` gives (each by its item and
/// its system segment); an archetype's from the first directory that
/// defines it with records.
fn of_systems(systems: impl Iterator<Item = (u32, Vec<u8>)>) -> Found {
    let mut out = Found::default();
    let mut defined: HashSet<u32> = HashSet::new();
    for (item, system) in systems {
        let found = extension::of_directory(&system);
        out.archetypes.extend(first_definitions(&mut defined, found.archetypes));
        out.entities.extend(found.entities);
        out.interior.extend(found.interior.into_iter().map(|(ordinal, r)| (item, ordinal, r)));
    }
    out
}

/// The records of one directory's archetypes not `defined` before; those
/// archetypes are then defined.
fn first_definitions(defined: &mut HashSet<u32>, records: Vec<(u32, ParticleEffectExtension)>) -> Vec<(u32, ParticleEffectExtension)> {
    let new: HashSet<u32> = records.iter().map(|(a, _)| *a).filter(|a| !defined.contains(a)).collect();
    defined.extend(&new);
    records.into_iter().filter(|(a, _)| new.contains(a)).collect()
}

const MAGIC: &[u8; 8] = b"VGPTFX02";
/// The magic, the archive's stamp and the three counts.
const HEADER: usize = 8 + 2 * 8 + 3 * 8;

/// Bytes being written: little-endian words.
fn put(out: &mut Vec<u8>, words: &[u32]) {
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
}

fn put_floats(out: &mut Vec<u8>, values: &[f32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// A record's bytes in the cache file: its fields in order, then its
/// instances.
fn write_extension(out: &mut Vec<u8>, e: &ParticleEffectExtension) {
    put(out, &[e.name]);
    put_floats(out, &e.offset_position);
    put_floats(out, &e.offset_rotation);
    put(out, &[e.fx_name, e.fx_type as u32, e.bone_tag as u32, e.scale.to_bits(), e.probability as u32, e.flags, e.color, e.guid]);
    put(out, &e.unknown);
    for count in e.other_arrays.iter().chain([&(e.instances.len() as u16)]) {
        out.extend_from_slice(&count.to_le_bytes());
    }
    put_floats(out, &e.container_offset);
    for i in &e.instances {
        put_floats(out, &i.offset_position);
        put_floats(out, &i.offset_rotation);
        put(out, &[i.unknown[0], i.unknown[1], i.scale.to_bits(), i.color]);
        out.extend_from_slice(&i.other_array.to_le_bytes());
    }
}

/// Bytes being read back, from the start.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let out = self.bytes.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        Some(out)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }

    fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }

    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.f32()?;
        }
        Some(out)
    }

    fn instance(&mut self) -> Option<ParticleEffectInstance> {
        Some(ParticleEffectInstance {
            offset_position: self.floats()?,
            offset_rotation: self.floats()?,
            unknown: [self.u32()?, self.u32()?],
            scale: self.f32()?,
            color: self.u32()?,
            other_array: self.u16()?,
        })
    }

    fn extension(&mut self) -> Option<ParticleEffectExtension> {
        let name = self.u32()?;
        let (offset_position, offset_rotation) = (self.floats()?, self.floats()?);
        let [fx_name, fx_type, bone_tag, scale, probability, flags, color, guid] = [(); 8].map(|()| self.u32());
        let unknown = [self.u32()?, self.u32()?, self.u32()?, self.u32()?];
        let other_arrays = [self.u16()?, self.u16()?, self.u16()?];
        let count = self.u16()?;
        let container_offset = self.floats()?;
        let instances = (0..count).map(|_| self.instance()).collect::<Option<Vec<_>>>()?;
        Some(ParticleEffectExtension {
            name,
            offset_position,
            offset_rotation,
            fx_name: fx_name?,
            fx_type: fx_type? as i32,
            bone_tag: bone_tag? as i32,
            scale: f32::from_bits(scale?),
            probability: probability? as i32,
            flags: flags?,
            color: color?,
            guid: guid?,
            unknown,
            other_arrays,
            container_offset,
            instances,
        })
    }
}

fn to_bytes(stamp: (u64, u64), found: &Found) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let counts = [found.archetypes.len(), found.entities.len(), found.interior.len()];
    for word in [stamp.0, stamp.1].into_iter().chain(counts.map(|c| c as u64)) {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for (archetype, e) in &found.archetypes {
        put(&mut out, &[*archetype]);
        write_extension(&mut out, e);
    }
    for (placement, e) in &found.entities {
        out.extend_from_slice(&world::placement_bytes(placement));
        write_extension(&mut out, e);
    }
    for (item, ordinal, e) in &found.interior {
        put(&mut out, &[*item, *ordinal]);
        write_extension(&mut out, e);
    }
    out
}

fn from_bytes(bytes: &[u8], stamp: (u64, u64)) -> Option<Found> {
    if bytes.get(..8)? != MAGIC {
        return None;
    }
    let mut cursor = Cursor { bytes, at: 8 };
    if (cursor.u64()?, cursor.u64()?) != stamp {
        return None;
    }
    let counts = [cursor.u64()?, cursor.u64()?, cursor.u64()?].map(|c| usize::try_from(c).unwrap_or(usize::MAX));
    debug_assert_eq!(cursor.at, HEADER);
    let mut out = Found::default();
    for _ in 0..counts[0] {
        out.archetypes.push((cursor.u32()?, cursor.extension()?));
    }
    for _ in 0..counts[1] {
        let placement = world::placement_of(&cursor.take::<{ world::RECORD }>()?)?;
        out.entities.push((placement, cursor.extension()?));
    }
    for _ in 0..counts[2] {
        out.interior.push((cursor.u32()?, cursor.u32()?, cursor.extension()?));
    }
    (cursor.at == bytes.len()).then_some(out)
}

/// The records of the archive at `archive` (its bytes and scanned
/// items): from the cache folder where a pass kept them for the file as
/// it is, else by a pass, then kept; with those of its sealed
/// directories where the owner's reader is set up, kept in a file of
/// their own.
pub fn kept(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item]) -> Result<Found, Error> {
    let mut found = kept_as(cache, archive, "particles", || Ok(scan(bytes, items)))?;
    if crate::sealed::workspace().is_some() {
        let sealed = kept_as(cache, archive, "sealed-particles", || Ok(of_systems(crate::sealed::systems(cache, archive, bytes, items, &mut |_| true)?.into_iter())))?;
        found.archetypes.extend(sealed.archetypes);
        found.entities.extend(sealed.entities);
        found.interior.extend(sealed.interior);
    }
    Ok(found)
}

/// The records kept for `archive` in its cache file of extension `kind`,
/// else those `pass` finds, then kept there.
fn kept_as(cache: &Path, archive: &Path, kind: &str, pass: impl FnOnce() -> Result<Found, Error>) -> Result<Found, Error> {
    let path = crate::cachekey::archive_file(cache, archive, kind);
    let stamp = crate::cachekey::stamp(archive)?;
    if let Some(found) = std::fs::read(&path).ok().and_then(|b| from_bytes(&b, stamp)) {
        return Ok(found);
    }
    let found = pass()?;
    crate::ensure_outside_repo(&path).map_err(|e| Error::Unsupported(e.to_string()))?;
    std::fs::create_dir_all(cache)?;
    std::fs::write(&path, to_bytes(stamp, &found))?;
    Ok(found)
}

/// The particle effect extensions of a world's archives together.
#[derive(Debug, Clone, Default)]
pub struct ParticleExtensions {
    /// Archetypes' records, in each archetype's space, by its name.
    pub archetypes: HashMap<u32, Vec<ParticleEffectExtension>>,
    /// Maps' entities' records, with each entity's placement (its
    /// `archive` set).
    pub entities: Vec<(Placement, ParticleEffectExtension)>,
    /// Interiors' entities' records, in each entity's space, by the
    /// archive, item and number its placements name.
    pub interior: HashMap<(u8, u32, u32), Vec<ParticleEffectExtension>>,
}

impl ParticleExtensions {
    /// Adds what a pass over the archive numbered `archive` (as
    /// `world::Placement::archive` numbers it) found; an archetype
    /// already known keeps its records.
    pub fn add(&mut self, archive: u8, found: Found) {
        let mut added: HashMap<u32, Vec<ParticleEffectExtension>> = HashMap::new();
        for (archetype, record) in found.archetypes {
            if !self.archetypes.contains_key(&archetype) {
                added.entry(archetype).or_default().push(record);
            }
        }
        self.archetypes.extend(added);
        self.entities.extend(found.entities.into_iter().map(|(p, r)| (Placement { archive, ..p }, r)));
        for (item, ordinal, record) in found.interior {
            self.interior.entry((archive, item, ordinal)).or_default().push(record);
        }
    }

    /// The records of every archive of an opened world, each read from
    /// the cache folder or by a pass ([`kept`]).
    pub fn of_world(cache: &Path, archives: &[world::Archive]) -> Result<ParticleExtensions, Error> {
        let mut out = ParticleExtensions::default();
        for (number, archive) in archives.iter().enumerate() {
            out.add(number as u8, kept(cache, &archive.path, archive.file.bytes(), &archive.items)?);
        }
        Ok(out)
    }

    /// How many records it holds: archetypes', entities', interiors'
    /// entities'.
    pub fn counts(&self) -> [usize; 3] {
        [self.archetypes.values().map(Vec::len).sum(), self.entities.len(), self.interior.values().map(Vec::len).sum()]
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn record(fx_name: u32, fx_type: i32, offset: [f32; 3]) -> ParticleEffectExtension {
        let instance = ParticleEffectInstance { offset_position: offset, offset_rotation: [0.0, 0.0, 0.0, 1.0], unknown: [0, 7], scale: 0.5, color: 0xff80_8080, other_array: 2 };
        ParticleEffectExtension {
            name: 0x1234,
            offset_position: offset,
            offset_rotation: [0.0, 0.0, 0.0, 1.0],
            fx_name,
            fx_type,
            bone_tag: 0,
            scale: 1.25,
            probability: 80,
            flags: 0x401,
            color: 0xff16_006c,
            guid: 0xabcd,
            unknown: [1, 2, 3, 4],
            other_arrays: [0, 1, 0],
            container_offset: [0.0; 3],
            instances: vec![instance, ParticleEffectInstance { scale: 2.0, ..instance }],
        }
    }

    #[test]
    fn kept_records_read_back_for_the_same_file_only() {
        let placement = world::placement_of(&world::placement_bytes(&Placement {
            position: [1.0, 2.0, 3.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            model: 9,
            flags: 0,
            distance: 50.0,
            level: 0,
            item: 4,
            ordinal: 2,
            children: 0,
            child_distance: 0.0,
            parent: -1,
            archive: 0,
            inside: 0,
            marks: 0,
            tint: 0,
            set: 0,
            room: 0,
        }))
        .unwrap();
        let found = Found {
            archetypes: vec![(0x55, record(0xaa, 0, [0.0, 0.0, 1.0])), (0x56, record(0xbb, 4, [1.0, 0.0, 0.0]))],
            entities: vec![(placement, record(0xcc, 0, [0.0; 3]))],
            interior: vec![(77, 3, ParticleEffectExtension { instances: Vec::new(), ..record(0xdd, 0, [0.5; 3]) })],
        };
        let bytes = to_bytes((10, 20), &found);
        assert_eq!(from_bytes(&bytes, (10, 20)), Some(found));
        assert_eq!(from_bytes(&bytes, (10, 21)), None);
        assert_eq!(from_bytes(&bytes[..bytes.len() - 1], (10, 20)), None);
    }

    #[test]
    fn an_archetype_keeps_its_first_definitions_records() {
        let mut found = Found::default();
        found.archetypes.push((1, record(0xaa, 0, [0.0; 3])));
        found.archetypes.push((1, record(0xbb, 0, [0.0; 3])));
        found.interior.push((5, 0, record(0xcc, 0, [0.0; 3])));
        let directory = |archetype: u32, fx_names: &[u32]| -> Vec<(u32, ParticleEffectExtension)> { fx_names.iter().map(|&f| (archetype, record(f, 0, [0.0; 3]))).collect() };
        let mut defined = HashSet::new();
        let mut kept_first = first_definitions(&mut defined, [directory(1, &[0xaa, 0xaa]), directory(2, &[0xbb])].concat());
        kept_first.extend(first_definitions(&mut defined, directory(1, &[0xcc])));
        assert_eq!(kept_first.iter().map(|(a, r)| (*a, r.fx_name)).collect::<Vec<_>>(), [(1, 0xaa), (1, 0xaa), (2, 0xbb)]);
        let mut all = ParticleExtensions::default();
        all.add(0, found.clone());
        all.add(1, Found { archetypes: vec![(1, record(0xee, 0, [0.0; 3]))], ..found });
        assert_eq!(all.archetypes[&1].len(), 2, "the second archive's definition is not taken");
        assert_eq!(all.interior[&(1, 5, 0)].len(), 1);
        assert_eq!(all.counts(), [2, 0, 2]);
    }
}

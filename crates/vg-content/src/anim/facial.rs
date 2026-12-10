//! The title's facial layering: which clips a face plays together and
//! when, from the animation archive's plain `PSIN` payload that describes
//! them (`facialLayerSets`).
//!
//! A **layer set** (keyed by a hash) has four layers, each a clip set and
//! a clip (`ClipSetId`, `ClipId`), how long it plays (`Duration`), how
//! long to wait between plays (`MinIntervalTime` to `MaxIntervalTime`, in
//! seconds), the rate it plays at (`randomRateRange`: `fMin`, `fMax`) and
//! its weight (`randomWeightRange`, the same pair). The first layer of a mood's set is
//! the mood's base clip (`lu_normal_base_01`, played on); the last plays
//! the blinks: a clip of the blink clip set at random, waiting between
//! blinks as the layer says (1 to 6 seconds for the story players'
//! normal moods).
//!
//! A **clip set** used by a layer that names no clip is one of the root's
//! two maps: the one that is not `facialBlinkData`, from the set's hash to
//! a map whose keys are the clips' names' hashes (the blink set's are
//! `gm_full_01` and `gm_half_01`).
//!
//! How the payload stores these (the parts the reader needs, read off the
//! data): a reference is a word whose low 20 bits are a block's number in
//! the payload's table (from 1) and whose high bits are an offset in it;
//! an array (member type 0x71) holds its reference at +8 and its count
//! (16 bits) at +16; a map (type 0x75) holds the number of its groups,
//! its count and its reference. A map's groups are those of a hash table
//! of sixteen slots each: sixteen control bytes (0x80 and up: empty),
//! then the sixteen slots, a key (a hash) first.

use std::collections::HashMap;

use crate::pso::{Pso, Struct};
use crate::schema::hash;

/// Member types of the payload's schema this reader takes.
const F32: u8 = 0x21;
const HASH: u8 = 0x4a;
const ARRAY: u8 = 0x71;
const MAP: u8 = 0x75;

/// One layer of a layer set.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Layer {
    /// The hash of its clip set's name (0: none).
    pub clip_set: u32,
    /// The hash of its clip's name (0: one of the clip set's at random).
    pub clip: u32,
    /// Seconds to wait between plays, from and to.
    pub interval: [f32; 2],
    /// The rate it plays at, from and to.
    pub rate: [f32; 2],
    /// The weight it plays at, from and to (`randomWeightRange`; 1 where
    /// the schema has none).
    pub weight: [f32; 2],
}

/// The facial layering read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Facial {
    /// The layer sets: each its key and layers.
    pub sets: Vec<(u32, Vec<Layer>)>,
    /// The clip sets of the root's map, by their hashes: their clips'.
    pub clip_sets: HashMap<u32, Vec<u32>>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    u32_at(b, at).map(f32::from_bits)
}

/// A range (`fMin`, `fMax`) at `at`.
fn pair_at(b: &[u8], at: usize) -> Option<[f32; 2]> {
    Some([f32_at(b, at)?, f32_at(b, at + 4)?])
}

/// The bytes a reference leads to: its block from its offset on.
fn target<'a>(pso: &Pso<'a>, reference: u32) -> Option<&'a [u8]> {
    let block = (reference & 0xf_ffff) as usize;
    let (_, bytes) = pso.blocks.get(block.checked_sub(1)?)?;
    bytes.get((reference >> 20) as usize..)
}

/// The slots of a map at `at` in `record`: each slot's bytes (key first).
fn map_slots<'a>(pso: &Pso<'a>, record: &[u8], at: usize) -> Option<Vec<&'a [u8]>> {
    let (groups, count) = (u32_at(record, at)? as usize, u32_at(record, at + 4)? as usize);
    if groups == 0 || count == 0 {
        return Some(Vec::new());
    }
    let reference = u32_at(record, at + 8)?;
    let block = pso.blocks.get(((reference & 0xf_ffff) as usize).checked_sub(1)?)?.1;
    let group = block.len().checked_div(groups)?;
    let slot = group.checked_sub(16)? / 16;
    let data = target(pso, reference)?;
    let mut out = Vec::new();
    for g in 0..groups {
        let start = g * group;
        let control = data.get(start..start + 16)?;
        for (s, &c) in control.iter().enumerate() {
            if c < 0x80 {
                out.push(data.get(start + 16 + s * slot..start + 16 + (s + 1) * slot)?);
            }
        }
    }
    (out.len() == count).then_some(out)
}

/// The struct type that has a member named `name` of type `kind`.
fn holding<'p>(pso: &'p Pso, name: &str, kind: u8) -> Option<&'p Struct> {
    pso.structs.iter().find(|s| s.offset(name, kind).is_some())
}

impl Facial {
    /// The facial layering of a `PSIN` payload; `None` if it holds none.
    pub fn read(bytes: &[u8]) -> Option<Facial> {
        let pso = Pso::read(bytes)?;
        let root = holding(&pso, "facialLayerSets", ARRAY)?;
        let record = pso.blocks.iter().find(|(kind, _)| *kind == root.name)?.1;
        let sets = read_sets(&pso, root, record)?;
        let clip_sets = read_clip_sets(&pso, root, record).unwrap_or_default();
        Some(Facial { sets, clip_sets })
    }

    /// The layers of the first set whose first layer plays the clip whose
    /// name hashes (in lower case) to `clip`.
    pub fn playing(&self, clip: u32) -> Option<&[Layer]> {
        self.sets.iter().find(|(_, layers)| layers.first().is_some_and(|l| l.clip == clip)).map(|(_, l)| l.as_slice())
    }
}

/// The layer sets: the root's array of (key, set) pairs, each set its
/// `Layers` inline.
fn read_sets(pso: &Pso, root: &Struct, record: &[u8]) -> Option<Vec<(u32, Vec<Layer>)>> {
    let at = root.offset("facialLayerSets", ARRAY)?;
    let reference = u32_at(record, at + 8)?;
    let count = usize::from(u16_at(record, at + 16)?);
    let block = pso.blocks.get(((reference & 0xf_ffff) as usize).checked_sub(1)?)?.1;
    let data = target(pso, reference)?;
    let set = holding(pso, "Layers", 0x50)?;
    let layer = holding(pso, "MinIntervalTime", F32)?;
    let pair = block.len().checked_div(count)?;
    let value = pair.checked_sub(set.size as usize)?;
    let per = (set.size / layer.size.max(1)) as usize;
    let field = |name: &str, kind: u8| layer.offset(name, kind);
    let (clip_set, clip) = (field("ClipSetId", HASH)?, field("ClipId", HASH)?);
    let (low, high) = (field("MinIntervalTime", F32)?, field("MaxIntervalTime", F32)?);
    let range = |name: &str| layer.members.iter().find(|m| m.name == hash(name)).map(|m| m.offset as usize);
    let rate = range("randomRateRange")?;
    let weight = range("randomWeightRange");
    (0..count)
        .map(|i| {
            let p = data.get(i * pair..(i + 1) * pair)?;
            let layers = (0..per)
                .map(|k| {
                    let l = p.get(value + k * layer.size as usize..)?;
                    let weight = match weight {
                        Some(at) => pair_at(l, at)?,
                        None => [1.0, 1.0],
                    };
                    Some(Layer { clip_set: u32_at(l, clip_set)?, clip: u32_at(l, clip)?, interval: [f32_at(l, low)?, f32_at(l, high)?], rate: pair_at(l, rate)?, weight })
                })
                .collect::<Option<Vec<_>>>()?;
            Some((u32_at(p, 0)?, layers))
        })
        .collect()
}

/// The clip sets: the root's map that is not `facialBlinkData`, each
/// entry a set's hash and (at the end of its slot) a value whose first
/// member is a map keyed by the clips' hashes.
fn read_clip_sets(pso: &Pso, root: &Struct, record: &[u8]) -> Option<HashMap<u32, Vec<u32>>> {
    let blink = hash("facialBlinkData");
    let member = root.members.iter().find(|m| m.kind == MAP && m.name != blink)?;
    let mut out = HashMap::new();
    for slot in map_slots(pso, record, member.offset as usize)? {
        let set = u32_at(slot, 0)?;
        // The value: a struct of one map, at the slot's end.
        let value = slot.len().checked_sub(16)?;
        let clips = map_slots(pso, slot, value)?.iter().filter_map(|s| u32_at(s, 0)).collect();
        out.insert(set, clips);
    }
    Some(out)
}

/// The facial layering among an archive's payloads: the first plain
/// `PSIN` payload that holds it.
pub fn find(bytes: &[u8], items: &[crate::scan::Item]) -> Option<Facial> {
    items.iter().filter(|item| &item.head[..4] == b"PSIN").find_map(|item| Facial::read(&crate::scan::read(bytes, item, usize::MAX).ok()?))
}

/// The facial layering among the metadata members (`#mt`) of the archive
/// at `archive`, read through the owner's reader of the archives' native
/// tables (`crate::sealed`, with its workspace): in the dump surveyed the
/// payload that holds it is ciphered, so the scan does not find it.
pub fn find_sealed(workspace: &std::path::Path, archive: &std::path::Path) -> Option<Facial> {
    let (_, opened) = crate::sealed::open(workspace, archive)?;
    let slots: Vec<usize> = opened.entries().iter().filter(|e| !e.is_archive() && e.type_extension() == "#mt").map(|e| e.slot).collect();
    slots.into_iter().find_map(|slot| {
        let mut bytes = Vec::new();
        opened.copy_to(slot, &mut bytes).ok()?;
        Facial::read(&bytes)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::hash_lower;

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// A payload of two layer sets of two layers each, and a clip set of
    /// two clips.
    fn payload() -> Vec<u8> {
        let layer = |clip_set: u32, clip: u32, interval: [f32; 2], rate: [f32; 2]| {
            let mut l = words(&[clip_set, clip]);
            for v in [interval[0], interval[1], rate[0], rate[1], 0.25, 0.75] {
                l.extend(v.to_le_bytes());
            }
            l
        };
        // Pairs: a key, 4 bytes, then the set's two layers (32 bytes each).
        let mut sets = Vec::new();
        for (key, base, blink) in [(1u32, hash_lower("mood_a"), [1.0, 6.0]), (2, hash_lower("mood_b"), [0.1, 4.0])] {
            sets.extend(words(&[key, 0]));
            sets.extend(layer(0, base, [0.0, 0.0], [1.0, 1.0]));
            sets.extend(layer(77, 0, blink, [0.8, 1.2]));
        }
        // The clip set map: one group of sixteen slots of 24 bytes (a key,
        // 4 bytes, a value of one map); the inner map: one group of
        // sixteen 8-byte slots.
        let mut inner = vec![0x80u8; 16];
        inner[0] = 0x11;
        inner[3] = 0x22;
        let mut inner_slots = vec![0u8; 16 * 8];
        inner_slots[..4].copy_from_slice(&hash_lower("blink_full").to_le_bytes());
        inner_slots[24..28].copy_from_slice(&hash_lower("blink_half").to_le_bytes());
        inner.extend(inner_slots);
        let mut outer = vec![0x80u8; 16];
        outer[5] = 0x01;
        let mut outer_slots = vec![0u8; 16 * 24];
        outer_slots[5 * 24..5 * 24 + 4].copy_from_slice(&77u32.to_le_bytes());
        // Inner map: one group, two entries, block 4 (the table's fourth).
        outer_slots[5 * 24 + 8..5 * 24 + 20].copy_from_slice(&words(&[1, 2, 4]));
        outer.extend(outer_slots);
        // The root: the blink data map (empty), the clip set map (block 3),
        // the layer sets (block 2, two).
        let mut root = words(&[0, 0, 0, 0, 1, 1, 3, 0, 0, 0, 2, 0]);
        root.extend(2u16.to_le_bytes());
        root.extend(2u16.to_le_bytes());
        root.extend([0; 4]);
        crate::pso::synthetic(
            &[
                ("Root", 52, &[("facialBlinkData", 0, MAP), ("clipSets", 16, MAP), ("facialLayerSets", 32, ARRAY)]),
                ("Set", 64, &[("Layers", 0, 0x50)]),
                ("Layer", 32, &[("ClipSetId", 0, HASH), ("ClipId", 4, HASH), ("MinIntervalTime", 8, F32), ("MaxIntervalTime", 12, F32), ("randomRateRange", 16, 0x05), ("randomWeightRange", 24, 0x05)]),
            ],
            &[("Root", root), ("Pairs", sets), ("Outer", outer), ("Inner", inner)],
        )
    }

    #[test]
    fn a_moods_set_says_its_blinks_interval_and_clips() {
        let facial = Facial::read(&payload()).unwrap();
        assert_eq!(facial.sets.len(), 2);
        let layers = facial.playing(hash_lower("mood_a")).unwrap();
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[1], Layer { clip_set: 77, clip: 0, interval: [1.0, 6.0], rate: [0.8, 1.2], weight: [0.25, 0.75] });
        assert_eq!(facial.playing(hash_lower("mood_b")).unwrap()[1].interval, [0.1, 4.0]);
        assert!(facial.playing(hash_lower("other")).is_none());
        let mut clips = facial.clip_sets[&77].clone();
        clips.sort_unstable();
        let mut expected = vec![hash_lower("blink_full"), hash_lower("blink_half")];
        expected.sort_unstable();
        assert_eq!(clips, expected);
        assert!(Facial::read(b"not one").is_none());
    }
}

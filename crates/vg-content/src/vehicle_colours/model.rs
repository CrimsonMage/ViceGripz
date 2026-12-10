//! A model's colour data: the per-part defaults the title's slot table
//! starts from (the evaluator's feed 79 §14, READ from the files and
//! MEASURED against all 70 live objects), and the global tables' order
//! that a stored table index is a place in.
//!
//! The record (struct f14244fd, 192 bytes) is keyed by a 64-bit name,
//! which the model's vehicle spec names (+0x18). It holds default sets
//! (per part a palette and a specular colour's names, and the name of a
//! material set), material sets (per part a material's name), a 6-byte
//! entry per part (byte 3 "use the alternative material", byte 4 the
//! dirt mask where the record's own dirt-mask list is empty), the
//! dirt-mask list (slot table +0xd00) and the part count. The file's
//! precomputed index arrays are left alone: they are stale on 8 of 70
//! records, so the names are what is read.

use super::{record, word_at, Fields};
use crate::schema;

/// The model colour data's members (feed 79 §14.1; READ).
pub mod member {
    pub const DEFAULT_SETS: u32 = 0x7847_6477;
    pub const MATERIAL_SETS: u32 = 0x9ac2_b332;
    pub const PART_ENTRIES: u32 = 0x3fc9_85b1;
    pub const DIRT_MASK: u32 = 0x7ab6_82e7;
    pub const PART_COUNT: u32 = 0x8fc9_c6d2;
}

/// Bytes of a default set (8b464cf4) and where its fields lie: its list
/// of per-part names (12-byte entries: palette, specular, a name), its
/// material set's name.
const DEFAULT_SET_BYTES: usize = 64;
const DEFAULT_SET_PARTS: usize = 0x00;
const DEFAULT_SET_MATERIAL_SET: usize = 0x34;
const DEFAULT_PART_BYTES: usize = 12;
/// Bytes of a material set (578f6a03): its list of per-part entries
/// (36 bytes, the material's name first) and its name.
const MATERIAL_SET_BYTES: usize = 40;
const MATERIAL_SET_PARTS: usize = 0x00;
const MATERIAL_SET_NAME: usize = 0x20;
const MATERIAL_PART_BYTES: usize = 36;
/// Bytes of a per-part entry (b5feb11f), and its dirt-mask byte.
const PART_ENTRY_BYTES: usize = 6;
const PART_ENTRY_DIRT_MASK: usize = 4;
/// The per-part entry's "use the alternative material" byte.
const PART_ENTRY_ALTERNATIVE: usize = 3;

/// A default set: per part a palette and a specular colour's names, and
/// the material set it takes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DefaultSet {
    pub palettes: Vec<u32>,
    pub speculars: Vec<u32>,
    pub material_set: u32,
}

/// A model's colour data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelColours {
    pub default_sets: Vec<DefaultSet>,
    /// Material sets: their names and per part a material's name.
    pub material_sets: Vec<(u32, Vec<u32>)>,
    /// The per-part dirt mask (slot table +0xd00).
    pub dirt_mask: Vec<bool>,
    /// Per part whether its wear follows its material's alternative
    /// (byte 3; the alternative's file source is not known).
    pub alternative_material: Vec<bool>,
    /// Parts the table covers (+0x6e; 256 on every live model).
    pub part_count: usize,
}

impl ModelColours {
    /// The model colour data of record `f`.
    pub(super) fn read(f: &Fields) -> ModelColours {
        let default_sets = map_entries(f, member::DEFAULT_SETS, DEFAULT_SET_BYTES)
            .into_iter()
            .map(|at| {
                let parts = list_entries(f.system, at + DEFAULT_SET_PARTS, DEFAULT_PART_BYTES);
                DefaultSet {
                    palettes: parts.iter().map(|&p| word(f.system, p)).collect(),
                    speculars: parts.iter().map(|&p| word(f.system, p + 4)).collect(),
                    material_set: word(f.system, at + DEFAULT_SET_MATERIAL_SET),
                }
            })
            .collect();
        let material_sets = map_entries(f, member::MATERIAL_SETS, MATERIAL_SET_BYTES)
            .into_iter()
            .map(|at| (word(f.system, at + MATERIAL_SET_NAME), list_entries(f.system, at + MATERIAL_SET_PARTS, MATERIAL_PART_BYTES).iter().map(|&p| word(f.system, p)).collect()))
            .collect();
        // The record's own dirt-mask list, or where it is empty byte 4 of
        // each per-part entry (feed 79 §13.8, READ by comparison).
        let entries = f.elements(member::PART_ENTRIES, PART_ENTRY_BYTES);
        let listed: Vec<bool> = f.elements(member::DIRT_MASK, 1).iter().map(|e| e[0] != 0).collect();
        let dirt_mask = if listed.is_empty() { entries.iter().map(|e| e[PART_ENTRY_DIRT_MASK] != 0).collect() } else { listed };
        let alternative_material = entries.iter().map(|e| e[PART_ENTRY_ALTERNATIVE] != 0).collect();
        ModelColours { default_sets, material_sets, dirt_mask, alternative_material, part_count: usize::from(f.short(member::PART_COUNT)) }
    }

    /// The default set the title takes (entry `min(request+0x51, count -
    /// 1)`; the request byte is 0 on 346 of 347 live vehicles, MEASURED)
    /// and its material set (the one whose name it names, else the
    /// first).
    pub fn defaults(&self) -> Option<(&DefaultSet, &[u32])> {
        let set = self.default_sets.first()?;
        let materials = self.material_sets.iter().find(|m| m.0 == set.material_set).or(self.material_sets.first()).map_or(&[][..], |m| m.1.as_slice());
        Some((set, materials))
    }
}

/// Where the entries of the map member `name` start: a map holds a
/// reference at +0 and a 16-bit count at +8 (feed 79 §14.1).
fn map_entries(f: &Fields, name: u32, size: usize) -> Vec<usize> {
    let Some(at) = f.offset(name) else {
        return Vec::new();
    };
    let reference = f.system.get(at..at + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap_or_default()));
    let count = f.system.get(at + 8..at + 10).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let Some((_, start)) = schema::reference(f.system, reference) else {
        return Vec::new();
    };
    (0..count).map(|k| start + k * size).filter(|&e| e + size <= f.system.len()).collect()
}

/// Where the `size`-byte entries of the list at byte `at` start.
fn list_entries(system: &[u8], at: usize, size: usize) -> Vec<usize> {
    let Some((_, start, count)) = schema::list_at(system, at) else {
        return Vec::new();
    };
    (0..count).map(|k| start + k * size).filter(|&e| e + size <= system.len()).collect()
}

fn word(system: &[u8], at: usize) -> u32 {
    word_at(system, at)
}

/// The global tables' names in their order: the palette (table 1576),
/// specular colour (520) and paint type (1801) records, each in the one
/// image that holds the whole table (the image with the most records of
/// its struct: MEASURED 1,523, 1,607 and 113, the stores' sizes).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableOrder {
    pub palettes: Vec<u32>,
    pub speculars: Vec<u32>,
    pub paint_types: Vec<u32>,
}

impl TableOrder {
    /// Takes a block of `records` of struct `kind` as its table's order
    /// where it is longer than the one held.
    pub(super) fn offer(&mut self, kind: u32, records: &[Fields]) {
        let table = match kind {
            record::PALETTE => &mut self.palettes,
            record::SPECULAR_COLOUR => &mut self.speculars,
            record::PAINT_TYPE => &mut self.paint_types,
            _ => return,
        };
        if records.len() > table.len() {
            *table = records.iter().map(Fields::name).collect();
        }
    }
}

/// The name at stored index `index` of `order`, as the title resolves a
/// stored index (none past the table); `name` where no order is held.
pub fn by_index(order: &[u32], index: u16, name: u32) -> u32 {
    if order.is_empty() {
        return name;
    }
    order.get(usize::from(index)).copied().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_index_is_a_place_in_the_table() {
        let order = [0xa, 0xb, 0xc];
        assert_eq!(by_index(&order, 1, 0xff), 0xb);
        assert_eq!(by_index(&order, 0xffff, 0xff), 0, "past the table: none");
        assert_eq!(by_index(&[], 1, 0xff), 0xff, "no table held: the name");
    }

    #[test]
    fn the_defaults_take_the_named_material_set() {
        let colours = ModelColours {
            default_sets: vec![DefaultSet { palettes: vec![1], speculars: vec![2], material_set: 0x77 }],
            material_sets: vec![(0x66, vec![10]), (0x77, vec![20])],
            dirt_mask: Vec::new(),
            alternative_material: Vec::new(),
            part_count: 256,
        };
        let (set, materials) = colours.defaults().unwrap();
        assert_eq!(set.palettes, [1]);
        assert_eq!(materials, [20]);
    }
}

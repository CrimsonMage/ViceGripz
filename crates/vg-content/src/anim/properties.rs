//! A clip's properties: named records of typed attributes a clip carries
//! besides its animations (a spoken line's `VisemeContinuePostAudio`,
//! `FacialFilter`, `FaceMood`; `crate::speech`).
//!
//! Read off the spoken lines' clips (the offsets are the stored layout):
//!
//! ```text
//! clip +0x48  pointer to the property list:
//!   +0x10 pointer back to the clip
//!   +0x18 u32 count, u32 capacity, +0x20 u64 offset of the entries from
//!         +0x20 (0x48 bytes each)
//! entry +0x10 and +0x20 two attribute arrays, each u32 count, u32
//!         capacity, then a u64 offset of its first attribute from that
//!         word (1 when empty)
//!       +0x30 pointer to the list, +0x38 u32 0xffff0001, +0x3c a hash (not
//!         decoded), +0x40 u32 the hash of the property's name
//! attribute +0 u32 the hash of its name, +4 u16 its type (1 a float, 2 an
//!         integer, 3 a flag, 12 a hash; 4 and 14 not decoded), u16 0xffff,
//!         +8 its value (a word for those four types)
//! ```
//!
//! Every attribute array of the clips surveyed holds one attribute, so only
//! an array's first is read (the stride of the others is not known).

use super::{target, u32_at, u64_at};

/// Where a clip keeps its property list.
const CLIP_PROPERTIES_AT: usize = 0x48;
/// Where the list keeps its count and the offset of its entries.
const LIST_COUNT_AT: usize = 0x18;
const LIST_ENTRIES_AT: usize = 0x20;
/// Bytes of an entry, and where it keeps its attribute arrays and name.
const ENTRY: usize = 0x48;
const ENTRY_ARRAYS_AT: [usize; 2] = [0x10, 0x20];
const ENTRY_NAME_AT: usize = 0x40;
/// Where an attribute keeps its type and its value.
const ATTRIBUTE_TYPE_AT: usize = 4;
const ATTRIBUTE_VALUE_AT: usize = 8;
/// Entries a list is believed to hold at most.
const MAX_ENTRIES: usize = 256;

/// The attribute types whose values are read as a word.
pub const FLOAT: u16 = 1;
pub const INTEGER: u16 = 2;
pub const FLAG: u16 = 3;
pub const HASH: u16 = 12;

/// An attribute of a property, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribute {
    /// The hash of its name.
    pub name: u32,
    /// Its type ([`FLOAT`], [`INTEGER`], [`FLAG`], [`HASH`], or another).
    pub kind: u16,
    /// Its value's word (the bits of a float).
    pub value: u32,
}

/// A property of a clip: the hash of its name and its attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub name: u32,
    pub attributes: Vec<Attribute>,
}

impl Property {
    /// The attribute whose name hashes to `name`.
    pub fn attribute(&self, name: u32) -> Option<Attribute> {
        self.attributes.iter().copied().find(|a| a.name == name)
    }
}

/// The properties of the clip at `clip` in `system`; none if it has no
/// list that reads.
pub fn read(system: &[u8], clip: usize) -> Vec<Property> {
    let Some(list) = target(system, clip + CLIP_PROPERTIES_AT) else {
        return Vec::new();
    };
    let (Some(count), Some(offset)) = (u32_at(system, list + LIST_COUNT_AT), u64_at(system, list + LIST_ENTRIES_AT)) else {
        return Vec::new();
    };
    let Some(entries) = usize::try_from(offset).ok().and_then(|o| (list + LIST_ENTRIES_AT).checked_add(o)) else {
        return Vec::new();
    };
    (0..(count as usize).min(MAX_ENTRIES)).filter_map(|k| entry(system, entries + ENTRY * k)).collect()
}

/// The property entry at `at`.
fn entry(system: &[u8], at: usize) -> Option<Property> {
    let name = u32_at(system, at + ENTRY_NAME_AT)?;
    let attributes = ENTRY_ARRAYS_AT.iter().filter_map(|&array| first_attribute(system, at + array)).collect();
    Some(Property { name, attributes })
}

/// The first attribute of the array at `at`, if it holds one.
fn first_attribute(system: &[u8], at: usize) -> Option<Attribute> {
    if u32_at(system, at)? == 0 {
        return None;
    }
    let offset = usize::try_from(u64_at(system, at + 8)?).ok()?;
    let attribute = (at + 8).checked_add(offset)?;
    Some(Attribute {
        name: u32_at(system, attribute)?,
        kind: u16::from_le_bytes(system.get(attribute + ATTRIBUTE_TYPE_AT..attribute + ATTRIBUTE_TYPE_AT + 2)?.try_into().ok()?),
        value: u32_at(system, attribute + ATTRIBUTE_VALUE_AT)?,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::synthetic::Builder;

    /// Writes a property list for the clip at `clip`: each property (its
    /// name, and an attribute: name, type, value) in the first or second
    /// array as `second` says.
    pub(crate) fn put_properties(b: &mut Builder, clip: usize, properties: &[(u32, Attribute, bool)]) {
        let list = b.reserve(0x30);
        b.point(clip + CLIP_PROPERTIES_AT, list);
        b.point(list + 0x10, clip);
        b.put(list + LIST_COUNT_AT, &(properties.len() as u32).to_le_bytes());
        let entries = b.reserve(ENTRY * properties.len());
        b.put(list + LIST_ENTRIES_AT, &((entries - list - LIST_ENTRIES_AT) as u64).to_le_bytes());
        for (k, (name, attribute, second)) in properties.iter().enumerate() {
            let e = entries + ENTRY * k;
            let stored = b.reserve(12);
            b.put(stored, &attribute.name.to_le_bytes());
            b.put(stored + 4, &attribute.kind.to_le_bytes());
            b.put(stored + 6, &0xffffu16.to_le_bytes());
            b.put(stored + 8, &attribute.value.to_le_bytes());
            let (used, empty) = if *second { (ENTRY_ARRAYS_AT[1], ENTRY_ARRAYS_AT[0]) } else { (ENTRY_ARRAYS_AT[0], ENTRY_ARRAYS_AT[1]) };
            b.put(e + used, &[1, 0, 0, 0, 1, 0, 0, 0]);
            b.put(e + used + 8, &((stored - e - used - 8) as u64).to_le_bytes());
            b.put(e + empty + 8, &1u64.to_le_bytes());
            b.point(e + 0x30, list);
            b.put(e + ENTRY_NAME_AT, &name.to_le_bytes());
        }
    }

    #[test]
    fn a_clips_properties_read_with_their_attributes() {
        let mut b = Builder::default();
        let clip = b.reserve(0x80);
        let flag = Attribute { name: 7, kind: FLAG, value: 1 };
        let rate = Attribute { name: 9, kind: FLOAT, value: 0.5f32.to_bits() };
        put_properties(&mut b, clip, &[(3, flag, false), (9, rate, true)]);
        let system = b.finish().system;
        let read = read(&system, clip);
        assert_eq!(read, vec![Property { name: 3, attributes: vec![flag] }, Property { name: 9, attributes: vec![rate] }]);
        assert_eq!(read[0].attribute(7), Some(flag));
        assert_eq!(read[0].attribute(8), None);
        // A clip without a list has none.
        assert!(super::read(&[0u8; 0x80], 0).is_empty());
    }
}

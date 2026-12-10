//! Records read the same way from a plain payload (`vg_game::pso`) and
//! from a page directory's system segment (`schema.rs`): both keep
//! instances of one struct type back to back in blocks of that type, and
//! both point with the same **references** (the low 20 bits a block's
//! number counted from 1, the bits above the offset in it). The
//! appearance's records are read by their type's hash and fixed offsets
//! (the title's layout, kept as named constants beside each reader); the
//! struct's size the file states is checked first, so a layout that
//! changed is passed by rather than misread.
//!
//! The shapes shared by every record here (READ from the schemas):
//!
//! - an **array** (the payload's type `0x5c`, a directory's list): u32
//!   count at +0, u32 capacity at +4, reference at +8;
//! - a **small map** (type `0x71`): reference at +8, u16 count at +16,
//!   u16 capacity at +18, its pairs back to back;
//! - a **property map**: a small map of 24-byte pairs, +0 the u32 hash
//!   of a property's name, +8 an array of u32 values (a weight map's
//!   values are i32).

use vg_game::pso::Pso;

use crate::image::{Block, Segment};

/// Bytes holding blocks of records and the way references point into them.
pub trait Records {
    /// The bytes the records and references lie in.
    fn bytes(&self) -> &[u8];
    /// Where `reference` points in [`Records::bytes`].
    fn resolve(&self, reference: u64) -> Option<usize>;
    /// The size the file states for the struct type `type_hash`.
    fn size_of(&self, type_hash: u32) -> Option<usize>;
    /// Where the blocks of the struct type `type_hash` lie: (start, bytes).
    fn blocks_of(&self, type_hash: u32) -> Vec<(usize, usize)>;
}

/// The instances of the struct type `type_hash`, where the file states
/// it `size` bytes long (else none: a layout this does not know).
pub fn instances(records: &dyn Records, type_hash: u32, size: usize) -> Vec<usize> {
    if size == 0 || records.size_of(type_hash) != Some(size) {
        return Vec::new();
    }
    let len = records.bytes().len();
    records.blocks_of(type_hash).into_iter().flat_map(|(start, bytes)| (0..bytes / size).map(move |k| start + k * size)).filter(|&at| at + size <= len).collect()
}

impl Records for Pso<'_> {
    fn bytes(&self) -> &[u8] {
        self.bytes
    }

    fn resolve(&self, reference: u64) -> Option<usize> {
        Pso::resolve(self, reference)
    }

    fn size_of(&self, type_hash: u32) -> Option<usize> {
        self.find(type_hash).map(|s| s.size)
    }

    fn blocks_of(&self, type_hash: u32) -> Vec<(usize, usize)> {
        self.blocks.iter().filter(|b| b.type_hash == type_hash).map(|b| (b.start, b.size)).collect()
    }
}

/// A page directory's system segment, its struct table and its blocks.
pub struct Directory<'a> {
    system: &'a [u8],
    structs: Vec<crate::schema::Struct>,
    blocks: Vec<Block>,
}

impl<'a> Directory<'a> {
    /// The directory at the start of `system`; none where there is none.
    pub fn read(system: &'a [u8]) -> Option<Directory<'a>> {
        let structs = crate::schema::structs_in(system)?;
        let blocks = crate::image::blocks_in(system)?;
        Some(Directory { system, structs, blocks })
    }

    /// Whether it describes the struct type `type_hash`.
    pub fn describes(&self, type_hash: u32) -> bool {
        self.structs.iter().any(|s| s.name == type_hash)
    }
}

impl Records for Directory<'_> {
    fn bytes(&self) -> &[u8] {
        self.system
    }

    fn resolve(&self, reference: u64) -> Option<usize> {
        crate::schema::reference(self.system, reference).map(|(_, at)| at)
    }

    fn size_of(&self, type_hash: u32) -> Option<usize> {
        self.structs.iter().find(|s| s.name == type_hash).map(|s| s.size as usize)
    }

    fn blocks_of(&self, type_hash: u32) -> Vec<(usize, usize)> {
        self.blocks.iter().filter(|b| b.kind == type_hash && b.segment == Segment::System).map(|b| (b.offset, b.size as usize)).collect()
    }
}

/// The byte at `at` (0 outside).
pub fn u8_at(records: &dyn Records, at: usize) -> u8 {
    records.bytes().get(at).copied().unwrap_or(0)
}

/// The u32 at `at` (0 outside).
pub fn u32_at(records: &dyn Records, at: usize) -> u32 {
    records.bytes().get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The u64 at `at` (0 outside).
pub fn u64_at(records: &dyn Records, at: usize) -> u64 {
    records.bytes().get(at..at + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap_or_default()))
}

/// The f32 at `at` (0 outside).
pub fn f32_at(records: &dyn Records, at: usize) -> f32 {
    f32::from_bits(u32_at(records, at))
}

/// Three f32 from `at`.
pub fn vec3_at(records: &dyn Records, at: usize) -> [f32; 3] {
    std::array::from_fn(|k| f32_at(records, at + 4 * k))
}

/// The `size` bytes from `at` as they are (fewer at the end).
pub fn raw(records: &dyn Records, at: usize, size: usize) -> Vec<u8> {
    let bytes = records.bytes();
    bytes.get(at..(at + size).min(bytes.len())).unwrap_or(&[]).to_vec()
}

/// Where the elements of the array at `at` start, `element` bytes apart.
pub fn array(records: &dyn Records, at: usize, element: usize) -> Vec<usize> {
    let count = u32_at(records, at) as usize;
    sequence(records, u64_at(records, at + 8), count, element)
}

/// Where the pairs of the small map at `at` start, `pair` bytes apart.
pub fn small_map(records: &dyn Records, at: usize, pair: usize) -> Vec<usize> {
    let count = records.bytes().get(at + 16..at + 18).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    sequence(records, u64_at(records, at + 8), count, pair)
}

/// `count` elements `element` bytes apart from where `reference` points,
/// those that lie in the bytes.
fn sequence(records: &dyn Records, reference: u64, count: usize, element: usize) -> Vec<usize> {
    let Some(first) = (count > 0).then(|| records.resolve(reference)).flatten() else {
        return Vec::new();
    };
    let len = records.bytes().len();
    (0..count).map(|k| first + k * element).filter(|&at| at + element <= len).collect()
}

/// The bytes of a property map's pair.
const PROPERTY_PAIR: usize = 24;
/// Where a pair's array of values lies in it.
const PROPERTY_VALUES: usize = 8;

/// A property map: each property's name hash and its values.
pub type Properties = Vec<(u32, Vec<u32>)>;

/// The property map at `at`.
pub fn properties(records: &dyn Records, at: usize) -> Properties {
    small_map(records, at, PROPERTY_PAIR).into_iter().map(|pair| (u32_at(records, pair), array(records, pair + PROPERTY_VALUES, 4).into_iter().map(|v| u32_at(records, v)).collect())).collect()
}

/// A weight map: each property's name hash and its values (signed).
pub type Weights = Vec<(u32, Vec<i32>)>;

/// The weight map at `at`.
pub fn weights(records: &dyn Records, at: usize) -> Weights {
    properties(records, at).into_iter().map(|(name, values)| (name, values.into_iter().map(|v| v as i32).collect())).collect()
}

/// A texture reference of the appearance library: a texture's id (the
/// texture databases' id) and whether it is used (READ: 16 bytes, u64
/// id, u8 `enable`, u8 an enum, padding).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextureRef {
    pub id: u64,
    pub enable: u8,
    /// The byte after `enable` (an enum, not named).
    pub kind: u8,
}

/// The bytes of a [`TextureRef`].
pub const TEXTURE_REF: usize = 16;

impl TextureRef {
    /// The reference at `at`.
    pub fn read(records: &dyn Records, at: usize) -> TextureRef {
        TextureRef { id: u64_at(records, at), enable: u8_at(records, at + 8), kind: u8_at(records, at + 9) }
    }

    /// The id, where one is named.
    pub fn named(self) -> Option<u64> {
        (self.id != 0).then_some(self.id)
    }
}

//! The types a page directory describes itself with.
//!
//! A directory (`image.rs`) lists, beside its blocks, the **structs** its
//! blocks are instances of: at +0x28 a pointer to a table of 32-byte
//! records, counted by the u16 at +0x48 (u32 name hash, u32 signature,
//! u32 flags, u32 0, u64 pointer to the members, u32 size, u16 0, u16
//! member count). A member is 16 bytes: u32 name hash, u32 offset in the
//! struct, u8 type, u8 subtype, u16 a reference to another member (the
//! element of an array), u32 more (the hash of a nested struct or of an
//! enum).
//!
//! A member that is an **array** (16 bytes: a reference, a count and a
//! capacity of 16 bits each) names the member that describes its
//! elements: a struct (whose hash is the member's last word) or a
//! pointer. A **reference** is not an address: its low 20 bits are the
//! number of a block of the directory's block table, counted from 1,
//! and the bits above are the offset in that block. A pointer to a
//! struct is such a reference too.
//!
//! The file holds no names, only their hashes, and the hash is a public
//! one ([`hash`]): a reader finds the few types and members it knows by
//! the names it asks for, and their offsets come from the file, so a
//! struct that grew a member still reads.

use crate::image::{Image, Segment, pointer};

/// The hash of a name as the files hold it (one-at-a-time, the bytes as
/// they are: names of types and members keep their case). A `const fn`,
/// so a reader can name the hashes it asks for as constants.
pub const fn hash(name: &str) -> u32 {
    one_at_a_time(name.as_bytes(), false)
}

/// The same hash of a name in lower case: what the names of models and
/// other content are keyed by.
pub const fn hash_lower(name: &str) -> u32 {
    one_at_a_time(name.as_bytes(), true)
}

/// Jenkins' one-at-a-time hash of `bytes`, each folded to lower case
/// first when `lower` is set.
const fn one_at_a_time(bytes: &[u8], lower: bool) -> u32 {
    let mut h = 0u32;
    let mut i = 0;
    while i < bytes.len() {
        let byte = if lower { bytes[i].to_ascii_lowercase() } else { bytes[i] };
        h = h.wrapping_add(byte as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Member types this reader knows (the byte the member record holds).
pub mod kind {
    pub const I8: u8 = 0x10;
    pub const U8: u8 = 0x11;
    pub const I16: u8 = 0x12;
    pub const U16: u8 = 0x13;
    pub const I32: u8 = 0x14;
    pub const U32: u8 = 0x15;
    pub const F32: u8 = 0x21;
    /// Three floats in 12 bytes.
    pub const VEC3: u8 = 0x32;
    /// Three floats in 16 bytes.
    pub const VEC3_PADDED: u8 = 0x33;
    /// Four floats: a turn.
    pub const QUATERNION: u8 = 0x34;
    /// A 32-bit hash of a name.
    pub const NAME: u8 = 0x4a;
    pub const U64: u8 = 0x4f;
    pub const ENUM8: u8 = 0x60;
    /// A struct in place (the member's last word is its type's hash).
    pub const STRUCT: u8 = 0x05;
    /// A reference to a struct in some block.
    pub const POINTER: u8 = 0x07;
    /// An array of what another member describes.
    pub const ARRAY: u8 = 0x52;
    /// A list of what another member describes (16 bytes: a 32-bit
    /// count, a 32-bit capacity, then a reference).
    pub const LIST: u8 = 0x5c;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub name: u32,
    pub offset: u32,
    pub kind: u8,
    pub sub: u8,
    /// An array's: the number of the member that describes its elements.
    pub element: u16,
    /// A struct's or an enum's: the hash of its type's name.
    pub of: u32,
}

/// What an array member holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Element {
    /// Structs of the type with this hash, one behind the other.
    Struct(u32),
    /// References to structs.
    Pointer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Struct {
    pub name: u32,
    pub size: u32,
    pub members: Vec<Member>,
}

impl Struct {
    /// Where the member called `name` lies, if it has the type `kind`.
    pub fn offset(&self, name: &str, kind: u8) -> Option<usize> {
        let wanted = hash(name);
        self.members
            .iter()
            .find(|m| m.name == wanted && m.kind == kind)
            .map(|m| m.offset as usize)
    }

    /// Where the member whose name hashes to `name` lies, whatever its
    /// type: for members whose names are not known, only their hashes.
    pub fn member_offset(&self, name: u32) -> Option<usize> {
        self.members.iter().find(|m| m.name == name).map(|m| m.offset as usize)
    }

    /// Where the array member called `name` lies and what its elements
    /// are; `None` if it is no array of structs or of pointers.
    pub fn array(&self, name: &str) -> Option<(usize, Element)> {
        let wanted = hash(name);
        self.arrays().find(|a| a.0 == wanted).map(|a| (a.1, a.2))
    }

    /// The array members of structs or of pointers: (name hash, offset,
    /// elements).
    pub fn arrays(&self) -> impl Iterator<Item = (u32, usize, Element)> + '_ {
        self.sequences(kind::ARRAY)
    }

    /// The list members of structs or of pointers, as [`Struct::arrays`].
    pub fn lists(&self) -> impl Iterator<Item = (u32, usize, Element)> + '_ {
        self.sequences(kind::LIST)
    }

    /// Where the list member called `name` lies and what its elements
    /// are.
    pub fn list(&self, name: &str) -> Option<(usize, Element)> {
        let wanted = hash(name);
        self.lists().find(|a| a.0 == wanted).map(|a| (a.1, a.2))
    }

    /// Whether it has a member called `name`.
    pub fn has(&self, name: &str) -> bool {
        let wanted = hash(name);
        self.members.iter().any(|m| m.name == wanted)
    }

    fn sequences(&self, of_kind: u8) -> impl Iterator<Item = (u32, usize, Element)> + '_ {
        self.members.iter().filter(move |m| m.kind == of_kind).filter_map(|m| {
            let of = self.members.get(usize::from(m.element))?;
            let element = match of.kind {
                kind::STRUCT => Element::Struct(of.of),
                kind::POINTER => Element::Pointer,
                _ => return None,
            };
            Some((m.name, m.offset as usize, element))
        })
    }
}

/// What a reference of the directory at the start of `system` leads to:
/// the type of the block it names and where in `system` it points.
pub fn reference(system: &[u8], value: u64) -> Option<(u32, usize)> {
    match reference_in(system, value)? {
        Reached { kind, segment: Segment::System, at, end } if end <= system.len() => Some((kind, at)),
        _ => None,
    }
}

/// Where a reference leads, in either segment of the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reached {
    /// The type of the block it names.
    pub kind: u32,
    /// The segment the block lies in, where the reference points, and
    /// where the block ends.
    pub segment: Segment,
    pub at: usize,
    pub end: usize,
}

/// What a reference of the directory at the start of `system` leads to,
/// in the system segment or the graphics segment: an array of the
/// directory may keep its elements in a block of the graphics segment
/// (the instances of a `rage__fwPropInstanceListDef`). Whether the place
/// lies in the segment's bytes is the caller's to check (`end`).
pub fn reference_in(system: &[u8], value: u64) -> Option<Reached> {
    let number = (value & 0xf_ffff) as usize;
    let offset = usize::try_from(value >> 20).ok()?;
    let table = self::system(system, 0x38)?;
    let count = usize::from(u16::from_le_bytes(system.get(0x4c..0x4e)?.try_into().ok()?));
    if number == 0 || number > count {
        return None;
    }
    let record = system.get(table + 16 * (number - 1)..table + 16 * number)?;
    let size = u32_at(record, 4)? as usize;
    let (segment, start) = pointer(u64_at(record, 8)?)?;
    (offset < size).then_some(Reached { kind: u32_at(record, 0)?, segment, at: start + offset, end: start + size })
}

/// The array at `at` of `system`: what its reference leads to (a block's
/// type and a place in `system`) and how many elements it has. `None`
/// for an empty array or a reference that leads nowhere.
pub fn array_at(system: &[u8], at: usize) -> Option<(u32, usize, usize)> {
    let count = usize::from(u16::from_le_bytes(system.get(at + 8..at + 10)?.try_into().ok()?));
    if count == 0 {
        return None;
    }
    let (kind, start) = reference(system, u64_at(system, at)?)?;
    Some((kind, start, count))
}

/// The list at `at` of `system` (a count, a capacity, a reference), as
/// [`array_at`] gives an array.
pub fn list_at(system: &[u8], at: usize) -> Option<(u32, usize, usize)> {
    let count = u32_at(system, at)? as usize;
    if count == 0 {
        return None;
    }
    let (kind, start) = reference(system, u64_at(system, at + 8)?)?;
    Some((kind, start, count))
}

/// Where the elements of the array or list at `at` start in `system`:
/// structs of `size` bytes in place, or the structs references lead to.
/// Elements whose reference leads nowhere are left out.
pub fn elements(system: &[u8], at: usize, list: bool, element: Element, size: usize) -> Vec<(u32, usize)> {
    let found = if list { list_at(system, at) } else { array_at(system, at) };
    let Some((_, start, count)) = found else {
        return Vec::new();
    };
    match element {
        Element::Struct(of) => (0..count)
            .map(|n| start + n * size)
            .filter(|at| at + size <= system.len())
            .map(|at| (of, at))
            .collect(),
        Element::Pointer => (0..count)
            .filter_map(|n| reference(system, u64_at(system, start + 8 * n)?))
            .collect(),
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn system(bytes: &[u8], at: usize) -> Option<usize> {
    match pointer(u64_at(bytes, at)?)? {
        (Segment::System, offset) => Some(offset),
        _ => None,
    }
}

/// The structs the directory at the start of `system` describes; `None`
/// without a directory or with a table that does not lie in the bytes.
/// A struct whose members do not lie in the bytes comes out without any.
pub fn structs_in(bytes: &[u8]) -> Option<Vec<Struct>> {
    if bytes.get(0x10..0x14)? != b"0DRP" {
        return None;
    }
    let table = system(bytes, 0x28)?;
    let count = usize::from(u16::from_le_bytes(bytes.get(0x48..0x4a)?.try_into().ok()?));
    let records = bytes.get(table..table.checked_add(count * 32)?)?;
    let one = |r: &[u8]| {
        let count = usize::from(u16::from_le_bytes([r[30], r[31]]));
        let members = system(r, 16)
            .and_then(|at| bytes.get(at..at.checked_add(count * 16)?))
            .unwrap_or(&[]);
        Some(Struct {
            name: u32_at(r, 0)?,
            size: u32_at(r, 24)?,
            members: members
                .chunks_exact(16)
                .filter_map(|m| {
                    Some(Member {
                        name: u32_at(m, 0)?,
                        offset: u32_at(m, 4)?,
                        kind: m[8],
                        sub: m[9],
                        element: u16::from_le_bytes([m[10], m[11]]),
                        of: u32_at(m, 12)?,
                    })
                })
                .collect(),
        })
    };
    records.chunks_exact(32).map(one).collect()
}

pub fn structs(image: &Image) -> Option<Vec<Struct>> {
    structs_in(&image.system)
}

/// Writes a directory of the structs and blocks given, for tests: the
/// header, the struct table with the members, the block table, then the
/// blocks' bytes in order. A struct is (name, size, members as (name,
/// offset, type)); a block is (type name hash, bytes).
#[cfg(any(test, feature = "synthetic"))]
pub fn synthetic_directory(
    structs: &[(u32, u32, Vec<(u32, u32, u8)>)],
    blocks: &[(u32, Vec<u8>)],
) -> Vec<u8> {
    let structs: Vec<_> = structs
        .iter()
        .map(|(name, size, members)| {
            let members = members.iter().map(|&(name, offset, kind)| (name, offset, kind, 0, 0)).collect();
            (*name, *size, members)
        })
        .collect();
    synthetic_directory_of(&structs, blocks)
}

/// The same with a member's two last fields: (name, offset, type, the
/// number of the member that describes an array's elements, the hash
/// of a struct's type).
#[cfg(any(test, feature = "synthetic"))]
pub fn synthetic_directory_of(
    structs: &[(u32, u32, Vec<(u32, u32, u8, u16, u32)>)],
    blocks: &[(u32, Vec<u8>)],
) -> Vec<u8> {
    use crate::image::SYSTEM_BASE;
    let put64 = |out: &mut Vec<u8>, at: usize, v: u64| {
        out[at..at + 8].copy_from_slice(&v.to_le_bytes());
    };
    let mut out = vec![0u8; 0x60];
    out[0x10..0x14].copy_from_slice(b"0DRP");
    out[0x14] = 0x7a;
    // The page map: one system page, no graphics page.
    let map = out.len();
    out.resize(map + 16, 0);
    out[map + 8] = 1;
    put64(&mut out, 8, SYSTEM_BASE + map as u64);
    let struct_table = out.len();
    out.resize(struct_table + 32 * structs.len(), 0);
    for (n, (name, size, members)) in structs.iter().enumerate() {
        let at = struct_table + 32 * n;
        let member_table = out.len() as u64;
        out[at..at + 4].copy_from_slice(&name.to_le_bytes());
        put64(&mut out, at + 16, SYSTEM_BASE + member_table);
        out[at + 24..at + 28].copy_from_slice(&size.to_le_bytes());
        out[at + 30..at + 32].copy_from_slice(&(members.len() as u16).to_le_bytes());
        for (name, offset, kind, element, of) in members {
            out.extend_from_slice(&name.to_le_bytes());
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&[*kind, 0]);
            out.extend_from_slice(&element.to_le_bytes());
            out.extend_from_slice(&of.to_le_bytes());
        }
    }
    let block_table = out.len();
    out.resize(block_table + 16 * blocks.len(), 0);
    for (n, (kind, bytes)) in blocks.iter().enumerate() {
        let at = block_table + 16 * n;
        let start = out.len().next_multiple_of(16);
        out.resize(start, 0);
        out[at..at + 4].copy_from_slice(&kind.to_le_bytes());
        out[at + 4..at + 8].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        put64(&mut out, at + 8, SYSTEM_BASE + start as u64);
        out.extend_from_slice(bytes);
    }
    put64(&mut out, 0x28, SYSTEM_BASE + struct_table as u64);
    put64(&mut out, 0x38, SYSTEM_BASE + block_table as u64);
    out[0x48..0x4a].copy_from_slice(&(structs.len() as u16).to_le_bytes());
    out[0x4c..0x4e].copy_from_slice(&(blocks.len() as u16).to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_the_one_at_a_time_hash() {
        // Known values of the public function.
        assert_eq!(hash(""), 0);
        assert_eq!(hash("a"), 0xca2e_9442);
        assert_eq!(
            hash("The quick brown fox jumps over the lazy dog"),
            0x519e_91f5
        );
        assert_eq!(hash_lower("ABC"), hash("abc"));
        assert_ne!(hash("ABC"), hash("abc"));
    }

    #[test]
    fn a_directory_describes_its_structs() {
        let bytes = synthetic_directory(
            &[
                (
                    hash("Thing"),
                    0x30,
                    vec![
                        (hash("place"), 0x10, kind::VEC3),
                        (hash("turn"), 0x20, kind::QUATERNION),
                    ],
                ),
                (hash("Other"), 8, vec![]),
            ],
            &[(hash("Thing"), vec![0u8; 0x60])],
        );
        let structs = structs_in(&bytes).unwrap();
        assert_eq!(structs.len(), 2);
        assert_eq!((structs[0].name, structs[0].size), (hash("Thing"), 0x30));
        assert_eq!(structs[0].offset("place", kind::VEC3), Some(0x10));
        assert_eq!(structs[0].offset("turn", kind::QUATERNION), Some(0x20));
        // A member asked for with another type, or one that is not there.
        assert_eq!(structs[0].offset("place", kind::F32), None);
        assert_eq!(structs[0].offset("size", kind::F32), None);
        assert!(structs[1].members.is_empty());
        // The directory reads as an image with one block.
        let image = Image {
            system: bytes.clone(),
            graphics: Vec::new(),
        };
        let blocks = image.blocks().unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!((blocks[0].kind, blocks[0].size), (hash("Thing"), 0x60));
        assert_eq!(crate::image::page_counts(&bytes), Some((1, 0)));
        // No directory, a table outside the bytes.
        assert_eq!(structs_in(&bytes[0x20..]), None);
        assert_eq!(structs_in(&bytes[..0x80]), None);
    }

    #[test]
    fn an_array_names_a_block_and_an_offset_in_it() {
        // A holder with an array of two things in the second block, the
        // second thing first: block 2, offset 0x10, two elements.
        let mut holder = vec![0u8; 0x20];
        holder[0x10..0x18].copy_from_slice(&((0x10u64 << 20) | 2).to_le_bytes());
        holder[0x18..0x1a].copy_from_slice(&2u16.to_le_bytes());
        let bytes = synthetic_directory_of(
            &[
                (
                    hash("Holder"),
                    0x20,
                    vec![
                        (0x100, 0, kind::STRUCT, 0, hash("Thing")),
                        (hash("things"), 0x10, kind::ARRAY, 0, 0),
                        (0x100, 0, kind::POINTER, 0, 0),
                        (hash("links"), 0, kind::ARRAY, 2, 0),
                        (0x100, 0, kind::F32, 0, 0),
                        (hash("numbers"), 0, kind::ARRAY, 4, 0),
                    ],
                ),
                (hash("Thing"), 0x10, vec![]),
            ],
            &[(hash("Holder"), holder), (hash("Thing"), vec![7u8; 0x30])],
        );
        let structs = structs_in(&bytes).unwrap();
        assert_eq!(structs[0].array("things"), Some((0x10, Element::Struct(hash("Thing")))));
        assert_eq!(structs[0].array("links"), Some((0, Element::Pointer)));
        assert_eq!(structs[0].array("numbers"), None);
        assert_eq!(structs[0].arrays().count(), 2);
        let blocks = crate::image::blocks_in(&bytes).unwrap();
        let (kind_of, start, count) = array_at(&bytes, blocks[0].offset + 0x10).unwrap();
        assert_eq!((kind_of, start, count), (hash("Thing"), blocks[1].offset + 0x10, 2));
        // An empty array, a block that is not there, an offset past it.
        assert_eq!(array_at(&bytes, blocks[0].offset), None);
        assert_eq!(reference(&bytes, 3), None);
        assert_eq!(reference(&bytes, 0), None);
        assert_eq!(reference(&bytes, (0x30 << 20) | 2), None);
        assert_eq!(reference(&bytes, 1), Some((hash("Holder"), blocks[0].offset)));
    }
}

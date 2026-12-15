//! The plain `PSIN` payloads: serialised structures, as the title keeps
//! its metadata files (the water's quads, for one). Sections follow each
//! other, each a four-letter tag and a big-endian size (the 8 header
//! bytes included):
//!
//! - `PSIN`: a table of blocks, 16 bytes each (the hash of the block's
//!   struct type, its size in bytes, 8 bytes `aa`), then filler bytes
//!   `70` up to the blocks' alignment, then the blocks one after another
//!   (below);
//! - `LSCH`: the struct types, 32 bytes each (the hash of the type's
//!   name, a second hash, flags, 8 bytes `aa`, the size at +24, the
//!   number of members at +30), then their members in that order, 16
//!   bytes each (the hash of the name, the offset, the type byte, ...);
//! - `LENM`, `LSNS`, `LGID`, `LRSC` (a page directory), `CHKS`: not read.
//!
//! Blocks start at multiples of 16 bytes from the payload's start (its
//! `PSIN` body starts 8 bytes in); a list longer than a block (about a
//! MiB) goes on in the next block of its type, which starts at a record.
//!
//! Hashes are the one-at-a-time hash of the names as written
//! (`schema::hash`), stored little-endian.

/// One member of a struct type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub name: u32,
    pub offset: u32,
    pub kind: u8,
}

/// A struct type: its name, size and members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Struct {
    pub name: u32,
    pub size: u32,
    pub members: Vec<Member>,
}

impl Struct {
    /// Where the member called `name` lies, if it has the type `kind`.
    pub fn offset(&self, name: &str, kind: u8) -> Option<usize> {
        let wanted = crate::schema::hash(name);
        self.members.iter().find(|m| m.name == wanted && m.kind == kind).map(|m| m.offset as usize)
    }
}

/// A payload read: its struct types and its blocks (type, bytes).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pso<'a> {
    pub structs: Vec<Struct>,
    pub blocks: Vec<(u32, &'a [u8])>,
}

impl<'a> Pso<'a> {
    /// The payload `bytes`, if it has the sections' form.
    pub fn read(bytes: &'a [u8]) -> Option<Pso<'a>> {
        let mut out = Pso::default();
        let mut at = 0;
        let mut any = false;
        while at + 8 <= bytes.len() {
            let size = u32::from_be_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
            if size < 8 || at + size > bytes.len() {
                break;
            }
            let body = &bytes[at + 8..at + size];
            match &bytes[at..at + 4] {
                b"PSIN" => out.blocks = blocks(body)?,
                b"LSCH" => out.structs = structs(body),
                _ => {}
            }
            any = true;
            at += size;
        }
        any.then_some(out)
    }

    /// The struct type called `name`.
    pub fn struct_named(&self, name: &str) -> Option<&Struct> {
        let wanted = crate::schema::hash(name);
        self.structs.iter().find(|s| s.name == wanted)
    }

    /// The blocks of the type called `name`.
    pub fn blocks_of(&self, name: &str) -> impl Iterator<Item = &'a [u8]> + '_ {
        let wanted = crate::schema::hash(name);
        self.blocks.iter().filter(move |(kind, _)| *kind == wanted).map(|(_, bytes)| *bytes)
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Where a section's body starts after its tag and size, and what the
/// payload's blocks are aligned to.
const SECTION_HEAD: usize = 8;
const BLOCK_ALIGN: usize = 16;

/// The blocks of a `PSIN` section's body.
fn blocks(body: &[u8]) -> Option<Vec<(u32, &[u8])>> {
    let mut table = Vec::new();
    let mut at = 0;
    while body.get(at + 8..at + 16) == Some(&[0xaa; 8][..]) {
        table.push((u32_at(body, at)?, u32_at(body, at + 4)? as usize));
        at += 16;
    }
    // The filler bytes (`70`) only pad the table to the blocks' alignment:
    // the first block starts there, even where its own first byte is 0x70.
    let mut out = Vec::with_capacity(table.len());
    for (kind, size) in table {
        // 16-aligned in the payload, whose body starts 8 bytes in.
        at = (at + SECTION_HEAD).next_multiple_of(BLOCK_ALIGN) - SECTION_HEAD;
        out.push((kind, body.get(at..at + size)?));
        at += size;
    }
    Some(out)
}

/// The struct types of an `LSCH` section's body.
fn structs(body: &[u8]) -> Vec<Struct> {
    let mut heads = Vec::new();
    let mut at = 0;
    while body.get(at + 16..at + 24) == Some(&[0xaa; 8][..]) {
        let (Some(name), Some(size)) = (u32_at(body, at), u32_at(body, at + 24)) else {
            break;
        };
        let count = u16::from_le_bytes([body[at + 30], body[at + 31]]) as usize;
        heads.push((name, size, count));
        at += 32;
    }
    heads
        .into_iter()
        .map(|(name, size, count)| {
            let members = (0..count)
                .filter_map(|_| {
                    let member = Member { name: u32_at(body, at)?, offset: u32_at(body, at + 4)?, kind: *body.get(at + 8)? };
                    at += 16;
                    Some(member)
                })
                .collect();
            Struct { name, size, members }
        })
        .collect()
}

/// A payload of the form above, made up: `structs` as (name, size,
/// members (name, offset, type)), `blocks` as (type name, bytes).
#[cfg(test)]
pub(crate) fn synthetic(structs: &[(&str, u32, &[(&str, u32, u8)])], blocks: &[(&str, Vec<u8>)]) -> Vec<u8> {
    use crate::schema::hash;
    let structs: Vec<_> = structs.iter().map(|(name, size, members)| (hash(name), *size, members.iter().map(|(m, offset, kind)| (hash(m), *offset, *kind, 0)).collect())).collect();
    let blocks: Vec<_> = blocks.iter().map(|(name, bytes)| (hash(name), bytes.clone())).collect();
    synthetic_of(&structs, &blocks)
}

/// The same by hashes: `structs` as (name, size, members (name, offset,
/// type, the struct type it is or holds)), `blocks` as (type, bytes); a
/// block is numbered from 1 in this order (as references count them).
#[cfg(test)]
pub(crate) fn synthetic_of(structs: &[(u32, u32, Vec<(u32, u32, u8, u32)>)], blocks: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let section = |tag: &[u8], body: Vec<u8>| {
        let mut out = tag.to_vec();
        out.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
        out.extend(body);
        out
    };
    let mut data = Vec::new();
    for (kind, bytes) in blocks {
        data.extend_from_slice(&kind.to_le_bytes());
        data.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        data.extend_from_slice(&[0xaa; 8]);
    }
    data.extend_from_slice(&[0x70; 8]);
    for (_, bytes) in blocks {
        // 16-aligned in the payload: the body starts 8 bytes in.
        data.resize((data.len() + 8).next_multiple_of(16) - 8, 0);
        data.extend_from_slice(bytes);
    }
    let mut schema = Vec::new();
    for (name, size, members) in structs {
        schema.extend_from_slice(&name.to_le_bytes());
        schema.extend_from_slice(&[0; 12]);
        schema.extend_from_slice(&[0xaa; 8]);
        schema.extend_from_slice(&size.to_le_bytes());
        schema.extend_from_slice(&[0, 0]);
        schema.extend_from_slice(&(members.len() as u16).to_le_bytes());
    }
    for (_, _, members) in structs {
        for &(name, offset, kind, more) in members {
            schema.extend_from_slice(&name.to_le_bytes());
            schema.extend_from_slice(&offset.to_le_bytes());
            schema.extend_from_slice(&[kind, 0, 0, 0]);
            schema.extend_from_slice(&more.to_le_bytes());
        }
    }
    let mut out = section(b"PSIN", data);
    out.extend(section(b"LSCH", schema));
    out.extend(section(b"CHKS", vec![0; 12]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payload_gives_its_types_and_blocks() {
        let bytes = synthetic(&[("Thing", 8, &[("x", 0, 0x21), ("y", 4, 0x21)])], &[("Thing", vec![1; 12]), ("Other", vec![2; 5])]);
        let pso = Pso::read(&bytes).unwrap();
        let thing = pso.struct_named("Thing").unwrap();
        assert_eq!((thing.size, thing.offset("y", 0x21), thing.offset("y", 0x11)), (8, Some(4), None));
        assert_eq!(pso.blocks_of("Thing").collect::<Vec<_>>(), [&[1u8; 12][..]]);
        assert_eq!(pso.blocks_of("Other").next(), Some(&[2u8; 5][..]));
        assert!(Pso::read(b"not one").is_none());
    }

    #[test]
    fn a_block_starts_at_a_multiple_of_16_in_the_payload_not_of_8() {
        // After a block of 12 bytes the next would start 8-aligned 4 bytes
        // later; it starts 16-aligned, 12 bytes later (a list of 12-byte
        // records read 8 bytes early reads its names as the values before).
        let bytes = synthetic(&[], &[("First", vec![1; 12]), ("Second", vec![2; 24]), ("Third", vec![3; 4])]);
        let pso = Pso::read(&bytes).unwrap();
        assert_eq!(pso.blocks_of("Second").next(), Some(&[2u8; 24][..]));
        assert_eq!(pso.blocks_of("Third").next(), Some(&[3u8; 4][..]));
    }

    #[test]
    fn a_first_block_whose_bytes_start_like_the_filler_is_read_whole() {
        // The filler pads the table to 16 bytes; skipping every 0x70 byte
        // took the block's own leading 0x70 bytes as filler.
        let bytes = synthetic(&[], &[("First", vec![0x70, 0x70, 1, 2]), ("Second", vec![3; 4])]);
        let pso = Pso::read(&bytes).unwrap();
        assert_eq!(pso.blocks_of("First").next(), Some(&[0x70, 0x70, 1, 2][..]));
        assert_eq!(pso.blocks_of("Second").next(), Some(&[3u8; 4][..]));
    }
}

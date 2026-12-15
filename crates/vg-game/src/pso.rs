//! `PSIN`: the engine's plain structured payloads (asset databases,
//! catalogues, libraries). A payload is a run of sections, each a 4-byte
//! tag and a big-endian u32 size counting its 8-byte header:
//!
//! ```text
//! PSIN  the instances: block headers (u32 type hash, u32 size, 8 bytes
//!       0xaa each) while they last, filler bytes "p" up to the next
//!       multiple of 16, then the blocks, each starting at a multiple of 16
//! LSCH  the schema: struct records of 32 bytes (u32 name hash, u32
//!       signature, u32 flags, u32 0, 8 bytes 0xaa, u32 size, u16 0, u16
//!       member count) while they last, then all their members in order,
//!       16 bytes each (u32 name hash, u32 offset, u8 type, u8 subtype,
//!       u16 a reference, u32 more)
//! ```
//!
//! A block holds instances of one struct back to back. A **reference**
//! (u64) is the number of a block counted from 1 in its low 20 bits and
//! the offset in that block above. A member's type says what it is: a
//! u32 or u64 hash, a struct (its hash in `more`), an array (u32 count,
//! u32 capacity, a reference), a **hash map** (u32 groups, u32 count, a
//! reference to groups of 16 control bytes and 16 entries; an entry is
//! filled where its control byte's top bit is clear) or a **small map**
//! (u64, a reference, u16 count, u16 capacity, to pairs back to back).
//! A map's or an array's elements are described by members without
//! names (hash 0x100) listed before it; `more` of a map names the key's
//! (low 16 bits) and the value's (high 16 bits) by their position among
//! the struct's members. Local structs (the entries of maps, named 0x100
//! and up) have members `Key` and `Item`.
//!
//! Names are hashed with the one-at-a-time hash ([`hash`]), case kept;
//! the file holds no names, so a reader asks for the members it knows.

/// A member's types this reader uses.
pub mod kind {
    /// A struct inline; `more` is its hash.
    pub const STRUCT: u8 = 0x05;
    /// A u32 (a hash or a number).
    pub const U32: u8 = 0x4a;
    /// A u64 (a hash or a key).
    pub const U64: u8 = 0x4f;
    /// An array: u32 count, u32 capacity, a reference.
    pub const ARRAY: u8 = 0x5c;
    /// A small map: u64, a reference, u16 count, u16 capacity.
    pub const SMALL_MAP: u8 = 0x71;
    /// A hash map: u32 groups, u32 count, a reference.
    pub const HASH_MAP: u8 = 0x75;
}

/// The hash a payload knows names by (one-at-a-time, bytes as they are).
pub fn hash(name: &str) -> u32 {
    let mut h = 0u32;
    for &b in name.as_bytes() {
        h = h.wrapping_add(u32::from(b));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// A block of instances.
#[derive(Debug, Clone, Copy)]
pub struct Block {
    /// The hash of the struct its instances are.
    pub type_hash: u32,
    /// Its size in bytes.
    pub size: usize,
    /// Where it starts in the payload.
    pub start: usize,
}

/// A member of a struct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub name: u32,
    pub offset: usize,
    pub kind: u8,
    pub subtype: u8,
    pub reference: u16,
    pub more: u32,
}

/// A struct of the schema.
#[derive(Debug, Clone)]
pub struct Struct {
    pub name: u32,
    pub size: usize,
    pub members: Vec<Member>,
}

impl Struct {
    /// The member named `name`.
    pub fn member(&self, name: &str) -> Option<&Member> {
        let h = hash(name);
        self.members.iter().find(|m| m.name == h)
    }

    /// Whether it has members of all these names.
    pub fn has(&self, names: &[&str]) -> bool {
        names.iter().all(|n| self.member(n).is_some())
    }
}

/// A payload read: its bytes, blocks and schema.
pub struct Pso<'a> {
    pub bytes: &'a [u8],
    pub blocks: Vec<Block>,
    pub structs: Vec<Struct>,
}

/// The sections of a payload: tag, start of the contents, their size.
fn sections(bytes: &[u8]) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(head) = bytes.get(at..at + 8) {
        let tag: [u8; 4] = head[..4].try_into().unwrap_or_default();
        let size = u32::from_be_bytes(head[4..8].try_into().unwrap_or_default()) as usize;
        if !tag.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) || size < 8 || at + size > bytes.len() {
            break;
        }
        out.push((tag, at + 8, size - 8));
        at += size;
    }
    out
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap_or_default()))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    b.get(at..at + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap_or_default()))
}

const FILLER: [u8; 8] = [0xaa; 8];

/// The blocks of a `PSIN` section's contents (at `start`, `size` bytes).
fn blocks(bytes: &[u8], start: usize, size: usize) -> Vec<Block> {
    let end = start + size;
    let mut at = start;
    let mut heads = Vec::new();
    while at + 16 <= end && bytes[at + 8..at + 16] == FILLER {
        heads.push((u32_at(bytes, at).unwrap_or(0), u32_at(bytes, at + 4).unwrap_or(0) as usize));
        at += 16;
    }
    // The filler ("p") only pads the headers to the blocks' alignment:
    // the first block starts there, even where its own first byte is 'p'.
    let mut out = Vec::new();
    for (type_hash, size) in heads {
        at = at.next_multiple_of(16);
        if at + size > end {
            break;
        }
        out.push(Block { type_hash, size, start: at });
        at += size;
    }
    out
}

/// The structs of an `LSCH` section's contents.
fn schema(d: &[u8]) -> Vec<Struct> {
    let mut heads = Vec::new();
    let mut at = 0;
    while at + 32 <= d.len() && d[at + 16..at + 24] == FILLER {
        let name = u32_at(d, at).unwrap_or(0);
        let size = u32_at(d, at + 24).unwrap_or(0) as usize;
        let count = u16_at(d, at + 30).unwrap_or(0) as usize;
        heads.push((name, size, count));
        at += 32;
    }
    let mut out = Vec::with_capacity(heads.len());
    for (name, size, count) in heads {
        let mut members = Vec::with_capacity(count);
        for _ in 0..count {
            let Some(m) = d.get(at..at + 16) else {
                break;
            };
            members.push(Member {
                name: u32::from_le_bytes(m[0..4].try_into().unwrap_or_default()),
                offset: u32::from_le_bytes(m[4..8].try_into().unwrap_or_default()) as usize,
                kind: m[8],
                subtype: m[9],
                reference: u16::from_le_bytes([m[10], m[11]]),
                more: u32::from_le_bytes(m[12..16].try_into().unwrap_or_default()),
            });
            at += 16;
        }
        out.push(Struct { name, size, members });
    }
    out
}

impl<'a> Pso<'a> {
    /// Reads a payload's blocks and schema; none where it is not one.
    pub fn read(bytes: &'a [u8]) -> Option<Pso<'a>> {
        let parts = sections(bytes);
        let &(_, start, size) = parts.iter().find(|(tag, ..)| tag == b"PSIN")?;
        let &(_, schema_start, schema_size) = parts.iter().find(|(tag, ..)| tag == b"LSCH")?;
        Some(Pso { bytes, blocks: blocks(bytes, start, size), structs: schema(&bytes[schema_start..schema_start + schema_size]) })
    }

    /// The struct of hash `name`.
    pub fn find(&self, name: u32) -> Option<&Struct> {
        self.structs.iter().find(|s| s.name == name)
    }

    /// The first struct that has members of all these names.
    pub fn having(&self, names: &[&str]) -> Option<&Struct> {
        self.structs.iter().find(|s| s.has(names))
    }

    /// Where a reference points in the payload.
    pub fn resolve(&self, reference: u64) -> Option<usize> {
        let block = (reference & 0xf_ffff) as usize;
        let offset = (reference >> 20) as usize;
        let b = self.blocks.get(block.checked_sub(1)?)?;
        (offset < b.size).then_some(b.start + offset)
    }

    /// Where the instances of a struct lie: every one in its blocks.
    pub fn instances(&self, s: &Struct) -> Vec<usize> {
        if s.size == 0 {
            return Vec::new();
        }
        self.blocks.iter().filter(|b| b.type_hash == s.name).flat_map(|b| (0..b.size / s.size).map(move |k| b.start + k * s.size)).collect()
    }

    pub fn u32_at(&self, at: usize) -> Option<u32> {
        u32_at(self.bytes, at)
    }

    pub fn u64_at(&self, at: usize) -> Option<u64> {
        u64_at(self.bytes, at)
    }

    /// The elements of the array at `at`, `element` bytes apart.
    pub fn array(&self, at: usize, element: usize) -> Vec<usize> {
        let count = self.u32_at(at).unwrap_or(0) as usize;
        match self.u64_at(at + 8).and_then(|r| self.resolve(r)) {
            Some(first) if count > 0 => (0..count).map(|i| first + i * element).filter(|&e| e + element <= self.bytes.len()).collect(),
            _ => Vec::new(),
        }
    }

    /// The pairs of the small map at `at`, `pair` bytes apart.
    pub fn small_map(&self, at: usize, pair: usize) -> Vec<usize> {
        let count = u16_at(self.bytes, at + 16).unwrap_or(0) as usize;
        match self.u64_at(at + 8).and_then(|r| self.resolve(r)) {
            Some(first) if count > 0 => (0..count).map(|i| first + i * pair).filter(|&e| e + pair <= self.bytes.len()).collect(),
            _ => Vec::new(),
        }
    }

    /// The filled entries of the hash map at `at`, entries `entry` bytes
    /// apart in their groups.
    pub fn hash_map(&self, at: usize, entry: usize) -> Vec<usize> {
        let groups = self.u32_at(at).unwrap_or(0) as usize;
        let count = self.u32_at(at + 4).unwrap_or(0) as usize;
        let Some(base) = self.u64_at(at + 8).and_then(|r| self.resolve(r)) else {
            return Vec::new();
        };
        let group = 16 + 16 * entry;
        let mut out = Vec::with_capacity(count);
        for g in 0..groups {
            let start = base + g * group;
            let Some(control) = self.bytes.get(start..start + group) else {
                break;
            };
            out.extend((0..16).filter(|&i| control[i] & 0x80 == 0).map(|i| start + 16 + i * entry));
        }
        out
    }

    /// The size of a hash map's entries: its local struct with `Key` and
    /// `Item` whose item is the map's value.
    pub fn entry_size(&self, owner: &Struct, map: &Member) -> Option<usize> {
        let value = owner.members.get((map.more >> 16) as usize)?;
        let (key, item) = (hash("Key"), hash("Item"));
        self.structs
            .iter()
            .find(|s| {
                s.members.iter().any(|m| m.name == key)
                    && s.members.iter().any(|m| m.name == item && m.kind == value.kind && m.more == value.more)
            })
            .map(|s| s.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend(((body.len() + 8) as u32).to_be_bytes());
        out.extend(body);
        out
    }

    fn record(name: u32, size: u32, count: u16) -> Vec<u8> {
        let mut r = Vec::new();
        for w in [name, 0, 0, 0] {
            r.extend(w.to_le_bytes());
        }
        r.extend(FILLER);
        r.extend(size.to_le_bytes());
        r.extend(0u16.to_le_bytes());
        r.extend(count.to_le_bytes());
        r
    }

    fn member(name: u32, offset: u32, kind: u8, more: u32) -> Vec<u8> {
        let mut m = Vec::new();
        m.extend(name.to_le_bytes());
        m.extend(offset.to_le_bytes());
        m.extend([kind, 0, 0, 0]);
        m.extend(more.to_le_bytes());
        m
    }

    /// A payload of one block of two `Pair { u64 a, u32 b }` instances
    /// and a second block one of them refers to.
    fn payload() -> Vec<u8> {
        payload_with(7)
    }

    /// The same with the first instance's `a` set to `first`.
    fn payload_with(first: u64) -> Vec<u8> {
        let mut body = Vec::new();
        for (type_hash, size) in [(hash("Pair"), 32u32), (hash("Other"), 16)] {
            body.extend(type_hash.to_le_bytes());
            body.extend(size.to_le_bytes());
            body.extend(FILLER);
        }
        body.extend(b"pppp");
        while (body.len() + 8) % 16 != 0 {
            body.push(b'p');
        }
        // Block 1 (two instances of 16 bytes), block 2.
        body.extend(first.to_le_bytes());
        body.extend(9u32.to_le_bytes());
        body.extend(0u32.to_le_bytes());
        body.extend(((8u64 << 20) | 2).to_le_bytes());
        body.extend(0u64.to_le_bytes());
        body.extend([0u8; 8]);
        body.extend(42u64.to_le_bytes());
        let mut schema = record(hash("Pair"), 16, 2);
        schema.extend(record(hash("Other"), 16, 0));
        schema.extend(member(hash("a"), 0, kind::U64, 0));
        schema.extend(member(hash("b"), 8, kind::U32, 0));
        let mut out = section(b"PSIN", &body);
        out.extend(section(b"LSCH", &schema));
        out
    }

    #[test]
    fn a_payload_reads_its_blocks_schema_and_references() {
        let bytes = payload();
        let pso = Pso::read(&bytes).expect("a payload");
        assert_eq!(pso.blocks.len(), 2);
        let pair = pso.having(&["a", "b"]).expect("the struct");
        assert_eq!(pair.size, 16);
        let at = pso.instances(pair);
        assert_eq!(at.len(), 2);
        assert_eq!(pso.u64_at(at[0]), Some(7));
        assert_eq!(pso.u32_at(at[0] + pair.member("b").unwrap().offset), Some(9));
        let target = pso.resolve(pso.u64_at(at[1]).unwrap()).expect("a reference");
        assert_eq!(pso.u64_at(target), Some(42));
        assert_eq!(pso.resolve(3), None);
    }

    #[test]
    fn a_first_block_whose_bytes_start_like_the_filler_is_read_whole() {
        // Skipping every 'p' after the headers took the block's own
        // leading 'p' bytes (0x70) as filler and read it 16 bytes late.
        let first = u64::from_le_bytes([b'p', b'p', 1, 2, 3, 4, 5, 6]);
        let bytes = payload_with(first);
        let pso = Pso::read(&bytes).expect("a payload");
        let pair = pso.having(&["a", "b"]).expect("the struct");
        assert_eq!(pso.u64_at(pso.instances(pair)[0]), Some(first));
    }

    #[test]
    fn names_hash_one_at_a_time_with_their_case() {
        assert_ne!(hash("Normal"), hash("normal"));
        assert_eq!(hash(""), 0);
    }
}

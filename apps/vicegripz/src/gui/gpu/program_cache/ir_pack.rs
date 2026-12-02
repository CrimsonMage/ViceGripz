//! The naga IR pack's format: every program's naga IR (bincode through
//! naga's serde support), keyed by a hash of its WGSL source text. The
//! approach is the shader lab's (`6sw-shader-lab`, round 4: the user's own
//! code), for our handful of programs.
//!
//! The app's build script compiles this same file to write the pack (from
//! `sources.rs`, parsed and validated there) into the build's output; the
//! app embeds it and reads it here. An edited source changes its hash and
//! the build writes the pack again, so the IR always matches the WGSL in
//! the repository, which stays the source of truth.
//!
//! The layout (little-endian): `VGIR`, a u32 layout version, a u32 count,
//! then per program a u64 source hash, a u32 length and the IR's bytes.

use std::collections::HashMap;

const MAGIC: &[u8; 4] = b"VGIR";
const LAYOUT: u32 = 1;

/// FNV-1a, 64 bits: a hash that stays the same across builds and
/// platforms (the build script and the app must agree on it).
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The key a source's IR is kept under.
pub fn source_hash(source: &str) -> u64 {
    fnv1a(source.as_bytes())
}

/// The pack of `programs`: (source hash, IR bytes) each.
pub fn write(programs: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(12 + programs.iter().map(|(_, ir)| ir.len() + 12).sum::<usize>());
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&LAYOUT.to_le_bytes());
    bytes.extend_from_slice(&(programs.len() as u32).to_le_bytes());
    for (hash, ir) in programs {
        bytes.extend_from_slice(&hash.to_le_bytes());
        bytes.extend_from_slice(&(ir.len() as u32).to_le_bytes());
        bytes.extend_from_slice(ir);
    }
    bytes
}

/// Reads `N` bytes at `*at`, moving past them.
fn take<const N: usize>(bytes: &[u8], at: &mut usize) -> Option<[u8; N]> {
    let field = bytes.get(*at..*at + N)?.try_into().ok()?;
    *at += N;
    Some(field)
}

/// The IR of each source hash in `bytes`, borrowed from them; `None`
/// unless they are a whole pack of this layout.
pub fn read(bytes: &[u8]) -> Option<HashMap<u64, &[u8]>> {
    let mut at = 0;
    if take::<4>(bytes, &mut at)? != *MAGIC || u32::from_le_bytes(take(bytes, &mut at)?) != LAYOUT {
        return None;
    }
    let count = u32::from_le_bytes(take(bytes, &mut at)?);
    let mut programs = HashMap::new();
    for _ in 0..count {
        let hash = u64::from_le_bytes(take(bytes, &mut at)?);
        let len = u32::from_le_bytes(take(bytes, &mut at)?) as usize;
        programs.insert(hash, bytes.get(at..at + len)?);
        at += len;
    }
    (at == bytes.len()).then_some(programs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_fnv1a() {
        // The published FNV-1a 64 test values.
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn a_pack_reads_back_what_was_written() {
        let bytes = write(&[(source_hash("a"), vec![1, 2, 3]), (source_hash("b"), vec![])]);
        let programs = read(&bytes).expect("a whole pack");
        assert_eq!(programs.len(), 2);
        assert_eq!(programs.get(&source_hash("a")), Some(&&[1u8, 2, 3][..]));
        assert_eq!(programs.get(&source_hash("b")), Some(&&[][..]));
        assert_eq!(programs.get(&source_hash("c")), None);
    }

    #[test]
    fn a_cut_or_foreign_pack_is_refused() {
        let bytes = write(&[(1, vec![9; 40])]);
        assert!(read(&bytes[..bytes.len() - 1]).is_none());
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(read(&longer).is_none());
        let mut other_layout = bytes.clone();
        other_layout[4] ^= 1;
        assert!(read(&other_layout).is_none());
        assert!(read(b"").is_none());
    }
}

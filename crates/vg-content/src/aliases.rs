//! The title's texture aliases: tables in the shared archives (a payload
//! starting `EDUP`) that map a texture id a material names to the id of
//! the copy the databases keep. Textures that were the same were stored
//! once when the title was built, and the others' ids point at the one
//! kept (very often a small constant texture: a slot's default). The
//! title resolves through the same table at run time (measured: its
//! memory holds it pair for pair).
//!
//! A table: the four bytes `EDUP`, a u32 count, then that many pairs of
//! u64 ids (the alias, the id kept), ascending by alias. Measured on a
//! dump: `textures.rpf` holds one of 17,431 pairs, which resolves 92 % of
//! the material slots whose id is in no database.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::scan::{self, Kind};

/// The magic a table starts with.
const MAGIC: &[u8; 4] = b"EDUP";
/// Bytes of a table read at most (the one measured is 320 KiB).
const LIMIT: usize = 16 << 20;

/// Texture ids by the ids that alias them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Aliases(HashMap<u64, u64>);

impl Aliases {
    /// The tables of every archive of `archives` (their scan indexes under
    /// `cache`), the first table's pair kept where two name one alias. An
    /// archive that does not read gives none.
    pub fn read(cache: &Path, archives: &[PathBuf]) -> Aliases {
        let mut out = Aliases::default();
        for path in archives {
            for pairs in tables_in(cache, path) {
                for (alias, kept) in pairs {
                    out.0.entry(alias).or_insert(kept);
                }
            }
        }
        out
    }

    /// The id `id` aliases, if it is an alias.
    pub fn resolve(&self, id: u64) -> Option<u64> {
        self.0.get(&id).copied()
    }

    /// Aliases known.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether none is known.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Every table among the payloads of the archive at `path`.
fn tables_in(cache: &Path, path: &Path) -> Vec<Vec<(u64, u64)>> {
    let Ok(Some(index)) = scan::load(cache, path) else {
        return Vec::new();
    };
    let Ok(file) = crate::map::Mapped::open(path) else {
        return Vec::new();
    };
    let tagged = index.items.iter().filter(|item| item.kind == Kind::Tagged && item.head[..4] == MAGIC[..]);
    tagged.filter_map(|item| scan::read(file.bytes(), item, LIMIT).ok()).filter_map(|bytes| parse(&bytes)).collect()
}

/// The pairs of the table `bytes`, if it is one whole.
pub fn parse(bytes: &[u8]) -> Option<Vec<(u64, u64)>> {
    if bytes.get(..4)? != MAGIC {
        return None;
    }
    let count = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?) as usize;
    let pairs = bytes.get(8..8 + count.checked_mul(16)?)?;
    let id = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
    Some(pairs.chunks_exact(16).map(|pair| (id(&pair[..8]), id(&pair[8..]))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(pairs: &[(u64, u64)], trailing: usize) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend((pairs.len() as u32).to_le_bytes());
        for (alias, kept) in pairs {
            bytes.extend(alias.to_le_bytes());
            bytes.extend(kept.to_le_bytes());
        }
        bytes.extend(std::iter::repeat_n(0xee, trailing));
        bytes
    }

    #[test]
    fn a_table_gives_its_pairs_and_what_follows_them_is_left() {
        let pairs = [(0x10, 0xa0), (0x20, 0xb0)];
        assert_eq!(parse(&table(&pairs, 24)), Some(pairs.to_vec()));
    }

    #[test]
    fn a_short_or_other_payload_is_no_table() {
        let whole = table(&[(1, 2), (3, 4)], 0);
        assert_eq!(parse(&whole[..whole.len() - 1]), None);
        assert_eq!(parse(b"PDUE\0\0\0\0"), None);
        assert_eq!(parse(b"ED"), None);
    }

    #[test]
    fn an_alias_resolves_and_an_id_kept_is_no_alias() {
        let aliases = Aliases([(0x10u64, 0xa0u64)].into_iter().collect());
        assert_eq!(aliases.resolve(0x10), Some(0xa0));
        assert_eq!(aliases.resolve(0xa0), None);
    }
}

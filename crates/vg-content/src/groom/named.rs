//! Which grooms a hair drawable stands for, by the archive's own names.
//!
//! The archives' native tables (read by the owner's reader, `rpf9`, where
//! its workspace is set: `VG_RPF9_WORKSPACE`) name every member by a
//! 64-bit hash of its name. A hair drawable's grooms are members named
//! for it: the drawable's name without its ending and without `_full`,
//! then a layer word (`hairponytail_fr1_033_straight_l08_non_sb_m_nape`,
//! `..._base`, `..._ponytail`, `..._fringe`; an animal's fur drawable's
//! `..._head`, `..._body`, `..._tail`, `..._whiskers`); read off the names the
//! hashes of the drawables' own names resolve to, with every layer word
//! tried. So a drawable's style is the grooms whose members carry those
//! names: the title's own list, no guess.
//!
//! The pairs (name hash, item the member lies in) are made once per
//! archive and kept in the cache folder.

use std::collections::HashMap;
use std::path::Path;

use crate::rpf9::{self, Reader};
use crate::scan::Item;

/// The layer words a hair drawable's grooms are named with, the most
/// used first (counted over the names that resolve in the dump), then
/// those a ponytail's grooms were found to carry (the protagonist's in a
/// captured frame: eight grooms, of which the first list named two).
pub const LAYERS: [&str; 39] = [
    // A person's hair.
    "base", "hairline", "top", "main", "front", "fringe", "bun", "sides", "back", "ponytail", "nape", "crown", "side", "full", "tail", "strands", "lod1",
    "babyhair", "baseclumps", "cap", "ponytail_base", "ponytail_filler", "ponytail_tie",
    // An animal's fur (its `..._fur_<part>_<length>_<NN>` drawables).
    "head", "body", "neck", "belly", "whiskers", "paws", "ear", "ears", "legs", "arms", "feet", "mane", "hands", "beard", "wings", "rear",
];

const MAGIC: &str = "VVGROOMNAMES1";

/// The stem a drawable's grooms are named from: its name without an
/// ending (`.#dr`) and without a last `_full`.
pub fn stem(drawable: &str) -> &str {
    let name = drawable.rsplit_once(".#").map_or(drawable, |(stem, _)| stem);
    name.strip_suffix("_full").unwrap_or(name)
}

/// The name hashes the grooms of the hair drawable `drawable` would carry,
/// one per layer word, with the word.
pub fn layer_hashes(drawable: &str) -> Vec<(&'static str, u64)> {
    let stem = stem(drawable);
    LAYERS.iter().map(|&word| (word, rpf9::name_hash64(&format!("{stem}_{word}")))).collect()
}

/// Every member of `archive` with a name hash, by that hash, as the
/// item of the scan (`items`) it starts in.
fn members_by_item(archive: &rpf9::Archive, items: &[Item], out: &mut HashMap<u64, u32>) {
    for e in archive.entries() {
        if e.is_archive() {
            if let Ok(child) = archive.open_child(e.slot) {
                members_by_item(&child, items, out);
            }
            continue;
        }
        let (Some(hash), Ok(outer)) = (e.name_hash64, archive.outer_offset(e.slot)) else {
            continue;
        };
        // The item whose start lies in the member's stored bytes.
        let i = items.partition_point(|item| item.offset < outer);
        if items.get(i).is_some_and(|item| item.offset < outer + e.stored.max(1)) {
            out.insert(hash, i as u32);
        }
    }
}

/// The members of `archive` (whose scan is `items`) by name hash, from
/// the cache or read through the reader's workspace and kept; empty
/// where no workspace is set or it does not open.
pub fn named_items(cache: &Path, archive: &Path, items: &[Item]) -> HashMap<u64, u32> {
    let path = crate::cachekey::archive_file(cache, archive, "named");
    let stamp = format!("{MAGIC} {}", items.len());
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Some((head, body)) = text.split_once('\n')
        && head == stamp
    {
        return body.lines().filter_map(|l| l.split_once(' ').and_then(|(h, i)| Some((u64::from_str_radix(h, 16).ok()?, i.parse().ok()?)))).collect();
    }
    let Some(workspace) = crate::sealed::workspace() else {
        return HashMap::new();
    };
    let Ok(archive_table) = Reader::open(&workspace).and_then(|r| r.archive_at(archive)) else {
        return HashMap::new();
    };
    let mut named = HashMap::new();
    members_by_item(&archive_table, items, &mut named);
    let mut text = format!("{stamp}\n");
    for (hash, item) in &named {
        text.push_str(&format!("{hash:016x} {item}\n"));
    }
    if crate::ensure_outside_repo(&path).is_ok() {
        let partial = path.with_extension("named-new");
        if std::fs::write(&partial, text).is_ok() {
            let _ = std::fs::rename(partial, &path);
        }
    }
    named
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawables_grooms_are_its_stem_and_a_layer_word() {
        assert_eq!(stem("hairponytail_fr1_033_straight_l08_non_sb_m_full.#dr"), "hairponytail_fr1_033_straight_l08_non_sb_m");
        assert_eq!(stem("hairbob_fr1_000"), "hairbob_fr1_000");
        let named: HashMap<u64, u32> = [("hairx_fr1_000_base", 7), ("hairx_fr1_000_ponytail", 9), ("hairy_fr1_000_top", 4)].iter().map(|(n, i)| (rpf9::name_hash64(n), *i)).collect();
        let found = |d: &str| layer_hashes(d).into_iter().filter_map(|(w, h)| Some((w, *named.get(&h)?))).collect::<Vec<_>>();
        assert_eq!(found("hairx_fr1_000_full.#dr"), vec![("base", 7), ("ponytail", 9)]);
        assert!(found("hairz_fr1_000_full").is_empty());
    }
}

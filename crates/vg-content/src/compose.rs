//! Names of scenario types composed from words: the types' names are not
//! in the plain payloads (a dozen of 1,638 are), but they are made of
//! words that are, joined by underscores (`stand_smoke`,
//! `sit_ground_drink`, `lean_wall_onleft`, `animal_deer_sleep`). A name
//! is tried as a head word (the activity keywords, `activity.rs`) and one
//! to three words of a vocabulary: the words of the identifiers the plain
//! payloads hold that have a keyword among their words, by how often they
//! occur.
//!
//! A 32-bit hash is matched by chance now and then, the more often the
//! more names are tried, so a match is kept only where it fits a family:
//! one or two words always; three where the first two are kept or begin
//! two matches, and the last ends two; four where the first three are
//! kept and the last ends two. Measured on a dump: 96 types named,
//! 92,824 of 381,075 points (24.4%), against 12 types and 40,640 points
//! (10.7%) the plain payloads name; 50 of the types are animals'.
//!
//! The names are computed where the dump is and kept with the rest of the
//! dictionary in the cache; none are written into the source.

use std::collections::{HashMap, HashSet};

use crate::schema::hash_lower;

/// Words of the vocabulary tried after the head, and as the third and
/// fourth word.
const WORDS: usize = 1500;
const DEEP_WORDS: usize = 150;

/// A match: the name and its number of words after the head.
struct Match {
    name: String,
    depth: usize,
}

/// Names for the hashes of `wanted` composed of `heads` and the words of
/// `identifiers` (lower case): (hash, name) of each match kept.
pub fn names(identifiers: &[&str], heads: &[&str], wanted: &HashSet<u32>) -> Vec<(u32, String)> {
    let vocabulary = vocabulary(identifiers, heads);
    let matches = search(heads, &vocabulary, wanted);
    keep(matches)
}

/// The words of the identifiers that have a head among their words, the
/// most frequent first (letters only, 2 to 14 of them).
fn vocabulary(identifiers: &[&str], heads: &[&str]) -> Vec<String> {
    let heads: HashSet<&str> = heads.iter().copied().collect();
    let mut counts: HashMap<&str, u32> = HashMap::new();
    for id in identifiers {
        let words: Vec<&str> = id.split('_').collect();
        if !(2..=6).contains(&words.len()) || !words.iter().any(|w| heads.contains(w)) {
            continue;
        }
        for w in words.into_iter().filter(|w| (2..=14).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_lowercase())) {
            *counts.entry(w).or_default() += 1;
        }
    }
    let mut words: Vec<(&str, u32)> = counts.into_iter().collect();
    words.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    words.into_iter().map(|(w, _)| w.to_owned()).collect()
}

/// The one-at-a-time hash's running state after `bytes`.
fn step(mut h: u32, bytes: &[u8]) -> u32 {
    for &c in bytes {
        h = h.wrapping_add(u32::from(c));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h
}

/// The hash from a running state.
fn finish(mut h: u32) -> u32 {
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Threads the search runs on.
const THREADS: usize = 4;

/// Every composed name whose hash is wanted, by hash (of two, the first
/// head's and the shorter).
fn search(heads: &[&str], vocabulary: &[String], wanted: &HashSet<u32>) -> HashMap<u32, Match> {
    let words = &vocabulary[..vocabulary.len().min(WORDS)];
    let deep = &vocabulary[..vocabulary.len().min(DEEP_WORDS)];
    let parts: Vec<Vec<(u32, usize, Match)>> = std::thread::scope(|scope| {
        let chunks: Vec<_> = heads.iter().enumerate().collect::<Vec<_>>().chunks(heads.len().div_ceil(THREADS).max(1)).map(<[_]>::to_vec).collect();
        let running: Vec<_> = chunks.into_iter().map(|chunk| scope.spawn(move || chunk.into_iter().flat_map(|(order, head)| from_head(order, head, words, deep, wanted)).collect())).collect();
        running.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    let mut found: HashMap<u32, (usize, Match)> = HashMap::new();
    for (h, order, m) in parts.into_iter().flatten() {
        match found.get(&h) {
            Some((o, old)) if (*o, old.depth) <= (order, m.depth) => {}
            _ => {
                found.insert(h, (order, m));
            }
        }
    }
    found.into_iter().map(|(h, (_, m))| (h, m)).collect()
}

/// The matches of one head (its place `order` among the heads).
fn from_head(order: usize, head: &str, words: &[String], deep: &[String], wanted: &HashSet<u32>) -> Vec<(u32, usize, Match)> {
    let mut out = Vec::new();
    let mut note = |state: u32, name: &dyn Fn() -> String, depth: usize| {
        let h = finish(state);
        if wanted.contains(&h) {
            out.push((h, order, Match { name: name(), depth }));
        }
    };
    let h0 = step(0, head.as_bytes());
    note(h0, &|| head.to_owned(), 0);
    for a in words {
        let h1 = step(step(h0, b"_"), a.as_bytes());
        note(h1, &|| format!("{head}_{a}"), 1);
        for b in words {
            note(step(step(h1, b"_"), b.as_bytes()), &|| format!("{head}_{a}_{b}"), 2);
        }
    }
    for a in deep {
        let h1 = step(step(h0, b"_"), a.as_bytes());
        for b in deep {
            let h2 = step(step(h1, b"_"), b.as_bytes());
            for c in deep {
                note(step(step(h2, b"_"), c.as_bytes()), &|| format!("{head}_{a}_{b}_{c}"), 3);
            }
        }
    }
    out
}

/// The matches that fit a family (this module's rule), until no more do.
fn keep(found: HashMap<u32, Match>) -> Vec<(u32, String)> {
    let stem = |m: &Match, n: usize| m.name.split('_').take(n).collect::<Vec<_>>().join("_");
    let last = |m: &Match| m.name.rsplit('_').next().unwrap_or("").to_owned();
    let mut begins: HashMap<String, u32> = HashMap::new();
    let mut ends: HashMap<String, u32> = HashMap::new();
    for m in found.values() {
        if m.depth >= 2 {
            *begins.entry(stem(m, 2)).or_default() += 1;
        }
        if m.depth >= 1 {
            *ends.entry(last(m)).or_default() += 1;
        }
    }
    let mut kept: HashSet<String> = found.values().filter(|m| m.depth <= 1).map(|m| m.name.clone()).collect();
    loop {
        let before = kept.len();
        let fitting: Vec<String> = found
            .values()
            .filter(|m| !kept.contains(&m.name))
            .filter(|m| {
                let ends_twice = ends.get(&last(m)).is_some_and(|&n| n >= 2);
                match m.depth {
                    2 => (kept.contains(&stem(m, 2)) || begins.get(&stem(m, 2)).is_some_and(|&n| n >= 2)) && ends_twice,
                    _ => kept.contains(&stem(m, 3)) && ends_twice,
                }
            })
            .map(|m| m.name.clone())
            .collect();
        kept.extend(fitting);
        if kept.len() == before {
            break;
        }
    }
    let mut out: Vec<(u32, String)> = found.into_iter().filter(|(_, m)| kept.contains(&m.name)).map(|(h, m)| (h, m.name)).collect();
    out.sort();
    debug_assert!(out.iter().all(|(h, n)| hash_lower(n) == *h));
    out
}

/// Names of struct types by their hashes as written: `prefix` and one or
/// two words of the identifiers, capitalised (short ones also in
/// capitals), as the title names its types (`CExtensionDefDoor`). Few
/// hashes are asked about, so chance matches are rare (about one in six
/// searches of 40 types).
pub fn type_names(identifiers: &[&str], prefix: &str, wanted: &HashSet<u32>) -> Vec<(u32, String)> {
    let mut counts: HashMap<String, u32> = HashMap::new();
    for id in identifiers {
        for w in crate::activity::words(id).into_iter().filter(|w| (2..=16).contains(&w.len())) {
            *counts.entry(w).or_default() += 1;
        }
    }
    let mut words: Vec<(String, u32)> = counts.into_iter().collect();
    words.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut spelled: Vec<String> = Vec::new();
    for (w, _) in words.into_iter().take(TYPE_WORDS) {
        let mut cap = w.clone();
        cap[..1].make_ascii_uppercase();
        spelled.push(cap);
        if w.len() <= 4 {
            spelled.push(w.to_ascii_uppercase());
        }
    }
    let h0 = step(0, prefix.as_bytes());
    let mut out = Vec::new();
    for (i, a) in spelled.iter().enumerate() {
        let h1 = step(h0, a.as_bytes());
        if wanted.contains(&finish(h1)) {
            out.push((finish(h1), format!("{prefix}{a}")));
        }
        if i >= TYPE_PAIRS {
            continue;
        }
        for b in spelled.iter().take(TYPE_PAIRS) {
            let h2 = finish(step(h1, b.as_bytes()));
            if wanted.contains(&h2) {
                out.push((h2, format!("{prefix}{a}{b}")));
            }
        }
    }
    out.sort();
    out.dedup_by_key(|(h, _)| *h);
    out
}

/// Words tried in a type's name, and of them the first ones paired.
const TYPE_WORDS: usize = 30_000;
const TYPE_PAIRS: usize = 4_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_a_family_are_composed_and_a_stray_match_is_not() {
        let identifiers = ["sit_ground_anim", "sit_ledge_pose", "stand_smoke_loop", "sit_drink_clip", "sit_bench_idle", "stand_cellphone_x", "lean_wall_onleft_a", "lean_wall_onright_a", "lean_post_a", "zebra_stand"];
        let heads = ["sit", "stand", "lean"];
        let names_wanted = ["sit_ground_drink", "sit_ground_smoke", "sit_ledge_drink", "sit_ledge_smoke", "sit_bench_smoke", "stand_smoke", "lean_wall_onleft", "lean_wall_onright", "lean_post_onleft", "lean_post_onright", "lean_wall_onleft_smoke"];
        let mut wanted: HashSet<u32> = names_wanted.iter().map(|n| hash_lower(n)).collect();
        // A name of words that fit no family: matched, but not kept.
        wanted.insert(hash_lower("stand_zebra_pose"));
        let found = names(&identifiers, &heads, &wanted);
        let got: HashSet<&str> = found.iter().map(|(_, n)| n.as_str()).collect();
        for n in ["sit_ground_drink", "sit_ledge_drink", "stand_smoke", "lean_wall_onleft", "lean_wall_onright"] {
            assert!(got.contains(n), "{n} in {got:?}");
        }
        assert!(!got.contains("stand_zebra_pose"), "{got:?}");
        assert!(found.iter().all(|(h, n)| hash_lower(n) == *h));
    }

    #[test]
    fn type_names_are_composed_of_capitalised_words() {
        let identifiers = ["anim_interaction", "prop_container", "atm_use"];
        let wanted: HashSet<u32> = ["CExtensionDefAnimInteraction", "CExtensionDefATM"].iter().map(|n| crate::schema::hash(n)).collect();
        let found = type_names(&identifiers, "CExtensionDef", &wanted);
        let names: Vec<&str> = found.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"CExtensionDefAnimInteraction") && names.contains(&"CExtensionDefATM"), "{names:?}");
    }
}

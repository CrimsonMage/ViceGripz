//! Objects of the world the player may use, and why each is counted.
//!
//! The evidence, from firm to a guess:
//!
//! - **Firm, data-defined**: a door or ladder extension
//!   (`CExtensionDefDoor`, `CExtensionDefLadder`: the categories of
//!   their own), or the archetype is named in a plain XML payload whose
//!   root, list or element names a use (an interaction, a pickup, a
//!   door, a climb, ...).
//! - **A data mark, its meaning from names**: the archetype carries an
//!   extension of a type that, over the whole world, mostly objects
//!   named like usable things carry (measured at run time over the
//!   archetypes' names; the type's own name is not in the plain
//!   payloads), or it carries scenario points (characters use it); and
//!   its name says what it is (a mark alone counts for nothing: bottles
//!   and pallets carry the same types as doors).
//! - **A guess**: its name alone holds a word of the kinds below.
//!
//! Names come from the dictionary (`names.rs`); the words are generic
//! English, matched as whole words of the name (compounds such as
//! `vendingmachine` or `payphone` are words of their own), so `outdoor`
//! is no door; a name that also says it is a part, a sign or a remnant
//! of the thing (`sign`, `roll`, `wreck`, ...) is not counted.

use std::collections::HashMap;

use crate::activity::words;
use crate::marks::NAMED;
use crate::names::Names;

/// What kind of usable object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Kind {
    Machine,
    Storage,
    Washing,
    Seat,
    Opening,
    Ride,
    /// Marked by data, but its name holds none of the words.
    Other,
}

/// The kinds' words, asked in this order. A word matches a whole word
/// of the name (or its plural); compounds are words of their own.
pub const WORDS: &[(Kind, &[&str])] = &[
    (Kind::Machine, &["atm", "vending", "vendingmachine", "payphone", "phonebox", "telephone", "register", "till", "arcade", "jukebox", "gaspump", "fuelpump", "ticket", "tickets", "parkingmeter", "kiosk", "pinball", "slotmachine"]),
    (Kind::Storage, &["safe", "wardrobe", "locker", "mailbox", "postbox", "cabinet", "chest", "lockbox", "fridge", "freezer", "drawer", "drawers", "cupboard", "strongbox", "stash"]),
    (Kind::Washing, &["toilet", "shower", "sink", "bath", "bathtub", "urinal", "washbasin", "basin"]),
    (Kind::Seat, &["bench", "seat", "chair", "sofa", "couch", "stool", "armchair", "pew", "lounger", "recliner", "bed", "mattress", "hammock", "bunk"]),
    (Kind::Opening, &["door", "gate", "elevator", "lift", "hatch", "shutter", "turnstile", "escalator", "trapdoor"]),
    (Kind::Ride, &["bike", "bicycle", "bmx", "scooter", "workbench", "toolbox", "anvil"]),
];

/// Words that make a name a part, a depiction or a remnant of the thing
/// rather than the thing to use (a door's sign, a toilet's roll, a
/// bike's wreck): as a whole word, or ending a word of five letters or
/// more (`garageswitch`).
const NOT_THE_THING: &[&str] = &[
    "sign", "signs", "decal", "cable", "cables", "detail", "mesh", "clutter", "parts", "part", "shelf", "helmet", "ornament", "post", "switch", "wreck", "scrap",
    "rub", "rubbish", "brush", "roll", "basket", "hold", "holder", "brackets", "bracket", "widget", "light", "lights", "frame", "trim", "handle", "key",
    "toiletries", "toiletroll", "tap", "proxy", "lod", "occl", "shadow", "collision", "broken",
];

fn word_is(word: &str, keyword: &str) -> bool {
    word == keyword || word.strip_suffix('s').is_some_and(|w| w == keyword) || word.strip_suffix("es").is_some_and(|w| w == keyword)
}

fn not_the_thing(words: &[String]) -> bool {
    words.iter().any(|w| NOT_THE_THING.iter().any(|n| w == n || (n.len() >= 5 && w.len() > n.len() && w.ends_with(n))))
}

/// The kind a name's words say, and the word.
pub fn of_name(name: &str) -> Option<(Kind, &'static str)> {
    let words = words(name);
    if not_the_thing(&words) {
        return None;
    }
    WORDS.iter().find_map(|(kind, keywords)| keywords.iter().find(|k| words.iter().any(|w| word_is(w, k))).map(|k| (*kind, *k)))
}

/// Words of an XML root, list or element that name a use.
const XML_WORDS: &[&str] = &["interaction", "interact", "usable", "activate", "prompt", "pickup", "collectible", "shop", "vending", "atm", "door", "seat", "ladder", "garage", "lift", "elevator", "climb"];

/// Why an object is counted.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// Named in an XML payload (the reference in words).
    Xml(String),
    /// Carries an extension type (its hash) most usable-named objects
    /// carry: how many carry it, the share of them so named.
    Extension(u32, u32, f32),
    /// Carries scenario points (how many) and is named with the word.
    Points(u32, &'static str),
    /// Its name holds the word.
    Word(&'static str),
}

/// How sure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Firmness {
    Firm,
    Mark,
    Guess,
}

impl Firmness {
    pub fn text(self) -> &'static str {
        match self {
            Firmness::Firm => "firm: defined by data",
            Firmness::Mark => "a data mark, its meaning told by names",
            Firmness::Guess => "a guess: a word of its name",
        }
    }
}

/// A usable object: its kind and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Usable {
    pub kind: Kind,
    pub why: Why,
}

impl Usable {
    pub fn firmness(&self) -> Firmness {
        match self.why {
            Why::Xml(_) => Firmness::Firm,
            Why::Extension(..) | Why::Points(..) => Firmness::Mark,
            Why::Word(_) => Firmness::Guess,
        }
    }

    /// Why, in words.
    pub fn why_text(&self) -> String {
        match &self.why {
            Why::Xml(at) => format!("named in the plain XML {at}"),
            Why::Extension(t, n, share) => format!(
                "carries an extension of type {t:08x} (name not in the plain payloads), which {n} archetypes carry, {:.0}% of them named like usable objects",
                share * 100.0
            ),
            Why::Points(n, w) => format!("carries {n} scenario points (characters use it) and its name says \"{w}\""),
            Why::Word(w) => format!("its name says \"{w}\" (a keyword rule)"),
        }
    }
}

/// Extension types that mark usable objects: carried by at least
/// `MARK_CARRIERS` named archetypes, `MARK_SHARE` of them named like
/// usable things. Those named here (doors, ladders, effects, ...) are
/// left out: what they are is known.
const MARK_CARRIERS: usize = 10;
const MARK_SHARE: f32 = 0.6;

/// Per extension type that marks usable things: its carriers and the
/// share of them usable-named.
fn marks(names: &Names) -> HashMap<u32, (u32, f32)> {
    let known: Vec<u32> = NAMED.iter().map(|(n, _)| crate::schema::hash(n)).collect();
    let mut by: HashMap<u32, (u32, u32)> = HashMap::new();
    for c in &names.carried {
        let Some(name) = names.dictionary.lower(c.archetype) else {
            continue;
        };
        let usable = u32::from(of_name(name).is_some());
        for &e in c.extensions.iter().filter(|e| !known.contains(e)) {
            let entry = by.entry(e).or_default();
            entry.0 += 1;
            entry.1 += usable;
        }
    }
    by.into_iter()
        .map(|(e, (n, usable))| (e, (n, usable as f32 / n.max(1) as f32)))
        .filter(|(_, (n, share))| *n as usize >= MARK_CARRIERS && *share >= MARK_SHARE)
        .collect()
}

/// What is usable among `archetypes` (hashes of placed models).
pub fn usables(names: &Names, archetypes: impl IntoIterator<Item = u32>) -> HashMap<u32, Usable> {
    let marks = marks(names);
    let mut out = HashMap::new();
    for a in archetypes {
        if out.contains_key(&a) {
            continue;
        }
        let name = names.dictionary.lower(a);
        let word = name.and_then(of_name);
        let xml = names.references_to(a).find(|r| {
            [r.root, r.list, r.element].iter().filter_map(|h| names.dictionary.exact(*h)).any(|n| {
                let n = n.to_ascii_lowercase();
                XML_WORDS.iter().any(|w| n.contains(w))
            })
        });
        let carried = names.carried_by(a);
        let mark = carried.and_then(|c| c.extensions.iter().find_map(|e| marks.get(e).map(|m| (*e, *m))));
        let points: u32 = carried.map_or(0, |c| c.scenarios.iter().map(|s| s.1).sum());
        let found = if let Some(r) = xml {
            Some(Usable { kind: word.map_or(Kind::Other, |w| w.0), why: Why::Xml(names.reference_text(r)) })
        } else if let (Some((e, (n, share))), Some((kind, _))) = (mark, word) {
            // What the mark means is known only by the names of most
            // that carry it: alone (a bottle, a pallet that carries it)
            // it counts for nothing.
            Some(Usable { kind, why: Why::Extension(e, n, share) })
        } else {
            word.map(|(kind, w)| Usable { kind, why: if points > 0 { Why::Points(points, w) } else { Why::Word(w) } })
        };
        if let Some(u) = found {
            out.insert(a, u);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::{Carried, Collector, Reference, Source};
    use crate::schema::{hash, hash_lower};

    #[test]
    fn names_say_kinds_by_whole_words() {
        assert_eq!(of_name("prop_made_atm_01a"), Some((Kind::Machine, "atm")));
        assert_eq!(of_name("p_madeup_vendingmachine02x"), Some((Kind::Machine, "vendingmachine")));
        assert_eq!(of_name("prop_made_toiletroll_01a"), None, "a roll is no toilet");
        assert_eq!(of_name("prop_made_sign_door_01a"), None, "a sign is no door");
        assert_eq!(of_name("prop_made_door_garageswitch_01a"), None);
        assert_eq!(of_name("prop_made_bench_03b"), Some((Kind::Seat, "bench")));
        assert_eq!(of_name("prop_made_doors_l"), Some((Kind::Opening, "door")));
        assert_eq!(of_name("made_outdoor_lamp"), None, "outdoor is no door");
        assert_eq!(of_name("made_bedroom_wall"), None, "bedroom is no bed");
        assert_eq!(of_name("prop_door_locker_01"), Some((Kind::Storage, "locker")), "the first kind in order wins");
    }

    #[test]
    fn evidence_is_ranked() {
        let made = ["prop_made_bench_01", "prop_made_chair_01", "prop_made_thing_01", "prop_made_xml_01", "prop_made_plain_01"];
        let gates: Vec<String> = (0..10).map(|i| format!("prop_made_gate_{i:02}")).collect();
        let mut c = Collector::default();
        made.iter().map(|n| n.to_string()).chain(gates.iter().cloned()).for_each(|n| c.add(&n, Source::Model));
        c.add("CMadeUpInteractionList", Source::Xml);
        c.add("Item", Source::Xml);
        let mut names = Names { dictionary: c.finish(), ..Names::default() };
        let h = |n: &str| hash_lower(n);
        // An extension type that ten gate-named archetypes and the
        // "thing" carry: a mark of openings.
        for g in &gates {
            names.carried.push(Carried { archetype: h(g), extensions: vec![77], scenarios: vec![] });
        }
        names.carried.push(Carried { archetype: h("prop_made_thing_01"), extensions: vec![77], scenarios: vec![] });
        names.carried.push(Carried { archetype: h("prop_made_bench_01"), extensions: vec![5], scenarios: vec![(9, 2)] });
        names.references.push(Reference { named: h("prop_made_xml_01"), root: hash("CMadeUpInteractionList"), element: hash("Item"), list: 0 });
        names.settle();
        let found = usables(&names, made.iter().map(|n| h(n)).chain(gates.iter().map(|g| h(g))));
        let firm = |n: &str| found.get(&h(n)).map(|u| (u.kind, u.firmness()));
        assert_eq!(firm("prop_made_xml_01"), Some((Kind::Other, Firmness::Firm)));
        assert_eq!(firm("prop_made_gate_03"), Some((Kind::Opening, Firmness::Mark)));
        assert_eq!(firm("prop_made_thing_01"), None, "a mark alone counts for nothing");
        assert_eq!(firm("prop_made_bench_01"), Some((Kind::Seat, Firmness::Mark)));
        assert_eq!(firm("prop_made_chair_01"), Some((Kind::Seat, Firmness::Guess)));
        assert_eq!(firm("prop_made_plain_01"), None);
    }
}

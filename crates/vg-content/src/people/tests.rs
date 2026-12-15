use super::*;
use crate::appearance::catalogue::{Choice, Item, ItemState, ModelInfo, Outfit, Part};
use crate::schema::hash;

/// A member for the made-up payloads: (name hash, offset, type, the
/// struct type it is or holds).
type M = (u32, u32, u8, u32);

const STRUCT: u8 = 0x05;
const U32: u8 = 0x4a;
const U64: u8 = 0x4f;
const F32: u8 = 0x21;
const ELEMENT: u32 = 0x100;

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

fn reference(block: u64, offset: u64) -> u64 {
    block | offset << 20
}

/// A model set `crowd` of a vehicle and two people (profiles 11 and 12,
/// likely 1 to 3).
fn sets() -> Vec<u8> {
    let (set, record) = (hash("made_up_set"), hash("made_up_model"));
    let structs: Vec<(u32, u32, Vec<M>)> = vec![
        (set, 80, vec![(hash("Name"), 8, U32, 0), (ELEMENT, 0, STRUCT, record), (hash("Models"), 16, ARRAY_16, 0)]),
        (record, 72, vec![(hash("Name"), 0, U64, 0), (hash("Probability"), 16, F32, 0), (PROFILE_ID, 32, U32, 0)]),
    ];
    let mut s = vec![0u8; 80];
    put(&mut s, 8, &hash("crowd").to_le_bytes());
    put(&mut s, 16, &reference(2, 0).to_le_bytes());
    put(&mut s, 24, &3u16.to_le_bytes());
    let mut models = vec![0u8; 3 * 72];
    put(&mut models, 0, &5u64.to_le_bytes());
    for (k, (profile, probability)) in [(11u32, 0.25f32), (12, 0.75)].into_iter().enumerate() {
        let at = 72 * (k + 1);
        put(&mut models, at + 16, &probability.to_le_bytes());
        put(&mut models, at + 32, &profile.to_le_bytes());
    }
    crate::pso::synthetic_of(&structs, &[(set, s), (record, models)])
}

/// A map of one profile (id 21, model asset key 0xabc, outfit `blue`
/// allowed) in a group of 16 slots.
fn profiles() -> Vec<u8> {
    let (owner, entry) = (hash("made_up_profiles"), hash("made_up_entry"));
    let structs: Vec<(u32, u32, Vec<M>)> = vec![
        (owner, 16, vec![(ELEMENT, 0, U32, 0), (ELEMENT, 0, STRUCT, PROFILE), (hash("Profiles"), 0, kind::HASH_MAP, 1 << 16)]),
        (entry, 304, vec![(hash("Key"), 0, U32, 0), (hash("Item"), 8, STRUCT, PROFILE)]),
        (PROFILE, 296, vec![(hash("Model"), 0, U64, 0), (ELEMENT, 0, U32, 0), (OUTFITS, 16, kind::ARRAY, 0)]),
    ];
    let mut o = vec![0u8; 16];
    put(&mut o, 0, &1u32.to_le_bytes());
    put(&mut o, 4, &1u32.to_le_bytes());
    put(&mut o, 8, &reference(2, 0).to_le_bytes());
    let mut group = vec![0x80u8; 16];
    group.extend(vec![0u8; 16 * 304]);
    group[0] = 0x05;
    let slot = 16;
    put(&mut group, slot, &21u32.to_le_bytes());
    put(&mut group, slot + 8, &0xabcu64.to_le_bytes());
    put(&mut group, slot + 8 + 16, &1u32.to_le_bytes());
    put(&mut group, slot + 8 + 20, &1u32.to_le_bytes());
    put(&mut group, slot + 8 + 24, &reference(3, 0).to_le_bytes());
    let allowed = hash("blue").to_le_bytes().to_vec();
    crate::pso::synthetic_of(&structs, &[(owner, o), (0x101, group), (U32 as u32, allowed)])
}

#[test]
fn a_sets_people_are_its_profiles_and_its_vehicles_are_not() {
    let mut people = People::default();
    people.add(&sets());
    let crowd = &people.sets[&hash("crowd")];
    assert_eq!(crowd, &[SetPerson { profile: 11, probability: 0.25 }, SetPerson { profile: 12, probability: 0.75 }]);
    assert_eq!(pick(crowd, 0).map(|p| p.profile), Some(11));
    assert_eq!(pick(crowd, u32::MAX / 2).map(|p| p.profile), Some(12));
}

#[test]
fn profiles_are_read_from_their_map() {
    let mut people = People::default();
    people.add(&profiles());
    assert_eq!(people.profiles.get(&21), Some(&Profile { model: 0xabc, outfits: vec![hash("blue")] }));
    assert_eq!(people.profiles.len(), 1);
}

fn outfit(key: u32, head: u32) -> Outfit {
    Outfit { key, parent: 0, properties: Vec::new(), weights: Vec::new(), parts: vec![Part { key: head, state: 0 }], second_key: 0, scale: 1.0 }
}

fn head_item(key: u32, name: &str) -> Item {
    let state = ItemState { key: 0, word_4: 0, drawable: 0, albedo: 0, normal: 0, material: 0, word_64: 0, properties: Vec::new() };
    let properties = vec![(HEAD_NAME, vec![crate::schema::hash_lower(name)])];
    Item { key, parent: 0, states: vec![state], category: HEADS, word_28: 0, bytes_32: [0; 4], word_36: 0, properties, weights: Vec::new() }
}

#[test]
fn a_person_wears_an_allowed_outfit_and_is_the_character_its_head_names() {
    let mut people = People::default();
    people.add(&profiles());
    let model = hash("made_up_ped");
    let mut catalogue = Catalogue::default();
    catalogue.models.insert(model, ModelInfo { asset: 0xabc, name: model, body: 0 });
    let choice = |name: &str, outfit: u32| Choice { name: hash(name), outfit, words: Vec::new(), flag: 0, scale: 1.0 };
    catalogue.choices.insert(model, vec![choice("red", 1), choice("blue", 2)]);
    catalogue.outfits.insert(1, outfit(1, 10));
    catalogue.outfits.insert(2, outfit(2, 20));
    catalogue.items.insert(10, head_item(10, "head_fr1_000_m_full"));
    catalogue.items.insert(20, head_item(20, "cs_someone_head_mr1_000_m_full"));
    let mut names = crate::names::Collector::default();
    names.add("head_fr1_000_m_full", crate::names::Source::Xml);
    names.add("cs_someone_head_mr1_000_m_full", crate::names::Source::Xml);
    let dictionary = names.finish();
    let models = ModelsByAsset::of(&catalogue);
    // Only `blue` is allowed: every roll dresses the named character.
    for roll in [0, 1, 7] {
        let person = people.dress(21, roll, &catalogue, &models, &dictionary).unwrap();
        assert_eq!((person.outfit, person.character()), (2, "cs_someone mr1".to_owned()));
    }
    assert_eq!(people.dress(99, 0, &catalogue, &models, &dictionary), None);
}

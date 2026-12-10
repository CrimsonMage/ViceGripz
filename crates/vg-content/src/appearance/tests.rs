//! The appearance readers on made-up payloads and directories.

use super::catalogue::{self, Catalogue};
use super::library::{self, Library};
use super::records::{self, Directory};
use super::worn::{Appearance, property};

/// A record's bytes, written field by field.
struct Record(Vec<u8>);

impl Record {
    fn new(size: usize) -> Record {
        Record(vec![0; size])
    }

    fn u8(mut self, at: usize, v: u8) -> Record {
        self.0[at] = v;
        self
    }

    fn u32(mut self, at: usize, v: u32) -> Record {
        self.0[at..at + 4].copy_from_slice(&v.to_le_bytes());
        self
    }

    fn u64(mut self, at: usize, v: u64) -> Record {
        self.0[at..at + 8].copy_from_slice(&v.to_le_bytes());
        self
    }

    fn f32(self, at: usize, v: f32) -> Record {
        self.u32(at, v.to_bits())
    }

    /// An array (or a payload list): count at +0, reference at +8.
    fn array(self, at: usize, count: u32, block: u64, offset: u64) -> Record {
        self.u32(at, count).u64(at + 8, reference(block, offset))
    }

    /// A small map: reference at +8, u16 count at +16.
    fn small_map(mut self, at: usize, count: u16, block: u64, offset: u64) -> Record {
        self = self.u64(at + 8, reference(block, offset));
        self.0[at + 16..at + 18].copy_from_slice(&count.to_le_bytes());
        self
    }
}

fn reference(block: u64, offset: u64) -> u64 {
    (offset << 20) | block
}

/// A plain payload of these struct types and blocks (in order, numbered
/// from 1).
fn payload(structs: &[(u32, u32)], blocks: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut body = b"PSIN\0\0\0\0".to_vec();
    for (kind, bytes) in blocks {
        body.extend(kind.to_le_bytes());
        body.extend((bytes.len() as u32).to_le_bytes());
        body.extend([0xaa; 8]);
    }
    body.push(b'p');
    for (_, bytes) in blocks {
        while !body.len().is_multiple_of(16) {
            body.push(b'p');
        }
        body.extend(bytes);
    }
    let size = body.len() as u32;
    body[4..8].copy_from_slice(&size.to_be_bytes());
    let mut schema = Vec::new();
    for (name, size) in structs {
        for w in [*name, 0, 0, 0] {
            schema.extend(w.to_le_bytes());
        }
        schema.extend([0xaa; 8]);
        schema.extend(size.to_le_bytes());
        schema.extend([0u8; 4]);
    }
    body.extend(b"LSCH");
    body.extend(((schema.len() + 8) as u32).to_be_bytes());
    body.extend(schema);
    body
}

const PROPERTY_A: u32 = 0x1111;
const PROPERTY_B: u32 = 0x2222;

/// A property pair: name, then an array of `count` values at `offset`
/// of block `block`.
fn pair(name: u32, count: u32, block: u64, offset: u64) -> Vec<u8> {
    Record::new(24).u32(0, name).array(8, count, block, offset).0
}

/// Blocks: 1 outfits (two), 2 items (two), 3 states (one), 4 parts, 5
/// property pairs, 6 values.
fn catalogue_blocks() -> Vec<(u32, Vec<u8>)> {
    // Outfit 0x10: a property, parts item 0x20 (state 0x31) and outfit 0x11.
    let outer = Record::new(80).u32(0, 0x10).small_map(8, 1, 5, 0).array(56, 2, 4, 0).f32(76, 1.0);
    // Outfit 0x11: property A again with a new value, and an unknown part.
    let inner = Record::new(80).u32(0, 0x11).small_map(8, 1, 5, 24).array(56, 1, 4, 16);
    // Item 0x20 (parent 0x21, no states), item 0x21 (category, a state, property B).
    let child = Record::new(88).u32(0, 0x20).u32(4, 0x21);
    let parent = Record::new(88).u32(0, 0x21).array(8, 1, 3, 0).u32(24, 0xca7).small_map(40, 1, 5, 48);
    let state = Record::new(184).u32(0, 0x31).u64(8, 0xd0d0).u64(16, 0xa1b0);
    let parts = [0x20u32, 0x31, 0x11, 0, 0x99, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
    let pairs = [pair(PROPERTY_A, 1, 6, 0), pair(PROPERTY_A, 2, 6, 0), pair(PROPERTY_B, 1, 6, 8)].concat();
    let values = [7u32, 8, 9].iter().flat_map(|w| w.to_le_bytes()).collect();
    vec![
        (catalogue::OUTFIT, [outer.0, inner.0].concat()),
        (catalogue::ITEM, [child.0, parent.0].concat()),
        (0x37e5_2277, state.0),
        (0x67e5_4cb2, parts),
        (0x100, pairs),
        (0x4a, values),
    ]
}

fn catalogue_structs() -> Vec<(u32, u32)> {
    vec![(catalogue::OUTFIT, 80), (catalogue::ITEM, 88), (0x37e5_2277, 184), (0x100, 24)]
}

#[test]
fn an_outfit_walks_its_parts_items_and_parents_into_its_bag() {
    let bytes = payload(&catalogue_structs(), &catalogue_blocks());
    let pso = vg_game::pso::Pso::read(&bytes).unwrap();
    let mut catalogue = Catalogue::default();
    catalogue.add(&pso);
    assert_eq!(catalogue.counts(), [0, 0, 2, 2]);
    let outfit = &catalogue.outfits[&0x10];
    assert_eq!(outfit.parts.len(), 2);
    assert_eq!(outfit.scale, 1.0);
    let bag = catalogue.bag(0x10);
    assert_eq!(bag.outfits, vec![0x10, 0x11]);
    // A from the outer outfit (7) then the inner one's new value (8); B
    // from the item's parent.
    assert_eq!(bag.values(PROPERTY_A), &[7, 8]);
    assert_eq!(bag.first(PROPERTY_B), Some(9));
    // The item worn takes its parent's category and state.
    assert_eq!(bag.worn.len(), 1);
    assert_eq!(bag.worn[0].category, 0xca7);
    assert_eq!(bag.worn[0].state.as_ref().map(|s| (s.drawable, s.albedo)), Some((0xd0d0, 0xa1b0)));
    assert_eq!(bag.drawables().collect::<Vec<_>>(), vec![0xd0d0]);
    assert_eq!(bag.unknown, vec![0x99]);
    // The state's textures are the drawable's, as the title draws it.
    let worn = catalogue.appearance(0x10, &Library::default());
    assert_eq!(worn.textures_of(0xd0d0).map(|t| (t.albedo, t.normal)), Some((0xa1b0, 0)));
    assert_eq!(worn.textures_of(0xd0d1), None);
}

#[test]
fn a_directory_holds_the_same_records() {
    let blocks = catalogue_blocks();
    let structs: Vec<(u32, u32, Vec<(u32, u32, u8)>)> = catalogue_structs().into_iter().map(|(n, s)| (n, s, Vec::new())).collect();
    let system = crate::schema::synthetic_directory(&structs, &blocks);
    let directory = Directory::read(&system).unwrap();
    assert!(directory.describes(catalogue::OUTFIT));
    let mut catalogue = Catalogue::default();
    catalogue.add(&directory);
    assert_eq!(catalogue.counts(), [0, 0, 2, 2]);
    assert_eq!(catalogue.bag(0x10).values(PROPERTY_A), &[7, 8]);
}

#[test]
fn a_record_of_another_size_is_passed_by() {
    let mut structs = catalogue_structs();
    structs[0].1 = 96;
    let bytes = payload(&structs, &catalogue_blocks());
    let pso = vg_game::pso::Pso::read(&bytes).unwrap();
    assert!(records::instances(&pso, catalogue::OUTFIT, catalogue::OUTFIT_SIZE).is_empty());
}

#[test]
fn a_models_choices_offer_the_outfits_the_catalogue_holds() {
    // Entry: model 0xabc, two choices; the second's outfit is known.
    let entry = Record::new(24).u32(0, 0xabc).array(8, 2, 2, 0).0;
    let first = Record::new(32).u32(0, 1).u32(4, 0x777).u8(24, 1).0;
    let second = Record::new(32).u32(0, 2).u32(4, 0x10).f32(28, 0.5).0;
    let mut blocks = vec![(0x100, entry), (catalogue::CHOICE, [first, second].concat())];
    let mut structs = vec![(0x100, 24), (catalogue::CHOICE, 32)];
    let info = Record::new(384).u64(0, 0x5151).u32(8, 0xabc).u64(16, 0xb0d1).0;
    blocks.push((catalogue::MODEL_INFO, info));
    structs.push((catalogue::MODEL_INFO, 384));
    let bytes = payload(&structs, &blocks);
    let pso = vg_game::pso::Pso::read(&bytes).unwrap();
    let mut catalogue = Catalogue::default();
    catalogue.add(&pso);
    assert_eq!(catalogue.choices[&0xabc].len(), 2);
    assert_eq!(catalogue.choices[&0xabc][0].flag, 1);
    assert_eq!(catalogue.models[&0xabc].body, 0xb0d1);
    catalogue.outfits.insert(0x10, catalogue::Outfit { key: 0x10, parent: 0, properties: Vec::new(), weights: Vec::new(), parts: Vec::new(), second_key: 0, scale: 0.0 });
    let offered = catalogue.offered(0xabc);
    assert_eq!(offered.len(), 1);
    assert_eq!((offered[0].choice, offered[0].outfit), (1, 0x10));
}

/// A library payload: a skin tone and its base, a layer preset of one
/// entry, a bedding and its layer, an eye preset, a hair colour.
fn library_payload() -> Vec<u8> {
    let tone = Record::new(80).u32(0, 0x172).f32(16, 0.5).f32(20, 0.25).f32(24, 0.125).u32(32, 0x71).0;
    let base = Record::new(176).u32(0, 0x71).f32(16, 0.4).0;
    let preset = Record::new(88).array(56, 1, 4, 0).u32(72, 0x80).u8(80, 2).0;
    let entry = Record::new(128).u32(0, 0xff94_5f9d).u64(24, 0xbeef).u8(32, 1).u32(104, 0x81).f32(108, 0.75).u8(116, 19).u8(117, 1).0;
    let bedding = Record::new(256).u32(0, 0x90).u32(8, 0x91).0;
    let layer = Record::new(120).u32(0, 0x91).u64(8, 0xaaaa).u64(40, 0xcccc).f32(92, 4.0).0;
    let eye = Record::new(176).u32(0, 0xe1).u32(8, 0xff56_1e78).u64(32, 0x1515).0;
    let colour = Record::new(72).u32(0, 0xc0).u32(4, 0xff01_0101).0;
    let blocks = vec![
        (library::SKIN_TONE.0, tone),
        (library::BASE_TONE.0, base),
        (library::LAYER_PRESET.0, preset),
        (0x9b5a_0392, entry),
        (library::BEDDING.0, bedding),
        (library::BEDDING_LAYER.0, layer),
        (library::EYE_PRESET.0, eye),
        (library::HAIR_COLOUR.0, colour),
    ];
    let structs: Vec<(u32, u32)> = [library::SKIN_TONE, library::BASE_TONE, library::LAYER_PRESET, library::BEDDING, library::BEDDING_LAYER, library::EYE_PRESET, library::HAIR_COLOUR].iter().map(|&(n, s)| (n, s as u32)).collect();
    payload(&structs, &blocks)
}

#[test]
fn the_library_reads_its_records_by_name() {
    let bytes = library_payload();
    let pso = vg_game::pso::Pso::read(&bytes).unwrap();
    let library = Library::read(&pso);
    assert_eq!(library.skin_tones[&0x172].colour, [0.5, 0.25, 0.125]);
    assert_eq!(library.skin_tones[&0x172].base, 0x71);
    let preset = &library.layer_presets[&0x80];
    assert_eq!(preset.category, 2);
    assert_eq!(preset.entries.len(), 1);
    assert_eq!((preset.entries[0].texture.named(), preset.entries[0].mask, preset.entries[0].layer_type), (Some(0xbeef), 0x81, 19));
    assert_eq!(library.beddings[&0x90].slots[0].layer, 0x91);
    assert_eq!(library.bedding_layers[&0x91].textures[2].id, 0xcccc);
    assert_eq!(library.bedding_layers[&0x91].uv_scale, 4.0);
    assert_eq!(library.eye_presets[&0xe1].iris.id, 0x1515);
    assert_eq!(library.hair_colours[&0xc0].colours[0], 0xff01_0101);
}

#[test]
fn a_bag_joins_into_the_library() {
    let bytes = library_payload();
    let pso = vg_game::pso::Pso::read(&bytes).unwrap();
    let library = Library::read(&pso);
    let bag = super::Bag {
        properties: vec![
            (property::SKIN_TONE_PRESET, vec![0x172]),
            (property::SKIN_LAYER_PRESET, vec![0x80, 0x82]),
            (property::EYE_LEFT_PRESET, vec![0xe1]),
            (property::HAIR_BEDDING, vec![0x90]),
            (property::HAIR_COLOUR_SET, vec![0xc0]),
        ],
        weights: vec![(property::SKIN_LAYER_WEIGHTS, vec![60, 40, 100, 0])],
        outfits: vec![0x10],
        ..super::Bag::default()
    };
    let worn = Appearance::of(&bag, &library);
    assert_eq!(worn.outfit, 0x10);
    assert_eq!(worn.base_tone.as_ref().map(|b| b.name), Some(0x71));
    assert_eq!(worn.layers.iter().map(|l| (l.found, l.weight)).collect::<Vec<_>>(), vec![(true, Some(0.6)), (false, Some(1.0))]);
    assert!(worn.eyes[0].is_some() && worn.eyes[1].is_none());
    assert_eq!(worn.bedding_layers.len(), 1);
    assert_eq!(worn.hair_colour.as_ref().map(|c| c.name), Some(0xc0));
    assert_eq!(worn.hops(), [true, false, false, true, true]);
}

#[test]
fn the_hair_takes_the_hair_items_colour_set() {
    let bytes = library_payload();
    let library = Library::read(&vg_game::pso::Pso::read(&bytes).unwrap());
    let worn = |category: u32, set: u32| super::bag::Worn { item: set, category, state: None, properties: vec![(property::HAIR_COLOUR_SET, vec![set])] };
    // The brows' item is met first: its set is the bag's first, not the hair's.
    let bag = super::Bag {
        properties: vec![(property::HAIR_COLOUR_SET, vec![0xb0, 0xc0])],
        worn: vec![worn(super::worn::category::BROWS, 0xb0), worn(super::worn::category::HAIR, 0xc0)],
        ..super::Bag::default()
    };
    let appearance = Appearance::of(&bag, &library);
    assert_eq!(appearance.hair_colour_set, Some(0xc0));
    assert_eq!(appearance.brows_colour_set, Some(0xb0));
    // No hair item: the bag's first.
    let bare = super::Bag { worn: Vec::new(), ..bag };
    assert_eq!(Appearance::of(&bare, &library).hair_colour_set, Some(0xb0));
}

#[test]
fn the_library_is_told_by_its_block_table() {
    let mut head = b"PSIN\0\0\0\0".to_vec();
    for kind in [0x1234u32, library::ROOT] {
        head.extend(kind.to_le_bytes());
        head.extend(16u32.to_le_bytes());
        head.extend([0xaa; 8]);
    }
    let items = [crate::scan::Item { offset: 0, size: head.len() as u64, unpacked: 1 << 20, count: 0, kind: crate::scan::Kind::Tagged, packed: false, head: head[..8].try_into().unwrap() }];
    // The head lists the root; the payload is not whole, so nothing reads.
    assert!(Library::find(&head, &items).is_empty());
    assert!(Library::find(b"PSIN\0\0\0\x08", &items[..0]).is_empty());
}

/// The appearance on a dump (`VG_DUMP`).
#[test]
#[ignore = "reads the user's dump"]
fn the_appearance_reads_on_a_dump() {
    dump::check();
}

/// The skin materials' texture slots on a dump (`VG_DUMP`).
#[test]
#[ignore = "reads the user's dump"]
fn the_skin_textures_resolve_on_a_dump() {
    dump::skin_check();
}

mod dump;

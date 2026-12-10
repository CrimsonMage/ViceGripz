//! Tests of where the world places effects, on made-up directories and
//! payloads, and one on a dump.

use super::entity_info::{self, AMBIENT_ENTRY, ROOT};
use super::extension::{self, INSTANCE_TYPE, PARTICLE_EFFECT_TYPE, ParticleEffectExtension, fx_type};
use super::extension_pass::{Found, ParticleExtensions};
use super::placed::{Source, ambient_in_region};
use crate::schema::{hash, kind, synthetic_directory_of};
use crate::world::{Index, Placement, World};

/// A reference to `block` (counted from 1) at `offset` in it.
fn reference(block: u64, offset: u64) -> u64 {
    block | offset << 20
}

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

fn put_floats(bytes: &mut [u8], at: usize, values: &[f32]) {
    for (k, v) in values.iter().enumerate() {
        put(bytes, at + 4 * k, &v.to_le_bytes());
    }
}

/// An array member's bytes at `at`: a reference and a count.
fn put_array(bytes: &mut [u8], at: usize, to: u64, count: u16) {
    put(bytes, at, &to.to_le_bytes());
    put(bytes, at + 8, &count.to_le_bytes());
    put(bytes, at + 10, &count.to_le_bytes());
}

const HALF_TURN_COS: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// A container type (as 89ae90e2 on the dump: an inline array of records).
const CONTAINER: u32 = 0x89ae_90e2;

/// A particle effect extension's 160 bytes at the measured offsets.
fn record(fx_name: u32, fx_type: i32, offset: [f32; 3], instances: Option<u64>) -> Vec<u8> {
    let mut r = vec![0u8; 160];
    put(&mut r, 8, &0x5eed_u32.to_le_bytes());
    put_floats(&mut r, 16, &offset);
    put_floats(&mut r, 32, &[0.0, 0.0, HALF_TURN_COS, HALF_TURN_COS]);
    for (at, word) in [(48, fx_name), (52, fx_type as u32), (56, 0), (64, 90), (68, 0x401), (72, 0xff16_006c), (76, 0x77), (80, 0x6bbc), (92, 0x8579)] {
        put(&mut r, at, &word.to_le_bytes());
    }
    put_floats(&mut r, 60, &[1.5]);
    if let Some(to) = instances {
        put_array(&mut r, 112, to, 2);
    }
    put_array(&mut r, 128, reference(1, 0), 3);
    r
}

/// A directory of an archetype whose extensions are a container of two
/// records (ambient with two instances, and destroy) and one record
/// referenced directly.
fn directory() -> Vec<u8> {
    let named = |name: &str, offset: u32, of_kind: u8| (hash(name), offset, of_kind, 0, 0);
    let unnamed = |name: u32, offset: u32, of_kind: u8, element: u16, of: u32| (name, offset, of_kind, element, of);
    let structs = vec![
        (hash("CBaseArchetypeDef"), 0x20, vec![named("name", 0, kind::NAME), unnamed(0x100, 0, kind::POINTER, 0, 0), unnamed(hash("extensions"), 0x10, kind::ARRAY, 1, 0)]),
        (CONTAINER, 48, vec![named("name", 8, kind::NAME), named("offsetPosition", 16, kind::VEC3_PADDED), unnamed(0x100, 0, kind::STRUCT, 0, PARTICLE_EFFECT_TYPE), unnamed(0x69df_c05e, 32, kind::ARRAY, 2, 0)]),
        (
            PARTICLE_EFFECT_TYPE,
            160,
            vec![
                named("name", 8, kind::NAME),
                named("offsetPosition", 16, kind::VEC3_PADDED),
                named("offsetRotation", 32, kind::QUATERNION),
                named("fxName", 48, kind::NAME),
                named("fxType", 52, kind::I32),
                named("boneTag", 56, kind::I32),
                named("scale", 60, kind::F32),
                named("probability", 64, kind::I32),
                named("flags", 68, kind::I32),
                named("color", 72, kind::U32),
                named("guid", 76, kind::NAME),
                unnamed(0x100, 0, kind::STRUCT, 0, INSTANCE_TYPE),
                unnamed(0x01e4_b6bd, 112, kind::ARRAY, 11, 0),
                unnamed(0x100, 0, kind::U8, 0, 0),
                unnamed(0x1d52_7bcb, 128, kind::ARRAY, 13, 0),
            ],
        ),
        (INSTANCE_TYPE, 64, vec![named("offsetPosition", 0, kind::VEC3_PADDED), named("offsetRotation", 16, kind::QUATERNION), named("scale", 40, kind::F32), named("color", 44, kind::U32)]),
    ];
    let mut archetype = vec![0u8; 0x20];
    put(&mut archetype, 0, &0xa1_u32.to_le_bytes());
    put_array(&mut archetype, 0x10, reference(2, 0), 2);
    let references = [reference(3, 0).to_le_bytes(), reference(5, 0).to_le_bytes()].concat();
    let mut container = vec![0u8; 48];
    put_array(&mut container, 32, reference(4, 0), 2);
    let held = [record(0x111, fx_type::AMBIENT, [1.0, 2.0, 3.0], Some(reference(6, 0))), record(0x222, fx_type::DESTROY, [0.0; 3], None)].concat();
    let direct = record(0x333, fx_type::AMBIENT, [0.0, 0.0, 0.5], None);
    let mut instances = vec![0u8; 128];
    for (n, (offset, colour)) in [([1.0f32, 2.0, 3.0], 0xffff_ffffu32), ([0.0, 0.0, 0.2], 0xff80_8080)].iter().enumerate() {
        put_floats(&mut instances, 64 * n, offset);
        put_floats(&mut instances, 64 * n + 16, &[0.0, 0.0, 0.0, 1.0]);
        put_floats(&mut instances, 64 * n + 40, &[0.5 + n as f32]);
        put(&mut instances, 64 * n + 44, &colour.to_le_bytes());
    }
    let blocks = [
        (hash("CBaseArchetypeDef"), archetype),
        (0x07, references),
        (CONTAINER, container),
        (PARTICLE_EFFECT_TYPE, held),
        (PARTICLE_EFFECT_TYPE, direct),
        (INSTANCE_TYPE, instances),
    ];
    synthetic_directory_of(&structs, &blocks)
}

#[test]
fn an_archetype_carries_its_records_through_a_container_and_directly() {
    let bytes = directory();
    assert_eq!(extension::describes_particle_effects(&bytes), Some(true));
    let found = extension::of_directory(&bytes);
    assert!(found.entities.is_empty() && found.interior.is_empty());
    let names: Vec<(u32, u32, i32)> = found.archetypes.iter().map(|(a, r)| (*a, r.fx_name, r.fx_type)).collect();
    assert_eq!(names, [(0xa1, 0x111, 0), (0xa1, 0x222, 4), (0xa1, 0x333, 0)]);
    let first = &found.archetypes[0].1;
    assert_eq!((first.name, first.offset_position, first.offset_rotation[3]), (0x5eed, [1.0, 2.0, 3.0], HALF_TURN_COS));
    assert_eq!((first.scale, first.probability, first.flags, first.color, first.guid), (1.5, 90, 0x401, 0xff16_006c, 0x77));
    assert_eq!((first.unknown[0], first.unknown[3], first.other_arrays[1]), (0x6bbc, 0x8579, 3));
    assert!(first.is_ambient() && !found.archetypes[1].1.is_ambient());
    assert_eq!(first.instances.len(), 2);
    let instance = first.instances[1];
    assert_eq!((instance.offset_position, instance.scale, instance.color), ([0.0, 0.0, 0.2], 1.5, 0xff80_8080));
    assert!(found.archetypes[2].1.instances.is_empty());
}

/// A made-up entity effect info: an ambient map of two entries (one with
/// two evolutions) and a collision map of one.
fn entity_info_payload() -> Vec<u8> {
    let collision_entry = 0x141f_4737;
    let evolution = 0xc2c6_1377;
    let m = |name: &str, offset: u32, of_kind: u8| (hash(name), offset, of_kind, 0);
    let h = |name: u32, offset: u32, of_kind: u8| (name, offset, of_kind, 0);
    let structs = vec![
        (ROOT, 48, vec![h(0x100, 0, 0x4a), h(0x100, 8, 0x07), h(0x11c5_d2b2, 0, 0x71), h(0x100, 0, 0x4a), h(0x100, 8, 0x07), h(0xd71e_f34b, 24, 0x71)]),
        (
            AMBIENT_ENTRY,
            312,
            vec![
                m("ptFxAssetName", 0, 0x4a),
                m("ptFxHashName", 4, 0x4a),
                h(0x07a4_ae8f, 8, 0x4a),
                m("minWindSpeed", 20, 0x21),
                h(0x0d3b_315a, 32, 0x52),
                h(0xc93a_00b0, 136, 0x21),
                h(0x7f97_a600, 160, 0x21),
                h(0x1659_5c89, 164, 0x21),
                h(0x0548_2bcb, 168, 0x21),
                h(0x6ab6_7f72, 172, 0x21),
            ],
        ),
        (collision_entry, 128, vec![m("ptFxAssetName", 0, 0x4a), m("ptFxHashName", 4, 0x4a)]),
        (evolution, 12, vec![m("evoName", 0, 0x4a), h(0x109d_7d5e, 4, 0x21), h(0xdc85_574f, 8, 0x11)]),
    ];
    let mut root = vec![0u8; 48];
    for (at, block, count) in [(0, 2, 2u16), (24, 3, 1)] {
        put(&mut root, at + 8, &reference(block, 0).to_le_bytes());
        put(&mut root, at + 16, &count.to_le_bytes());
    }
    let mut pairs = vec![0u8; 32];
    for (n, key) in [0xaaa_u32, 0xbbb].iter().enumerate() {
        put(&mut pairs, 16 * n, &key.to_le_bytes());
        put(&mut pairs, 16 * n + 8, &reference(4, 312 * n as u64).to_le_bytes());
    }
    let mut collision_pairs = vec![0u8; 16];
    put(&mut collision_pairs, 0, &0xccc_u32.to_le_bytes());
    put(&mut collision_pairs, 8, &reference(5, 0).to_le_bytes());
    let mut ambient = vec![0u8; 624];
    for (n, (effect, distance, hours)) in [(0xe1_u32, 15.0f32, [19.0f32, 20.0, 5.0, 6.0]), (0xe2, 100.0, [0.0; 4])].iter().enumerate() {
        let at = 312 * n;
        put(&mut ambient, at, &0xa55e7_u32.to_le_bytes());
        put(&mut ambient, at + 4, &effect.to_le_bytes());
        put_floats(&mut ambient, at + 20, &[1.0]);
        put_floats(&mut ambient, at + 136, &[*distance]);
        put_floats(&mut ambient, at + 160, hours);
    }
    put_array(&mut ambient, 32, reference(6, 0), 2);
    let mut collision = vec![0u8; 128];
    put(&mut collision, 4, &0xe3_u32.to_le_bytes());
    let mut evolutions = vec![0u8; 24];
    put(&mut evolutions, 0, &0xe0_u32.to_le_bytes());
    put_floats(&mut evolutions, 4, &[0.75]);
    evolutions[8] = 1;
    let blocks = [(ROOT, root), (0x100, pairs), (0x100, collision_pairs), (AMBIENT_ENTRY, ambient), (collision_entry, collision), (evolution, evolutions)];
    crate::pso::synthetic_of(&structs, &blocks)
}

#[test]
fn the_entity_effect_info_maps_keys_to_effects_with_their_distances_and_hours() {
    let info = entity_info::read(&entity_info_payload()).expect("reads");
    assert_eq!(info.maps.len(), 2);
    assert_eq!(info.ambient.len(), 2);
    let moths = info.ambient(0xaaa).expect("first entry");
    assert_eq!((moths.entry.pt_fx_asset_name, moths.entry.pt_fx_hash_name, moths.entry.second_effect), (0xa55e7, 0xe1, 0));
    assert_eq!((moths.min_wind_speed, moths.culling_distance, moths.fade_hours), (1.0, 15.0, [19.0, 20.0, 5.0, 6.0]));
    assert_eq!(moths.evolutions[0].len(), 2);
    assert_eq!((moths.evolutions[0][0].name, moths.evolutions[0][0].value, moths.evolutions[0][0].flag), (0xe0, 0.75, 1));
    assert_eq!(moths.raw.len(), 312);
    assert_eq!(info.ambient(0xbbb).map(|a| a.culling_distance), Some(100.0));
    assert_eq!(info.entry(fx_type::COLLISION, 0xccc).map(|e| e.pt_fx_hash_name), Some(0xe3));
    assert!(info.ambient(0xccc).is_none());
    assert!(entity_info::read(&crate::pso::synthetic_of(&[], &[])).is_none());
}

fn placement(position: [f32; 3], rotation: [f32; 4], scale: [f32; 2], model: u32) -> Placement {
    Placement {
        position,
        rotation,
        scale,
        model,
        flags: 0,
        distance: 100.0,
        level: 0,
        item: 0,
        ordinal: 0,
        children: 0,
        child_distance: 0.0,
        parent: -1,
        archive: 0,
        inside: 0,
        marks: 0,
        tint: 0,
        set: 0,
        room: 0,
    }
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
}

#[test]
fn ambient_effects_stand_where_their_owners_place_them() {
    let identity = [0.0, 0.0, 0.0, 1.0];
    let quarter = [0.0, 0.0, HALF_TURN_COS, HALF_TURN_COS];
    let model = |offset: [f32; 3], fx: i32| super::extension_pass::tests::record(0xaaa, fx, offset);
    let mut found = Found::default();
    found.archetypes.push((0xa1, ParticleEffectExtension { offset_rotation: quarter, ..model([1.0, 2.0, 3.0], fx_type::AMBIENT) }));
    found.archetypes.push((0xa1, model([0.0; 3], fx_type::BREAK)));
    found.archetypes.push((0x1a7e, model([1.0, 0.0, 0.0], fx_type::AMBIENT)));
    found.entities.push((placement([10.0, 10.0, 0.0], identity, [1.0, 1.0], 0xe7), model([0.0, 0.0, 1.0], fx_type::AMBIENT)));
    found.interior.push((9, 2, model([0.0, 0.5, 0.0], fx_type::AMBIENT)));
    let mut extensions = ParticleExtensions::default();
    extensions.add(0, found);
    let near = placement([100.0, 200.0, 10.0], identity, [2.0, 1.0], 0xa1);
    let far = placement([5000.0, 0.0, 0.0], identity, [1.0, 1.0], 0xa1);
    let indoors = Placement { inside: 1, item: 9, ordinal: 2, room: 3, ..placement([60.0, 60.0, 0.0], identity, [1.0, 1.0], 0xbeef) };
    let instance = placement([50.0, 50.0, 0.0], quarter, [1.0, 1.0], 0x1a7e);
    let world = World::new(Index { placements: vec![near, far, indoors], instances: vec![instance], ..Index::default() });
    let info = entity_info::read(&entity_info_payload()).unwrap();

    let effects = ambient_in_region(&world, &extensions, &info, [80.0, 80.0], 300.0);
    let at = |source: fn(&Source) -> bool| effects.iter().find(|e| source(&e.source)).expect("placed");
    assert_eq!(effects.len(), 4, "the break record and the far placement are left out: {effects:?}");
    let archetype = at(|s| matches!(s, Source::Archetype { .. }));
    // The record's quarter turn about z is in the frame, the scale across too.
    assert!(close(archetype.position(), [102.0, 204.0, 13.0]));
    assert!(close([archetype.transform[0][1], archetype.transform[1][0], archetype.transform[2][2]], [-2.0, 2.0, 1.0]));
    assert_eq!((archetype.effect, archetype.culling_distance, archetype.fade_hours[0]), (0xe1, 15.0, 19.0));
    assert_eq!((archetype.scale, archetype.probability, archetype.instances, archetype.room), (1.25, 80, 2, (0, 0)));
    assert!(close(at(|s| matches!(s, Source::Interior { .. })).position(), [50.0, 51.0, 0.0]), "the instance's turn applies as stored");
    assert!(close(at(|s| matches!(s, Source::Entity { .. })).position(), [10.0, 10.0, 1.0]));
    let entity = at(|s| matches!(s, Source::InteriorEntity { .. }));
    assert!(close(entity.position(), [60.0, 60.5, 0.0]));
    assert_eq!(entity.room, (1, 3));
    assert_eq!(extensions.record(&entity.source).map(|r| r.offset_position), Some([0.0, 0.5, 0.0]));
    assert_eq!(ambient_in_region(&world, &extensions, &info, [5000.0, 0.0], 10.0).len(), 1);
}

/// The evaluator's test point and radius.
const TEST_POINT: [f32; 2] = [-747.0, 190.0];
const TEST_RADIUS: f32 = 300.0;

/// The effect placed most often among `effects`.
fn most_placed(effects: &[super::PlacedEffect]) -> Option<u32> {
    let mut counts = std::collections::HashMap::<u32, usize>::new();
    for e in effects {
        *counts.entry(e.effect).or_default() += 1;
    }
    counts.into_iter().max_by_key(|&(effect, n)| (n, effect)).map(|(effect, _)| effect)
}

/// The dump's ambient effects (`VG_DUMP`: its `levels.rpf` and
/// `data.rpf` scanned into the default cache): the world-wide count
/// near the evaluator's 305,539 placements (its count adds, for every
/// interior entity's record, every placement of that entity's model; a
/// few percent fewer here), every key joined, and the moths the most
/// placed effect about its test point.
#[test]
#[ignore]
fn the_dumps_ambient_effects_are_placed() {
    let dump = std::path::PathBuf::from(std::env::var("VG_DUMP").expect("VG_DUMP"));
    let cache = crate::scan::default_cache().unwrap();
    let opened = crate::world::open(&cache, &dump.join("levels.rpf"), |_, _, _| true).unwrap();
    let extensions = ParticleExtensions::of_world(&cache, &opened.archives).unwrap();
    let data = dump.join("data.rpf");
    let index = crate::scan::load(&cache, &data).unwrap().expect("data.rpf scanned");
    let mapped = crate::map::Mapped::open(&data).unwrap();
    let info = entity_info::find(&cache, &data, mapped.bytes(), &index.items).expect("vfxentityinfo");
    assert!(info.ambient.len() > 200);
    let everywhere = ambient_in_region(&opened.world, &extensions, &info, [0.0, 0.0], 1.0e5);
    let total = everywhere.len() as f64;
    assert!((total / 305_539.0 - 1.0).abs() < 0.1, "{total} ambient effects placed");
    assert!(everywhere.iter().all(|e| e.effect != 0), "every key is in the ambient map");
    let near = ambient_in_region(&opened.world, &extensions, &info, TEST_POINT, TEST_RADIUS);
    assert!(near.len() > 2_500, "{} near the test point", near.len());
    assert_eq!(most_placed(&near), Some(crate::schema::hash_lower("ent_amb_insects_moths_night")));
}

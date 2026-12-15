//! The world index's tests: its records, maps read by their members'
//! names, and the pass that joins placements to models.

use super::synthetic::{archive, entity, map};
use super::*;
use crate::schema::{hash, synthetic_directory};

#[test]
fn a_placement_keeps_its_tint_in_its_index_record() {
    let p = Placement {
        position: [1.0, 2.0, 3.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0, 1.0],
        model: 7,
        flags: 0,
        distance: 100.0,
        level: 0,
        item: 4,
        ordinal: 2,
        children: 0,
        child_distance: 0.0,
        parent: -1,
        archive: 0,
        inside: 0,
        marks: 0,
        tint: 5,
        set: 0,
        room: 0,
    };
    let back = placement_of(&placement_bytes(&p)).unwrap();
    assert_eq!(back.tint, 5);
    assert_eq!(back, p);
}

#[test]
fn a_map_gives_its_placements_by_the_members_names() {
    let quarter = std::f32::consts::FRAC_1_SQRT_2;
    let entities = [
        entity([10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0], 0xAAAA, 0),
        // Stored: a quarter turn about z clockwise seen from above, so
        // the model is drawn turned counter-clockwise.
        entity([0.0, 0.0, 0.0], [0.0, 0.0, -quarter, quarter], [2.0, 3.0], 0xBBBB, 5),
    ];
    let found = placements(&map(&entities, true)).unwrap();
    assert!(found.world);
    assert_eq!(found.extents, Some(([-1.0, -2.0, -3.0], [4.0, 5.0, 6.0])));
    assert_eq!(found.placements.len(), 2);
    let (first, second) = (found.placements[0], found.placements[1]);
    assert_eq!((first.position, first.model, first.level), ([10.0, 20.0, 30.0], 0xAAAA, 0));
    assert_eq!((second.scale, second.level, second.ordinal), ([2.0, 3.0], 5, 1));
    assert_eq!(first.place([1.0, 2.0, 3.0]), [11.0, 22.0, 33.0]);
    // The stored turn takes x to -y; its inverse takes x to y.
    let placed = second.place([1.0, 0.0, 1.0]);
    assert!((placed[0]).abs() < 1e-5 && (placed[1] - 2.0).abs() < 1e-5, "{placed:?}");
    assert!((placed[2] - 3.0).abs() < 1e-5);

    // Entities without a map's root are in a space of their own.
    let group = placements(&map(&entities, false)).unwrap();
    assert!(!group.world && group.placements.len() == 2 && group.extents.is_none());
    assert_eq!(has_entities(&map(&entities, true)), Some(true));
    // Definitions give a model's default draw distance.
    let mut definition = vec![0u8; 0x20];
    definition[4..8].copy_from_slice(&250.0f32.to_le_bytes());
    definition[8..12].copy_from_slice(&0xAAAAu32.to_le_bytes());
    let members = vec![(hash("lodDist"), 4, kind::F32), (hash("name"), 8, kind::NAME)];
    let types = synthetic_directory(
        &[(hash(DEFINITIONS[0]), 0x20, members)],
        &[(hash(DEFINITIONS[0]), [definition.clone(), definition].concat())],
    );
    let defined: Vec<(u32, f32)> = crate::marks::archetypes(&types).iter().map(|a| (a.name, a.distance)).collect();
    assert_eq!(defined, [(0xAAAA, 250.0); 2]);
    assert_eq!(has_entities(&types), Some(true));
    assert!(crate::marks::archetypes(&map(&entities, true)).is_empty());
    // A directory of other types.
    let other = synthetic_directory(&[(hash("Other"), 8, vec![])], &[(hash("Other"), vec![0; 8])]);
    assert_eq!(has_entities(&other), Some(false));
    assert!(placements(&other).is_none());
    assert_eq!(has_entities(&other[..0x40]), None);
}

#[test]
fn a_pass_joins_placements_to_models_and_is_kept() {
    let (bytes, items) = archive();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("world.rpf");
    std::fs::write(&path, &bytes).unwrap();
    let cache = dir.path().join("cache");
    let index = build(&cache, &path, &bytes, &items, |_, _| true).unwrap();
    assert!(index.complete());
    assert_eq!(index.counts.maps, 1);
    assert_eq!(index.counts.images, [1, 0, 0]);
    assert_eq!((index.placements.len(), index.models.len()), (3, 1));
    assert_eq!(index.models[0].name, hash("house"));
    assert_eq!((index.models[0].item, index.placements[0].item), (1, 0));
    // Kept, and read back the same.
    let kept = load(&cache, &path, items.len()).unwrap().unwrap();
    assert_eq!(kept, index);
    // Another list of items is another index.
    assert!(load(&cache, &path, items.len() + 1).unwrap().is_none());

    // Two archives as one world: the second's placements find the
    // first's model.
    let mut other = index.clone();
    other.models.clear();
    let both = World::merged(vec![index.clone(), other]);
    assert_eq!(both.joined(&[]), [6, 4, 4, 2, 1, 1]);
    assert_eq!(both.index.placements[3].archive, 1);
    assert_eq!(both.model(hash("house")).unwrap().archive, 0);

    // An archetype drawing a model of another name (`assetName`) finds
    // it; one with no such model finds none.
    let mut aliased = index.clone();
    let archetype = |name, asset| crate::marks::Archetype { name, distance: 0.0, kind: 0, hours: crate::marks::ALWAYS, marks: 0, asset };
    aliased.archetypes.extend([archetype(7, hash("house")), archetype(8, 0)]);
    let aliased = World::new(aliased);
    assert_eq!(aliased.model(7).map(|m| m.name), Some(hash("house")));
    assert!(aliased.model(8).is_none());

    let world = World::new(index);
    assert_eq!(world.joined(&[]), [3, 2, 2, 2, 1, 1]);
    assert_eq!(world.joined(&[1]), [1, 0, 0, 1, 0, 0]);
    assert!(world.model(hash("house")).is_some() && world.model(7).is_none());
    let mut near = world.within([11.0, 21.0], 5.0);
    near.sort_unstable();
    assert_eq!(near, [0, 2]);
    assert_eq!(world.within([300.0, 20.0], 1.0), [1]);
    // By a box: the cells it reaches into; one larger than the
    // world gives every placement once.
    let mut boxed = Vec::new();
    world.in_box([250.0, 0.0], [310.0, 40.0], |n| boxed.push(n));
    assert_eq!(boxed, [1]);
    let mut all = Vec::new();
    world.in_box([-1e6, -1e6], [1e6, 1e6], |n| all.push(n));
    all.sort_unstable();
    assert_eq!(all, [0, 1, 2]);
    // No distance is stated anywhere: everything is drawn at any
    // distance, but a stand-in not inside its children's.
    let p = world.index.placements[0];
    assert!(world.shown(&p, 5.0) && world.shown(&p, 5000.0));
    let coarse = Placement {
        children: 3,
        child_distance: 100.0,
        distance: 400.0,
        ..p
    };
    assert!(!world.shown(&coarse, 50.0) && world.shown(&coarse, 200.0));
    assert!(!world.shown(&coarse, 400.0));
    // Kept a tenth past both ends while it was drawn before.
    assert!(world.shown_with(&coarse, 420.0, 0.1) && world.shown_with(&coarse, 95.0, 0.1));
    assert!(!world.shown_with(&coarse, 445.0, 0.1) && !world.shown_with(&coarse, 85.0, 0.1));
    assert_eq!(world.extent(), ([10.0, 20.0], [300.0, 22.0]));
    // From above: 290 units across in 30 pixels; north up.
    let overview = Overview::new(&world, 30);
    assert_eq!((overview.image.width, overview.image.height), (30, 1));
    assert_eq!(overview.pixel([10.0, 22.0]), (0.0, 0.0));
    assert_eq!(overview.place((29.0, 0.0)), [300.0, 22.0]);
    let dark = |x: usize| overview.image.rgba[x * 4] < 255;
    assert!(dark(0) && dark(29) && !dark(15));
}

#[test]
fn a_stopped_pass_goes_on_where_it_was() {
    let (bytes, items) = archive();
    // Enough items for two rounds: the same four again and again.
    let many: Vec<Item> = items.iter().cycle().take(TELL_EVERY + 4).copied().collect();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("world.rpf");
    std::fs::write(&path, &bytes).unwrap();
    let cache = dir.path().join("cache");
    let stopped = build(&cache, &path, &bytes, &many, |_, _| false).unwrap();
    assert!(!stopped.complete());
    assert_eq!(stopped.resume as usize, TELL_EVERY);
    let whole = build(&cache, &path, &bytes, &many, |_, _| true).unwrap();
    assert!(whole.complete());
    let at_once = {
        let other = dir.path().join("other");
        build(&other, &path, &bytes, &many, |_, _| true).unwrap()
    };
    assert_eq!(whole, at_once);
    assert_eq!(whole.counts.maps as usize, many.len() / 4);
}

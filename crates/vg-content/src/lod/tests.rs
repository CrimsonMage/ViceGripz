//! Stand-ins linked on made-up maps, placements and lists.

use super::*;
use crate::instanced::List;
use crate::world::{Index, Placement};

fn placed(item: u32, ordinal: u32, level: u8, parent: i32) -> Placement {
    Placement {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0, 1.0],
        model: 1,
        flags: 0,
        distance: 0.0,
        level,
        item,
        ordinal,
        children: 0,
        child_distance: 0.0,
        parent,
        archive: 0,
        inside: 0,
        marks: 0,
        tint: 0,
        set: 0,
        room: 0,
    }
}

/// A map named `name` listing `depends`, its entities' map bytes and its
/// lists' links.
fn map(name: u32, depends: &[u32], entity_maps: &[i8], lists: &[(i16, i8)]) -> MapInfo {
    MapInfo { name, depends: depends.to_vec(), entity_maps: entity_maps.to_vec(), lists: lists.iter().map(|&(parent, map)| Link { parent, map }).collect() }
}

#[test]
fn a_stand_in_is_in_the_listed_map_the_entity_names() {
    // Map 10 lists maps named 7 and 8 (items 20 and 30), both with a
    // coarser entity numbered 1; its first entity names the second map,
    // its second entity the first.
    let placements = vec![placed(10, 0, 0, 1), placed(20, 1, 1, -1), placed(30, 1, 1, -1), placed(10, 1, 0, 1), placed(20, 0, 1, -1), placed(30, 0, 1, -1)];
    let mut world = World::new(Index { placements, ..Index::default() });
    let maps = vec![HashMap::from([(10, map(6, &[7, 8], &[1, 0], &[])), (20, map(7, &[], &[-1, -1], &[])), (30, map(8, &[], &[-1, -1], &[]))])];
    link(&mut world, &maps);
    assert_eq!((world.stand_in(0), world.stand_in(3)), (Some(2), Some(1)));
    assert_eq!(world.stand_in(1), None);
}

#[test]
fn without_the_byte_the_first_listed_map_with_a_coarser_entity_stands_in() {
    // Entity 1 of map 30 is coarser, entity 1 of map 20 is not.
    let placements = vec![placed(10, 0, 0, 1), placed(20, 1, 0, -1), placed(30, 1, 1, -1), placed(10, 1, 0, 9), placed(10, 2, 0, -1)];
    let mut world = World::new(Index { placements, ..Index::default() });
    let maps = vec![HashMap::from([(10, map(6, &[7, 8, 99], &[-1, -1, -1], &[])), (20, map(7, &[], &[], &[])), (30, map(8, &[], &[], &[]))])];
    link(&mut world, &maps);
    assert_eq!(world.stand_ins, [2, NONE, NONE, NONE, NONE]);
}

#[test]
fn a_number_past_the_entities_is_an_instance_list_and_starts_it_where_the_child_ends() {
    // Map 20 (named 7) has one entity, then lists: the child's number 2
    // is its second list.
    let mut child = placed(10, 0, 0, 2);
    child.distance = 75.0;
    let placements = vec![child, placed(20, 0, 1, -1)];
    let mut world = World::new(Index { placements, ..Index::default() });
    world.props = vec![store_of(&[list_of(20, 0, 1, 300.0), list_of(20, 1, 1, 300.0)], 0)];
    let maps = vec![HashMap::from([(10, map(6, &[7], &[0], &[])), (20, map(7, &[], &[-1], &[(-1, -1), (-1, -1)]))])];
    link(&mut world, &maps);
    assert_eq!(world.stand_in_of(0), Some(StandIn::List { store: 0, list: 1 }));
    assert_eq!(world.stand_in(0), None);
    assert_eq!(world.props[0].lists().iter().map(|l| l.near).collect::<Vec<_>>(), vec![0.0, 75.0]);
}

#[test]
fn a_coarser_list_is_drawn_from_where_the_finer_list_of_its_instances_ends() {
    // A tree's list (map 10) names its imposters' list (map 20, named 7,
    // no entities); a third list stands in for nothing.
    let mut world = World::new(Index::default());
    let tree = List { level: 0, ..list_of(10, 0, 0, 258.0) };
    world.props = vec![store_of(&[tree, list_of(20, 0, 1, 362.0), list_of(20, 1, 1, 500.0)], 0)];
    let maps = vec![HashMap::from([(10, map(6, &[7], &[], &[(0, 0)])), (20, map(7, &[], &[], &[(-1, -1), (-1, -1)]))])];
    link(&mut world, &maps);
    assert_eq!(world.props[0].lists().iter().map(|l| l.near).collect::<Vec<_>>(), vec![0.0, 258.0, 0.0]);
}

#[test]
fn a_coarse_list_nothing_links_to_starts_where_the_placements_under_it_end() {
    // An interior's sofa (no stated stand-in) at 4,4,1 drawn to 60 m, and
    // a lamp at 6,6,1 drawn to 20 m; a batched list over the sofa only, a
    // finest list over the lamp, and a batched list over empty ground.
    let mut sofa = placed(10, 0, 5, -1);
    (sofa.position, sofa.distance, sofa.model, sofa.inside) = ([4.0, 4.0, 1.0], 60.0, 2, 1);
    let mut lamp = placed(10, 1, 5, -1);
    (lamp.position, lamp.distance, lamp.model) = ([6.0, 6.0, 1.0], 20.0, 3);
    let mut world = World::new(Index { placements: vec![sofa, lamp], ..Index::default() });
    let batched = List { archetype: 9, ..list_of(20, 0, 1, 80.0) };
    let finest = List { archetype: 8, ..list_of(20, 1, 0, 80.0) };
    world.props = vec![crate::instanced::store_with_props_for_tests(&[(batched, vec![[4.0, 4.0, 1.0]]), (finest, vec![[6.0, 6.0, 1.0]]), (batched, vec![[2.0, 8.0, 1.0]])], 0)];
    link(&mut world, &[HashMap::new()]);
    let near: Vec<f32> = world.props[0].lists().iter().map(|l| l.near).collect();
    assert_eq!(near, vec![60.0, 0.0, 0.0]);
}

#[test]
fn stand_ins_keep_placements_and_lists_apart() {
    for stand_in in [StandIn::Placement(5), StandIn::List { store: 3, list: 70_000 }] {
        assert_eq!(StandIn::of_word(stand_in.word().unwrap()), Some(stand_in));
    }
    assert_eq!(StandIn::of_word(NONE), None);
    assert_eq!(StandIn::List { store: 200, list: 1 }.word(), None);
}

#[test]
fn maps_are_kept_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.maps");
    let maps = HashMap::from([(3, map(5, &[6, 7], &[0, 1, -1, 2, 3], &[(4, 1), (-1, -1)])), (9, map(1, &[], &[], &[]))]);
    save(&path, 10, 20, 30, &maps).unwrap();
    assert_eq!(load(&path, 10, 20, 30), Some(maps));
    assert_eq!(load(&path, 10, 20, 31), None);
}

/// A list of the directory at `item`, its record `record`, of `level`,
/// drawn out to `distance`.
fn list_of(item: u32, record: u32, level: u8, distance: f32) -> List {
    List { archetype: 1, distance, near: 0.0, level, low: [0.0; 3], high: [10.0; 3], first: 0, count: 1, item, record }
}

/// A store of `lists` (in a kept file of their own) of the archive
/// numbered `archive`.
fn store_of(lists: &[List], archive: u8) -> crate::instanced::Store {
    crate::instanced::store_for_tests(lists, archive)
}

use super::*;
use vg_content::roads::{Node, flag};

fn node(x: f32, y: f32, first: u32, count: u16) -> Node {
    Node { position: [x, y, 1.0], flags: 0, speed: 10.0, density: 5, group: 2, street: 0, first, count }
}

fn link(to: u32, along: u8, against: u8) -> Link {
    Link { to, width: 4.0, along, against, length: 40.0 }
}

/// A two-way road east 0 → 1 → 2 (40 m apart); at 1 a one-way link
/// north to 3 that may only be driven from 3 to 1, and 3's way on is
/// water (4).
fn roads() -> Roads {
    Roads {
        nodes: vec![
            node(0.0, 0.0, 0, 1),
            node(40.0, 0.0, 1, 3),
            node(80.0, 0.0, 4, 1),
            node(40.0, 40.0, 5, 2),
            Node { flags: flag::WATER, ..node(40.0, 80.0, 7, 0) },
        ],
        links: vec![
            link(1, 1, 1),
            link(0, 1, 1),
            link(2, 1, 1),
            link(3, 0, 1),
            link(1, 1, 1),
            link(1, 1, 0),
            link(4, 1, 1),
        ],
    }
}

fn car(from: u32, link: u32, along: f32, speed: f32) -> Car {
    Car { model: 0, length: 4.0, from, link, along, speed, seed: 1, spawn: 1 }
}

#[test]
fn a_car_drives_on_and_never_up_a_one_way_link() {
    let roads = roads();
    // From 1, having come from 0: only on to 2 (3 is one-way toward 1).
    assert_eq!(onward(&roads, 1, 0), [2]);
    // From 3 the water is not taken; the only way is to 1.
    assert_eq!(onward(&roads, 3, Link::NOWHERE), [5]);
    let mut cars = vec![car(0, 0, 35.0, 10.0)];
    step(&roads, &mut cars, 1.0);
    assert_eq!((cars[0].from, cars[0].link), (1, 2));
    assert!((cars[0].along - 5.0).abs() < 1e-3);
}

#[test]
fn at_a_roads_end_a_car_turns_back() {
    let roads = roads();
    assert_eq!(onward(&roads, 2, 1), [4]);
}

#[test]
fn a_car_keeps_its_distance_to_the_car_ahead() {
    let roads = roads();
    // A car stands 30 m ahead on the same link; the one behind comes on
    // at 10 m/s.
    let mut cars = vec![car(0, 0, 0.0, 10.0), car(0, 0, 30.0, 0.0)];
    for _ in 0..200 {
        step(&roads, &mut cars, 0.05);
        (cars[1].along, cars[1].speed) = (30.0, 0.0);
    }
    assert!(cars[0].along <= 30.0 - 4.0 - STANDING_GAP + 0.5, "behind the car ahead: {}", cars[0].along);
    assert!(cars[0].along > 15.0 && cars[0].speed < 0.5);
}

#[test]
fn a_car_stands_right_of_a_two_way_road() {
    let roads = roads();
    let s = stand(&roads, &car(0, 0, 20.0, 0.0)).unwrap();
    assert_eq!(s.forward, [1.0, 0.0, 0.0]);
    assert_eq!(s.position, [20.0, -2.0, 1.0]);
    // A one-way link: in its middle.
    let s = stand(&roads, &car(3, 5, 20.0, 0.0)).unwrap();
    assert_eq!(s.position, [40.0, 20.0, 1.0]);
}

#[test]
fn starts_are_road_nodes_apart() {
    let roads = roads();
    let found = starts(&roads, [40.0, 0.0], 100.0, 10, 30.0, 7);
    assert!(!found.is_empty());
    assert!(found.iter().all(|&(n, l)| n != 4 && drivable(&roads, l)));
    for (i, a) in found.iter().enumerate() {
        for b in &found[i + 1..] {
            let (p, q) = (roads.nodes[a.0 as usize].position, roads.nodes[b.0 as usize].position);
            assert!((p[0] - q[0]).hypot(p[1] - q[1]) >= 30.0);
        }
    }
}

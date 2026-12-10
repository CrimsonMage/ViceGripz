use super::*;

fn list() -> List {
    List { archetype: 7, item: 3, record: 2, low: [10.0, 20.0, 0.0], high: [74.0, 84.0, 8.0], scale: [0.5, 1.5], fade: [60.0, 80.0], count: 1 }
}

fn instance(steps: [u16; 3], normal: [u8; 2], colour: [u8; 3], scale: u8, turn: u8) -> Instance {
    let mut bytes = [0u8; INSTANCE];
    for (axis, step) in steps.iter().enumerate() {
        bytes[2 * axis..2 * axis + 2].copy_from_slice(&step.to_le_bytes());
    }
    bytes[6..8].copy_from_slice(&normal);
    bytes[8..11].copy_from_slice(&colour);
    bytes[11] = scale;
    bytes[13] = turn;
    Instance(bytes)
}

#[test]
fn an_instance_stands_by_its_steps_across_the_box() {
    let at = instance([0, 65535, 32768], [128, 128], [255; 3], 0, 0).position(&list());
    assert_eq!(at[0], 10.0);
    assert_eq!(at[1], 84.0);
    assert!((at[2] - 4.0).abs() < 1e-3);
}

#[test]
fn a_flat_unturned_instance_keeps_its_width_and_takes_its_scale_in_height() {
    let placed = instance([0; 3], [128, 128], [200, 100, 50], 255, 0).placed(&list());
    let m = placed.matrix;
    // Bytes of 128 are a normal a hair off straight up.
    assert!((m[0][0] - 1.0).abs() < 1e-2 && (m[1][1] - 1.0).abs() < 1e-2 && (m[2][2] - 1.5).abs() < 1e-2);
    assert!(m[0][1].abs() < 1e-2 && m[1][0].abs() < 1e-2);
    assert_eq!([m[0][3], m[1][3], m[2][3]], [10.0, 20.0, 0.0]);
    assert_eq!(placed.colour, [200, 100, 50]);
}

#[test]
fn the_turn_number_steps_by_a_seventy_second_of_a_circle_and_wraps() {
    let quarter = instance([0; 3], [128, 128], [0; 3], 0, 18).turn();
    assert!((quarter - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    assert_eq!(instance([0; 3], [128, 128], [0; 3], 0, 72 + 18).turn(), quarter);
}

#[test]
fn a_tilted_instance_stands_on_the_grounds_normal() {
    let placed = instance([0; 3], [255, 128], [0; 3], 0, 0).placed(&list());
    let up = [placed.matrix[0][2], placed.matrix[1][2], placed.matrix[2][2]].map(|c| c / 0.5);
    let normal = instance([0; 3], [255, 128], [0; 3], 0, 0).normal();
    assert!(up.iter().zip(normal).all(|(a, b)| (a - b).abs() < 1e-5));
    // The other two axes stay square to it.
    let side = [placed.matrix[0][0], placed.matrix[1][0], placed.matrix[2][0]];
    assert!(dot(side, up).abs() < 1e-5);
}

#[test]
fn instances_end_between_the_scaled_fade_distances_and_never_past_the_far_one() {
    let list = list();
    let ends: Vec<f32> = (0..200).map(|n| instance([(n * 300) as u16, (n * 700) as u16, 0], [128, 128], [0; 3], 0, 0).end(&list, n, 0.64)).collect();
    assert!(ends.iter().all(|&e| (0.64 * 60.0 - 0.64 * 20.0 * 0.1 - 1e-3..=0.64 * 80.0 - 0.64 * 20.0 * 0.1 + 1e-3).contains(&e)));
    let (low, high) = ends.iter().fold((f32::MAX, 0.0f32), |(l, h), &e| (l.min(e), h.max(e)));
    assert!(high - low > 5.0, "the ends spread by instance");
}

#[test]
fn a_kept_list_reads_back_as_written() {
    let list = list();
    assert_eq!(read_list(&list_bytes(&list), 0), Some(list));
}

#[test]
fn a_box_far_away_is_not_near() {
    assert_eq!(list().distance_from([0.0, 20.0]), 10.0);
    assert_eq!(list().distance_from([40.0, 40.0]), 0.0);
}

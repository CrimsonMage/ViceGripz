//! Lists of props made up in memory images, kept and read back.

use super::*;
use crate::image::GRAPHICS_BASE;
use crate::schema::{hash, synthetic_directory_of};

/// An instance at `position`, turned a quarter about up and scaled 2.
fn prop(position: [f32; 3], tint: u8) -> Prop {
    Prop { matrix: [[0.0, -2.0, 0.0, position[0]], [2.0, 0.0, 0.0, position[1]], [0.0, 0.0, 2.0, position[2]]], tint, colour: [0; 4] }
}

/// The `Tint` word of `p`: its palette row, or its colour.
fn tint_word(p: &Prop) -> u32 {
    if p.colour[3] > 0 { u32::from_le_bytes([p.colour[0], p.colour[1], p.colour[2], 0xff]) } else { u32::from(p.tint) << 24 }
}

/// An instance's record: each 16-byte row a column of the turn, then the
/// position on that row's axis.
fn instance_bytes(p: &Prop) -> Vec<u8> {
    let m = &p.matrix;
    let mut out: Vec<u8> = (0..3).flat_map(|row| [m[0][row], m[1][row], m[2][row], m[row][3]]).flat_map(f32::to_le_bytes).collect();
    out.extend_from_slice(&1.0f32.to_le_bytes());
    out.extend_from_slice(&tint_word(p).to_le_bytes());
    out.resize(64, 0);
    out
}

/// A directory image with one list of `props` of the model 0x1234, its
/// instances in a block of the graphics segment.
fn image_with(props: &[Prop]) -> Image {
    let list = (hash(LIST_TYPE), 0x20, vec![(hash("archetypeName"), 0, kind::NAME, 0, 0), (hash("lodDist"), 4, kind::F32, 0, 0), (hash("InstanceList"), 0x10, kind::ARRAY, 0, 0)]);
    let instance = (hash(INSTANCE_TYPE), 64, vec![(hash("Tint"), 52, kind::U32, 0, 0)]);
    let mut record = vec![0u8; 0x20];
    record[..4].copy_from_slice(&0x1234u32.to_le_bytes());
    record[4..8].copy_from_slice(&150.0f32.to_le_bytes());
    // The second block, from its start.
    record[0x10..0x18].copy_from_slice(&2u64.to_le_bytes());
    record[0x18..0x1a].copy_from_slice(&(props.len() as u16).to_le_bytes());
    let instances: Vec<u8> = props.iter().flat_map(instance_bytes).collect();
    let mut system = synthetic_directory_of(&[list, instance], &[(hash(LIST_TYPE), record), (hash(INSTANCE_TYPE), instances.clone())]);
    // Move the instances' block to the graphics segment.
    let table = (u64::from_le_bytes(system[0x38..0x40].try_into().unwrap()) - crate::image::SYSTEM_BASE) as usize;
    system[table + 16 + 8..table + 16 + 16].copy_from_slice(&GRAPHICS_BASE.to_le_bytes());
    Image { system, graphics: instances }
}

#[test]
fn half_floats_keep_three_figures() {
    for value in [0.0f32, 1.0, -0.5, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::PI, -12.75, 1000.0] {
        let back = from_half(half(value));
        assert!((back - value).abs() <= value.abs() * 1e-3, "{value} came back as {back}");
    }
    assert_eq!(from_half(half(1e-9)), 0.0);
}

#[test]
fn a_list_reads_its_instances_from_the_graphics_segment() {
    let props = [prop([10.0, 20.0, 3.0], 2), prop([14.0, 18.0, 4.0], 0)];
    let lists = lists_in(&image_with(&props));
    assert_eq!(lists.len(), 1);
    let read = &lists[0];
    assert_eq!((read.archetype, read.distance, read.near, read.level, read.record), (0x1234, 150.0, 0.0, 0, 0));
    assert_eq!(read.props, props);
}

#[test]
fn kept_lists_are_found_near_a_point_and_give_their_instances_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.props");
    let near = [prop([10.0, 20.0, 3.0], 2), Prop { colour: [0x44, 0x5b, 0x16, 255], ..prop([14.0, 18.0, 4.0], 0) }];
    let far = [prop([5000.0, 5000.0, 0.0], 1)];
    let read = |archetype: u32, distance: f32, props: &[Prop]| Read { archetype, distance, near: 0.0, level: 0, record: 0, props: props.to_vec() };
    let mut writer = Writer::create(&path).unwrap();
    writer.add(&read(0x1234, 150.0, &near), 7).unwrap();
    writer.add(&Read { near: 20.0, level: 1, record: 1, ..read(0x5678, 50.0, &far) }, 7).unwrap();
    writer.add(&read(0x9abc, 50.0, &[]), 7).unwrap();
    writer.finish((1, 2), 3).unwrap();
    let file = crate::map::Mapped::open(&path).unwrap();
    let lists = (0..2).map(|n| read_list(file.bytes(), HEADER + 3 * INSTANCE + n * LIST).unwrap()).collect();
    let store = Store::of(lists, file);
    assert_eq!(store.instances(), 3);
    // Where a list is drawn from is kept as read (`lod::link` sets it),
    // and the directory and record it came from with it.
    let second = store.lists()[1];
    assert_eq!((second.near, second.level, second.item, second.record), (20.0, 1, 7, 1));
    assert_eq!(store.near([12.0, 19.0], 10.0), vec![0]);
    assert_eq!(store.near([0.0, 0.0], 10.0), Vec::<u32>::new());
    let back: Vec<Prop> = store.props(0).collect();
    for (b, p) in back.iter().zip(&near) {
        assert_eq!((b.tint, b.colour), (p.tint, p.colour));
        for (row_b, row_p) in b.matrix.iter().zip(&p.matrix) {
            for (x, y) in row_b.iter().zip(row_p) {
                assert!((x - y).abs() < 1e-3, "{:?} against {:?}", b.matrix, p.matrix);
            }
        }
    }
}

#[test]
fn a_tint_word_is_a_palette_row_or_a_colour_and_its_share() {
    assert_eq!((tint_row(0x0700_0000), tint_colour(0x0700_0000)), (7, [0; 4]));
    assert_eq!((tint_row(0xff16_5b44), tint_colour(0xff16_5b44)), (0, [0x44, 0x5b, 0x16, 255]));
    // Bit 31 with 64 of 127 (129 of 255); without bit 31, all of it.
    assert_eq!(tint_colour(0xc010_2030)[3], 129);
    assert_eq!(tint_colour(0x0010_2030)[3], 255);
    assert_eq!(tint_colour(0), [0; 4]);
}

#[test]
fn a_record_holds_the_turn_by_columns() {
    // A sheet five metres along x, flat across y (scaled 300 there, as a
    // stand-in fence's record is), a metre up z, turned a quarter about up.
    let columns = [[0.0, 1.0, 0.0], [-300.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let position = [10.0, 20.0, 3.0];
    let bytes: Vec<u8> = (0..3).flat_map(|axis| [columns[axis][0], columns[axis][1], columns[axis][2], position[axis]]).flat_map(f32::to_le_bytes).collect();
    let matrix = record_matrix(&bytes);
    let place = |local: [f32; 3]| -> [f32; 3] { std::array::from_fn(|r| (0..3).map(|c| matrix[r][c] * local[c]).sum::<f32>() + matrix[r][3]) };
    // Its far end lies five metres along the world's y, not 1,500 m off.
    assert_eq!(place([5.0, 0.0, 1.0]), [10.0, 25.0, 4.0]);
    assert_eq!(place([0.0, 0.0, 0.0]), position);
}

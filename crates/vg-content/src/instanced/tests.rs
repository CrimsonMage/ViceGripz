//! Lists of props made up in memory images, kept and read back.

use super::*;
use crate::image::GRAPHICS_BASE;
use crate::schema::{hash, synthetic_directory_of};

/// An instance at `position`, turned a quarter about up and scaled 2.
fn prop(position: [f32; 3], tint: u8) -> Prop {
    Prop { matrix: [[0.0, -2.0, 0.0, position[0]], [2.0, 0.0, 0.0, position[1]], [0.0, 0.0, 2.0, position[2]]], tint }
}

fn instance_bytes(p: &Prop) -> Vec<u8> {
    let mut out: Vec<u8> = p.matrix.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    out.extend_from_slice(&1.0f32.to_le_bytes());
    out.extend_from_slice(&(u32::from(p.tint) << 24).to_le_bytes());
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
    assert_eq!((read.archetype, read.distance, read.near, read.level), (0x1234, 150.0, 0.0, 0));
    assert_eq!(read.props, props);
}

#[test]
fn kept_lists_are_found_near_a_point_and_give_their_instances_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.props");
    let near = [prop([10.0, 20.0, 3.0], 2), prop([14.0, 18.0, 4.0], 0)];
    let far = [prop([5000.0, 5000.0, 0.0], 1)];
    let read = |archetype: u32, distance: f32, props: &[Prop]| Read { archetype, distance, near: 0.0, level: 0, props: props.to_vec() };
    let mut writer = Writer::create(&path).unwrap();
    writer.add(&read(0x1234, 150.0, &near)).unwrap();
    writer.add(&Read { near: 20.0, level: 1, ..read(0x5678, 50.0, &far) }).unwrap();
    writer.add(&read(0x9abc, 50.0, &[])).unwrap();
    writer.finish((1, 2), 3).unwrap();
    let file = crate::map::Mapped::open(&path).unwrap();
    let lists = (0..2).map(|n| read_list(file.bytes(), HEADER + 3 * INSTANCE + n * LIST).unwrap()).collect();
    let store = Store::of(lists, file);
    assert_eq!(store.instances(), 3);
    // Where a list is drawn from is set by its finer list's (none here).
    assert_eq!((store.lists()[1].near, store.lists()[1].level), (0.0, 1));
    assert_eq!(store.near([12.0, 19.0], 10.0), vec![0]);
    assert_eq!(store.near([0.0, 0.0], 10.0), Vec::<u32>::new());
    let back: Vec<Prop> = store.props(0).collect();
    for (b, p) in back.iter().zip(&near) {
        assert_eq!(b.tint, p.tint);
        for (row_b, row_p) in b.matrix.iter().zip(&p.matrix) {
            for (x, y) in row_b.iter().zip(row_p) {
                assert!((x - y).abs() < 1e-3, "{:?} against {:?}", b.matrix, p.matrix);
            }
        }
    }
}

#[test]
fn a_coarser_list_is_drawn_from_where_the_finer_list_of_its_instances_ends() {
    let list = |level: u8, distance: f32, count: u32, high: f32, near: f32| List { archetype: 1, distance, near, level, low: [0.0, 0.0, 0.0], high: [high, high, 10.0], first: 0, count };
    // A tree's list and its imposters' (same box, same instances), and a
    // list of other instances whose kept start was wrong.
    let mut lists = vec![list(0, 258.0, 1956, 249.0, 258.0), list(1, 362.0, 1956, 249.0, 0.0), list(1, 500.0, 7, 100.0, 748.0)];
    ranges(&mut lists);
    assert_eq!(lists.iter().map(|l| l.near).collect::<Vec<_>>(), vec![0.0, 258.0, 0.0]);
}

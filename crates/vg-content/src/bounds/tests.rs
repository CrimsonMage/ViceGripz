//! Bounds read from made-up images: a composite of one polygon mesh.

use super::*;
use crate::image::SYSTEM_BASE;

/// A made-up system segment, written field by field.
struct Image(Vec<u8>);

impl Image {
    fn new(size: usize) -> Image {
        Image(vec![0; size])
    }
    fn put(&mut self, at: usize, bytes: &[u8]) {
        self.0[at..at + bytes.len()].copy_from_slice(bytes);
    }
    fn f32s(&mut self, at: usize, values: &[f32]) {
        for (i, v) in values.iter().enumerate() {
            self.put(at + 4 * i, &v.to_le_bytes());
        }
    }
    fn pointer(&mut self, at: usize, to: usize) {
        self.put(at, &(SYSTEM_BASE + to as u64).to_le_bytes());
    }
    /// A bound header of `kind` with the box `min`..`max`.
    fn header(&mut self, at: usize, kind: u8, min: [f32; 3], max: [f32; 3]) {
        self.0[at + 0x10] = kind;
        self.f32s(at + 0x20, &max);
        self.f32s(at + 0x2c, &[0.005]);
        self.f32s(at + 0x30, &min);
    }
}

/// A composite at 0 whose one child, moved up by 10, is a mesh of a
/// triangle, a box, a capsule, a sphere and a cylinder over eight
/// vertices, with two materials.
fn sample() -> Vec<u8> {
    let mut image = Image::new(0x1000);
    image.header(0, KIND_COMPOSITE, [-1.0, -1.0, 9.0], [1.0, 1.0, 11.0]);
    image.pointer(0x70, 0x400);
    image.pointer(0x78, 0x440);
    image.pointer(0x88, 0x480);
    image.put(0x98, &[1, 0, 1, 0]);
    image.pointer(0x400, 0x200);
    image.f32s(0x440, &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 10.0, 0.0]);
    image.put(0x480, &0x3e_u64.to_le_bytes());
    image.put(0x488, &0x20_07d3_3e40_u64.to_le_bytes());
    // The mesh: steps of 1/1000 from the origin.
    let mesh = 0x200;
    image.header(mesh, KIND_BVH, [-1.0; 3], [1.0; 3]);
    image.pointer(mesh + 0x88, 0x600);
    image.f32s(mesh + 0x90, &[0.001, 0.001, 0.001]);
    image.pointer(mesh + 0xb0, 0x700);
    image.put(mesh + 0xd0, &8u32.to_le_bytes());
    image.put(mesh + 0xd4, &5u32.to_le_bytes());
    image.pointer(mesh + 0xf0, 0x780);
    image.pointer(mesh + 0x118, 0x7c0);
    image.put(mesh + 0x120, &2u32.to_le_bytes());
    let corners: [[i16; 3]; 8] = [[0, 0, 0], [1000, 0, 0], [0, 1000, 0], [-500, -500, -500], [500, 500, -500], [-500, 500, 500], [500, -500, 500], [0, 0, 1000]];
    for (i, c) in corners.iter().enumerate() {
        for (k, v) in c.iter().enumerate() {
            image.put(0x700 + 6 * i + 2 * k, &v.to_le_bytes());
        }
    }
    // Triangle 0-1-2; box by corners 3..6; capsule 0..7 of radius 0.25;
    // sphere about 1 of radius 0.5; cylinder 2..7 of radius 0.1.
    image.put(0x600, &[0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    image.put(0x610, &[0, 0, 0, 3, 3, 0, 4, 0, 5, 0, 6, 0, 0xff, 0xff, 0xff, 0xff]);
    image.put(0x620, &[0, 0, 0, 2]);
    image.f32s(0x624, &[0.25]);
    image.put(0x628, &[7, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    image.put(0x630, &[1, 0, 0, 1]);
    image.f32s(0x634, &[0.5]);
    image.put(0x640, &[2, 0, 0, 4]);
    image.f32s(0x644, &[0.1]);
    image.put(0x648, &[7, 0]);
    image.put(0x780, &0x0004_0042_0000_2536_u64.to_le_bytes());
    image.put(0x788, &0x0000_0000_0000_4d36_u64.to_le_bytes());
    image.put(0x7c0, &[0, 1, 1, 0, 1]);
    image.0
}

#[test]
fn a_composite_gives_its_child_with_matrix_and_flags() {
    let bound = read(&sample(), 0).expect("reads");
    assert_eq!(bound.kind, KIND_COMPOSITE);
    assert_eq!((bound.min, bound.max), ([-1.0, -1.0, 9.0], [1.0, 1.0, 11.0]));
    let Shape::Composite(children) = &bound.shape else { panic!("not a composite") };
    assert_eq!(children.len(), 1);
    let child = &children[0];
    assert_eq!(child.matrix[3], [0.0, 0.0, 10.0]);
    assert_eq!((child.type_flags, child.include_flags), (0x3e, 0x20_07d3_3e40));
    assert_eq!(child.bound.kind, KIND_BVH);
}

#[test]
fn a_mesh_gives_its_vertices_polygons_and_materials() {
    let bound = read(&sample(), 0x200).expect("reads");
    let Shape::Geometry(mesh) = bound.shape else { panic!("not a mesh") };
    assert_eq!(mesh.vertices.len(), 8);
    assert_eq!(mesh.vertices[1], [1.0, 0.0, 0.0]);
    assert_eq!(mesh.vertices[3], [-0.5, -0.5, -0.5]);
    assert_eq!(mesh.polygons[0], Polygon::Triangle([0, 1, 2]));
    assert_eq!(mesh.polygons[1], Polygon::Box([3, 4, 5, 6]));
    assert_eq!(mesh.polygons[2], Polygon::Capsule { ends: [0, 7], radius: 0.25 });
    assert_eq!(mesh.polygons[3], Polygon::Sphere { centre: 1, radius: 0.5 });
    assert_eq!(mesh.polygons[4], Polygon::Cylinder { ends: [2, 7], radius: 0.1 });
    assert_eq!(mesh.materials.len(), 2);
    assert_eq!(material_id(mesh.materials[0]), 0x2536);
    assert_eq!(mesh.polygon_materials, vec![0, 1, 1, 0, 1]);
}

#[test]
fn a_box_polygon_gives_its_middle_and_edges() {
    // The corners of a 1 x 1 x 1 box about the origin, as the title
    // stores them: each pair's sum less the other's is twice an edge.
    let (middle, edges) = box_frame([[-0.5, -0.5, -0.5], [0.5, 0.5, -0.5], [-0.5, 0.5, 0.5], [0.5, -0.5, 0.5]]);
    assert_eq!(middle, [0.0; 3]);
    let lengths: Vec<f32> = edges.iter().map(|e| (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt()).collect();
    assert_eq!(lengths, vec![1.0, 1.0, 1.0]);
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        let dot: f32 = (0..3).map(|k| edges[a][k] * edges[b][k]).sum();
        assert_eq!(dot, 0.0);
    }
}

#[test]
fn an_inside_out_box_or_a_runaway_count_is_no_bound() {
    let mut image = Image::new(0x200);
    image.header(0, KIND_BOX, [1.0; 3], [0.0; 3]);
    assert!(read(&image.0, 0).is_none());
    let mut bytes = sample();
    bytes[0x200 + 0xd4..0x200 + 0xd8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(read(&bytes, 0x200).is_none());
}

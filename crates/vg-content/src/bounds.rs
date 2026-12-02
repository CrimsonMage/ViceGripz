//! Collision bounds: the shapes the title collides with, out of a memory
//! image's system segment (the map's `#bn` files, and the bounds that
//! drawables and fragments carry).
//!
//! A bound starts with a header of 0x70 bytes: +0x10 its kind (a byte),
//! +0x11 flags, +0x14 the radius of a sphere about it, +0x20 the high
//! corner of its box and +0x2c its margin, +0x30 the low corner and
//! +0x3c a count of references (1), +0x40 the box's middle, +0x50 its
//! centre of mass. What follows depends on the kind:
//!
//! * [`KIND_COMPOSITE`]: +0x70 a pointer to an array of pointers to the
//!   children, +0x78 a pointer to their matrices (64 bytes each), +0x88 a
//!   pointer to their flags (16 bytes each: what the child is, what it
//!   meets), +0x98 the number of children (16 bits) and the room for them;
//! * [`KIND_BVH`] (triangles and primitives with a tree over them): +0x88
//!   a pointer to the polygons (16 bytes each), +0x90 the size of a step
//!   of the vertices' 16-bit coordinates, +0xa0 the point they count
//!   from, +0xb0 a pointer to the vertices (three signed 16-bit numbers
//!   each), +0xd0 the number of vertices and +0xd4 of polygons, +0xf0 a
//!   pointer to the materials (8 bytes each), +0x118 a pointer to a
//!   material number per polygon (a byte), +0x120 the number of materials;
//! * [`KIND_GEOMETRY`]: polygons as [`KIND_BVH`]'s, without the tree
//!   (the pieces of fragments);
//! * [`KIND_BOX`]: nothing more; the box is the header's;
//! * the round primitives give their sizes by the header's box and margin:
//!   [`KIND_SPHERE`] (the margin its radius), [`KIND_CAPSULE`] (the margin
//!   its radius, its length along the box's long axis),
//!   [`KIND_TAPERED_CAPSULE`] (the margin its larger radius),
//!   [`KIND_CYLINDER`] (its axis the box's one odd side) and [`KIND_DISC`]
//!   (its faces across the box's short axis, the margin half its
//!   thickness). Seen in fragments, read off their boxes against their
//!   margins (a capsule's box is its radius wide on two sides).
//!
//! A polygon's fourth byte says what it is: 0 a triangle (+4 three vertex
//! numbers, +10 the three polygons across its edges), 1 a sphere (+0 its
//! middle's vertex, +4 the radius as a float), 2 a capsule (+0 one end's
//! vertex, +4 the radius, +8 the other end's vertex), 3 a box (+4 four of
//! its corners, each two of them across a diagonal of it: [`box_frame`]),
//! 4 a cylinder (laid out as a capsule).

use crate::model::{pointer, u16_at, u32_at, u64_at};

/// A shape made of other bounds, each placed by a matrix.
pub const KIND_COMPOSITE: u8 = 6;
/// Triangles and primitives over shared vertices, with a tree over them.
pub const KIND_BVH: u8 = 5;
/// A box: the header's.
pub const KIND_BOX: u8 = 3;
/// Polygons over shared vertices, without a tree.
pub const KIND_GEOMETRY: u8 = 4;
/// A sphere: the margin its radius.
pub const KIND_SPHERE: u8 = 0;
/// A capsule: the margin its radius.
pub const KIND_CAPSULE: u8 = 1;
/// A capsule whose ends' radii differ: the margin the larger.
pub const KIND_TAPERED_CAPSULE: u8 = 2;
/// A disc: the margin half its thickness.
pub const KIND_DISC: u8 = 8;
/// A cylinder.
pub const KIND_CYLINDER: u8 = 9;

/// The most children, vertices or polygons a bound is believed to have;
/// more is not a bound.
const MAX_ITEMS: usize = 1 << 20;
/// How deep composites are followed.
const MAX_DEPTH: u32 = 4;

/// A bound read from an image.
#[derive(Debug, Clone, PartialEq)]
pub struct Bound {
    /// Its kind byte (+0x10).
    pub kind: u8,
    /// The low and high corners of its box, in its own space.
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// The margin its shapes are rounded by.
    pub margin: f32,
    /// What it is made of.
    pub shape: Shape,
}

/// What a bound is made of.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// Other bounds, each placed by a matrix.
    Composite(Vec<Child>),
    /// Polygons over shared vertices.
    Geometry(Geometry),
    /// The header's box.
    Box,
    /// A round primitive (its kind says which) sized by the header's box
    /// and margin.
    Round,
    /// A kind not read; its header's box stands in for it.
    Other,
}

/// A composite's child: where it stands and what it collides as.
#[derive(Debug, Clone, PartialEq)]
pub struct Child {
    /// Its placement in the composite: the turned x, y and z axes and the
    /// position (`[axis][component]`, the fourth row the position).
    pub matrix: [[f32; 3]; 4],
    /// What it is (the title's archetype type bits).
    pub type_flags: u64,
    /// What it meets (the title's archetype include bits).
    pub include_flags: u64,
    /// The child.
    pub bound: Bound,
}

/// Polygons over shared vertices, with the surfaces they are of.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Geometry {
    /// The vertices, in the bound's space.
    pub vertices: Vec<[f32; 3]>,
    /// The polygons.
    pub polygons: Vec<Polygon>,
    /// The materials as stored (8 bytes each, not decoded beyond
    /// [`material_id`]).
    pub materials: Vec<u64>,
    /// Each polygon's place in `materials`.
    pub polygon_materials: Vec<u8>,
}

/// One polygon of a [`Geometry`]; vertices are numbers into its
/// vertices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Polygon {
    /// A triangle.
    Triangle([u16; 3]),
    /// A sphere about a vertex.
    Sphere { centre: u16, radius: f32 },
    /// A capsule: the points within `radius` of the segment between two
    /// vertices.
    Capsule { ends: [u16; 2], radius: f32 },
    /// A cylinder between two vertices (the middles of its ends).
    Cylinder { ends: [u16; 2], radius: f32 },
    /// A box given by four of its corners ([`box_frame`]).
    Box([u16; 4]),
    /// A kind not read (its byte), skipped.
    Other(u8),
}

/// The material word's low 32 bits: what names the surface (its meaning
/// is not settled; it is not a small index).
pub fn material_id(material: u64) -> u32 {
    material as u32
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    u32_at(bytes, at).map(f32::from_bits)
}

fn vec3_at(bytes: &[u8], at: usize) -> Option<[f32; 3]> {
    Some([f32_at(bytes, at)?, f32_at(bytes, at + 4)?, f32_at(bytes, at + 8)?])
}

/// The bound at `at` of the system segment `bytes`; `None` where its
/// header does not read as one.
pub fn read(bytes: &[u8], at: usize) -> Option<Bound> {
    read_at(bytes, at, 0)
}

fn read_at(bytes: &[u8], at: usize, depth: u32) -> Option<Bound> {
    let kind = *bytes.get(at + 0x10)?;
    let max = vec3_at(bytes, at + 0x20)?;
    let min = vec3_at(bytes, at + 0x30)?;
    let margin = f32_at(bytes, at + 0x2c)?;
    let sane = (0..3).all(|i| min[i].is_finite() && max[i].is_finite() && min[i] <= max[i]);
    if !sane || !margin.is_finite() {
        return None;
    }
    let shape = match kind {
        KIND_COMPOSITE if depth < MAX_DEPTH => Shape::Composite(children(bytes, at, depth)?),
        KIND_BVH | KIND_GEOMETRY => Shape::Geometry(geometry(bytes, at)?),
        KIND_BOX => Shape::Box,
        KIND_SPHERE | KIND_CAPSULE | KIND_TAPERED_CAPSULE | KIND_DISC | KIND_CYLINDER => Shape::Round,
        _ => Shape::Other,
    };
    Some(Bound { kind, min, max, margin, shape })
}

fn children(bytes: &[u8], at: usize, depth: u32) -> Option<Vec<Child>> {
    let list = pointer(bytes, at + 0x70)?;
    let matrices = pointer(bytes, at + 0x78);
    let flags = pointer(bytes, at + 0x88);
    let count = usize::from(u16_at(bytes, at + 0x98)?);
    let mut out = Vec::with_capacity(count.min(1024));
    for i in 0..count {
        let Some(child) = pointer(bytes, list + 8 * i).and_then(|c| read_at(bytes, c, depth + 1)) else {
            continue;
        };
        let matrix = matrices.and_then(|m| matrix_at(bytes, m + 64 * i)).unwrap_or(IDENTITY);
        let (type_flags, include_flags) = flags.and_then(|f| Some((u64_at(bytes, f + 16 * i)?, u64_at(bytes, f + 16 * i + 8)?))).unwrap_or((0, 0));
        out.push(Child { matrix, type_flags, include_flags, bound: child });
    }
    Some(out)
}

const IDENTITY: [[f32; 3]; 4] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]];

/// A child's matrix: four rows of four floats, of which each row's first
/// three are an axis (then the position).
fn matrix_at(bytes: &[u8], at: usize) -> Option<[[f32; 3]; 4]> {
    let rows = [vec3_at(bytes, at)?, vec3_at(bytes, at + 16)?, vec3_at(bytes, at + 32)?, vec3_at(bytes, at + 48)?];
    rows.iter().flatten().all(|v| v.is_finite()).then_some(rows)
}

fn geometry(bytes: &[u8], at: usize) -> Option<Geometry> {
    let vertex_count = u32_at(bytes, at + 0xd0)? as usize;
    let polygon_count = u32_at(bytes, at + 0xd4)? as usize;
    if vertex_count > MAX_ITEMS || polygon_count > MAX_ITEMS {
        return None;
    }
    let step = vec3_at(bytes, at + 0x90)?;
    let origin = vec3_at(bytes, at + 0xa0)?;
    let vertices = match pointer(bytes, at + 0xb0) {
        Some(start) => (0..vertex_count).map(|i| vertex(bytes, start + 6 * i, step, origin)).collect::<Option<Vec<_>>>()?,
        None if vertex_count == 0 => Vec::new(),
        None => return None,
    };
    let polygons = match pointer(bytes, at + 0x88) {
        Some(start) => (0..polygon_count).map(|i| polygon(bytes.get(start + 16 * i..start + 16 * i + 16)?)).collect::<Option<Vec<_>>>()?,
        None if polygon_count == 0 => Vec::new(),
        None => return None,
    };
    let material_count = u32_at(bytes, at + 0x120)? as usize;
    let materials = pointer(bytes, at + 0xf0).map_or_else(Vec::new, |start| (0..material_count.min(256)).filter_map(|i| u64_at(bytes, start + 8 * i)).collect());
    let polygon_materials = pointer(bytes, at + 0x118).and_then(|start| bytes.get(start..start + polygon_count)).map_or_else(Vec::new, <[u8]>::to_vec);
    Some(Geometry { vertices, polygons, materials, polygon_materials })
}

fn vertex(bytes: &[u8], at: usize, step: [f32; 3], origin: [f32; 3]) -> Option<[f32; 3]> {
    let coordinate = |k: usize| Some(f32::from(u16_at(bytes, at + 2 * k)? as i16) * step[k] + origin[k]);
    Some([coordinate(0)?, coordinate(1)?, coordinate(2)?])
}

/// One polygon's 16 bytes (a match over the format's list of polygon
/// kinds, which is what its branches count).
fn polygon(record: &[u8]) -> Option<Polygon> {
    let word = |at: usize| Some(u16::from_le_bytes(record.get(at..at + 2)?.try_into().ok()?));
    let radius = f32::from_le_bytes(record[4..8].try_into().ok()?);
    let polygon = match record[3] {
        0 => Polygon::Triangle([word(4)?, word(6)?, word(8)?]),
        1 => Polygon::Sphere { centre: word(0)?, radius },
        2 => Polygon::Capsule { ends: [word(0)?, word(8)?], radius },
        3 => Polygon::Box([word(4)?, word(6)?, word(8)?, word(10)?]),
        4 => Polygon::Cylinder { ends: [word(0)?, word(8)?], radius },
        other => Polygon::Other(other),
    };
    Some(polygon)
}

/// A box polygon's frame from its four corners: its middle and its three
/// edges as vectors (each an axis of the box, as long as the box is
/// along it). The corners are such that each pair's sum, less the other
/// pair's, is twice an edge.
pub fn box_frame(corners: [[f32; 3]; 4]) -> ([f32; 3], [[f32; 3]; 3]) {
    let [p1, p2, p3, p4] = corners;
    let combine = |a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]| std::array::from_fn(|k| (a[k] + b[k] - c[k] - d[k]) * 0.5);
    let middle = std::array::from_fn(|k| (p1[k] + p2[k] + p3[k] + p4[k]) * 0.25);
    (middle, [combine(p3, p4, p1, p2), combine(p2, p4, p1, p3), combine(p2, p3, p1, p4)])
}

#[cfg(test)]
mod tests;

//! The title's collision bounds (`vg_content::bounds`) as colliders: a
//! mesh's triangles as one triangle mesh, its spheres, capsules, boxes
//! and cylinders as shapes of their own, each placed where the bound and
//! its composite put it, and given the collision groups its composite's
//! type bits say.
//!
//! Which type bit means what is read off how the map's composites pair
//! their children (a stand-in, not the title's code): a child with bit
//! 0x02 alone ("mover") sits beside one with 0x3c, which lacks it, and
//! 0x3e is both in one; so 0x02 is what blocks a walker, and 0x10 (in
//! 0x3c, 0x3e, 0x1c and the vehicles' 0x10) what the rest meets. A child
//! with neither (0x20 alone and rarer kinds) is left out.

use vg_content::bounds::{self, Bound, Geometry, Polygon, Shape as BoundShape};

use super::{ColliderDesc, Material, Pose, Shape, groups};

/// The title's type bit of what blocks a walker.
const TYPE_MOVER: u64 = 0x02;
/// The title's type bit of what vehicles and objects meet.
const TYPE_WORLD: u64 = 0x10;

/// A turn and a move: a point `p` goes to `rotation * p + position`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    /// The turn, a unit quaternion `[x, y, z, w]`.
    pub rotation: [f32; 4],
    /// The move, metres.
    pub position: [f32; 3],
}

impl Transform {
    /// No turn, no move: the map's bounds stand in the world's space.
    pub const IDENTITY: Transform = Transform { rotation: [0.0, 0.0, 0.0, 1.0], position: [0.0; 3] };

    /// `p` moved by this transform.
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        add(rotate(self.rotation, p), self.position)
    }

    /// This transform after `inner` (`inner` first).
    fn then(&self, inner: &Transform) -> Transform {
        Transform { rotation: multiply(self.rotation, inner.rotation), position: self.apply(inner.position) }
    }

    /// A composite child's matrix (rows: the turned axes, then the
    /// position) as a transform.
    fn of_matrix(matrix: &[[f32; 3]; 4]) -> Transform {
        Transform { rotation: from_axes(matrix[0], matrix[1], matrix[2]), position: matrix[3] }
    }
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

fn normalized(a: [f32; 3]) -> Option<[f32; 3]> {
    let l = length(a);
    (l > 1e-6).then(|| scale(a, 1.0 / l))
}

/// The product of two turns: `b` first, then `a`.
pub fn multiply(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// `p` turned by the unit quaternion `q`.
fn rotate(q: [f32; 4], p: [f32; 3]) -> [f32; 3] {
    let axis = [q[0], q[1], q[2]];
    let t = scale(cross(axis, p), 2.0);
    add(add(p, scale(t, q[3])), cross(axis, t))
}

/// The turn whose images of x, y and z are these (an orthonormal frame;
/// a nearly orthonormal one is made so first).
pub fn from_axes(x: [f32; 3], y: [f32; 3], z: [f32; 3]) -> [f32; 4] {
    let (x, y, z) = orthonormal(x, y, z);
    // Shepperd's method on the matrix whose columns are x, y, z.
    let trace = x[0] + y[1] + z[2];
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(y[2] - z[1]) / s, (z[0] - x[2]) / s, (x[1] - y[0]) / s, 0.25 * s]
    } else if x[0] > y[1] && x[0] > z[2] {
        let s = (1.0 + x[0] - y[1] - z[2]).sqrt() * 2.0;
        [0.25 * s, (y[0] + x[1]) / s, (z[0] + x[2]) / s, (y[2] - z[1]) / s]
    } else if y[1] > z[2] {
        let s = (1.0 + y[1] - x[0] - z[2]).sqrt() * 2.0;
        [(y[0] + x[1]) / s, 0.25 * s, (z[1] + y[2]) / s, (z[0] - x[2]) / s]
    } else {
        let s = (1.0 + z[2] - x[0] - y[1]).sqrt() * 2.0;
        [(z[0] + x[2]) / s, (z[1] + y[2]) / s, 0.25 * s, (x[1] - y[0]) / s]
    };
    let l = (q.iter().map(|v| v * v).sum::<f32>()).sqrt().max(1e-9);
    q.map(|v| v / l)
}

/// A right-handed orthonormal frame near `x`, `y`, `z` (x kept, y made
/// square to it, z their cross product, flipped no matter how `z` lies).
fn orthonormal(x: [f32; 3], y: [f32; 3], z: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let x = normalized(x).or_else(|| normalized(cross(y, z))).unwrap_or([1.0, 0.0, 0.0]);
    let y = normalized(sub(y, scale(x, dot(x, y)))).or_else(|| normalized(cross(z, x))).unwrap_or_else(|| any_square(x));
    (x, y, cross(x, y))
}

/// Some unit vector square to the unit vector `x`.
fn any_square(x: [f32; 3]) -> [f32; 3] {
    let other = if x[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    normalized(cross(x, other)).unwrap_or([0.0, 0.0, 1.0])
}

/// The turn taking z to the direction `to`.
fn z_to(to: [f32; 3]) -> [f32; 4] {
    let Some(to) = normalized(to) else {
        return Transform::IDENTITY.rotation;
    };
    let x = any_square(to);
    from_axes(x, cross(to, x), to)
}

/// The groups a child of these type bits collides as; `None` to leave it
/// out.
pub fn membership(type_flags: u64) -> Option<u32> {
    let mut groups = 0;
    if type_flags & TYPE_MOVER != 0 {
        groups |= groups::STATIC_MOVER;
    }
    if type_flags & TYPE_WORLD != 0 {
        groups |= groups::STATIC_WORLD;
    }
    (groups != 0).then_some(groups)
}

/// What a bound gave.
#[derive(Debug, Default)]
pub struct Colliders {
    /// The colliders, in the world's space.
    pub colliders: Vec<ColliderDesc>,
    /// Triangles and primitives in them, and children left out by their
    /// type bits.
    pub triangles: usize,
    pub primitives: usize,
    pub left_out: usize,
}

/// The colliders of `bound` placed by `placed` (the map's bounds:
/// [`Transform::IDENTITY`]; an interior's: its instance's turn and place).
/// A bound that is no composite collides as both walker and world.
pub fn colliders(bound: &Bound, placed: &Transform, material: Material) -> Colliders {
    let mut out = Colliders::default();
    match &bound.shape {
        BoundShape::Composite(children) => {
            for child in children {
                let Some(membership) = membership(child.type_flags) else {
                    out.left_out += 1;
                    continue;
                };
                let at = placed.then(&Transform::of_matrix(&child.matrix));
                add_bound(&child.bound, &at, membership, material, &mut out);
            }
        }
        _ => add_bound(bound, placed, groups::STATIC_WORLD | groups::STATIC_MOVER, material, &mut out),
    }
    out
}

/// The colliders of a movable body's bound (a fragment's), in the body's
/// space, all of the groups `membership` meeting `filter`: every child,
/// whatever its type bits; a polygon mesh as the convex hull of its
/// vertices (a body's meshes collide as hulls), its primitives as they
/// are.
pub fn body_colliders(bound: &Bound, material: Material, membership: u32, filter: u32) -> Vec<ColliderDesc> {
    let mut out = Colliders::default();
    let mut add = |b: &Bound, at: &Transform| match &b.shape {
        BoundShape::Geometry(mesh) => {
            let rest = Geometry { polygons: mesh.polygons.iter().filter(|p| !matches!(p, Polygon::Triangle(_))).copied().collect(), ..mesh.clone() };
            add_mesh(&rest, at, &|shape, pose| ColliderDesc { shape, pose, material, membership, filter }, &mut out);
            let used: Vec<[f32; 3]> = mesh.vertices.iter().map(|&v| at.apply(v)).collect();
            if mesh.polygons.iter().any(|p| matches!(p, Polygon::Triangle(_))) && used.len() >= 4 {
                out.colliders.push(ColliderDesc { shape: Shape::ConvexHull { points: used }, pose: Pose::IDENTITY, material, membership, filter });
            }
        }
        _ => add_bound(b, at, membership, material, &mut out),
    };
    match &bound.shape {
        BoundShape::Composite(children) => children.iter().for_each(|c| add(&c.bound, &Transform::of_matrix(&c.matrix))),
        _ => add(bound, &Transform::IDENTITY),
    }
    for c in &mut out.colliders {
        c.filter = filter;
    }
    out.colliders
}

/// One child (not a composite) of the groups `membership`.
fn add_bound(bound: &Bound, at: &Transform, membership: u32, material: Material, out: &mut Colliders) {
    let collider = |shape: Shape, pose: Pose| ColliderDesc { shape, pose, material, membership, filter: groups::ALL };
    match &bound.shape {
        BoundShape::Geometry(mesh) => add_mesh(mesh, at, &collider, out),
        BoundShape::Box => {
            let middle = scale(add(bound.min, bound.max), 0.5);
            let half = scale(sub(bound.max, bound.min), 0.5);
            out.colliders.push(collider(Shape::Cuboid { half_extents: half }, Pose { position: at.apply(middle), rotation: at.rotation }));
            out.primitives += 1;
        }
        BoundShape::Round => {
            if let Some((shape, pose)) = round(bound) {
                let pose = Pose { position: at.apply(pose.position), rotation: multiply(at.rotation, pose.rotation) };
                out.colliders.push(collider(shape, pose));
                out.primitives += 1;
            }
        }
        BoundShape::Composite(_) | BoundShape::Other => {}
    }
}

/// A round primitive in its bound's space, sized by its box and margin
/// (`vg_content::bounds`): the axis of a capsule is the box's long side,
/// of a cylinder its one odd side, of a disc its short side. A tapered
/// capsule stands in as a capsule of its larger radius.
fn round(bound: &Bound) -> Option<(Shape, Pose)> {
    let middle = scale(add(bound.min, bound.max), 0.5);
    let half = scale(sub(bound.max, bound.min), 0.5);
    let radius = bound.margin;
    let (long, short) = (axis_by(half, f32::max), axis_by(half, f32::min));
    let along = |k: usize| std::array::from_fn::<f32, 3, _>(|i| if i == k { 1.0 } else { 0.0 });
    let shape = match bound.kind {
        bounds::KIND_SPHERE => (Shape::Ball { radius }, Pose::at(middle)),
        bounds::KIND_CAPSULE | bounds::KIND_TAPERED_CAPSULE => {
            let end = scale(along(long), (half[long] - radius).max(0.0));
            (Shape::Capsule { a: scale(end, -1.0), b: end, radius }, Pose::at(middle))
        }
        bounds::KIND_CYLINDER => {
            let odd = odd_axis(half);
            let others = (0..3).filter(|&k| k != odd).map(|k| half[k]).fold(0.0, f32::max);
            (Shape::Cylinder { half_height: half[odd], radius: others }, Pose { position: middle, rotation: z_to(along(odd)) })
        }
        bounds::KIND_DISC => (Shape::Cylinder { half_height: radius.max(half[short]), radius: half[long] }, Pose { position: middle, rotation: z_to(along(short)) }),
        _ => return None,
    };
    Some(shape)
}

/// The axis whose half extent `pick` chooses.
fn axis_by(half: [f32; 3], pick: fn(f32, f32) -> f32) -> usize {
    let chosen = half.iter().copied().fold(half[0], pick);
    half.iter().position(|&h| h == chosen).unwrap_or(0)
}

/// The axis whose half extent differs most from the other two (which
/// are equal for a cylinder).
fn odd_axis(half: [f32; 3]) -> usize {
    let spread = |k: usize| {
        let [a, b] = [(k + 1) % 3, (k + 2) % 3].map(|i| half[i]);
        (a - b).abs()
    };
    (0..3).min_by(|&a, &b| spread(a).total_cmp(&spread(b))).unwrap_or(1)
}

fn add_mesh(mesh: &Geometry, at: &Transform, collider: &dyn Fn(Shape, Pose) -> ColliderDesc, out: &mut Colliders) {
    let vertex = |n: u16| mesh.vertices.get(usize::from(n)).copied();
    let mut triangles = Vec::new();
    for polygon in &mesh.polygons {
        let shape = match *polygon {
            Polygon::Triangle(v) => {
                if v.iter().all(|&n| usize::from(n) < mesh.vertices.len()) {
                    triangles.push(v.map(u32::from));
                }
                continue;
            }
            Polygon::Sphere { centre, radius } => vertex(centre).map(|c| (Shape::Ball { radius }, Pose::at(at.apply(c)))),
            Polygon::Capsule { ends: [a, b], radius } => vertex(a).zip(vertex(b)).map(|(a, b)| segment(at.apply(a), at.apply(b), radius, false)),
            Polygon::Cylinder { ends: [a, b], radius } => vertex(a).zip(vertex(b)).map(|(a, b)| segment(at.apply(a), at.apply(b), radius, true)),
            Polygon::Box(corners) => corners.iter().map(|&c| vertex(c)).collect::<Option<Vec<_>>>().map(|c| box_of([c[0], c[1], c[2], c[3]], at)),
            Polygon::Other(_) => None,
        };
        if let Some((shape, pose)) = shape {
            out.colliders.push(collider(shape, pose));
            out.primitives += 1;
        }
    }
    if triangles.is_empty() {
        return;
    }
    // About the mesh's middle, so the vertices stay small numbers.
    let (low, high) = mesh.vertices.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), v| (std::array::from_fn(|k| lo[k].min(v[k])), std::array::from_fn(|k| hi[k].max(v[k]))));
    let middle = scale(add(low, high), 0.5);
    let vertices = mesh.vertices.iter().map(|&v| sub(v, middle)).collect();
    out.triangles += triangles.len();
    out.colliders.push(collider(Shape::TriMesh { vertices, triangles }, Pose { position: at.apply(middle), rotation: at.rotation }));
}

/// A capsule or a cylinder between two points of the world.
fn segment(a: [f32; 3], b: [f32; 3], radius: f32, cylinder: bool) -> (Shape, Pose) {
    let middle = scale(add(a, b), 0.5);
    if !cylinder {
        return (Shape::Capsule { a: sub(a, middle), b: sub(b, middle), radius }, Pose::at(middle));
    }
    let along = sub(b, a);
    (Shape::Cylinder { half_height: length(along) * 0.5, radius }, Pose { position: middle, rotation: z_to(along) })
}

/// A box polygon's corners (in its bound's space) as a turned box.
fn box_of(corners: [[f32; 3]; 4], at: &Transform) -> (Shape, Pose) {
    let (middle, edges) = bounds::box_frame(corners);
    let half_extents = edges.map(|e| (length(e) * 0.5).max(0.005));
    let turn = from_axes(edges[0], edges[1], edges[2]);
    (Shape::Cuboid { half_extents }, Pose { position: at.apply(middle), rotation: multiply(at.rotation, turn) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::bounds::Child;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
    }

    fn mesh(polygons: Vec<Polygon>, vertices: Vec<[f32; 3]>) -> Bound {
        Bound { kind: bounds::KIND_BVH, min: [-10.0; 3], max: [10.0; 3], margin: 0.0, shape: BoundShape::Geometry(Geometry { vertices, polygons, ..Geometry::default() }) }
    }

    fn composite(child: Bound, type_flags: u64, matrix: [[f32; 3]; 4]) -> Bound {
        Bound { kind: bounds::KIND_COMPOSITE, min: [-10.0; 3], max: [10.0; 3], margin: 0.0, shape: BoundShape::Composite(vec![Child { matrix, type_flags, include_flags: 0, bound: child }]) }
    }

    const IDENTITY: [[f32; 3]; 4] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]];

    #[test]
    fn type_bits_give_the_walker_and_world_groups() {
        assert_eq!(membership(0x3e), Some(groups::STATIC_MOVER | groups::STATIC_WORLD));
        assert_eq!(membership(0x3c), Some(groups::STATIC_WORLD));
        assert_eq!(membership(0x02), Some(groups::STATIC_MOVER));
        assert_eq!(membership(0x20), None);
    }

    #[test]
    fn a_triangle_mesh_stands_about_its_middle_where_it_was() {
        let bound = composite(mesh(vec![Polygon::Triangle([0, 1, 2])], vec![[100.0, 0.0, 0.0], [102.0, 0.0, 0.0], [100.0, 2.0, 0.0]]), 0x3e, IDENTITY);
        let out = colliders(&bound, &Transform::IDENTITY, Material::default());
        assert_eq!((out.triangles, out.colliders.len()), (1, 1));
        let ColliderDesc { shape: Shape::TriMesh { vertices, .. }, pose, .. } = &out.colliders[0] else { panic!("no mesh") };
        assert!(close(pose.position, [101.0, 1.0, 0.0]));
        assert!(close(add(vertices[1], pose.position), [102.0, 0.0, 0.0]));
    }

    #[test]
    fn a_childs_matrix_and_the_placement_move_its_shapes() {
        // The child's x axis turned to y (a quarter turn about z), moved
        // up by 5; the placement moves it by (10, 0, 0) unturned.
        let quarter = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 5.0]];
        let bound = composite(mesh(vec![Polygon::Sphere { centre: 0, radius: 0.5 }], vec![[2.0, 0.0, 0.0]]), 0x10, quarter);
        let placed = Transform { rotation: [0.0, 0.0, 0.0, 1.0], position: [10.0, 0.0, 0.0] };
        let out = colliders(&bound, &placed, Material::default());
        assert!(close(out.colliders[0].pose.position, [10.0, 2.0, 5.0]));
        assert_eq!(out.colliders[0].membership, groups::STATIC_WORLD);
    }

    #[test]
    fn a_box_polygon_becomes_a_turned_cuboid() {
        // A 2 x 4 x 6 box about (1, 1, 1), its corners as the title keeps
        // them (each pair's sum less the other's twice an edge).
        let c = |x: f32, y: f32, z: f32| [1.0 + x, 1.0 + y, 1.0 + z];
        let vertices = vec![c(-1.0, -2.0, -3.0), c(1.0, 2.0, -3.0), c(-1.0, 2.0, 3.0), c(1.0, -2.0, 3.0)];
        let out = colliders(&composite(mesh(vec![Polygon::Box([0, 1, 2, 3])], vertices), 0x3e, IDENTITY), &Transform::IDENTITY, Material::default());
        let ColliderDesc { shape: Shape::Cuboid { half_extents }, pose, .. } = &out.colliders[0] else { panic!("no box") };
        assert!(close(pose.position, [1.0, 1.0, 1.0]));
        // The box's own axes, turned, lie along the world's with the
        // half extents 1, 2 and 3 (in whichever order the corners give).
        let mut spans: Vec<[f32; 3]> = (0..3)
            .map(|k| {
                let mut axis = [0.0; 3];
                axis[k] = half_extents[k];
                rotate(pose.rotation, axis).map(f32::abs)
            })
            .collect();
        spans.sort_by(|a, b| a.iter().map(|v| v * v).sum::<f32>().total_cmp(&b.iter().map(|v| v * v).sum()));
        assert!(close(spans[0], [1.0, 0.0, 0.0]) && close(spans[1], [0.0, 2.0, 0.0]) && close(spans[2], [0.0, 0.0, 3.0]), "{spans:?}");
    }

    #[test]
    fn a_cylinder_lies_along_its_ends() {
        let out = colliders(&composite(mesh(vec![Polygon::Cylinder { ends: [0, 1], radius: 0.1 }], vec![[0.0; 3], [4.0, 0.0, 0.0]]), 0x10, IDENTITY), &Transform::IDENTITY, Material::default());
        let ColliderDesc { shape: Shape::Cylinder { half_height, .. }, pose, .. } = &out.colliders[0] else { panic!("no cylinder") };
        assert!((half_height - 2.0).abs() < 1e-5);
        assert!(close(rotate(pose.rotation, [0.0, 0.0, 1.0]), [1.0, 0.0, 0.0]));
    }

    fn round_bound(kind: u8, min: [f32; 3], max: [f32; 3], margin: f32) -> Bound {
        Bound { kind, min, max, margin, shape: BoundShape::Round }
    }

    #[test]
    fn round_primitives_take_their_sizes_from_box_and_margin() {
        let capsule = round(&round_bound(bounds::KIND_CAPSULE, [-0.1, -0.65, -0.1], [0.1, 0.65, 0.1], 0.1)).unwrap();
        let (Shape::Capsule { a, b, radius }, _) = capsule else { panic!("no capsule") };
        assert!(close(a, [0.0, -0.55, 0.0]) && close(b, [0.0, 0.55, 0.0]) && radius == 0.1);
        let cylinder = round(&round_bound(bounds::KIND_CYLINDER, [-0.13, -0.09, -0.13], [0.13, 0.09, 0.13], 0.02)).unwrap();
        let (Shape::Cylinder { half_height, radius }, pose) = cylinder else { panic!("no cylinder") };
        assert!((half_height - 0.09).abs() < 1e-6 && (radius - 0.13).abs() < 1e-6);
        assert!(close(rotate(pose.rotation, [0.0, 0.0, 1.0]).map(f32::abs), [0.0, 1.0, 0.0]));
        let disc = round(&round_bound(bounds::KIND_DISC, [-0.05, -0.235, -0.235], [0.05, 0.235, 0.235], 0.05)).unwrap();
        let (Shape::Cylinder { half_height, radius }, pose) = disc else { panic!("no disc") };
        assert!((half_height - 0.05).abs() < 1e-6 && (radius - 0.235).abs() < 1e-6);
        assert!(close(rotate(pose.rotation, [0.0, 0.0, 1.0]).map(f32::abs), [1.0, 0.0, 0.0]));
        let sphere = round(&round_bound(bounds::KIND_SPHERE, [0.96, -0.04, -0.04], [1.04, 0.04, 0.04], 0.04)).unwrap();
        assert!(matches!(sphere.0, Shape::Ball { radius } if radius == 0.04) && close(sphere.1.position, [1.0, 0.0, 0.0]));
    }

    #[test]
    fn children_of_other_kinds_are_left_out() {
        let out = colliders(&composite(mesh(vec![Polygon::Triangle([0, 1, 2])], vec![[0.0; 3]; 3]), 0x20, IDENTITY), &Transform::IDENTITY, Material::default());
        assert_eq!((out.colliders.len(), out.left_out), (0, 1));
    }

    #[test]
    fn turns_from_axes_and_back_agree() {
        let q = from_axes([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!(close(rotate(q, [1.0, 0.0, 0.0]), [0.0, 0.0, 1.0]));
        assert!(close(rotate(q, [0.0, 1.0, 0.0]), [1.0, 0.0, 0.0]));
        assert!(close(rotate(z_to([0.0, 3.0, 0.0]), [0.0, 0.0, 1.0]), [0.0, 1.0, 0.0]));
    }
}

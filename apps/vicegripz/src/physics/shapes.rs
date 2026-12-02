//! Collider shapes and surface materials in the app's own terms, and
//! their making into rapier's colliders: the game's bounds (boxes,
//! spheres, capsules, cylinders, convex pieces and triangle meshes) map
//! onto these one to one.

use rapier3d::prelude::*;

use super::{BodyDesc, Pose};

/// A collider's shape, in its own space (metres).
#[derive(Clone, Debug)]
pub enum Shape {
    /// A sphere of this radius about the origin.
    Ball { radius: f32 },
    /// A box of these half extents about the origin.
    Cuboid { half_extents: [f32; 3] },
    /// A capsule: the points within `radius` of the segment `a`-`b`.
    Capsule { a: [f32; 3], b: [f32; 3], radius: f32 },
    /// A cylinder along z, of this half height and radius.
    Cylinder { half_height: f32, radius: f32 },
    /// The convex hull of these points.
    ConvexHull { points: Vec<[f32; 3]> },
    /// Triangles over these vertices (each three vertex numbers).
    TriMesh { vertices: Vec<[f32; 3]>, triangles: Vec<[u32; 3]> },
}

impl Shape {
    /// Rapier's shape, or `None` where the data makes none (a hull of
    /// fewer than four points apart, a mesh without triangles).
    fn to_shared(&self) -> Option<SharedShape> {
        let shape = match self {
            Shape::Ball { radius } => SharedShape::ball(*radius),
            Shape::Cuboid { half_extents: [x, y, z] } => SharedShape::cuboid(*x, *y, *z),
            Shape::Capsule { a, b, radius } => SharedShape::capsule(Vector::from_array(*a), Vector::from_array(*b), *radius),
            Shape::Cylinder { half_height, radius } => cylinder_along_z(*half_height, *radius),
            Shape::ConvexHull { points } => {
                let points: Vec<Vector> = points.iter().map(|p| Vector::from_array(*p)).collect();
                SharedShape::convex_hull(&points)?
            }
            Shape::TriMesh { vertices, triangles } => {
                if triangles.is_empty() {
                    return None;
                }
                let vertices = vertices.iter().map(|p| Vector::from_array(*p)).collect();
                SharedShape::trimesh_with_flags(vertices, triangles.clone(), TriMeshFlags::FIX_INTERNAL_EDGES).ok()?
            }
        };
        Some(shape)
    }
}

/// Rapier's cylinders stand along y; the world's up is z.
fn cylinder_along_z(half_height: f32, radius: f32) -> SharedShape {
    let upright = rapier3d::math::Pose::from_parts(Vector::ZERO, Rotation::from_rotation_x(std::f32::consts::FRAC_PI_2));
    SharedShape::compound(vec![(upright, SharedShape::cylinder(half_height, radius))])
}

/// How a surface meets another: the game's material data gives both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// Coulomb friction, 0 (ice) up.
    pub friction: f32,
    /// Elasticity: 0 stops dead, 1 bounces back whole.
    pub restitution: f32,
    /// Kilograms per cubic metre, for a body whose mass is not stated.
    pub density: f32,
}

impl Default for Material {
    /// The solver's own (rapier's collider defaults), only where the
    /// title's materials file is not read.
    fn default() -> Self {
        Material { friction: 0.5, restitution: 0.0, density: 1.0 }
    }
}

/// A collider to make: its shape, where it stands on its body (or in the
/// world, standing alone), its surface and its collision groups.
#[derive(Clone, Debug)]
pub struct ColliderDesc {
    /// The shape.
    pub shape: Shape,
    /// Its place on its body, or in the world for a collider alone.
    pub pose: Pose,
    /// Its surface.
    pub material: Material,
    /// The group it is of (`groups::*`).
    pub membership: u32,
    /// The groups it meets.
    pub filter: u32,
}

impl ColliderDesc {
    /// A collider of `shape` at `pose`, of the default material, a member
    /// of `membership` that meets every group.
    pub fn new(shape: Shape, pose: Pose, membership: u32) -> ColliderDesc {
        ColliderDesc { shape, pose, material: Material::default(), membership, filter: super::groups::ALL }
    }

    /// Rapier's collider, tagged with its owner; `None` where the shape
    /// makes none.
    pub(super) fn build(&self, owner_tag: u128) -> Option<ColliderBuilder> {
        let groups = InteractionGroups::new(Group::from_bits_truncate(self.membership), Group::from_bits_truncate(self.filter), InteractionTestMode::And);
        Some(
            ColliderBuilder::new(self.shape.to_shared()?)
                .position(self.pose.to_rapier())
                .friction(self.material.friction)
                .restitution(self.material.restitution)
                .density(self.material.density)
                .collision_groups(groups)
                .user_data(owner_tag),
        )
    }
}

/// The mass a body is given in place of its colliders' (with its
/// centre of mass), where its description states one: the colliders'
/// own spread of mass, scaled to the stated mass, so the inertia keeps
/// their shape.
pub(super) fn stated_mass(desc: &BodyDesc, colliders: &[ColliderDesc]) -> Option<MassProperties> {
    if desc.mass.is_none() && desc.centre_of_mass.is_none() && desc.inertia.is_none() {
        return None;
    }
    if let (Some(mass), Some(centre), Some(inertia)) = (desc.mass, desc.centre_of_mass, desc.inertia) {
        return Some(MassProperties::new(Vector::from_array(centre), mass, Vector::from_array(inertia)));
    }
    let mut props: MassProperties = colliders
        .iter()
        .filter_map(|c| Some(c.shape.to_shared()?.mass_properties(c.material.density).transform_by(&c.pose.to_rapier())))
        .sum();
    if let Some(mass) = desc.mass {
        props.set_mass(mass, true);
    }
    if let Some(centre) = desc.centre_of_mass {
        props.local_com = Vector::from_array(centre);
    }
    Some(props)
}

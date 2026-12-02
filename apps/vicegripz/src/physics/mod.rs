//! The world's physics: rigid bodies, colliders and their stepping, over
//! the rapier solver. This module and its children are the only code that
//! names rapier; the rest of the app talks to [`Physics`] in its own terms
//! (plain arrays, [`Pose`], [`BodyId`]), world space, z up, metres.
//!
//! The simulation runs at a fixed step of [`FIXED_DT`], decoupled from
//! the frame rate: [`Physics::advance`] banks each frame's time and takes
//! as many whole steps as it holds (at most [`MAX_STEPS_PER_ADVANCE`], the
//! rest dropped so a stalled frame does not snowball). A frozen world
//! takes none: every body holds its pose until it is unfrozen or stepped
//! by hand ([`Physics::step_fixed`]).

pub mod collision;
mod shapes;
#[cfg(test)]
mod tests;
mod walk;

use rapier3d::prelude::*;

pub use shapes::{ColliderDesc, Material, Shape};
#[cfg(feature = "gui")]
pub use walk::{Walker, fall_speed};

/// One simulation step, in seconds: the solver runs at 60 Hz whatever
/// the frame rate.
pub const FIXED_DT: f32 = 1.0 / 60.0;

/// The most steps one [`Physics::advance`] takes; time beyond is dropped.
pub const MAX_STEPS_PER_ADVANCE: u32 = 4;

/// The world's gravity, metres per second squared, down the z axis.
pub const GRAVITY: f32 = -9.81;

/// Collision groups: what a collider is, as one bit each. A collider
/// meets another when each one's filter holds the other's group.
pub mod groups {
    /// The map's collision that vehicles and props meet (the title's
    /// type bit 0x10 and its kin).
    pub const STATIC_WORLD: u32 = 1 << 0;
    /// Dynamic props and fragments' pieces.
    pub const PROP: u32 = 1 << 1;
    /// Vehicles' chassis.
    pub const VEHICLE: u32 = 1 << 2;
    /// The camera's walking capsule and flying probe.
    pub const CAMERA: u32 = 1 << 3;
    /// The map's collision that a walker meets (the title's "mover"
    /// type bit, 0x02).
    pub const STATIC_MOVER: u32 = 1 << 8;
    /// What a wheel's ray meets: the ground and other vehicles.
    pub const WHEEL_RAY: u32 = STATIC_WORLD | VEHICLE;
    /// Every group.
    pub const ALL: u32 = u32::MAX;
}

/// A place and a turn in the world: the position in metres and the turn
/// as a unit quaternion `[x, y, z, w]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Where, in metres.
    pub position: [f32; 3],
    /// The turn, a unit quaternion `[x, y, z, w]`.
    pub rotation: [f32; 4],
}

impl Pose {
    /// No turn, at the origin.
    pub const IDENTITY: Pose = Pose { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] };

    /// No turn, at `position`.
    pub fn at(position: [f32; 3]) -> Pose {
        Pose { position, ..Pose::IDENTITY }
    }

    fn to_rapier(self) -> rapier3d::math::Pose {
        let [x, y, z, w] = self.rotation;
        let rotation = Rotation::from_xyzw(x, y, z, w).normalize();
        rapier3d::math::Pose::from_parts(Vector::from_array(self.position), rotation)
    }

    fn from_rapier(pose: &rapier3d::math::Pose) -> Pose {
        Pose { position: pose.translation.to_array(), rotation: pose.rotation.to_array() }
    }
}

/// A body in the simulation. Stale ids (the body was removed) answer
/// `None`, never another body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodyId(RigidBodyHandle);

/// A collider in the simulation, on a body or standing alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColliderId(ColliderHandle);

/// How a body moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    /// Moved by forces, contacts and joints.
    Dynamic,
    /// Moved by its owner to a target each step; pushes dynamic bodies,
    /// is not pushed.
    Kinematic,
    /// Never moves.
    Fixed,
}

/// Who removes a body or collider: the streamed region (freed when it
/// moves on) or the caller (never removed by the region).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Freed by [`Physics::clear_region`].
    Region,
    /// Kept until its owner removes it.
    Caller,
}

impl Owner {
    fn tag(self) -> u128 {
        match self {
            Owner::Region => 1,
            Owner::Caller => 2,
        }
    }
}

/// What a body is made with ([`Physics::add_body`]).
#[derive(Clone, Copy, Debug)]
pub struct BodyDesc {
    /// How it moves.
    pub kind: BodyKind,
    /// Where it starts.
    pub pose: Pose,
    /// Its mass in kilograms; `None` takes its colliders' at their
    /// materials' density.
    pub mass: Option<f32>,
    /// Its centre of mass in its own space; `None` takes its colliders'.
    pub centre_of_mass: Option<[f32; 3]>,
    /// Its principal moments of inertia about the centre of mass, along
    /// its own axes; `None` takes its colliders' (scaled to the mass).
    pub inertia: Option<[f32; 3]>,
    /// How strongly gravity pulls it (1 as usual).
    pub gravity_scale: f32,
    /// It starts asleep: it holds its pose until something touches it.
    pub asleep: bool,
    /// How fast its speed decays, per second.
    pub linear_damping: f32,
    /// How fast its spin decays, per second.
    pub angular_damping: f32,
    /// Continuous collision detection, for small fast bodies.
    pub ccd: bool,
    /// Who removes it.
    pub owner: Owner,
}

impl BodyDesc {
    /// A dynamic body at `pose`, its mass from its colliders, no damping
    /// (the title's data gives it where it is read), owned by the caller.
    pub fn dynamic(pose: Pose) -> BodyDesc {
        BodyDesc {
            kind: BodyKind::Dynamic,
            pose,
            mass: None,
            centre_of_mass: None,
            inertia: None,
            gravity_scale: 1.0,
            asleep: false,
            linear_damping: 0.0,
            angular_damping: 0.0,
            ccd: false,
            owner: Owner::Caller,
        }
    }
}

/// Where a ray met a collider ([`Physics::cast_ray`]).
#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    /// The collider met.
    pub collider: ColliderId,
    /// Its body, where it has one.
    pub body: Option<BodyId>,
    /// The distance along the ray (in units of the direction's length).
    pub distance: f32,
    /// The point met.
    pub point: [f32; 3],
    /// The surface's normal there.
    pub normal: [f32; 3],
}

/// The simulated world: its bodies, colliders and joints, the clock that
/// steps them and whether it is frozen.
pub struct Physics {
    world: PhysicsWorld,
    /// Time banked toward the next fixed step, in seconds.
    banked: f32,
    frozen: bool,
    /// Steps taken since the world was made.
    steps: u64,
    /// Bumped each time the region's bodies are cleared.
    region_generation: u64,
    /// Colliders added since the queries' tree last took them in (a step
    /// does that too).
    unindexed: Vec<ColliderHandle>,
    /// Bodies and colliders the solver turned off because their state
    /// went non-finite, since the world was made.
    quarantined: (usize, usize),
}

impl Default for Physics {
    fn default() -> Self {
        Physics::new()
    }
}

impl Physics {
    /// An empty world with the title's gravity, stepping at [`FIXED_DT`].
    pub fn new() -> Physics {
        let mut world = PhysicsWorld::new();
        world.gravity = Vector::new(0.0, 0.0, GRAVITY);
        world.integration_parameters.dt = FIXED_DT;
        Physics { world, banked: 0.0, frozen: false, steps: 0, region_generation: 0, unindexed: Vec::new(), quarantined: (0, 0) }
    }

    /// Whether the world is frozen: no steps, every body holding its pose.
    pub fn frozen(&self) -> bool {
        self.frozen
    }

    /// Freezes or unfreezes the world. Unfreezing starts the clock afresh
    /// (no time banked while frozen is spent).
    pub fn set_frozen(&mut self, frozen: bool) {
        self.frozen = frozen;
        self.banked = 0.0;
    }

    /// Steps taken since the world was made.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Bumped each time [`Physics::clear_region`] frees the region's
    /// bodies: callers that placed things on them can place them again.
    pub fn region_generation(&self) -> u64 {
        self.region_generation
    }

    /// Banks a frame's time and takes the whole fixed steps it holds,
    /// calling `before_step` ahead of each (with the step's length).
    /// Nothing happens while frozen. Returns the steps taken.
    pub fn advance(&mut self, frame_seconds: f32, before_step: &mut dyn FnMut(&mut Physics, f32)) -> u32 {
        if self.frozen {
            return 0;
        }
        self.banked += frame_seconds.max(0.0);
        let mut taken = 0;
        while self.banked >= FIXED_DT && taken < MAX_STEPS_PER_ADVANCE {
            self.banked -= FIXED_DT;
            before_step(self, FIXED_DT);
            self.step_once();
            taken += 1;
        }
        // Time a stall left beyond the cap is dropped, not owed.
        self.banked = self.banked.min(FIXED_DT);
        taken
    }

    /// Takes exactly `count` fixed steps, frozen or not (the self-test's
    /// `step:<n>`), calling `before_step` ahead of each.
    pub fn step_fixed(&mut self, count: u32, before_step: &mut dyn FnMut(&mut Physics, f32)) {
        for _ in 0..count {
            before_step(self, FIXED_DT);
            self.step_once();
        }
    }

    fn step_once(&mut self) {
        self.world.step();
        let quarantine = self.world.quarantine();
        self.quarantined.0 += quarantine.bodies().len();
        self.quarantined.1 += quarantine.colliders().len();
        self.steps += 1;
        self.unindexed.clear();
    }

    /// Puts the colliders added since the last step into the queries'
    /// tree, without moving anything. (Rapier's collision-only pass would
    /// do it too, but it takes the new bodies' changes for itself, and
    /// the next step then leaves those bodies out.)
    fn refresh_queries(&mut self) {
        let world = &mut self.world;
        for handle in self.unindexed.drain(..) {
            if let Some(collider) = world.colliders.get(handle) {
                world.broad_phase.set_aabb(&world.integration_parameters, handle, collider.compute_aabb());
            }
        }
    }

    /// Adds a body with its colliders; with a mass or centre of mass
    /// given, those replace what the colliders' densities would give.
    pub fn add_body(&mut self, desc: &BodyDesc, colliders: &[ColliderDesc]) -> BodyId {
        let kind = match desc.kind {
            BodyKind::Dynamic => RigidBodyBuilder::dynamic(),
            BodyKind::Kinematic => RigidBodyBuilder::kinematic_position_based(),
            BodyKind::Fixed => RigidBodyBuilder::fixed(),
        };
        let mut builder = kind
            .pose(desc.pose.to_rapier())
            .linear_damping(desc.linear_damping)
            .angular_damping(desc.angular_damping)
            .ccd_enabled(desc.ccd)
            .gravity_scale(desc.gravity_scale)
            .sleeping(desc.asleep)
            .user_data(desc.owner.tag());
        let stated = shapes::stated_mass(desc, colliders);
        if let Some(props) = stated {
            builder = builder.additional_mass_properties(props);
        }
        let handle = self.world.insert_body(builder);
        for collider in colliders {
            let Some(built) = collider.build(desc.owner.tag()) else {
                continue;
            };
            let built = if stated.is_some() { built.density(0.0) } else { built };
            let collider = self.world.insert_collider(built, Some(handle));
            self.unindexed.push(collider);
        }
        let world = &mut self.world;
        world.bodies[handle].recompute_mass_properties_from_colliders(&world.colliders);
        BodyId(handle)
    }

    /// Adds a collider that stands alone (the map's collision): it never
    /// moves.
    pub fn add_static(&mut self, collider: &ColliderDesc, owner: Owner) -> Option<ColliderId> {
        let built = collider.build(owner.tag())?;
        let handle = self.world.insert_collider(built, None);
        self.unindexed.push(handle);
        Some(ColliderId(handle))
    }

    /// Removes a body with its colliders and joints. Whether it was there.
    pub fn remove_body(&mut self, body: BodyId) -> bool {
        self.world.remove_body(body.0).is_some()
    }

    /// Removes a collider. Whether it was there.
    pub fn remove_collider(&mut self, collider: ColliderId) -> bool {
        self.world.remove_collider(collider.0).is_some()
    }

    /// Frees every body and collider the region owns (the region moved
    /// on), and bumps [`Physics::region_generation`].
    pub fn clear_region(&mut self) {
        let region = Owner::Region.tag();
        let bodies: Vec<RigidBodyHandle> = self.world.rigid_bodies().filter(|(_, b)| b.user_data == region).map(|(h, _)| h).collect();
        for body in bodies {
            self.world.remove_body(body);
        }
        let loose: Vec<ColliderHandle> =
            self.world.all_colliders().filter(|(_, c)| c.parent().is_none() && c.user_data == region).map(|(h, _)| h).collect();
        for collider in loose {
            self.world.remove_collider(collider);
        }
        self.region_generation += 1;
    }

    /// The body's pose, while it is there.
    pub fn body_pose(&self, body: BodyId) -> Option<Pose> {
        self.world.bodies.get(body.0).map(|b| Pose::from_rapier(b.position()))
    }

    /// Puts a body somewhere at once (a teleport: no sweep, woken).
    pub fn set_pose(&mut self, body: BodyId, pose: Pose) {
        if let Some(b) = self.world.bodies.get_mut(body.0) {
            b.set_position(pose.to_rapier(), true);
        }
    }

    /// Where a kinematic body is to be after the next step.
    pub fn set_kinematic_target(&mut self, body: BodyId, pose: Pose) {
        if let Some(b) = self.world.bodies.get_mut(body.0) {
            b.set_next_kinematic_position(pose.to_rapier());
        }
    }

    /// A body's speed and spin: metres a second, radians a second about
    /// each axis.
    pub fn velocity(&self, body: BodyId) -> Option<([f32; 3], [f32; 3])> {
        self.world.bodies.get(body.0).map(|b| (b.linvel().to_array(), b.angvel().to_array()))
    }

    /// A body's mass in kilograms.
    pub fn mass(&self, body: BodyId) -> Option<f32> {
        self.world.bodies.get(body.0).map(|b| b.mass())
    }

    /// Sets a body's speed and spin (woken).
    pub fn set_velocity(&mut self, body: BodyId, linear: [f32; 3], angular: [f32; 3]) {
        if let Some(b) = self.world.bodies.get_mut(body.0) {
            b.set_linvel(Vector::from_array(linear), true);
            b.set_angvel(Vector::from_array(angular), true);
        }
    }

    /// Gives a body a push (newton seconds) at a point of the world.
    pub fn apply_impulse(&mut self, body: BodyId, impulse: [f32; 3], at: [f32; 3]) {
        if let Some(b) = self.world.bodies.get_mut(body.0) {
            b.apply_impulse_at_point(Vector::from_array(impulse), Vector::from_array(at), true);
        }
    }

    /// The first collider of the `groups` mask a ray meets within
    /// `max_distance` (in units of `direction`'s length), skipping
    /// `exclude`'s colliders.
    pub fn cast_ray(&mut self, origin: [f32; 3], direction: [f32; 3], max_distance: f32, groups: u32, exclude: Option<BodyId>) -> Option<RayHit> {
        let mut filter = QueryFilter::default().groups(InteractionGroups::new(Group::ALL, Group::from_bits_truncate(groups), InteractionTestMode::And));
        if let Some(body) = exclude {
            filter = filter.exclude_rigid_body(body.0);
        }
        self.refresh_queries();
        let ray = Ray::new(Vector::from_array(origin), Vector::from_array(direction));
        let query = self.world.query_pipeline_with_filter(filter);
        let (handle, hit) = query.cast_ray_and_get_normal(&ray, max_distance, true)?;
        Some(RayHit {
            collider: ColliderId(handle),
            body: self.world.colliders.get(handle).and_then(|c| c.parent()).map(BodyId),
            distance: hit.time_of_impact,
            point: ray.point_at(hit.time_of_impact).to_array(),
            normal: hit.normal.to_array(),
        })
    }

    /// Bodies and colliders the solver turned off (their state went
    /// non-finite) since the world was made.
    pub fn quarantined(&self) -> (usize, usize) {
        self.quarantined
    }

    /// Bodies and colliders in the world now.
    pub fn counts(&self) -> (usize, usize) {
        (self.world.bodies.len(), self.world.colliders.len())
    }

    /// Every dynamic body that is awake, with its pose: what the renderer
    /// moves this frame.
    pub fn moving(&self) -> impl Iterator<Item = (BodyId, Pose)> + '_ {
        self.world.active_bodies().filter(|(_, b)| b.is_dynamic()).map(|(h, b)| (BodyId(h), Pose::from_rapier(b.position())))
    }

    /// A query over the world's colliders that may move bodies: for the
    /// child modules (the vehicles' ray-cast controller writes the
    /// chassis' forces through it).
    #[allow(dead_code)] // its user, `vehicle.rs`, lands with the vehicles
    fn query_mut<'a>(&'a mut self, filter: QueryFilter<'a>) -> QueryPipelineMut<'a> {
        self.refresh_queries();
        let world = &mut self.world;
        world.broad_phase.as_query_pipeline_mut(world.narrow_phase.query_dispatcher(), &mut world.bodies, &mut world.colliders, filter)
    }
}

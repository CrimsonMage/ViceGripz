//! A vehicle on its wheels: a chassis body held up and driven by
//! ray-cast wheels (rapier's `DynamicRayCastVehicleController`). Each
//! wheel casts down from where its suspension meets the chassis; the
//! spring, the dampers and the grip push the chassis. The vehicle's own
//! numbers come from the caller (`gui/world/traffic`, from the title's
//! handling); this module only puts them into the solver.
//!
//! Axes: the vehicle's +y is forward and +z up (the models' own space).

use rapier3d::control::{DynamicRayCastVehicleController, WheelTuning};
use rapier3d::prelude::*;

use super::{BodyDesc, BodyId, ColliderDesc, Physics, Pose, Shape, groups};

/// A wheel's suspension and grip, in the solver's terms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Suspension {
    /// The spring's length at rest and how far it may travel (metres).
    pub rest_length: f32,
    pub travel: f32,
    /// The spring: acceleration of the chassis per metre compressed, per
    /// wheel (the solver multiplies by the chassis' mass).
    pub stiffness: f32,
    /// The dampers while compressing and while extending (per second).
    pub compression: f32,
    pub relaxation: f32,
    /// The tyre's grip (a friction coefficient).
    pub grip: f32,
}

/// A wheel: its middle at rest in the vehicle's space, its radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheelSpec {
    pub middle: [f32; 3],
    pub radius: f32,
    pub steered: bool,
    /// Its share of the engine's force (0 for a wheel not driven).
    pub drive_share: f32,
    pub suspension: Suspension,
}

/// What a vehicle is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleSpec {
    pub pose: Pose,
    /// Kilograms, and the centre of mass in the vehicle's space.
    pub mass: f32,
    pub centre_of_mass: [f32; 3],
    /// The body's box in its space (its collider), and how its inertia
    /// is scaled from the box's.
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub inertia_scale: [f32; 3],
    pub wheels: Vec<WheelSpec>,
}

/// What a driver does this step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Controls {
    /// The engine's force at the wheels in newtons (negative backward).
    pub engine: f32,
    /// The steered wheels' angle in radians (positive to the left).
    pub steering: f32,
    /// The brakes' impulse a wheel may take each step (newton seconds).
    pub brake: f32,
}

/// A wheel's state, for drawing it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheelState {
    pub in_contact: bool,
    /// Its middle's drop below rest, metres.
    pub drop: f32,
    /// How far it has rolled (radians) and its steering angle.
    pub rotation: f32,
    pub steering: f32,
}

/// A vehicle in the world.
pub struct Vehicle {
    body: BodyId,
    controller: DynamicRayCastVehicleController,
    specs: Vec<WheelSpec>,
}

fn vector(v: [f32; 3]) -> Vector {
    Vector::new(v[0], v[1], v[2])
}

impl Vehicle {
    /// Puts the vehicle into the world: its chassis (the body's box above
    /// the wheels' middles, of group VEHICLE) and its wheels.
    pub fn add(physics: &mut Physics, spec: &VehicleSpec) -> Vehicle {
        let floor = spec.wheels.iter().map(|w| w.middle[2]).fold(spec.low[2], f32::max);
        let (low, high) = ([spec.low[0], spec.low[1], floor.min(spec.high[2] - 0.2)], spec.high);
        let half: [f32; 3] = std::array::from_fn(|k| ((high[k] - low[k]) * 0.5).max(0.05));
        let middle: [f32; 3] = std::array::from_fn(|k| (high[k] + low[k]) * 0.5);
        let mut chassis = ColliderDesc::new(Shape::Cuboid { half_extents: half }, Pose::at(middle), groups::VEHICLE);
        chassis.filter = groups::STATIC_WORLD | groups::PROP | groups::VEHICLE;
        let desc = BodyDesc { mass: Some(spec.mass), centre_of_mass: Some(spec.centre_of_mass), linear_damping: 0.0, angular_damping: 0.0, ..BodyDesc::dynamic(spec.pose) };
        let body = physics.add_body(&desc, &[chassis]);
        scale_inertia(physics, body, spec, half);
        let mut controller = DynamicRayCastVehicleController::new(body.0);
        (controller.index_up_axis, controller.index_forward_axis) = (2, 1);
        for w in &spec.wheels {
            let s = w.suspension;
            let tuning = WheelTuning {
                suspension_stiffness: s.stiffness,
                suspension_compression: s.compression,
                suspension_damping: s.relaxation,
                max_suspension_travel: s.travel,
                side_friction_stiffness: 1.0,
                friction_slip: s.grip,
                // The handling states no limit.
                max_suspension_force: f32::MAX,
            };
            // The suspension meets the chassis above the wheel's middle at
            // rest by the spring's compression under the vehicle's weight.
            let sag = 9.81 / (spec.wheels.len() as f32 * s.stiffness.max(1e-3));
            let joint = [w.middle[0], w.middle[1], w.middle[2] + (s.rest_length - sag).max(0.0)];
            controller.add_wheel(vector(joint), Vector::new(0.0, 0.0, -1.0), Vector::new(1.0, 0.0, 0.0), s.rest_length, w.radius, &tuning);
        }
        Vehicle { body, controller, specs: spec.wheels.clone() }
    }

    /// Takes the vehicle out of the world.
    pub fn remove(self, physics: &mut Physics) {
        physics.remove_body(self.body);
    }

    /// Before a step: the driver's controls on the wheels, and the
    /// wheels' forces on the chassis.
    pub fn update(&mut self, physics: &mut Physics, controls: Controls, dt: f32) {
        for (wheel, spec) in self.controller.wheels_mut().iter_mut().zip(&self.specs) {
            wheel.engine_force = controls.engine * spec.drive_share;
            wheel.steering = if spec.steered { controls.steering } else { 0.0 };
            wheel.brake = controls.brake;
        }
        if physics.world.bodies.get(self.body.0).is_none() {
            return;
        }
        let filter = QueryFilter::new().exclude_rigid_body(self.body.0).groups(InteractionGroups::new(
            Group::from_bits_truncate(groups::VEHICLE),
            Group::from_bits_truncate(groups::WHEEL_RAY),
            InteractionTestMode::And,
        ));
        let queries = physics.query_mut(filter);
        self.controller.update_vehicle(dt, queries);
    }

    /// Where the chassis is.
    pub fn pose(&self, physics: &Physics) -> Option<Pose> {
        physics.body_pose(self.body)
    }

    /// Its speed along its forward axis (metres a second, negative
    /// backward).
    pub fn speed(&self) -> f32 {
        self.controller.current_vehicle_speed
    }

    /// The wheels' states.
    pub fn wheels(&self) -> Vec<WheelState> {
        self.controller
            .wheels()
            .iter()
            .map(|w| WheelState {
                in_contact: w.raycast_info().is_in_contact,
                drop: w.raycast_info().suspension_length - w.suspension_rest_length,
                rotation: w.rotation,
                steering: w.steering,
            })
            .collect()
    }

    /// Its wheels touching the ground.
    pub fn grounded(&self) -> usize {
        self.controller.wheels().iter().filter(|w| w.raycast_info().is_in_contact).count()
    }
}

/// Scales the chassis' inertia by the vehicle's multipliers: a box's
/// inertia of the vehicle's mass, times `inertia_scale` per axis.
fn scale_inertia(physics: &mut Physics, body: BodyId, spec: &VehicleSpec, half: [f32; 3]) {
    let [x, y, z] = half.map(|h| (2.0 * h).powi(2));
    let box_inertia = [(y + z) / 12.0, (x + z) / 12.0, (x + y) / 12.0];
    let principal: [f32; 3] = std::array::from_fn(|k| spec.mass * box_inertia[k] * spec.inertia_scale[k].max(0.05));
    let world = &mut physics.world;
    if let Some(b) = world.bodies.get_mut(body.0) {
        let props = MassProperties::new(vector(spec.centre_of_mass), spec.mass, vector(principal));
        b.set_additional_mass_properties(props, true);
    }
    if let Some(b) = world.bodies.get_mut(body.0) {
        b.recompute_mass_properties_from_colliders(&world.colliders);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Owner;
    use super::*;

    /// A car of 1,300 kg on four wheels of 0.33 m, its springs carrying
    /// it at half their 0.26 m travel, on flat ground at z = 0.
    fn car(physics: &mut Physics) -> Vehicle {
        let mut ground = ColliderDesc::new(Shape::Cuboid { half_extents: [200.0, 200.0, 1.0] }, Pose::at([0.0, 0.0, -1.0]), groups::STATIC_WORLD);
        ground.filter = groups::ALL;
        physics.add_static(&ground, Owner::Caller);
        let stiffness = 9.81 / (4.0 * 0.13);
        let suspension = Suspension { rest_length: 0.26, travel: 0.26, stiffness, compression: 1.0, relaxation: 2.5, grip: 1.6 };
        let wheel = |x: f32, y: f32| WheelSpec { middle: [x, y, -0.3], radius: 0.33, steered: y > 0.0, drive_share: if y < 0.0 { 0.5 } else { 0.0 }, suspension };
        let spec = VehicleSpec {
            pose: Pose::at([0.0, 0.0, 1.0]),
            mass: 1300.0,
            centre_of_mass: [0.0, 0.0, 0.0],
            low: [-0.9, -2.2, -0.6],
            high: [0.9, 2.2, 0.8],
            inertia_scale: [1.0; 3],
            wheels: vec![wheel(-0.8, 1.4), wheel(0.8, 1.4), wheel(-0.8, -1.3), wheel(0.8, -1.3)],
        };
        Vehicle::add(physics, &spec)
    }

    fn run(physics: &mut Physics, vehicle: &mut Vehicle, controls: Controls, steps: u32) {
        physics.step_fixed(steps, &mut |p, dt| vehicle.update(p, controls, dt));
    }

    #[test]
    fn a_car_settles_on_its_four_wheels() {
        let mut physics = Physics::new();
        let mut vehicle = car(&mut physics);
        run(&mut physics, &mut vehicle, Controls::default(), 240);
        assert_eq!(vehicle.grounded(), 4);
        let z = vehicle.pose(&physics).unwrap().position[2];
        // The wheels' middles 0.3 m below the body's origin, 0.33 m above the ground.
        assert!((0.4..0.8).contains(&z), "rests at {z}");
    }

    #[test]
    fn the_engine_drives_it_forward_and_the_brakes_stop_it() {
        let mut physics = Physics::new();
        let mut vehicle = car(&mut physics);
        run(&mut physics, &mut vehicle, Controls::default(), 120);
        run(&mut physics, &mut vehicle, Controls { engine: 4000.0, ..Controls::default() }, 180);
        let moving = vehicle.speed();
        let y = vehicle.pose(&physics).unwrap().position[1];
        assert!(moving > 3.0 && y > 3.0, "speed {moving}, at {y}");
        run(&mut physics, &mut vehicle, Controls { brake: 1300.0 / 4.0 * 9.81 * 0.8 / 60.0, ..Controls::default() }, 300);
        assert!(vehicle.speed().abs() < moving * 0.25, "still {} of {moving}", vehicle.speed());
    }
}

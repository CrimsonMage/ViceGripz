//! A vehicle's handling (`vg_content::vehicles::Handling`, the title's)
//! put into the solver's terms (`physics::vehicle`), and its engine and
//! brakes driven by a driver's throttle, brake and steering.
//!
//! What the title's data gives is used as it is: the mass, the centre of
//! mass, the inertia's multipliers, the per-axle suspension travel
//! (upper and lower limits) and dampers, the axles' grip, the steering
//! lock, the brake force, the drive bias, the gear ratios. Where it holds
//! no value the solver needs, a stand-in is used; each is UNTRACED and
//! named in [`untraced`]:
//!
//! - the spring rate (no member names it): the stiffness that lets the
//!   vehicle's weight compress the springs by half their travel;
//! - the dampers' values are taken as shares of the critical damping;
//! - the grip's greatest value is the tyre's friction coefficient;
//! - the brake force is a deceleration in g, the steering lock radians,
//!   a drive bias of 0 at the front a rear-driven vehicle (as the older
//!   handling read them);
//! - the engine's torque, highest revolutions, final drive and top speed
//!   are read by their values, not by names (`vehicles::member`); the
//!   force at the wheels is torque × gear × final drive / wheel radius,
//!   no losses; the gear is the lowest that keeps the engine under its
//!   highest revolutions;
//! - the wheels are where the model's wheel bones put them, of the radius
//!   the assembly guesses (`assembly::wheel_radius`).

use vg_content::vehicles::{Axle, Handling};

use super::models::Assembled;
use crate::physics::Pose;
use crate::physics::vehicle::{Controls, Suspension, VehicleSpec, WheelSpec};

const GRAVITY: f32 = 9.81;

/// The stand-ins used where the title's data holds no value, in words
/// (the side panel and the reports list them).
pub fn untraced() -> &'static [&'static str] {
    &[
        "spring rate: weight compresses the springs by half their travel",
        "dampers: the handling's values as shares of critical damping",
        "tyre friction: the axle's greatest grip value",
        "brake force read as a deceleration in g; steering lock as radians",
        "drive bias 0 at the front read as rear-driven",
        "engine torque, revolutions, final drive, top speed: read by value",
        "wheel radius: the assembly's guess",
    ]
}

/// The axle a wheel at `y` (forward) belongs to: the front's (mask bit 1)
/// for the front half, the rear's (bit 4) for the rest, else the first.
fn axle_for(handling: &Handling, front: bool) -> Option<&Axle> {
    let wanted = if front { 1 } else { 4 };
    handling.axles.iter().find(|a| a.mask & wanted != 0).or(handling.axles.first())
}

/// The suspension of a wheel on `axle` of a vehicle on `wheels` wheels.
/// Without an axle record (none seen: every class chain has one) the
/// values are UNTRACED fallbacks.
fn suspension(axle: Option<&Axle>, wheels: usize) -> Suspension {
    let (upper, lower) = axle.map_or((0.1, -0.1), |a| (a.upper, a.lower));
    let travel = (upper - lower).max(0.05);
    let sag = travel * 0.5;
    let stiffness = GRAVITY / (wheels.max(1) as f32 * sag);
    let critical = 2.0 * (wheels.max(1) as f32 * stiffness).sqrt() / wheels.max(1) as f32;
    let (compression, rebound) = axle.map_or((0.3, 0.5), |a| (a.compression_damping, a.rebound_damping));
    let grip = axle.map(|a| a.grip_max).filter(|&g| g > 0.0).unwrap_or(1.0);
    Suspension { rest_length: travel, travel, stiffness, compression: compression * critical, relaxation: rebound * critical, grip }
}

/// The front wheels' share of the drive (see the module's comment).
fn front_share(h: &Handling) -> f32 {
    let (f, r) = (h.drive_bias_front.max(0.0), h.drive_bias_rear.max(0.0));
    if f + r <= 0.0 { 0.0 } else if r <= 0.0 { f.min(1.0) } else { f / (f + r) }
}

/// The solver's vehicle for a model and its handling, standing at `pose`.
pub fn spec(handling: &Handling, a: &Assembled, pose: Pose) -> VehicleSpec {
    let middle_y = (a.low[1] + a.high[1]) * 0.5;
    let fronts = a.wheels.iter().filter(|w| w[1] >= middle_y).count().max(1);
    let rears = (a.wheels.len() - a.wheels.iter().filter(|w| w[1] >= middle_y).count()).max(1);
    let share = front_share(handling);
    let wheels = a
        .wheels
        .iter()
        .map(|&middle| {
            let front = middle[1] >= middle_y;
            let drive_share = if front { share / fronts as f32 } else { (1.0 - share) / rears as f32 };
            WheelSpec { middle, radius: a.wheel_radius, steered: front, drive_share, suspension: suspension(axle_for(handling, front), a.wheels.len()) }
        })
        .collect();
    VehicleSpec {
        pose,
        mass: handling.mass,
        centre_of_mass: handling.centre_of_mass,
        low: a.low,
        high: a.high,
        inertia_scale: handling.inertia,
        wheels,
    }
}

/// A driver's wishes: throttle from -1 (back) to 1, brake from 0 to 1,
/// steering from -1 (right) to 1 (left).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Driver {
    pub throttle: f32,
    pub brake: f32,
    pub steering: f32,
}

/// The engine's force at the wheels for a forward gear at `speed`: the
/// lowest gear that keeps the engine under its highest revolutions, none
/// past the top speed.
fn forward_force(h: &Handling, speed: f32, radius: f32) -> f32 {
    if h.top_speed > 0.0 && speed >= h.top_speed {
        return 0.0;
    }
    let wheel_rpm = speed.max(0.0) / (std::f32::consts::TAU * radius) * 60.0;
    let gears = h.gear_ratios.iter().skip(1).copied();
    let ratio = gears.clone().find(|g| wheel_rpm * g * h.final_drive < h.engine_rpm).or(gears.last()).unwrap_or(0.0);
    h.engine_torque * ratio * h.final_drive / radius
}

/// The controls for `driver` in a vehicle of handling `h` going `speed`
/// (forward), with wheels of `radius`, over `wheels` wheels, a step of
/// `dt`.
pub fn controls(h: &Handling, driver: Driver, speed: f32, radius: f32, wheels: usize, dt: f32) -> Controls {
    let reverse = h.gear_ratios.first().copied().filter(|r| *r < 0.0).unwrap_or(-3.0);
    let engine = if driver.throttle > 0.0 {
        forward_force(h, speed, radius) * driver.throttle
    } else if driver.throttle < 0.0 && speed < 1.0 {
        h.engine_torque * reverse.abs() * h.final_drive / radius * driver.throttle
    } else {
        0.0
    };
    // Throttle back while moving forward brakes.
    let braking = driver.brake.max(if driver.throttle < 0.0 && speed >= 1.0 { -driver.throttle } else { 0.0 });
    let mass_share = h.mass.max(1.0) / wheels.max(1) as f32;
    let brake = braking * h.brake_force * GRAVITY * mass_share * dt;
    Controls { engine, steering: driver.steering * h.steering_lock, brake }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn akane() -> Handling {
        let axle = |mask| Axle { mask, compression_damping: 0.26, rebound_damping: 0.645, upper: 0.125, lower: -0.135, raise: 0.01, anti_roll: 0.0, grip_max: 1.59, grip_min: 1.28 };
        Handling {
            mass: 1295.0,
            steering_lock: 0.7,
            brake_force: 0.33,
            gear_ratios: vec![-3.55, 4.58, 2.96, 1.91, 1.44, 1.05, 0.87],
            engine_torque: 230.0,
            engine_rpm: 9000.0,
            final_drive: 3.6,
            top_speed: 63.2,
            axles: vec![axle(1), axle(4)],
            inertia: [1.18, 1.485, 1.41],
            ..Handling::default()
        }
    }

    #[test]
    fn the_springs_carry_the_weight_at_half_their_travel() {
        let s = suspension(axle_for(&akane(), true), 4);
        assert!((s.travel - 0.26).abs() < 1e-5);
        // Four wheels compressed by half the travel hold g.
        assert!((4.0 * s.stiffness * s.travel * 0.5 - GRAVITY).abs() < 1e-3);
        assert_eq!(s.grip, 1.59);
        assert!(s.relaxation > s.compression);
    }

    #[test]
    fn the_engine_shifts_up_and_stops_pushing_at_top_speed() {
        let h = akane();
        let first = forward_force(&h, 0.0, 0.33);
        assert!((first - 230.0 * 4.58 * 3.6 / 0.33).abs() < 1.0);
        assert!(forward_force(&h, 30.0, 0.33) < first);
        assert_eq!(forward_force(&h, 64.0, 0.33), 0.0);
    }

    #[test]
    fn a_vehicle_without_bias_is_driven_at_the_rear() {
        let h = akane();
        assert_eq!(front_share(&h), 0.0);
        let c = controls(&h, Driver { throttle: 1.0, brake: 0.0, steering: 1.0 }, 0.0, 0.33, 4, 1.0 / 60.0);
        assert!(c.engine > 0.0 && c.brake == 0.0);
        assert_eq!(c.steering, 0.7);
        // Throttle back at speed brakes instead of driving backward.
        let back = controls(&h, Driver { throttle: -1.0, ..Driver::default() }, 10.0, 0.33, 4, 1.0 / 60.0);
        assert!(back.engine == 0.0 && back.brake > 0.0);
    }
}

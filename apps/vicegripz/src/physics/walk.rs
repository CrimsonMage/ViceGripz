//! A capsule that walks on the collision world: gravity, steps and
//! stairs, slopes too steep to climb, walls slid along. The camera's Walk
//! mode rides it, and Fly with collision uses its sweep without gravity.

use rapier3d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
use rapier3d::prelude::*;

use super::{Physics, groups};

/// The walker's body: a capsule standing on its lowest point, the eye
/// near its top. Its sizes are the title's ped capsule's
/// ([`Walker::from_ped`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walker {
    /// The capsule's radius, metres.
    pub radius: f32,
    /// Its height from the feet to the top of the head.
    pub height: f32,
    /// The eye above the feet.
    pub eye_height: f32,
    /// The highest step climbed without a jump.
    pub step: f32,
    /// What it collides with (`groups::*`).
    pub filter: u32,
}

impl Walker {
    /// The walker of a ped capsule (`vg_content::physdata::PedCapsule`):
    /// its radius; its top at the root's height above the ground plus the
    /// head's above the root; steps up to the capsule's foot above the
    /// ground (`KneeHeight`: below it the title's ground probe carries the
    /// ped). The eye at the middle of the head's sphere is a stand-in (no
    /// eye height is read). The steepest slope walked is rapier's own
    /// default: the title's is not traced.
    pub fn from_ped(ped: &vg_content::physdata::PedCapsule) -> Walker {
        let height = ped.ground_to_root + ped.head_height;
        Walker { radius: ped.radius, height, eye_height: height - ped.radius, step: ped.knee_height, filter: groups::STATIC_MOVER | groups::PROP | groups::VEHICLE }
    }
}

/// Where a move ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved {
    /// The feet's new place.
    pub feet: [f32; 3],
    /// Whether the feet stand on something.
    pub grounded: bool,
}

impl Walker {
    fn shape(&self) -> SharedShape {
        let half = ((self.height - 2.0 * self.radius) * 0.5).max(0.01);
        SharedShape::capsule_z(half, self.radius)
    }

    /// The capsule's middle when the feet stand at `feet`.
    fn middle(&self, feet: [f32; 3]) -> Vector {
        Vector::new(feet[0], feet[1], feet[2] + self.height * 0.5)
    }

    fn controller(&self, gravity: bool) -> KinematicCharacterController {
        KinematicCharacterController {
            up: Vector::Z,
            autostep: gravity.then_some(CharacterAutostep { max_height: CharacterLength::Absolute(self.step), ..CharacterAutostep::default() }),
            snap_to_ground: gravity.then_some(CharacterLength::Absolute(self.step)),
            ..KinematicCharacterController::default()
        }
    }
}

impl Physics {
    /// Moves a walker whose feet stand at `feet` by `desired` (metres,
    /// gravity's fall already in it) over `dt` seconds: up steps and
    /// stairs, along walls, not up slopes too steep. With `gravity` false
    /// (flying), only the sweep: no steps, no snapping to the ground.
    pub fn move_walker(&mut self, walker: &Walker, feet: [f32; 3], desired: [f32; 3], dt: f32, gravity: bool) -> Moved {
        self.refresh_queries();
        let filter = QueryFilter::default().groups(InteractionGroups::new(Group::ALL, Group::from_bits_truncate(walker.filter), InteractionTestMode::And));
        let query = self.world.query_pipeline_with_filter(filter);
        let shape = walker.shape();
        let at = rapier3d::math::Pose::from_translation(walker.middle(feet));
        let moved = walker.controller(gravity).move_shape(dt, &query, &*shape, &at, Vector::from_array(desired), |_| {});
        let t = moved.translation;
        Moved { feet: [feet[0] + t.x, feet[1] + t.y, feet[2] + t.z], grounded: moved.grounded }
    }
}

/// A walker's vertical speed after `dt` seconds of falling (or standing,
/// which stops the fall), capped at a skydiver's.
pub fn fall_speed(speed: f32, grounded: bool, dt: f32) -> f32 {
    if grounded {
        return super::GRAVITY * dt;
    }
    (speed + super::GRAVITY * dt).max(-55.0)
}

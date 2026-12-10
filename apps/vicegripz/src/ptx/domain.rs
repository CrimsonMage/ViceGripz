//! Points in an emitter rule's domains (`ptxDomain`): where a particle
//! is created and the point it heads for (the evaluator's feed 61, Q1,
//! read from the title's domain classes). A domain is a box, a sphere or
//! a cylinder, placed, turned and sized by its keyframe properties at
//! the emitter's time: position, rotation (degrees), outer size (+0x88)
//! and inner size (+0xc8), all but the rotation scaled by the emitter's
//! zoom times the effect's.
//!
//! Read: the shapes' sampling (a box's outer size is its half extent, an
//! inner size hollows each shape), the inner size held to the outer, the
//! scale and the spawn measures. Inferred: the Euler order of the turn,
//! the cylinder's radius law, which random draw goes where.

use vg_content::effects::{Domain, DomainShape};

use super::random;
use super::rules;

/// Which of an emitter's domains: they draw their random points apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Creation = 0,
    Target = 1,
}

/// A domain's byte that keeps it from the zoom (+0x1a8) and the one
/// that scales the spawn amount by its surface or volume (+0x1a9) (feed
/// 61, Q1, read); the one that keeps a creation domain aligned with the
/// world (+0x190) and the one that places a target domain about the new
/// particle (+0x191) (feed 65, S3, read).
const UNSCALED: usize = 0x1a8;
const MEASURE: usize = 0x1a9;
const WORLD_ALIGNED: usize = 0x190;
const ABOUT_THE_PARTICLE: usize = 0x191;

/// A random point of a domain and its normal: the direction from the
/// domain's centre to the point ((0, 0, 1) at the centre), both in the
/// effect's space (feed 65, S3 d, read).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DomainPoint {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// Whether a creation domain keeps its points aligned with the world
/// (the effect's turn left out).
pub fn world_aligned(domain: &Domain) -> bool {
    domain.raw.get(WORLD_ALIGNED).is_some_and(|&b| b == 1)
}

/// Whether a target domain is placed about the new particle.
pub fn about_the_particle(domain: &Domain) -> bool {
    domain.raw.get(ABOUT_THE_PARTICLE).is_some_and(|&b| b == 1)
}

/// A creation domain's two unnamed curves at `time`: the offset along
/// the normal (+0x108) and the speed along it (+0x148) (feed 65, S3 d,
/// read).
pub fn normal_curves(domain: &Domain, time: f32) -> ([f32; 4], [f32; 4]) {
    let at = |index: usize| domain.property(index).map_or([0.0; 4], |p| p.evaluate(time));
    (at(4), at(5))
}

/// What a domain's curves give at a time, scaled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub position: [f32; 3],
    /// Euler angles, degrees.
    pub rotation: [f32; 3],
    pub outer: [f32; 3],
    pub inner: [f32; 3],
}

/// The domain's curves at `time`, its position and sizes times `scale`
/// (the emitter's zoom times the effect's) unless the domain keeps from
/// it or is a mesh; the inner size held to the outer per axis (feed 61,
/// Q1, read).
pub fn placed(domain: &Domain, time: f32, scale: f32) -> Placed {
    let at = |index: usize| domain.property(index).map_or([0.0; 4], |p| p.evaluate(time));
    let unscaled = domain.raw.get(UNSCALED).is_some_and(|&b| b != 0) || domain.shape == DomainShape::Mesh;
    let scale = if unscaled { 1.0 } else { scale };
    let xyz = |v: [f32; 4]| [v[0] * scale, v[1] * scale, v[2] * scale];
    let outer = xyz(at(2));
    let inner = xyz(at(3));
    let rotation = at(1);
    Placed { position: xyz(at(0)), rotation: [rotation[0], rotation[1], rotation[2]], outer, inner: std::array::from_fn(|k| inner[k].min(outer[k])) }
}

/// What the domain scales its emitter's spawn amount by at `time` (1
/// unless its byte +0x1a9 asks for its surface or volume).
pub fn spawn_scale(domain: &Domain, time: f32, scale: f32) -> f32 {
    let mode = domain.raw.get(MEASURE).copied().unwrap_or(0);
    if mode == 0 {
        return 1.0;
    }
    let placed = placed(domain, time, scale);
    rules::domain_measure(domain.shape, mode, placed.outer, placed.inner)
}

/// `v` turned by Euler angles `degrees`: about x, then y, then z.
/// (inferred: the order; a cylinder turned 90 degrees about x stands its
/// height, along y, up)
pub fn turned(v: [f32; 3], degrees: [f32; 3]) -> [f32; 3] {
    let [x, y, z] = degrees.map(f32::to_radians);
    let v = rules::turned_about(v, 0, x);
    let v = rules::turned_about(v, 1, y);
    rules::turned_about(v, 2, z)
}

/// A point of a box of half extents `outer`: one axis, picked among
/// those whose inner size is under the outer, lies between the inner and
/// the outer, the others anywhere to the outer, each with a random sign
/// (feed 61, Q1, read).
fn in_box(outer: [f32; 3], inner: [f32; 3], draw: impl Fn(u32) -> f32) -> [f32; 3] {
    let open: Vec<usize> = (0..3).filter(|&k| inner[k] < outer[k]).collect();
    let shell = (!open.is_empty() && inner.iter().any(|&v| v > 0.0)).then(|| open[((draw(0) * open.len() as f32) as usize).min(open.len() - 1)]);
    std::array::from_fn(|k| {
        let u = draw(1 + k as u32);
        let reach = if shell == Some(k) { random::lerp(inner[k], outer[k], u) } else { u * outer[k] };
        if draw(4 + k as u32) < 0.5 { -reach } else { reach }
    })
}

/// A point of a sphere: a uniform direction, at a radius of in.x +
/// (out.x - in.x) u^(1/3); only the x sizes count (feed 61, Q1, read).
fn in_sphere(outer: [f32; 3], inner: [f32; 3], draw: impl Fn(u32) -> f32) -> [f32; 3] {
    let cos_theta = 2.0 * draw(0) - 1.0;
    let around = std::f32::consts::TAU * draw(1);
    let radius = inner[0] + (outer[0] - inner[0]) * draw(2).cbrt();
    let flat = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
    [flat * around.cos() * radius, flat * around.sin() * radius, cos_theta * radius]
}

/// Tries at a cylinder's point outside its inner tube.
const TUBE_TRIES: u32 = 8;

/// A point of a cylinder along its local y: height within ±out.y, inside
/// the ellipse of radii out.x and out.z, outside the inner one (feed 61,
/// Q1, read; uniform over the ellipse's area inferred).
fn in_cylinder(outer: [f32; 3], inner: [f32; 3], draw: impl Fn(u32) -> f32) -> [f32; 3] {
    let height = (2.0 * draw(0) - 1.0) * outer[1];
    let mut across = [0.0; 2];
    for attempt in 0..TUBE_TRIES {
        let around = std::f32::consts::TAU * draw(1 + 2 * attempt);
        let reach = draw(2 + 2 * attempt).sqrt();
        across = [around.cos() * reach * outer[0], around.sin() * reach * outer[2]];
        let in_tube = inner[0] > 0.0 && inner[2] > 0.0 && (across[0] / inner[0]).powi(2) + (across[1] / inner[2]).powi(2) < 1.0;
        if !in_tube {
            break;
        }
    }
    [across[0], height, across[1]]
}

/// A point of `domain` at `time` (effect space) for the particle seeded
/// `seed`, with its normal. A mesh domain (emission from the host model)
/// is taken as a box of its outer size. (inferred for meshes)
pub fn point_in(domain: &Domain, time: f32, scale: f32, seed: u32, role: Role) -> DomainPoint {
    let placed = placed(domain, time, scale);
    let draw = |lane| random::domain_draw(seed, role as u32, lane);
    let local = match domain.shape {
        DomainShape::Sphere => in_sphere(placed.outer, placed.inner, draw),
        DomainShape::Cylinder => in_cylinder(placed.outer, placed.inner, draw),
        DomainShape::Box | DomainShape::Mesh => in_box(placed.outer, placed.inner, draw),
        DomainShape::Other(_) => [0.0; 3],
    };
    let turned_point = turned(local, placed.rotation);
    let normal = if rules::length(turned_point) > 1e-6 { rules::normalised(turned_point) } else { [0.0, 0.0, 1.0] };
    DomainPoint { position: rules::add(placed.position, turned_point), normal }
}

/// The position of `domain` at `time` (effect space).
pub fn centre(domain: &Domain, time: f32, scale: f32) -> [f32; 3] {
    placed(domain, time, scale).position
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draws(n: u32) -> impl Fn(u32) -> f32 {
        move |lane| random::domain_draw(n, 0, lane)
    }

    #[test]
    fn a_turn_of_ninety_degrees_about_x_stands_y_up() {
        let up = turned([0.0, 1.0, 0.0], [90.0, 0.0, 0.0]);
        assert!((up[2] - 1.0).abs() < 1e-5 && up[1].abs() < 1e-5);
    }

    #[test]
    fn shapes_keep_their_points_inside_and_out_of_the_hollow() {
        for n in 0..500 {
            let p = in_sphere([2.0, 0.0, 0.0], [1.0, 0.0, 0.0], draws(n));
            assert!((0.999..=2.001).contains(&rules::length(p)), "{p:?}");
            let c = in_cylinder([1.0, 0.5, 1.0], [0.5, 0.0, 0.5], draws(n));
            let across = c[0].hypot(c[2]);
            assert!(across <= 1.001 && c[1].abs() <= 0.501, "{c:?}");
            // A box of half extent 1 hollowed to 0.5: every point within 1
            // on each axis, at least 0.5 out on one.
            let b = in_box([1.0, 1.0, 1.0], [0.5, 0.5, 0.5], draws(n));
            assert!(b.iter().all(|v| v.abs() <= 1.0) && b.iter().any(|v| v.abs() >= 0.5), "{b:?}");
        }
    }

    #[test]
    fn a_box_reaches_its_half_extent_on_both_sides() {
        let points: Vec<[f32; 3]> = (0..400).map(|n| in_box([2.0, 1.0, 1.0], [0.0; 3], draws(n))).collect();
        assert!(points.iter().any(|p| p[0] > 1.8) && points.iter().any(|p| p[0] < -1.8));
    }
}

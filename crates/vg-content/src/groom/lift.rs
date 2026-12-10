//! The second set's lift: how the title spreads a groom's second set of
//! strands about the blend of their guides (`CS_InterpolateStrands`, the
//! variants that grow the second set).
//!
//! A second-set strand is the blend of its scalp triangle's three guides,
//! as a first-set strand is, then moved off it: its root by the blend of
//! its guides' lifts (byte 1 of each guide's word, millimetres), times
//! a point of the program's table of 64 scattered offsets, in the scalp
//! triangle's plane; each later point by the same offset times
//! `1 - profile / 255`, the groom's sixteen profile bytes (+0x90) read
//! at the point's share of the strand's length. A groom whose guides
//! meet in clumps (three guides from one small triangle to one tip, a
//! lock of hair) so grows a round lock some centimetre across instead of
//! a flat fan between its three guides.
//!
//! The program's table (64 pairs of floats in its own constant words) is
//! not reproduced: its points scatter about the origin as a normal
//! distribution does (their mean square radius 0.638, so a deviation of
//! 0.565 on each axis), and here 64 such points come from a hash
//! (inferred). The instance's taper of the offset along the strand (its
//! record's +280, two halves; not found) is taken as none, and the
//! program's walk from point to point, which keeps the strand's length
//! where the offset changes, is not: each point is moved by its offset.

use super::Groom;

/// The groom buffer's sixteen bytes of the lift's profile from root to
/// tip ([`Groom::lift_profile`]).
pub const LIFT_PROFILE: usize = 0x90;

/// The deviation on each axis of the program's 64 scattered offsets
/// (measured from its table: the mean square radius over two, rooted).
const SCATTER_DEVIATION: f32 = 0.565;
/// The offsets a strand picks among (the program's six bits of a hash).
const SCATTER_POINTS: u32 = 64;
/// Salts of the strand's pick and of the stand-in table's points (ours).
const PICK_SALT: u32 = 0x3b9a_ca07;
const TABLE_SALT: u32 = 0x1e37_79b9;
/// A cosine past which the strand's tangent is taken as along the scalp
/// triangle's normal (the program's).
const ALONG_NORMAL: f32 = 0.999;

/// A whole number from `seed`, well mixed.
fn mix(seed: u32) -> u32 {
    let mut x = seed.wrapping_mul(0x2c1b_3c6d) ^ 0x297a_2d39;
    x ^= x >> 15;
    x = x.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2_ae35);
    x ^ x >> 16
}

/// A number in (0, 1] from `seed`.
fn unit_random(seed: u32) -> f32 {
    ((mix(seed) >> 8) as f32 + 1.0) / (1 << 24) as f32
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let length = dot(v, v).sqrt();
    (length > 1e-9).then(|| v.map(|c| c / length))
}

/// Point `index` of the stand-in for the program's table: a normal
/// distribution's point (Box-Muller from two hashed numbers) of
/// deviation [`SCATTER_DEVIATION`].
fn scatter_point(index: u32) -> [f32; 2] {
    let radius = SCATTER_DEVIATION * (-2.0 * unit_random(index ^ TABLE_SALT).ln()).sqrt();
    let angle = std::f32::consts::TAU * unit_random(index.wrapping_add(SCATTER_POINTS) ^ TABLE_SALT);
    [radius * angle.cos(), radius * angle.sin()]
}

/// The lift's scale at share `s` of the strand's length: one less the
/// profile byte there over 255, the sixteen bytes eased between (as the
/// program reads them: `15 s`, its whole part and the next).
pub fn profile_scale(profile: &[u8; 16], s: f32) -> f32 {
    let place = 15.0 * s.clamp(0.0, 1.0);
    let k = (place as usize).min(15);
    let next = (k + 1).min(15);
    let byte = f32::from(profile[k]) + (f32::from(profile[next]) - f32::from(profile[k])) * (place - k as f32);
    1.0 - byte / 255.0
}

/// The offset a second-set strand on `tri` (its root at `blend`) is moved
/// by, metres, before the profile: its guides' blended lift times a
/// scattered point, along `d` and `d x n` in the triangle's plane (`n`
/// the triangle's normal, `d` square to the strand's first segment and
/// to `n`, or the triangle's first edge where the segment runs along
/// `n`). `None` where the guides lift nothing or the triangle has no
/// plane.
fn offset(groom: &Groom, tri: &[u32; 3], blend: [f32; 3], points: &[[f32; 3]], seed: u32) -> Option<[f32; 3]> {
    let lift: f32 = tri.iter().zip(blend).map(|(&g, b)| f32::from(groom.lifts.get(g as usize).copied().unwrap_or(0)) * b).sum::<f32>() * 0.001;
    if lift <= 0.0 {
        return None;
    }
    let root = |corner: usize| groom.guide(tri[corner] as usize).first().map(|p| [p[0], p[1], p[2]]);
    let (a, b, c) = (root(0)?, root(1)?, root(2)?);
    let edge = unit(sub(b, a))?;
    let normal = unit(cross(edge, sub(c, a)))?;
    let tangent = unit(sub(*points.get(1)?, points[0]))?;
    let along = if dot(tangent, normal).abs() < ALONG_NORMAL { unit(cross(tangent, normal))? } else { edge };
    let across = unit(cross(along, normal))?;
    let [x, y] = scatter_point(mix(seed ^ PICK_SALT) % SCATTER_POINTS);
    Some(std::array::from_fn(|i| lift * (x * along[i] + y * across[i])))
}

/// `points` (a second-set strand's blend on `tri`, its root at `blend`)
/// lifted: each moved by the strand's offset times the profile's scale
/// at its share of the strand's length.
pub fn lifted(groom: &Groom, tri: &[u32; 3], blend: [f32; 3], mut points: Vec<[f32; 3]>, seed: u32) -> Vec<[f32; 3]> {
    let Some(offset) = offset(groom, tri, blend, &points, seed) else {
        return points;
    };
    let mut lengths = vec![0.0f32; points.len()];
    for k in 1..points.len() {
        lengths[k] = lengths[k - 1] + dot(sub(points[k], points[k - 1]), sub(points[k], points[k - 1])).sqrt();
    }
    let total = lengths.last().copied().unwrap_or(0.0).max(1e-6);
    for (point, length) in points.iter_mut().zip(lengths) {
        let scale = profile_scale(&groom.lift_profile, length / total);
        for i in 0..3 {
            point[i] += scale * offset[i];
        }
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_profile_eases_between_its_sixteen_bytes() {
        let mut profile = [0u8; 16];
        profile[0] = 51;
        profile[1] = 102;
        profile[15] = 255;
        assert!((profile_scale(&profile, 0.0) - 0.8).abs() < 1e-6);
        assert!((profile_scale(&profile, 0.5 / 15.0) - 0.7).abs() < 1e-6);
        assert!((profile_scale(&profile, 0.5) - 1.0).abs() < 1e-6);
        assert!(profile_scale(&profile, 1.0).abs() < 1e-6, "the last byte at the tip");
    }

    #[test]
    fn the_scattered_points_spread_as_the_programs_table() {
        let points: Vec<[f32; 2]> = (0..4096).map(scatter_point).collect();
        let mean_square = points.iter().map(|p| p[0] * p[0] + p[1] * p[1]).sum::<f32>() / points.len() as f32;
        assert!((mean_square - 2.0 * SCATTER_DEVIATION * SCATTER_DEVIATION).abs() < 0.05, "{mean_square}");
    }

    /// A groom of one triangle on the plane z = 0, its three guides
    /// hanging straight down 20 cm, each lifting `lift` millimetres.
    fn hanging(lift: u8) -> Groom {
        let corners = [[0.0, 0.0], [0.01, 0.0], [0.0, 0.01]];
        let points = corners.iter().flat_map(|c| (0..5).map(move |k| [c[0], c[1], -0.05 * k as f32, 0.0])).collect();
        Groom { points_per_guide: 5, points, triangles: vec![[0, 1, 2]], lifts: vec![lift; 3], ..Groom::default() }
    }

    #[test]
    fn a_lift_moves_a_strand_across_its_scalp_by_the_profile() {
        let mut groom = hanging(5);
        groom.lift_profile[15] = 255;
        let blend = [1.0 / 3.0; 3];
        let points: Vec<[f32; 3]> = (0..5).map(|k| [0.0033, 0.0033, -0.05 * k as f32]).collect();
        let mut largest = 0.0f32;
        for seed in 0..64 {
            let moved = lifted(&groom, &[0, 1, 2], blend, points.clone(), seed);
            let at_root = sub(moved[0], points[0]);
            // In the scalp's plane, and gone at the tip.
            assert!(at_root[2].abs() < 1e-6, "{at_root:?}");
            assert!(dot(sub(moved[4], points[4]), sub(moved[4], points[4])) < 1e-12);
            largest = largest.max(dot(at_root, at_root).sqrt());
        }
        assert!(largest > 0.004 && largest < 0.015, "{largest}");
        // No lift: the blend as it was.
        assert_eq!(lifted(&hanging(0), &[0, 1, 2], blend, points.clone(), 7), points);
    }
}

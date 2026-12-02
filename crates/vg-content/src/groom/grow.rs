//! Growing a groom's strands, as the title's compute programs do it, in
//! the rest pose (no simulation):
//!
//! 1. **Interpolation** (`CS_InterpolateStrands`): a root at a random
//!    place on a scalp triangle, the strand the blend of the triangle's
//!    three guides by the root's barycentric weights, point by point.
//! 2. **Frame**: each strand point gets a frame across the strand: a
//!    random direction across it (the program's third frame mode draws
//!    it from a table of random directions), turned about the strand by
//!    the dominant guide's four turns, eased from root to tip.
//! 3. **Styling** (`CS_InterpolateStrandStyle`), for a styled groom: the
//!    strand takes one of the groom's curls (two random bits) and may be
//!    mirrored (one more); each output point at share `t` of the strand
//!    is put at the curl's share of the strand's length (so a curly
//!    strand is shorter than its guides) and moved across the strand by
//!    the curl's offset in that frame.
//!
//! The strands become ribbons ([`ribbons`]) for the hair shading.

use super::{Curl, Groom};
use crate::mesh::Mesh;

/// A whole number from `seed`, well mixed (a hash, so strands come out
/// the same every time).
fn mix(seed: u32) -> u32 {
    let mut x = seed.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ x >> 16
}

/// A number in 0..1 from `seed`.
fn unit_random(seed: u32) -> f32 {
    (mix(seed) >> 8) as f32 / (1 << 24) as f32
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    a.map(|c| c * s)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn length(v: [f32; 3]) -> f32 {
    dot(v, v).sqrt()
}

fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let l = length(v);
    (l > 1e-9).then(|| v.map(|c| c / l))
}

/// How strands are grown and drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Growth {
    /// Segments in all (strands times their points less one): the budget.
    pub segments: usize,
    /// The most strands, whatever the budget.
    pub most: usize,
    /// A ribbon's width at the root, in metres.
    pub width: f32,
    /// How far an unstyled strand's tip strays from the blend of its
    /// guides, as a share of the strand's length.
    pub spread: f32,
    /// The fewest points a styled strand is cut into (its curl needs
    /// more than its guides' points to show).
    pub styled_points: usize,
    /// Apply the groom's curls and turns (off: the blend alone).
    pub styling: bool,
}

impl Default for Growth {
    fn default() -> Growth {
        Growth { segments: 400_000, most: 60_000, width: 0.0012, spread: 0.06, styled_points: 24, styling: true }
    }
}

/// A strand: its points and its width profile (1 at the root).
pub type Strand = (Vec<[f32; 3]>, Vec<f32>);

/// Strands grown on the groom's scalp: roots spread over its triangles
/// by area and the guides' density, each grown by [`grow`].
pub fn strands(groom: &Groom, growth: &Growth) -> Vec<Strand> {
    roots(groom, growth).into_iter().map(|(tri, seed)| grow(groom, &tri, seed, growth)).collect()
}

/// Each strand's skin (in the order [`strands`] grows them): the blend of
/// its three guides' skins by its root's place, as (palette bone, weight)
/// pairs adding up to 1; empty where the groom has no skin.
pub fn strand_skins(groom: &Groom, growth: &Growth) -> Vec<Vec<(usize, f32)>> {
    roots(groom, growth).into_iter().map(|(tri, seed)| blended_skin(groom, &tri, root_blend(seed))).collect()
}

/// The most points a styled strand is cut into to follow its curl.
const CURL_POINTS: usize = 96;

/// The points each strand of `groom` is grown with: its guides' points,
/// and where it is styled at least [`Growth::styled_points`] and half its
/// curls' samples (up to [`CURL_POINTS`]): a ponytail's wave is a curl of
/// 182 samples, which 30 points along the strand sampled away.
pub fn strand_points(groom: &Groom, growth: &Growth) -> usize {
    if !growth.styling || groom.curls.is_empty() {
        return groom.points_per_guide;
    }
    let curl = groom.curls.iter().map(|c| c.samples.len() / 2).max().unwrap_or(0).min(CURL_POINTS);
    groom.points_per_guide.max(growth.styled_points).max(curl)
}

/// Where the strands grow: per strand its scalp triangle and the seed
/// that places its root, spread over the triangles by area and density.
fn roots(groom: &Groom, growth: &Growth) -> Vec<([u32; 3], u32)> {
    let weights: Vec<f32> = groom.triangles.iter().map(|t| triangle_weight(groom, t)).collect();
    let total: f32 = weights.iter().sum();
    let points = strand_points(groom, growth);
    let wanted = (growth.segments / points.saturating_sub(1).max(1)).min(growth.most);
    if total <= 0.0 || wanted == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(wanted);
    let mut carried = 0.0f32;
    for (t, (tri, w)) in groom.triangles.iter().zip(&weights).enumerate() {
        carried += w / total * wanted as f32;
        while carried >= 1.0 {
            carried -= 1.0;
            let seed = (out.len() as u32).wrapping_mul(3) ^ (t as u32) << 12;
            out.push((*tri, seed));
        }
    }
    out
}

/// A uniform place on a triangle, as weights of its corners, from `seed`.
fn root_blend(seed: u32) -> [f32; 3] {
    let (r1, r2) = (unit_random(seed).sqrt(), unit_random(seed ^ 0x5555_5555));
    [1.0 - r1, r1 * (1.0 - r2), r1 * r2]
}

/// The skins of `tri`'s guides blended by `blend`.
fn blended_skin(groom: &Groom, tri: &[u32; 3], blend: [f32; 3]) -> Vec<(usize, f32)> {
    let mut out: Vec<(usize, f32)> = Vec::new();
    for (corner, &g) in tri.iter().enumerate() {
        let Some((bones, weights)) = groom.skin.get(g as usize) else {
            return Vec::new();
        };
        for (&bone, &weight) in bones.iter().zip(weights).filter(|(_, w)| **w > 0) {
            let share = f32::from(weight) / 255.0 * blend[corner];
            match out.iter_mut().find(|(b, _)| *b == usize::from(bone)) {
                Some(entry) => entry.1 += share,
                None => out.push((usize::from(bone), share)),
            }
        }
    }
    let sum: f32 = out.iter().map(|e| e.1).sum();
    out.iter_mut().for_each(|e| e.1 /= sum.max(1e-6));
    out
}

/// How many strands a scalp triangle grows, relatively: its area times
/// the mean density of its guides.
fn triangle_weight(groom: &Groom, t: &[u32; 3]) -> f32 {
    let root = |g: u32| {
        let p = groom.guide(g as usize).first().copied().unwrap_or_default();
        [p[0], p[1], p[2]]
    };
    let area = length(cross(sub(root(t[1]), root(t[0])), sub(root(t[2]), root(t[0])))) * 0.5;
    let density: f32 = t.iter().map(|&g| f32::from(groom.density.get(g as usize).copied().unwrap_or(0))).sum::<f32>() / (3.0 * 255.0);
    area * density.max(0.05)
}

/// One strand from the guides of `tri`, its root placed by `seed`.
fn grow(groom: &Groom, tri: &[u32; 3], seed: u32, growth: &Growth) -> Strand {
    let blend = root_blend(seed);
    let (points, widths) = blended(groom, tri, blend);
    let curl = (growth.styling && !groom.curls.is_empty()).then(|| {
        let pick = mix(seed ^ 0x00c0_ffee);
        (&groom.curls[(pick & 3) as usize % groom.curls.len()], pick >> 4 & 1 == 1)
    });
    let Some((curl, mirrored)) = curl else {
        return (stray(points, seed, growth.spread), widths);
    };
    // The dominant guide's turns (its root nearest the strand's).
    let dominant = tri[(0..3).max_by(|&a, &b| blend[a].total_cmp(&blend[b])).unwrap_or(0)] as usize;
    let twist = groom.twists.get(dominant).copied();
    let across = random_across(seed);
    styled(&points, &widths, curl, mirrored, twist, across, strand_points(groom, growth))
}

/// The blend of `tri`'s three guides by `blend`, point by point, and its
/// width profile (1 at the root).
fn blended(groom: &Groom, tri: &[u32; 3], blend: [f32; 3]) -> Strand {
    let guides = tri.map(|g| groom.guide(g as usize));
    let mut points = Vec::with_capacity(groom.points_per_guide);
    let mut widths = Vec::with_capacity(groom.points_per_guide);
    for k in 0..groom.points_per_guide {
        let at = |c: usize| (0..3).map(|i| guides[i].get(k).map_or(0.0, |p| p[c]) * blend[i]).sum::<f32>();
        points.push([at(0), at(1), at(2)]);
        widths.push(at(3));
    }
    let root = widths.first().copied().unwrap_or(0.0).max(1e-6);
    (points, widths.iter().map(|w| (w / root).clamp(0.15, 1.0)).collect())
}

/// An unstyled strand's tip strays a little sideways, more towards the
/// tip (the blend of three guides is smoother than hair).
fn stray(mut points: Vec<[f32; 3]>, seed: u32, spread: f32) -> Vec<[f32; 3]> {
    let n = points.len();
    let reach: f32 = points.windows(2).map(|w| length(sub(w[1], w[0]))).sum();
    let away = [unit_random(seed ^ 0x1234_5678) - 0.5, unit_random(seed ^ 0x0abc_def0) - 0.5, unit_random(seed ^ 0x7777_0000) - 0.5];
    for (k, p) in points.iter_mut().enumerate() {
        let share = k as f32 / (n - 1).max(1) as f32;
        *p = add(*p, scale(away, 2.0 * spread * reach * share * share));
    }
    points
}

/// A random direction (the frame's reference before it is made square
/// to the strand).
fn random_across(seed: u32) -> [f32; 3] {
    let a = unit_random(seed ^ 0x2468_ace0) * std::f32::consts::TAU;
    let z = unit_random(seed ^ 0x1357_9bdf) * 2.0 - 1.0;
    let r = (1.0 - z * z).max(0.0).sqrt();
    [r * a.cos(), r * a.sin(), z]
}

/// A turn about `axis` (unit) of `v` by `angle`.
fn turned(v: [f32; 3], axis: [f32; 3], angle: f32) -> [f32; 3] {
    let (s, c) = angle.sin_cos();
    add(add(scale(v, c), scale(cross(axis, v), s)), scale(axis, dot(axis, v) * (1.0 - c)))
}

/// The turn about the strand at share `t` (0 root, 1 tip), eased between
/// the guide's four turns (bytes: -pi to pi).
fn twist_at(twist: Option<[u8; 4]>, t: f32) -> f32 {
    let Some(turns) = twist else {
        return 0.0;
    };
    let angle = |b: u8| f32::from(b) * std::f32::consts::TAU / 255.0 - std::f32::consts::PI;
    let place = t.clamp(0.0, 1.0) * 3.0;
    let k = (place as usize).min(2);
    let frac = place - k as f32;
    angle(turns[k]) + (angle(turns[k + 1]) - angle(turns[k])) * frac
}

/// The place, tangent and width at arc length `s` along `points`.
fn along(points: &[[f32; 3]], widths: &[f32], lengths: &[f32], s: f32) -> ([f32; 3], [f32; 3], f32) {
    let n = points.len();
    let k = lengths.partition_point(|&l| l <= s).clamp(1, n - 1);
    let span = (lengths[k] - lengths[k - 1]).max(1e-9);
    let frac = ((s - lengths[k - 1]) / span).clamp(0.0, 1.0);
    let place = add(points[k - 1], scale(sub(points[k], points[k - 1]), frac));
    let tangent = unit(sub(points[k], points[k - 1])).unwrap_or([0.0, 0.0, -1.0]);
    (place, tangent, widths[k - 1] + (widths[k] - widths[k - 1]) * frac)
}

/// A strand styled by `curl`: `count` points, each at the curl's share of
/// the strand's length and moved across it by the curl's offset, in the
/// frame `across` (made square to the strand) turned by `twist`;
/// `mirrored` turns the curl over.
fn styled(points: &[[f32; 3]], widths: &[f32], curl: &Curl, mirrored: bool, twist: Option<[u8; 4]>, across: [f32; 3], count: usize) -> Strand {
    if points.len() < 2 {
        return (points.to_vec(), widths.to_vec());
    }
    let mut lengths = vec![0.0f32; points.len()];
    for k in 1..points.len() {
        lengths[k] = lengths[k - 1] + length(sub(points[k], points[k - 1]));
    }
    let total = lengths[points.len() - 1];
    let mut out = Vec::with_capacity(count);
    let mut out_widths = Vec::with_capacity(count);
    for i in 0..count {
        let t = i as f32 / (count - 1).max(1) as f32;
        let (offset, share) = curl.at(t);
        let (base, tangent, width) = along(points, widths, &lengths, share * total);
        let reference = sub(across, scale(tangent, dot(across, tangent)));
        let normal = turned(unit(reference).unwrap_or([1.0, 0.0, 0.0]), tangent, twist_at(twist, t));
        let binormal = cross(tangent, normal);
        let side = if mirrored { -1.0 } else { 1.0 };
        out.push(add(base, add(scale(normal, side * offset[0]), scale(binormal, offset[1]))));
        out_widths.push(width);
    }
    (out, out_widths)
}

/// Strands as ribbons to draw: two points across each strand point, the
/// ribbon turned to face away from `middle` (the middle of the head;
/// the title turns its ribbons to the camera, a view this mesh has not),
/// `width` wide at the root and narrowing with the strand's profile.
/// Texture coordinates: u across, v from root (0) to tip (1), as the
/// hair shading takes them.
pub fn ribbons(strands: &[Strand], middle: [f32; 3], width: f32) -> Mesh {
    let mut out = Mesh::default();
    for (points, widths) in strands {
        let n = points.len();
        if n < 2 {
            continue;
        }
        let base = out.points.len() as u32;
        for k in 0..n {
            let along = sub(points[(k + 1).min(n - 1)], points[k.saturating_sub(1)]);
            let outward = sub(points[k], middle);
            let side = unit(cross(along, outward)).unwrap_or([1.0, 0.0, 0.0]);
            let normal = unit(cross(side, along)).unwrap_or([0.0, 0.0, 1.0]);
            let half_width = 0.5 * width * widths[k];
            let v = k as f32 / (n - 1) as f32;
            for (s, u) in [(-1.0f32, 0.0f32), (1.0, 1.0)] {
                out.points.push(add(points[k], scale(side, s * half_width)));
                out.normals.push(normal);
                out.uvs.push([u, v]);
            }
        }
        for k in 0..n as u32 - 1 {
            let (a, b) = (base + 2 * k, base + 2 * k + 1);
            out.triangles.push([a, b, a + 2]);
            out.triangles.push([a + 2, b, b + 2]);
        }
    }
    out.stored_normals = true;
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::image;
    use super::*;

    #[test]
    fn a_long_curl_is_followed_by_more_points() {
        let mut groom = Groom { points_per_guide: 8, ..Groom::default() };
        let growth = Growth::default();
        assert_eq!(strand_points(&groom, &growth), 8, "unstyled: the guides' points");
        groom.curls = vec![Curl { samples: vec![[0; 3]; 182], ..Curl::default() }];
        assert_eq!(strand_points(&groom, &growth), 91);
        groom.curls[0].samples.truncate(10);
        assert_eq!(strand_points(&groom, &growth), growth.styled_points);
    }

    #[test]
    fn a_strands_skin_is_its_guides_blended() {
        let image = super::super::tests::image(5);
        let mut groom = Groom::read(&image).unwrap();
        // Guides 0 and 2 on bone 0, guides 1 and 3 half on bone 0, half on 1.
        groom.skin = (0..4).map(|g| if g % 2 == 0 { ([0, 0, 0, 0, 0, 0, 0, 0], [255, 0, 0, 0, 0, 0, 0, 0]) } else { ([0, 1, 0, 0, 0, 0, 0, 0], [128, 127, 0, 0, 0, 0, 0, 0]) }).collect();
        let growth = Growth { segments: 400, ..Growth::default() };
        let skins = strand_skins(&groom, &growth);
        assert_eq!(skins.len(), strands(&groom, &growth).len());
        for skin in &skins {
            let total: f32 = skin.iter().map(|e| e.1).sum();
            assert!((total - 1.0).abs() < 1e-4);
            assert!(skin.iter().all(|e| e.0 < 2));
        }
        // Without a skin, none.
        groom.skin.clear();
        assert!(strand_skins(&groom, &growth).iter().all(Vec::is_empty));
    }

    #[test]
    fn strands_blend_their_guides_and_become_ribbons() {
        let groom = Groom::read(&image(5)).unwrap();
        let growth = Growth { segments: 400, most: 1000, width: 0.002, spread: 0.0, ..Growth::default() };
        let grown = strands(&groom, &growth);
        assert_eq!(grown.len(), 100);
        for (points, widths) in &grown {
            // Roots on the scalp square, hanging down 20 cm.
            assert!(points[0][0].abs() <= 0.1001 && points[0][1].abs() <= 0.1001, "{:?}", points[0]);
            assert!((points[0][2] - points[4][2] - 0.2).abs() < 2e-3);
            assert_eq!(widths[0], 1.0);
            assert!(widths[4] < 0.5);
        }
        let mesh = ribbons(&grown, [0.0, 0.0, 0.6], growth.width);
        assert_eq!((mesh.points.len(), mesh.triangles.len()), (100 * 10, 100 * 8));
        assert_eq!((mesh.uvs[0], mesh.uvs[9]), ([0.0, 0.0], [1.0, 1.0]));
        // Two points across a root are the root width apart.
        let across = length(sub(mesh.points[1], mesh.points[0]));
        assert!((across - 0.002).abs() < 1e-4, "{across}");
    }

    /// A circle of radius `r` across the strand, once round, the strand
    /// landing evenly along its length.
    fn circle(r: f32, samples: usize) -> Curl {
        let at = |i: usize| {
            let a = i as f32 / (samples - 1) as f32 * std::f32::consts::TAU;
            let q = |v: f32| ((v / r * 0.5 + 0.5) * 1023.0).round() as u16;
            [q(r * a.cos()), q(r * a.sin()), (i as f32 / (samples - 1) as f32 * 4095.0).round() as u16]
        };
        Curl { start: [-r, -r], end: [r, r], samples: (0..samples).map(at).collect() }
    }

    #[test]
    fn a_curl_reads_by_share_and_lands_along_the_strand() {
        let curl = circle(0.01, 5);
        let (offset, share) = curl.at(0.25);
        assert!((offset[0]).abs() < 1e-4 && (offset[1] - 0.01).abs() < 1e-4, "{offset:?}");
        assert!((share - 0.25).abs() < 1e-3);
        // Halfway between two samples: their blend.
        let (offset, _) = curl.at(0.125);
        assert!((offset[0] - 0.005).abs() < 1e-4 && (offset[1] - 0.005).abs() < 1e-4, "{offset:?}");
    }

    #[test]
    fn a_styled_strand_winds_about_its_line_at_the_curls_radius() {
        let points: Vec<[f32; 3]> = (0..5).map(|k| [0.0, 0.0, -0.05 * k as f32]).collect();
        let widths = vec![1.0; 5];
        let curl = circle(0.01, 9);
        let (out, out_widths) = styled(&points, &widths, &curl, false, None, [1.0, 0.0, 0.0], 9);
        assert_eq!((out.len(), out_widths.len()), (9, 9));
        for p in &out {
            let off = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!((off - 0.01).abs() < 1e-3, "{p:?}");
        }
        // The quarter point: a quarter of the way down, turned a quarter.
        assert!((out[2][2] + 0.05).abs() < 1e-3 && out[2][1].abs() > 0.009, "{:?}", out[2]);
        // Mirrored: the first axis turns over.
        let (flipped, _) = styled(&points, &widths, &curl, true, None, [1.0, 0.0, 0.0], 9);
        assert!((flipped[0][0] + out[0][0]).abs() < 1e-5);
        // A half turn about the strand at the root turns the curl's plane.
        let (twisted, _) = styled(&points, &widths, &curl, false, Some([255, 255, 255, 255]), [1.0, 0.0, 0.0], 9);
        assert!((twisted[0][0] + out[0][0]).abs() < 1e-3, "{:?} {:?}", twisted[0], out[0]);
    }
}

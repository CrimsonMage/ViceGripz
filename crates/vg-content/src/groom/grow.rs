//! Growing a groom's strands, as the title's compute programs do it, in
//! the rest pose (no simulation):
//!
//! 1. **Interpolation** (`CS_InterpolateStrands`): a root at a random
//!    place on a scalp triangle, the strand the blend of the triangle's
//!    three guides by the root's barycentric weights, point by point.
//!    The roots are placed as the program places them ([`Roots::Title`]:
//!    the groom's two sets of strands, each its whole count times the
//!    share drawn; per strand a triangle by a hash, a place on it from
//!    two random numbers, kept by the triangle's weight over the mean,
//!    four tries) or spread over the triangles by area and density
//!    ([`Roots::Spread`]). A second-set strand is then lifted off the
//!    blend across its scalp (`lift.rs`).
//! 2. **Frame**: each strand point gets a frame across the strand, its
//!    start by the groom's frame mode (+0x50, three bits): mode 0 the
//!    scalp triangle's first edge, modes 2 and 3 a random direction in
//!    the triangle's plane (the program draws it from a table of
//!    directions), turned about the strand by the guides' four turns,
//!    eased from root to tip.
//! 3. **Styling** (`CS_InterpolateStrandStyle`), for a styled groom: the
//!    strand takes one of the groom's curls (by its guides' blended curl
//!    weights, +0x28) and may be mirrored (a random bit; never in frame
//!    mode 1); each output point at share `t` of the strand
//!    is put at the curl's share of the strand's length (so a curly
//!    strand is shorter than its guides) and moved across the strand by
//!    the curl's offset in that frame.
//!
//! Each strand point's width is the title's width atlas's (`atlas.rs`):
//! the groom's row, the band of the strand's type, at the point's place
//! along the rows ([`Strand::along`]: its length from the root over the
//! groom's ramp length, or its share `t` of the strand), in metres, over
//! the share of the strands drawn. The
//! window draws the strands as strips facing the eye, widened to the
//! pixel's footprint (`assembled/hair.rs`, `facing_ribbons`).

use super::atlas::{WidthRow, drawn_width};
use super::lift::lifted;
use super::{Curl, Groom};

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

/// Where a groom's strands are rooted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Roots {
    /// As the interpolation programs root them: the groom's two sets,
    /// each its whole count ([`Groom::strand_counts`]) times the share
    /// drawn; per strand up to four tries of a triangle picked by a hash
    /// and a place on it, kept where a random number falls under the
    /// root's weight over the groom's mean ([`Groom::root_weight`],
    /// [`Groom::second_weight`]); a strand all of whose tries fail is not
    /// grown. A groom without counts tries the budget's strands in the
    /// first set.
    Title,
    /// Spread over the triangles by their area times their guides' mean
    /// density, every strand grown (ours).
    Spread,
}

/// How strands are grown and drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Growth {
    /// Segments in all (strands times their points less one): the budget.
    pub segments: usize,
    /// The most strands, whatever the budget (with [`Roots::Title`] the
    /// strands tried: fewer are kept).
    pub most: usize,
    /// The groom's row of the width atlas (metres), where its page fills
    /// none ([`Groom::page_width`]).
    pub width: WidthRow,
    /// The share of the title's strands of the groom drawn: each strand's
    /// width is divided by it (more strands than the title's, thinner),
    /// and with [`Roots::Title`] the whole counts are multiplied by it (the
    /// instance record's drawn share at +0x5c).
    pub drawn_share: f32,
    /// Where the strands are rooted.
    pub roots: Roots,
    /// The fewest points a styled strand is cut into (its curl needs
    /// more than its guides' points to show).
    pub styled_points: usize,
    /// Apply the groom's curls and turns (off: the blend alone).
    pub styling: bool,
}

impl Default for Growth {
    fn default() -> Growth {
        Growth {
            segments: 400_000,
            most: 60_000,
            width: WidthRow::fallback(),
            drawn_share: 1.0,
            roots: Roots::Title,
            styled_points: 24,
            styling: true,
        }
    }
}

/// A strand: its points, each point's width as drawn (metres, before
/// the window widens it to the pixel's footprint), each point's place
/// along the atlas rows, and its type (the band of the rows it takes, 0
/// to 3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Strand {
    pub points: Vec<[f32; 3]>,
    pub widths: Vec<f32>,
    /// Where each point reads the groom's width, colour and property rows
    /// (0 the root's sample, 1 the tip's): its length from the root over
    /// the groom's ramp length, at most 1 ([`Groom::ramp_length`]), or
    /// where the groom has none its share `t` of the strand.
    pub along: Vec<f32>,
    pub band: usize,
}

/// Strands grown on the groom's scalp: roots placed by
/// [`Growth::roots`], each grown by [`grow`].
pub fn strands(groom: &Groom, growth: &Growth) -> Vec<Strand> {
    roots(groom, growth).into_iter().map(|(tri, seed, set)| grow(groom, &tri, (seed, set), growth)).collect()
}

/// Each strand's skin (in the order [`strands`] grows them): the blend of
/// its three guides' skins by its root's place, as (palette bone, weight)
/// pairs adding up to 1; empty where the groom has no skin.
pub fn strand_skins(groom: &Groom, growth: &Growth) -> Vec<Vec<(usize, f32)>> {
    roots(groom, growth).into_iter().map(|(tri, seed, _)| blended_skin(groom, &tri, root_blend(seed))).collect()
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

/// Where the strands grow: per strand its scalp triangle, the seed
/// that places its root ([`root_blend`]) and its set.
fn roots(groom: &Groom, growth: &Growth) -> Vec<([u32; 3], u32, Set)> {
    let points = strand_points(groom, growth);
    let wanted = (growth.segments / points.saturating_sub(1).max(1)).min(growth.most);
    match growth.roots {
        Roots::Title => {
            let tried = title_tries(groom, growth.drawn_share, wanted);
            let mut out = title_roots(groom, Set::First, tried[0]);
            out.extend(title_roots(groom, Set::Second, tried[1]));
            out
        }
        Roots::Spread => spread_roots(groom, wanted),
    }
}

/// The strands tried in each set: the whole counts times the share drawn,
/// or where the groom has none `fallback` in the first set.
fn title_tries(groom: &Groom, drawn_share: f32, fallback: usize) -> [usize; 2] {
    if groom.strand_counts == [0, 0] {
        return [fallback, 0];
    }
    groom.strand_counts.map(|count| (count as f32 * drawn_share.clamp(0.0, 1.0)).round() as usize)
}

/// The groom's two sets of strands, each grown by its own program
/// (`CS_InterpolateStrands`: the first by the variant that weighs the
/// triangles' first bytes, the second by those that weigh their third
/// bytes and the guides' first).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Set {
    First,
    Second,
}

/// What the groom's seed (+0x80) is multiplied by before it is mixed
/// into a strand's random numbers (the interpolation program's).
const GROOM_SEED_SCALE: u32 = 658_489;
/// The tries a strand's root gets before the strand is dropped.
const ROOT_TRIES: u32 = 4;
/// Salts of the random numbers of a try (ours; the program's hash chain
/// is not reproduced, only its use).
const TRIANGLE_SALT: u32 = 0x3c6e_f372;
const KEEP_SALT: u32 = 0xa54f_f53a;
const TYPE_SALT: u32 = 0x0007_e9e5;
const CUT_SALTS: [u32; 2] = [0x510e_527f, 0x9b05_688c];
/// Mixed into the second set's seeds, so its strands are not the first's.
const SECOND_SET_SALT: u32 = 0x1f83_d9ab;

/// [`Roots::Title`]: `tried` strands of `set`, each kept at the first of
/// [`ROOT_TRIES`] tries whose random number falls under
/// `sat(weight / mean)`, the root's weight in its set over the groom's
/// mean ([`Groom::root_weights`]), as the programs keep them: they divide
/// by the drawn share times the mean, a constant of the dispatch, and
/// multiply the weight by the share. Roots spread over the triangles by
/// their weights; no guide's density is read.
fn title_roots(groom: &Groom, set: Set, tried: usize) -> Vec<([u32; 3], u32, Set)> {
    let count = groom.triangles.len();
    let mean = groom.root_weights()[set as usize];
    if count == 0 || mean <= 0.0 {
        return Vec::new();
    }
    let salt = match set {
        Set::First => 0,
        Set::Second => SECOND_SET_SALT,
    };
    let mut out = Vec::with_capacity(tried);
    for strand in 0..tried as u32 {
        for attempt in 0..ROOT_TRIES {
            let seed = mix(strand.wrapping_mul(ROOT_TRIES).wrapping_add(attempt) ^ groom.seed.wrapping_mul(GROOM_SEED_SCALE) ^ salt);
            let triangle = mix(seed ^ TRIANGLE_SALT) as usize % count;
            let weight = match set {
                Set::First => groom.root_weight(triangle),
                Set::Second => groom.second_weight(triangle, root_blend(seed)),
            };
            if unit_random(seed ^ KEEP_SALT) < (weight / mean).clamp(0.0, 1.0) {
                out.push((groom.triangles[triangle], seed, set));
                break;
            }
        }
    }
    out
}

/// [`Roots::Spread`]: `wanted` strands over the triangles by
/// [`triangle_weight`].
fn spread_roots(groom: &Groom, wanted: usize) -> Vec<([u32; 3], u32, Set)> {
    let weights: Vec<f32> = groom
        .triangles
        .iter()
        .map(|t| triangle_weight(groom, t))
        .collect();
    let total: f32 = weights.iter().sum();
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
            out.push((*tri, seed, Set::First));
        }
    }
    out
}

/// A uniform place on a triangle, as weights of its corners, from `seed`:
/// `(1 - sqrt r1, sqrt r1 (1 - r2), sqrt r1 r2)`, as the program weighs
/// its three guides.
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

/// A strand's type (two bits: its band of the atlases' rows): how many of
/// the blend of its three guides' cumulative weights (+0x0c, out of 255)
/// fall under a random number of the strand, as the interpolation program
/// picks it; by the random number alone where the groom has no weights.
fn strand_type(groom: &Groom, tri: &[u32; 3], blend: [f32; 3], seed: u32) -> usize {
    let u = unit_random(seed ^ TYPE_SALT);
    let weights = tri.map(|g| groom.type_weights.get(g as usize).copied());
    if weights.iter().any(Option::is_none) {
        return (u * 4.0).min(3.0) as usize;
    }
    (0..3)
        .filter(|&k| {
            let threshold: f32 = (0..3).map(|c| blend[c] * f32::from(weights[c].map_or(255, |w| w[k])) / 255.0).sum();
            threshold < u
        })
        .count()
}

/// Salt of the random number a strand's curl is picked by (ours, as
/// [`TYPE_SALT`]).
const CURL_SALT: u32 = 0x2545_f491;

/// A strand's curl (a number into [`Groom::curls`]): how many of the blend
/// of its three guides' cumulative curl weights (+0x28, out of 255) fall
/// under a random number of the strand, modulo the number of curls, as
/// the interpolation program picks it; by two random bits where the
/// groom has no weights.
fn curl_choice(groom: &Groom, tri: &[u32; 3], blend: [f32; 3], seed: u32) -> usize {
    let count = groom.curls.len().max(1);
    let u = unit_random(seed ^ CURL_SALT);
    let weights = tri.map(|g| groom.curl_weights.get(g as usize).copied());
    if weights.iter().any(Option::is_none) {
        return (mix(seed ^ 0x00c0_ffee) & 3) as usize % count;
    }
    let under = (0..3)
        .filter(|&k| {
            let threshold: f32 = (0..3).map(|c| blend[c] * f32::from(weights[c].map_or(255, |w| w[k])) / 255.0).sum();
            threshold < u
        })
        .count();
    under % count
}

/// The share of its length a strand keeps after the groom's two random
/// cuts (+0x64, +0x68).
fn kept_length(groom: &Groom, seed: u32) -> f32 {
    groom.length_cuts[0].share(unit_random(seed ^ CUT_SALTS[0])) * groom.length_cuts[1].share(unit_random(seed ^ CUT_SALTS[1]))
}

/// `points` cut to `share` of their length, as many points as before
/// spread over what is left.
fn cut_to(points: Vec<[f32; 3]>, share: f32) -> Vec<[f32; 3]> {
    if share >= 1.0 || points.len() < 2 {
        return points;
    }
    let mut lengths = vec![0.0f32; points.len()];
    for k in 1..points.len() {
        lengths[k] = lengths[k - 1] + length(sub(points[k], points[k - 1]));
    }
    let kept = share * lengths[points.len() - 1];
    let last = (points.len() - 1) as f32;
    (0..points.len()).map(|k| along(&points, &lengths, kept * k as f32 / last).0).collect()
}

/// One strand of `set` from the guides of `tri`, its root placed by `seed`.
fn grow(groom: &Groom, tri: &[u32; 3], (seed, set): (u32, Set), growth: &Growth) -> Strand {
    let points = shaped(groom, tri, (seed, set), growth);
    let row = groom.page_width.as_ref().unwrap_or(&growth.width);
    let band = strand_type(groom, tri, root_blend(seed), seed);
    let along = rows_along(&points, groom.ramp_length);
    let widths = strand_widths(row, growth.drawn_share, band, &along);
    Strand { points, widths, along, band }
}

/// Where each of `points` reads the atlas rows: its length from the root
/// over `ramp_length`, at most 1, as the vertex program reads the rows
/// where the instance's bit 0 is clear (`s = sat(length x 1 / ramp)`, the
/// reciprocal at the record's +0x5e); its share `t` of the points where
/// the groom has no ramp.
fn rows_along(points: &[[f32; 3]], ramp_length: Option<f32>) -> Vec<f32> {
    let last = points.len().saturating_sub(1).max(1) as f32;
    let Some(ramp) = ramp_length.filter(|r| *r > 0.0) else {
        return (0..points.len()).map(|k| k as f32 / last).collect();
    };
    let mut length = 0.0f32;
    let mut out = Vec::with_capacity(points.len());
    for k in 0..points.len() {
        if k > 0 {
            length += self::length(sub(points[k], points[k - 1]));
        }
        out.push((length / ramp).min(1.0));
    }
    out
}

/// The points of the strand from the guides of `tri` placed by `seed`:
/// their blend (`CS_InterpolateStrands`), styled by a curl where the
/// groom has them (`CS_InterpolateStrandStyle`). An unstyled strand is
/// the blend alone, as the title's, a second-set strand lifted off it
/// (`lift.rs`): nothing else moves a strand off its guides.
fn shaped(groom: &Groom, tri: &[u32; 3], (seed, set): (u32, Set), growth: &Growth) -> Vec<[f32; 3]> {
    let blend = root_blend(seed);
    let mut points = cut_to(blended(groom, tri, blend), kept_length(groom, seed));
    if set == Set::Second {
        points = lifted(groom, tri, blend, points, seed);
    }
    let curl = (growth.styling && !groom.curls.is_empty()).then(|| {
        let pick = mix(seed ^ 0x00c0_ffee);
        // Frame mode 1 never mirrors; the others by a random bit.
        let mirrored = groom.frame_mode != 1 && pick >> 4 & 1 == 1;
        (&groom.curls[curl_choice(groom, tri, blend, seed)], mirrored)
    });
    let Some((curl, mirrored)) = curl else {
        return points;
    };
    // The three guides' turns, blended by the root's place as the
    // program blends their angles.
    let turns = [0, 1, 2].map(|i| (groom.twists.get(tri[i] as usize).copied(), blend[i]));
    styled(
        &points,
        curl,
        mirrored,
        &turns,
        frame_start(groom, tri, &points, seed),
        strand_points(groom, growth),
    )
}

/// The widths of a strand of type `band`, each point at its place
/// `along` the row: the row's, over the share drawn.
fn strand_widths(row: &WidthRow, drawn_share: f32, band: usize, along: &[f32]) -> Vec<f32> {
    along.iter().map(|&s| drawn_width(row.at(band, s), drawn_share)).collect()
}

/// The blend of `tri`'s three guides by `blend`, point by point.
fn blended(groom: &Groom, tri: &[u32; 3], blend: [f32; 3]) -> Vec<[f32; 3]> {
    let guides = tri.map(|g| groom.guide(g as usize));
    (0..groom.points_per_guide)
        .map(|k| {
            let at = |c: usize| {
                (0..3)
                    .map(|i| guides[i].get(k).map_or(0.0, |p| p[c]) * blend[i])
                    .sum::<f32>()
            };
            [at(0), at(1), at(2)]
        })
        .collect()
}

/// The directions about the root's tangent a styled strand's frame may
/// start from, one picked by the strand's random number.
const FRAME_DIRECTIONS: u32 = 64;
const FRAME_SALT: u32 = 0x6a09_e667;

/// The direction a styled strand's frame starts from, by the groom's
/// frame mode ([`Groom::frame_mode`], as the interpolation program
/// starts it): mode 0 the scalp triangle's first edge, from its first
/// guide's root to its second's (the same for every strand of the
/// triangle, so their curls lie alike); modes 2 and 3 one of
/// [`FRAME_DIRECTIONS`] directions in the triangle's plane, `cos a` along
/// that edge and `sin a` along the square to it, `a` picked by the
/// strand's random number. The program's table is 64 scattered points
/// (not unit, the lift's table: `lift.rs`), not reproduced; only their
/// directions count here, so these are evenly spaced (inferred). Mode 1
/// (a direction worked out from the strand, not ported) and a triangle
/// with no area take [`tangent_frame`]. [`styled`] makes the direction
/// square to each point's tangent and turns it by the guides' blended
/// angles.
fn frame_start(groom: &Groom, tri: &[u32; 3], points: &[[f32; 3]], seed: u32) -> [f32; 3] {
    let root = |corner: usize| groom.guide(tri[corner] as usize).first().map_or([0.0; 3], |p| [p[0], p[1], p[2]]);
    let origin = root(0);
    let Some(edge) = unit(sub(root(1), origin)) else {
        return tangent_frame(points, seed);
    };
    let to_third = sub(root(2), origin);
    let across = unit(sub(to_third, scale(edge, dot(to_third, edge))));
    match (groom.frame_mode, across) {
        (0, _) => edge,
        (2 | 3, Some(across)) => {
            let angle = frame_angle(seed);
            add(scale(edge, angle.cos()), scale(across, angle.sin()))
        }
        _ => tangent_frame(points, seed),
    }
}

/// The angle of the frame direction picked by `seed` among
/// [`FRAME_DIRECTIONS`] evenly spaced ones.
fn frame_angle(seed: u32) -> f32 {
    let pick = mix(seed ^ FRAME_SALT) % FRAME_DIRECTIONS;
    pick as f32 * std::f32::consts::TAU / FRAME_DIRECTIONS as f32
}

/// A random frame direction about the root's tangent (where the
/// triangle's plane gives none): one of [`FRAME_DIRECTIONS`] from two
/// axes square to the tangent, the world axis least along it first.
fn tangent_frame(points: &[[f32; 3]], seed: u32) -> [f32; 3] {
    let tangent = points.get(1).and_then(|&p| unit(sub(p, points[0]))).unwrap_or([0.0, 0.0, -1.0]);
    let axis = if tangent[0].abs() < 0.6 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let first = unit(sub(axis, scale(tangent, dot(axis, tangent)))).unwrap_or([1.0, 0.0, 0.0]);
    let second = cross(tangent, first);
    let angle = frame_angle(seed);
    add(scale(first, angle.cos()), scale(second, angle.sin()))
}

/// A turn about `axis` (unit) of `v` by `angle`.
fn turned(v: [f32; 3], axis: [f32; 3], angle: f32) -> [f32; 3] {
    let (s, c) = angle.sin_cos();
    add(add(scale(v, c), scale(cross(axis, v), s)), scale(axis, dot(axis, v) * (1.0 - c)))
}

/// The turn about the strand at share `t` (0 root, 1 tip), eased between
/// a guide's four turns (bytes: -pi to pi, `2 pi / 255` a step, as the
/// program reads them).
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

/// The place and tangent at arc length `s` along `points`.
fn along(points: &[[f32; 3]], lengths: &[f32], s: f32) -> ([f32; 3], [f32; 3]) {
    let n = points.len();
    let k = lengths.partition_point(|&l| l <= s).clamp(1, n - 1);
    let span = (lengths[k] - lengths[k - 1]).max(1e-9);
    let frac = ((s - lengths[k - 1]) / span).clamp(0.0, 1.0);
    let place = add(points[k - 1], scale(sub(points[k], points[k - 1]), frac));
    let tangent = unit(sub(points[k], points[k - 1])).unwrap_or([0.0, 0.0, -1.0]);
    (place, tangent)
}

/// The radius a curl's offset is pulled toward, metres.
const CURL_LEAST_RADIUS: f32 = 0.0008;
/// The instance's curl strength (its record's +328 byte 0 over 255): the
/// writer is not found; every captured instance held 255.
const CURL_STRENGTH: f32 = 1.0;
/// A point's envelope `k` (0-3, two bits a point, the interpolation's
/// `round(3 x` a per-point blended value` + 0.5)`): that value is not
/// traced, so 0 (inferred).
const CURL_ENVELOPE: f32 = 0.0;

/// A curl's offset with its radius `r` pulled toward
/// [`CURL_LEAST_RADIUS`]: `0.0008 + (r - 0.0008) min(1 - k / 3, strength)`
/// (the style program's, feed 69, port question 4).
fn curl_pull(offset: [f32; 2], envelope: f32, strength: f32) -> [f32; 2] {
    let radius = (offset[0] * offset[0] + offset[1] * offset[1]).sqrt();
    if radius <= 0.0 {
        return offset;
    }
    let pulled = CURL_LEAST_RADIUS + (radius - CURL_LEAST_RADIUS) * (1.0 - envelope / 3.0).min(strength);
    [offset[0] * pulled / radius, offset[1] * pulled / radius]
}

/// A strand styled by `curl`: `count` points, each at the curl's share of
/// the strand's length and moved across it by the curl's offset, in the
/// frame `across` (made square to the strand) turned by the blend of its
/// guides' `turns` (each with its weight); `mirrored` turns the curl
/// over. Each offset's radius is pulled toward [`CURL_LEAST_RADIUS`] by
/// [`curl_pull`].
fn styled(
    points: &[[f32; 3]],
    curl: &Curl,
    mirrored: bool,
    turns: &[(Option<[u8; 4]>, f32); 3],
    across: [f32; 3],
    count: usize,
) -> Vec<[f32; 3]> {
    if points.len() < 2 {
        return points.to_vec();
    }
    let mut lengths = vec![0.0f32; points.len()];
    for k in 1..points.len() {
        lengths[k] = lengths[k - 1] + length(sub(points[k], points[k - 1]));
    }
    let total = lengths[points.len() - 1];
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let t = i as f32 / (count - 1).max(1) as f32;
        let (offset, share) = curl.at(t);
        let (base, tangent) = along(points, &lengths, share * total);
        let reference = sub(across, scale(tangent, dot(across, tangent)));
        let twist: f32 = turns.iter().map(|&(guide, weight)| weight * twist_at(guide, t)).sum();
        let normal = turned(unit(reference).unwrap_or([1.0, 0.0, 0.0]), tangent, twist);
        let binormal = cross(tangent, normal);
        let side = if mirrored { -1.0 } else { 1.0 };
        let pulled = curl_pull(offset, CURL_ENVELOPE, CURL_STRENGTH);
        out.push(add(
            base,
            add(scale(normal, side * pulled[0]), scale(binormal, pulled[1])),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::image;
    use super::*;
    use super::super::LengthCut;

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
    fn strands_blend_their_guides_and_take_their_rows_widths() {
        let groom = Groom::read(&image(5)).unwrap();
        let row = WidthRow::constant(0.0002);
        for roots in [Roots::Title, Roots::Spread] {
            let growth = Growth {
                segments: 400,
                most: 1000,
                width: row,
                drawn_share: 0.5,
                roots,
                ..Growth::default()
            };
            let grown = strands(&groom, &growth);
            // Even density and no triangle bytes: every strand tried is kept.
            assert_eq!(grown.len(), 100, "{roots:?}");
            for Strand { points, widths, .. } in &grown {
                // Roots on the scalp square, hanging down 20 cm.
                assert!(
                    points[0][0].abs() <= 0.1001 && points[0][1].abs() <= 0.1001,
                    "{:?}",
                    points[0]
                );
                assert!((points[0][2] - points[4][2] - 0.2).abs() < 2e-3);
                // Half the strands drawn: each twice the row's width.
                assert!(
                    widths.iter().all(|w| (w - 0.0004).abs() < 1e-9),
                    "{widths:?}"
                );
            }
        }
        // The fallback row: a tenth of a millimetre or so, wider than at
        // the root a third of the way down.
        let grown = strands(
            &groom,
            &Growth {
                segments: 400,
                most: 1000,
                ..Growth::default()
            },
        );
        let widths = &grown[0].widths;
        assert!(
            widths[0] > 0.0001 && widths[0] < 0.00015 && widths[1] > widths[0],
            "{widths:?}"
        );
    }

    #[test]
    fn title_roots_spread_by_their_triangles_first_bytes_and_counts() {
        let mut image = image(5);
        // Per triangle a word: byte 0 is 1 for the first, 9 for the
        // second (the strands each roots of ten); byte 2 is 1 for both.
        let words = image.graphics.len();
        image.graphics.extend_from_slice(&(1u32 | 1 << 16).to_le_bytes());
        image.graphics.extend_from_slice(&(9u32 | 1 << 16).to_le_bytes());
        image.graphics[0x48..0x4c].copy_from_slice(&(words as u32).to_le_bytes());
        let mut groom = Groom::read(&image).unwrap();
        assert_eq!((groom.root_weight(0), groom.root_weight(1)), (1.0, 9.0));
        assert_eq!(groom.root_weights()[0], 5.0);
        // The whole counts times the share drawn are tried.
        groom.strand_counts = [2000, 0];
        let growth = Growth { segments: 400, most: 10, drawn_share: 0.5, ..Growth::default() };
        let found = roots(&groom, &growth);
        assert!(found.len() <= 1000 && found.len() > 900, "{}", found.len());
        // The second triangle keeps every try (its chance, 9 over 5, is
        // capped at 1), the first one in five: five strands on the second
        // for each on the first.
        let on_second = found.iter().filter(|(tri, _, _)| *tri == groom.triangles[1]).count();
        let on_first = found.len() - on_second;
        assert!(on_second > 4 * on_first && on_second < 6 * on_first, "{on_second} of {}", found.len());
        // The guides' density bytes are not read.
        groom.density = vec![0; 4];
        assert_eq!(roots(&groom, &growth).len(), found.len());
    }

    #[test]
    fn the_second_set_weighs_its_triangles_third_bytes_and_its_guides_first() {
        let mut image = image(5);
        let words = image.graphics.len();
        image.graphics.extend_from_slice(&(1u32 << 16).to_le_bytes());
        image.graphics.extend_from_slice(&(3u32 << 16).to_le_bytes());
        image.graphics[0x48..0x4c].copy_from_slice(&(words as u32).to_le_bytes());
        let mut groom = Groom::read(&image).unwrap();
        groom.guide_weights = vec![2; 4];
        assert_eq!(groom.second_weight(1, [0.2, 0.3, 0.5]), 6.0);
        assert_eq!(groom.root_weights()[1], 4.0);
        groom.strand_counts = [0, 400];
        let found = roots(&groom, &Growth { drawn_share: 1.0, ..Growth::default() });
        let on_second = found.iter().filter(|(tri, _, _)| *tri == groom.triangles[1]).count();
        assert!(found.len() > 300 && found.len() <= 400, "{}", found.len());
        assert!(on_second > 2 * (found.len() - on_second), "{on_second} of {}", found.len());
    }

    #[test]
    fn rows_run_along_the_ramp_length_or_the_strands_share() {
        let points: Vec<[f32; 3]> = (0..5).map(|k| [0.0, 0.0, -0.05 * k as f32]).collect();
        assert_eq!(rows_along(&points, None), vec![0.0, 0.25, 0.5, 0.75, 1.0]);
        // A 10 cm ramp on a 20 cm strand: the tip's sample from halfway.
        let along = rows_along(&points, Some(0.1));
        assert!((along[1] - 0.5).abs() < 1e-5 && along[2] == 1.0 && along[4] == 1.0, "{along:?}");
        // The widths follow: the row's tip from halfway down.
        let mut row = WidthRow::constant(0.0002);
        row.bands[0][super::super::atlas::SAMPLES - 1] = 0.00005;
        let widths = strand_widths(&row, 1.0, 0, &along);
        assert!(widths[1] > 0.0001 && (widths[3] - 0.00005).abs() < 1e-9, "{widths:?}");
    }

    #[test]
    fn an_unstyled_strand_is_the_blend_of_its_guides_alone() {
        // The guides hang straight down from the square's corners: every
        // strand does too, inside the square, at the guides' heights.
        let groom = Groom::read(&image(5)).unwrap();
        for Strand { points, .. } in strands(&groom, &Growth { segments: 4000, most: 200, ..Growth::default() }) {
            let root = points[0];
            for (k, p) in points.iter().enumerate() {
                assert!((p[0] - root[0]).abs() < 1e-5 && (p[1] - root[1]).abs() < 1e-5, "{points:?}");
                assert!((p[2] - (0.7 - 0.05 * k as f32)).abs() < 2e-3, "{points:?}");
                assert!(p[0].abs() <= 0.1 + 1e-5 && p[1].abs() <= 0.1 + 1e-5);
            }
        }
    }

    #[test]
    fn a_strands_type_counts_its_roots_thresholds_under_its_random_number() {
        let mut groom = Groom::read(&image(5)).unwrap();
        let tri = groom.triangles[0];
        // Every threshold at 0: every strand is of the last type; all at
        // 255: of the first.
        groom.type_weights = vec![[0, 0, 0, 255]; 4];
        assert!((0..50).all(|s| strand_type(&groom, &tri, root_blend(s), s) == 3));
        groom.type_weights = vec![[255, 255, 255, 255]; 4];
        assert!((0..50).all(|s| strand_type(&groom, &tri, root_blend(s), s) == 0));
        // Even thresholds: each type about a quarter of the strands.
        groom.type_weights = vec![[64, 128, 192, 255]; 4];
        let mut counts = [0; 4];
        (0..4000).for_each(|s| counts[strand_type(&groom, &tri, root_blend(s), s)] += 1);
        assert!(counts.iter().all(|&c| (800..1200).contains(&c)), "{counts:?}");
    }

    #[test]
    fn a_length_cut_shortens_strands_between_its_floor_and_whole() {
        let cut = LengthCut { amount: 1.0, floor: 0.5 };
        assert!((cut.share(0.0) - 0.5).abs() < 1e-6 && (cut.share(1.0) - 1.0).abs() < 1e-6);
        assert_eq!(LengthCut::default().share(0.3), 1.0, "no amount: no cut");
        let points: Vec<[f32; 3]> = (0..5).map(|k| [0.0, 0.0, -0.1 * k as f32]).collect();
        let cut_points = cut_to(points, 0.5);
        assert_eq!(cut_points.len(), 5);
        assert!((cut_points[4][2] + 0.2).abs() < 1e-5, "{cut_points:?}");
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

    /// No guide turns.
    const UNTURNED: [(Option<[u8; 4]>, f32); 3] = [(None, 1.0), (None, 0.0), (None, 0.0)];

    #[test]
    fn a_tangent_frame_starts_square_to_its_root_among_64_directions() {
        let points: Vec<[f32; 3]> = (0..5).map(|k| [0.0, 0.0, -0.05 * k as f32]).collect();
        let starts: Vec<[f32; 3]> = (0..400).map(|s| tangent_frame(&points, s)).collect();
        for d in &starts {
            assert!(d[2].abs() < 1e-5 && (length(*d) - 1.0).abs() < 1e-5, "{d:?}");
        }
        let mut angles: Vec<i32> = starts.iter().map(|d| (d[1].atan2(d[0]).to_degrees() * 64.0 / 360.0).round() as i32).collect();
        angles.sort_unstable();
        angles.dedup();
        assert!(angles.len() > 50 && angles.len() <= 65, "{}", angles.len());
    }

    #[test]
    fn a_curls_radius_is_pulled_toward_the_least_by_its_envelope_and_strength() {
        let at = |o: [f32; 2]| (o[0] * o[0] + o[1] * o[1]).sqrt();
        assert!((at(curl_pull([0.0, 0.01], 0.0, 1.0)) - 0.01).abs() < 1e-7, "whole strength: unchanged");
        assert!((at(curl_pull([0.01, 0.0], 3.0, 1.0)) - CURL_LEAST_RADIUS).abs() < 1e-7, "envelope 3: the least");
        assert!((at(curl_pull([0.0, 0.0108], 0.0, 0.5)) - 0.0058).abs() < 1e-6, "half strength: halfway");
    }

    #[test]
    fn a_styled_strand_winds_about_its_line_at_the_curls_radius() {
        let points: Vec<[f32; 3]> = (0..5).map(|k| [0.0, 0.0, -0.05 * k as f32]).collect();
        let curl = circle(0.01, 9);
        let out = styled(&points, &curl, false, &UNTURNED, [1.0, 0.0, 0.0], 9);
        assert_eq!(out.len(), 9);
        for p in &out {
            let off = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!((off - 0.01).abs() < 1e-3, "{p:?}");
        }
        // The quarter point: a quarter of the way down, turned a quarter.
        assert!((out[2][2] + 0.05).abs() < 1e-3 && out[2][1].abs() > 0.009, "{:?}", out[2]);
        // Mirrored: the first axis turns over.
        let flipped = styled(&points, &curl, true, &UNTURNED, [1.0, 0.0, 0.0], 9);
        assert!((flipped[0][0] + out[0][0]).abs() < 1e-5);
        // A half turn about the strand at the root turns the curl's plane.
        let twisted = styled(
            &points,
            &curl,
            false,
            &[(Some([255, 255, 255, 255]), 1.0), (None, 0.0), (None, 0.0)],
            [1.0, 0.0, 0.0],
            9,
        );
        assert!(
            (twisted[0][0] + out[0][0]).abs() < 1e-3,
            "{:?} {:?}",
            twisted[0],
            out[0]
        );
    }

    #[test]
    fn a_frame_starts_by_the_grooms_mode() {
        let mut groom = Groom::read(&image(5)).unwrap();
        let tri = [0, 1, 2];
        let points: Vec<[f32; 3]> = (0..5).map(|k| [0.0, 0.0, -0.05 * k as f32]).collect();
        // Mode 0: the triangle's first edge, from guide 0's root to guide
        // 1's, for every strand of the triangle.
        groom.frame_mode = 0;
        for seed in [1, 2, 3, 99] {
            let start = frame_start(&groom, &tri, &points, seed);
            assert!((start[0] - 1.0).abs() < 1e-5 && start[1].abs() < 1e-5, "{start:?}");
        }
        // Modes 2 and 3: random, in the triangle's plane.
        groom.frame_mode = 3;
        let starts: Vec<[f32; 3]> = (0..8).map(|seed| frame_start(&groom, &tri, &points, seed)).collect();
        assert!(starts.iter().all(|s| s[2].abs() < 1e-5 && (length(*s) - 1.0).abs() < 1e-4));
        assert!(starts.windows(2).any(|w| length(sub(w[0], w[1])) > 0.1));
    }

    #[test]
    fn a_curl_is_picked_by_its_guides_weights() {
        let mut groom = Groom::read(&image(5)).unwrap();
        groom.curls = vec![Curl::default(); 2];
        let blend = [0.2, 0.3, 0.5];
        // Every threshold at 255: none falls under the number, curl 0.
        groom.curl_weights = vec![[255; 4]; 4];
        assert!((0..32).all(|seed| curl_choice(&groom, &[0, 1, 2], blend, seed) == 0));
        // Every threshold at 0: all three fall under it, 3 modulo 2.
        groom.curl_weights = vec![[0, 0, 0, 255]; 4];
        assert!((0..32).all(|seed| curl_choice(&groom, &[0, 1, 2], blend, seed) == 1));
    }
}

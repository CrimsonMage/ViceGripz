//! A named character's face painted from its own low-detail stand-in.
//!
//! The title's heads are one shared template whose likeness and colour
//! are made at run time (`docs/vicegripz.md`, per-head data); a named
//! cutscene character also has a low-detail head of its own
//! (`cs_<name>_legacyheadcs_...`, some 300 points) whose colour map is a
//! stored picture of that face (brows, eyes, lips, skin, the hairline),
//! in the same space as the template head. [`paint`] lays that picture
//! onto the template head's own texture coordinates: each texel of the
//! head's map takes the colour of the stand-in's surface nearest the
//! point of the head it covers.

use crate::mesh::{Influences, Mesh};
use crate::pixels::Image;

/// The cell of the grid the stand-in's triangles are kept in (metres).
const CELL: f32 = 0.02;
/// Passes of growing the painted texels into the unpainted ones about
/// them, so the map's filtering never reads unpainted texels at a seam.
const GROW: usize = 4;

type Point = [f32; 3];

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The barycentric weights of the point of triangle `abc` nearest `p`
/// (Ericson, Real-Time Collision Detection, 5.1.5).
fn nearest_on_triangle(p: Point, a: Point, b: Point, c: Point) -> [f32; 3] {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return [1.0 - v, v, 0.0];
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - w, w];
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    [1.0 - v - w, v, w]
}

fn blend<const N: usize>(w: [f32; 3], a: [f32; N], b: [f32; N], c: [f32; N]) -> [f32; N] {
    std::array::from_fn(|k| w[0] * a[k] + w[1] * b[k] + w[2] * c[k])
}

/// The stand-in's triangles in a grid of [`CELL`]s, for the nearest one.
struct Surface<'a> {
    mesh: &'a Mesh,
    cells: std::collections::HashMap<[i32; 3], Vec<usize>>,
}

fn cell(p: Point) -> [i32; 3] {
    p.map(|c| (c / CELL).floor() as i32)
}

impl<'a> Surface<'a> {
    fn of(mesh: &'a Mesh) -> Surface<'a> {
        let mut cells: std::collections::HashMap<[i32; 3], Vec<usize>> = std::collections::HashMap::new();
        for (k, t) in mesh.triangles.iter().enumerate() {
            let corners = t.map(|i| mesh.points[i as usize]);
            let low = cell(std::array::from_fn(|a| corners.iter().map(|p| p[a]).fold(f32::MAX, f32::min)));
            let high = cell(std::array::from_fn(|a| corners.iter().map(|p| p[a]).fold(f32::MIN, f32::max)));
            for x in low[0]..=high[0] {
                for y in low[1]..=high[1] {
                    for z in low[2]..=high[2] {
                        cells.entry([x, y, z]).or_default().push(k);
                    }
                }
            }
        }
        Surface { mesh, cells }
    }

    /// The texture coordinates of the surface's point nearest `p`.
    fn uv_nearest(&self, p: Point) -> Option<[f32; 2]> {
        self.nearest(p).map(|(_, uv)| uv)
    }

    /// The squared distance to the surface's point nearest `p` and its
    /// texture coordinates: of the triangles of the cells about it, else
    /// of the whole surface.
    fn nearest(&self, p: Point) -> Option<(f32, [f32; 2])> {
        let m = self.mesh;
        let (d, k, w) = self.nearest_on(p)?;
        let [a, b, c] = m.triangles[k].map(|i| i as usize);
        Some((d, blend(w, m.uvs[a], m.uvs[b], m.uvs[c])))
    }

    /// The squared distance to the surface's point nearest `p`, its
    /// triangle and the corners' weights there.
    fn nearest_on(&self, p: Point) -> Option<(f32, usize, [f32; 3])> {
        let c = cell(p);
        let mut near: Vec<usize> = Vec::new();
        for r in 1..=2 {
            for x in -r..=r {
                for y in -r..=r {
                    for z in -r..=r {
                        if let Some(list) = self.cells.get(&[c[0] + x, c[1] + y, c[2] + z]) {
                            near.extend_from_slice(list);
                        }
                    }
                }
            }
            if !near.is_empty() {
                break;
            }
        }
        let candidates: Box<dyn Iterator<Item = usize>> = if near.is_empty() { Box::new(0..self.mesh.triangles.len()) } else { Box::new(near.into_iter()) };
        let m = self.mesh;
        candidates
            .map(|k| {
                let [a, b, c] = m.triangles[k].map(|i| i as usize);
                let w = nearest_on_triangle(p, m.points[a], m.points[b], m.points[c]);
                let q = blend(w, m.points[a], m.points[b], m.points[c]);
                let d = sub(p, q);
                (dot(d, d), k, w)
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
    }
}

/// A finer mesh's skin taken from a coarser one of the same part where
/// the coarser one's skin moves: the title skins its coarser heads to the
/// face rig's bones (`FB_Retargeting_*`, moved by the face rig programs,
/// `anim::rig`) and moves its detailed heads otherwise (a learned shape
/// model, not read). Each point of `fine` within `reach` metres of
/// `coarse`'s surface whose nearest point there has weight on a bone
/// `moving` names (by the hash of its name in `coarse_palette`) takes
/// that point's skin: its triangle's corners' bones blended by the
/// point's place on it, the eight heaviest kept, out of 255; the other
/// points keep their own. A derived skin, not the title's: the detailed
/// head then moves as the coarser one does.
///
/// The skin returned names bones of the palette returned: `fine`'s own,
/// then `coarse_palette`'s.
pub fn carry_skin(fine: &Mesh, fine_palette: &[u32], coarse: &Mesh, coarse_palette: &[u32], moving: &dyn Fn(u32) -> bool, reach: f32) -> (Vec<Influences>, Vec<u32>) {
    let palette: Vec<u32> = fine_palette.iter().chain(coarse_palette).copied().collect();
    let offset = fine_palette.len();
    let source = SkinSource::of(coarse);
    let carried = |p: Point| -> Option<Influences> {
        let mut shares = source.shares(p, reach).filter(|s| s.iter().any(|&(b, w)| w > 0.0 && coarse_palette.get(b).is_some_and(|&h| moving(h))))?;
        Some(influences(&mut shares, offset))
    };
    let skin = fine.points.iter().enumerate().map(|(i, &p)| carried(p).unwrap_or_else(|| fine.skin.get(i).copied().unwrap_or_default())).collect();
    (skin, palette)
}

/// A skinned mesh's surface, to read its skin at the nearest point.
pub struct SkinSource<'a> {
    surface: Surface<'a>,
}

impl<'a> SkinSource<'a> {
    pub fn of(mesh: &'a Mesh) -> SkinSource<'a> {
        SkinSource { surface: Surface::of(mesh) }
    }

    /// The skin at the surface's point nearest `p`, within `reach`
    /// metres: its triangle's corners' bones (numbers into the mesh's
    /// palette) and their shares, blended by the point's place on it.
    pub fn shares(&self, p: Point, reach: f32) -> Option<Vec<(usize, f32)>> {
        let mesh = self.surface.mesh;
        let (_, k, w) = self.surface.nearest_on(p).filter(|(d, _, _)| *d <= reach * reach)?;
        let mut shares: Vec<(usize, f32)> = Vec::new();
        for (corner, weight) in mesh.triangles[k].iter().zip(w) {
            let skin = mesh.skin.get(*corner as usize)?;
            let total: f32 = skin[8..].iter().map(|&v| f32::from(v)).sum::<f32>().max(1.0);
            for j in (0..8).filter(|&j| skin[8 + j] > 0) {
                let share = weight * f32::from(skin[8 + j]) / total;
                match shares.iter_mut().find(|(b, _)| *b == usize::from(skin[j])) {
                    Some(s) => s.1 += share,
                    None => shares.push((usize::from(skin[j]), share)),
                }
            }
        }
        Some(shares)
    }
}

/// The eight heaviest of `shares` (bone, weight) as influences out of
/// 255, the bones offset by `offset` in the palette.
fn influences(shares: &mut [(usize, f32)], offset: usize) -> Influences {
    shares.sort_by(|a, b| b.1.total_cmp(&a.1));
    let kept = &shares[..shares.len().min(8)];
    let total: f32 = kept.iter().map(|s| s.1).sum::<f32>().max(1e-9);
    let mut out: Influences = [0; 16];
    let mut given = 0u16;
    for (j, &(bone, share)) in kept.iter().enumerate() {
        out[j] = (bone + offset) as u16;
        out[8 + j] = (share / total * 255.0).round() as u16;
        given += out[8 + j];
    }
    // Rounding: the heaviest takes what is left over, so the sum is 255.
    out[8] = (i32::from(out[8]) + 255 - i32::from(given)).clamp(0, 255) as u16;
    out
}

/// A texture coordinate in 0 to 1 as it is, else repeated into it.
fn wrapped(u: f32) -> f32 {
    if (0.0..=1.0).contains(&u) { u } else { u.rem_euclid(1.0) }
}

/// How far `head` is from the surface of `stand_in`: the mean distance
/// of a sample of the head's points (one in 16) to its nearest point.
pub fn misfit(head: &Mesh, stand_in: &Mesh) -> f32 {
    if stand_in.triangles.is_empty() {
        return f32::MAX;
    }
    let surface = Surface::of(stand_in);
    let gaps: Vec<f32> = head.points.iter().step_by(16).filter_map(|&p| surface.nearest(p).map(|(d2, _)| d2.sqrt())).collect();
    if gaps.is_empty() { f32::MAX } else { gaps.iter().sum::<f32>() / gaps.len() as f32 }
}

/// The picture's colour at `uv` (repeating), read bilinearly.
fn sample(picture: &Image, uv: [f32; 2]) -> [u8; 4] {
    let (w, h) = (picture.width as f32, picture.height as f32);
    let x = uv[0].rem_euclid(1.0) * w - 0.5;
    let y = uv[1].rem_euclid(1.0) * h - 0.5;
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let texel = |tx: f32, ty: f32| {
        let tx = (tx as i64).rem_euclid(picture.width as i64) as usize;
        let ty = (ty as i64).rem_euclid(picture.height as i64) as usize;
        let at = 4 * (ty * picture.width as usize + tx);
        std::array::from_fn::<f32, 4, _>(|k| f32::from(picture.rgba[at + k]))
    };
    let (a, b, c, d) = (texel(x0, y0), texel(x0 + 1.0, y0), texel(x0, y0 + 1.0), texel(x0 + 1.0, y0 + 1.0));
    std::array::from_fn(|k| {
        let top = a[k] + (b[k] - a[k]) * fx;
        let bottom = c[k] + (d[k] - c[k]) * fx;
        (top + (bottom - top) * fy).round().clamp(0.0, 255.0) as u8
    })
}

/// The head's colour map (`size` texels a side) painted from the
/// stand-in's picture: each texel the head's triangles cover in its
/// texture coordinates takes the colour of the stand-in's surface
/// nearest the point it covers; the unpainted texels about them take
/// their neighbours' colours ([`GROW`] passes). `None` where the head or
/// the stand-in has no texture coordinates.
pub fn paint(head: &Mesh, stand_in: &Mesh, picture: &Image, size: u32) -> Option<Image> {
    if head.uvs.len() != head.points.len() || stand_in.uvs.len() != stand_in.points.len() || stand_in.triangles.is_empty() {
        return None;
    }
    let surface = Surface::of(stand_in);
    let n = size as usize;
    let mut rgba = vec![0u8; 4 * n * n];
    let mut painted = vec![false; n * n];
    for t in &head.triangles {
        let [a, b, c] = t.map(|i| i as usize);
        let uv = [a, b, c].map(|i| head.uvs[i].map(|u| wrapped(u) * size as f32));
        let low = [0, 1].map(|k| uv.iter().map(|p| p[k]).fold(f32::MAX, f32::min).floor().max(0.0) as usize);
        let high = [0, 1].map(|k| (uv.iter().map(|p| p[k]).fold(f32::MIN, f32::max).ceil() as usize).min(n - 1));
        let area = (uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1]);
        if area.abs() < 1e-12 {
            continue;
        }
        for y in low[1]..=high[1] {
            for x in low[0]..=high[0] {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let w1 = ((p[0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (p[1] - uv[0][1])) / area;
                let w2 = ((uv[1][0] - uv[0][0]) * (p[1] - uv[0][1]) - (p[0] - uv[0][0]) * (uv[1][1] - uv[0][1])) / area;
                let w = [1.0 - w1 - w2, w1, w2];
                if w.iter().any(|&k| k < -1e-4) {
                    continue;
                }
                let at = blend(w, head.points[a], head.points[b], head.points[c]);
                if let Some(from) = surface.uv_nearest(at) {
                    let k = y * n + x;
                    rgba[4 * k..4 * k + 4].copy_from_slice(&sample(picture, from));
                    rgba[4 * k + 3] = 255;
                    painted[k] = true;
                }
            }
        }
    }
    without_eye_whites(&mut rgba, &painted);
    grow(&mut rgba, &mut painted, n);
    Some(Image { width: size, height: size, rgba })
}

/// How much brighter than the painted texels' median a texel must be to
/// be taken for an eye's white (or a highlight) rather than skin.
const WHITE_OVER_SKIN: u32 = 145;
/// How grey it must be: its channels' spread under this share of its
/// brightest (per cent). Skin, even lit, is far redder.
const WHITE_SPREAD: u32 = 22;

/// Whether a texel is an eye's white: far brighter than `limit` and grey.
fn eye_white(c: &[u8], limit: u32) -> bool {
    let (low, high) = (u32::from(c[0].min(c[1]).min(c[2])), u32::from(c[0].max(c[1]).max(c[2])));
    brightness(c) > limit && (high - low) * 100 < high * WHITE_SPREAD
}

fn brightness(c: &[u8]) -> u32 {
    u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2])
}

/// The painted texels much brighter than the painted texels' median
/// (by [`WHITE_OVER_SKIN`] per cent) and grey ([`WHITE_SPREAD`]) take the
/// mean colour of the others (by brightness alone the face's skin went
/// too, the median being the darker hair's about it):
/// the stand-in has no eyes of its own, so its picture holds their
/// whites, and the worn head's eyelids and brow ridge, nearest them,
/// took them as a pale rim under the brows.
fn without_eye_whites(rgba: &mut [u8], painted: &[bool]) {
    let mut levels: Vec<u32> = (0..painted.len()).filter(|&k| painted[k]).map(|k| brightness(&rgba[4 * k..4 * k + 3])).collect();
    if levels.is_empty() {
        return;
    }
    levels.sort_unstable();
    let limit = levels[levels.len() / 2] * WHITE_OVER_SKIN / 100;
    let (whites, skin): (Vec<usize>, Vec<usize>) = (0..painted.len()).filter(|&k| painted[k]).partition(|&k| eye_white(&rgba[4 * k..4 * k + 3], limit));
    let Some(count) = u64::try_from(skin.len()).ok().filter(|&c| c > 0) else {
        return;
    };
    let mean: [u8; 3] = std::array::from_fn(|c| (skin.iter().map(|&k| u64::from(rgba[4 * k + c])).sum::<u64>() / count) as u8);
    for k in whites {
        rgba[4 * k..4 * k + 3].copy_from_slice(&mean);
    }
}

/// Each unpainted texel next to painted ones takes their mean colour,
/// [`GROW`] times over.
fn grow(rgba: &mut [u8], painted: &mut [bool], n: usize) {
    for _ in 0..GROW {
        let before = painted.to_vec();
        for k in (0..n * n).filter(|&k| !before[k]) {
            if let Some(colour) = neighbours_mean(rgba, &before, n, k) {
                rgba[4 * k..4 * k + 4].copy_from_slice(&[colour[0], colour[1], colour[2], 255]);
                painted[k] = true;
            }
        }
    }
}

/// The mean colour of the painted texels beside texel `k` (of an `n`
/// square), if any are.
fn neighbours_mean(rgba: &[u8], painted: &[bool], n: usize, k: usize) -> Option<[u8; 3]> {
    let (x, y) = (k % n, k / n);
    let beside = [(x > 0).then(|| k - 1), (x + 1 < n).then(|| k + 1), (y > 0).then(|| k - n), (y + 1 < n).then(|| k + n)];
    let found: Vec<usize> = beside.into_iter().flatten().filter(|&j| painted[j]).collect();
    let count = u32::try_from(found.len()).ok().filter(|&c| c > 0)?;
    Some(std::array::from_fn(|c| (found.iter().map(|&j| u32::from(rgba[4 * j + c])).sum::<u32>() / count) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit square in the xz plane, as two triangles, its texture
    /// coordinates `uvs`.
    fn square(uvs: [[f32; 2]; 4], y: f32) -> Mesh {
        let mut m = Mesh::plain(vec![[0.0, y, 0.0], [0.1, y, 0.0], [0.0, y, 0.1], [0.1, y, 0.1]], vec![[0, 1, 2], [1, 3, 2]]);
        m.uvs = uvs.to_vec();
        m
    }

    #[test]
    fn the_head_takes_the_colour_of_the_stand_ins_nearest_point() {
        // The stand-in's picture: its left half red, its right half blue;
        // the stand-in lies 1 cm behind the head, its texture coordinates
        // across x, the head's mirrored (so a head texel at the left of
        // its map covers the right of the square).
        let mut rgba = Vec::new();
        for _y in 0..2 {
            for x in 0..8 {
                rgba.extend_from_slice(if x < 4 { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
            }
        }
        let picture = Image { width: 8, height: 2, rgba };
        let stand_in = square([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]], 0.01);
        let head = square([[1.0, 0.0], [0.0, 0.0], [1.0, 1.0], [0.0, 1.0]], 0.0);
        let map = paint(&head, &stand_in, &picture, 16).unwrap();
        let at = |x: usize, y: usize| &map.rgba[4 * (y * 16 + x)..4 * (y * 16 + x) + 3];
        assert_eq!(at(4, 8), [0, 0, 255], "the head's left covers the square's right: blue");
        assert_eq!(at(11, 8), [255, 0, 0]);
    }

    #[test]
    fn an_eyes_white_takes_the_skins_colour() {
        // Dark hair, lit skin, an eye's white: only the white goes.
        let mut rgba = vec![60, 45, 35, 255, 60, 45, 35, 255, 60, 45, 35, 255, 160, 110, 85, 255, 230, 228, 225, 255];
        without_eye_whites(&mut rgba, &[true; 5]);
        assert_eq!(&rgba[12..15], [160, 110, 85], "skin stays");
        assert_ne!(&rgba[16..19], [230, 228, 225], "the white goes");
    }

    #[test]
    fn a_finer_mesh_takes_the_coarser_ones_moving_skin_where_it_moves() {
        // The coarse square: its left edge on bone 0 (still), its right
        // edge on bone 1 (moving).
        let mut coarse = square([[0.0, 0.0]; 4], 0.0);
        coarse.skin = vec![[0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0], [1, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0], [1, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0]];
        // Fine points: one at the still corner, one inside the first
        // triangle (half on the still corner), one far off.
        let fine = Mesh { points: vec![[0.0, 0.0, 0.0], [0.03, 0.001, 0.02], [0.05, 2.0, 0.05]], skin: vec![[0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0]; 3], ..Mesh::default() };
        let (skin, palette) = carry_skin(&fine, &[100], &coarse, &[200, 201], &|h| h == 201, 0.01);
        assert_eq!(palette, vec![100, 200, 201]);
        assert_eq!(skin[0][8], 255, "still: its own skin");
        assert_eq!(skin[0][0], 0);
        let middle = skin[1];
        assert_eq!(middle[8..].iter().sum::<u16>(), 255);
        let on = |b: u16| (0..8).filter(|&j| middle[j] == b).map(|j| middle[8 + j]).sum::<u16>();
        assert!(on(2) > 100 && on(1) > 100, "{middle:?}");
        assert_eq!(skin[2], fine.skin[2], "out of reach: its own");
    }

    #[test]
    fn the_nearest_point_of_a_triangle_is_on_it() {
        let (a, b, c) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert_eq!(nearest_on_triangle([0.25, 0.25, 1.0], a, b, c), [0.5, 0.25, 0.25]);
        assert_eq!(nearest_on_triangle([2.0, -1.0, 0.0], a, b, c), [0.0, 1.0, 0.0]);
    }
}

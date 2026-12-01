//! Strand grooms: the title's hair, beards, brows, body hair and fur,
//! read from their own memory images, and grown into strands.
//!
//! A character's `hair*` drawable is a placeholder (one triangle); the
//! title grows hair from a **groom** at run time: guide curves on a scalp
//! mesh, skinned (`CS_PreSkinSimGuides`), simulated, and interpolated
//! into strands by compute (`CS_InterpolateStrands`), which a vertex
//! program draws as ribbons facing the camera (`VS_HairStrandGeometry`).
//! The grooms are plain payloads: images of two items (a small system
//! page and one graphics page), found by the root's type word.
//!
//! The root (system segment): at +0x1c the type word [`ROOT_TYPE`],
//! +0x30 and +0x40 the corners of its box (in the body's space, as the
//! parts are: the pelvis at the origin), +0x98 the number of bones of
//! its palette and at +0xa0 a pointer to their name hashes, +0xb8 four
//! hashes of its main bones, +0xc8 and +0xcc two words that class it
//! (+0xcc is the hash of `beard`, `brows`, ... for some; the others'
//! words are not names in the dictionary).
//!
//! The groom buffer (the whole graphics segment), as the compute
//! programs read it: at +0x00 the offset of a word per guide (byte 2
//! how densely strands grow about it), +0x10 and +0x14 the offsets of
//! eight weights and eight bones per guide, +0x40 of the scalp's
//! triangles (three 16-bit guide numbers each), +0x44 of the guides'
//! points (four half floats each: the place, then a number that falls
//! from root to tip, which the drawing program turns into the strand's
//! width), +0x48 of a word per triangle, +0x58 the number of guides
//! (16 bits) and of triangles (16 bits), +0x5c the points per guide (a
//! byte).
//!
//! Which groom goes with which `hair*` drawable is in the title's
//! character variation data, which is not among the plain payloads;
//! [`fits_head`] tells the grooms that sit on a head of a given height.

use crate::image::Image;
use crate::mesh::Mesh;
use crate::scan::Item;

/// The word at +0x1c of a groom's root.
pub const ROOT_TYPE: u32 = 0x7d8f_3db3;

/// The system page of a groom is small; larger first pages are not read.
const SMALL_PAGE: u64 = 16 << 10;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    u32_at(b, at).map(f32::from_bits)
}

fn floats3(b: &[u8], at: usize) -> Option<[f32; 3]> {
    Some([f32_at(b, at)?, f32_at(b, at + 4)?, f32_at(b, at + 8)?])
}

/// A half float (IEEE 754 binary16) as a float.
pub fn half(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let exponent = i32::from(bits >> 10 & 0x1f);
    let fraction = f32::from(bits & 0x3ff);
    match exponent {
        0 => sign * fraction * 2f32.powi(-24),
        31 => sign * f32::INFINITY,
        _ => sign * (1.0 + fraction / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// A groom found in an archive: where its image starts, its box and the
/// two words that class it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entry {
    /// Which archive (the caller's numbering).
    pub archive: u8,
    /// The item its image starts at.
    pub item: u32,
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// The words at +0xc8 and +0xcc of the root.
    pub family: u32,
    pub kind: u32,
    /// Coarser levels of detail found behind it (not read).
    pub coarser: u8,
    /// Bytes of its buffer: the denser grooms are the larger.
    pub bytes: u64,
}

/// The root of a groom, if `system` is one: its box and class words.
pub fn root(system: &[u8]) -> Option<([f32; 3], [f32; 3], u32, u32)> {
    if u32_at(system, 0x1c)? != ROOT_TYPE {
        return None;
    }
    let (low, high) = (floats3(system, 0x30)?, floats3(system, 0x40)?);
    let sane = low.iter().chain(&high).all(|v| v.is_finite() && v.abs() < 100.0) && (0..3).all(|a| low[a] <= high[a]);
    sane.then_some((low, high, u32_at(system, 0xc8)?, u32_at(system, 0xcc)?))
}

/// Every groom among an archive's images (`items`, `bytes` its file):
/// images of a small system page and one graphics page whose root has
/// the groom's type word. Only those system pages are unpacked.
pub fn catalogue(bytes: &[u8], items: &[Item], archive: u8) -> Vec<Entry> {
    let mut out = Vec::new();
    for at in 0..items.len() {
        let Some(range) = crate::image::group(items, at) else {
            continue;
        };
        if range.len() != 2 || items[at].unpacked > SMALL_PAGE {
            continue;
        }
        let Ok(Some(system)) = crate::image::load_system(bytes, items, at) else {
            continue;
        };
        if let Some((low, high, family, kind)) = root(&system) {
            out.push(Entry { archive, item: at as u32, low, high, family, kind, coarser: 0, bytes: items[at + 1].unpacked });
        }
    }
    finest(out)
}

/// A groom's levels of detail lie one after the other with one box, the
/// finest first: only the first of each such run is kept.
fn finest(found: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::with_capacity(found.len() / 3);
    for entry in found {
        let coarser = out.last().is_some_and(|last| last.archive == entry.archive && last.low == entry.low && last.high == entry.high && entry.item.saturating_sub(last.item) <= 8);
        if coarser {
            if let Some(last) = out.last_mut() {
                last.coarser += 1;
            }
            continue;
        }
        out.push(entry);
    }
    out
}

/// Whether a groom's box covers a scalp on a head whose bone stands at
/// height `head` (in the body's space, the face toward -y): its top 12
/// to 22 cm above the bone (the crown), centred left to right, as wide
/// as a head at least and no wider than shoulders, reaching from the
/// forehead to the back of the head, not far below the neck. A beard's,
/// brows' or a face's fine hair does not reach the back; a fringe or a
/// bun alone is narrower; body hair and animals' fur are wider or
/// longer.
pub fn fits_head(entry: &Entry, head: f32) -> bool {
    let top = entry.high[2] - head;
    let middle = (entry.low[0] + entry.high[0]) * 0.5;
    let width = entry.high[0] - entry.low[0];
    (0.12..0.22).contains(&top)
        && middle.abs() < 0.05
        && (0.12..0.5).contains(&width)
        && entry.low[1] < -0.06
        && entry.high[1] > 0.06
        && entry.low[2] > head - 0.45
}

/// A groom's guides and scalp, read from its image.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Groom {
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub points_per_guide: usize,
    /// The guides' points, guide by guide from the root: the place and
    /// the number that falls from root to tip (the width's profile).
    pub points: Vec<[f32; 4]>,
    /// The scalp's triangles, as guide numbers.
    pub triangles: Vec<[u32; 3]>,
    /// How densely strands grow about each guide (0-255).
    pub density: Vec<u8>,
}

/// The parts of a groom buffer's head this reader takes.
struct Head {
    attributes: usize,
    triangles: usize,
    points: usize,
    guides: usize,
    triangle_count: usize,
    points_per_guide: usize,
}

impl Head {
    fn read(buffer: &[u8]) -> Option<Head> {
        let offset = |at: usize| u32_at(buffer, at).map(|v| v as usize);
        let head = Head {
            attributes: offset(0x00)?,
            triangles: offset(0x40)?,
            points: offset(0x44)?,
            guides: usize::from(u16_at(buffer, 0x58)?),
            triangle_count: usize::from(u16_at(buffer, 0x5a)?),
            points_per_guide: usize::from(*buffer.get(0x5c)?),
        };
        let fits = |start: usize, len: usize| start.checked_add(len).is_some_and(|end| start >= 0x60 && end <= buffer.len());
        let sound = head.guides > 0
            && head.triangle_count > 0
            && (2..=64).contains(&head.points_per_guide)
            && fits(head.attributes, 4 * head.guides)
            && fits(head.triangles, 6 * head.triangle_count)
            && fits(head.points, 8 * head.guides * head.points_per_guide);
        sound.then_some(head)
    }
}

impl Groom {
    /// The groom of an image, if it is one whose buffer reads.
    pub fn read(image: &Image) -> Option<Groom> {
        let (low, high, _, _) = root(&image.system)?;
        let buffer = image.graphics.as_slice();
        let head = Head::read(buffer)?;
        let points = (0..head.guides * head.points_per_guide)
            .map(|k| {
                let at = head.points + 8 * k;
                std::array::from_fn(|c| u16_at(buffer, at + 2 * c).map_or(0.0, half))
            })
            .collect();
        let mut triangles = Vec::with_capacity(head.triangle_count);
        for t in 0..head.triangle_count {
            let corner = |c: usize| u16_at(buffer, head.triangles + 6 * t + 2 * c).map(u32::from);
            let tri = [corner(0)?, corner(1)?, corner(2)?];
            if tri.iter().any(|&g| g as usize >= head.guides) {
                return None;
            }
            triangles.push(tri);
        }
        let density = (0..head.guides).map(|g| buffer[head.attributes + 4 * g + 2]).collect();
        Some(Groom { low, high, points_per_guide: head.points_per_guide, points, triangles, density })
    }

    /// The points of guide `guide`, root first.
    pub fn guide(&self, guide: usize) -> &[[f32; 4]] {
        let n = self.points_per_guide;
        self.points.get(guide * n..guide * n + n).unwrap_or(&[])
    }
}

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

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn length(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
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
    /// How far a strand's tip strays from the blend of its guides, as a
    /// share of the strand's length.
    pub spread: f32,
}

impl Default for Growth {
    fn default() -> Growth {
        Growth { segments: 400_000, most: 60_000, width: 0.0012, spread: 0.06 }
    }
}

/// Strands grown on the groom's scalp, as the interpolation program
/// grows them: a root at a random place on a scalp triangle (more on a
/// larger triangle and where its guides grow densely), the strand the
/// blend of the triangle's three guides by the root's barycentric
/// weights, point by point. Each strand's tip strays a little sideways
/// (`spread`; the program's styling pass does more: clumps and curls).
/// Each strand: its points and its width profile (1 at the root).
pub fn strands(groom: &Groom, growth: &Growth) -> Vec<(Vec<[f32; 3]>, Vec<f32>)> {
    let n = groom.points_per_guide;
    let weight = |t: &[u32; 3]| {
        let at = |g: u32| {
            let p = groom.guide(g as usize).first().copied().unwrap_or_default();
            [p[0], p[1], p[2]]
        };
        let area = length(cross(sub(at(t[1]), at(t[0])), sub(at(t[2]), at(t[0])))) * 0.5;
        let density: f32 = t.iter().map(|&g| f32::from(groom.density.get(g as usize).copied().unwrap_or(0))).sum::<f32>() / (3.0 * 255.0);
        area * density.max(0.05)
    };
    let weights: Vec<f32> = groom.triangles.iter().map(weight).collect();
    let total: f32 = weights.iter().sum();
    let wanted = (growth.segments / n.saturating_sub(1).max(1)).min(growth.most);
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
            out.push(grow(groom, tri, seed, growth.spread));
        }
    }
    out
}

/// One strand from the guides of `tri`, its root placed by `seed`.
fn grow(groom: &Groom, tri: &[u32; 3], seed: u32, spread: f32) -> (Vec<[f32; 3]>, Vec<f32>) {
    // A uniform place on the triangle.
    let (r1, r2) = (unit_random(seed).sqrt(), unit_random(seed ^ 0x5555_5555));
    let blend = [1.0 - r1, r1 * (1.0 - r2), r1 * r2];
    let guides = tri.map(|g| groom.guide(g as usize));
    let n = groom.points_per_guide;
    let mut points: Vec<[f32; 3]> = Vec::with_capacity(n);
    let mut widths = Vec::with_capacity(n);
    for k in 0..n {
        let at = |c: usize| (0..3).map(|i| guides[i].get(k).map_or(0.0, |p| p[c]) * blend[i]).sum::<f32>();
        points.push([at(0), at(1), at(2)]);
        widths.push(at(3));
    }
    // The tip strays sideways, more towards the tip.
    let reach: f32 = points.windows(2).map(|w| length(sub(w[1], w[0]))).sum();
    let away = [unit_random(seed ^ 0x1234_5678) - 0.5, unit_random(seed ^ 0x0abc_def0) - 0.5, unit_random(seed ^ 0x7777_0000) - 0.5];
    for (k, p) in points.iter_mut().enumerate() {
        let share = k as f32 / (n - 1).max(1) as f32;
        for c in 0..3 {
            p[c] += away[c] * 2.0 * spread * reach * share * share;
        }
    }
    let root = widths.first().copied().unwrap_or(0.0).max(1e-6);
    (points, widths.iter().map(|w| (w / root).clamp(0.15, 1.0)).collect())
}

/// Strands as ribbons to draw: two points across each strand point, the
/// ribbon turned to face away from `middle` (the middle of the head;
/// the title turns its ribbons to the camera, a view this mesh has not),
/// `width` wide at the root and narrowing with the strand's profile.
/// Texture coordinates: u across, v from root (0) to tip (1), as the
/// hair shading takes them.
pub fn ribbons(strands: &[(Vec<[f32; 3]>, Vec<f32>)], middle: [f32; 3], width: f32) -> Mesh {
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
                out.points.push(std::array::from_fn(|c| points[k][c] + s * half_width * side[c]));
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
    use super::*;

    fn half_bits(v: f32) -> u16 {
        // Enough for the test's numbers: normal halves only.
        if v == 0.0 {
            return 0;
        }
        let sign = if v < 0.0 { 0x8000 } else { 0 };
        let a = v.abs();
        let exponent = a.log2().floor() as i32;
        let fraction = ((a / 2f32.powi(exponent) - 1.0) * 1024.0).round() as u16;
        sign | ((exponent + 15) as u16) << 10 | fraction
    }

    /// A made-up groom: four guides on a square scalp, two triangles,
    /// each guide hanging straight down `points` points.
    fn image(points: usize) -> Image {
        let mut system = vec![0u8; 0xe0];
        system[0x1c..0x20].copy_from_slice(&ROOT_TYPE.to_le_bytes());
        for (i, v) in [-0.1f32, -0.1, 0.5, 0.1, 0.1, 0.7].iter().enumerate() {
            let at = if i < 3 { 0x30 + 4 * i } else { 0x40 + 4 * (i - 3) };
            system[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        let guides = 4;
        let mut buffer = vec![0u8; 0x60];
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let attributes = buffer.len();
        put(&mut buffer, 0x00, attributes as u32);
        for _ in 0..guides {
            buffer.extend_from_slice(&[0, 0, 200, 255]);
        }
        let triangles = buffer.len();
        put(&mut buffer, 0x40, triangles as u32);
        for g in [0u16, 1, 2, 2, 1, 3] {
            buffer.extend_from_slice(&g.to_le_bytes());
        }
        buffer.resize(buffer.len().next_multiple_of(8), 0);
        let start = buffer.len();
        put(&mut buffer, 0x44, start as u32);
        let roots = [[-0.1f32, -0.1], [0.1, -0.1], [-0.1, 0.1], [0.1, 0.1]];
        for r in roots {
            for k in 0..points {
                let p = [r[0], r[1], 0.7 - 0.05 * k as f32, 0.01 * (points - k) as f32];
                for c in p {
                    buffer.extend_from_slice(&half_bits(c).to_le_bytes());
                }
            }
        }
        buffer[0x58..0x5a].copy_from_slice(&(guides as u16).to_le_bytes());
        buffer[0x5a..0x5c].copy_from_slice(&2u16.to_le_bytes());
        buffer[0x5c] = points as u8;
        Image { system, graphics: buffer }
    }

    #[test]
    fn halves_read() {
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0xc000), -2.0);
        assert_eq!(half(0x3800), 0.5);
        assert!((half(half_bits(0.123)) - 0.123).abs() < 1e-3);
    }

    #[test]
    fn a_groom_reads_its_guides_and_scalp() {
        let groom = Groom::read(&image(5)).unwrap();
        assert_eq!((groom.points_per_guide, groom.points.len(), groom.triangles.len()), (5, 20, 2));
        assert_eq!(groom.triangles[1], [2, 1, 3]);
        let tip = groom.guide(3)[4];
        assert!((tip[0] - 0.1).abs() < 1e-3 && (tip[2] - 0.5).abs() < 1e-3, "{tip:?}");
        assert_eq!(groom.density, vec![200; 4]);
        // Not a groom: another type word, or a triangle past the guides.
        let mut other = image(5);
        other.system[0x1c] ^= 1;
        assert_eq!(Groom::read(&other), None);
        let mut past = image(5);
        let at = u32_at(&past.graphics, 0x40).unwrap() as usize;
        past.graphics[at..at + 2].copy_from_slice(&9u16.to_le_bytes());
        assert_eq!(Groom::read(&past), None);
    }

    #[test]
    fn strands_blend_their_guides_and_become_ribbons() {
        let groom = Groom::read(&image(5)).unwrap();
        let growth = Growth { segments: 400, most: 1000, width: 0.002, spread: 0.0 };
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

    #[test]
    fn a_head_groom_is_told_by_its_box() {
        let entry = |low: [f32; 3], high: [f32; 3]| Entry { archive: 0, item: 0, low, high, family: 0, kind: 0, coarser: 0, bytes: 0 };
        // A scalp over a head bone at 0.555, a beard, a dog's fur.
        assert!(fits_head(&entry([-0.08, -0.1, 0.56], [0.08, 0.1, 0.71]), 0.555));
        assert!(!fits_head(&entry([-0.09, -0.16, 0.53], [0.09, -0.03, 0.68]), 0.649));
        assert!(!fits_head(&entry([-0.27, -0.35, -0.2], [0.27, 0.65, 0.29]), 0.555));
        // A face's fine hair: no reach to the back of the head.
        assert!(!fits_head(&entry([-0.08, -0.12, 0.6], [0.08, 0.0, 0.71]), 0.555));
        // Levels of detail of one groom: the finest kept.
        let a = Entry { item: 10, ..entry([0.0; 3], [1.0; 3]) };
        let kept = finest(vec![a, Entry { item: 12, ..a }, Entry { item: 14, ..a }, Entry { item: 16, ..entry([0.0; 3], [2.0; 3]) }]);
        assert_eq!(kept.iter().map(|e| (e.item, e.coarser)).collect::<Vec<_>>(), vec![(10, 2), (16, 0)]);
    }
}

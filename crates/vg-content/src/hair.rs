//! Hair cards made over a hair shell.
//!
//! The hair drawables of the plain payloads are placeholders of one
//! triangle; the title draws its hair from grooms of strands (its
//! `hair_resolve` programs) whose data is not among the plain payloads.
//! The only hair geometry there is the coarse shells of the distant
//! stand-ins (`slod_hair<style>_<body>_<NNN>`), a few dozen triangles
//! over the head. So hair is made here: strips (cards) rooted on the
//! shell, a few centimetres long, flowing down its surface and away from
//! the crown, each read across by its first texture coordinate and from
//! root (0) to tip (1) by its second; the window's program cuts strands
//! out of each card (`scene.wgsl`). Not the title's hair: a shape and a
//! surface that read as hair where a lump stood.

use crate::mesh::Mesh;

/// Segments along a card, and cards a square metre of shell.
const SEGMENTS: usize = 4;
const DENSITY: f32 = 16000.0;

/// A deterministic number in 0 to 1 from `n`.
fn random(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x >> 8) as f32 / (1 << 24) as f32
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add_scaled(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = dot(v, v).sqrt();
    if l < 1e-12 { [0.0, 0.0, 1.0] } else { v.map(|x| x / l) }
}

/// How long the cards of a style are, in metres: an afro's stand out
/// short, the rest flow over the shell's shape.
pub fn length_of(style: &str) -> f32 {
    match style {
        s if s.contains("afro") => 0.035,
        s if s.contains("straight") => 0.09,
        s if s.contains("bob") => 0.07,
        _ => 0.06,
    }
}

/// Cards over `shell` (its points and triangles; `head` the middle of
/// the head, to tell outward from inward), `length` metres long. Each
/// card takes the skin of the first corner of the triangle it grows
/// from.
pub fn cards(shell: &Mesh, head: [f32; 3], length: f32) -> Mesh {
    let mut out = Mesh::default();
    let skinned = shell.skin.len() == shell.points.len();
    let mut seed = 1u32;
    for t in &shell.triangles {
        let [a, b, c] = t.map(|i| shell.points.get(i as usize).copied().unwrap_or_default());
        let face = cross(sub(b, a), sub(c, a));
        let wanted = 0.5 * dot(face, face).sqrt() * DENSITY;
        let count = wanted.floor() as usize + usize::from(random(seed) < wanted.fract());
        let mut normal = unit(face);
        if dot(normal, sub(a, head)) < 0.0 {
            normal = normal.map(|x| -x);
        }
        let skin = skinned.then(|| shell.skin[t[0] as usize]);
        for _ in 0..count {
            seed = seed.wrapping_add(7);
            let (mut u, mut v) = (random(seed), random(seed ^ 0x55));
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            let root: [f32; 3] = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * u + (c[k] - a[k]) * v);
            let card = Card { root, normal, flow: flow(root, normal, head, seed), length, seed };
            push_card(&mut out, &card, skin);
        }
    }
    out
}

/// One card to make: where it is rooted, the shell's normal there, the
/// way it runs, the style's length, and its random seed.
struct Card {
    root: [f32; 3],
    normal: [f32; 3],
    flow: [f32; 3],
    length: f32,
    seed: u32,
}

/// The way a card rooted at `root` runs: down the surface and away from
/// the crown, a little at random.
fn flow(root: [f32; 3], n: [f32; 3], head: [f32; 3], seed: u32) -> [f32; 3] {
    let down = [0.0, 0.0, -1.0];
    let along_down = add_scaled(down, n, -dot(down, n));
    let out = sub(root, head);
    let level = [out[0], out[1], 0.0];
    let away = add_scaled(level, n, -dot(level, n));
    let jitter = [random(seed ^ 3) - 0.5, random(seed ^ 9) - 0.5, 0.0];
    unit(add_scaled(add_scaled(along_down, unit(away), 0.6), jitter, 0.25))
}

/// Adds `card` to `out`: a strip of [`SEGMENTS`] quads, narrowing to its
/// tip, lying close to the shell.
fn push_card(out: &mut Mesh, card: &Card, skin: Option<crate::mesh::Influences>) {
    let across = unit(cross(card.normal, card.flow));
    let reach = card.length * (0.6 + 0.8 * random(card.seed ^ 0x77));
    let width = 0.012 + 0.008 * random(card.seed ^ 0x99);
    let shift = random(card.seed ^ 0x33) * 16.0;
    let base = out.points.len() as u32;
    for k in 0..=SEGMENTS {
        let s = k as f32 / SEGMENTS as f32;
        // Rooted a little inside the shell.
        let centre = add_scaled(add_scaled(card.root, card.normal, -0.002 + 0.002 * s), card.flow, reach * s);
        let half = width * (1.0 - 0.5 * s) * 0.5;
        for side in [-1.0f32, 1.0] {
            out.points.push(add_scaled(centre, across, half * side));
            out.normals.push(card.normal);
            out.uvs.push([shift + (side + 1.0) * 0.5, s]);
            if let Some(skin) = skin {
                out.skin.push(skin);
            }
        }
        if k > 0 {
            let i = base + 2 * k as u32;
            out.triangles.push([i - 2, i - 1, i]);
            out.triangles.push([i, i - 1, i + 1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_grow_out_of_a_shell_and_down_it() {
        // A square of a tenth of a metre a side over a head at the origin.
        let mut shell = Mesh::plain(vec![[-0.05, -0.05, 0.1], [0.05, -0.05, 0.1], [-0.05, 0.05, 0.1], [0.05, 0.05, 0.1]], vec![[0, 1, 2], [2, 1, 3]]);
        shell.skin = vec![[1, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0]; 4];
        let hair = cards(&shell, [0.0, 0.0, 0.0], 0.05);
        let cards_made = hair.triangles.len() / (2 * SEGMENTS);
        // 0.01 m² at 16000 a square metre.
        assert!((150..=170).contains(&cards_made), "{cards_made}");
        assert_eq!(hair.points.len(), hair.uvs.len());
        assert_eq!(hair.skin.len(), hair.points.len());
        // Normals point away from the head; roots start at v = 0.
        assert!(hair.normals.iter().all(|n| n[2] > 0.99));
        assert_eq!(hair.uvs[0][1], 0.0);
        assert!(hair.triangles.iter().flatten().all(|&i| (i as usize) < hair.points.len()));
        assert!(length_of("afro") < length_of("straight"));
    }
}

//! The sun's shadow cascades: slices of what the camera sees, each
//! covered by a square seen from the sun, its middle moved by whole
//! texels so the shadows do not crawl as the eye moves.

use super::device::{CASCADES, SHADOW_SIZE};

/// What the cascades are fitted to: the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub eye: [f32; 3],
    /// Right, up and forward.
    pub axes: [[f32; 3]; 3],
    /// Tangent of half the vertical angle, and width over height.
    pub tan_half: f32,
    pub aspect: f32,
    pub near: f32,
    /// How far the first cascade reaches; each next one four times as far.
    pub first: f32,
    /// How far shadows are drawn at most.
    pub range: f32,
}

/// One cascade: the world to its clip space (rows first, depth reversed:
/// 1 toward the sun), the far end of its slice along the view, and its
/// half width in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cascade {
    pub matrix: [[f32; 4]; 4],
    pub far: f32,
    pub half: f32,
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = dot(v, v).sqrt().max(1e-20);
    v.map(|x| x / l)
}

/// The cascades for `view` with the sun toward `sun`.
pub fn cascades(view: &View, sun: [f32; 3]) -> Vec<Cascade> {
    let sun = unit(sun);
    let up_hint = if sun[2].abs() > 0.99 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let right = unit(cross(up_hint, sun));
    let up = cross(sun, right);
    let [_, _, forward] = view.axes;
    let mut out = Vec::new();
    let mut near = view.near;
    let mut far = view.first.min(view.range);
    for _ in 0..CASCADES {
        // The sphere about the slice from `near` to `far`.
        let reach = |d: f32| {
            let h = d * view.tan_half;
            (h * h * (1.0 + view.aspect * view.aspect)).sqrt()
        };
        let middle_d = (near + far) * 0.5;
        let radius = {
            let r_far = (((far - middle_d).powi(2)) + reach(far).powi(2)).sqrt();
            let r_near = (((middle_d - near).powi(2)) + reach(near).powi(2)).sqrt();
            r_far.max(r_near)
        };
        let centre: [f32; 3] = std::array::from_fn(|i| view.eye[i] + forward[i] * middle_d);
        // Moved by whole texels across the sun's view.
        let texel = 2.0 * radius / SHADOW_SIZE as f32;
        let snap = |v: f32| (v / texel).round() * texel;
        let (x, y, z) = (snap(dot(centre, right)), snap(dot(centre, up)), dot(centre, sun));
        // Casters up to a long way toward the sun count.
        let depth = radius + 400.0_f32.max(radius * 2.0);
        let s = 1.0 / radius;
        let d = 0.5 / depth;
        out.push(Cascade {
            matrix: [
                [right[0] * s, right[1] * s, right[2] * s, -x * s],
                [up[0] * s, up[1] * s, up[2] * s, -y * s],
                [sun[0] * d, sun[1] * d, sun[2] * d, 0.5 - z * d],
                [0.0, 0.0, 0.0, 1.0],
            ],
            far,
            half: radius,
        });
        if far >= view.range {
            break;
        }
        near = far;
        far = (far * 4.0).min(view.range);
    }
    out
}

/// Whether the sphere (`centre`, `radius`) reaches into `cascade`'s box.
pub fn reaches(cascade: &Cascade, centre: [f32; 3], radius: f32) -> bool {
    let m = &cascade.matrix;
    let p = |r: usize| m[r][0] * centre[0] + m[r][1] * centre[1] + m[r][2] * centre[2] + m[r][3];
    let scale_xy = (m[0][0] * m[0][0] + m[0][1] * m[0][1] + m[0][2] * m[0][2]).sqrt();
    let scale_z = (m[2][0] * m[2][0] + m[2][1] * m[2][1] + m[2][2] * m[2][2]).sqrt();
    let (rx, rz) = (radius * scale_xy, radius * scale_z);
    p(0).abs() <= 1.0 + rx && p(1).abs() <= 1.0 + rx && p(2) >= -rz && p(2) <= 1.0 + rz
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cascades_cover_what_the_camera_sees_and_grow() {
        let view = View {
            eye: [100.0, 50.0, 2.0],
            axes: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
            tan_half: 0.5,
            aspect: 1.5,
            near: 0.1,
            first: 10.0,
            range: 500.0,
        };
        let sun = [0.35, -0.45, 0.82];
        let all = cascades(&view, sun);
        assert_eq!(all.len(), 3);
        assert!(all[0].far < all[1].far && all[1].far < all[2].far && all[0].half < all[2].half);
        // A point in the middle of the first slice falls inside its box,
        // and its depth grows toward the sun.
        let at = [100.0, 55.0, 2.0];
        assert!(reaches(&all[0], at, 0.0));
        let z = |p: [f32; 3]| (0..3).map(|i| all[0].matrix[2][i] * p[i]).sum::<f32>() + all[0].matrix[2][3];
        assert!(z([100.0 + 3.5, 55.0 - 4.5, 2.0 + 8.2]) > z(at));
        assert!(!reaches(&all[0], [5000.0, 0.0, 0.0], 1.0));
        // A short range: one cascade.
        assert_eq!(cascades(&View { range: 5.0, ..view }, sun).len(), 1);
    }
}

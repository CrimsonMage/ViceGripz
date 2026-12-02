//! The world's lights as a view draws them at night: of the lights about
//! the region (`vg_content::lights`), those near the eye and in view,
//! the nearest first; each is drawn as a glow, the nearest few light the
//! surfaces too (`gpu/scene.wgsl`: `point_lights`, `vs_glow`).
//!
//! The maps give a light's colour and an intensity in units not known
//! (the middle light 45, one in ten 1,600 and more): the light at a
//! metre is taken as its colour times the intensity times [`STRENGTH`],
//! and its reach grows with the fourth root of the intensity, so a
//! street lamp lights the pavement under it and the tables at a café
//! light the faces at them, to the eye. A light effect's light gives its
//! own reach and an intensity of another scale (1 for most):
//! [`EFFECT_INTENSITY`] puts it on the distant lists' scale.

use vg_content::lights::Light;

/// Linear light at a metre per unit of intensity.
pub const STRENGTH: f32 = 0.02;
/// A light effect's intensity on the distant lists' scale (a guess to the
/// eye: an effect's 1 as a dim street lamp; 40 blew a lamp's pool white).
pub const EFFECT_INTENSITY: f32 = 12.0;
/// A spot whose direction lies within this of level is lit as a point:
/// the street lamps' spots point along their arms in the files' frame
/// (as read, their pools were cut in half), which is not understood yet.
const LEVEL_SPOT: f32 = 0.3;
/// Lights drawn at most, and those that light the surfaces.
pub const GLOWS: usize = 8192;
pub const LIT_BY: u32 = 64;
/// Lights farther than this from the eye are not drawn.
pub const FARTHEST: f32 = 2000.0;

fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// A light as the GPU takes it: place and reach, linear colour at a
/// metre, kind, a spot's direction and the cosine of its cone's half
/// angle (-1 all round).
pub fn gpu_light(light: &Light) -> [f32; 12] {
    let effect = light.reach > 0.0;
    let intensity = light.intensity.max(0.0) * if effect { EFFECT_INTENSITY } else { 1.0 };
    let reach = if effect { light.reach.clamp(1.0, 40.0) } else { (4.0 * intensity.powf(0.25)).clamp(3.0, 40.0) };
    let gain = intensity * STRENGTH;
    let [x, y, z] = light.position;
    let [dx, dy, dz] = light.direction;
    let cone = if dz.abs() < LEVEL_SPOT { -1.0 } else { light.cone };
    [x, y, z, reach, linear(light.colour[0]) * gain, linear(light.colour[1]) * gain, linear(light.colour[2]) * gain, f32::from(light.kind), dx, dy, dz, cone]
}

/// The lights to draw from `eye` at `hour`: those lit (an intensity above
/// 0, the hour among theirs) within [`FARTHEST`] and in front of the
/// view's planes, the nearest first, at most [`GLOWS`].
pub fn near(lights: &[Light], (eye, hour): ([f32; 3], u32), in_view: impl Fn([f32; 3]) -> bool) -> Vec<[f32; 12]> {
    let far2 = FARTHEST * FARTHEST;
    let mut chosen: Vec<(f32, &Light)> = lights
        .iter()
        .filter(|l| l.intensity > 0.0 && l.hours & (1 << (hour % 24)) != 0)
        .filter_map(|l| {
            let d: f32 = (0..3).map(|k| (l.position[k] - eye[k]).powi(2)).sum();
            (d < far2 && in_view(l.position)).then_some((d, l))
        })
        .collect();
    let keep = chosen.len().min(GLOWS);
    if keep < chosen.len() {
        chosen.select_nth_unstable_by(keep, |a, b| a.0.total_cmp(&b.0));
        chosen.truncate(keep);
    }
    chosen.sort_by(|a, b| a.0.total_cmp(&b.0));
    chosen.iter().map(|(_, l)| gpu_light(l)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(x: f32, intensity: f32) -> Light {
        Light::distant([x, 0.0, 0.0], [255, 255, 255], intensity, 1)
    }

    #[test]
    fn the_nearest_lit_lights_come_first() {
        let lights = [light(30.0, 10.0), light(5.0, 10.0), light(1.0, 0.0), light(3000.0, 10.0), light(10.0, 10.0)];
        let chosen = near(&lights, ([0.0; 3], 22), |_| true);
        let xs: Vec<f32> = chosen.iter().map(|l| l[0]).collect();
        assert_eq!(xs, vec![5.0, 10.0, 30.0]);
        assert!((chosen[0][4] - 10.0 * STRENGTH).abs() < 1e-6);
        assert!(chosen[0][3] >= 3.0);
    }
}

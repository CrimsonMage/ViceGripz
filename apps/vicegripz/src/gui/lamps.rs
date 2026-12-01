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
//! light the faces at them, to the eye.

use vg_content::lights::Light;

/// Linear light at a metre per unit of intensity.
pub const STRENGTH: f32 = 0.02;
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
/// metre, kind.
pub fn gpu_light(light: &Light) -> [f32; 8] {
    let reach = (4.0 * light.intensity.max(0.0).powf(0.25)).clamp(3.0, 40.0);
    let gain = light.intensity * STRENGTH;
    let [x, y, z] = light.position;
    [x, y, z, reach, linear(light.colour[0]) * gain, linear(light.colour[1]) * gain, linear(light.colour[2]) * gain, f32::from(light.kind)]
}

/// The lights to draw from `eye`: those lit (an intensity above 0)
/// within [`FARTHEST`] and in front of the view's planes, the nearest
/// first, at most [`GLOWS`].
pub fn near(lights: &[Light], eye: [f32; 3], in_view: impl Fn([f32; 3]) -> bool) -> Vec<[f32; 8]> {
    let far2 = FARTHEST * FARTHEST;
    let mut chosen: Vec<(f32, &Light)> = lights
        .iter()
        .filter(|l| l.intensity > 0.0)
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
        Light { position: [x, 0.0, 0.0], colour: [255, 255, 255], intensity, kind: 1 }
    }

    #[test]
    fn the_nearest_lit_lights_come_first() {
        let lights = [light(30.0, 10.0), light(5.0, 10.0), light(1.0, 0.0), light(3000.0, 10.0), light(10.0, 10.0)];
        let chosen = near(&lights, [0.0; 3], |_| true);
        let xs: Vec<f32> = chosen.iter().map(|l| l[0]).collect();
        assert_eq!(xs, vec![5.0, 10.0, 30.0]);
        assert!((chosen[0][4] - 10.0 * STRENGTH).abs() < 1e-6);
        assert!(chosen[0][3] >= 3.0);
    }
}

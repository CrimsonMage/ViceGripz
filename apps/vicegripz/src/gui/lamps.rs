//! The world's lights as a view draws them at night: of the lights about
//! the region (`vg_content::lights`), those near the eye and in view,
//! the nearest first. The nearest few light the surfaces
//! (`gpu/scene.wgsl`: `point_lights`); every one is drawn as the title
//! draws it (`vs_glow`): a distant list's light as a small point that
//! fades in with distance, a light effect with a corona as its corona.
//!
//! A light's intensity is taken as candela: the distant lists' middle
//! light 45 and one in ten 1,600 and more, the light effects' middle 30
//! and one in ten 400 (a street lamp's hundreds, a desk lamp's tens).
//! A light gives its own reach (a light effect's `falloff`, a distant
//! list's its LOD light's); a distant light without one reaches by the
//! fourth root of its intensity, so a street lamp lights the pavement
//! under it.

use vg_content::lights::Light;

/// A spot whose direction lies within this of level is lit as a point:
/// the street lamps' spots point along their arms in the files' frame
/// (as read, their pools were cut in half), which is not understood yet.
const LEVEL_SPOT: f32 = 0.3;
/// Lights drawn at most, and those that light the surfaces.
pub const GLOWS: usize = 65536;
pub const LIT_BY: u32 = 64;
/// Distant lists' lights farther than this from the eye are not drawn.
pub const FARTHEST: f32 = 4000.0;
/// Light effects with a corona farther than this are not drawn (the
/// title's car coronas end at 300 m, `car.coronas.CutoffEnd`).
const CORONA_RANGE: f32 = 300.0;
/// Light effects without one farther than this are not drawn: they only
/// light what is near them.
const EFFECT_RANGE: f32 = 150.0;
/// What `vs_glow` draws of a light (`PointLight.glow.w`): a distant
/// list's light as the title's distant point, by its category (0 to 2);
/// a light effect's corona, [`CORONA`] plus the corona's size; nothing.
const CORONA: f32 = 8.0;
const NO_GLOW: f32 = -1.0;

fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// How far a light reaches: a light effect's own falloff, a distant
/// list's by its intensity.
fn reach_of(light: &Light) -> f32 {
    if light.reach > 0.0 { light.reach.clamp(0.5, 40.0) } else { (4.0 * light.intensity.max(0.0).powf(0.25)).clamp(3.0, 40.0) }
}

/// What a light's glow is drawn with (`PointLight.glow`): a distant
/// list's colour as the title takes it (its bytes over 255, not decoded
/// from sRGB) times its intensity, and its category; a light effect's
/// corona colour times the corona's intensity, and its size; or nothing.
fn glow_of(light: &Light) -> [f32; 4] {
    if light.distant {
        let k = light.intensity.max(0.0) / 255.0;
        let [r, g, b] = light.colour.map(|c| f32::from(c) * k);
        return [r, g, b, f32::from(light.category)];
    }
    let [size, intensity] = light.corona;
    if size <= 0.0 || intensity <= 0.0 {
        return [0.0, 0.0, 0.0, NO_GLOW];
    }
    let [r, g, b] = light.colour.map(|c| linear(c) * intensity);
    [r, g, b, CORONA + size]
}

/// A light as the GPU takes it (`PointLight`): place and reach, linear
/// colour times candela, kind, a spot's direction and the cosine of its
/// cone's half angle (-1 all round), and its glow ([`glow_of`]).
pub fn gpu_light(light: &Light) -> [f32; 16] {
    let gain = light.intensity.max(0.0);
    let [x, y, z] = light.position;
    let [dx, dy, dz] = light.direction;
    let cone = if dz.abs() < LEVEL_SPOT { -1.0 } else { light.cone };
    let [cr, cg, cb] = light.colour.map(|c| linear(c) * gain);
    let [gr, gg, gb, glow] = glow_of(light);
    [x, y, z, reach_of(light), cr, cg, cb, f32::from(light.kind), dx, dy, dz, cone, gr, gg, gb, glow]
}

/// How far from the eye a light is drawn at most.
fn range_of(light: &Light) -> f32 {
    match (light.distant, light.corona[0] > 0.0 && light.corona[1] > 0.0) {
        (true, _) => FARTHEST,
        (false, true) => CORONA_RANGE,
        (false, false) => EFFECT_RANGE,
    }
}

/// The lights to draw from `eye` at `hour`: those lit (an intensity above
/// 0, the hour among theirs) within their range ([`range_of`]) and in
/// front of the view's planes, the nearest first, at most [`GLOWS`].
pub fn near(lights: &[Light], (eye, hour): ([f32; 3], u32), in_view: impl Fn([f32; 3]) -> bool) -> Vec<[f32; 16]> {
    let mut chosen: Vec<(f32, &Light)> = lights
        .iter()
        .filter(|l| l.intensity > 0.0 && l.hours & (1 << (hour % 24)) != 0)
        .filter_map(|l| {
            let d: f32 = (0..3).map(|k| (l.position[k] - eye[k]).powi(2)).sum();
            (d < range_of(l).powi(2) && in_view(l.position)).then_some((d, l))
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
        let lights = [light(30.0, 10.0), light(5.0, 10.0), light(1.0, 0.0), light(5000.0, 10.0), light(10.0, 10.0)];
        let chosen = near(&lights, ([0.0; 3], 22), |_| true);
        let xs: Vec<f32> = chosen.iter().map(|l| l[0]).collect();
        assert_eq!(xs, vec![5.0, 10.0, 30.0]);
        assert!((chosen[0][4] - 10.0).abs() < 1e-6);
        assert!(chosen[0][3] >= 3.0);
    }

    #[test]
    fn distant_lights_glow_as_points_and_effects_by_their_corona() {
        let distant = Light { category: 2, ..Light::distant([0.0; 3], [255, 51, 0], 100.0, 1) };
        let glow = gpu_light(&distant);
        assert!((glow[12] - 100.0).abs() < 1e-4 && (glow[13] - 20.0).abs() < 1e-4 && glow[15] == 2.0);
        let effect = Light { reach: 10.0, corona: [1.5, 20.0], distant: false, ..distant };
        let corona = gpu_light(&effect);
        assert!((corona[12] - 20.0).abs() < 1e-4 && corona[15] == CORONA + 1.5);
        let plain = Light { corona: [0.0, 1.0], ..effect };
        assert_eq!(gpu_light(&plain)[15], NO_GLOW);
        // An effect without a corona is not drawn as far as one with.
        let far = [Light { position: [200.0, 0.0, 0.0], ..plain }, Light { position: [200.0, 0.0, 0.0], ..effect }];
        assert_eq!(near(&far, ([0.0; 3], 22), |_| true).len(), 1);
    }
}

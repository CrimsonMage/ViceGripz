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
use vg_content::windows::Window;

/// A spot whose direction lies within this of level is lit as a point:
/// the street lamps' spots point along their arms in the files' frame
/// (as read, their pools were cut in half), which is not understood yet.
const LEVEL_SPOT: f32 = 0.3;
/// Lights drawn at most, and those that light hair (the first).
pub const GLOWS: usize = 131_072;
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
/// A view's mark on a distant list's light's category: it stands in for
/// a light effect drawn here (`world/lights.rs`), so it lights only what
/// is far (its glow's w is its category plus [`STOOD_IN_GLOW`]).
pub const STOOD_IN: u8 = 0x80;
const STOOD_IN_GLOW: f32 = 4.0;
/// `PointLight.glow.w` of a lit window (`vs_glow` draws its quad).
const WINDOW: f32 = 16.0;
/// Windows drawn at most, the nearest first, and how far.
pub const WINDOWS: usize = 32768;
const WINDOWS_FARTHEST: f32 = 2000.0;
/// The share of windows lit at night, and a near lit window's light
/// (cd/m², before the timecycle's `window_emissive_intensity_multiplier`
/// and the share by distance below): the title chooses both on the GPU
/// from a group's schedule not read (its seed is in the maps; its start,
/// spread, brightnesses and colours are not), so these are stand-ins.
const WINDOWS_LIT: f32 = 0.4;
const WINDOW_NITS: f32 = 2.0;
/// How the title draws a lit window by its distance (`visualsettings.dat`,
/// `windowemissives.*`): as an emissive quad in the frame's surfaces at
/// every distance (`deferredQuadScales` 1 throughout), plus an added glow
/// that fades in from nothing at 80 m to whole at 500 m
/// (`additiveQuadScales` at `additiveQuadDistances`) times
/// `additiveQuadIntensityMultiplier`. A far window is so six times as
/// bright as a near one ([`WINDOW_NITS`] near: 12 cd/m² far, which looked
/// right on the skyline; the near towers' windows at 12 read as white tiles).
const ADDITIVE_DISTANCES: [f32; 4] = [80.0, 100.0, 200.0, 500.0];
const ADDITIVE_SCALES: [f32; 4] = [0.0, 0.2, 0.5, 1.0];
const ADDITIVE_MULTIPLIER: f32 = 5.0;
/// Ours: a lit window's quad fades in from nothing at the first distance
/// to whole at the second (as `scene.wgsl`'s `LOD_LIGHTS`). The title's
/// quad carries a cell of its atlas of window looks (frames, blinds),
/// not read here; ours is one flat colour, which near painted over the
/// facade and its frames (a window drawn by its model's room lies under
/// it). Near, the buildings' own windows (`families/interior.wgsl`) show.
const WINDOW_NEAR_FADE: [f32; 2] = [100.0, 150.0];
/// The room a light stands in, as the GPU takes it (`PointLight.colour.w`
/// is its kind plus [`ROOM_STEP`] times this; `scene.wgsl`'s
/// `light_reaches`): outside, a room of the view's (its number from 1),
/// or a room the view has not numbered (it lights no room it knows).
pub const OUTSIDE: u16 = 0;
pub const UNNUMBERED: u16 = u16::MAX;
pub const ROOM_STEP: f32 = 8.0;
/// The colours of lit rooms: warm, neutral and cool white light.
const ROOM_COLOURS: [[f32; 3]; 3] = [[1.0, 0.72, 0.45], [1.0, 0.86, 0.7], [0.85, 0.92, 1.0]];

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
        let stood_in = if light.category & STOOD_IN != 0 { STOOD_IN_GLOW } else { 0.0 };
        return [r, g, b, f32::from((light.category & !STOOD_IN).min(2)) + stood_in];
    }
    let [size, intensity] = light.corona;
    if size <= 0.0 || intensity <= 0.0 {
        return [0.0, 0.0, 0.0, NO_GLOW];
    }
    let [r, g, b] = light.colour.map(|c| linear(c) * intensity);
    [r, g, b, CORONA + size]
}

/// A light as the GPU takes it (`PointLight`): place and reach, colour
/// (linear; a distant list's bytes over 255) times candela, kind and the room it stands in (`room`:
/// [`OUTSIDE`], a room's number, [`UNNUMBERED`]), a spot's direction and
/// the cosine of its cone's half angle (-1 all round), and its glow
/// ([`glow_of`]).
pub fn gpu_light(light: &Light, room: u16) -> [f32; 16] {
    let gain = light.intensity.max(0.0);
    let [x, y, z] = light.position;
    let [dx, dy, dz] = light.direction;
    let cone = if dz.abs() < LEVEL_SPOT { -1.0 } else { light.cone };
    // A distant list's light volume takes its bytes over 255 as they are
    // (the evaluator's feed 38), a light effect's colour is decoded.
    let [cr, cg, cb] = light.colour.map(|c| if light.distant { f32::from(c) / 255.0 } else { linear(c) } * gain);
    let [gr, gg, gb, glow] = glow_of(light);
    let kind_and_room = f32::from(light.kind.min(7)) + ROOM_STEP * f32::from(room);
    [x, y, z, reach_of(light), cr, cg, cb, kind_and_room, dx, dy, dz, cone, gr, gg, gb, glow]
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
/// front of the view's planes, at most [`GLOWS`], the brightest to the
/// eye first: by intensity over distance, as a distant light's point
/// is as bright as its intensity over its depth (`vs_glow`), so a far
/// faint light is left out before a near or a bright one. `room_of`
/// gives the room each stands in ([`gpu_light`]).
pub fn near(lights: &[Light], (eye, hour): ([f32; 3], u32), in_view: impl Fn([f32; 3]) -> bool, room_of: impl Fn(&Light) -> u16) -> Vec<[f32; 16]> {
    let mut chosen: Vec<(f32, &Light)> = lights
        .iter()
        .filter(|l| l.intensity > 0.0 && l.hours & (1 << (hour % 24)) != 0)
        .filter_map(|l| {
            let d2: f32 = (0..3).map(|k| (l.position[k] - eye[k]).powi(2)).sum();
            (d2 < range_of(l).powi(2) && in_view(l.position)).then(|| (-l.intensity / d2.sqrt().max(1.0), l))
        })
        .collect();
    let keep = chosen.len().min(GLOWS);
    if keep < chosen.len() {
        chosen.select_nth_unstable_by(keep, |a, b| a.0.total_cmp(&b.0));
        chosen.truncate(keep);
    }
    chosen.sort_by(|a, b| a.0.total_cmp(&b.0));
    chosen.iter().map(|(_, l)| gpu_light(l, room_of(l))).collect()
}

/// A number from 0 to 1 that stands still for the place `p` (a hash of
/// its centimetres).
fn hash01(p: [f32; 3], salt: u32) -> f32 {
    let mut h = salt.wrapping_mul(0x9e37_79b9);
    for v in p {
        h ^= ((v * 100.0).round() as i32 as u32).wrapping_mul(0x85eb_ca6b);
        h = h.rotate_left(13).wrapping_mul(0xc2b2_ae35);
    }
    h ^= h >> 16;
    (h & 0x00ff_ffff) as f32 / 16_777_216.0
}

/// How much of a lit window's quad is drawn at `distance` metres
/// ([`WINDOW_NEAR_FADE`]).
fn window_near_share(distance: f32) -> f32 {
    let [near, whole] = WINDOW_NEAR_FADE;
    let t = ((distance - near) / (whole - near)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The share of a window's light at `distance` metres: its quad's, and
/// the added glow's by the title's distances ([`ADDITIVE_SCALES`]).
fn window_distance_scale(distance: f32) -> f32 {
    let at = ADDITIVE_DISTANCES.iter().position(|&d| distance < d).unwrap_or(ADDITIVE_DISTANCES.len());
    let additive = match at {
        0 => ADDITIVE_SCALES[0],
        n if n == ADDITIVE_DISTANCES.len() => ADDITIVE_SCALES[n - 1],
        n => {
            let t = (distance - ADDITIVE_DISTANCES[n - 1]) / (ADDITIVE_DISTANCES[n] - ADDITIVE_DISTANCES[n - 1]);
            ADDITIVE_SCALES[n - 1] + (ADDITIVE_SCALES[n] - ADDITIVE_SCALES[n - 1]) * t
        }
    };
    1.0 + additive * ADDITIVE_MULTIPLIER
}

/// A window as the GPU takes it (`PointLight`): its middle (no reach),
/// the half of its width and of its height as vectors, and its light
/// (`brightness` times its share at its distance); `None` if it is not
/// lit (the stand-in's share).
fn window_light(window: &Window, brightness: f32) -> Option<[f32; 16]> {
    if hash01(window.middle, 1) >= WINDOWS_LIT {
        return None;
    }
    let colour = ROOM_COLOURS[(hash01(window.middle, 2) * ROOM_COLOURS.len() as f32) as usize % ROOM_COLOURS.len()];
    let nits = WINDOW_NITS * brightness * (0.4 + 1.2 * hash01(window.middle, 3));
    let [x, y, z] = window.middle;
    let [ax, ay, az] = window.across;
    let [ux, uy, uz] = window.up;
    Some([x, y, z, 0.0, ax, ay, az, 0.0, ux, uy, uz, 0.0, colour[0] * nits, colour[1] * nits, colour[2] * nits, WINDOW])
}

/// The lit windows to draw from `eye`, their light times `brightness`
/// (the timecycle's): those within [`WINDOWS_FARTHEST`] in front of the
/// view's planes, the nearest first, at most [`WINDOWS`].
pub fn windows_near(windows: &[Window], (eye, brightness): ([f32; 3], f32), in_view: impl Fn([f32; 3]) -> bool) -> Vec<[f32; 16]> {
    let far2 = WINDOWS_FARTHEST * WINDOWS_FARTHEST;
    let mut chosen: Vec<(f32, [f32; 16])> = windows
        .iter()
        .filter_map(|w| {
            let d: f32 = (0..3).map(|k| (w.middle[k] - eye[k]).powi(2)).sum();
            let share = window_near_share(d.sqrt());
            if d >= far2 || share <= 0.0 || !in_view(w.middle) {
                return None;
            }
            window_light(w, brightness * share * window_distance_scale(d.sqrt())).map(|l| (d, l))
        })
        .collect();
    let keep = chosen.len().min(WINDOWS);
    if keep < chosen.len() {
        chosen.select_nth_unstable_by(keep, |a, b| a.0.total_cmp(&b.0));
        chosen.truncate(keep);
    }
    chosen.into_iter().map(|(_, l)| l).collect()
}

/// The lights a view chose for the last frame and what they were chosen
/// for: a view that does not move takes them again instead of going
/// through its hundreds of thousands of lights each frame.
#[derive(Default)]
pub struct Chosen {
    key: Option<Vec<i64>>,
    lights: std::sync::Arc<Vec<[f32; 16]>>,
}

impl Chosen {
    /// The lights chosen for `key` (what they depend on, in whole
    /// steps), choosing them with `choose` when it is not the last one.
    pub fn for_key(&mut self, key: Vec<i64>, choose: impl FnOnce() -> Vec<[f32; 16]>) -> std::sync::Arc<Vec<[f32; 16]>> {
        if self.key.as_ref() != Some(&key) {
            self.lights = std::sync::Arc::new(choose());
            self.key = Some(key);
        }
        std::sync::Arc::clone(&self.lights)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(x: f32, intensity: f32) -> Light {
        Light::distant([x, 0.0, 0.0], [255, 255, 255], intensity, 1)
    }

    #[test]
    fn the_brightest_lit_lights_come_first() {
        let lights = [light(30.0, 10.0), light(5.0, 10.0), light(1.0, 0.0), light(5000.0, 10.0), light(10.0, 10.0)];
        let chosen = near(&lights, ([0.0; 3], 22), |_| true, |_| OUTSIDE);
        let xs: Vec<f32> = chosen.iter().map(|l| l[0]).collect();
        assert_eq!(xs, vec![5.0, 10.0, 30.0]);
        // A bright light far off before a faint one near.
        let lights = [light(10.0, 1.0), light(100.0, 100.0)];
        assert_eq!(near(&lights, ([0.0; 3], 22), |_| true, |_| OUTSIDE)[0][0], 100.0);
        assert!((chosen[0][4] - 10.0).abs() < 1e-6);
        assert!(chosen[0][3] >= 3.0);
    }

    #[test]
    fn distant_lights_glow_as_points_and_effects_by_their_corona() {
        let distant = Light { category: 2, ..Light::distant([0.0; 3], [255, 51, 0], 100.0, 1) };
        let glow = gpu_light(&distant, OUTSIDE);
        assert!((glow[12] - 100.0).abs() < 1e-4 && (glow[13] - 20.0).abs() < 1e-4 && glow[15] == 2.0);
        let effect = Light { reach: 10.0, corona: [1.5, 20.0], distant: false, ..distant };
        let corona = gpu_light(&effect, OUTSIDE);
        assert!((corona[12] - 20.0).abs() < 1e-4 && corona[15] == CORONA + 1.5);
        let stood_in = Light { category: 1 | STOOD_IN, ..distant };
        assert_eq!(gpu_light(&stood_in, OUTSIDE)[15], 1.0 + STOOD_IN_GLOW);
        let plain = Light { corona: [0.0, 1.0], ..effect };
        assert_eq!(gpu_light(&plain, OUTSIDE)[15], NO_GLOW);
        // Its kind and its room share a float.
        assert_eq!(gpu_light(&plain, 3)[7], 1.0 + 3.0 * ROOM_STEP);
        assert_eq!(gpu_light(&plain, UNNUMBERED)[7], 1.0 + 65535.0 * ROOM_STEP);
        // An effect without a corona is not drawn as far as one with.
        let far = [Light { position: [200.0, 0.0, 0.0], ..plain }, Light { position: [200.0, 0.0, 0.0], ..effect }];
        assert_eq!(near(&far, ([0.0; 3], 22), |_| true, |_| OUTSIDE).len(), 1);
    }

    #[test]
    fn a_near_window_leaves_its_building_its_own_windows() {
        assert_eq!(window_near_share(50.0), 0.0);
        assert!((window_near_share(125.0) - 0.5).abs() < 1e-5);
        assert_eq!(window_near_share(400.0), 1.0);
    }

    #[test]
    fn a_far_window_glows_six_times_as_bright_as_a_near_one() {
        assert_eq!(window_distance_scale(10.0), 1.0);
        assert_eq!(window_distance_scale(80.0), 1.0);
        assert!((window_distance_scale(150.0) - (1.0 + 0.35 * ADDITIVE_MULTIPLIER)).abs() < 1e-5);
        assert_eq!(window_distance_scale(500.0), 6.0);
        assert_eq!(window_distance_scale(2000.0), 6.0);
    }

    #[test]
    fn a_share_of_the_windows_is_lit_each_always_the_same() {
        let windows: Vec<Window> = (0..1000).map(|i| Window { middle: [200.0 + i as f32 * 1.5, 0.0, 10.0], across: [0.7, 0.0, 0.0], up: [0.0, 0.0, 0.6], group: 0, look: 0 }).collect();
        let lit = windows_near(&windows, ([0.0; 3], 1.0), |_| true);
        let share = lit.len() as f32 / 1000.0;
        assert!((share - WINDOWS_LIT).abs() < 0.08, "{share}");
        assert_eq!(lit, windows_near(&windows, ([0.0; 3], 1.0), |_| true));
        assert!(lit.iter().all(|l| l[3] == 0.0 && l[15] == WINDOW && l[12] > 0.0));
    }
}

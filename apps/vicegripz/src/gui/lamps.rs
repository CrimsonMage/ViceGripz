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

/// A spot whose direction lies within this of level is lit as a point
/// when it has no LOD twin to take its way from (`world/lights.rs`:
/// `lend_shape`): the street lamps' light effects point along their arms
/// in the files' frame (as read, their pools were cut in half), their
/// twins straight down.
const LEVEL_SPOT: f32 = 0.3;
/// Floats of a light as the GPU takes it (`PointLight` of the shader:
/// six vectors of four).
pub const LIGHT_FLOATS: usize = 24;
pub type GpuLight = [f32; LIGHT_FLOATS];
/// A spot without an inner cone is softened over this share of the way
/// from its outer cone's cosine to 1 (the title's light records always
/// give one: `cone_scale`).
const SOFT_EDGE: f32 = 0.2;
/// Lights drawn at most, and those that light hair (the first).
pub const GLOWS: usize = 131_072;
pub const LIT_BY: u32 = 64;
/// Distant lists' lights farther than this from the eye are not drawn,
/// by category (small, medium, large): the title's
/// `lodlight.distant.<category>.range` (`visualsettings.dat`; the
/// evaluator measured its sprites out to 3,098, 6,510 and 9,953 m).
pub const FARTHEST: [f32; 3] = [3000.0, 6500.0, 10000.0];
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
/// `PointLight.glow.w` of a window: drawn by the windows' pass
/// (`gpu/windows.rs`), not by `vs_glow`. The windows come last in a
/// frame's lights.
pub const WINDOW: f32 = 16.0;
/// Windows handed to the GPU at most, the nearest first, and how far;
/// and how far an unlit one is handed: its box darkens an interior
/// window's room, and the interiors' programs are on the finest models
/// alone, drawn near (a coarser model's facade takes only the lit
/// windows' glow).
pub const WINDOWS: usize = 65536;
const WINDOWS_FARTHEST: f32 = 2000.0;
const UNLIT_FARTHEST: f32 = 400.0;
/// Stand-ins for the title's light record of a window's group (its two
/// states' colours and brightnesses and the hour it turns on, chosen on
/// the GPU from the group's seed: not in the maps nor in
/// `visualsettings.dat`): the share of windows lit at night, and a lit
/// window's colour as the title's programs take it (a byte over 255 per
/// channel, at most 1), before the timecycle's
/// `window_emissive_intensity_multiplier`. The windows' pass multiplies
/// it by 50 on a room's light and by 250 for a far window's glow
/// (`windows.wgsl`); this much makes the far glow some 12 cd/m², which
/// looked right on the skyline. An unlit window is handed too, black:
/// the title's box of an unlit window darkens its room.
const WINDOWS_LIT: f32 = 0.4;
const WINDOW_LIGHT: f32 = 0.05;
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
/// the cosine of its cone's half angle (-1 all round), its glow
/// ([`glow_of`]), its clip plane (the title's record form, all zero
/// none), and the cone's scale ([`cone_scale`]).
pub fn gpu_light(light: &Light, room: u16) -> GpuLight {
    let gain = light.intensity.max(0.0);
    let [x, y, z] = light.position;
    let [dx, dy, dz] = light.direction;
    let level = dz.abs() < LEVEL_SPOT;
    let cone = if level { -1.0 } else { light.cone };
    // A distant list's light volume takes its bytes over 255 as they are
    // (the evaluator's feed 38), a light effect's colour is decoded.
    let [cr, cg, cb] = light.colour.map(|c| if light.distant { f32::from(c) / 255.0 } else { linear(c) } * gain);
    let [gr, gg, gb, glow] = glow_of(light);
    let kind_and_room = f32::from(light.kind.min(7)) + ROOM_STEP * f32::from(room);
    let [px, py, pz, pw] = light.plane;
    #[rustfmt::skip]
    let out = [
        x, y, z, reach_of(light), cr, cg, cb, kind_and_room, dx, dy, dz, cone, gr, gg, gb, glow,
        px, py, pz, pw, cone_scale(cone, light.inner), 0.0, 0.0, 0.0,
    ];
    out
}

/// The title's cone scale: 1 / (cos inner - cos outer), by which the
/// cosine to the light's way beyond the outer cone's is multiplied
/// (`scene.wgsl`: `light_shape`); without an inner cone the outer's
/// edge softened over [`SOFT_EDGE`] of the way to 1; 0 all round.
fn cone_scale(cone: f32, inner: f32) -> f32 {
    if cone <= -0.99 {
        return 0.0;
    }
    let inner = if inner > cone { inner } else { cone + SOFT_EDGE * (1.0 - cone) };
    1.0 / (inner - cone).max(1e-4)
}

/// How far from the eye a light is drawn at most.
fn range_of(light: &Light) -> f32 {
    match (light.distant, light.corona[0] > 0.0 && light.corona[1] > 0.0) {
        (true, _) => FARTHEST[usize::from((light.category & !STOOD_IN).min(2))],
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
pub fn near(lights: &[Light], (eye, hour): ([f32; 3], u32), in_view: impl Fn([f32; 3]) -> bool, room_of: impl Fn(&Light) -> u16) -> Vec<GpuLight> {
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

/// Whether the stand-in lights `window` (a share of them, by a hash of
/// its place).
fn is_lit(window: &Window) -> bool {
    hash01(window.corner, 1) < WINDOWS_LIT
}

/// A window as the GPU takes it (`PointLight`; `windows.wgsl`'s
/// `WindowRecord`): its corner (no reach), its width and its height as
/// vectors, and its light's colour (`brightness` times the stand-in's,
/// black where it is not lit).
fn window_light(window: &Window, brightness: f32) -> GpuLight {
    let lit = is_lit(window);
    let colour = ROOM_COLOURS[(hash01(window.corner, 2) * ROOM_COLOURS.len() as f32) as usize % ROOM_COLOURS.len()];
    let light = if lit { WINDOW_LIGHT * brightness * (0.4 + 1.2 * hash01(window.corner, 3)) } else { 0.0 };
    let [r, g, b] = colour.map(|c| (c * light).clamp(0.0, 1.0));
    let [x, y, z] = window.corner;
    let [ax, ay, az] = window.across;
    let [ux, uy, uz] = window.up;
    let mut out = [0.0; LIGHT_FLOATS];
    out[..16].copy_from_slice(&[x, y, z, 0.0, ax, ay, az, 0.0, ux, uy, uz, 0.0, r, g, b, WINDOW]);
    out
}

/// The windows to draw from `eye`, their light times `brightness` (the
/// timecycle's): those whose middle is within [`WINDOWS_FARTHEST`] in
/// front of the view's planes (an unlit one within [`UNLIT_FARTHEST`]),
/// the nearest first, at most [`WINDOWS`].
pub fn windows_near(windows: &[Window], (eye, brightness): ([f32; 3], f32), in_view: impl Fn([f32; 3]) -> bool) -> Vec<GpuLight> {
    let far2 = WINDOWS_FARTHEST * WINDOWS_FARTHEST;
    let unlit2 = UNLIT_FARTHEST * UNLIT_FARTHEST;
    let mut chosen: Vec<(f32, &Window)> = windows
        .iter()
        .filter_map(|w| {
            let middle = w.middle();
            let d: f32 = (0..3).map(|k| (middle[k] - eye[k]).powi(2)).sum();
            let reach = if is_lit(w) { far2 } else { unlit2 };
            (d < reach && in_view(middle)).then_some((d, w))
        })
        .collect();
    let keep = chosen.len().min(WINDOWS);
    if keep < chosen.len() {
        chosen.select_nth_unstable_by(keep, |a, b| a.0.total_cmp(&b.0));
        chosen.truncate(keep);
    }
    chosen.into_iter().map(|(_, w)| window_light(w, brightness)).collect()
}

/// The lights a view chose for the last frame and what they were chosen
/// for: a view that does not move takes them again instead of going
/// through its hundreds of thousands of lights each frame.
#[derive(Default)]
pub struct Chosen {
    key: Option<Vec<i64>>,
    lights: std::sync::Arc<Vec<GpuLight>>,
}

impl Chosen {
    /// The lights chosen for `key` (what they depend on, in whole
    /// steps), choosing them with `choose` when it is not the last one.
    pub fn for_key(&mut self, key: Vec<i64>, choose: impl FnOnce() -> Vec<GpuLight>) -> std::sync::Arc<Vec<GpuLight>> {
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
    fn a_distant_light_is_drawn_to_its_categorys_range() {
        let at = |x: f32, category: u8| Light { category, ..light(x, 10.0) };
        let lights = [at(5000.0, 0), at(5000.0, 1), at(9000.0, 1), at(9000.0, 2), at(11000.0, 2)];
        let chosen = near(&lights, ([0.0; 3], 22), |_| true, |_| OUTSIDE);
        let xs: Vec<f32> = chosen.iter().map(|l| l[0]).collect();
        assert_eq!(xs, vec![5000.0, 9000.0]);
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
    fn a_share_of_the_windows_is_lit_each_always_the_same() {
        let windows: Vec<Window> = (0..1000).map(|i| Window { corner: [200.0 + i as f32 * 0.15, 0.0, 10.0], across: [0.7, 0.0, 0.0], up: [0.0, 0.0, 0.6], group: 0, look: 0 }).collect();
        let all = windows_near(&windows, ([0.0; 3], 1.0), |_| true);
        assert_eq!(all.len(), 1000);
        let share = all.iter().filter(|l| l[12] > 0.0).count() as f32 / 1000.0;
        assert!((share - WINDOWS_LIT).abs() < 0.08, "{share}");
        assert_eq!(all, windows_near(&windows, ([0.0; 3], 1.0), |_| true));
        assert!(all.iter().all(|l| l[3] == 0.0 && l[15] == WINDOW && l[12] <= 1.0));
        // Its corner and edges as they are, the nearest first.
        assert_eq!((all[0][0], all[0][4], all[0][10]), (200.0, 0.7, 0.6));
    }

    #[test]
    fn far_off_only_the_lit_windows_are_handed() {
        let windows: Vec<Window> = (0..1000).map(|i| Window { corner: [1000.0 + i as f32 * 0.15, 0.0, 10.0], across: [0.7, 0.0, 0.0], up: [0.0, 0.0, 0.6], group: 0, look: 0 }).collect();
        let far = windows_near(&windows, ([0.0; 3], 1.0), |_| true);
        assert!(!far.is_empty() && far.iter().all(|l| l[12] > 0.0));
    }

    #[test]
    fn windows_are_chosen_by_their_middle_within_reach() {
        let at = |x: f32, z: f32| Window { corner: [x, 0.0, z], across: [4.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], group: 0, look: 0 };
        // Two lit ones (an unlit one is handed only near); a few
        // centimetres up or down leave their distances as they are.
        let z = (0..100).map(|k| k as f32 * 0.01).find(|&z| is_lit(&at(2001.0, z)) && is_lit(&at(2003.0, z))).unwrap();
        // The first's middle is 2 m back from its corner, within 2 km.
        let chosen = windows_near(&[at(2001.0, z), at(2003.0, z)], ([0.0; 3], 1.0), |_| true);
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0][0], 2001.0);
    }

    #[test]
    fn a_spot_takes_its_plane_and_the_titles_cone_scale() {
        let spot = Light { kind: 2, direction: [0.0, 0.0, -1.0], cone: 0.5, inner: 0.9, plane: [0.0, 0.0, 0.2, 1.04], ..Light::distant([0.0; 3], [255; 3], 100.0, 2) };
        let g = gpu_light(&spot, OUTSIDE);
        assert_eq!(&g[16..20], &[0.0, 0.0, 0.2, 1.04]);
        assert!((g[20] - 2.5).abs() < 1e-4);
        // No inner cone: the outer's edge softened over a fifth of the way.
        assert!((gpu_light(&Light { inner: -1.0, ..spot }, OUTSIDE)[20] - 10.0).abs() < 1e-3);
        // All round: no scale; a level spot (no twin gave it a way) too.
        assert_eq!(gpu_light(&Light { cone: -1.0, ..spot }, OUTSIDE)[20], 0.0);
        assert_eq!(gpu_light(&Light { direction: [1.0, 0.0, 0.0], ..spot }, OUTSIDE)[11], -1.0);
    }
}

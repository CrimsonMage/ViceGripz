//! A frame's atmosphere as numbers: the timecycle's conditions
//! (`vg_content::timecycle::Conditions`), the camera and the shadow
//! cascades packed into the uniforms every atmosphere program shares
//! (`Air` of `air.wgsl`), and the direct light the surfaces are lit by.

use vg_content::timecycle::Conditions;

use super::shadow::Cascade;
use crate::ocean::SEA_FLOATS;
use crate::wind_table::{WIND_FLOATS, WindTable};

/// Bytes of the shared uniforms (`Air`): 17 vectors, 2 matrices, 2
/// vectors, 3 matrices, 7 vectors, the exposure curve's 4 vectors, the
/// sky composite's 11, the metering's, the local exposure's and the
/// exposure curves' 8, then the wind table's block and the sea's
/// (`wind.wgsl`).
pub const AIR_BYTES: u64 = (SKY_LOOK_AT + SKY_LOOK_FLOATS + METERING_FLOATS + WIND_FLOATS + SEA_FLOATS) as u64 * 4;
/// Where the sky composite's vectors start among the floats, and their
/// floats; the metering's after them.
const SKY_LOOK_AT: usize = (17 * 16 + 2 * 64 + 2 * 16 + 3 * 64 + 7 * 16 + 4 * 16) / 4;
const SKY_LOOK_FLOATS: usize = 11 * 4;
const METERING_FLOATS: usize = 8 * 4;
/// The sun's and the moon's angular radii (radians) at a timecycle disc
/// size of 1. The title draws them as fans 375 m and 500 m in radius at
/// 20 km (read in its programs: 1.074 and 1.432 degrees, about four
/// times the real sun); the cycles' default size is 2, taken as what
/// gave those (that the size scales the fans is not traced).
const SUN_RADIUS: f32 = 0.018_748 / 2.0;
const MOON_RADIUS: f32 = 0.024_995 / 2.0;
/// How much the sun's disc darkens toward its limb (the title's sun
/// program's own constant: limb = 1 - 0.8 (1 - mu)).
const SUN_LIMB_DARKENING: f32 = 0.8;

/// The exposure's scale before the tone curve. With the compensation
/// (`exposure.wgsl`) a sunlit scene's mean comes to the curve at about
/// 0.6, which the timecycle's Hable curve puts at a middle grey (the
/// title's own curve, a table made from these parameters, is not read).
pub const TONEMAP_BIAS: f32 = 0.7;
/// How far the sky stands for the fog (metres).
pub const SKY_DISTANCE: f32 = 20_000.0;
/// How far the fog's light is followed through the shadows (metres).
pub const SHAFTS: f32 = 400.0;
/// The timecycle's fill light in the fog per unit (cd/m²): its colours
/// (a deep blue of 0.19 at night) are taken as hundredths.
const FILL_SCALE: f32 = 0.01;

/// The light the surfaces are lit by directly: its direction (toward
/// it), its illuminance at the eye by colour (lux), and whether it is the
/// moon's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Direct {
    pub toward: [f32; 3],
    pub light: [f32; 3],
    pub moon: bool,
}

/// The direct light of `conditions` at `height` metres: the sun while
/// it is not below the horizon, else the moon, through the air and
/// tinted as the timecycle says.
pub fn direct(conditions: &Conditions, height: f32) -> Direct {
    let moon = conditions.sun[2] < -0.02;
    let (toward, above) = if moon { (conditions.moon, conditions.moon_light) } else { (conditions.sun, conditions.sun_light) };
    let through = conditions.atmosphere.transmittance(height.max(0.0) * 0.001, toward[2]);
    let light = std::array::from_fn(|i| above[i] * through[i] * conditions.direct_tint[i]);
    Direct { toward, light, moon }
}

/// What the camera and the frame give the atmosphere.
pub struct View<'a> {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    /// Reversed clip space to the world and back, columns first.
    pub unclip: &'a [f32; 16],
    pub clip: &'a [f32; 16],
    pub size: [u32; 2],
    pub cascades: &'a [Cascade],
    pub number: u32,
    /// The sea's height, where the sea is drawn, and whether the water
    /// quads are drawn in place of the flat sea.
    pub sea: Option<f32>,
    pub quads: bool,
    /// The frame's wind table (its clock moves the water's waves; 0 while
    /// the wind is off) and the sea's block (`ocean::sea_floats`).
    pub wind: (&'a WindTable, &'a [f32; SEA_FLOATS]),
}

/// A matrix given rows first as floats columns first.
fn columns(m: &[[f32; 4]; 4]) -> impl Iterator<Item = f32> + '_ {
    (0..4).flat_map(move |c| (0..4).map(move |r| m[r][c]))
}

fn push(out: &mut Vec<f32>, rgb: [f32; 3], w: f32) {
    out.extend([rgb[0], rgb[1], rgb[2], w]);
}

/// The atmosphere's coefficients (`planet` to `ozone_layers` of `Air`).
fn air_coefficients(out: &mut Vec<f32>, c: &Conditions, eye_height: f32) {
    let a = &c.atmosphere;
    out.extend([a.planet_radius, a.planet_radius + a.thickness, eye_height.max(0.0) * 0.001, a.multiscattering]);
    push(out, a.rayleigh, a.rayleigh_height);
    push(out, a.mie_scattering, a.mie_height);
    push(out, a.mie_absorption, a.mie_g);
    push(out, a.ozone, a.ozone_width);
    out.extend([a.ozone_low.0, a.ozone_low.1, a.ozone_high.0, a.ozone_high.1]);
}

/// The lights, the fog and the ambient (`sun` to `ambient` of `Air`).
fn air_lights(out: &mut Vec<f32>, c: &Conditions, direct: &Direct, (sea, quads, seconds): (Option<f32>, bool, f32)) {
    push(out, c.sun, 0.0);
    push(out, c.sun_light, c.atmosphere.sky_intensity);
    push(out, c.moon, c.atmosphere.aerial_intensity);
    push(out, c.moon_light, 0.0);
    let f = &c.fog;
    out.extend([f.density, f.height, f.falloff, f.anisotropy]);
    out.extend([f.density2, f.height2, f.falloff2, f.scattering]);
    push(out, f.direct, sea.filter(|_| !quads).unwrap_or(-1e9));
    push(out, f.fill.map(|v| v * FILL_SCALE), SKY_DISTANCE);
    push(out, c.direct_tint, f32::from(u8::from(direct.moon)));
    push(out, c.sky_light, c.bounce);
    out.extend([sea.unwrap_or(-1e9), f32::from(u8::from(quads)), seconds, 0.0]);
}

/// The exposure and the tone curve (`exposure` to `tonemap_more`).
fn air_grading(out: &mut Vec<f32>, c: &Conditions) {
    let e = &c.exposure;
    out.extend([e.key, e.low_share, e.high_share, e.ev_min]);
    out.extend([e.ev_max, e.input.0, e.input.1, e.compensation.0]);
    out.extend([e.compensation.1, e.power, e.shift, e.adaptation]);
    let t = &c.tonemap;
    out.extend([t.a, t.b, t.c, t.d]);
    out.extend([t.e, t.f, t.w, TONEMAP_BIAS]);
    // A modifier's compensation curve: its seven points two to a vector,
    // the last vector's z 1 when there is one.
    let points = e.curve.unwrap_or([[0.0; 2]; 7]);
    out.extend(points.iter().flatten());
    out.extend([f32::from(u8::from(e.curve.is_some())), 0.0]);
}

/// The shift along the multiple-scattering table of the title's second
/// sample: the sun taken `angle` degrees lower (the timecycle's offset is
/// negative: higher) than it stands, in the table's across coordinate
/// (half the sine of the sun's height). The title turns the angle into
/// this shift in its own code; this way of doing it is a stand-in.
fn multiscattering_shift(sun_height: f32, angle: f32) -> f32 {
    let elevation = sun_height.clamp(-1.0, 1.0).asin();
    let shifted = (elevation - angle.to_radians()).clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
    0.5 * (shifted.sin() - sun_height)
}

/// The sky composite's vectors (`sky_look` to `north_axis` of `Air`).
fn air_sky(out: &mut Vec<f32>, c: &Conditions) {
    let s = &c.sky;
    out.extend([s.multiscattering_boost, multiscattering_shift(c.sun[2], s.multiscattering_angle), s.sun_disc_intensity, SUN_LIMB_DARKENING]);
    push(out, s.tint, SUN_RADIUS * s.sun_disc_size);
    push(out, s.moon, MOON_RADIUS * s.moon_disc_size);
    push(out, s.air_glow_base, c.hour);
    let t = &s.stars;
    for k in 0..3 {
        push(out, t.colours[k], t.bands[k]);
    }
    out.extend([t.tiling[0], t.tiling[1], 1.0 / t.fade_height, 1.0 / t.twinkle_height]);
    // The twinkle's phase and the sky's turn go with the clock (seconds of
    // the hour of the day: how the title's code makes them is not traced).
    let seconds = c.hour * 3600.0;
    out.extend([t.blink[0], t.blink[1], seconds * t.frequency, seconds * t.rotation_rate / 3600.0]);
    out.extend(t.galaxy_axis);
    out.extend(t.north_axis);
}

/// The metering and the local exposure (`spot` to `local_more` of `Air`):
/// the metered part of the screen as corners from 0 to 1 (the title's
/// middle and size are taken in the screen's -1 to 1 coordinates, y up).
fn air_metering(out: &mut Vec<f32>, c: &Conditions) {
    let e = &c.exposure;
    let [x, y, width, height] = e.spot;
    let across = |v: f32| (0.5 + 0.5 * v).clamp(0.0, 1.0);
    let down = |v: f32| (0.5 - 0.5 * v).clamp(0.0, 1.0);
    out.extend([across(x - 0.5 * width), down(y + 0.5 * height), across(x + 0.5 * width), down(y - 0.5 * height)]);
    let (start, mid, end) = e.weight_distances;
    out.extend([start, mid, end, f32::from(u8::from(e.depth_weighted))]);
    out.extend([e.weights.0, e.weights.1, e.weights.2, 0.0]);
    let l = &e.local;
    out.extend([f32::from(u8::from(l.enabled)), l.shadows, l.highlights, l.detail]);
    out.extend([l.blur, 0.0, 0.0, 0.0]);
    for curve in &e.curves {
        out.extend([curve.scale, curve.vertical, curve.horizontal, curve.bending]);
    }
    out.extend([e.blend, f32::from(u8::from(e.key_mode)), 0.0, 0.0]);
}

/// The shared uniforms of a frame.
pub fn air_floats(c: &Conditions, view: &View) -> Vec<f32> {
    let direct = direct(c, view.eye[2]);
    let mut out = Vec::with_capacity(AIR_BYTES as usize / 4);
    air_coefficients(&mut out, c, view.eye[2]);
    air_lights(&mut out, c, &direct, (view.sea, view.quads, view.wind.0.clock));
    out.extend_from_slice(view.unclip);
    out.extend_from_slice(view.clip);
    push(&mut out, view.eye, view.number as f32);
    let [w, h] = view.size.map(|v| v.max(1) as f32);
    out.extend([w, h, 1.0 / w, 1.0 / h]);
    for k in 0..3 {
        let m = view.cascades.get(k).map_or([[0.0; 4]; 4], |c| c.matrix);
        out.extend(columns(&m));
    }
    let far = |k: usize| view.cascades.get(k).map_or(f32::MAX, |c| c.far);
    out.extend([far(0), far(1), far(2), view.cascades.len() as f32]);
    push(&mut out, view.forward, SHAFTS);
    air_grading(&mut out, c);
    air_sky(&mut out, c);
    air_metering(&mut out, c);
    out.extend(view.wind.0.floats());
    out.extend_from_slice(view.wind.1);
    out
}

/// The part of the uniforms the sky's tables depend on: the air alone
/// (they are made again when it changes).
pub fn tables_key(floats: &[f32]) -> Vec<u32> {
    let mut key: Vec<u32> = floats[..24].iter().map(|v| v.to_bits()).collect();
    // The eye's height does not change the tables.
    key[2] = 0;
    key
}

/// The part the light on surfaces depends on: the air, the lights, the
/// ambient and the sky composite's look, with the eye's height to 50 m.
pub fn surroundings_key(floats: &[f32]) -> Vec<u32> {
    let mut key: Vec<u32> = floats[..68].iter().chain(&floats[SKY_LOOK_AT..SKY_LOOK_AT + SKY_LOOK_FLOATS]).map(|v| v.to_bits()).collect();
    key[2] = (floats[2] * 20.0).round().to_bits();
    key
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::timecycle::Cycle;

    fn conditions(hour: f32) -> Conditions {
        Conditions::new(&Cycle::default(), "GLOBAL", hour, 200.0, 26.0)
    }

    #[test]
    fn the_uniforms_fill_their_struct() {
        let unclip = [0.0; 16];
        let view = View { eye: [0.0, 0.0, 50.0], forward: [0.0, 1.0, 0.0], unclip: &unclip, clip: &unclip, size: [640, 480], cascades: &[], number: 3, sea: Some(0.0), quads: false, wind: (&WindTable::default(), &[0.0; SEA_FLOATS]) };
        let floats = air_floats(&conditions(12.0), &view);
        assert_eq!(floats.len() * 4, AIR_BYTES as usize);
        let mut curved = conditions(12.0);
        curved.exposure.curve = Some(std::array::from_fn(|k| [k as f32, -(k as f32)]));
        let with_curve = air_floats(&curved, &view);
        assert_eq!(with_curve.len(), floats.len());
        let curve_end = SKY_LOOK_AT;
        assert_eq!(&with_curve[curve_end - 4..curve_end], &[6.0, -6.0, 1.0, 0.0]);
        // The eye's height in km, the screen's inverse width.
        assert!((floats[2] - 0.05).abs() < 1e-6);
        assert_eq!(tables_key(&floats), tables_key(&air_floats(&conditions(18.0), &view)));
        assert_ne!(surroundings_key(&floats), surroundings_key(&air_floats(&conditions(18.0), &view)));
    }

    #[test]
    fn the_whole_screen_is_metered_by_default() {
        let unclip = [0.0; 16];
        let view = View { eye: [0.0, 0.0, 50.0], forward: [0.0, 1.0, 0.0], unclip: &unclip, clip: &unclip, size: [640, 480], cascades: &[], number: 0, sea: None, quads: false, wind: (&WindTable::default(), &[0.0; SEA_FLOATS]) };
        let floats = air_floats(&conditions(12.0), &view);
        let spot = &floats[SKY_LOOK_AT + SKY_LOOK_FLOATS..][..4];
        assert_eq!(spot, &[0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn the_second_multiple_scattering_sample_is_taken_higher() {
        // The timecycle's -18 degrees: as if the sun stood 18 degrees higher.
        let shift = multiscattering_shift(0.0, -18.0);
        assert!((shift - 0.5 * 18f32.to_radians().sin()).abs() < 1e-5);
        assert_eq!(multiscattering_shift(0.3, 0.0), 0.0);
        // Never past the zenith.
        assert!((multiscattering_shift(1.0, -18.0)).abs() < 1e-6);
    }

    #[test]
    fn the_sun_lights_the_day_and_the_moon_the_night() {
        let noon = direct(&conditions(13.0), 0.0);
        assert!(!noon.moon && noon.light[1] > 50_000.0 && noon.toward[2] > 0.9);
        let evening = direct(&conditions(19.4), 0.0);
        assert!(evening.light[0] > evening.light[2] && evening.light[1] < noon.light[1] * 0.5);
        let night = direct(&conditions(1.0), 0.0);
        assert!(night.moon && night.light[1] < 2.0 && night.toward[2] > 0.0);
    }
}

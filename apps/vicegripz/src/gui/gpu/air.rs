//! A frame's atmosphere as numbers: the timecycle's conditions
//! (`vg_content::timecycle::Conditions`), the camera and the shadow
//! cascades packed into the uniforms every atmosphere program shares
//! (`Air` of `air.wgsl`), and the direct light the surfaces are lit by.

use vg_content::timecycle::Conditions;

use super::shadow::Cascade;

/// Bytes of the shared uniforms (`Air`): 17 vectors, 2 matrices, 2
/// vectors, 3 matrices, 7 vectors, the exposure curve's 4 vectors.
pub const AIR_BYTES: u64 = 17 * 16 + 2 * 64 + 2 * 16 + 3 * 64 + 7 * 16 + 4 * 16;

/// The exposure's scale before the tone curve. With the compensation
/// (`exposure.wgsl`) a sunlit scene's mean comes to the curve at about
/// 0.6, which the timecycle's Hable curve puts at a middle grey (the
/// title's own curve, a table made from these parameters, is not read).
pub const TONEMAP_BIAS: f32 = 0.7;
/// How far the sky stands for the fog (metres).
pub const SKY_DISTANCE: f32 = 20_000.0;
/// How far the fog's light is followed through the shadows (metres).
pub const SHAFTS: f32 = 400.0;
/// The night sky's own faint glow (cd/m²): airglow and starlight.
const NIGHT_GLOW: f32 = 0.0004;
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
fn air_lights(out: &mut Vec<f32>, c: &Conditions, direct: &Direct, (sea, quads): (Option<f32>, bool)) {
    push(out, c.sun, c.sun_disc);
    push(out, c.sun_light, c.atmosphere.sky_intensity);
    push(out, c.moon, c.atmosphere.aerial_intensity);
    push(out, c.moon_light, NIGHT_GLOW);
    let f = &c.fog;
    out.extend([f.density, f.height, f.falloff, f.anisotropy]);
    out.extend([f.density2, f.height2, f.falloff2, f.scattering]);
    push(out, f.direct, sea.filter(|_| !quads).unwrap_or(-1e9));
    push(out, f.fill.map(|v| v * FILL_SCALE), SKY_DISTANCE);
    push(out, c.direct_tint, f32::from(u8::from(direct.moon)));
    push(out, c.sky_light, c.bounce);
    out.extend([sea.unwrap_or(-1e9), f32::from(u8::from(quads)), 0.0, 0.0]);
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

/// The shared uniforms of a frame.
pub fn air_floats(c: &Conditions, view: &View) -> Vec<f32> {
    let direct = direct(c, view.eye[2]);
    let mut out = Vec::with_capacity(AIR_BYTES as usize / 4);
    air_coefficients(&mut out, c, view.eye[2]);
    air_lights(&mut out, c, &direct, (view.sea, view.quads));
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

/// The part the light on surfaces depends on: the air, the lights and
/// the ambient, with the eye's height to 50 m.
pub fn surroundings_key(floats: &[f32]) -> Vec<u32> {
    let mut key: Vec<u32> = floats[..68].iter().map(|v| v.to_bits()).collect();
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
        let view = View { eye: [0.0, 0.0, 50.0], forward: [0.0, 1.0, 0.0], unclip: &unclip, clip: &unclip, size: [640, 480], cascades: &[], number: 3, sea: Some(0.0), quads: false };
        let floats = air_floats(&conditions(12.0), &view);
        assert_eq!(floats.len() * 4, AIR_BYTES as usize);
        let mut curved = conditions(12.0);
        curved.exposure.curve = Some(std::array::from_fn(|k| [k as f32, -(k as f32)]));
        let with_curve = air_floats(&curved, &view);
        assert_eq!(with_curve.len(), floats.len());
        assert_eq!(&with_curve[with_curve.len() - 4..], &[6.0, -6.0, 1.0, 0.0]);
        // The eye's height in km, the screen's inverse width.
        assert!((floats[2] - 0.05).abs() < 1e-6);
        assert_eq!(tables_key(&floats), tables_key(&air_floats(&conditions(18.0), &view)));
        assert_ne!(surroundings_key(&floats), surroundings_key(&air_floats(&conditions(18.0), &view)));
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

//! What the renderer takes from a weather's cycle at an hour: the sun
//! and the moon, the atmosphere the sky is made from, the fog, the
//! ambient light, the exposure and the tone curve, each from the cycle's
//! variables of the same names (`light_dir_*`, `sky_new_*`,
//! `local_atmosphere_fog_*`, `postfx_exposure_*`, `postfx_tonemap_*`).
//!
//! The atmosphere's variables are those of a physically based sky of
//! the usual model (Rayleigh and Mie scattering in layers falling off
//! exponentially with height, an ozone layer shaped like a tent): the
//! files give colours and scales, not the coefficients themselves. Their
//! default colours are the measured coefficients of Earth's air scaled
//! by one number per kind (the Rayleigh colour 0.160, 0.374, 0.913 is
//! 5.8, 13.6, 33.1 per 1,000 km over 36.3, the ozone colour 0.326, 0.943,
//! 0.043 is 0.650, 1.881, 0.085 per 1,000 km over 1.99); those numbers
//! turn a cycle's colours back into coefficients.

use std::collections::HashMap;

use super::{Cycle, Region, VisualSettings, moon_direction, sun_direction};

/// The rain map's rates where no precipitation module sets them (the
/// title's `MODULE_base_World`, read: the evaluator's wet-data note 1.2):
/// the wetness's accumulation and drying, the soak's (per second at rain
/// 1).
const BASE_WET_RATES: [f32; 2] = [0.2, 0.003];
const BASE_SOAK_RATES: [f32; 2] = [0.03, 0.001];

/// The Rayleigh coefficient per km per unit of the files' colour.
const RAYLEIGH_PER_UNIT: f32 = 0.0331 / 0.9131;
/// Mie scattering and absorption per km per unit of the files' colour
/// (the colour's default 0.5767 gives Earth's 0.003996 and 0.000444).
const MIE_SCATTERING_PER_UNIT: f32 = 0.003996 / 0.5767;
const MIE_ABSORPTION_PER_UNIT: f32 = 0.000444 / 0.5767;
/// Ozone absorption per km per unit of the files' colour.
const OZONE_PER_UNIT: f32 = 0.001881 / 0.9434;

/// The lowest the title's sky tables let a point be above the ground (km).
const LOWEST_HEIGHT: f32 = 0.05;

/// The air the sky is made from, in km and per km.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Atmosphere {
    pub planet_radius: f32,
    /// The height of the atmosphere's top above the ground.
    pub thickness: f32,
    pub rayleigh: [f32; 3],
    pub rayleigh_height: f32,
    pub mie_scattering: [f32; 3],
    pub mie_absorption: [f32; 3],
    pub mie_height: f32,
    /// The Mie phase function's asymmetry.
    pub mie_g: f32,
    pub ozone: [f32; 3],
    /// The ozone layer's density: below `ozone_width` km
    /// `ozone_low.0 + ozone_low.1 * h`, above `ozone_high.0 + ozone_high.1 * h`.
    pub ozone_width: f32,
    pub ozone_low: (f32, f32),
    pub ozone_high: (f32, f32),
    /// Scales of the sky's light and of the haze toward far things.
    pub sky_intensity: f32,
    pub aerial_intensity: f32,
    pub multiscattering: f32,
}

/// The fog near the ground (`local_atmosphere_fog_*`), in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    /// Extinction per metre at and below `height`, fading to none at
    /// `height + falloff` along a cubic (`(1 - (h - height)/falloff)³`,
    /// traced in the title's fog march, the evaluator's feed 49; it had
    /// been read as an exponential, and the fog reached far too high: at
    /// the top of the falloff 0.37 of the density where the title has
    /// none); a second layer the same way.
    pub density: f32,
    pub height: f32,
    pub falloff: f32,
    pub density2: f32,
    pub height2: f32,
    pub falloff2: f32,
    /// The phase function's asymmetry for the sun's light in the fog: the
    /// air's Mie eccentricity (about 0.8; the feed infers the haze's own
    /// `local_atmosphere_haze_phase_anisotropy`, 0.65, is not the one used).
    pub anisotropy: f32,
    /// The sun's light scattered in the fog (a colour and strength over
    /// the light that reaches it), and how strongly.
    pub direct: [f32; 3],
    pub scattering: f32,
    /// A fill light in the fog (night's blue), and the sky's light in it.
    pub fill: [f32; 3],
    pub sky: [f32; 3],
}

/// What the title's sky composite takes beyond the air (`sky_*`): the
/// second sample of the light scattered more than once, the sky's tint,
/// the sun's and the moon's discs, the stars and the air's glow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyLook {
    /// The weight of a second sample of the light scattered more than
    /// once (`sky_new_multiscattering_extra_boost`), taken as if the sun
    /// stood this many degrees higher (`sky_new_multiscattering_angle_offset`,
    /// negative: the twilight keeps its glow).
    pub multiscattering_boost: f32,
    pub multiscattering_angle: f32,
    /// The sun-lit sky's tint (`sky_scattering_sky_col`).
    pub tint: [f32; 3],
    /// The sun's disc: its brightness over the sun's light
    /// (`sky_scattering_sun_disk_intensity_multiplier`) and its size over
    /// the real one (`sky_sun_disc_size` times
    /// `sky_new_direct_light_disk_size_mult`).
    pub sun_disc_intensity: f32,
    pub sun_disc_size: f32,
    /// The moon's disc: its colour times its brightness (`sky_moon_col`,
    /// `sky_moon_iten`, cd/m²) and its size over the real one.
    pub moon: [f32; 3],
    pub moon_disc_size: f32,
    /// The night sky's stars (`stars.*` of the visual settings, scaled by
    /// the timecycle's `sky_stars_iten` and `sky_stars_*_intensity_mult`).
    pub stars: Stars,
    /// The air glow's even base (`sky_air_glow_base_color` times
    /// `_base_intensity`, cd/m²); its textured part is not drawn (the
    /// texture is not found).
    pub air_glow_base: [f32; 3],
}

/// The title's star layers (its stars texture's milky way, dense and
/// sparse stars) and how its sky turns them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stars {
    /// The milky way's glow, the dense and the sparse stars: colour times
    /// brightness (cd/m²) and how sharply each keeps to the galaxy's band
    /// (`axisBlend`).
    pub colours: [[f32; 3]; 3],
    pub bands: [f32; 3],
    /// The dense and the sparse stars' tiling across a cube face.
    pub tiling: [f32; 2],
    /// The heights (as the title's composite measures them: 20,000 times
    /// the sine of the height above the horizon) over which the stars
    /// fade in and stop twinkling.
    pub fade_height: f32,
    pub twinkle_height: f32,
    /// The twinkle's gain and bias, and how often it changes.
    pub blink: [f32; 2],
    pub frequency: f32,
    /// The galaxy's and the north pole's axes and angles, and how fast the
    /// sky turns.
    pub galaxy_axis: [f32; 4],
    pub north_axis: [f32; 4],
    pub rotation_rate: f32,
}

/// The automatic exposure (`postfx_exposure_*`): the scene's mean
/// luminance between the darkest and brightest shares left out is taken
/// to the key value, corrected by a curve of the scene's brightness.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exposure {
    pub key: f32,
    pub low_share: f32,
    pub high_share: f32,
    /// The exposure's limits, as the log2 of what the light is multiplied
    /// by (the title clamps its exposure so; equal, they fix it).
    pub ev_min: f32,
    pub ev_max: f32,
    /// The correction: `compensation.0` stops at a scene of
    /// `input.0` stops falling to `compensation.1` at `input.1`, along
    /// the power `power` of the way.
    pub input: (f32, f32),
    pub compensation: (f32, f32),
    pub power: f32,
    /// A fixed shift in stops.
    pub shift: f32,
    /// How fast it adapts (a share of the way a step).
    pub adaptation: f32,
    /// A modifier's compensation curve, in place of the power curve
    /// above where one applies (`modifiers.rs`: an interior room's).
    pub curve: Option<[[f32; 2]; super::modifiers::CURVE_POINTS]>,
    /// The part of the screen metered (`postfx_exposure_spot_meter_*`):
    /// its middle and size in the screen's -1 to 1 coordinates.
    pub spot: [f32; 4],
    /// How much the pixels count by their distance
    /// (`postfx_exposure_luminance_depth_weight_*`): whether at all, the
    /// distances (m) the weight is `weights.0` at, `weights.1` at and
    /// `weights.2` from on, smoothly between.
    pub depth_weighted: bool,
    pub weight_distances: (f32, f32, f32),
    pub weights: (f32, f32, f32),
    pub local: LocalExposure,
    /// The title's exposure curve (its `CalculateExposure` when the
    /// timecycle's `postfx_exposure_use_key_value_mode` is 0): the log2
    /// exposure `scale * ln(L + horizontal) + bending * L + vertical - 10`
    /// of the scene's mean luminance `L`, a second such curve blended in
    /// by `blend` (`postfx_exposure_blend_curve_weight`); the numbers are
    /// the visual settings' `Exposure.curve.*` and `Exposure.curve.blend.*`.
    pub curves: [ExposureCurve; 2],
    pub blend: f32,
    pub key_mode: bool,
}

/// One of the title's exposure curves (`Exposure.curve.*`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ExposureCurve {
    pub scale: f32,
    pub vertical: f32,
    pub horizontal: f32,
    pub bending: f32,
}

impl ExposureCurve {
    fn of(settings: &VisualSettings, prefix: &str) -> ExposureCurve {
        let get = |name: &str| settings.get(&format!("{prefix}.{name}"), 0.0);
        ExposureCurve { scale: get("scale"), vertical: get("verticalOffset"), horizontal: get("horizontalOffset"), bending: get("bending") }
    }

    /// The log2 exposure for a scene of mean luminance `luminance`.
    pub fn at(&self, luminance: f32) -> f32 {
        self.scale * (luminance + self.horizontal).max(1e-8).ln() + self.bending * luminance + self.vertical - 10.0
    }
}

/// The local exposure (`postfx_local_exposure_*`): each part of the
/// picture exposed toward its own brightness, its shadows' and its
/// highlights' contrast about a middle grey, its detail's, and how much
/// the blurred brightness stands for the bilateral grid's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalExposure {
    pub enabled: bool,
    pub shadows: f32,
    pub highlights: f32,
    pub detail: f32,
    pub blur: f32,
}

impl Atmosphere {
    /// The extinction per km at `height` km above the ground, by colour.
    pub fn extinction(&self, height: f32) -> [f32; 3] {
        let rayleigh = (-height / self.rayleigh_height).exp();
        let mie = (-height / self.mie_height).exp();
        let (a, b) = if height < self.ozone_width { self.ozone_low } else { self.ozone_high };
        // The title holds the ozone's density within 0 to 1.
        let ozone = (a + b * height).clamp(0.0, 1.0);
        std::array::from_fn(|i| self.rayleigh[i] * rayleigh + (self.mie_scattering[i] + self.mie_absorption[i]) * mie + self.ozone[i] * ozone)
    }

    /// The share of light that comes through the air from its top to a
    /// point `height` km above the ground (at least the title's 50 m),
    /// from a direction whose cosine to the zenith is `cos_zenith` (none
    /// from below the horizon): the title's transmittance march, 32 steps
    /// at the steps' middles, the first counting half a step.
    pub fn transmittance(&self, height: f32, cos_zenith: f32) -> [f32; 3] {
        let r = self.planet_radius + height.max(LOWEST_HEIGHT);
        let top = self.planet_radius + self.thickness;
        // Where the ray from the point toward the light meets the ground
        // or leaves the top.
        let b = r * cos_zenith;
        let ground = b * b - r * r + self.planet_radius * self.planet_radius;
        if cos_zenith < 0.0 && ground > 0.0 {
            return [0.0; 3];
        }
        let length = -b + (b * b - r * r + top * top).max(0.0).sqrt();
        const STEPS: usize = 32;
        let step = length / STEPS as f32;
        let mut depth = [0.0f32; 3];
        let mut last = 0.0;
        for k in 0..STEPS {
            let t = (k as f32 + 0.5) * step;
            let at = (r * r + t * t + 2.0 * r * t * cos_zenith).sqrt() - self.planet_radius;
            let e = self.extinction(at);
            for i in 0..3 {
                depth[i] += e[i] * (t - last);
            }
            last = t;
        }
        depth.map(|d| (-d).exp())
    }
}

impl Exposure {
    /// The correction in stops for a scene of `ev` stops.
    pub fn compensation_at(&self, ev: f32) -> f32 {
        if let Some(points) = &self.curve {
            return super::modifiers::curve_at(points, ev);
        }
        let t = ((ev - self.input.0) / (self.input.1 - self.input.0)).clamp(0.0, 1.0);
        self.compensation.0 + (self.compensation.1 - self.compensation.0) * t.powf(self.power)
    }
}

/// The filmic tone curve (`postfx_tonemap_filmic_*`): Hable's rational
/// curve of shoulder `a`, linear `b`, angle `c`, toe `d`, `e` over `f`,
/// white point `w`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tonemap {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
    pub w: f32,
}

impl Tonemap {
    fn curve(&self, x: f32) -> f32 {
        let Tonemap { a, b, c, d, e, f, .. } = *self;
        ((x * (a * x + c * b) + d * e) / (x * (a * x + b) + d * f)) - e / f
    }

    /// The display value (linear, 0 to 1) of the exposed value `x`.
    pub fn apply(&self, x: f32) -> f32 {
        (self.curve(x.max(0.0)) / self.curve(self.w)).clamp(0.0, 1.0)
    }
}

/// A weather's clouds, as the title's cloud map and density field take
/// them (`scattering_transmittance_system`: `CS_CloudMap`,
/// `CS_CloudDensityField`).
#[derive(Debug, Clone, PartialEq)]
pub struct Clouds {
    /// How much of the sky the cloud map lets through (0 to 1), and the
    /// width of its edge: the weather mask is cut at
    /// `(m + 2s - (1 + 2s)(1 - cover)) / 2s`.
    pub cover: f32,
    pub softness: f32,
    /// The cloud slab's bottom and top, metres above the ground.
    pub base: f32,
    pub top: f32,
    /// The two textures the cloud map's five channels come from (the
    /// weather's `CloudMapA` and `CloudMapB`), by name; empty for none.
    pub maps: [String; 2],
}

/// The cloud map's edge (the title's code's: measured in its constants,
/// held by no data file).
const CLOUD_SOFTNESS: f32 = 0.2;

/// The clouds of `cycle` at `at`. The cover is a stand-in: measured in
/// one capture it is neither the cycle's `cloud_cover` (0 there) nor the
/// weather's `CloudType` (0.01; the title held 0.0056), so the larger of
/// the two is taken until a second capture pins the rule down.
fn clouds(at: &At, cycle: &Cycle) -> Clouds {
    let cover = cycle.high.get("cloud_cover").copied().unwrap_or(0.0).max(cycle.weather.cloud_type);
    let base = at.get("local_atmosphere_cloud_height", 200.0);
    Clouds {
        cover: cover.clamp(0.0, 1.0),
        softness: CLOUD_SOFTNESS,
        base,
        top: at.get("local_atmosphere_cloud_height_top", 1500.0).max(base + 1.0),
        maps: cycle.weather.cloud_maps.clone(),
    }
}

/// A weather at an hour, as the renderer takes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Conditions {
    pub hour: f32,
    /// Unit directions toward the sun and the moon (x east, y north, z up).
    pub sun: [f32; 3],
    pub moon: [f32; 3],
    /// The sun's and the moon's light above the atmosphere, in lux, by
    /// colour: what the sky scatters and what reaches the ground through it.
    pub sun_light: [f32; 3],
    pub moon_light: [f32; 3],
    /// The direct light's colour and strength over what the atmosphere
    /// lets through (`light_dir_col_*` times `light_dir_mult`).
    pub direct_tint: [f32; 3],
    /// The sky's light on surfaces (`ambient_sky_intensity` times its
    /// colour, times `indirect_light_sky_multiplier`).
    pub sky_light: [f32; 3],
    /// Light bounced off the ground (`ambient_bounce_intensity`).
    pub bounce: f32,
    /// The direct light indoors (`light_interior_tint_*`).
    pub interior_tint: [f32; 3],
    /// The emissive materials' scale (`global_emissive_scale`) and the
    /// windows' (`window_emissive_intensity_multiplier`).
    pub emissive: f32,
    pub windows: f32,
    /// How wet the surfaces are and how soaked (0 to 1): what the title's
    /// rain map settles at under clouds that rain ([`settled_rain`]),
    /// within the timecycle's `minimum_wetness` to `maximum_wetness` (and
    /// the same for soak), as the title clamps the map's samples.
    pub wetness: f32,
    pub soak: f32,
    pub atmosphere: Atmosphere,
    pub sky: SkyLook,
    pub fog: Fog,
    pub exposure: Exposure,
    pub tonemap: Tonemap,
    pub clouds: Clouds,
    /// The wind and the sea (`wind.rs`).
    pub wind: super::WeatherWind,
}

/// The variables of one region at one hour, with a modifier's values
/// over them.
struct At<'a> {
    region: &'a Region,
    hour: f32,
    overrides: &'a HashMap<String, f32>,
}

impl At<'_> {
    /// The variable `name`: the modifier's value, else the cycle's.
    fn find(&self, name: &str) -> Option<f32> {
        self.overrides.get(name).copied().or_else(|| self.region.at(name, self.hour))
    }

    fn get(&self, name: &str, default: f32) -> f32 {
        self.find(name).unwrap_or(default)
    }

    /// The variables `<prefix>_r`, `_g`, `_b`.
    fn rgb(&self, prefix: &str, default: f32) -> [f32; 3] {
        self.colour(prefix, [default; 3])
    }

    /// As [`At::rgb`] with a default per channel.
    fn colour(&self, prefix: &str, default: [f32; 3]) -> [f32; 3] {
        let channels = ["r", "g", "b"];
        std::array::from_fn(|i| self.get(&format!("{prefix}_{}", channels[i]), default[i]))
    }
}

fn scaled(c: [f32; 3], k: f32) -> [f32; 3] {
    c.map(|v| v * k)
}

impl Conditions {
    /// The weather `cycle` (its region `region`, else its first) at the
    /// clock's `hour` on `day` of the year at `latitude` degrees north.
    pub fn new(cycle: &Cycle, region: &str, hour: f32, day: f32, latitude: f32) -> Conditions {
        Conditions::modified(cycle, region, (hour, day, latitude), &HashMap::new(), &VisualSettings::default())
    }

    /// As [`Conditions::new`] (`when`: the hour, the day and the latitude)
    /// with a modifier's values (`Modifiers::values`) in place of the
    /// cycle's where it sets them, and the title's visual settings.
    pub fn modified(cycle: &Cycle, region: &str, (hour, day, latitude): (f32, f32, f32), overrides: &HashMap<String, f32>, settings: &VisualSettings) -> Conditions {
        let empty = Region::default();
        let at = At { region: cycle.region(region).unwrap_or(&empty), hour, overrides };
        let sun = overridden_sun(&at).unwrap_or_else(|| sun_direction(hour, day, latitude));
        let sun_strength = at.get("sky_scattering_sun_illuminance", 99968.0) * at.get("sky_scattering_sun_intensity_multiplier", 1.0);
        let moon_strength = at.get("sky_scattering_moon_illuminance", 1.0) * at.get("sky_scattering_moon_intensity_multiplier", 0.3);
        let moon_colour = at.rgb("sky_scattering_moon_col", 1.0);
        let sky_moon = at.rgb("sky_moon_col", 1.0);
        Conditions {
            hour,
            sun,
            moon: moon_direction(sun),
            sun_light: scaled(at.rgb("sky_scattering_sun_col", 1.0), sun_strength),
            moon_light: std::array::from_fn(|i| moon_colour[i] * sky_moon[i] * moon_strength),
            direct_tint: scaled(at.rgb("light_dir_col", 1.0), at.get("light_dir_mult", 1.0)),
            sky_light: scaled(at.rgb("ambient_sky_color_mult", 1.0), at.get("ambient_sky_intensity", 1.0) * at.get("indirect_light_sky_multiplier", 1.0)),
            bounce: at.get("ambient_bounce_intensity", 1.0),
            interior_tint: at.rgb("light_interior_tint", 1.0),
            emissive: at.get("global_emissive_scale", 1.0),
            windows: at.get("window_emissive_intensity_multiplier", 1.0),
            wetness: settled_rain(&at, "wetness", BASE_WET_RATES).clamp(at.get("minimum_wetness", 0.0), at.get("maximum_wetness", 1.0)),
            soak: settled_rain(&at, "soak", BASE_SOAK_RATES).clamp(at.get("minimum_soak", 0.0), at.get("maximum_soak", 1.0)),
            clouds: clouds(&at, cycle),
            wind: super::wind::weather_wind(|name| at.find(name), &cycle.weather),
            atmosphere: atmosphere(&at),
            sky: sky_look(&at, settings),
            fog: fog(&at),
            exposure: exposure(&at, settings),
            tonemap: Tonemap {
                a: at.get("postfx_tonemap_filmic_a", 0.15),
                b: at.get("postfx_tonemap_filmic_b", 0.5),
                c: at.get("postfx_tonemap_filmic_c", 0.1),
                d: at.get("postfx_tonemap_filmic_d", 0.2),
                e: at.get("postfx_tonemap_filmic_e", 0.02),
                f: at.get("postfx_tonemap_filmic_f", 0.3),
                w: at.get("postfx_tonemap_filmic_w", 11.2),
            },
        }
    }
}

/// The sun's direction a modifier sets outright (`sun_direction_override`
/// with `sun_direction_x`, `_y`, `_z`, toward the sun as the cycle's own
/// frame has it), if one does.
fn overridden_sun(at: &At) -> Option<[f32; 3]> {
    if at.get("sun_direction_override", 0.0) < 0.5 {
        return None;
    }
    let d = [at.get("sun_direction_x", 0.0), at.get("sun_direction_y", 0.0), at.get("sun_direction_z", 1.0)];
    let length = d.iter().map(|v| v * v).sum::<f32>().sqrt();
    (length > 1e-6).then(|| d.map(|v| v / length))
}

fn atmosphere(at: &At) -> Atmosphere {
    let rayleigh = scaled(at.colour("sky_new_ray_scattering_col", [0.1598, 0.3738, 0.9131]), RAYLEIGH_PER_UNIT * at.get("sky_new_ray_scattering_intensity", 1.0));
    // The aerosols' density through the day (hazier at dusk) scales the
    // Mie layer: a guess at what `sky_scattering_aerosol_density_scale`
    // does in the title's own sky.
    let aerosols = at.get("sky_scattering_aerosol_density_scale", 1.0);
    let mie = MIE_SCATTERING_PER_UNIT * at.get("sky_new_mie_scattering_intensity", 1.0) * aerosols;
    let mie_absorption = MIE_ABSORPTION_PER_UNIT * at.get("sky_new_mie_absorption_intensity", 1.0) * aerosols;
    Atmosphere {
        planet_radius: at.get("sky_new_planet_radius", 6360.0),
        thickness: at.get("sky_new_karman_line", 100.0),
        rayleigh,
        rayleigh_height: at.get("sky_new_ray_density_scale", 8.0),
        mie_scattering: scaled(at.rgb("sky_new_mie_scattering_col", 0.5767), mie),
        mie_absorption: scaled(at.rgb("sky_new_mie_absorption_col", 0.5767), mie_absorption),
        mie_height: at.get("sky_new_mie_density_scale", 1.2),
        mie_g: at.get("sky_new_mie_phase_eccentricity", 0.8),
        ozone: scaled(at.colour("sky_new_ozo_extinction_col", [0.3262, 0.9434, 0.0427]), OZONE_PER_UNIT * at.get("sky_new_ozo_extinction_intensity", 1.0)),
        ozone_width: at.get("sky_new_ozo_0_width", 25.0),
        ozone_low: (at.get("sky_new_ozo_0_constant", -2.0 / 3.0), at.get("sky_new_ozo_0_linear", 1.0 / 15.0)),
        ozone_high: (at.get("sky_new_ozo_1_constant", 8.0 / 3.0), at.get("sky_new_ozo_1_linear", -1.0 / 15.0)),
        sky_intensity: at.get("sky_new_intensity_sky", 1.0),
        aerial_intensity: at.get("sky_new_intensity_aerial", 1.0),
        multiscattering: at.get("sky_new_intensity_multiscattering", 1.0),
    }
}

fn sky_look(at: &At, settings: &VisualSettings) -> SkyLook {
    SkyLook {
        multiscattering_boost: at.get("sky_new_multiscattering_extra_boost", 0.0),
        multiscattering_angle: at.get("sky_new_multiscattering_angle_offset", 0.0),
        tint: at.rgb("sky_scattering_sky_col", 1.0),
        sun_disc_intensity: at.get("sky_scattering_sun_disk_intensity_multiplier", 256.0),
        sun_disc_size: at.get("sky_sun_disc_size", 2.0) * at.get("sky_new_direct_light_disk_size_mult", 1.0),
        moon: scaled(at.rgb("sky_moon_col", 1.0), at.get("sky_moon_iten", 10.0)),
        moon_disc_size: at.get("sky_moon_disc_size", 2.0),
        stars: stars(at, settings),
        air_glow_base: scaled(at.rgb("sky_air_glow_base_color", 0.0), at.get("sky_air_glow_base_intensity", 0.0)),
    }
}

fn stars(at: &At, settings: &VisualSettings) -> Stars {
    let brightness = at.get("sky_stars_iten", 0.01);
    let rgb = ["red", "green", "blue"];
    let layer = |name: &str, timecycle: &str| {
        let colour = settings.triple(&format!("stars.{name}.color"), rgb, [1.0; 3]);
        let k = settings.get(&format!("stars.{name}.intensity"), 1.0) * at.get(timecycle, 1.0) * brightness;
        colour.map(|c| c * k)
    };
    let axis = |name: &str, default: [f32; 3]| {
        let [x, y, z] = settings.triple(&format!("stars.{name}"), ["x", "y", "z"], default);
        [x, y, z, settings.get(&format!("stars.{name}Angle"), 0.0)]
    };
    Stars {
        colours: [layer("cloud", "sky_stars_cloud_intensity_mult"), layer("dense", "sky_stars_dense_intensity_mult"), layer("sparse", "sky_stars_sparse_intensity_mult")],
        bands: [settings.get("stars.cloud.axisBlend", 1.0), settings.get("stars.dense.axisBlend", 1.0), settings.get("stars.sparse.axisBlend", 1.0)],
        tiling: [settings.get("stars.dense.tiling", 1.0), settings.get("stars.sparse.tiling", 1.0)],
        fade_height: settings.get("stars.heightBlend", 1.0).max(1.0) / at.get("sky_stars_height_blend_mult", 1.0).max(1e-3),
        twinkle_height: settings.get("stars.blinkHeightBlend", 1.0).max(1.0) / at.get("sky_stars_blink_height_blend_mult", 1.0).max(1e-3),
        blink: [settings.get("stars.blinkGain.mult", 0.0), settings.get("stars.blinkGain.bias", 1.0)],
        frequency: settings.get("stars.frequency", 0.0) * at.get("sky_stars_frequency_mult", 1.0),
        galaxy_axis: axis("galaxyAxis", [0.0, 0.0, 1.0]),
        north_axis: axis("northAxis", [0.0, 0.0, 1.0]),
        rotation_rate: settings.get("stars.rotationRate", 0.0),
    }
}

fn fog(at: &At) -> Fog {
    Fog {
        // `local_atmosphere_fog_volume_global_density_mult` scales the
        // local fog volumes, not this (inferred in the feed).
        density: at.get("local_atmosphere_fog_density", 0.0003),
        height: at.get("local_atmosphere_fog_height", 100.0),
        falloff: at.get("local_atmosphere_fog_falloff", 500.0).max(1.0),
        density2: at.get("local_atmosphere_fog_density_layer_1", 0.0),
        height2: at.get("local_atmosphere_fog_height_layer_1", 0.0),
        falloff2: at.get("local_atmosphere_fog_falloff_layer_1", 50.0).max(1.0),
        anisotropy: at.get("sky_new_mie_phase_eccentricity", 0.8),
        direct: scaled(at.rgb("local_atmosphere_direct_light_color", 1.0), at.get("local_atmosphere_direct_light_intensity", 1.0)),
        scattering: at.get("local_atmosphere_dir_light_scattering_strength", 1.0) * at.get("local_atmosphere_haze_intensity", 1.0),
        fill: scaled(at.rgb("local_atmosphere_fill_ambient_light_color", 0.0), at.get("local_atmosphere_fill_ambient_light_intensity", 1.0)),
        sky: scaled(at.rgb("local_atmosphere_sky_col", 1.0), at.get("local_atmosphere_sky_intensity", 1.0)),
    }
}

fn exposure(at: &At, settings: &VisualSettings) -> Exposure {
    Exposure {
        curves: [ExposureCurve::of(settings, "Exposure.curve"), ExposureCurve::of(settings, "Exposure.curve.blend")],
        blend: at.get("postfx_exposure_blend_curve_weight", 0.0),
        key_mode: at.get("postfx_exposure_use_key_value_mode", settings.get("Exposure.KeyValueMode.Enabled", 1.0)) > 0.5,
        key: at.get("postfx_exposure_key_value", 0.18),
        low_share: at.get("postfx_exposure_lowlights_percent", 0.3),
        high_share: at.get("postfx_exposure_highlights_percent", 0.2),
        ev_min: at.get("postfx_exposure_min", -11.0),
        ev_max: at.get("postfx_exposure_max", 32.0),
        input: (at.get("postfx_exposure_compensation_input_ev_min", -14.0), at.get("postfx_exposure_compensation_input_ev_max", 10.0)),
        compensation: (at.get("postfx_exposure_compensation_ev_min", 4.0), at.get("postfx_exposure_compensation_ev_max", -4.0)),
        power: at.get("postfx_exposure_compensation_curve_exp", 0.25),
        shift: at.get("postfx_exposure", 0.0) + at.get("postfx_exposure_tweak", 0.0),
        adaptation: at.get("postfx_exposure_adaption_step_mult", 0.65),
        curve: None,
        spot: [
            at.get("postfx_exposure_spot_meter_x", 0.0),
            at.get("postfx_exposure_spot_meter_y", 0.0),
            at.get("postfx_exposure_spot_meter_width", 2.0),
            at.get("postfx_exposure_spot_meter_height", 2.0),
        ],
        depth_weighted: at.get("postfx_exposure_luminance_depth_weight_enabled", 0.0) > 0.5,
        weight_distances: (
            at.get("postfx_exposure_luminance_depth_weight_start_distance", 0.0),
            at.get("postfx_exposure_luminance_depth_weight_mid_distance", 0.0),
            at.get("postfx_exposure_luminance_depth_weight_end_distance", 100.0),
        ),
        weights: (
            at.get("postfx_exposure_luminance_depth_weight_min", 1.0),
            at.get("postfx_exposure_luminance_depth_weight_mid", 1.0),
            at.get("postfx_exposure_luminance_depth_weight_max", 1.0),
        ),
        local: LocalExposure {
            enabled: at.get("postfx_local_exposure_enabled", 0.0) > 0.5,
            shadows: at.get("postfx_local_exposure_sh_contrast", 1.0),
            highlights: at.get("postfx_local_exposure_hl_contrast", 1.0),
            detail: at.get("postfx_local_exposure_dt_contrast", 1.0),
            blur: at.get("postfx_local_exposure_blur_lum_amount", 0.5),
        },
    }
}

/// What the title's rain map's channel `kind` (`wetness`, its red; `soak`,
/// its green) settles at where the clouds rain (read in its rain map's
/// program, the evaluator's wet-surfaces note 3.1 and wet-data note 1.3):
/// each second it gains the accumulation rate times the rain and loses
/// the dry rate, so where it rains at all it fills (1) if it gains more
/// than it dries, else it empties (0). It rains where the precipitation
/// module's `local_atmosphere_rain_probabiliy` is above 0 (the weather's
/// `Rain` is not it: 0 in every composed rain weather). A drizzle's
/// module accumulates nothing: drizzle leaves the ground dry. The view is
/// taken as having stood long enough (5 to 20 s of rain fill the map), and
/// the clouds as raining everywhere.
fn settled_rain(at: &At, kind: &str, [base_gain, base_loss]: [f32; 2]) -> f32 {
    if at.get("local_atmosphere_rain_probabiliy", 0.0) <= 0.0 {
        return 0.0;
    }
    let gain = at.get(&format!("local_atmosphere_rain_{kind}_accumulation_rate"), base_gain);
    let loss = at.get(&format!("local_atmosphere_rain_{kind}_dry_rate"), base_loss);
    if gain > loss { 1.0 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::super::{KEYFRAMES, parse};
    use super::*;

    fn cycle(rows: &[(&str, [f32; KEYFRAMES])]) -> Cycle {
        let body: String = rows
            .iter()
            .map(|(name, values)| format!("<{name}> {}</{name}>\n", values.map(|v| v.to_string()).join(" ")))
            .collect();
        let xml = format!("<timecycle_keyframe_data><cycle name=\"T\"><region name=\"GLOBAL\">{body}</region></cycle></timecycle_keyframe_data>");
        parse(xml.as_bytes()).unwrap()
    }

    #[test]
    fn rain_wets_by_its_module_not_by_the_records_rain_and_drizzle_leaves_it_dry() {
        // The cycle's placeholders: no rain probability, even rates.
        let mut placeholders = cycle(&[("local_atmosphere_rain_wetness_accumulation_rate", [0.01; KEYFRAMES]), ("local_atmosphere_rain_wetness_dry_rate", [0.01; KEYFRAMES])]);
        placeholders.weather.rain = 0.4;
        let at = |module: &[(&str, f32)]| {
            let values: HashMap<String, f32> = module.iter().map(|&(name, v)| (name.to_string(), v)).collect();
            let c = Conditions::modified(&placeholders, "GLOBAL", (12.0, 172.0, 33.0), &values, &VisualSettings::default());
            (c.wetness, c.soak)
        };
        assert_eq!(at(&[]), (0.0, 0.0));
        let rain = [
            ("local_atmosphere_rain_probabiliy", 0.6),
            ("local_atmosphere_rain_wetness_accumulation_rate", 0.2),
            ("local_atmosphere_rain_wetness_dry_rate", 0.001),
            ("local_atmosphere_rain_soak_accumulation_rate", 0.05),
            ("local_atmosphere_rain_soak_dry_rate", 0.0),
        ];
        assert_eq!(at(&rain), (1.0, 1.0));
        let drizzle = [
            ("local_atmosphere_rain_probabiliy", 0.6),
            ("local_atmosphere_rain_wetness_accumulation_rate", 0.0),
            ("local_atmosphere_rain_wetness_dry_rate", 0.001),
            ("local_atmosphere_rain_soak_accumulation_rate", 0.0),
            ("local_atmosphere_rain_soak_dry_rate", 0.0),
        ];
        assert_eq!(at(&drizzle), (0.0, 0.0));
        // The timecycle's bounds still hold: dew wets with no rain, a cap
        // keeps a storm's puddles low.
        assert_eq!(at(&[("minimum_wetness", 1.0)]).0, 1.0);
        assert_eq!(at(&[rain[0], rain[1], rain[2], rain[3], rain[4], ("maximum_soak", 0.3)]).1, 0.3);
    }

    #[test]
    fn the_files_default_colours_give_earths_air() {
        let air = Conditions::new(&cycle(&[]), "GLOBAL", 12.0, super::super::SUMMER_DAY, super::super::LATITUDE).atmosphere;
        assert!((air.rayleigh[2] - 0.0331).abs() < 1e-5);
        assert!((air.mie_scattering[0] - 0.003996).abs() < 1e-6);
        assert!((air.ozone[1] - 0.001881).abs() < 1e-6);
        // The Rayleigh colour of the files: Earth's red and green too.
        let files = cycle(&[("sky_new_ray_scattering_col_r", [0.1598; KEYFRAMES]), ("sky_new_ray_scattering_col_g", [0.3738; KEYFRAMES])]);
        let air = Conditions::new(&files, "GLOBAL", 12.0, 200.0, 26.0).atmosphere;
        assert!((air.rayleigh[0] - 0.0058).abs() < 1e-4 && (air.rayleigh[1] - 0.01356).abs() < 1e-4);
    }

    #[test]
    fn the_air_lets_the_high_sun_through_and_reddens_the_low_one() {
        let air = Conditions::new(&cycle(&[]), "GLOBAL", 12.0, 200.0, 26.0).atmosphere;
        let overhead = air.transmittance(0.0, 1.0);
        // Earth's air at the zenith: about 0.75 in blue, 0.9 in red.
        assert!(overhead[0] > 0.85 && overhead[2] > 0.6 && overhead[2] < overhead[0], "{overhead:?}");
        let low = air.transmittance(0.0, 0.05);
        assert!(low[0] > low[2] * 3.0 && low[0] < overhead[0], "{low:?}");
        assert_eq!(air.transmittance(0.0, -0.2), [0.0; 3]);
        // Higher up, more comes through.
        assert!(air.transmittance(3.0, 0.05)[2] > low[2]);
    }

    #[test]
    fn a_cycle_gives_its_values_at_the_hour() {
        let mut fog = [0.0003; KEYFRAMES];
        fog[3] = 0.0005;
        let c = cycle(&[("local_atmosphere_fog_density", fog), ("light_dir_mult", [2.0; KEYFRAMES]), ("light_dir_col_b", [0.5; KEYFRAMES])]);
        let dawn = Conditions::new(&c, "GLOBAL", 6.0, 200.0, 26.0);
        assert!((dawn.fog.density - 0.0005).abs() < 1e-7);
        // The fog's phase is the air's Mie eccentricity.
        assert_eq!(dawn.fog.anisotropy, dawn.atmosphere.mie_g);
        assert_eq!(dawn.direct_tint, [2.0, 2.0, 1.0]);
        let noon = Conditions::new(&c, "GLOBAL", 13.0, 200.0, 26.0);
        assert!((noon.fog.density - 0.0003).abs() < 1e-7 && noon.sun[2] > 0.9);
        // The sun's light above the air, by default the files' 99,968 lux.
        assert!((noon.sun_light[1] - 99968.0).abs() < 1.0);
    }

    #[test]
    fn the_tone_curve_and_the_compensation_are_monotonic() {
        let curve = Tonemap { a: 0.1, b: 0.4, c: 0.1, d: 0.2, e: 0.01, f: 0.3, w: 4.0 };
        assert!(curve.apply(0.0).abs() < 1e-6);
        assert!((curve.apply(4.0) - 1.0).abs() < 1e-5);
        let mut last = 0.0;
        for k in 1..50 {
            let v = curve.apply(k as f32 * 0.1);
            assert!(v >= last);
            last = v;
        }
        let e = Conditions::new(&cycle(&[]), "GLOBAL", 12.0, 200.0, 26.0).exposure;
        assert_eq!(e.compensation_at(-30.0), 4.0);
        assert_eq!(e.compensation_at(30.0), -4.0);
        assert!(e.compensation_at(-2.0) < e.compensation_at(-10.0));
    }
}

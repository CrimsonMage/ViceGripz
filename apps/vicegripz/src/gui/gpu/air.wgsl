// The air the sky is made from, shared by the sky's tables (`sky.wgsl`),
// the light of a frame's atmosphere (`atmosphere.wgsl`), the exposure
// (`exposure.wgsl`) and the tone curve (`grade.wgsl`): the title's own
// sky (its `sky_scattering` programs, of Hillaire's model: Bruneton's
// transmittance table, the light scattered more than once in a 32 by 32
// table, the sky seen from the eye in two tables, one lit by the sun and
// one by the moon), with the coefficients of its timecycle
// (`vg_content::timecycle::Conditions`). Lengths in km above the
// planet's middle unless said; light in lux and candela per square
// metre.

struct Air {
    // x the ground's radius, y the top's, z the eye's height above the
    // ground (km), w the multiple scattering's scale.
    planet: vec4<f32>,
    // rgb the Rayleigh scattering per km, w its scale height.
    rayleigh: vec4<f32>,
    // rgb the Mie scattering per km, w its scale height.
    mie_scattering: vec4<f32>,
    // rgb the Mie absorption per km, w the phase function's asymmetry.
    mie_absorption: vec4<f32>,
    // rgb the ozone's absorption per km, w the height its layer peaks at.
    ozone: vec4<f32>,
    // The ozone's density below the peak (constant, per km) and above it.
    ozone_layers: vec4<f32>,
    // xyz toward the sun, w unused.
    sun: vec4<f32>,
    // rgb the sun's light above the air (lux), w the sky's scale.
    sun_light: vec4<f32>,
    // xyz toward the moon, w the haze toward far things' scale.
    moon: vec4<f32>,
    // rgb the moon's light above the air, w unused.
    moon_light: vec4<f32>,
    // The fog near the ground: extinction per metre, the height it holds
    // to, the metres it falls off by e above, the phase asymmetry.
    fog: vec4<f32>,
    // A second layer the same way; w the direct light's scattering.
    fog2: vec4<f32>,
    // rgb the direct light's tint in the fog, w the sea's height (below
    // -1e8: no sea).
    fog_direct: vec4<f32>,
    // rgb a fill light in the fog (cd/m²), w how far the sky is (m).
    fog_ambient: vec4<f32>,
    // rgb the direct light's tint (the timecycle's), w the share of the
    // direct light that is the moon's.
    direct_tint: vec4<f32>,
    // rgb the sky's light on surfaces (the timecycle's ambient), w the
    // light bounced off the ground.
    ambient: vec4<f32>,
    // x the sea's height (the shore above it is wet), y whether the
    // water quads are drawn (else the flat sea at `fog_direct.w`), z the
    // wind's clock (seconds) that moves the waves (`wind.noise2.w`).
    water: vec4<f32>,
    // Reversed clip space to the world, and the world to it.
    unclip: mat4x4<f32>,
    clip: mat4x4<f32>,
    // xyz the eye (metres), w the frame's number.
    eye: vec4<f32>,
    // The target's width and height and their inverses.
    screen: vec4<f32>,
    // The world to each shadow cascade's clip space; their far ends
    // along the view (w their count).
    shadow: array<mat4x4<f32>, 3>,
    splits: vec4<f32>,
    // xyz the direction looked in, w how far the fog's light is followed
    // through the shadows (metres).
    forward: vec4<f32>,
    // The exposure: the key, the darkest and brightest shares left out,
    // the lowest exposure in stops.
    exposure: vec4<f32>,
    // The highest exposure; the compensation's input range; its value at
    // the low end.
    exposure_curve: vec4<f32>,
    // The compensation at the high end, its power, a fixed shift, the
    // adaptation's step.
    exposure_more: vec4<f32>,
    // Hable's curve: a, b, c, d.
    tonemap: vec4<f32>,
    // e, f, the white point, the exposure's bias.
    tonemap_more: vec4<f32>,
    // A modifier's compensation curve (`exposure.wgsl`): seven control
    // points two to a vector, the last vector's z 1 when there is one.
    exposure_points: array<vec4<f32>, 4>,
    // The title's sky composite (`atmosphere.wgsl`): x the second
    // multiple-scattering sample's weight, y its shift along the table,
    // z the sun disc's brightness over the sun's light, w its limb's
    // darkening.
    sky_look: vec4<f32>,
    // rgb the sun-lit sky's tint, w the sun disc's angular radius.
    sky_tint: vec4<f32>,
    // rgb the moon disc's colour and brightness (cd/m²), w its angular
    // radius.
    moon_look: vec4<f32>,
    // rgb the air glow's even base (cd/m²), w the hour.
    air_glow_base: vec4<f32>,
    // The milky way's glow, the dense and the sparse stars: rgb their
    // colour and brightness (cd/m²), w how sharply they keep to the
    // galaxy's band.
    star_cloud: vec4<f32>,
    star_dense: vec4<f32>,
    star_sparse: vec4<f32>,
    // The dense and the sparse stars' tiling, one over the heights the
    // stars fade in over and stop twinkling by (20,000 times the sine).
    star_shape: vec4<f32>,
    // The twinkle's gain and bias, its phase, the sky's turn (radians).
    star_twinkle: vec4<f32>,
    // The galaxy's and the north pole's axes (xyz) and angles (w).
    galaxy_axis: vec4<f32>,
    north_axis: vec4<f32>,
    // The metered part of the screen: its corners, 0 to 1 across and down.
    spot: vec4<f32>,
    // The distances (m) the pixels' weights are given at, w 1 when the
    // pixels are weighted by distance; then the weights there.
    depth_weights: vec4<f32>,
    depth_weight_values: vec4<f32>,
    // The local exposure: x 1 when on, its shadows', highlights' and
    // detail's contrast; then the blurred brightness's share in it.
    local_exposure: vec4<f32>,
    local_more: vec4<f32>,
    // The title's exposure curves (`exposure.wgsl`): their scale, vertical
    // and horizontal offsets and bending; x the second's blend, y 1 in the
    // key value's mode instead.
    exposure_curve_a: vec4<f32>,
    exposure_curve_b: vec4<f32>,
    exposure_mode: vec4<f32>,
    // The frame's wind table and the sea's waves (`wind.wgsl`).
    wind: WindBlock,
    sea: SeaState,
}

@group(0) @binding(0) var<uniform> air: Air;
// The share of light coming through the air to a point (`transmittance_uv`).
@group(0) @binding(1) var transmittance_table: texture_2d<f32>;
// The light scattered more than once, per lux of the light, by height and
// the light's cosine to the zenith.
@group(0) @binding(2) var multiscatter_table: texture_2d<f32>;
// Bilinear, clamped at the edges (as the title's tables are read).
@group(0) @binding(3) var table_sampler: sampler;
// The sky seen from the eye per lux of the sun's and of the moon's light
// (`sky.wgsl`'s `cs_sky`; `sky_view_uv` lays the directions out).
@group(0) @binding(20) var sky_sun_table: texture_2d<f32>;
@group(0) @binding(21) var sky_moon_table: texture_2d<f32>;

const PI: f32 = 3.14159265;

// The distance along a ray from the planet's middle's frame (`r` from
// the middle, `mu` the cosine to the zenith) to the sphere of `radius`,
// going out; negative where it is not met.
fn to_sphere(r: f32, mu: f32, radius: f32) -> f32 {
    let d = r * r * (mu * mu - 1.0) + radius * radius;
    if d < 0.0 {
        return -1.0;
    }
    return -r * mu + sqrt(d);
}

// Whether a ray from `r` with cosine `mu` meets the ground.
fn meets_ground(r: f32, mu: f32, ground: f32) -> bool {
    return mu < 0.0 && r * r * (mu * mu - 1.0) + ground * ground >= 0.0;
}

fn to_ground(r: f32, mu: f32, ground: f32) -> f32 {
    return -r * mu - sqrt(max(r * r * (mu * mu - 1.0) + ground * ground, 0.0));
}

// What the air is made of at `height` km above the ground: Rayleigh, Mie
// and ozone densities.
fn densities(height: f32) -> vec3<f32> {
    let rayleigh = exp(-height / air.rayleigh.w);
    let mie = exp(-height / air.mie_scattering.w);
    var ozone = air.ozone_layers.x + air.ozone_layers.y * height;
    if height >= air.ozone.w {
        ozone = air.ozone_layers.z + air.ozone_layers.w * height;
    }
    return vec3<f32>(rayleigh, mie, clamp(ozone, 0.0, 1.0));
}

fn extinction(d: vec3<f32>) -> vec3<f32> {
    return air.rayleigh.rgb * d.x + (air.mie_scattering.rgb + air.mie_absorption.rgb) * d.y + air.ozone.rgb * d.z;
}

// ---- The transmittance table (Bruneton's parameterisation) ----

// The table's coordinates of a point at `r` looking with cosine `mu`.
fn transmittance_uv(r: f32, mu: f32) -> vec2<f32> {
    let ground = air.planet.x;
    let top = air.planet.y;
    let h = sqrt(top * top - ground * ground);
    let rho = sqrt(max(r * r - ground * ground, 0.0));
    let d = max(to_sphere(r, mu, top), 0.0);
    let d_min = top - r;
    let d_max = rho + h;
    return vec2<f32>((d - d_min) / max(d_max - d_min, 1e-4), rho / h);
}

// The point and cosine of the table's coordinates `uv`.
fn transmittance_point(uv: vec2<f32>) -> vec2<f32> {
    let ground = air.planet.x;
    let top = air.planet.y;
    let h = sqrt(top * top - ground * ground);
    let rho = h * uv.y;
    let r = sqrt(rho * rho + ground * ground);
    let d_min = top - r;
    let d_max = rho + h;
    let d = d_min + uv.x * (d_max - d_min);
    var mu = 1.0;
    if d > 0.0 {
        mu = clamp((h * h - rho * rho - d * d) / (2.0 * r * d), -1.0, 1.0);
    }
    return vec2<f32>(r, mu);
}

// ---- Phase functions ----

fn rayleigh_phase(c: f32) -> f32 {
    return 3.0 / (16.0 * PI) * (1.0 + c * c);
}

// Cornette and Shanks' form of the Mie phase.
fn mie_phase(c: f32, g: f32) -> f32 {
    let g2 = g * g;
    let k = 3.0 / (8.0 * PI) * (1.0 - g2) / (2.0 + g2);
    return k * (1.0 + c * c) / pow(max(1.0 + g2 - 2.0 * g * c, 1e-4), 1.5);
}

// Henyey and Greenstein's phase (the fog's haze).
fn hg_phase(c: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * c, 1e-4), 1.5));
}

// ---- The sky seen from the eye (the title's sky-view tables) ----

// The tables' size: across, the bearing from the light; down, from the
// zenith to the horizon (the title's tables hold the upper half only).
const SKY_VIEW_SIZE: vec2<f32> = vec2<f32>(192.0, 108.0);

// The lowest the title's tables let a point be above the ground (km).
const LOWEST_HEIGHT: f32 = 0.05;

// The eye's place from the planet's middle (km), at least half a metre
// above the ground, as the title's composite takes it.
fn eye_radius() -> f32 {
    return air.planet.x + max(air.planet.z, 0.0005);
}

// The angle from the zenith to the horizon seen from `r`.
fn zenith_to_horizon(r: f32) -> f32 {
    return PI - acos(clamp(sqrt(max(r * r - air.planet.x * air.planet.x, 0.0)) / r, -1.0, 1.0));
}

// The tables' down coordinate of a direction `view_zenith` radians from
// the zenith seen from `r`: squeezed toward the horizon, where the sky
// changes most.
fn sky_view_v(view_zenith: f32, r: f32) -> f32 {
    return 1.0 - sqrt(max(1.0 - view_zenith / zenith_to_horizon(r), 0.0));
}

// The tables' across coordinate of world direction `d` (z up) for a
// light toward `l`: the cosine of the bearing between them, as the
// square root of a half less half of it.
fn sky_view_u(d: vec3<f32>, l: vec3<f32>) -> f32 {
    let horizontal = vec2<f32>(d.x, d.y);
    let length_flat = length(horizontal);
    // Straight up or down every bearing is the same: the light's own.
    let forward = select(vec2<f32>(l.x, l.y), horizontal, length_flat > 1e-5);
    let side = vec2<f32>(-forward.y, forward.x);
    let along = dot(l.xy, forward);
    let across = dot(l.xy, side);
    let cosine = along * inverseSqrt(max(along * along + across * across, 1e-12));
    return sqrt(clamp(0.5 - 0.5 * cosine, 0.0, 1.0));
}

// A table read the title's way: a cubic B-spline from four bilinear taps.
fn sky_view_read(table: texture_2d<f32>, uv: vec2<f32>) -> vec3<f32> {
    let t = uv * SKY_VIEW_SIZE - 0.5;
    let i = floor(t);
    var f = t - i;
    f.y = min(f.y, 0.99999994);
    let w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    let w1 = (3.0 * f * f * f - 6.0 * f * f + 4.0) / 6.0;
    let w3 = f * f * f / 6.0;
    let g0 = w0 + w1;
    let g1 = 1.0 - g0;
    let p0 = (i - 0.5 + w1 / g0) / SKY_VIEW_SIZE;
    let p1 = (i + 1.5 + w3 / g1) / SKY_VIEW_SIZE;
    let a = textureSampleLevel(table, table_sampler, vec2<f32>(p0.x, p0.y), 0.0).rgb;
    let b = textureSampleLevel(table, table_sampler, vec2<f32>(p1.x, p0.y), 0.0).rgb;
    let c = textureSampleLevel(table, table_sampler, vec2<f32>(p0.x, p1.y), 0.0).rgb;
    let d = textureSampleLevel(table, table_sampler, vec2<f32>(p1.x, p1.y), 0.0).rgb;
    return g0.y * (g0.x * a + g1.x * b) + g1.y * (g0.x * c + g1.x * d);
}

// The sky toward world direction `d` from the eye (cd/m²): the sun-lit
// table times the sun's light and the sky's tint, the moon-lit one times
// the moon's, by the sky's intensity (the title's `CS_SkyMain`); none
// where the view meets the ground (the title draws the ground there).
fn sky_radiance(d: vec3<f32>) -> vec3<f32> {
    let r = eye_radius();
    if meets_ground(r, d.z, air.planet.x) {
        return vec3<f32>(0.0);
    }
    let v = sky_view_v(acos(clamp(d.z, -1.0, 1.0)), r);
    let sun = sky_view_read(sky_sun_table, vec2<f32>(sky_view_u(d, air.sun.xyz), v));
    let moon = sky_view_read(sky_moon_table, vec2<f32>(sky_view_u(d, air.moon.xyz), v));
    let lit = max(air.sun_light.rgb * air.sky_tint.rgb * sun, vec3<f32>(0.0)) + max(air.moon_light.rgb * moon, vec3<f32>(0.0));
    return air.sun_light.w * lit;
}

// ---- Light through the air ----

// The share of light reaching `r` from the top along cosine `mu`, as the
// table holds it (the title's sky reads it so, the planet's shadow apart).
fn transmittance_table_at(r: f32, mu: f32) -> vec3<f32> {
    return textureSampleLevel(transmittance_table, table_sampler, transmittance_uv(r, mu), 0.0).rgb;
}

// The share of light reaching `r` from the top along cosine `mu` (none
// from below the horizon).
fn transmittance(r: f32, mu: f32) -> vec3<f32> {
    if meets_ground(r, mu, air.planet.x) {
        return vec3<f32>(0.0);
    }
    return transmittance_table_at(r, mu);
}

// The multiple-scattering table's coordinates of a light at cosine
// `mu_light` to the zenith at `height` km (the title's: each mapped onto
// the texels' middles).
fn multiscatter_uv(mu_light: f32, height: f32) -> vec2<f32> {
    let u = (clamp(mu_light * 0.5 + 0.5, 0.0, 1.0) + 1.0 / 64.0) * 32.0 / 33.0;
    let v = clamp((clamp(height / (air.planet.y - air.planet.x), 0.0, 1.0) + 1.0 / 64.0) * 32.0 / 33.0, 0.0, 1.0);
    return vec2<f32>(u, v);
}

// The light scattered more than once at `r`, per lux of a light at
// cosine `mu_light` to the zenith, with the title's second sample taken
// as if the light stood higher (its weight and its shift along the table
// from `sky_look`).
fn multiscatter(r: f32, mu_light: f32) -> vec3<f32> {
    let uv = multiscatter_uv(mu_light, max(r - air.planet.x, 0.0));
    let once = textureSampleLevel(multiscatter_table, table_sampler, uv, 0.0).rgb;
    let shifted = vec2<f32>(clamp(uv.x + air.sky_look.y, 0.0, 1.0), uv.y);
    return once + air.sky_look.x * textureSampleLevel(multiscatter_table, table_sampler, shifted, 0.0).rgb;
}

// What a ray gathers: the light scattered toward its start, and the
// share of what lies behind that comes through.
struct Gathered {
    light: vec3<f32>,
    through: vec3<f32>,
}

// The light of one source (direction `l`, light above the air `e`)
// scattered toward `-view` at `p` (km from the planet's middle), per km.
fn scattered_at(p: vec3<f32>, view: vec3<f32>, l: vec3<f32>, e: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    let r = length(p);
    let mu_light = dot(p / r, l);
    let c = dot(view, l);
    let rayleigh = air.rayleigh.rgb * d.x;
    let mie = air.mie_scattering.rgb * d.y;
    let single = transmittance(r, mu_light) * (rayleigh * rayleigh_phase(c) + mie * mie_phase(c, air.mie_absorption.w));
    let multiple = multiscatter(r, mu_light) * (rayleigh + mie) * air.planet.w;
    return e * (single + multiple);
}

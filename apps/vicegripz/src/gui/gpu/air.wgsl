// The air the sky is made from, shared by the sky's tables (`sky.wgsl`),
// the light of a frame's atmosphere (`atmosphere.wgsl`), the exposure
// (`exposure.wgsl`) and the tone curve (`grade.wgsl`): a physically
// based atmosphere of the usual model (Bruneton's tables, Hillaire's
// multiple scattering), with the coefficients of the title's timecycle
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
    // xyz toward the sun, w its disc's angular radius.
    sun: vec4<f32>,
    // rgb the sun's light above the air (lux), w the sky's scale.
    sun_light: vec4<f32>,
    // xyz toward the moon, w the haze toward far things' scale.
    moon: vec4<f32>,
    // rgb the moon's light above the air, w a sky glow at night (cd/m²).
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
    // water quads are drawn (else the flat sea at `fog_direct.w`).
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
}

@group(0) @binding(0) var<uniform> air: Air;
// The share of light coming through the air to a point (`transmittance_uv`).
@group(0) @binding(1) var transmittance_table: texture_2d<f32>;
// The light scattered more than once, per lux of the light, by height and
// the light's cosine to the zenith.
@group(0) @binding(2) var multiscatter_table: texture_2d<f32>;
@group(0) @binding(3) var table_sampler: sampler;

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
    return vec3<f32>(rayleigh, mie, max(ozone, 0.0));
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

// ---- Bilinear reads of a table of 32-bit floats (not filterable) ----

fn bilinear(table: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(table));
    let p = clamp(uv * size - 0.5, vec2<f32>(0.0), size - 1.0);
    let base = vec2<i32>(floor(p));
    let f = p - floor(p);
    let top = vec2<i32>(size) - 1;
    let a = textureLoad(table, base, 0);
    let b = textureLoad(table, min(base + vec2<i32>(1, 0), top), 0);
    let c = textureLoad(table, min(base + vec2<i32>(0, 1), top), 0);
    let d = textureLoad(table, min(base + vec2<i32>(1, 1), top), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// ---- The sky as seen from the eye (its table's mapping) ----

// The angle the horizon lies below level at `r`.
fn horizon_dip(r: f32) -> f32 {
    return acos(clamp(sqrt(max(r * r - air.planet.x * air.planet.x, 0.0)) / r, -1.0, 1.0));
}

// The sky table's coordinates of world direction `d` (z up) seen from
// `r`: across, the direction's bearing; down, its height above the
// horizon, squeezed toward the horizon where the sky changes most.
fn sky_uv(d: vec3<f32>, r: f32) -> vec2<f32> {
    let bearing = atan2(d.y, d.x);
    let u = fract(bearing / (2.0 * PI) + 1.0);
    let dip = horizon_dip(r);
    let elevation = asin(clamp(d.z, -1.0, 1.0)) + dip;
    var v: f32;
    if elevation >= 0.0 {
        v = 0.5 - 0.5 * sqrt(elevation / (0.5 * PI + dip));
    } else {
        v = 0.5 + 0.5 * sqrt(-elevation / (0.5 * PI - dip));
    }
    return vec2<f32>(u, clamp(v, 0.0, 1.0));
}

// The direction of the sky table's coordinates `uv` seen from `r`.
fn sky_direction(uv: vec2<f32>, r: f32) -> vec3<f32> {
    let dip = horizon_dip(r);
    var elevation: f32;
    if uv.y < 0.5 {
        let t = 1.0 - 2.0 * uv.y;
        elevation = t * t * (0.5 * PI + dip) - dip;
    } else {
        let t = 2.0 * uv.y - 1.0;
        elevation = -t * t * (0.5 * PI - dip) - dip;
    }
    let bearing = uv.x * 2.0 * PI;
    let c = cos(elevation);
    return vec3<f32>(c * cos(bearing), c * sin(bearing), sin(elevation));
}

// ---- Light through the air ----

// The share of light reaching `r` from the top along cosine `mu` (none
// from below the horizon).
fn transmittance(r: f32, mu: f32) -> vec3<f32> {
    if meets_ground(r, mu, air.planet.x) {
        return vec3<f32>(0.0);
    }
    return textureSampleLevel(transmittance_table, table_sampler, transmittance_uv(r, mu), 0.0).rgb;
}

// The light scattered more than once at `r`, per lux of a light at
// cosine `mu_light` to the zenith.
fn multiscatter(r: f32, mu_light: f32) -> vec3<f32> {
    let height = (r - air.planet.x) / (air.planet.y - air.planet.x);
    let uv = vec2<f32>(mu_light * 0.5 + 0.5, clamp(height, 0.0, 1.0));
    return textureSampleLevel(multiscatter_table, table_sampler, uv, 0.0).rgb;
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

// The sun's and the moon's light gathered along `distance` km of the ray
// from `origin` (km from the planet's middle) along `view`, in `steps`
// steps (closer near the start).
fn gather(origin: vec3<f32>, view: vec3<f32>, distance: f32, steps: u32) -> Gathered {
    var out: Gathered;
    out.light = vec3<f32>(0.0);
    out.through = vec3<f32>(1.0);
    var last = 0.0;
    for (var i = 0u; i < steps; i++) {
        let s = (f32(i) + 1.0) / f32(steps);
        let t = distance * s * s;
        let dt = t - last;
        let p = origin + view * (last + 0.5 * dt);
        last = t;
        let d = densities(max(length(p) - air.planet.x, 0.0));
        let sigma = max(extinction(d), vec3<f32>(1e-7));
        var source = scattered_at(p, view, air.sun.xyz, air.sun_light.rgb, d);
        source += scattered_at(p, view, air.moon.xyz, air.moon_light.rgb, d);
        let step_through = exp(-sigma * dt);
        out.light += out.through * (source - source * step_through) / sigma;
        out.through *= step_through;
    }
    return out;
}

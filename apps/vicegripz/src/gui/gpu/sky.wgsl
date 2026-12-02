// The sky's tables, made on the GPU from the air of `air.wgsl` (which
// comes before this file) the way the title's `sky_scattering` programs
// make theirs: the share of light through the air from any height and
// angle (`CS_Transmittance`), the light scattered more than once
// (`CS_MultipleScattering`), the sky seen from the eye lit by the sun and
// by the moon (`CS_SkyView`), and, the viewer's own, that sky with the lit
// ground under it for the light on surfaces (`ibl.wgsl`).

@group(0) @binding(4) var transmittance_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var multiscatter_out: texture_storage_2d<rgba16float, write>;
// The sky seen from the eye per lux of the sun's light and of the moon's.
@group(0) @binding(6) var sky_sun_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var sky_moon_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var surroundings_out: texture_storage_2d<rgba16float, write>;

// The ground's reflectance under the sky for the light on surfaces (the
// title's tables have no ground in them).
const GROUND_ALBEDO: f32 = 0.3;
// Steps of the title's marches: through the air to its top, toward each
// direction for the light scattered more than once (fewer once the sun
// is down), along each direction of the sky seen from the eye.
const TRANSMITTANCE_STEPS: u32 = 32u;
const MULTISCATTER_STEPS_DAY: u32 = 20u;
const MULTISCATTER_STEPS_NIGHT: u32 = 6u;
const SKY_VIEW_STEPS: u32 = 24u;

fn inside(id: vec3<u32>, size: vec2<u32>) -> bool {
    return id.x < size.x && id.y < size.y;
}

// The distance along a ray from `origin` along unit `d` to the sphere of
// `radius` about the planet's middle: the nearest meeting ahead, 0 when
// only the far side lies ahead of a start inside, -1 for none (the
// title's nearest meeting of a ray and a sphere).
fn sphere_nearest(origin: vec3<f32>, d: vec3<f32>, radius: f32) -> f32 {
    let b = 2.0 * dot(origin, d);
    let c = dot(origin, origin) - radius * radius;
    let disc = b * b - 4.0 * c;
    if disc < 0.0 {
        return -1.0;
    }
    let t0 = (-b - sqrt(disc)) * 0.5;
    let t1 = (-b + sqrt(disc)) * 0.5;
    if t0 < 0.0 && t1 < 0.0 {
        return -1.0;
    }
    if t0 < 0.0 {
        return max(0.0, t1);
    }
    if t1 < 0.0 {
        return max(0.0, t0);
    }
    return max(0.0, min(t0, t1));
}

// How far a ray from `origin` along `d` goes through the air: to the
// ground if it meets it, else to the top (at most 1,000,000 km).
fn length_through(origin: vec3<f32>, d: vec3<f32>) -> f32 {
    let to_ground = sphere_nearest(origin, d, air.planet.x);
    let to_top = sphere_nearest(origin, d, air.planet.y);
    var t = max(0.0, to_top);
    if to_ground > 0.0 {
        t = select(0.0, min(to_top, to_ground), to_top > 0.0);
    }
    return min(t, 1e6);
}

// A radius held at least the title's lowest height above the ground.
fn above_ground(r: f32) -> f32 {
    if r <= air.planet.x + LOWEST_HEIGHT {
        return air.planet.x + clamp(r - air.planet.x, LOWEST_HEIGHT, air.planet.y - air.planet.x);
    }
    return r;
}

fn scattering(d: vec3<f32>) -> vec3<f32> {
    return air.rayleigh.rgb * d.x + air.mie_scattering.rgb * d.y;
}

// The title's transmittance table: texel corners (no half texel) mapped
// to the point and the cosine, 32 steps at the steps' middles, the first
// step counting half (`t` less the step before).
@compute @workgroup_size(8, 8, 1)
fn cs_transmittance(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(transmittance_out);
    if !inside(id, size) {
        return;
    }
    let point = transmittance_point(vec2<f32>(id.xy) / vec2<f32>(size));
    let mu = point.y;
    let r = above_ground(point.x);
    let d = vec3<f32>(0.0, sqrt(max(1.0 - mu * mu, 0.0)), mu);
    let distance = length_through(vec3<f32>(0.0, 0.0, r), d);
    var depth = vec3<f32>(0.0);
    if distance > 0.0 {
        let dt = distance / f32(TRANSMITTANCE_STEPS);
        var last = 0.0;
        for (var i = 0u; i < TRANSMITTANCE_STEPS; i++) {
            let t = (f32(i) + 0.5) * dt;
            let height = length(vec2<f32>(t * d.y, r + t * mu)) - air.planet.x;
            depth += extinction(densities(height)) * (t - last);
            last = t;
        }
    }
    textureStore(transmittance_out, id.xy, vec4<f32>(exp(-depth), 1.0));
}

// The `k`th of the title's 64 directions for the light scattered more than
// once: an 8 by 8 grid even in bearing and in angle from the zenith.
fn grid_direction(k: u32) -> vec3<f32> {
    let bearing = 2.0 * PI * (f32(k / 8u) + 0.5) / 8.0;
    let polar = PI * (f32(k % 8u) + 0.5) / 8.0;
    return vec3<f32>(cos(bearing) * sin(polar), sin(bearing) * sin(polar), cos(polar));
}

// What one direction gathers for the light scattered more than once: the
// light scattered twice toward the point and the share scattered once
// more, per channel.
struct Twice {
    light: vec3<f32>,
    once_more: vec3<f32>,
}

fn gather_twice(origin: vec3<f32>, view: vec3<f32>, sun: vec3<f32>, steps: u32) -> Twice {
    var out: Twice;
    out.light = vec3<f32>(0.0);
    out.once_more = vec3<f32>(0.0);
    let distance = length_through(origin, view);
    if distance <= 0.0 {
        return out;
    }
    var through = vec3<f32>(1.0);
    var last = 0.0;
    for (var s = 0u; s < steps; s++) {
        let t = distance * (f32(s) + 0.5) / f32(steps);
        let segment = t - last;
        last = t;
        let p = origin + view * t;
        let r = length(p);
        let d = densities(r - air.planet.x);
        let sigma = max(extinction(d), vec3<f32>(1e-7));
        let scattered = scattering(d);
        let step_through = exp(-sigma * segment);
        // The planet's shadow: no light where the way to the sun meets it.
        let lit = select(1.0, 0.0, sphere_nearest(p, sun, air.planet.x) > 0.0);
        let source = lit * transmittance_table_at(r, dot(p / r, sun)) * scattered / (4.0 * PI);
        out.light += through * (source - source * step_through) / sigma;
        out.once_more += through * (scattered - scattered * step_through) / sigma;
        through *= step_through;
    }
    return out;
}

// The title's multiple-scattering table: 32 by 32, the sun's cosine across
// and the height down, the mean of 64 directions' light scattered twice
// over one less the share scattered once more (no ground in it).
@compute @workgroup_size(8, 8, 1)
fn cs_multiscatter(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(multiscatter_out);
    if !inside(id, size) {
        return;
    }
    let last_texel = vec2<f32>(size) - 1.0;
    let cos_sun = 2.0 * f32(id.x) / last_texel.x - 1.0;
    let share = clamp(f32(id.y) / last_texel.y + 0.01, 0.0, 1.0);
    let r = above_ground(air.planet.x + share * (air.planet.y - 0.01 - air.planet.x));
    let sun = vec3<f32>(0.0, sqrt(clamp(1.0 - cos_sun * cos_sun, 0.0, 1.0)), cos_sun);
    let origin = vec3<f32>(0.0, 0.0, r);
    let steps = select(MULTISCATTER_STEPS_NIGHT, MULTISCATTER_STEPS_DAY, cos_sun > 0.0);
    var light = vec3<f32>(0.0);
    var once_more = vec3<f32>(0.0);
    for (var k = 0u; k < 64u; k++) {
        let gathered = gather_twice(origin, grid_direction(k), sun, steps);
        light += gathered.light;
        once_more += gathered.once_more;
    }
    light /= 64.0;
    once_more /= 64.0;
    textureStore(multiscatter_out, id.xy, vec4<f32>(light / max(vec3<f32>(1.0) - once_more, vec3<f32>(1e-3)), 1.0));
}

// The moon's sample of the light scattered more than once, as the
// title's sky-view program takes it: one sample, its height mapped onto
// the texels' middles twice over (so it is read a little off the sun's).
fn multiscatter_moon(mu_light: f32, height: f32) -> vec3<f32> {
    let u = clamp((clamp(mu_light * 0.5 + 0.5, 0.0, 1.0) + 1.0 / 64.0) * 32.0 / 33.0, 0.0, 1.0);
    let v = clamp((clamp(height / (air.planet.y - air.planet.x), 0.0, 1.0) + 1.0 / 64.0) * (32.0 / 33.0) * (32.0 / 33.0) + 1.0 / 66.0, 0.0, 1.0);
    return textureSampleLevel(multiscatter_table, table_sampler, vec2<f32>(u, v), 0.0).rgb;
}

// The planet's shadow on the air as the title's sky casts it: a cylinder
// behind the planet with an edge a kilometre wide, starting a kilometre
// inside the ground's radius.
fn earth_shadow(p: vec3<f32>, l: vec3<f32>) -> f32 {
    let along = dot(p, l);
    return max(select(0.0, 1.0, along > 0.0), clamp(1.0 - air.planet.x + length(p - along * l), 0.0, 1.0));
}

// A world light direction in the sky table's own frame: the light in the
// plane of x and z at its height above the eye's horizon.
fn table_light(l: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(sqrt(max(1.0 - l.z * l.z, 0.0)), 0.0, l.z);
}

// The sums of the sky's march, kept apart until their phases are
// applied at the end (the view and the lights do not change along it).
struct SkySums {
    multiple_sun: vec3<f32>,
    multiple_moon: vec3<f32>,
    rayleigh_sun: vec3<f32>,
    mie_sun: vec3<f32>,
    rayleigh_moon: vec3<f32>,
    mie_moon: vec3<f32>,
}

// One step of the sky's march at `p` (km) with `k` the light the step
// lets through to the eye per unit of what it scatters.
fn sky_step(sums: ptr<function, SkySums>, p: vec3<f32>, k: vec3<f32>, d: vec3<f32>, sun: vec3<f32>, moon: vec3<f32>) {
    let r = length(p);
    let up = p / r;
    let rayleigh = air.rayleigh.rgb * d.x;
    let mie = air.mie_scattering.rgb * d.y;
    let to_sun = transmittance_table_at(r, dot(up, sun)) * earth_shadow(p, sun);
    let to_moon = transmittance_table_at(r, dot(up, moon)) * earth_shadow(p, moon);
    (*sums).multiple_sun += k * air.planet.w * multiscatter(r, dot(up, sun)) * (rayleigh + mie);
    (*sums).multiple_moon += k * air.planet.w * multiscatter_moon(dot(up, moon), max(0.0, r - air.planet.x)) * (rayleigh + mie);
    (*sums).rayleigh_sun += k * to_sun * rayleigh;
    (*sums).mie_sun += k * to_sun * mie;
    (*sums).rayleigh_moon += k * to_moon * rayleigh;
    (*sums).mie_moon += k * to_moon * mie;
}

// The title's sky seen from the eye: 192 by 108, across the cosine of the
// bearing from the light (one less twice the square), down from the
// zenith to the horizon (squeezed toward it), 24 steps, the light
// scattered more than once and once by Rayleigh and by Mie gathered
// apart and their phases applied at the end; one table lit by the sun,
// one by the moon, per lux of each.
@compute @workgroup_size(8, 8, 1)
fn cs_sky(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(sky_sun_out);
    if !inside(id, size) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    let light_view_cos = 1.0 - 2.0 * uv.x * uv.x;
    let r_eye = eye_radius();
    let view_zenith = zenith_to_horizon(r_eye) * (1.0 - (1.0 - uv.y) * (1.0 - uv.y));
    let cz = cos(view_zenith);
    let sz = sqrt(max(1.0 - cz * cz, 0.0));
    let view = vec3<f32>(light_view_cos * sz, sqrt(max(1.0 - light_view_cos * light_view_cos, 0.0)) * sz, cz);
    let sun = table_light(air.sun.xyz);
    let moon = table_light(air.moon.xyz);
    let origin = vec3<f32>(0.0, 0.0, r_eye);
    let dt = length_through(origin, view) / f32(SKY_VIEW_STEPS);
    var sums = SkySums(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0));
    var through = vec3<f32>(1.0);
    var last = 0.0;
    for (var i = 0u; i < SKY_VIEW_STEPS; i++) {
        let t = (f32(i) + 0.5) * dt;
        let segment = t - last;
        last = t;
        var p = origin + view * t;
        let height = clamp(length(p) - air.planet.x, LOWEST_HEIGHT, air.planet.y - air.planet.x);
        if length(p) <= air.planet.x + LOWEST_HEIGHT {
            p = (air.planet.x + height) * normalize(p);
        }
        let d = densities(height);
        let sigma = max(extinction(d), vec3<f32>(1e-7));
        let step_through = exp(-sigma * segment);
        sky_step(&sums, p, through * (vec3<f32>(1.0) - step_through) / sigma, d, sun, moon);
        through *= step_through;
    }
    let g = air.mie_absorption.w;
    let c_sun = dot(view, sun);
    let c_moon = dot(view, moon);
    let lit_sun = sums.multiple_sun + rayleigh_phase(c_sun) * sums.rayleigh_sun + mie_phase(c_sun, g) * sums.mie_sun;
    let lit_moon = sums.multiple_moon + rayleigh_phase(c_moon) * sums.rayleigh_moon + mie_phase(c_moon, g) * sums.mie_moon;
    textureStore(sky_sun_out, id.xy, vec4<f32>(lit_sun, 1.0));
    textureStore(sky_moon_out, id.xy, vec4<f32>(lit_moon, 1.0));
}

// Directions spread evenly over the sphere (a Fibonacci lattice).
fn sphere_direction(i: u32, n: u32) -> vec3<f32> {
    let z = 1.0 - (2.0 * f32(i) + 1.0) / f32(n);
    let phi = f32(i) * 2.39996323;
    let s = sqrt(max(1.0 - z * z, 0.0));
    return vec3<f32>(s * cos(phi), s * sin(phi), z);
}

// The light reaching level ground from the sun and the moon (lux).
fn direct_on_ground(r: f32) -> vec3<f32> {
    let sun = air.sun_light.rgb * transmittance(r, air.sun.z) * max(air.sun.z, 0.0);
    let moon = air.moon_light.rgb * transmittance(r, air.moon.z) * max(air.moon.z, 0.0);
    return (sun + moon) * air.direct_tint.rgb;
}

// The sky's light on level ground (lux).
fn sky_on_ground() -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let n = 32u;
    for (var k = 0u; k < n; k++) {
        var d = sphere_direction(k, 2u * n);
        d.z = abs(d.z);
        sum += sky_radiance(d) * d.z;
    }
    // The mean of L cos over the upper hemisphere times its 2 pi.
    return sum / f32(n) * 2.0 * PI;
}

// The surroundings for the light on surfaces, as a latitude-longitude
// table: the title's sky above the horizon with the air's even glow, the
// lit ground below it (its light bounced up, by the timecycle's bounce;
// the viewer's own), all times the timecycle's sky light on surfaces
// (`air.ambient`).
@compute @workgroup_size(8, 8, 1)
fn cs_surroundings(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(surroundings_out);
    if !inside(id, size) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    let bearing = uv.x * 2.0 * PI;
    let elevation = (0.5 - uv.y) * PI;
    let d = vec3<f32>(cos(elevation) * cos(bearing), cos(elevation) * sin(bearing), sin(elevation));
    var c = sky_radiance(d) + air.air_glow_base.rgb;
    if d.z < 0.0 {
        // The ground, lit by the sun, the moon and the sky, faded in over
        // the first degrees below the horizon.
        let ground = (direct_on_ground(eye_radius()) + sky_on_ground()) * GROUND_ALBEDO / PI * air.ambient.w;
        c = mix(c, ground, smoothstep(0.0, -0.05, d.z));
    }
    textureStore(surroundings_out, id.xy, vec4<f32>(min(c * air.ambient.rgb, vec3<f32>(60000.0)), 1.0));
}

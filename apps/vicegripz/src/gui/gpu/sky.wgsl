// The sky's tables, made on the GPU from the air of `air.wgsl` (which
// comes before this file): the share of light through the air from any
// height and angle, the light scattered more than once (Hillaire's
// approximation), the sky as seen from the eye, and that sky with the
// lit ground under it for the light on surfaces (`ibl.wgsl`).

@group(0) @binding(4) var transmittance_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var multiscatter_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var sky_out: texture_storage_2d<rgba32float, write>;
// The sky seen from the eye, for the light on surfaces.
@group(0) @binding(7) var sky_table: texture_2d<f32>;
@group(0) @binding(8) var surroundings_out: texture_storage_2d<rgba16float, write>;

// The ground's reflectance under the sky (light bounced up into the
// shadows, and into the light scattered more than once).
const GROUND_ALBEDO: f32 = 0.3;

fn inside(id: vec3<u32>, size: vec2<u32>) -> bool {
    return id.x < size.x && id.y < size.y;
}

@compute @workgroup_size(8, 8, 1)
fn cs_transmittance(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(transmittance_out);
    if !inside(id, size) {
        return;
    }
    let point = transmittance_point((vec2<f32>(id.xy) + 0.5) / vec2<f32>(size));
    let r = point.x;
    let mu = point.y;
    let length_to_top = max(to_sphere(r, mu, air.planet.y), 0.0);
    let steps = 40u;
    let dt = length_to_top / f32(steps);
    var depth = vec3<f32>(0.0);
    for (var i = 0u; i < steps; i++) {
        let t = (f32(i) + 0.5) * dt;
        let at = sqrt(r * r + t * t + 2.0 * r * t * mu) - air.planet.x;
        depth += extinction(densities(max(at, 0.0))) * dt;
    }
    textureStore(transmittance_out, id.xy, vec4<f32>(exp(-depth), 1.0));
}

// Directions spread evenly over the sphere (a Fibonacci lattice).
fn sphere_direction(i: u32, n: u32) -> vec3<f32> {
    let z = 1.0 - (2.0 * f32(i) + 1.0) / f32(n);
    let phi = f32(i) * 2.39996323;
    let s = sqrt(max(1.0 - z * z, 0.0));
    return vec3<f32>(s * cos(phi), s * sin(phi), z);
}

// The light scattered twice toward a point, and the share of light
// scattered once more at it, over the sphere: the light scattered any
// number of times is the first over one less the second.
@compute @workgroup_size(8, 8, 1)
fn cs_multiscatter(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(multiscatter_out);
    if !inside(id, size) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    let mu_light = uv.x * 2.0 - 1.0;
    let r = air.planet.x + uv.y * (air.planet.y - air.planet.x) + 0.001;
    let l = vec3<f32>(sqrt(max(1.0 - mu_light * mu_light, 0.0)), 0.0, mu_light);
    let origin = vec3<f32>(0.0, 0.0, r);
    let directions = 64u;
    let steps = 20u;
    var second = vec3<f32>(0.0);
    var once_more = vec3<f32>(0.0);
    for (var k = 0u; k < directions; k++) {
        let view = sphere_direction(k, directions);
        let ground = meets_ground(r, view.z, air.planet.x);
        var distance = to_sphere(r, view.z, air.planet.y);
        if ground {
            distance = to_ground(r, view.z, air.planet.x);
        }
        let dt = distance / f32(steps);
        var through = vec3<f32>(1.0);
        for (var i = 0u; i < steps; i++) {
            let p = origin + view * ((f32(i) + 0.5) * dt);
            let pr = length(p);
            let d = densities(max(pr - air.planet.x, 0.0));
            let scattering = air.rayleigh.rgb * d.x + air.mie_scattering.rgb * d.y;
            let sigma = max(extinction(d), vec3<f32>(1e-7));
            let step_through = exp(-sigma * dt);
            let lit = transmittance(pr, dot(p / pr, l)) * scattering / (4.0 * PI);
            second += through * (lit - lit * step_through) / sigma;
            once_more += through * (scattering - scattering * step_through) / sigma;
            through *= step_through;
        }
        if ground {
            // The ground lit by the light, seen through the air.
            let at = origin + view * distance;
            let n = normalize(at);
            second += through * transmittance(air.planet.x, dot(n, l)) * max(dot(n, l), 0.0) * GROUND_ALBEDO / PI;
        }
    }
    second /= f32(directions);
    once_more /= f32(directions);
    textureStore(multiscatter_out, id.xy, vec4<f32>(second / max(vec3<f32>(1.0) - once_more, vec3<f32>(1e-3)), 1.0));
}

// The eye's place from the planet's middle (km).
fn eye_radius() -> f32 {
    return air.planet.x + max(air.planet.z, 0.005);
}

// The sky about the eye: what each direction gathers through the air up
// to the top or the ground (`sky_uv` lays the directions out).
@compute @workgroup_size(8, 8, 1)
fn cs_sky(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(sky_out);
    if !inside(id, size) {
        return;
    }
    let r = eye_radius();
    let view = sky_direction((vec2<f32>(id.xy) + 0.5) / vec2<f32>(size), r);
    var distance = to_sphere(r, view.z, air.planet.y);
    if meets_ground(r, view.z, air.planet.x) {
        distance = to_ground(r, view.z, air.planet.x);
    }
    let gathered = gather(vec3<f32>(0.0, 0.0, r), view, distance, 32u);
    textureStore(sky_out, id.xy, vec4<f32>(gathered.light * air.sun_light.w, 1.0));
}

// The light reaching level ground from the sun and the moon (lux).
fn direct_on_ground(r: f32) -> vec3<f32> {
    let sun = air.sun_light.rgb * transmittance(r, air.sun.z) * max(air.sun.z, 0.0);
    let moon = air.moon_light.rgb * transmittance(r, air.moon.z) * max(air.moon.z, 0.0);
    return (sun + moon) * air.direct_tint.rgb;
}

// The sky's light on level ground, from the sky table (lux).
fn sky_on_ground() -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let n = 32u;
    for (var k = 0u; k < n; k++) {
        var d = sphere_direction(k, 2u * n);
        d.z = abs(d.z);
        sum += bilinear(sky_table, sky_uv(d, eye_radius())).rgb * d.z;
    }
    // The mean of L cos over the upper hemisphere times its 2 pi.
    return sum / f32(n) * 2.0 * PI;
}

// The surroundings for the light on surfaces, as a latitude-longitude
// table: the sky above the horizon, the lit ground below it (its light
// bounced up, by the timecycle's bounce), all times the timecycle's sky
// light on surfaces (`air.ambient`).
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
    let r = eye_radius();
    var c = bilinear(sky_table, sky_uv(d, r)).rgb;
    if d.z < 0.0 {
        // The ground, lit by the sun, the moon and the sky, faded in over
        // the first degrees below the horizon.
        let ground = (direct_on_ground(r) + sky_on_ground()) * GROUND_ALBEDO / PI * air.ambient.w;
        c = mix(c, ground, smoothstep(0.0, -0.05, d.z));
    }
    textureStore(surroundings_out, id.xy, vec4<f32>(min(c * air.ambient.rgb, vec3<f32>(60000.0)), 1.0));
}

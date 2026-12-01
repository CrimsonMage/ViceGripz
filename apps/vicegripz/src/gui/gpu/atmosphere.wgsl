// A frame's atmosphere, after its colour pass (`air.wgsl` comes before
// this file): for each pixel, the fog near the ground and the haze of the
// air between the eye and what the pixel shows (or the sky behind it),
// followed through the sun's shadow cascades so that the light in the
// fog falls in shafts; then the sky with the sun's and the moon's discs
// where nothing is drawn. What it writes is the frame's light, exposed,
// before its tone curve (`grade.wgsl`); the exposure comes from the last
// frame's (`exposure.wgsl`).

@group(0) @binding(4) var colour: texture_2d<f32>;
@group(0) @binding(5) var depth: texture_depth_multisampled_2d;
@group(0) @binding(6) var shadow_map: texture_depth_2d_array;
@group(0) @binding(7) var shadow_compare: sampler_comparison;
@group(0) @binding(8) var sky_table: texture_2d<f32>;
@group(0) @binding(9) var irradiance: texture_cube<f32>;
@group(0) @binding(10) var<storage, read> exposure_state: ExposureState;
@group(0) @binding(11) var lit_out: texture_storage_2d<rgba16float, write>;
// The water quads' surfaces: height and kind plus one (`water.wgsl`).
@group(0) @binding(14) var water_surface: texture_2d<f32>;

// The exposure carried from frame to frame (`exposure.wgsl`).
struct ExposureState {
    // What the light is multiplied by, and its log2.
    exposure: f32,
    log_exposure: f32,
    // The scene's mean log2 luminance and the compensation (stops).
    scene: f32,
    compensation: f32,
}

// Water: what a metre of it absorbs by colour (red the most), the light
// it scatters back from below per unit of the light on it (a green-blue
// of coastal water), the reflectance at normal incidence, and how deep
// the shallows are over which the surface fades in (metres).
const WATER_ABSORPTION: vec3<f32> = vec3<f32>(0.45, 0.07, 0.05);
const WATER_SCATTER: vec3<f32> = vec3<f32>(0.0012, 0.005, 0.008);
const WATER_F0: f32 = 0.02;
const SHALLOWS: f32 = 0.3;
// The shore stays wet this far above the sea (metres), and as dark as
// this at the waterline.
const WET_SHORE: f32 = 1.5;
const WET_DARKENING: f32 = 0.45;

// Steps through the shadows near the eye, and beyond them.
const NEAR_STEPS: u32 = 24u;
const FAR_STEPS: u32 = 8u;
// The sun's angular radius (radians); the timecycle scales it.
const SUN_RADIUS: f32 = 0.00465;

fn world_at(p: vec2<f32>, d: f32) -> vec3<f32> {
    let ndc = vec2<f32>(p.x * air.screen.z * 2.0 - 1.0, 1.0 - p.y * air.screen.w * 2.0);
    let w = air.unclip * vec4<f32>(ndc, d, 1.0);
    return w.xyz / w.w;
}

// The nearest depth among the pixel's samples (reversed: the greatest).
fn nearest_depth(p: vec2<i32>) -> f32 {
    var d = 0.0;
    for (var s = 0; s < 4; s++) {
        d = max(d, textureLoad(depth, p, s));
    }
    return d;
}

// Interleaved gradient noise: a different start for neighbouring
// pixels' steps, so the shafts come out smooth instead of banded.
fn noise(p: vec2<f32>) -> f32 {
    let q = p + vec2<f32>(5.588238 * f32(u32(air.eye.w) % 64u));
    return fract(52.9829189 * fract(dot(q, vec2<f32>(0.06711056, 0.00583715))));
}

// Whether the direct light reaches `world` (1) or a cascade's caster is
// in the way (0); 1 beyond the cascades.
fn lit_by_direct(world: vec3<f32>) -> f32 {
    let count = u32(air.splits.w);
    if count == 0u {
        return 1.0;
    }
    let along = dot(world - air.eye.xyz, air.forward.xyz);
    var c = 0u;
    if count > 1u && along > air.splits.x {
        c = 1u;
    }
    if count > 2u && along > air.splits.y {
        c = 2u;
    }
    let p = air.shadow[c] * vec4<f32>(world, 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || p.z > 1.0 || p.z < 0.0 {
        return 1.0;
    }
    return textureSampleCompareLevel(shadow_map, shadow_compare, uv, i32(c), p.z + 0.0005);
}

// The fog's extinction per metre at height `z` metres.
fn fog_at(z: f32) -> f32 {
    let first = air.fog.x * exp(-max(z - air.fog.y, 0.0) / air.fog.z);
    let second = air.fog2.x * exp(-max(z - air.fog2.y, 0.0) / air.fog2.z);
    return first + second;
}

// The point at height `z` metres above the eye's ground, from the
// planet's middle in km (the eye stands over the planet's top).
fn air_point(world: vec3<f32>) -> vec3<f32> {
    return vec3<f32>((world.xy - air.eye.xy) * 0.001, air.planet.x + max(world.z, 0.0) * 0.001);
}

// The direct light at a point: the sun's and the moon's through the air
// (lux), tinted as the timecycle says.
fn direct_light_at(p: vec3<f32>) -> vec3<f32> {
    let r = length(p);
    let up = p / r;
    let sun = air.sun_light.rgb * transmittance(r, dot(up, air.sun.xyz));
    let moon = air.moon_light.rgb * transmittance(r, dot(up, air.moon.xyz));
    return (sun + moon) * air.direct_tint.rgb;
}

// The light from all round on the fog, as an isotropic scatterer sees it:
// the mean of the surroundings above and below.
fn fog_surroundings() -> vec3<f32> {
    let up = textureSampleLevel(irradiance, table_sampler, vec3<f32>(0.0, 0.0, 1.0), 0.0).rgb;
    let down = textureSampleLevel(irradiance, table_sampler, vec3<f32>(0.0, 0.0, -1.0), 0.0).rgb;
    return (up + down) * 0.5 + air.fog_ambient.rgb;
}

// What the fog and the air do to `distance` metres along `view` from the
// eye: the light they scatter toward the eye (cd/m², not exposed) and the
// share of what lies behind that comes through. The air's own haze is
// left out for the sky (its table holds it).
fn through_the_air(view: vec3<f32>, distance: f32, start: f32, with_air: bool) -> Gathered {
    var out: Gathered;
    out.light = vec3<f32>(0.0);
    out.through = vec3<f32>(1.0);
    // The direct light's direction: the sun's while it is up, else the
    // moon's (the shadows are cast from it).
    let toward = normalize(mix(air.sun.xyz, air.moon.xyz, air.direct_tint.w));
    let phase = hg_phase(dot(view, toward), air.fog.w);
    let around = fog_surroundings();
    let shadowed = min(distance, air.forward.w);
    let steps = NEAR_STEPS + FAR_STEPS;
    var last = 0.0;
    for (var i = 0u; i < steps; i++) {
        var t: f32;
        var shade = true;
        if i < NEAR_STEPS {
            t = shadowed * min((f32(i) + start) / f32(NEAR_STEPS), 1.0);
        } else {
            let k = f32(i - NEAR_STEPS + 1u) / f32(FAR_STEPS);
            t = shadowed + (distance - shadowed) * k * k;
            shade = false;
        }
        let dt = t - last;
        if dt <= 0.0 {
            continue;
        }
        let world = air.eye.xyz + view * (last + 0.5 * dt);
        last = t;
        let p = air_point(world);
        let lit = select(1.0, lit_by_direct(world), shade);
        let direct = direct_light_at(p);
        let fog = fog_at(world.z);
        var sigma = vec3<f32>(fog);
        var source = fog * (direct * air.fog_direct.rgb * phase * lit * air.fog2.w + around);
        if with_air {
            let d = densities(max(length(p) - air.planet.x, 0.0));
            sigma += extinction(d) * 0.001;
            var gathered = scattered_at(p, view, air.sun.xyz, air.sun_light.rgb, d);
            gathered += scattered_at(p, view, air.moon.xyz, air.moon_light.rgb, d);
            source += gathered * 0.001 * air.moon.w;
        }
        sigma = max(sigma, vec3<f32>(1e-9));
        let step_through = exp(-sigma * dt);
        out.light += out.through * (source - source * step_through) / sigma;
        out.through *= step_through;
    }
    return out;
}

// The sky toward `view` with the sun's and the moon's discs (cd/m²).
fn sky_toward(view: vec3<f32>) -> vec3<f32> {
    let r = air.planet.x + max(air.planet.z, 0.005);
    var c = bilinear(sky_table, sky_uv(view, r)).rgb + vec3<f32>(air.moon_light.w);
    let disc = SUN_RADIUS * air.sun.w;
    let solid = PI * disc * disc;
    let to_sun = acos(clamp(dot(view, air.sun.xyz), -1.0, 1.0));
    if to_sun < disc {
        // Darker toward the limb.
        let mu = sqrt(max(1.0 - (to_sun / disc) * (to_sun / disc), 0.0));
        let limb = 1.0 - 0.6 * (1.0 - mu);
        c += air.sun_light.rgb * transmittance(r, air.sun.z) / solid * limb;
    }
    let to_moon = acos(clamp(dot(view, air.moon.xyz), -1.0, 1.0));
    if to_moon < disc {
        c += air.moon_light.rgb * transmittance(r, air.moon.z) / solid;
    }
    return c;
}

// The water's surface normal: a few waves, each faded out where it is
// finer than the pixel's footprint (`footprint` metres), so the far
// water does not shimmer.
fn water_normal(p: vec2<f32>, footprint: f32) -> vec3<f32> {
    var slope = vec2<f32>(0.0);
    let waves = array<vec4<f32>, 4>(
        vec4<f32>(0.8, 0.6, 0.35, 0.020),
        vec4<f32>(-0.4, 0.9, 0.9, 0.012),
        vec4<f32>(0.95, -0.3, 2.3, 0.006),
        vec4<f32>(-0.7, -0.7, 5.1, 0.003),
    );
    for (var k = 0; k < 4; k++) {
        let w = waves[k];
        let resolved = exp(-4.0 * (w.z * footprint) * (w.z * footprint));
        slope += w.xy * w.z * w.w * cos(dot(p, w.xy) * w.z) * 6.0 * resolved;
    }
    return normalize(vec3<f32>(-slope, 1.0));
}

// The light leaving the water's surface toward the eye (exposed), at
// `at`: what lies under it (`under`, exposed; seen through `path` metres
// of water, `depth` metres below the surface) and the sky and the sun
// reflected, the reflection fading out over the shallows.
fn water_light(at: vec3<f32>, view: vec3<f32>, under: vec3<f32>, path: f32, depth: f32, footprint: f32) -> vec3<f32> {
    let exposure = exposure_state.exposure;
    let n = water_normal(at.xy, footprint);
    let cos_view = clamp(dot(-view, n), 0.0, 1.0);
    let fresnel = WATER_F0 + (1.0 - WATER_F0) * pow(1.0 - cos_view, 5.0);
    let p = air_point(at);
    let direct = direct_light_at(p);
    let around = textureSampleLevel(irradiance, table_sampler, vec3<f32>(0.0, 0.0, 1.0), 0.0).rgb * PI;
    // What lies under was lit through the water too: from the light down
    // to it, then up to the surface along the view.
    let toward_light = normalize(mix(air.sun.xyz, air.moon.xyz, air.direct_tint.w));
    let down = exp(-WATER_ABSORPTION * min(depth, 50.0) / max(toward_light.z, 0.2));
    let through = exp(-WATER_ABSORPTION * path) * down;
    let lit_below = WATER_SCATTER * (direct * max(air.sun.z, 0.0) + around) / PI;
    let refracted = under * through + lit_below * exposure * (vec3<f32>(1.0) - through);
    // The sky in the mirror direction, and the sun's glint (a GGX lobe).
    let r = reflect(view, n);
    var reflected = bilinear(sky_table, sky_uv(normalize(vec3<f32>(r.xy, max(r.z, 0.01))), air.planet.x + max(air.planet.z, 0.005))).rgb;
    let toward = toward_light;
    let h = normalize(toward - view);
    let a = 0.06 * 0.06;
    let noh = max(dot(n, h), 0.0);
    let d = noh * noh * (a - 1.0) + 1.0;
    let glint = a / (PI * d * d) * 0.25 / max(cos_view * max(dot(n, toward), 1e-3), 0.05) * max(dot(n, toward), 0.0);
    reflected += direct * glint * lit_by_direct(at);
    let shore = smoothstep(0.0, SHALLOWS, depth);
    return mix(refracted, min(reflected * exposure, vec3<f32>(60000.0)), fresnel * shore);
}

// The shore just above the sea, darkened as wet sand is.
fn wet_shore(colour: vec3<f32>, height: f32) -> vec3<f32> {
    let above = height - air.water.x;
    if above < -0.05 || above > WET_SHORE {
        return colour;
    }
    return colour * mix(WET_DARKENING, 1.0, smoothstep(0.0, WET_SHORE, above));
}

@compute @workgroup_size(8, 8, 1)
fn cs_atmosphere(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<u32>(air.screen.xy);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let p = vec2<i32>(id.xy);
    let centre = vec2<f32>(id.xy) + 0.5;
    let exposure = exposure_state.exposure;
    let picture = textureLoad(colour, p, 0);
    let view = normalize(world_at(centre, 1.0) - air.eye.xyz);
    let d = nearest_depth(p);
    var distance = air.fog_ambient.a;
    var surface = false;
    var solid = picture.rgb;
    var coverage = clamp(picture.a, 0.0, 1.0);
    if d > 0.0 {
        let world = world_at(centre, d);
        distance = length(world - air.eye.xyz);
        surface = true;
        solid = wet_shore(solid, world.z);
    } else if air.water.y < 0.5 && air.fog_direct.w > -1e8 && view.z < -1e-4 && air.eye.z > air.fog_direct.w {
        // The flat sea (drawn, not in the depth buffer): where the view meets it.
        distance = (air.eye.z - air.fog_direct.w) / -view.z;
        surface = true;
    }
    // A water quad's surface in front of what the pixel shows: the water
    // over it, seen from where the view meets the surface.
    let water = textureLoad(water_surface, p, 0).rg;
    if water.y > 0.5 && view.z < -1e-4 && air.eye.z > water.x {
        let to_surface = (air.eye.z - water.x) / -view.z;
        if !surface || to_surface < distance {
            let at = air.eye.xyz + view * to_surface;
            let path = select(1e4, distance - to_surface, surface);
            let depth = select(1e4, path * -view.z, surface);
            let footprint = to_surface * air.screen.w * 2.0;
            solid = water_light(at, view, solid, path, depth, footprint);
            coverage = 1.0;
            distance = to_surface;
            surface = true;
        }
    }
    let gathered = through_the_air(view, distance, noise(centre), surface);
    var light = solid * gathered.through + gathered.light * exposure * coverage;
    if coverage < 1.0 {
        var behind = gathered;
        if surface {
            behind = through_the_air(view, air.fog_ambient.a, noise(centre), false);
        }
        let sky = sky_toward(view) * behind.through + behind.light;
        light += min(sky * exposure, vec3<f32>(60000.0)) * (1.0 - coverage);
    }
    textureStore(lit_out, p, vec4<f32>(light, 1.0));
}

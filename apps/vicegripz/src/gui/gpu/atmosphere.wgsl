// A frame's atmosphere, after its colour pass (`air.wgsl` comes before
// this file): on a half-sized grid (`cs_air`), the fog near the ground and
// the haze of the air between the eye and what the pixel shows (or the
// sky behind it),
// followed through the sun's shadow cascades so that the light in the
// fog falls in shafts; then for each pixel (`cs_atmosphere`) that air
// taken up to the full size by distance, the water over what lies under
// it, and the sky with the sun's and the moon's discs where nothing is
// drawn. What it writes is the frame's light, exposed,
// before its tone curve (`grade.wgsl`); the exposure comes from the last
// frame's (`exposure.wgsl`).

@group(0) @binding(4) var colour: texture_2d<f32>;
@group(0) @binding(5) var depth: texture_depth_multisampled_2d;
@group(0) @binding(6) var shadow_map: texture_depth_2d_array;
@group(0) @binding(7) var shadow_compare: sampler_comparison;
@group(0) @binding(9) var irradiance: texture_cube<f32>;
@group(0) @binding(10) var<storage, read> exposure_state: ExposureState;
@group(0) @binding(11) var lit_out: texture_storage_2d<rgba16float, write>;
// The water quads' surfaces: height and kind plus one (`water.wgsl`).
@group(0) @binding(14) var water_surface: texture_2d<f32>;
// The air on a half-sized grid (`cs_air`), written then read.
@group(0) @binding(15) var air_light_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(16) var air_through_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(17) var air_light: texture_2d<f32>;
@group(0) @binding(18) var air_through: texture_2d<f32>;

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
const WATER_ABSORPTION: vec3<f32> = vec3<f32>(0.6, 0.11, 0.08);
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

// Stand-ins for what the title's sky composite takes from its own data
// (its constants are filled by the title's code, not read here, and its
// stars and air-glow textures are not found): how much darker the sun's
// limb is, the cells of the dense and the sparse stars across a cube
// face, how high above the horizon the stars twinkle (by the sine of
// their height) and fade in, the milky way's and the stars' bands'
// sharpness, the twinkle's blink scale and bias, the tilt of the milky
// way's plane, and the mean of the air glow's texture.
const SUN_LIMB: f32 = 0.6;
const DENSE_CELLS: f32 = 384.0;
const SPARSE_CELLS: f32 = 96.0;
const TWINKLE_HEIGHT: f32 = 0.5;
const STARS_FADE_HEIGHT: f32 = 0.1;
const MILKY_WAY_BAND: f32 = 1.2;
const DENSE_BAND: f32 = 1.0;
const BLINK_SCALE: f32 = 0.5;
const BLINK_BIAS: f32 = 0.5;
const GALACTIC_TILT: f32 = 1.05;
const AIR_GLOW_TEXTURE: f32 = 0.5;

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

// The title's hash of a point (its stars' twinkle).
fn hash(p: vec2<f32>) -> f32 {
    return min(fract(43758.547 * sin(dot(p, vec2<f32>(12.9898, 78.233)))), 0.99999994);
}

// `v` turned by `angle` about unit `axis`.
fn turned(v: vec3<f32>, axis: vec3<f32>, angle: f32) -> vec3<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return v * c + cross(axis, v) * s + axis * dot(axis, v) * (1.0 - c);
}

// A world direction among the stars: turned with the hour about the
// celestial pole (north up at the timecycle's latitude), the milky way's
// plane tilted from the pole's.
fn among_the_stars(d: vec3<f32>) -> vec3<f32> {
    let latitude = air.stars.w;
    let pole = vec3<f32>(0.0, cos(latitude), sin(latitude));
    let turning = turned(d, pole, air.air_glow_base.w / 24.0 * 2.0 * PI);
    return normalize(turned(turning, vec3<f32>(1.0, 0.0, 0.0), GALACTIC_TILT));
}

// The title's cube-face coordinates of `s` (the face itself left out: one
// tiling texture serves every face).
fn cube_face_uv(s: vec3<f32>) -> vec2<f32> {
    let a = abs(s);
    if a.z >= a.x && a.z >= a.y {
        let inv = 1.0 / (2.0 * a.z);
        return vec2<f32>(0.5 + inv * select(s.x, -s.x, s.z < 0.0), 0.5 - inv * s.y);
    }
    if a.y >= a.x {
        let inv = 1.0 / (2.0 * a.y);
        return vec2<f32>(0.5 + inv * s.x, 0.5 + inv * select(s.z, -s.z, s.y < 0.0));
    }
    let inv = 1.0 / (2.0 * a.x);
    return vec2<f32>(0.5 + inv * select(-s.z, s.z, s.x < 0.0), 0.5 - inv * s.y);
}

// A stand-in for a layer of the title's stars texture: in each cell of
// `cells` across, one star at a place and of a brightness of its own,
// most of them faint.
fn star_layer(uv: vec2<f32>, cells: f32, seed: f32) -> f32 {
    let p = uv * cells;
    let cell = floor(p);
    let place = vec2<f32>(hash(cell + seed), hash(cell + seed + 17.0)) * 0.7 + 0.15;
    let brightness = pow(hash(cell + seed + 31.0), 12.0);
    return brightness * clamp(1.0 - length(p - cell - place) / 0.2, 0.0, 1.0);
}

// A stand-in for the milky way's panorama: soft value noise across it.
fn milky_way_texture(s: vec3<f32>) -> f32 {
    let p = vec2<f32>(atan2(s.x, s.y) / PI + 0.5, 0.5 * s.z + 0.5) * vec2<f32>(24.0, 12.0);
    let cell = floor(p);
    let f = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), p - cell);
    let a = hash(cell);
    let b = hash(cell + vec2<f32>(1.0, 0.0));
    let c = hash(cell + vec2<f32>(0.0, 1.0));
    let d = hash(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// The title's night layer toward `view` (cd/m²): the milky way's glow,
// the dense stars in it and the sparse stars all over, twinkling near the
// horizon, faded in above it, none behind the moon.
fn night_sky(view: vec3<f32>, screen: vec2<f32>) -> vec3<f32> {
    let k = clamp(1.0 - view.z / TWINKLE_HEIGHT, 0.0, 1.0);
    let twinkle = 1.0 + k * k * (abs(sin(PI * hash(screen) + air.eye.w * 0.05)) - 1.0);
    let s = among_the_stars(view);
    let uv = cube_face_uv(s);
    let dense = star_layer(uv, DENSE_CELLS, 0.0);
    let sparse = star_layer(uv, SPARSE_CELLS, 101.0);
    let band = 1.0 - abs(s.z);
    let milky_way = clamp(MILKY_WAY_BAND * band, 0.0, 1.0) * milky_way_texture(s);
    let dense_term = dense * dense * twinkle * milky_way * clamp(DENSE_BAND * band, 0.0, 1.0);
    let sparse_term = sparse * sparse * clamp((2.0 * twinkle - 1.0) * BLINK_SCALE + BLINK_BIAS, 0.0, 1.0);
    let layers = air.stars.xyz * air.air_glow.w;
    let lit = layers.x * milky_way * milky_way * milky_way + layers.y * dense_term + layers.z * sparse_term;
    let fade = clamp(view.z / STARS_FADE_HEIGHT, 0.0, 1.0);
    let behind_moon = dot(air.moon.xyz, view) > cos(air.moon_look.w);
    return vec3<f32>(select(lit * fade * fade, 0.0, behind_moon));
}

// The sun's disc toward `view` (cd/m²): the sun's light through the air
// by the title's disc brightness, darker toward the limb.
fn sun_disc(view: vec3<f32>, r: f32) -> vec3<f32> {
    let radius = air.sky_tint.w;
    let off = acos(clamp(dot(view, air.sun.xyz), -1.0, 1.0)) / radius;
    if off >= 1.0 {
        return vec3<f32>(0.0);
    }
    let limb = clamp(1.0 - SUN_LIMB * (1.0 - sqrt(1.0 - off * off)), 0.0, 1.0);
    return air.sun_light.rgb * transmittance(r, air.sun.z) * air.sky_look.z * limb;
}

// The moon's disc toward `view` (cd/m²): a sphere lit by the sun (its
// phase), its colour and brightness the timecycle's, seen through the
// air (the title's moon texture is not found: an even grey stands in).
fn moon_disc(view: vec3<f32>, r: f32) -> vec3<f32> {
    let m = air.moon.xyz;
    let across = (view - m * dot(view, m)) / sin(air.moon_look.w);
    let off = dot(across, across);
    if dot(view, m) <= 0.0 || off >= 1.0 {
        return vec3<f32>(0.0);
    }
    let normal = across - m * sqrt(1.0 - off);
    let lit = max(dot(normal, air.sun.xyz), 0.0);
    return air.moon_look.rgb * lit * transmittance(r, m.z);
}

// The title's sky toward `view` from the eye, not exposed (cd/m²): the
// sky tables lit by the sun and the moon, the night layer, the air's
// glow, a fill toward the sun's side and the two discs. `screen` is the
// pixel (the stars' twinkle).
fn sky_toward(view: vec3<f32>, screen: vec2<f32>) -> vec3<f32> {
    let r = eye_radius();
    let fill = air.fog_ambient.rgb * air.sky_look.w * clamp((1.2 + dot(air.sun.xyz, view)) / 2.2, 0.0, 1.0);
    let glow = air.air_glow.rgb * AIR_GLOW_TEXTURE + air.air_glow_base.rgb;
    return sky_radiance(view) + night_sky(view, screen) + glow + fill + sun_disc(view, r) + moon_disc(view, r);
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
    var reflected = sky_radiance(normalize(vec3<f32>(r.xy, max(r.z, 0.01))));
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

// What a pixel shows the air: how far the view goes (to what is drawn,
// the water's surface or the sky's distance), whether a surface ends it,
// and where the water's surface is when one lies in front (its distance
// and height; -1 for none).
struct Seen {
    distance: f32,
    surface: bool,
    // The distance to what is drawn (-1 for nothing), and to the water.
    solid: f32,
    water: f32,
    water_height: f32,
}

fn seen_at(p: vec2<i32>, view: vec3<f32>) -> Seen {
    var out: Seen;
    out.distance = air.fog_ambient.a;
    out.surface = false;
    out.solid = -1.0;
    out.water = -1.0;
    let centre = vec2<f32>(p) + 0.5;
    let d = nearest_depth(p);
    if d > 0.0 {
        out.distance = length(world_at(centre, d) - air.eye.xyz);
        out.surface = true;
        out.solid = out.distance;
    } else if air.water.y < 0.5 && air.fog_direct.w > -1e8 && view.z < -1e-4 && air.eye.z > air.fog_direct.w {
        // The flat sea (drawn, not in the depth buffer): where the view meets it.
        out.distance = (air.eye.z - air.fog_direct.w) / -view.z;
        out.surface = true;
    }
    // A water quad's surface in front of what the pixel shows.
    let water = textureLoad(water_surface, p, 0).rg;
    if water.y > 0.5 && view.z < -1e-4 && air.eye.z > water.x {
        let to_surface = (air.eye.z - water.x) / -view.z;
        if !out.surface || to_surface < out.distance {
            out.water = to_surface;
            out.water_height = water.x;
            out.distance = to_surface;
            out.surface = true;
        }
    }
    return out;
}

// The air between the eye and what each pixel of a half-sized grid shows
// (its top-left pixel of four): the light it scatters (alpha the distance,
// for the upsampling) and the share that comes through.
@compute @workgroup_size(8, 8, 1)
fn cs_air(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(air_light_out);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let full = vec2<i32>(air.screen.xy);
    let p = min(vec2<i32>(id.xy) * 2, full - 1);
    let centre = vec2<f32>(p) + 0.5;
    let view = normalize(world_at(centre, 1.0) - air.eye.xyz);
    let seen = seen_at(p, view);
    let gathered = through_the_air(view, seen.distance, noise(vec2<f32>(id.xy) + 0.5), seen.surface);
    textureStore(air_light_out, id.xy, vec4<f32>(gathered.light, seen.distance));
    textureStore(air_through_out, id.xy, vec4<f32>(gathered.through, 0.0));
}

// The half-sized grid's air at full-sized pixel `p` whose view goes
// `distance`: its four nearest samples, each weighted by how near it is
// and by how alike its distance is, so the air does not bleed across an
// edge between near and far.
fn upsampled(p: vec2<i32>, distance: f32) -> Gathered {
    let size = vec2<i32>(textureDimensions(air_light));
    let at = vec2<f32>(p) * 0.5;
    let base = vec2<i32>(floor(at));
    let f = at - floor(at);
    var light = vec3<f32>(0.0);
    var through = vec3<f32>(0.0);
    var total = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1);
        let q = clamp(base + o, vec2<i32>(0), size - 1);
        let sample_light = textureLoad(air_light, q, 0);
        let bilinear = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let alike = 1.0 / (1e-3 + abs(sample_light.a - distance) / max(distance, 1.0));
        let weight = (bilinear + 1e-3) * alike;
        light += sample_light.rgb * weight;
        through += textureLoad(air_through, q, 0).rgb * weight;
        total += weight;
    }
    var out: Gathered;
    out.light = light / max(total, 1e-6);
    out.through = through / max(total, 1e-6);
    return out;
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
    let seen = seen_at(p, view);
    var solid = picture.rgb;
    var coverage = clamp(picture.a, 0.0, 1.0);
    if seen.solid > 0.0 {
        solid = wet_shore(solid, air.eye.z + view.z * seen.solid);
    }
    if seen.water > 0.0 {
        // The water over what lies under it, seen from where the view
        // meets its surface.
        let at = air.eye.xyz + view * seen.water;
        let path = select(1e4, seen.solid - seen.water, seen.solid > 0.0);
        let depth = select(1e4, path * -view.z, seen.solid > 0.0);
        let footprint = seen.water * air.screen.w * 2.0;
        solid = water_light(at, view, solid, path, depth, footprint);
        coverage = 1.0;
    }
    let gathered = upsampled(p, seen.distance);
    var light = solid * gathered.through + gathered.light * exposure * coverage;
    if coverage < 1.0 {
        let sky = sky_toward(view, centre * air.screen.zw) * gathered.through + gathered.light;
        light += min(sky * exposure, vec3<f32>(60000.0)) * (1.0 - coverage);
    }
    textureStore(lit_out, p, vec4<f32>(light, 1.0));
}

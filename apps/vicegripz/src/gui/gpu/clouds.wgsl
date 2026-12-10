// The clouds of the timecycle's weather (after `air.wgsl`), as the
// title's volumetric system makes them (`scattering_transmittance_system`):
// a density field over a 32 km square that repeats (`cs_cloud_field`: the
// weather's cloud map, five coverages, each turned into a height profile
// by the title's profile table), and density at a point from that field
// and a noise volume by four layers' constants; then (`cs_clouds`) each
// ray of a quarter-sized grid marched through the cloud slab, lit by the
// sun through a short march toward it, and joined by `atmosphere.wgsl`.
//
// The title's own march (its step rule, the light march, the lighting's
// weights, the phase) is followed; what it does with volumes this viewer
// does not make is stood in for: the density shadow map by a coarse march
// past the first 500 m, the multiple-scattering cache by the light from
// all round, the empty-space volumes by a longer step where the field is
// empty.

// One of the four cloud layers (the title's 112-byte records).
struct CloudLayer {
    // The amplitudes of the three noises at the layer's bottom, and its
    // density gain there.
    noise_low: vec4<f32>,
    // The same at its top.
    noise_high: vec4<f32>,
    // x the edge ramp, y and z the height offset and scale that place the
    // layer in the slab, w the density scale.
    shape: vec4<f32>,
    // x and y the bias at coverage 0 and 1.
    bias: vec4<f32>,
    // The weights of the first two noises' two channels.
    weights_low: vec4<f32>,
    // The weights of the third noise's two channels (xy).
    weights_detail: vec4<f32>,
}

struct Clouds {
    // x the slab's bottom, y its top (metres above the ground), z one
    // over its depth, w the planet's radius the clouds curve by (m).
    slab: vec4<f32>,
    // x 1 where clouds are drawn, y the cover, z the edge's softness.
    state: vec4<f32>,
    // xy the field's shear across the slab's depth (map units), zw the
    // cloud map's scroll.
    shear: vec4<f32>,
    // The three noises' frequencies (per metre), w the droplets'
    // diameter (micrometres).
    noise_frequency: vec4<f32>,
    // The three noises' scrolls (in tiles).
    noise_offset: array<vec4<f32>, 3>,
    // x the light from all round's scale, yzw unused.
    light: vec4<f32>,
    layers: array<CloudLayer, 4>,
}

@group(0) @binding(9) var irradiance: texture_cube<f32>;
// The air's half-sized grid: alpha the distance each ray goes.
@group(0) @binding(17) var air_light: texture_2d<f32>;
@group(0) @binding(30) var<uniform> clouds: Clouds;
// The density field: a layer a channel, the slab's height down its depth.
@group(0) @binding(31) var cloud_field: texture_3d<f32>;
// The title's noise volume (two channels, wrapping).
@group(0) @binding(32) var cloud_noise: texture_3d<f32>;
// The title's height profiles: u a coverage, v the height in the slab,
// a layer's profile a channel.
@group(0) @binding(33) var cloud_profile: texture_2d<f32>;
// The weather's two cloud map textures: three coverages and two.
@group(0) @binding(35) var cloud_map_a: texture_2d<f32>;
@group(0) @binding(36) var cloud_map_b: texture_2d<f32>;
// Wrapping every way, trilinear.
@group(0) @binding(37) var wrap_sampler: sampler;
@group(0) @binding(38) var cloud_field_out: texture_storage_3d<rgba8unorm, write>;
// The quarter-sized grid: rgb the light the clouds send (cd/m², not
// exposed), alpha the ray's distance; and the share that comes through.
@group(0) @binding(39) var cloud_light_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(40) var cloud_through_out: texture_storage_2d<rgba16float, write>;
// Wrapping across, clamped up the slab.
@group(0) @binding(41) var field_sampler: sampler;
// The surroundings for the light on surfaces (`sky.wgsl`'s
// `cs_surroundings`), and the same with the clouds over their sky.
@group(0) @binding(42) var surroundings_in: texture_2d<f32>;
@group(0) @binding(43) var surroundings_out: texture_storage_2d<rgba16float, write>;

// The field's texels across and its slices (the title's).
const FIELD_SIDE: f32 = 256.0;
const FIELD_SLICES: f32 = 16.0;
// One repeat of the cloud map and the field, metres.
const MAP_REPEAT: f32 = 32000.0;
// The noise's level the light march reads (the title's: its cheaper form).
const LIGHT_NOISE_LEVEL: f32 = 2.0;
// The farthest a ray is marched (the title's), and the most samples.
const FARTHEST: f32 = 50000.0;
const MOST_SAMPLES: u32 = 256u;
const SAMPLES_ACROSS: f32 = 128.0;
const SHORTEST_STEP: f32 = 30.0;
const LONGEST_STEP: f32 = 250.0;
// The share left where a ray stops (the title's).
const OPAQUE: f32 = 0.001;
// The short march toward the light: its reach and taps (the title's).
const LIGHT_REACH: f32 = 500.0;

// ---------------------------------------------------------------------
// The density field.

// The five coverages of the cloud map at `uv` (in repeats): the first
// texture's three channels (layer 0's two kinds, layer 1), the second's
// two (layers 2 and 3). The title chooses per texel between a low and a
// high set of such pairs by the weather mask (`weather_gradient`, a
// gradient across the tile: a wipe for a change of weather) cut by the
// cover; in a weather that is not changing both sets are its own pair
// (measured), so the pair is the map.
fn cloud_map(uv: vec2<f32>) -> array<f32, 5> {
    let a = textureSampleLevel(cloud_map_a, wrap_sampler, uv, 0.0);
    let b = textureSampleLevel(cloud_map_b, wrap_sampler, uv, 0.0);
    return array<f32, 5>(a.r, a.g, a.b, b.r, b.g);
}

// A layer's profile at coverage `coverage` and height `height` in the slab
// (0 with no coverage).
fn profile(coverage: f32, height: f32) -> vec4<f32> {
    if coverage <= 0.0 {
        return vec4<f32>(0.0);
    }
    return textureSampleLevel(cloud_profile, table_sampler, vec2<f32>(coverage, height), 0.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_cloud_field(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= vec3<u32>(u32(FIELD_SIDE), u32(FIELD_SIDE), u32(FIELD_SLICES))) {
        return;
    }
    let height = (f32(id.z) + 0.5) / FIELD_SLICES;
    let uv = (vec2<f32>(id.xy) + 0.5) / FIELD_SIDE + clouds.shear.xy * height + clouds.shear.zw;
    let c = cloud_map(uv);
    let layer0 = max(profile(c[0], height).x, profile(c[1], height).y);
    let layer1 = profile(c[2], height).z;
    // Layers 2 and 3 share a channel: the lower half is 2's, the upper 3's.
    let layer2 = select(0.0, profile(c[3], height).w, height < 0.5);
    let layer3 = select(0.0, profile(c[4], height).w, height >= 0.5);
    textureStore(cloud_field_out, id, vec4<f32>(layer0, layer1, layer2, layer3));
}

// ---------------------------------------------------------------------
// Density at a point.

// Metres above the curved ground at `p` (the planet's middle under the eye).
fn cloud_height(p: vec3<f32>) -> f32 {
    let r = clouds.slab.w;
    return length(vec3<f32>(p.xy - air.eye.xy, p.z + r)) - r;
}

// The field at `p`: its four layers' base densities, and the height in
// the slab (0 to 1; outside it the layers are 0).
struct FieldAt {
    layers: vec4<f32>,
    height: f32,
}

fn field_at(p: vec3<f32>) -> FieldAt {
    var out: FieldAt;
    out.height = (cloud_height(p) - clouds.slab.x) * clouds.slab.z;
    out.layers = vec4<f32>(0.0);
    if out.height <= 0.0 || out.height >= 1.0 {
        return out;
    }
    let uv = p.xy / MAP_REPEAT + 0.5;
    let base = textureSampleLevel(cloud_field, field_sampler, vec3<f32>(uv, out.height), 0.0);
    // The slab's bottom fades in over its lowest 3 %.
    out.layers = base * saturate(32.0 * out.height);
    return out;
}

// One noise at `p`, its two channels from -1 to 1.
fn noise_at(p: vec3<f32>, which: u32, level: f32) -> vec2<f32> {
    let at = p * clouds.noise_frequency[which] + clouds.noise_offset[which].xyz;
    return textureSampleLevel(cloud_noise, wrap_sampler, at, level).rg * 2.0 - 1.0;
}

// Layer `layer`'s density at height `height` in the slab with base
// density `coverage`, from the noises (`detail` the third's or 0). The
// layer's density scale is the light march's only (`toward_light`): the
// title's view march takes each layer as it is.
fn layer_density(layer: CloudLayer, coverage: f32, height: f32, large: vec2<f32>, medium: vec2<f32>, detail: vec2<f32>, toward_light: bool) -> f32 {
    let place = saturate(height * layer.shape.z + layer.shape.y);
    let amplitude = mix(layer.noise_low, layer.noise_high, place);
    var shape = amplitude.x * dot(layer.weights_low.xy, large) + amplitude.y * dot(layer.weights_low.zw, medium);
    shape += amplitude.z * dot(layer.weights_detail.xy, detail);
    shape += mix(layer.bias.x, layer.bias.y, coverage);
    let scale = select(1.0, layer.shape.w, toward_light);
    let x = max(0.0, amplitude.w * saturate(layer.shape.x * coverage) * shape);
    // Thinner toward the edges where the noise eats into the coverage.
    let rim = mix(0.15, 1.0, saturate(1.25 * abs(coverage - scale * x) - 0.25));
    return rim * scale * x;
}

// The clouds' density at `p` (0 to 1: extinction per metre), from its
// field `field`; `detailed` adds the finest noise and reads the noise at
// its full size (the view march), else at a smaller level (the light's).
fn cloud_density(p: vec3<f32>, field: FieldAt, detailed: bool) -> f32 {
    if all(field.layers <= vec4<f32>(0.0)) {
        return 0.0;
    }
    let level = select(LIGHT_NOISE_LEVEL, 0.0, detailed);
    let large = noise_at(p, 0u, level);
    let medium = noise_at(p, 1u, level);
    var detail = vec2<f32>(0.0);
    if detailed {
        detail = noise_at(p, 2u, 0.0);
    }
    var density = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let coverage = field.layers[i];
        if coverage > 0.0 {
            density = max(density, layer_density(clouds.layers[i], coverage, field.height, large, medium, detail, !detailed));
        }
    }
    return saturate(density);
}

fn density_at(p: vec3<f32>, detailed: bool) -> f32 {
    return cloud_density(p, field_at(p), detailed);
}

// ---------------------------------------------------------------------
// The light at a sample.

// Henyey and Greenstein's phase.
fn henyey_greenstein(g: f32, c: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * c, 1e-4), 1.5));
}

// The phase of water droplets of diameter `d` micrometres (Jendersie and
// d'Eon's fit of Mie scattering, as the title computes it).
fn droplet_phase(c: f32, d: f32) -> f32 {
    let g_hg = exp(-0.0990567 / (d - 1.67154));
    let g_d = exp(-2.20679 / (d + 3.91029) - 0.428934);
    let a = exp(3.62489 - 8.29288 / (d + 5.52825));
    let w_d = exp(-0.599085 / (d - 0.641583) - 0.665888);
    let draine = henyey_greenstein(g_d, c) * (1.0 + a * c * c) / (1.0 + a * (1.0 + 2.0 * g_d * g_d) / 3.0);
    return mix(henyey_greenstein(g_hg, c), draine, w_d);
}

// The share of the light that comes through the first 500 m toward it
// from `p` (the title's: taps spaced by the square of their place, fewer
// far off or behind thick cloud).
fn light_through(p: vec3<f32>, toward: vec3<f32>, distance: f32, through: f32) -> f32 {
    let taps = max(4.0, floor(8.0 * saturate(1.0 - 0.0002 * distance) * sqrt(through)));
    var depth = 0.0;
    var last = 0.0;
    for (var k = 0.0; k < taps; k += 1.0) {
        let s = LIGHT_REACH * pow((k + 0.5) / taps, 2.0);
        depth += density_at(p + toward * s, false) * (s - last);
        last = s;
    }
    return exp(-depth);
}

// What the clouds farther toward the light leave of it (where the title
// reads its density shadow map): three taps past the first 500 m, taken
// through the title's remap of the map's share (floored at a third).
fn far_shadow(p: vec3<f32>, toward: vec3<f32>) -> f32 {
    var depth = 0.0;
    var last = LIGHT_REACH;
    for (var k = 1.0; k <= 3.0; k += 1.0) {
        let s = LIGHT_REACH + 400.0 * k;
        depth += density_at(p + toward * s, false) * (s - last);
        last = s;
    }
    return saturate((exp(-depth) + 0.295) / 0.9);
}

// The light from all round on the clouds (the title reads its
// multiple-scattering cache here): the sky's from above (what reaches a
// cloud's inside is the sky through the gaps, not the ground's light).
fn light_around() -> vec3<f32> {
    return textureSampleLevel(irradiance, table_sampler, vec3<f32>(0.0, 0.0, 1.0), 0.0).rgb * clouds.light.x;
}

// The point at `world` from the planet's middle in km (as the air's).
fn air_point_of(world: vec3<f32>) -> vec3<f32> {
    return vec3<f32>((world.xy - air.eye.xy) * 0.001, air.planet.x + max(world.z, 0.0) * 0.001);
}

// The sun's and the moon's light at `world` through the air (lux).
fn direct_light(world: vec3<f32>) -> vec3<f32> {
    let p = air_point_of(world);
    let r = length(p);
    let up = p / r;
    let sun = air.sun_light.rgb * transmittance(r, dot(up, air.sun.xyz));
    let moon = air.moon_light.rgb * transmittance(r, dot(up, air.moon.xyz));
    return (sun + moon) * air.direct_tint.rgb;
}

// The share of the light that crosses the air from the eye to `distance`
// along `view`.
fn air_between(view: vec3<f32>, distance: f32) -> vec3<f32> {
    let from_eye = air_point_of(air.eye.xyz);
    let to = air_point_of(air.eye.xyz + view * distance);
    // The table holds the light's way up to the top of the air; a ray
    // that goes down would meet the ground, so it is taken the other way
    // (from the far end back up past the eye).
    let down = view.z < 0.0;
    let start = select(from_eye, to, down);
    let end = select(to, from_eye, down);
    let upward = select(view, -view, down);
    let from_start = transmittance(length(start), dot(normalize(start), upward));
    let from_end = transmittance(length(end), dot(normalize(end), upward));
    return min(from_start / max(from_end, vec3<f32>(1e-6)), vec3<f32>(1.0));
}

// ---------------------------------------------------------------------
// The march.

// Where along `view` from the eye a ray is inside the slab: (start, end),
// end not past start where it never is.
fn slab_span(view: vec3<f32>) -> vec2<f32> {
    let r = clouds.slab.w;
    let eye_height = air.eye.z;
    let b = (r + eye_height) * view.z;
    // Each sphere's c of the quadratic, without the loss of subtracting
    // two squares of the planet's size.
    let c_bottom = (eye_height - clouds.slab.x) * (2.0 * r + eye_height + clouds.slab.x);
    let c_top = (eye_height - clouds.slab.y) * (2.0 * r + eye_height + clouds.slab.y);
    let bottom = b * b - c_bottom;
    let top = b * b - c_top;
    let bottom_near = -b - sqrt(max(bottom, 0.0));
    let bottom_far = -b + sqrt(max(bottom, 0.0));
    let top_near = -b - sqrt(max(top, 0.0));
    let top_far = -b + sqrt(max(top, 0.0));
    let meets_bottom = bottom >= 0.0 && bottom_near > 0.0;
    if eye_height < clouds.slab.x {
        return vec2<f32>(bottom_far, top_far);
    }
    if eye_height <= clouds.slab.y {
        return vec2<f32>(0.0, select(top_far, bottom_near, meets_bottom));
    }
    if top < 0.0 || top_far < 0.0 {
        return vec2<f32>(0.0);
    }
    return vec2<f32>(max(top_near, 0.0), select(top_far, bottom_near, meets_bottom));
}

// The view through the middle of full-sized pixel `centre`.
fn view_through(centre: vec2<f32>) -> vec3<f32> {
    let ndc = vec2<f32>(centre.x * air.screen.z * 2.0 - 1.0, 1.0 - centre.y * air.screen.w * 2.0);
    let w = air.unclip * vec4<f32>(ndc, 1.0, 1.0);
    return normalize(w.xyz / w.w - air.eye.xyz);
}

// Interleaved gradient noise: a different start for neighbouring rays.
fn ray_jitter(p: vec2<f32>) -> f32 {
    let q = p + vec2<f32>(5.588238 * f32(u32(air.eye.w) % 64u));
    return fract(52.9829189 * fract(dot(q, vec2<f32>(0.06711056, 0.00583715))));
}

struct Marched {
    light: vec3<f32>,
    through: vec3<f32>,
    // The distance the light comes from on the whole (weighted by what
    // each step adds), for the air in front.
    distance: f32,
}

fn march(view: vec3<f32>, span: vec2<f32>, jitter: f32) -> Marched {
    var out: Marched;
    out.light = vec3<f32>(0.0);
    out.through = vec3<f32>(1.0);
    out.distance = span.x;
    let toward = normalize(mix(air.sun.xyz, air.moon.xyz, air.direct_tint.w));
    let cosine = dot(view, toward);
    let phase = droplet_phase(cosine, clouds.noise_frequency.w);
    let around = light_around();
    let step = clamp((span.y - span.x) / SAMPLES_ACROSS, SHORTEST_STEP, LONGEST_STEP);
    var t = span.x + step * jitter;
    var weight = 0.0;
    var weighted = 0.0;
    for (var i = 0u; i < MOST_SAMPLES && t < span.y; i++) {
        let p = air.eye.xyz + view * t;
        let field = field_at(p);
        if all(field.layers <= vec4<f32>(0.0)) {
            // No cloud can be here: cross it twice as fast.
            t += 2.0 * step;
            continue;
        }
        let density = cloud_density(p, field, true);
        if density > 0.0 {
            let clear = max(out.through.r, max(out.through.g, out.through.b));
            let a = saturate((light_through(p, toward, t, clear) - 0.01) / 0.99);
            let shadow = far_shadow(p, toward);
            // The title's ramps by the density: thin cloud mostly phase,
            // thick cloud the isotropic lobe and the light from all round.
            let w1 = saturate(3.333 * density + 0.8333);
            let w2 = saturate(8.333 * density + 0.1667);
            let w3 = saturate(3.333 * density + 0.6667);
            let sun = direct_light(p) * a * (w1 * phase + w2 / PI) * shadow;
            let ambient = w3 * around * (0.75 + 0.25 * a * shadow);
            let step_through = exp(-density * step);
            let added = out.through * (sun + ambient) * (1.0 - step_through);
            out.light += added;
            weighted += t * (1.0 - step_through) * clear;
            weight += (1.0 - step_through) * clear;
            out.through *= step_through;
            if all(out.through <= vec3<f32>(OPAQUE)) {
                break;
            }
        }
        t += step;
    }
    if weight > 0.0 {
        out.distance = weighted / weight;
    }
    return out;
}

// Each ray of a quarter-sized grid (the top-left of the air grid's four
// under it): the light the clouds send toward the eye and the share that
// comes through. Toward the sky the air in front of the clouds is laid
// over them too (the sky's table holds the air the whole way, so a cloud
// far off fades into the sky behind it).
@compute @workgroup_size(8, 8, 1)
fn cs_clouds(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(cloud_light_out);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let half = vec2<i32>(textureDimensions(air_light));
    let on_air = min(vec2<i32>(id.xy) * 2, half - 1);
    let distance = textureLoad(air_light, on_air, 0).a;
    let full = vec2<i32>(air.screen.xy);
    let centre = vec2<f32>(min(on_air * 2, full - 1)) + 0.5;
    textureStore(cloud_light_out, id.xy, vec4<f32>(0.0, 0.0, 0.0, distance));
    textureStore(cloud_through_out, id.xy, vec4<f32>(1.0));
    if clouds.state.x < 0.5 {
        return;
    }
    let view = view_through(centre);
    let sky = distance >= air.fog_ambient.a * 0.999;
    var span = slab_span(view);
    span.y = min(span.y, select(distance, FARTHEST, sky));
    if span.y <= span.x {
        return;
    }
    let marched = march(view, span, ray_jitter(vec2<f32>(id.xy) + 0.5));
    var light = marched.light;
    var through = marched.through;
    if sky {
        let air_in_front = air_between(view, marched.distance);
        light *= air_in_front;
        through = 1.0 - air_in_front * (1.0 - through);
    }
    textureStore(cloud_light_out, id.xy, vec4<f32>(light, distance));
    textureStore(cloud_through_out, id.xy, vec4<f32>(through, 1.0));
}

// The surroundings with the clouds laid over their sky, for what the
// surfaces reflect: each texel's direction above the horizon marched from
// the eye as a ray of `cs_clouds` is (the air in front laid over the
// clouds), and joined as the frame joins them, times the timecycle's sky
// light on surfaces as the surroundings are. The title's reflections
// read a sky cube made each frame that holds its clouds (the evaluator's
// trace); without them a pane mirrored a clear sky.
@compute @workgroup_size(8, 8, 1)
fn cs_clouds_around(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(surroundings_out);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let behind = textureLoad(surroundings_in, id.xy, 0);
    textureStore(surroundings_out, id.xy, behind);
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    let bearing = uv.x * 2.0 * PI;
    let elevation = (0.5 - uv.y) * PI;
    let view = vec3<f32>(cos(elevation) * cos(bearing), cos(elevation) * sin(bearing), sin(elevation));
    if clouds.state.x < 0.5 || view.z <= 0.0 {
        return;
    }
    var span = slab_span(view);
    span.y = min(span.y, FARTHEST);
    if span.y <= span.x {
        return;
    }
    let marched = march(view, span, ray_jitter(vec2<f32>(id.xy) + 0.5));
    let air_in_front = air_between(view, marched.distance);
    let through = 1.0 - air_in_front * (1.0 - marched.through);
    let light = marched.light * air_in_front * air.ambient.rgb;
    textureStore(surroundings_out, id.xy, vec4<f32>(min(behind.rgb * through + light, vec3<f32>(60000.0)), 1.0));
}

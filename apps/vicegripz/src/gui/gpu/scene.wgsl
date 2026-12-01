// The 3D views' models: instanced, shaded by the families of `look.rs`
// with the reflectance model of the title's deferred lighting (as read
// from its programs): GGX distribution, height-correlated Smith
// visibility, Schlick's Fresnel with a reflectance at grazing angles
// taken from the one at normal incidence, and a Burley diffuse with
// retro-reflection. Light: one sun with cascaded shadows, and the sky as
// image-based light (irradiance and prefiltered reflections made by
// `ibl.wgsl`), occluded by the screen-space ambient occlusion
// (`ssao.wgsl`). Colours are linear; the picture is tone-mapped when it
// is put on the window (`composite.wgsl`). Depth is reversed (1 at the
// near plane, 0 at the far) in a 32-bit float buffer.

struct FrameUniforms {
    // The camera to clip space, columns first, depth reversed.
    clip: mat4x4<f32>,
    // The world to each shadow cascade's clip space.
    shadow: array<mat4x4<f32>, 3>,
    // xyz the eye, w the exposure.
    eye: vec4<f32>,
    // xyz toward the sun, w its strength.
    sun: vec4<f32>,
    // rgb the sun's colour, a the sky light's strength.
    sun_colour: vec4<f32>,
    // The far end of each cascade along the view, w their count.
    splits: vec4<f32>,
    // x the families' shading on, y the emissive materials' scale (0
    // unlit; 1 lit under the fixed day and night, cd/m² per unit under
    // the timecycle), z grime level, w flat.
    switches: vec4<f32>,
    // The target's width and height and their inverses.
    screen: vec4<f32>,
    // xyz the direction looked in, w the ambient occlusion's strength.
    forward: vec4<f32>,
    // x the lights that light surfaces (the first of `lights`), y the
    // lights drawn as glows (all of them), z what their colours are
    // multiplied by (1, or candela per unit under the timecycle), w the
    // share of the sky's light that reaches what stands indoors (1 under
    // the fixed day and night).
    lights: vec4<f32>,
}

// A light near the eye: its place and reach in metres, its colour as
// linear light at a metre's distance, its kind (1 point, 2 spot, 4
// capsule; spots and capsules are lit as points here).
struct PointLight {
    place: vec4<f32>,
    colour: vec4<f32>,
}

// What changes per drawn part.
struct PartUniforms {
    // The tint (rgb, as picked: sRGB) and whether it applies (a).
    tint: vec4<f32>,
    // The material's values: bumpiness, specular scale, fresnel, hard alpha.
    values: vec4<f32>,
    family: u32,
    // Bit n: texture slot n is bound (colour, layer, grime, normal,
    // specular, emissive, packed, detail, palette); bit 8 hair cards
    // (the palette's bit is 9).
    flags: u32,
    // 0 the solid pass, 1 the blended; a shadow pass's cascade.
    pass_: u32,
    // Bit 0 the wireframe; bits 8 to 15 a garment's layer.
    wire: u32,
    // x the material's emissive multiplier.
    more: vec4<f32>,
}

@group(0) @binding(0) var<uniform> frame: FrameUniforms;
@group(0) @binding(1) var linear_repeat: sampler;
@group(0) @binding(2) var linear_clamp: sampler;
@group(0) @binding(3) var shadow_compare: sampler_comparison;
@group(0) @binding(4) var shadow_map: texture_depth_2d_array;
@group(0) @binding(5) var irradiance: texture_cube<f32>;
@group(0) @binding(6) var prefiltered: texture_cube<f32>;
@group(0) @binding(7) var env_lut: texture_2d<f32>;
@group(0) @binding(8) var ambient_occlusion: texture_2d<f32>;
@group(0) @binding(9) var<storage, read> lights: array<PointLight>;
@group(1) @binding(0) var t_colour: texture_2d<f32>;
@group(1) @binding(1) var t_layer: texture_2d<f32>;
@group(1) @binding(2) var t_dirt: texture_2d<f32>;
@group(1) @binding(3) var t_normal: texture_2d<f32>;
@group(1) @binding(4) var t_specular: texture_2d<f32>;
@group(1) @binding(5) var t_emissive: texture_2d<f32>;
@group(1) @binding(6) var t_packed: texture_2d<f32>;
@group(1) @binding(7) var t_detail: texture_2d<f32>;
@group(1) @binding(8) var t_palette: texture_2d<f32>;
// A four-layer material's (`look::Uber`): colours, normal maps, surface
// maps (green the roughness, blue the height) of layers 0 to 3, the mask.
@group(1) @binding(9) var t_colour0: texture_2d<f32>;
@group(1) @binding(10) var t_colour1: texture_2d<f32>;
@group(1) @binding(11) var t_colour2: texture_2d<f32>;
@group(1) @binding(12) var t_colour3: texture_2d<f32>;
@group(1) @binding(13) var t_normal0: texture_2d<f32>;
@group(1) @binding(14) var t_normal1: texture_2d<f32>;
@group(1) @binding(15) var t_normal2: texture_2d<f32>;
@group(1) @binding(16) var t_normal3: texture_2d<f32>;
@group(1) @binding(17) var t_surface0: texture_2d<f32>;
@group(1) @binding(18) var t_surface1: texture_2d<f32>;
@group(1) @binding(19) var t_surface2: texture_2d<f32>;
@group(1) @binding(20) var t_surface3: texture_2d<f32>;
@group(1) @binding(21) var t_mask: texture_2d<f32>;
@group(1) @binding(22) var t_overlay: texture_2d<f32>;

// A four-layer material's values (one component per layer where not
// said): two coordinate transforms (scale xy, offset zw), which a layer
// takes (1 the first), the bumpiness, and the height blend's contrast,
// threshold and softness.
struct UberValues {
    transform_a: vec4<f32>,
    transform_b: vec4<f32>,
    uv_set: vec4<f32>,
    bumpiness: vec4<f32>,
    contrast: vec4<f32>,
    threshold: vec4<f32>,
    softness: vec4<f32>,
    // The overlay's mode (1 multiply, else by the colour's luminance),
    // intensity and amount; the tint's mode (1 multiply, else by
    // luminance), scale and amount; switches: tint, the overlay masked by
    // the surface map's alpha, the tint so masked, the overlay's set.
    overlay_mode: vec4<f32>,
    overlay_intensity: vec4<f32>,
    overlay_amount: vec4<f32>,
    tint_mode: vec4<f32>,
    tint_scale: vec4<f32>,
    tint_amount: vec4<f32>,
    switches: vec4<f32>,
}
@group(1) @binding(23) var<uniform> uber: UberValues;
var<immediate> part: PartUniforms;

const PLAIN: u32 = 0u;
const PAINT: u32 = 1u;
const CHROME: u32 = 2u;
const GLASS: u32 = 3u;
const LAMP: u32 = 4u;
const RUBBER: u32 = 5u;
const DECAL: u32 = 6u;
const SKIN: u32 = 7u;
const HAIR: u32 = 8u;
const EYE: u32 = 9u;
const CLOTH: u32 = 10u;
const JEWEL: u32 = 11u;
const GUN: u32 = 12u;
const LENS: u32 = 13u;
const FOLIAGE: u32 = 14u;
const COAT: u32 = 15u;
const WATER: u32 = 16u;

const PI: f32 = 3.14159265;
// Added to an instance's palette row when it stands indoors (`view3d.rs`).
const INDOORS: f32 = 256.0;
// The share of the direct light's illuminance bounced about a room.
const INDOOR_BOUNCE: f32 = 0.02;
const AMBIENT: f32 = 0.38;
// Mips of the prefiltered sky (roughness 0 to 1).
const PREFILTER_MIPS: f32 = 5.0;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv2: vec2<f32>,
    @location(4) shade: vec2<f32>,
    // The tangent, the bitangent's sign fourth (zero where the mesh has
    // none); the first colour stream.
    @location(9) tangent: vec4<f32>,
    @location(10) colour: vec4<f32>,
    // The second colour stream (red how much of a second layer shows; a
    // four-layer material's weights with their share in alpha).
    @location(11) second: vec4<f32>,
}

struct Instance {
    @location(5) row0: vec4<f32>,
    @location(6) row1: vec4<f32>,
    @location(7) row2: vec4<f32>,
    @location(8) colour: vec4<f32>,
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) uv2: vec2<f32>,
    @location(3) shade: vec2<f32>,
    @location(4) world: vec3<f32>,
    @location(5) colour: vec4<f32>,
    @location(6) tangent: vec4<f32>,
    @location(7) stream: vec4<f32>,
    @location(8) second: vec4<f32>,
}

fn place(i: Instance, p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(i.row0, q), dot(i.row1, q), dot(i.row2, q));
}

fn turn(i: Instance, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(i.row0.xyz, v), dot(i.row1.xyz, v), dot(i.row2.xyz, v));
}

// A strand's ribbon turned to face `toward` (a unit direction to the
// eye or the sun), as the title's strand program draws its strands: the
// vertex lies on the strand (`normal` its direction, `uv2.x` the signed
// half width) and moves across it, square to the strand and to
// `toward`; the ribbon's normal faces `toward`. Marked by `shade.x` < 0
// (`hair.rs`, `facing_ribbons`). The world place and the normal.
fn facing_strand(world: vec3<f32>, along: vec3<f32>, half_width: f32, toward: vec3<f32>) -> array<vec3<f32>, 2> {
    let t = normalize(along);
    var side = cross(t, toward);
    if dot(side, side) < 1e-10 {
        side = cross(t, vec3<f32>(0.0, 0.0, 1.0));
    }
    side = normalize(side);
    return array<vec3<f32>, 2>(world + side * half_width, normalize(cross(side, t)));
}

@vertex
fn vs_main(v: Vertex, i: Instance) -> Varyings {
    var out: Varyings;
    var world = place(i, v.position);
    out.normal = turn(i, v.normal);
    out.tangent = vec4<f32>(turn(i, v.tangent.xyz), v.tangent.w);
    out.stream = v.colour;
    out.second = v.second;
    if v.shade.x < 0.0 {
        let faced = facing_strand(world, out.normal, v.uv2.x, normalize(frame.eye.xyz - world));
        world = faced[0];
        out.normal = faced[1];
    }
    out.uv = v.uv;
    out.uv2 = v.uv2;
    out.shade = vec2<f32>(max(v.shade.x, 0.0), v.shade.y);
    out.world = world;
    out.colour = i.colour;
    out.position = frame.clip * vec4<f32>(world, 1.0);
    // An outer garment is drawn as if 6 mm nearer per layer (the depth
    // is reversed: nearer is greater).
    let layer = f32((part.wire >> 8u) & 0xffu);
    out.position.z *= 1.0 + layer * 0.006 / max(out.position.w, 1e-3);
    return out;
}

// Into a shadow cascade (`part.pass_`).
@vertex
fn vs_shadow(v: Vertex, i: Instance) -> Varyings {
    var out: Varyings;
    var world = place(i, v.position);
    out.normal = turn(i, v.normal);
    out.tangent = vec4<f32>(0.0);
    out.stream = v.colour;
    out.second = v.second;
    if v.shade.x < 0.0 {
        let faced = facing_strand(world, out.normal, v.uv2.x, normalize(frame.sun.xyz));
        world = faced[0];
        out.normal = faced[1];
    }
    out.uv = v.uv;
    out.uv2 = v.uv2;
    out.shade = vec2<f32>(max(v.shade.x, 0.0), v.shade.y);
    out.world = world;
    out.colour = i.colour;
    out.position = frame.shadow[min(part.pass_, 2u)] * vec4<f32>(world, 1.0);
    return out;
}

// A model of points alone (the flat mode, markers).
@vertex
fn vs_points(@location(0) position: vec3<f32>, i: Instance) -> Varyings {
    var out: Varyings;
    let world = place(i, position);
    out.normal = vec3<f32>(0.0, 0.0, 1.0);
    out.tangent = vec4<f32>(0.0);
    out.stream = vec4<f32>(1.0);
    out.second = vec4<f32>(0.0);
    out.uv = vec2<f32>(0.0);
    out.uv2 = vec2<f32>(0.0);
    out.shade = vec2<f32>(1.0);
    out.world = world;
    out.colour = i.colour;
    out.position = frame.clip * vec4<f32>(world, 1.0);
    return out;
}

fn has(bit: u32) -> bool {
    return (part.flags & (1u << bit)) != 0u;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    let k = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(k, vec3<f32>(1.0 / 2.4)) - 0.055, k * 12.92, k <= vec3<f32>(0.0031308));
}

// A garment's colour through its tint palette (read from the title's
// character program): the colour texture's green is the column, the
// part's rows (`more.yzw`, -1 none) the rows; the second row's texel is
// blended in by the texture's red, the third's by its blue. Point
// samples (whole texels), linear colour.
fn palette_texel(column: f32, row: f32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(t_palette));
    let x = clamp(i32(column * f32(size.x)), 0, size.x - 1);
    let y = clamp(i32(row), 0, size.y - 1);
    return textureLoad(t_palette, vec2<i32>(x, y), 0).rgb;
}

fn garment_palette(coordinates: vec3<f32>) -> vec3<f32> {
    let rows = part.more.yzw;
    var c = palette_texel(coordinates.g, rows.x);
    if rows.y >= 0.0 && rows.y != rows.x {
        c = mix(c, palette_texel(coordinates.g, rows.y), coordinates.r);
    }
    if rows.z >= 0.0 {
        c = mix(c, palette_texel(coordinates.g, rows.z), coordinates.b);
    }
    return c;
}

// The colour that the composite's tone curve (`composite.wgsl`) turns
// into `c`: the flat and plain paths come out as they were.
fn untonemapped(c: vec3<f32>) -> vec3<f32> {
    let y = clamp(c, vec3<f32>(0.0), vec3<f32>(0.98));
    let qa = 2.43 * y - 2.51;
    let qb = 0.59 * y - 0.03;
    let qc = 0.14 * y;
    return (-qb - sqrt(max(qb * qb - 4.0 * qa * qc, vec3<f32>(0.0)))) / (2.0 * qa);
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// ---- The title's reflectance model ----

fn d_ggx(noh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = noh * noh * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}

// Height-correlated Smith visibility (the 1/(4 NoL NoV) folded in).
fn v_smith(nov: f32, nol: f32, a: f32) -> f32 {
    let a2 = a * a;
    let v = nol * sqrt(nov * nov * (1.0 - a2) + a2);
    let l = nov * sqrt(nol * nol * (1.0 - a2) + a2);
    return 0.5 / max(v + l, 1e-5);
}

// The reflectance at grazing angles: 1 for anything but the darkest.
fn f90_of(f0: vec3<f32>) -> f32 {
    return clamp(16.5 * (f0.r + f0.g + f0.b), 0.0, 1.0);
}

fn f_schlick(f0: vec3<f32>, f90: f32, voh: f32) -> vec3<f32> {
    let p = pow(1.0 - voh, 5.0);
    return f0 + (vec3<f32>(f90) - f0) * p;
}

// Burley's diffuse with retro-reflection, renormalised; `a` = roughness².
fn diffuse_burley(nol: f32, nov: f32, loh: f32, a: f32) -> f32 {
    let fl = pow(1.0 - nol, 5.0);
    let fv = pow(1.0 - nov, 5.0);
    let rr = 2.0 * a * loh * loh;
    let lambert = (1.0 + (0.5 * a - 1.0) * fl) * (1.0 + (0.5 * a - 1.0) * fv);
    let retro = rr * (fl + fv + fl * fv * (rr - 1.0));
    return (1.0 / PI - 0.10750 * a) * (lambert + retro);
}

// What a surface is for the lighting: the title's G-buffer quantities.
struct Surface {
    albedo: vec3<f32>,
    // Reflectance at normal incidence.
    f0: vec3<f32>,
    // Perceptual roughness (1 - gloss).
    roughness: f32,
    normal: vec3<f32>,
    // Occlusion of the sky light (the mesh's and the material's).
    occlusion: f32,
    emissive: vec3<f32>,
    alpha: f32,
}

// The reflectance of a dielectric: 0.04 scaled by one plus the
// material's `fresnel`, lowered for the darkest albedos.
fn dielectric_f0(albedo: vec3<f32>, fresnel: f32, specular: f32) -> vec3<f32> {
    let base = clamp(0.04 * (1.0 + fresnel), 0.0, 1.0);
    let dark = clamp((max(albedo.r, max(albedo.g, albedo.b)) - 0.01) / 0.07, 0.0, 1.0);
    return vec3<f32>(base * dark * specular);
}

// The sun's light on a surface through one lobe of the model.
struct Lobes {
    diffuse: vec3<f32>,
    specular: vec3<f32>,
}

fn sun_light(s: Surface, l: vec3<f32>, v: vec3<f32>, wrap: vec3<f32>) -> Lobes {
    let n = s.normal;
    let h = normalize(l + v);
    let nol_raw = dot(n, l);
    let nol = clamp(nol_raw, 0.0, 1.0);
    let nov = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let noh = clamp(dot(n, h), 0.0, 1.0);
    let voh = clamp(dot(v, h), 0.0, 1.0);
    let loh = clamp(dot(l, h), 0.0, 1.0);
    let a = max(0.001, s.roughness * s.roughness);
    let f = f_schlick(s.f0, f90_of(s.f0), voh);
    let spec = f * d_ggx(noh, a) * v_smith(nov, nol, a) * nol;
    // Skin's light reaches round the terminator, red the farthest.
    let wrapped = clamp((vec3<f32>(nol_raw) + wrap) / (1.0 + wrap), vec3<f32>(0.0), vec3<f32>(1.0));
    let diff = diffuse_burley(max(nol, 0.05), nov, loh, a) * (vec3<f32>(1.0) - f) * wrapped;
    var out: Lobes;
    out.diffuse = diff;
    out.specular = spec;
    return out;
}

// The nearest lights on a surface, each through the same lobes as the
// sun, falling off as the inverse square of the distance, eased to
// nothing at the light's reach.
fn point_lights(s: Surface, world: vec3<f32>, v: vec3<f32>, wrap: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = u32(frame.lights.x);
    for (var k = 0u; k < count; k++) {
        let light = lights[k];
        let to_light = light.place.xyz - world;
        let d2 = max(dot(to_light, to_light), 0.04);
        let reach = light.place.w;
        let window = clamp(1.0 - (d2 * d2) / (reach * reach * reach * reach), 0.0, 1.0);
        if window <= 0.0 {
            continue;
        }
        let lobes = sun_light(s, to_light * inverseSqrt(d2), v, wrap);
        sum += (s.albedo * lobes.diffuse + lobes.specular) * light.colour.rgb * frame.lights.z * (window * window / d2);
    }
    return sum;
}

// ---- Light from the sky ----

fn sky_specular(r: vec3<f32>, roughness: f32) -> vec3<f32> {
    return textureSampleLevel(prefiltered, linear_clamp, r, roughness * PREFILTER_MIPS).rgb;
}

// The title's environment table: x scale and y bias of the reflectance,
// z the diffuse's integral, w the sheen's.
fn env_terms(nov: f32, roughness: f32) -> vec4<f32> {
    return textureSampleLevel(env_lut, linear_clamp, vec2<f32>(nov, roughness), 0.0);
}

// ---- Shadows ----

fn cascade_of(world: vec3<f32>) -> u32 {
    let along = dot(world - frame.eye.xyz, frame.forward.xyz);
    var c = 0u;
    let count = u32(frame.splits.w);
    if count > 1u && along > frame.splits.x {
        c = 1u;
    }
    if count > 2u && along > frame.splits.y {
        c = 2u;
    }
    return c;
}

fn sun_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if frame.splits.w < 0.5 {
        return 1.0;
    }
    let c = cascade_of(world);
    // Pushed out along the normal by a share of the cascade's texel.
    let texel = 2.0 / (length(frame.shadow[c][0].xyz) * 2048.0);
    let moved = world + n * texel * 1.5;
    let p = frame.shadow[c] * vec4<f32>(moved, 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || p.z > 1.0 || p.z < 0.0 {
        return 1.0;
    }
    // Reversed depth: lit where the stored depth is not nearer the sun.
    let step = 1.0 / 2048.0;
    var lit = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            lit += textureSampleCompareLevel(shadow_map, shadow_compare, uv + vec2<f32>(f32(x), f32(y)) * step, i32(c), p.z + 0.0005);
        }
    }
    return lit / 9.0;
}

// ---- The surfaces of the families ----

struct Sampled {
    colour: vec4<f32>,
    layer: vec4<f32>,
    dirt: vec4<f32>,
    normal: vec4<f32>,
    specular: vec4<f32>,
    emissive: vec4<f32>,
    packed: vec4<f32>,
    detail: vec4<f32>,
}

fn sample_all(uv: vec2<f32>, uv2: vec2<f32>) -> Sampled {
    var s: Sampled;
    s.colour = textureSample(t_colour, linear_repeat, uv);
    s.layer = textureSample(t_layer, linear_repeat, uv2);
    s.dirt = textureSample(t_dirt, linear_repeat, uv);
    s.normal = textureSample(t_normal, linear_repeat, uv);
    s.specular = textureSample(t_specular, linear_repeat, uv);
    s.emissive = textureSample(t_emissive, linear_repeat, uv);
    s.packed = textureSample(t_packed, linear_repeat, uv);
    s.detail = textureSample(t_detail, linear_repeat, uv);
    return s;
}

// A four-layer material's layers blended as its programs blend them
// (`look::Uber`): the mask's red, green and blue weigh layers 0 to 2,
// what is left layer 3; each weight is sharpened by its layer's height
// (above a threshold, times a contrast, raised to a power its softness
// gives), then all are made to sum to one. The colour, the normal and
// the roughness blend by these weights and go on as the plain path's
// colour, normal map and specular map (no metal).
fn uber_layer_uv(k: u32, uv: vec2<f32>, uv2: vec2<f32>) -> vec2<f32> {
    if uber.uv_set[k] == 1.0 {
        return uv * uber.transform_a.xy + uber.transform_a.zw;
    }
    return uv2 * uber.transform_b.xy + uber.transform_b.zw;
}

// A layer's colour tinted by the first colour stream and with the overlay
// laid over it (traced in the four-layer programs): the tint is the
// stream's colour by a scale, multiplied in or by the colour's luminance,
// by an amount (masked by the surface map's alpha where asked); the
// overlay by its intensity, multiplied in or by luminance, by its amount
// (so masked where asked); the stream's alpha takes the overlay away.
fn uber_layer_colour(k: u32, albedo: vec3<f32>, surface_alpha: f32, first: vec4<f32>, overlay: vec3<f32>) -> vec3<f32> {
    let tint = uber.tint_scale[k] * to_linear(first.rgb);
    let tinted = select(tint * luminance(albedo), clamp(albedo * tint, vec3<f32>(0.0), vec3<f32>(1.0)), uber.tint_mode[k] == 1.0);
    let amount = select(uber.tint_amount[k], clamp(surface_alpha * uber.tint_amount[k], 0.0, 1.0), uber.switches.z != 0.0);
    let base = select(albedo, mix(albedo, tinted, amount), uber.switches.x != 0.0);
    let d = uber.overlay_intensity[k] * overlay;
    let laid = select(luminance(base) * d, base * d, uber.overlay_mode[k] == 1.0);
    let cover = select(uber.overlay_amount[k], clamp(surface_alpha * uber.overlay_amount[k], 0.0, 1.0), uber.switches.y != 0.0);
    return mix(mix(base, laid, cover), base, first.a);
}

fn uber_sample(t: Sampled, uv: vec2<f32>, uv2: vec2<f32>, second: vec4<f32>, first: vec4<f32>) -> Sampled {
    let uv0 = uber_layer_uv(0u, uv, uv2);
    let uv1 = uber_layer_uv(1u, uv, uv2);
    let uv2_ = uber_layer_uv(2u, uv, uv2);
    let uv3 = uber_layer_uv(3u, uv, uv2);
    let surface = array<vec4<f32>, 4>(
        textureSample(t_surface0, linear_repeat, uv0),
        textureSample(t_surface1, linear_repeat, uv1),
        textureSample(t_surface2, linear_repeat, uv2_),
        textureSample(t_surface3, linear_repeat, uv3),
    );
    let colour = array<vec4<f32>, 4>(
        textureSample(t_colour0, linear_repeat, uv0),
        textureSample(t_colour1, linear_repeat, uv1),
        textureSample(t_colour2, linear_repeat, uv2_),
        textureSample(t_colour3, linear_repeat, uv3),
    );
    let normal = array<vec4<f32>, 4>(
        textureSample(t_normal0, linear_repeat, uv0),
        textureSample(t_normal1, linear_repeat, uv1),
        textureSample(t_normal2, linear_repeat, uv2_),
        textureSample(t_normal3, linear_repeat, uv3),
    );
    // The mask's weights, toward the second colour stream's by its alpha.
    let m = textureSample(t_mask, linear_repeat, uv).rgb;
    let from_mask = vec4<f32>(m, clamp(1.0 - m.r - m.g - m.b, 0.0, 1.0));
    let c = second.rgb;
    let from_vertices = vec4<f32>(c, clamp(1.0 - c.r - c.g - c.b, 0.0, 1.0));
    let mask = mix(from_mask, from_vertices, second.a);
    var sharpened = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        sharpened[k] = clamp(max(0.01, (surface[k].b - uber.threshold[k]) * uber.contrast[k]) * mask[k], 0.0, 1.0);
    }
    let most = max(max(max(sharpened.x, sharpened.y), max(sharpened.z, sharpened.w)), 1e-4);
    var weights = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let power = 20.0 - 19.0 * clamp((uber.softness[k] - 0.2) * 1.7544, 0.0, 1.0);
        weights[k] = max(pow(sharpened[k] / most, power) - 0.001, 0.0);
    }
    weights = weights / max(dot(weights, vec4<f32>(1.0)), 1e-4);
    let overlay = textureSample(t_overlay, linear_repeat, select(uv2, uv, uber.switches.w == 1.0)).rgb;
    var out = t;
    var albedo = vec3<f32>(0.0);
    var slope = vec2<f32>(0.0);
    var roughness = 0.0;
    for (var k = 0u; k < 4u; k++) {
        albedo += uber_layer_colour(k, colour[k].rgb, surface[k].a, first, overlay) * weights[k];
        // Each layer's slope scaled by its own bumpiness.
        slope += (normal[k].rg * 2.0 - 1.0) * select(1.0, uber.bumpiness[k], uber.bumpiness[k] > 0.0) * weights[k];
        roughness += surface[k].g * weights[k];
    }
    out.colour = vec4<f32>(albedo, 1.0);
    out.normal = vec4<f32>(clamp(slope * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0, 1.0);
    out.specular = vec4<f32>(0.0, roughness, 0.0, 1.0);
    return out;
}

// Parallax (bit 15, the `pxm` shaders; traced in their pixel programs):
// the coordinates are marched along the view in the tangent frame over the
// height in the packed map's blue, from the top down in up to fifteen
// even steps (fewer as the view stands up from the surface), stopping at
// the first height above the ray; the shift is the height scale times
// the view's slope (the material's values fourth: bumpiness.x scale,
// .y bias), faded out from 3 to 18 metres away.
fn parallax_uv(uv: vec2<f32>, world: vec3<f32>, normal: vec3<f32>, tangent: vec4<f32>) -> vec2<f32> {
    if !has(15u) || tangent.w == 0.0 {
        return uv;
    }
    let n = normalize(normal);
    let t = normalize(tangent.xyz - n * dot(n, tangent.xyz));
    let b = cross(n, t) * tangent.w;
    let to_eye = frame.eye.xyz - world;
    let fade = 1.0 - clamp((length(to_eye) - 3.0) / 15.0, 0.0, 1.0);
    let v = normalize(to_eye);
    let along = vec3<f32>(dot(v, t), dot(v, b), dot(v, n));
    let steps = floor(15.0 - 14.0 * clamp(abs(along.z), 0.0, 1.0));
    // v grows down the texture, against the bitangent.
    let shift = vec2<f32>(along.x, -along.y) / max(along.z, 0.1) * uber.bumpiness.x * fade;
    let dx = dpdx(uv);
    let dy = dpdy(uv);
    var height = 1.0;
    var at = uv;
    for (var k = 0; k < 15; k++) {
        if f32(k) >= steps || fade <= 0.0 {
            break;
        }
        if textureSampleGrad(t_packed, linear_repeat, at, dx, dy).b >= height {
            break;
        }
        height -= 1.0 / steps;
        at -= shift / steps;
    }
    // The bias as further depth along the view (the trace leaves its
    // exact use open).
    return at - shift * uber.bumpiness.y;
}

// A two-layer material's second layer's share (traced in standard_2lyr's
// programs): the second colour stream's red, hardened by the softness
// (1 / softness², toward a step), scaled by the intensity (at most 3) and
// offset (bit 14; the material's values third: uv_set = softness,
// intensity, offset). Without bit 14 the red as it is.
fn layer_share(red: f32) -> f32 {
    if !has(14u) {
        return red;
    }
    let softness = uber.uv_set.x;
    let k = 1.0 / max(softness * softness, 0.001);
    let hardened = clamp(red / max(0.01, k + (1.0 - k) * red), 0.0, 1.0);
    return clamp(hardened * min(uber.uv_set.y, 3.0) + uber.uv_set.z, 0.0, 1.0);
}

// A dirt shader's dirt (bit 12; `look::with_dirt`; the material's values
// where a four-layer material's are: transform_a = bias xy, factor,
// colour intensity; transform_b.xyz = roughness, overlay, threshold).
// What it gives: the dirt's colour (rgb) and how much shows (a).
fn dirt_cover(uv2: vec2<f32>, vertex_alpha: f32) -> vec4<f32> {
    if !has(12u) {
        return vec4<f32>(0.0);
    }
    let d = textureSample(t_dirt, linear_repeat, uv2 + uber.transform_a.xy);
    let level = uber.transform_a.z;
    let m = d.a * vertex_alpha;
    var amount = m * level;
    if uber.transform_b.z != 0.0 {
        amount = clamp(m - 1.0 + level, 0.0, 1.0);
    }
    return vec4<f32>(d.rgb, amount);
}

fn dirt_colour(albedo: vec3<f32>, dirt: vec4<f32>) -> vec3<f32> {
    if !has(12u) {
        return albedo;
    }
    let w = clamp(uber.transform_a.w * dirt.a, 0.0, 1.0);
    var toward = dirt.rgb;
    if uber.transform_b.y != 0.0 {
        let base = mix(albedo, vec3<f32>(luminance(albedo)), w);
        toward = select(1.0 - 2.0 * (1.0 - toward) * (1.0 - base), 2.0 * toward * base, toward < vec3<f32>(0.5));
    }
    return mix(albedo, toward, w);
}

fn dirt_roughness(dirt: vec4<f32>) -> f32 {
    return select(0.0, uber.transform_b.x * dirt.a, has(12u));
}

// The normal map: x and y from its first two channels, z made from
// them before the material's bumpiness scales the slope (as the title's
// programs decode it), in the frame of the mesh's tangent `t` (its
// bitangent the sign times the normal crossed with it: up the texture,
// v growing downward), else in the frame of the surface's slopes and of
// its coordinates across the screen.
fn mapped_normal(n: vec3<f32>, t: vec4<f32>, texel: vec4<f32>, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> vec3<f32> {
    var xy = texel.rg * 2.0 - 1.0;
    let z = sqrt(max(1e-4, 1.0 - dot(xy, xy)));
    xy *= part.values.x;
    var tangent: vec3<f32>;
    var bitangent: vec3<f32>;
    if dot(t.xyz, t.xyz) > 0.25 {
        tangent = normalize(t.xyz - n * dot(n, t.xyz));
        bitangent = cross(n, tangent) * select(1.0, -1.0, t.w < 0.0);
    } else {
        let dp2perp = cross(dp2, n);
        let dp1perp = cross(n, dp1);
        let along_u = dp2perp * duv1.x + dp1perp * duv2.x;
        let along_v = dp2perp * duv1.y + dp1perp * duv2.y;
        let scale = inverseSqrt(max(max(dot(along_u, along_u), dot(along_v, along_v)), 1e-20));
        tangent = along_u * scale;
        bitangent = -along_v * scale;
    }
    let bent = tangent * xy.x + bitangent * xy.y + n * z;
    if dot(bent, bent) < 1e-10 {
        return n;
    }
    return normalize(bent);
}

// The sea's normal: a few waves across the flat surface, each faded out
// where it is finer than the pixel's footprint (`footprint` metres), so
// the far sea does not shimmer.
fn water_normal(world: vec3<f32>, n: vec3<f32>, footprint: f32) -> vec3<f32> {
    let p = world.xy;
    var slope = vec2<f32>(0.0);
    let waves = array<vec4<f32>, 4>(
        vec4<f32>(0.8, 0.6, 0.35, 0.020),
        vec4<f32>(-0.4, 0.9, 0.9, 0.012),
        vec4<f32>(0.95, -0.3, 2.3, 0.006),
        vec4<f32>(-0.7, -0.7, 5.1, 0.003),
    );
    for (var k = 0; k < 4; k++) {
        let w = waves[k];
        let phase = dot(p, w.xy) * w.z;
        let resolved = exp(-4.0 * (w.z * footprint) * (w.z * footprint));
        slope += w.xy * w.z * w.w * cos(phase) * 6.0 * resolved;
    }
    return normalize(vec3<f32>(-slope, 1.0) * select(1.0, -1.0, n.z < 0.0));
}

// A cheap hash for the paint's flakes.
fn hash2(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<f32>(dot(p, vec2<f32>(127.1, 311.7)), dot(p, vec2<f32>(269.5, 183.3)));
    return fract(sin(q) * 43758.5453);
}

// Value noise in 0..1 over a lattice: smooth between hashed corners.
fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash2(i).x;
    let b = hash2(i + vec2<f32>(1.0, 0.0)).x;
    let c = hash2(i + vec2<f32>(0.0, 1.0)).x;
    let d = hash2(i + vec2<f32>(1.0, 1.0)).x;
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Skin's fine relief where no map gives it (a head names no textures,
// so neither its normal map nor its pores are known): a slope from a
// fine noise over the texture coordinates (pores some 2 mm apart on a
// head's unwrap), as a normal-map texel, faded out where the noise is
// finer than the pixel so it does not shimmer.
fn skin_pores(uv: vec2<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> vec4<f32> {
    let cells = 320.0;
    let footprint = max(length(duv1), length(duv2)) * cells;
    let fade = clamp(1.5 - footprint, 0.0, 1.0);
    let e = 0.35;
    let p = uv * cells;
    let gx = value_noise(p + vec2<f32>(e, 0.0)) - value_noise(p - vec2<f32>(e, 0.0));
    let gy = value_noise(p + vec2<f32>(0.0, e)) - value_noise(p - vec2<f32>(0.0, e));
    return vec4<f32>(0.5 + 0.06 * fade * gx, 0.5 + 0.06 * fade * gy, 1.0, 1.0);
}

// A tone that varies a little over the skin, as skin's does (a few
// per cent, in patches some centimetres across): the picked colour
// alone reads as plastic.
fn skin_mottle(uv: vec2<f32>) -> vec3<f32> {
    let blotch = value_noise(uv * 18.0) * 0.6 + value_noise(uv * 47.0) * 0.4;
    // Redder where the patch is darker (blood under thin skin).
    return mix(vec3<f32>(1.03, 0.99, 0.98), vec3<f32>(0.97, 0.98, 0.99), blotch);
}

// The direction of a hair's strands across the surface: along the
// texture's v (hair cards run root to tip down the texture).
fn strand_direction(n: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> vec3<f32> {
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    let along = b - n * dot(n, b);
    if dot(along, along) < 1e-12 {
        return normalize(cross(n, vec3<f32>(0.0, 0.0, 1.0)) + vec3<f32>(1e-3, 0.0, 0.0));
    }
    return normalize(along);
}

// Kajiya and Kay's strand highlight about tangent `t` shifted along the
// normal by `shift`.
fn strand_highlight(t: vec3<f32>, n: vec3<f32>, h: vec3<f32>, shift: f32, power: f32) -> f32 {
    let shifted = normalize(t + n * shift);
    let toh = dot(shifted, h);
    let sinth = sqrt(max(0.0, 1.0 - toh * toh));
    return smoothstep(-1.0, 0.0, toh) * pow(sinth, power);
}

// The tint palette's colour for the colour stream's blue `blue` and the
// placement's row `row`, as the title's mesh program (`MS_VS_Transform`)
// reads it: the palette's width tells its shape (the low three bits k:
// rows of 256 >> k entries, the rows the width over that), the row is
// clamped to the last, the column is the blue in 255ths rounded.
fn palette_tint(blue: f32, row: f32) -> vec3<f32> {
    let width = textureDimensions(t_palette).x;
    let k = width & 7u;
    let entries = 256u >> k;
    let rows = max(width >> (8u - k), 1u);
    let row_index = min(u32(max(row, 0.0) + 0.5), rows - 1u);
    let column = u32(blue * 255.0 + 0.5);
    let at = min(row_index * entries + column, width - 1u);
    return textureLoad(t_palette, vec2<u32>(at, 0u), 0).rgb;
}

// The strands cut out of a hair card (`hair.rs`): across it (its first
// coordinate, offset per card) thin strands, thinner toward the tip
// (its second coordinate), each ending at its own length. The coverage
// and a brightness per strand.
fn strand_cover(uv: vec2<f32>) -> vec2<f32> {
    let x = uv.x * 7.0;
    let id = floor(x);
    let f = fract(x) - 0.5;
    let r = hash2(vec2<f32>(id, 3.7));
    let half_width = mix(0.5, 0.2, uv.y) * mix(0.75, 1.0, r.x);
    let body = 1.0 - smoothstep(half_width * 0.6, half_width, abs(f));
    let tip = 1.0 - smoothstep(0.7 + 0.3 * r.y - 0.25, 0.7 + 0.3 * r.y, uv.y);
    return vec2<f32>(body * tip, mix(0.75, 1.2, r.y));
}

// The cut a texture's alpha makes: hair and decals keep their soft
// edges for the blended pass; the rest is cut at 0.19 (or half for a
// material whose alpha is hard).
// Whether a cut-out surface's pixel is cut away (the title's alpha test,
// traced in its programs): `hardalphablend` (values.w) eases the colour's
// alpha toward a hard step at one half, less so where the texture is read
// at a coarser level, and the pixel goes where an interleaved gradient
// noise stands above that alpha (screen-door coverage for a soft cut, a
// clean edge for a hard one; the title moves the noise each frame, here
// it stays). Hair is cut at one half; parts without bit 13 (shaders that
// are not cut-outs) are not cut.
fn cut_away(f: u32, alpha: f32, uv: vec2<f32>, pixel: vec2<f32>) -> bool {
    if !has(13u) {
        return false;
    }
    if f == HAIR {
        return alpha < 0.5;
    }
    var a = alpha;
    let hard = part.values.w;
    if hard > 0.0 {
        let texels = uv * vec2<f32>(textureDimensions(t_colour));
        let dx = dpdx(texels);
        let dy = dpdy(texels);
        let level = max(0.5 * log2(max(max(dot(dx, dx), dot(dy, dy)), 1e-8)), 0.0);
        let t = hard * clamp(1.0 - level, 0.0, 1.0);
        let width = max(1.0 - t, 1e-3);
        a = mix(a, clamp((a - (0.5 - width)) / (2.0 * width), 0.0, 1.0), t);
    }
    let noise = fract(52.98292 * fract(0.0671106 * pixel.x + 0.0058372 * pixel.y));
    return noise > a;
}

// Depth only (the depth pass and the shadows): holes are cut.
@fragment
fn fs_depth(in: Varyings) {
    let c = textureSample(t_colour, linear_repeat, in.uv);
    let f = part.family;
    if has(0u) && f != DECAL && f != GLASS && cut_away(f, c.a, in.uv, in.position.xy) {
        discard;
    }
    if has(8u) && strand_cover(in.uv).x < 0.3 {
        discard;
    }
}

// The face's own normal, turned toward the eye, and a fixed sun.
@fragment
fn fs_flat(in: Varyings) -> @location(0) vec4<f32> {
    var n = normalize(cross(dpdx(in.world), dpdy(in.world)));
    if dot(n, frame.eye.xyz - in.world) < 0.0 {
        n = -n;
    }
    let lit = dot(n, frame.sun.xyz);
    let light = AMBIENT + (1.0 - AMBIENT) * max(lit, 0.0) + 0.12 * max(-lit, 0.0);
    return vec4<f32>(untonemapped(to_linear(in.colour.rgb * light)), 1.0);
}

// The edges of the triangles, in one colour.
@fragment
fn fs_wire(in: Varyings) -> @location(0) vec4<f32> {
    return vec4<f32>(untonemapped(to_linear(part.tint.rgb)), 1.0);
}

// The plain path (the families' shading off): the colour lit by a sun
// and a constant ambient, as before.
fn plain_path(colour: vec3<f32>, in: Varyings) -> vec4<f32> {
    let direct = dot(normalize(in.normal), frame.sun.xyz);
    let light = AMBIENT * in.shade.y + (1.0 - AMBIENT) * max(direct, 0.0) + 0.12 * max(-direct, 0.0);
    return vec4<f32>(untonemapped(to_linear(colour * light)), 1.0);
}

@fragment
fn fs_main(in: Varyings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let studio = frame.switches.x > 0.5;
    let f = part.family;
    // Every texture is read up front, where the flow is uniform (the
    // part's flags are the same over a draw).
    let uv = parallax_uv(in.uv, in.world, in.normal, in.tangent);
    var t = sample_all(uv, in.uv2);
    if has(11u) {
        t = uber_sample(t, in.uv, in.uv2, in.second, in.stream);
    }
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    let ao_texel = textureLoad(ambient_occlusion, vec2<i32>(in.position.xy), 0).r;

    let tinted = part.tint.a > 0.5;
    let tint = to_linear(part.tint.rgb);
    let textured = has(0u);
    var colour = vec4<f32>(select(vec3<f32>(0.78), part.tint.rgb, tinted), 1.0);
    // Hair cards: the solid pass covers by the strands' coverage (alpha
    // to coverage), the blended pass lays the faint fringes over it.
    let strands = has(8u);
    let cover = strand_cover(in.uv);
    if f == HAIR && !strands && !textured && part.pass_ == 1u {
        discard;
    }
    if strands && studio {
        if (part.pass_ == 0u && cover.x < 0.3) || (part.pass_ == 1u && (cover.x >= 0.3 || cover.x < 0.02)) {
            discard;
        }
    }
    if textured {
        colour = t.colour;
        let soft = studio && (f == HAIR || f == DECAL);
        if !soft && cut_away(f, colour.a, in.uv, in.position.xy) {
            discard;
        }
        if studio && f == HAIR && ((part.pass_ == 0u) != (colour.a >= 0.5)) {
            discard;
        }
        if has(1u) {
            colour = vec4<f32>(mix(colour.rgb, t.layer.rgb, layer_share(in.shade.x)), colour.a);
        }
        if has(2u) && !has(12u) {
            let level = select(1.0, frame.switches.z, studio && f == PAINT);
            colour = vec4<f32>(colour.rgb * mix(vec3<f32>(1.0), t.dirt.rgb, level), colour.a);
        }
    }
    if !studio {
        return plain_path(colour.rgb, in);
    }
    // The colour textures are sampled through sRGB views: linear here.
    var albedo = select(to_linear(colour.rgb), colour.rgb, textured);
    if has(10u) {
        albedo = garment_palette(to_srgb(t.colour.rgb));
    } else if has(9u) {
        albedo *= palette_tint(in.stream.b, in.colour.w % INDOORS);
    }
    let dirt = dirt_cover(in.uv2, in.stream.a);
    albedo = dirt_colour(albedo, dirt);

    let v = normalize(frame.eye.xyz - in.world);
    var n = normalize(in.normal);
    if !front {
        n = -n;
    }
    let geometric = n;
    if has(3u) {
        // Seen from behind the normal is turned; the bitangent stays.
        let frame_tangent = vec4<f32>(in.tangent.xyz, in.tangent.w * select(-1.0, 1.0, front));
        n = mapped_normal(n, frame_tangent, t.normal, dp1, dp2, duv1, duv2);
    }

    var s: Surface;
    s.normal = n;
    s.occlusion = in.shade.y;
    s.emissive = vec3<f32>(0.0);
    s.alpha = 1.0;
    var metal = 0.0;
    var roughness = 0.6;
    var wrap = vec3<f32>(0.0);
    var coat = 0.0;
    var coat_roughness = 0.04;
    var sheen = 0.0;

    switch f {
        case 1u: { // paint: the picked colour, flakes, under a clear coat
            albedo = select(vec3<f32>(0.4, 0.02, 0.02), tint, tinted);
            if has(2u) {
                albedo *= mix(vec3<f32>(1.0), to_linear(t.dirt.rgb), frame.switches.z);
            }
            roughness = 0.42;
            metal = 0.15;
            coat = 1.0;
            coat_roughness = 0.035;
            // Flakes: the title tiles a three-channel flake texture at a
            // per-vehicle density (not read); here a faint tilt of the
            // normal by a fine hash, only under the coat's sharp lobe.
            let cell = hash2(floor(in.world.xy * 2400.0 + in.world.z * 977.0));
            s.normal = normalize(n + (vec3<f32>(cell, 0.5) - 0.5) * 0.04);
        }
        case 2u: { // chrome
            albedo = select(vec3<f32>(0.92, 0.91, 0.88), albedo, textured);
            metal = 1.0;
            roughness = 0.12;
        }
        case 3u, 13u: { // glass, a lens
            albedo = vec3<f32>(0.02, 0.025, 0.03);
            roughness = 0.03;
        }
        case 4u: { // lamp
            roughness = 0.2;
            if frame.switches.y > 0.0 {
                let glow = select(albedo, to_linear(t.emissive.rgb), has(5u));
                s.emissive = glow * 12.0 * max(part.more.x, 0.05) * frame.switches.y;
            }
        }
        case 5u: { // rubber
            albedo = select(vec3<f32>(0.025), albedo * 0.5, textured);
            roughness = 0.85;
        }
        case 7u: { // skin: the picked tone, light wrapped round
            // Its colour map is in no database: the picked tone, mottled.
            if !textured {
                albedo = select(vec3<f32>(0.6, 0.4, 0.3), tint, tinted) * skin_mottle(in.uv);
            }
            // Without a normal map (a head's), pores of its own.
            if !has(3u) {
                let frame_tangent = vec4<f32>(in.tangent.xyz, in.tangent.w * select(-1.0, 1.0, front));
                s.normal = mapped_normal(n, frame_tangent, skin_pores(in.uv, duv1, duv2), dp1, dp2, duv1, duv2);
            }
            // The broad lobe of skin's oily surface; a sharper one is
            // added with the sun's light below.
            roughness = 0.55;
            wrap = vec3<f32>(0.42, 0.18, 0.12);
        }
        case 8u: { // hair: strands, tinted
            albedo = select(albedo, tint, tinted && !textured);
            if textured && tinted {
                albedo = tint * (0.35 + 0.9 * luminance(albedo));
            }
            if strands {
                albedo *= cover.y * mix(0.7, 1.0, in.uv.y);
            } else if !textured {
                // A shell under the cards: the hair's colour in shadow.
                albedo *= 0.55;
                s.occlusion *= 0.6;
            }
            roughness = 0.45;
        }
        case 9u: { // eye: a wet cornea over the iris
            roughness = 0.35;
            coat = 1.0;
            coat_roughness = 0.015;
        }
        case 10u: { // cloth: the slot's colour (a garment's first map
            // is an index into per-character colours that are not read)
            if !textured || tinted {
                albedo = select(vec3<f32>(0.3), tint, tinted);
            }
            roughness = 0.82;
            sheen = 0.5;
            if has(6u) {
                // The second packed map (as the garment program reads it):
                // blue a brightness offset about a half, green how much of
                // it applies; red masks a per-character tint not read.
                let offset = clamp(albedo + vec3<f32>(2.0 * t.packed.b - 1.0), vec3<f32>(0.0), vec3<f32>(1.0));
                albedo = mix(albedo, offset, t.packed.g);
            }
        }
        case 14u: { // foliage: cut out, two-sided, lit through (below)
            roughness = 0.7;
            if has(4u) {
                roughness = clamp(t.specular.g, 0.05, 1.0);
            }
        }
        case 15u: { // a clear coat over the colour
            roughness = 0.4;
            coat = 1.0;
            coat_roughness = 0.04;
        }
        case 16u: { // water: dark, smooth, waves in its normal
            albedo = vec3<f32>(0.004, 0.018, 0.022);
            roughness = 0.04;
            s.normal = water_normal(in.world, geometric, max(length(dp1), length(dp2)));
        }
        case 11u: { // jewellery
            albedo = select(vec3<f32>(0.9, 0.75, 0.45), albedo, textured);
            metal = 1.0;
            roughness = 0.22;
        }
        case 12u: { // a weapon: `weapon_standard` as `standard` (its colour,
            // the specular map's red the metalness and green the
            // roughness); the `weapon` shader (its first map an index into
            // per-weapon colours not read) in the picked finish
            if !textured {
                albedo = select(vec3<f32>(0.03), tint, tinted);
            }
            metal = 0.6;
            roughness = 0.38;
            // `weapon_standard`'s specular map is metalness and roughness;
            // the `weapon` shader's (it has no colour) is its region ids.
            if has(4u) && textured {
                metal = t.specular.r;
                roughness = clamp(t.specular.g, 0.02, 1.0);
            }
            if has(5u) {
                s.emissive = to_linear(t.emissive.rgb) * 4.0;
            }
        }
        default: { // plain, decals: the colour; the specular map's
            // red is the metalness and its green the perceptual
            // roughness, as the `standard` program reads them
            if has(4u) {
                metal = t.specular.r;
                roughness = clamp(t.specular.g, 0.02, 1.0);
            }
        }
    }
    roughness = clamp(roughness + dirt_roughness(dirt), 0.02, 1.0);
    s.albedo = albedo * (1.0 - metal);
    s.f0 = mix(dielectric_f0(albedo, part.values.z, part.values.y), albedo, metal);
    s.roughness = roughness;

    let l = normalize(frame.sun.xyz);
    let sun = frame.sun_colour.rgb * frame.sun.w;
    let shadow = sun_shadow(in.world, geometric);
    let nov = clamp(abs(dot(s.normal, v)), 1e-4, 1.0);
    let lobes = sun_light(s, l, v, wrap);
    var direct = (s.albedo * lobes.diffuse + lobes.specular) * sun * shadow;
    direct += point_lights(s, in.world, v, wrap);
    // Leaves let the sun through from behind.
    if f == FOLIAGE {
        let through = clamp(-dot(geometric, l), 0.0, 1.0);
        direct += s.albedo * through * 0.35 * sun * shadow;
    }
    // Skin lets the light through where it is thin, reddened.
    if f == SKIN {
        let back = clamp(dot(-s.normal, l) * 0.5 + 0.5, 0.0, 1.0);
        direct += s.albedo * vec3<f32>(0.5, 0.12, 0.06) * back * back * 0.15 * sun;
        // Skin's two lobes: the broad one above and a sharper sheen of a
        // fifth of its weight.
        var sharp = s;
        sharp.roughness = 0.32;
        direct += 0.2 * sun_light(sharp, l, v, vec3<f32>(0.0)).specular * sun * shadow;
    }

    // The sky: diffuse from the irradiance, reflections from the
    // prefiltered sky by the table of the title's integrator.
    let env = env_terms(nov, s.roughness);
    let f90 = f90_of(s.f0);
    let r = reflect(-v, s.normal);
    let ssao = mix(1.0, ao_texel, frame.forward.w);
    let occlusion = s.occlusion * ssao;
    // Indoors the sky's light comes through the windows only, and the
    // direct light that comes in is bounced about the room (the title's
    // probes; here a share of it, by the timecycle's interior tint).
    let indoors = in.colour.w >= INDOORS - 0.5;
    let sky = frame.sun_colour.a * select(1.0, frame.lights.w, indoors);
    let diffuse_sky = textureSampleLevel(irradiance, linear_clamp, s.normal, 0.0).rgb * s.albedo * env.z;
    let specular_sky = sky_specular(r, s.roughness) * (s.f0 * env.x + vec3<f32>(f90 * env.y));
    var ambient = (diffuse_sky + specular_sky * mix(0.4, 1.0, occlusion)) * occlusion * sky;
    if sheen > 0.0 {
        ambient += textureSampleLevel(irradiance, linear_clamp, s.normal, 0.0).rgb * albedo * env.w * sheen * occlusion * sky;
    }
    if indoors {
        ambient += s.albedo * frame.sun_colour.rgb * frame.sun.w * (1.0 - frame.lights.w) * INDOOR_BOUNCE / PI * occlusion;
    }

    // Hair: two highlights along the strands, the second tinted.
    if f == HAIR {
        let strand = strand_direction(s.normal, dp1, dp2, duv1, duv2);
        let h = normalize(l + v);
        let primary = strand_highlight(strand, s.normal, h, 0.12, 120.0);
        let secondary = strand_highlight(strand, s.normal, h, -0.08, 30.0);
        let nol = clamp(dot(geometric, l) * 0.5 + 0.5, 0.0, 1.0);
        direct += (vec3<f32>(0.05) * primary + albedo * 0.6 * secondary) * sun * shadow * nol;
    }

    var lit = direct + ambient + s.emissive;

    // A clear coat (paint) or a wet cornea (eyes): a sharp lobe of
    // reflectance 0.02 over what is under it.
    if coat > 0.0 {
        let h = normalize(l + v);
        let voh = clamp(dot(v, h), 0.0, 1.0);
        let fc = 0.02 + 0.98 * pow(1.0 - voh, 5.0);
        let cn = geometric;
        let cnol = clamp(dot(cn, l), 0.0, 1.0);
        let cnov = clamp(abs(dot(cn, v)), 1e-4, 1.0);
        let a = coat_roughness * coat_roughness;
        let coat_sun = fc * d_ggx(clamp(dot(cn, h), 0.0, 1.0), a) * v_smith(cnov, cnol, a) * cnol * sun * shadow;
        let fv = 0.02 + 0.98 * pow(1.0 - cnov, 5.0);
        let coat_sky = sky_specular(reflect(-v, cn), coat_roughness) * fv * sky * mix(0.5, 1.0, occlusion);
        lit = lit * (1.0 - fv * coat) + (coat_sun + coat_sky) * coat;
    }

    var alpha = 1.0;
    if f == WATER {
        let fv = 0.02 + 0.98 * pow(1.0 - nov, 5.0);
        alpha = clamp(0.75 + fv, 0.0, 1.0);
    } else if f == GLASS || f == LENS {
        let fv = 0.04 + 0.96 * pow(1.0 - nov, 5.0);
        alpha = clamp(0.32 + fv, 0.0, 0.95);
        let tinted_glass = select(vec3<f32>(0.55, 0.62, 0.66), tint, tinted);
        lit = lit + sky_specular(r, 0.03) * fv * sky + tinted_glass * 0.02 * sky;
    } else if f == DECAL {
        // The title's decal programs: the colour's alpha times the
        // vertices' alpha, raised to a power and scaled (`more.yz`: a
        // blending decal's colour opacity; a scale of 0 is a decal of the
        // normal alone, not drawn here).
        let a = select(0.0, colour.a, textured) * in.stream.a;
        alpha = part.more.y * pow(max(a, 1e-4), part.more.z);
    } else if f == HAIR && strands {
        alpha = select(cover.x, clamp((cover.x - 0.3) / 0.25 + 0.25, 0.0, 1.0), part.pass_ == 0u);
    } else if f == HAIR {
        alpha = select(colour.a, 1.0, part.pass_ == 0u);
    }
    if alpha < 0.01 {
        discard;
    }
    return vec4<f32>(lit * frame.eye.w, alpha);
}

// ---- The lights' glows ----

struct Glow {
    @builtin(position) clip: vec4<f32>,
    // The corner of the square (-1 to 1) and the light's colour.
    @location(0) corner: vec2<f32>,
    @location(1) colour: vec3<f32>,
}

// A square about light `index`, facing the eye: as wide as the light's
// glow in metres, and never under a few pixels, so a far light still
// shows as a point.
@vertex
fn vs_glow(@builtin(vertex_index) corner_index: u32, @builtin(instance_index) index: u32) -> Glow {
    let corners = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
    let light = lights[index];
    let corner = corners[corner_index];
    var out: Glow;
    let centre = frame.clip * vec4<f32>(light.place.xyz, 1.0);
    // The projection's vertical scale: 1 / tan(half the vertical angle).
    let focal = length(vec3<f32>(frame.clip[0][1], frame.clip[1][1], frame.clip[2][1]));
    let metres = clamp(0.6 * pow(max(luminance(light.colour.rgb), 1e-4), 0.33), 0.3, 4.0);
    let fewest = 4.0 * frame.screen.w * centre.w;
    let half_height = max(metres * focal, fewest);
    out.clip = centre + vec4<f32>(corner.x * half_height * frame.screen.y * frame.screen.z, corner.y * half_height, 0.0, 0.0);
    out.corner = corner;
    // Faint and bright lights nearer one another than their light is.
    let strength = max(luminance(light.colour.rgb), 1e-4);
    // Under the timecycle a glow grows with the root of the lights' scale
    // only (a stand-in for the lamp's own small, bright surface).
    out.colour = light.colour.rgb / strength * clamp(2.0 * sqrt(strength), 0.5, 6.0) * sqrt(frame.lights.z);
    return out;
}

@fragment
fn fs_glow(in: Glow) -> @location(0) vec4<f32> {
    let r2 = dot(in.corner, in.corner);
    if r2 >= 1.0 {
        discard;
    }
    // A bright core in a soft halo, by the frame's exposure.
    let shape = exp(-r2 * 9.0) + 0.15 * exp(-r2 * 2.5);
    return vec4<f32>(in.colour * shape * 0.5 * frame.eye.w, 0.0);
}

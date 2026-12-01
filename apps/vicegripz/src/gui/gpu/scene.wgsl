// The 3D views' models: instanced, lit by their normals, coloured by
// their textures, shaded by the families of `look.rs`. Depth is
// reversed (1 at the near plane, 0 at the far), into a 32-bit float
// buffer, so no logarithmic depth is needed.

struct FrameUniforms {
    // The camera to clip space, columns first, depth reversed.
    clip: mat4x4<f32>,
    eye: vec4<f32>,
    sun: vec4<f32>,
    // x: the families' shading on, y: lamps lit, z: grime level, w: flat.
    switches: vec4<f32>,
}

// What changes per drawn part.
struct PartUniforms {
    // The tint (rgb) and whether it applies (a).
    tint: vec4<f32>,
    family: u32,
    // Bit 0 textured, 1 layered, 2 dirty, 3 normal map, 4 specular map,
    // 5 emissive map.
    flags: u32,
    // 0 the solid pass, 1 the blended.
    pass_: u32,
    wire: u32,
}

@group(0) @binding(0) var<uniform> frame: FrameUniforms;
@group(0) @binding(1) var linear_repeat: sampler;
@group(1) @binding(0) var t_colour: texture_2d<f32>;
@group(1) @binding(1) var t_layer: texture_2d<f32>;
@group(1) @binding(2) var t_dirt: texture_2d<f32>;
@group(1) @binding(3) var t_normal: texture_2d<f32>;
@group(1) @binding(4) var t_specular: texture_2d<f32>;
@group(1) @binding(5) var t_emissive: texture_2d<f32>;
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

const AMBIENT: f32 = 0.38;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv2: vec2<f32>,
    @location(4) shade: vec2<f32>,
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
}

fn place(i: Instance, p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(i.row0, q), dot(i.row1, q), dot(i.row2, q));
}

@vertex
fn vs_main(v: Vertex, i: Instance) -> Varyings {
    var out: Varyings;
    let world = place(i, v.position);
    out.normal = vec3<f32>(dot(i.row0.xyz, v.normal), dot(i.row1.xyz, v.normal), dot(i.row2.xyz, v.normal));
    out.uv = v.uv;
    out.uv2 = v.uv2;
    out.shade = v.shade;
    out.world = world;
    out.colour = i.colour;
    out.position = frame.clip * vec4<f32>(world, 1.0);
    return out;
}

// A model of points alone (the flat mode, markers).
@vertex
fn vs_points(@location(0) position: vec3<f32>, i: Instance) -> Varyings {
    var out: Varyings;
    let world = place(i, position);
    out.normal = vec3<f32>(0.0, 0.0, 1.0);
    out.uv = vec2<f32>(0.0);
    out.uv2 = vec2<f32>(0.0);
    out.shade = vec2<f32>(1.0);
    out.world = world;
    out.colour = i.colour;
    out.position = frame.clip * vec4<f32>(world, 1.0);
    return out;
}

// A sky gradient for reflections: ground below, a bright zenith.
fn sky(d: vec3<f32>) -> vec3<f32> {
    let t = clamp(d.z * 0.5 + 0.5, 0.0, 1.0);
    let c = mix(vec3<f32>(0.20, 0.18, 0.16), vec3<f32>(0.62, 0.74, 0.92), smoothstep(0.35, 0.65, t));
    return c + vec3<f32>(0.9) * pow(max(d.z, 0.0), 12.0);
}

fn has(bit: u32) -> bool {
    return (part.flags & (1u << bit)) != 0u;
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
    return vec4<f32>(in.colour.rgb * light, 1.0);
}

// The edges of the triangles, in one colour.
@fragment
fn fs_wire(in: Varyings) -> @location(0) vec4<f32> {
    return vec4<f32>(part.tint.rgb, 1.0);
}

@fragment
fn fs_main(in: Varyings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let studio = frame.switches.x > 0.5;
    let f = part.family;
    // Every texture is read up front, where the flow is uniform.
    let sampled = textureSample(t_colour, linear_repeat, in.uv);
    let layer_texel = textureSample(t_layer, linear_repeat, in.uv2);
    let dirt_texel = textureSample(t_dirt, linear_repeat, in.uv);
    let normal_texel = textureSample(t_normal, linear_repeat, in.uv);
    let specular_texel = textureSample(t_specular, linear_repeat, in.uv);
    let emissive_texel = textureSample(t_emissive, linear_repeat, in.uv);
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);

    let tinted = part.tint.a > 0.5;
    var colour = vec4<f32>(select(vec3<f32>(0.78), part.tint.rgb, tinted), 1.0);
    let textured = has(0u);
    if textured {
        colour = sampled;
        // A texel that is nearly clear is a hole (leaves, fences); hair is
        // cut at half in its solid pass and blended below that after.
        let soft = studio && (f == HAIR || f == DECAL);
        if !soft && colour.a < 0.19 {
            discard;
        }
        if studio && f == HAIR && ((part.pass_ == 0u) != (colour.a >= 0.5)) {
            discard;
        }
        // The second layer by the mesh's blend stream, the grime
        // multiplied in (look.rs).
        if has(1u) {
            colour = vec4<f32>(mix(colour.rgb, layer_texel.rgb, in.shade.x), colour.a);
        }
        if has(2u) {
            let level = select(1.0, frame.switches.z, studio && f == PAINT);
            colour = vec4<f32>(colour.rgb * mix(vec3<f32>(1.0), dirt_texel.rgb, level), colour.a);
        }
        if tinted && studio && (f == HAIR || f == CLOTH || f == GUN) {
            colour = vec4<f32>(colour.rgb * part.tint.rgb * 1.6, colour.a);
        }
    }
    let sun = frame.sun.xyz;
    if !studio {
        let direct = dot(normalize(in.normal), sun);
        // The mesh's ambient occlusion darkens the ambient light only.
        let light = AMBIENT * in.shade.y + (1.0 - AMBIENT) * max(direct, 0.0) + 0.12 * max(-direct, 0.0);
        return vec4<f32>(colour.rgb * light, 1.0);
    }
    let view = normalize(frame.eye.xyz - in.world);
    var n = normalize(in.normal);
    // Two-sided: a face seen from behind is lit as its back.
    if !front {
        n = -n;
    }
    if has(3u) {
        // The normal map's frame from the slopes of the surface and of its
        // coordinates across the screen.
        let dp2perp = cross(dp2, n);
        let dp1perp = cross(n, dp1);
        let t = dp2perp * duv1.x + dp1perp * duv2.x;
        let b = dp2perp * duv1.y + dp1perp * duv2.y;
        let scale = inverseSqrt(max(max(dot(t, t), dot(b, b)), 1e-20));
        let xy = normal_texel.rg * 2.0 - 1.0;
        let z = sqrt(max(1.0 - dot(xy, xy), 0.0));
        let bent = t * scale * xy.x - b * scale * xy.y + n * z;
        if dot(bent, bent) > 1e-8 {
            let unit = normalize(bent);
            n = normalize(mix(n, unit, select(0.6, 0.9, f == SKIN)));
        }
    }
    var cavity = 1.0;
    var glossy = 1.0;
    if has(4u) {
        // On cloth and a weapon's body the specular map's red reads as the
        // cavities; elsewhere its green as the gloss; skin left alone.
        if f == CLOTH || f == GUN {
            cavity = mix(0.55, 1.0, specular_texel.r);
        } else if f != SKIN && f != EYE && f != HAIR {
            glossy = mix(0.5, 1.3, specular_texel.g);
        }
    }
    var albedo = colour.rgb;
    if f == RUBBER {
        albedo = select(vec3<f32>(0.05), colour.rgb * 0.55, textured);
    }
    if f == CHROME {
        albedo = select(vec3<f32>(0.75), colour.rgb, textured);
    }
    if f == JEWEL && !textured {
        albedo = vec3<f32>(0.8, 0.7, 0.45);
    }
    if (f == CLOTH || f == GUN) && !textured {
        albedo = select(vec3<f32>(0.5), part.tint.rgb, tinted) * cavity;
    }
    // Exponent and strength of the highlight; how much of the sky shows.
    var power = 32.0;
    var strength = 0.12;
    var mirror = 0.0;
    switch f {
        case 1u: { power = 140.0; strength = 0.7; mirror = 0.06; }
        case 2u: { power = 220.0; strength = 1.0; mirror = 0.8; }
        case 3u, 13u: { power = 180.0; strength = 0.9; mirror = 0.15; }
        case 4u: { power = 120.0; strength = 0.6; mirror = 0.1; }
        case 5u: { power = 10.0; strength = 0.05; }
        case 7u: { power = 22.0; strength = 0.16; }
        case 8u: { power = 40.0; strength = 0.2; }
        case 9u: { power = 400.0; strength = 1.4; mirror = 0.1; }
        case 10u: { power = 8.0; strength = 0.05; }
        case 11u: { power = 160.0; strength = 1.0; mirror = 0.55; }
        case 12u: { power = 70.0; strength = 0.4; mirror = 0.08; }
        default: {}
    }
    let fresnel = pow(1.0 - max(dot(n, view), 0.0), 5.0);
    let key = normalize(sun);
    let fill = normalize(vec3<f32>(-key.x, -key.y, 0.35));
    let ndl = dot(n, key);
    // Skin and hair take the light softly round their edge.
    let wrap = select(0.0, 0.45, f == SKIN || f == HAIR);
    let diffuse = max((ndl + wrap) / (1.0 + wrap), 0.0);
    let hemisphere = mix(vec3<f32>(0.30, 0.27, 0.24), vec3<f32>(0.55, 0.62, 0.72), n.z * 0.5 + 0.5);
    var light = hemisphere * (0.55 + 0.45 * in.shade.y) + vec3<f32>(1.0, 0.97, 0.9) * diffuse * 0.85
        + vec3<f32>(0.55, 0.62, 0.75) * max(dot(n, fill), 0.0) * 0.3;
    if f == SKIN {
        light += vec3<f32>(0.25, 0.06, 0.03) * max(1.0 - abs(ndl) * 2.0, 0.0) * 0.5;
    }
    let half_way = normalize(key + view);
    let highlight = pow(max(dot(n, half_way), 0.0), power * glossy) * strength * glossy * select(0.0, 1.0, ndl > 0.0);
    // A rim from behind the model, to read its outline.
    let rim = pow(1.0 - max(dot(n, view), 0.0), 3.0) * 0.18;
    let reflected = sky(reflect(-view, n));
    var lit = albedo * light * cavity + vec3<f32>(highlight) + vec3<f32>(rim);
    if f == CHROME {
        lit = mix(lit, albedo * reflected * 1.2 + vec3<f32>(highlight), mirror);
    } else if mirror > 0.0 {
        lit += reflected * (mirror + 0.5 * fresnel * select(0.6, 1.0, f == PAINT));
    }
    let lamps = frame.switches.y > 0.5;
    if f == LAMP && lamps {
        lit += select(albedo, emissive_texel.rgb, has(5u)) * 1.6 + vec3<f32>(0.15);
    } else if has(5u) && (f == GUN || f == LENS) {
        lit += emissive_texel.rgb;
    }
    var alpha = 1.0;
    if f == GLASS {
        alpha = clamp(0.28 + 0.6 * fresnel, 0.0, 0.92);
        lit = mix(lit, lit * vec3<f32>(0.55, 0.62, 0.66), 0.5);
    } else if f == LENS {
        alpha = clamp(0.35 + 0.5 * fresnel, 0.0, 0.92);
    } else if f == DECAL {
        alpha = select(0.0, colour.a, textured);
    } else if f == HAIR {
        alpha = select(colour.a, 1.0, part.pass_ == 0u);
    }
    if alpha < 0.01 {
        discard;
    }
    return vec4<f32>(lit, alpha);
}

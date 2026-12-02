// A tree's imposter atlas (`gpu/imposter.rs`): the tree's model drawn
// from each view of a hemi-octahedron into that view's tile, looking at
// its middle along the view without perspective, its sphere filling the
// tile. Two targets: the colour (sRGB) with the coverage, and the normal
// in the model's space (0 to 1) with how much the instance's tint takes
// (the leaves' tint weight without the instance's share: the specular
// map's alpha times the second colour stream's alpha times the
// material's weight scale; 0 off the leaves). The leaves keep their colour's alpha
// as the leaves' program does (`leaves_cut` in `families/flora.wgsl`:
// cut where seen edge on, then the alpha times its scale is how much of
// the texel is covered), here by a screen door that differs per leaf (so
// leaves one behind another fill each other's holes), which the levels
// below average into the coverage. Each target's levels below the first then average four texels
// of the one above, which never cross a tile; as both hold their values
// times the coverage (0 where nothing was drawn), the average is the
// coverage-weighted one the card's program divides back out
// (`families/flora.wgsl`).

// The view a tile is drawn from (the model's space): its right with one
// over the sphere's radius, its up with 1 where the part is cut by its
// alpha, the direction toward the viewer with the tint's weight scale
// (0 off the leaves), the sphere's middle; the
// leaves' alpha test (as the leaves' values' row 0: the threshold's base,
// the power of the facing, the threshold's cap, the alpha's scale).
struct BakeView {
    right: vec4<f32>,
    up: vec4<f32>,
    toward: vec4<f32>,
    centre: vec4<f32>,
    leaves: vec4<f32>,
}

var<immediate> view: BakeView;
@group(0) @binding(0) var colour: texture_2d<f32>;
@group(0) @binding(1) var colour_filter: sampler;
@group(0) @binding(4) var specular: texture_2d<f32>;

struct ModelVertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // The second colour stream (its alpha the leaves' tint weight).
    @location(3) second: vec4<f32>,
}

struct Baked {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tint_weight: f32,
    @location(3) local: vec3<f32>,
}

@vertex
fn vs_bake(v: ModelVertex) -> Baked {
    let local = v.position - view.centre.xyz;
    let inverse_radius = view.right.w;
    // -1 at the sphere's far side, 1 at its near side.
    let toward = dot(local, view.toward.xyz) * inverse_radius;
    var out: Baked;
    out.position = vec4<f32>(dot(local, view.right.xyz) * inverse_radius, dot(local, view.up.xyz) * inverse_radius, 0.5 - 0.5 * toward, 1.0);
    out.normal = v.normal;
    out.uv = v.uv;
    out.tint_weight = v.second.a * view.toward.w;
    out.local = local;
    return out;
}

struct Atlas {
    @location(0) colour: vec4<f32>,
    @location(1) normal: vec4<f32>,
}

// How much of the texel a leaf covers (`leaves_cut` of the leaves'
// program, seen along the view): none where it is seen too near edge on
// for its alpha, else the alpha times its scale.
fn leaf_coverage(alpha: f32, local: vec3<f32>) -> f32 {
    let test = view.leaves;
    let a = clamp(alpha, 0.0, 1.0);
    if test.x != 0.0 || test.y != 0.0 {
        let face = cross(dpdx(local), dpdy(local));
        let facing = abs(dot(view.toward.xyz, face) * inverseSqrt(max(dot(face, face), 1e-20)));
        let threshold = min(test.z, test.x + 1.0 - pow(facing, test.y));
        if threshold > a {
            return 0.0;
        }
    }
    return clamp(a * test.w, 0.0, 1.0);
}

// A threshold in 0 to 1 per texel and per leaf (its coordinates).
fn door(pixel: vec2<f32>, uv: vec2<f32>) -> f32 {
    let p = pixel + floor(uv * 61.0) * vec2<f32>(7.31, 3.17);
    return fract(52.98292 * fract(0.0671106 * p.x + 0.0058372 * p.y));
}

@fragment
fn fs_bake(in: Baked) -> Atlas {
    let texel = textureSample(colour, colour_filter, in.uv);
    let coverage = leaf_coverage(texel.a, in.local);
    if view.up.w > 0.0 && door(in.position.xy, in.uv) >= coverage {
        discard;
    }
    // Leaves are two-sided: the side seen faces the viewer.
    var n = normalize(in.normal);
    if dot(n, view.toward.xyz) < 0.0 {
        n = -n;
    }
    var out: Atlas;
    out.colour = vec4<f32>(texel.rgb, 1.0);
    let tint = clamp(textureSample(specular, colour_filter, in.uv).a * in.tint_weight, 0.0, 1.0);
    out.normal = vec4<f32>(n * 0.5 + 0.5, tint);
    return out;
}

// ---- The levels below the first ----
//
// (Bound at 2 and 3: a binding is one variable's in the whole program.)

@group(0) @binding(2) var colour_above: texture_2d<f32>;
@group(0) @binding(3) var normal_above: texture_2d<f32>;

@vertex
fn vs_level(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

// The mean of the four texels of `above` under the pixel `at`.
fn mean_of_four(above: texture_2d<f32>, at: vec2<i32>) -> vec4<f32> {
    let p = at * 2;
    let sum = textureLoad(above, p, 0) + textureLoad(above, p + vec2<i32>(1, 0), 0) + textureLoad(above, p + vec2<i32>(0, 1), 0) + textureLoad(above, p + vec2<i32>(1, 1), 0);
    return sum * 0.25;
}

@fragment
fn fs_level(@builtin(position) pixel: vec4<f32>) -> Atlas {
    let at = vec2<i32>(pixel.xy);
    var out: Atlas;
    out.colour = mean_of_four(colour_above, at);
    out.normal = mean_of_four(normal_above, at);
    return out;
}

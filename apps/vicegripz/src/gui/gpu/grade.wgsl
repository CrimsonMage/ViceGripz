// The frame's light onto the window (`air.wgsl` comes before this file):
// the timecycle's filmic tone curve (Hable's, with its parameters) over
// the exposed light, encoded as sRGB, opaque (the sky is drawn).

@group(0) @binding(4) var graded: texture_2d<f32>;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle over the whole viewport.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    var out: Out;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

// Hable's curve: shoulder a, linear b, angle c, toe d, e over f.
fn filmic(x: vec3<f32>) -> vec3<f32> {
    let a = air.tonemap.x;
    let b = air.tonemap.y;
    let c = air.tonemap.z;
    let d = air.tonemap.w;
    let e = air.tonemap_more.x;
    let f = air.tonemap_more.y;
    return ((x * (a * x + c * b) + d * e) / (x * (a * x + b) + d * f)) - e / f;
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(graded));
    let at = clamp(vec2<i32>(in.uv * vec2<f32>(size)), vec2<i32>(0), size - 1);
    let light = max(textureLoad(graded, at, 0).rgb, vec3<f32>(0.0)) * air.tonemap_more.w;
    let white = filmic(vec3<f32>(air.tonemap_more.z));
    let mapped = clamp(filmic(light) / white, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(to_srgb(mapped), 1.0);
}

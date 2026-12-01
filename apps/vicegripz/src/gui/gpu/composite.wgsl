// The 3D view's picture onto the window: the resolved colour target,
// premultiplied by its coverage, over what egui painted behind it (the
// backdrop).

@group(0) @binding(0) var picture: texture_2d<f32>;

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

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(picture));
    let at = clamp(vec2<i32>(in.uv * vec2<f32>(size)), vec2<i32>(0), size - 1);
    let c = textureLoad(picture, at, 0);
    return vec4<f32>(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(c.a)), clamp(c.a, 0.0, 1.0));
}

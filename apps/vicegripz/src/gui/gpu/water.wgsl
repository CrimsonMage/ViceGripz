// The level's water quads (`vg_content::water`) as the atmosphere pass
// takes them (`air.wgsl` comes before this file): each a flat rectangle
// at its surface's height, drawn where nothing solid is nearer, writing
// the surface's height and kind per pixel (the nearest quad kept by a
// depth buffer of its own). The water itself is shaded after, in
// `atmosphere.wgsl`, where what lies under it is known.

@group(0) @binding(5) var depth: texture_depth_multisampled_2d;

struct Quad {
    // Its corners seen from above: min x, min y, max x, max y.
    @location(0) rect: vec4<f32>,
    // x its height, y its kind.
    @location(1) surface: vec4<f32>,
}

struct Surface {
    @builtin(position) position: vec4<f32>,
    @location(0) surface: vec2<f32>,
}

@vertex
fn vs_water(@builtin(vertex_index) corner: u32, quad: Quad) -> Surface {
    let corners = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
    let c = corners[corner];
    let world = vec3<f32>(mix(quad.rect.xy, quad.rect.zw, c), quad.surface.x);
    var out: Surface;
    out.position = air.clip * vec4<f32>(world, 1.0);
    out.surface = quad.surface.xy;
    return out;
}

@fragment
fn fs_water(in: Surface) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.position.xy);
    var solid = 0.0;
    for (var s = 0; s < 4; s++) {
        solid = max(solid, textureLoad(depth, p, s));
    }
    // Reversed depth: something solid nearer than the surface hides it.
    if solid > in.position.z {
        discard;
    }
    return vec4<f32>(in.surface.x, in.surface.y + 1.0, 0.0, 1.0);
}

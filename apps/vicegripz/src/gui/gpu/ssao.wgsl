// Ambient occlusion from the depth buffer: for each pixel the points of
// a hemisphere about its surface (its normal from its neighbours'
// depths) that lie behind what the depth buffer holds, then a blur that
// keeps to one surface by its depth.

struct Params {
    // Clip space (depth reversed) to the world, columns first.
    unclip: mat4x4<f32>,
    // The world to clip space.
    clip: mat4x4<f32>,
    // x the radius in metres, y the frame's number, zw the size.
    settings: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@group(0) @binding(2) var raw_out: texture_storage_2d<r32float, write>;
@group(0) @binding(3) var raw_in: texture_2d<f32>;
@group(0) @binding(4) var blurred_out: texture_storage_2d<r32float, write>;

fn depth_at(p: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(depth));
    return textureLoad(depth, clamp(p, vec2<i32>(0), size - 1), 0);
}

fn world_at(p: vec2<i32>, d: f32) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(depth));
    let ndc = vec2<f32>((f32(p.x) + 0.5) / size.x * 2.0 - 1.0, 1.0 - (f32(p.y) + 0.5) / size.y * 2.0);
    let w = params.unclip * vec4<f32>(ndc, d, 1.0);
    return w.xyz / w.w;
}

fn hash(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453);
}

const SAMPLES: u32 = 12u;

@compute @workgroup_size(8, 8, 1)
fn cs_occlusion(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<u32>(textureDimensions(depth));
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let p = vec2<i32>(id.xy);
    let d = depth_at(p);
    // Nothing drawn here (the far plane is 0).
    if d <= 0.0 {
        textureStore(raw_out, p, vec4<f32>(1.0));
        return;
    }
    let centre = world_at(p, d);
    // The normal from the nearer of each pair of neighbours.
    let r = world_at(p + vec2<i32>(1, 0), depth_at(p + vec2<i32>(1, 0)));
    let l = world_at(p - vec2<i32>(1, 0), depth_at(p - vec2<i32>(1, 0)));
    let u = world_at(p + vec2<i32>(0, 1), depth_at(p + vec2<i32>(0, 1)));
    let b = world_at(p - vec2<i32>(0, 1), depth_at(p - vec2<i32>(0, 1)));
    let dx = select(centre - l, r - centre, length(r - centre) < length(centre - l));
    let dy = select(centre - b, u - centre, length(u - centre) < length(centre - b));
    var n = normalize(cross(dx, dy));
    let eye = params.unclip * vec4<f32>(0.0, 0.0, 1.0, 1.0);
    if dot(n, eye.xyz / eye.w - centre) < 0.0 {
        n = -n;
    }
    let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.z) < 0.99);
    let t = normalize(cross(up, n));
    let bt = cross(n, t);
    let radius = params.settings.x;
    let spin = hash(vec2<f32>(id.xy) + params.settings.y) * 6.2831853;
    var occluded = 0.0;
    for (var i = 0u; i < SAMPLES; i++) {
        let k = f32(i) + 0.5;
        let phi = spin + k * 2.3999632;
        let along = sqrt(k / f32(SAMPLES));
        let height = sqrt(1.0 - along * along);
        let scale = mix(0.15, 1.0, (k / f32(SAMPLES)) * (k / f32(SAMPLES)));
        let offset = (t * cos(phi) * along + bt * sin(phi) * along + n * height) * radius * scale;
        let q = params.clip * vec4<f32>(centre + offset, 1.0);
        if q.w <= 0.0 {
            continue;
        }
        let ndc = q.xyz / q.w;
        let pixel = vec2<i32>(vec2<f32>((ndc.x * 0.5 + 0.5), (0.5 - ndc.y * 0.5)) * vec2<f32>(size));
        let stored = depth_at(pixel);
        // Reversed: a stored depth greater than the point's is nearer.
        if stored > ndc.z + 1e-6 {
            let there = world_at(pixel, stored);
            let range = smoothstep(0.0, 1.0, radius / max(length(there - centre), 1e-4));
            occluded += range;
        }
    }
    let open = 1.0 - occluded / f32(SAMPLES);
    textureStore(raw_out, p, vec4<f32>(open * open));
}

@compute @workgroup_size(8, 8, 1)
fn cs_blur(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<u32>(textureDimensions(raw_in));
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let p = vec2<i32>(id.xy);
    let d = depth_at(p);
    var sum = 0.0;
    var weight = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let q = clamp(p + vec2<i32>(x, y), vec2<i32>(0), vec2<i32>(size) - 1);
            let dq = depth_at(q);
            let w = 1.0 / (1.0 + abs(dq - d) / max(d, 1e-6) * 200.0);
            sum += textureLoad(raw_in, q, 0).r * w;
            weight += w;
        }
    }
    textureStore(blurred_out, p, vec4<f32>(sum / max(weight, 1e-4)));
}

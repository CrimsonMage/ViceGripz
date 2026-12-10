// The sun's shadows by ray tracing (`raytrace.rs`): for each pixel the
// surface the depth pass left there, and one ray from it toward the sun
// against the placements drawn this frame, ending at the first hit.
// Written per pixel: the surface's distance from the eye, negative where
// the ray was stopped (in shadow), 0 where nothing is drawn. The colour
// pass takes it where a fragment is at that distance (`scene.wgsl`,
// `sun_visibility`).

enable wgpu_ray_query;

struct Params {
    // Clip space (depth reversed) to the world, columns first.
    unclip: mat4x4<f32>,
    // xyz the eye.
    eye: vec4<f32>,
    // xyz toward the sun (length 1), w the longest ray in metres.
    sun: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@group(0) @binding(2) var mask: texture_storage_2d<r32float, write>;
@group(0) @binding(3) var placements: acceleration_structure;

// How far a ray starts off its surface toward the eye and the sun: a
// centimetre and a millimetre a metre of distance, as the depth's error
// grows with it (and the surface is read at the pixel's first sample).
const LIFT_BASE: f32 = 0.01;
const LIFT_PER_METRE: f32 = 0.001;

// The surface at pixel `pixel` of depth `stored` (reversed), in the world.
fn surface_at(pixel: vec2<u32>, stored: f32, size: vec2<u32>) -> vec3<f32> {
    let ndc = vec2<f32>((f32(pixel.x) + 0.5) / f32(size.x) * 2.0 - 1.0, 1.0 - (f32(pixel.y) + 0.5) / f32(size.y) * 2.0);
    let world = params.unclip * vec4<f32>(ndc, stored, 1.0);
    return world.xyz / world.w;
}

// Whether a ray from `origin` toward the sun reaches it.
fn reaches_sun(origin: vec3<f32>) -> bool {
    var query: ray_query;
    let ray = RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE, 0xffu, 0.0, params.sun.w, origin, params.sun.xyz);
    rayQueryInitialize(&query, placements, ray);
    rayQueryProceed(&query);
    return rayQueryGetCommittedIntersection(&query).kind == RAY_QUERY_INTERSECTION_NONE;
}

@compute @workgroup_size(8, 8, 1)
fn cs_sun_shadow(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(depth);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let stored = textureLoad(depth, vec2<i32>(id.xy), 0);
    // Nothing drawn here (the far plane is 0).
    if stored <= 0.0 {
        textureStore(mask, vec2<i32>(id.xy), vec4<f32>(0.0));
        return;
    }
    let surface = surface_at(id.xy, stored, size);
    let to_eye = params.eye.xyz - surface;
    let distance = length(to_eye);
    let lift = LIFT_BASE + distance * LIFT_PER_METRE;
    let origin = surface + to_eye / max(distance, 1e-4) * lift + params.sun.xyz * lift;
    let signed = select(-distance, distance, reaches_sun(origin));
    textureStore(mask, vec2<i32>(id.xy), vec4<f32>(signed));
}

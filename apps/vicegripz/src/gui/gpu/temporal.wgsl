//! The temporal resolve (the title's TAA2, read and measured: the
//! evaluator's ground-fidelity note). The scene is drawn with its
//! projection moved by under a pixel each frame (an eight-phase R2
//! sequence, `temporal.rs`); this pass rebuilds the frame's picture at
//! the pixels' middles from its 3x3 neighbours with a Lanczos-2 filter
//! at the jittered offsets, finds where each pixel was in the last
//! resolved picture by the camera's move and the depth, keeps that
//! history clipped to the neighbourhood's mean and spread (variance
//! clipping, a spread of one), and mixes the two by a share that keeps
//! more history the stiller the pixel. Over some ten frames every edge
//! is averaged over eight positions under the pixel: what smooths the
//! title's alpha-tested grass and leaves and its screen doors.
//!
//! Not as the title: only the camera's move is known (no motion of the
//! models themselves), so what moves on its own is held only by the
//! clipping; the history is read by a Catmull-Rom filter (the title's
//! own read not traced); the title's second fade of the history share
//! (by a value scaled by 500) is not read.

struct Temporal {
    // From this frame's clip space to last frame's, both without the
    // jitter (reversed depth): last frame's projection times the inverse
    // of this one's, made in double precision on the CPU, so the world's
    // coordinates (thousands of metres from its origin) never pass
    // through single precision (where they moved a still picture by a
    // tenth of a pixel a frame, and the history blurred).
    reproject: mat4x4<f32>,
    // The frame's jitter in pixels (x right, y down); whether the
    // history holds last frame's picture (1) or not (0).
    jitter_history: vec4<f32>,
    // The picture's size in pixels, and one over it.
    size: vec4<f32>,
}

@group(0) @binding(0) var<uniform> temporal: Temporal;
@group(0) @binding(1) var current: texture_2d<f32>;
@group(0) @binding(2) var history: texture_2d<f32>;
@group(0) @binding(3) var depth: texture_depth_multisampled_2d;
@group(0) @binding(4) var linear_clamp: sampler;
@group(0) @binding(5) var resolved: texture_storage_2d<rgba16float, write>;

const PI: f32 = 3.14159265;
// The history's share: the least (a pixel moving a tenth of a pixel or
// more a frame) and the most (a still pixel), as measured in the
// title's constants.
const HISTORY_MOVING: f32 = 0.90;
const HISTORY_STILL: f32 = 0.97;
// Pixels of movement a frame over which the share falls from the most
// to the least: a tenth.
const MOTION_SCALE: f32 = 10.0;
// How many spreads about the neighbourhood's mean the history may stand
// (the title's gamma, 1).
const CLIP_SPREAD: f32 = 1.0;

// Lanczos-2: sinc(x) sinc(x / 2) within two pixels.
fn lanczos2(x: f32) -> f32 {
    let a = abs(x);
    if a < 1e-4 {
        return 1.0;
    }
    if a >= 2.0 {
        return 0.0;
    }
    let p = PI * x;
    return 2.0 * sin(p) * sin(0.5 * p) / (p * p);
}

fn texel(at: vec2<i32>) -> vec3<f32> {
    let last = vec2<i32>(temporal.size.xy) - 1;
    return textureLoad(current, clamp(at, vec2<i32>(0), last), 0).rgb;
}

// The frame's picture at the pixel's middle, and its 3x3 neighbourhood's
// mean and spread. The jittered picture at a pixel shows what lies the
// jitter back from it, so a neighbour at offset o is weighed by the
// filter at o less the jitter.
struct Neighbourhood {
    middle: vec3<f32>,
    mean: vec3<f32>,
    spread: vec3<f32>,
}

fn neighbourhood(pixel: vec2<i32>) -> Neighbourhood {
    let jitter = temporal.jitter_history.xy;
    var sum = vec3<f32>(0.0);
    var weights = 0.0;
    var first = vec3<f32>(0.0);
    var second = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let c = texel(pixel + vec2<i32>(x, y));
            let w = lanczos2(f32(x) - jitter.x) * lanczos2(f32(y) - jitter.y);
            sum += c * w;
            weights += w;
            first += c;
            second += c * c;
        }
    }
    let mean = first / 9.0;
    let spread = sqrt(max(second / 9.0 - mean * mean, vec3<f32>(0.0)));
    // The filter's negative lobes can take a pixel below nothing.
    return Neighbourhood(max(sum / max(weights, 1e-4), vec3<f32>(0.0)), mean, spread);
}

// The nearest depth of the 3x3 about the pixel (reversed: the largest),
// so an edge's history follows what stands in front.
fn nearest_depth(pixel: vec2<i32>) -> f32 {
    let last = vec2<i32>(temporal.size.xy) - 1;
    var nearest = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            nearest = max(nearest, textureLoad(depth, clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), last), 0));
        }
    }
    return nearest;
}

// The history at `uv` through a Catmull-Rom filter in five bilinear
// reads (a plain bilinear read softens the picture frame on frame).
fn history_at(uv: vec2<f32>) -> vec3<f32> {
    let size = temporal.size.xy;
    let at = uv * size;
    let middle = floor(at - 0.5) + 0.5;
    let f = at - middle;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let between = middle + w2 / w12;
    let before = (middle - 1.0) * temporal.size.zw;
    let after = (middle + 2.0) * temporal.size.zw;
    let inner = between * temporal.size.zw;
    var sum = vec3<f32>(0.0);
    sum += textureSampleLevel(history, linear_clamp, vec2<f32>(inner.x, before.y), 0.0).rgb * (w12.x * w0.y);
    sum += textureSampleLevel(history, linear_clamp, vec2<f32>(before.x, inner.y), 0.0).rgb * (w0.x * w12.y);
    sum += textureSampleLevel(history, linear_clamp, inner, 0.0).rgb * (w12.x * w12.y);
    sum += textureSampleLevel(history, linear_clamp, vec2<f32>(after.x, inner.y), 0.0).rgb * (w3.x * w12.y);
    sum += textureSampleLevel(history, linear_clamp, vec2<f32>(inner.x, after.y), 0.0).rgb * (w12.x * w3.y);
    let weights = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return max(sum / weights, vec3<f32>(0.0));
}

// `colour` taken toward the box's middle until it lies in the box (a
// clip along the line, not a clamp per channel, which shifts its hue).
fn clip_to(colour: vec3<f32>, mean: vec3<f32>, half: vec3<f32>) -> vec3<f32> {
    let offset = colour - mean;
    let scaled = abs(offset / max(half, vec3<f32>(1e-5)));
    let most = max(scaled.x, max(scaled.y, scaled.z));
    return select(colour, mean + offset / most, most > 1.0);
}

@compute @workgroup_size(8, 8)
fn cs_resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<u32>(temporal.size.xy);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let pixel = vec2<i32>(id.xy);
    let around = neighbourhood(pixel);
    // Where the pixel was last frame: the point it shows (at infinity
    // where it shows the sky: kept as a direction, never divided)
    // through last frame's camera.
    let uv = (vec2<f32>(id.xy) + 0.5) * temporal.size.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let before = temporal.reproject * vec4<f32>(ndc, nearest_depth(pixel), 1.0);
    let before_ndc = before.xy / before.w;
    let before_uv = vec2<f32>(before_ndc.x * 0.5 + 0.5, 0.5 - before_ndc.y * 0.5);
    let inside = before.w > 0.0 && all(before_uv >= vec2<f32>(0.0)) && all(before_uv <= vec2<f32>(1.0));
    if temporal.jitter_history.z < 0.5 || !inside {
        textureStore(resolved, pixel, vec4<f32>(around.middle, 1.0));
        return;
    }
    let kept = clip_to(history_at(before_uv), around.mean, CLIP_SPREAD * around.spread);
    let motion = length((before_uv - uv) * temporal.size.xy);
    let share = mix(HISTORY_MOVING, HISTORY_STILL, clamp(1.0 - MOTION_SCALE * motion, 0.0, 1.0));
    textureStore(resolved, pixel, vec4<f32>(mix(around.middle, kept, share), 1.0));
}

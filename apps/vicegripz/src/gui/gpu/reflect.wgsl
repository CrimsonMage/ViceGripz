// Screen-space reflections (`reflect.rs`; the evaluator's feed 39: the
// title traces its reflections on the screen first, at half resolution,
// one ray per 2x2 pixels, and takes a hit's colour from the previous
// frame's lit picture). For each pixel of the half-resolution target, one
// pixel of its 2x2 quad (moved each frame): the surface the depth pass
// left, its normal from its neighbours' depths, and the mirror ray from it
// marched through the world in growing steps against the depth buffer.
// A hit is refined, moved into the previous frame by that frame's camera
// and given that frame's colour there (as the colour pass wrote it: times
// the exposure). Written: the colour, and how sure the hit is (0 none).
// The colour pass blends it over the sky's reflection (`scene.wgsl`,
// `screen_reflection`).
//
// Ours differs: the title's screen trace reaches a fifth of the screen
// and hands what it cannot confirm to its ray tracing; with nothing behind
// ours, it marches to the screen's edge. The ray is the mirror's (no GGX
// lobe, no denoising): the colour pass fades it out on rough surfaces.

struct Params {
    // Clip space (depth reversed) to the world, columns first.
    unclip: mat4x4<f32>,
    // The world to this frame's clip space and to the previous frame's.
    clip: mat4x4<f32>,
    previous: mat4x4<f32>,
    // xyz the eye; w 1 where the history holds the previous frame.
    eye: vec4<f32>,
    // x the frame's number.
    settings: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@group(0) @binding(2) var history: texture_2d<f32>;
@group(0) @binding(3) var history_sampler: sampler;
@group(0) @binding(4) var result: texture_storage_2d<rgba16float, write>;

// Steps of the march, the first step's length (and its growth with the
// distance from the eye, as the depth's error grows), how much each step
// is longer than the last: 48 steps reach about a kilometre.
const STEPS: u32 = 48u;
const FIRST_STEP: f32 = 0.05;
const FIRST_STEP_PER_METRE: f32 = 0.002;
const GROWTH: f32 = 1.2;
// Halvings that refine a hit between the last two steps.
const REFINES: u32 = 5u;
// How far behind the depth buffer's surface a point may lie and still hit
// it: the step's length times this, plus a little (the title's: one step).
const THICKNESS_STEPS: f32 = 1.5;
const THICKNESS_BASE: f32 = 0.1;
// The share of the screen at its edges over which a hit fades out.
const EDGE_FADE: f32 = 0.1;
// The largest colour kept (the target's range).
const BRIGHTEST: f32 = 60000.0;

fn depth_at(p: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(depth));
    return textureLoad(depth, clamp(p, vec2<i32>(0), size - 1), 0);
}

fn world_at(p: vec2<i32>, stored: f32) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(depth));
    let ndc = vec2<f32>((f32(p.x) + 0.5) / size.x * 2.0 - 1.0, 1.0 - (f32(p.y) + 0.5) / size.y * 2.0);
    let w = params.unclip * vec4<f32>(ndc, stored, 1.0);
    return w.xyz / w.w;
}

// The surface's normal at `p` from the nearer of each pair of neighbours
// (as `ssao.wgsl`), turned toward the eye.
fn normal_at(p: vec2<i32>, centre: vec3<f32>) -> vec3<f32> {
    let right = world_at(p + vec2<i32>(1, 0), depth_at(p + vec2<i32>(1, 0)));
    let left = world_at(p - vec2<i32>(1, 0), depth_at(p - vec2<i32>(1, 0)));
    let up = world_at(p + vec2<i32>(0, 1), depth_at(p + vec2<i32>(0, 1)));
    let down = world_at(p - vec2<i32>(0, 1), depth_at(p - vec2<i32>(0, 1)));
    let dx = select(centre - left, right - centre, length(right - centre) < length(centre - left));
    let dy = select(centre - down, up - centre, length(up - centre) < length(centre - down));
    let n = normalize(cross(dx, dy));
    return select(-n, n, dot(n, params.eye.xyz - centre) >= 0.0);
}

// Where `point` falls on the screen: its pixel, how far it is from the
// screen's edge (1 well inside, falling to 0 at the edge), and whether it
// is on the screen and in front of the eye at all.
struct OnScreen {
    pixel: vec2<i32>,
    edge: f32,
    inside: bool,
}

fn on_screen(point: vec3<f32>) -> OnScreen {
    var out: OnScreen;
    let q = params.clip * vec4<f32>(point, 1.0);
    out.inside = q.w > 0.0;
    if !out.inside {
        return out;
    }
    let ndc = q.xy / q.w;
    let reach = max(abs(ndc.x), abs(ndc.y));
    out.inside = reach < 1.0;
    out.edge = clamp((1.0 - reach) / EDGE_FADE, 0.0, 1.0);
    let size = vec2<f32>(textureDimensions(depth));
    out.pixel = vec2<i32>(vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * size);
    return out;
}

// How far `point` lies behind what the depth buffer holds at its pixel,
// along the eye's line (below 0 in front of it; a large value where the
// pixel holds nothing, so nothing is hit there).
fn behind(point: vec3<f32>, pixel: vec2<i32>) -> f32 {
    let stored = depth_at(pixel);
    if stored <= 0.0 {
        return -1e9;
    }
    let eye = params.eye.xyz;
    return distance(point, eye) - distance(world_at(pixel, stored), eye);
}

// The point the ray from `origin` along `ray` first meets the depth
// buffer's surfaces at, refined; w 0 where it meets none on the screen,
// else the screen's edge fade there.
fn march(origin: vec3<f32>, ray: vec3<f32>, start: f32) -> vec4<f32> {
    var before = 0.0;
    var step = start;
    var along = start;
    for (var i = 0u; i < STEPS; i++) {
        let point = origin + ray * along;
        let seen = on_screen(point);
        if !seen.inside {
            return vec4<f32>(0.0);
        }
        let gap = behind(point, seen.pixel);
        if gap > 0.0 && gap < step * THICKNESS_STEPS + THICKNESS_BASE {
            return vec4<f32>(refine(origin, ray, before, along), seen.edge);
        }
        before = along;
        step *= GROWTH;
        along += step;
    }
    return vec4<f32>(0.0);
}

// The hit between `near` and `far` along the ray, by halving.
fn refine(origin: vec3<f32>, ray: vec3<f32>, near: f32, far: f32) -> vec3<f32> {
    var low = near;
    var high = far;
    for (var i = 0u; i < REFINES; i++) {
        let middle = 0.5 * (low + high);
        let point = origin + ray * middle;
        let seen = on_screen(point);
        if seen.inside && behind(point, seen.pixel) > 0.0 {
            high = middle;
        } else {
            low = middle;
        }
    }
    return origin + ray * high;
}

// The previous frame's colour at `point`, and 0 where that frame did not
// see it.
fn previous_colour(point: vec3<f32>) -> vec4<f32> {
    let q = params.previous * vec4<f32>(point, 1.0);
    if q.w <= 0.0 {
        return vec4<f32>(0.0);
    }
    let ndc = q.xy / q.w;
    if max(abs(ndc.x), abs(ndc.y)) >= 1.0 {
        return vec4<f32>(0.0);
    }
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let colour = textureSampleLevel(history, history_sampler, uv, 0.0).rgb;
    return vec4<f32>(min(colour, vec3<f32>(BRIGHTEST)), 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_reflect(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(result);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let none = vec4<f32>(0.0);
    // The quad's pixel this frame traces from, moved each frame.
    let turn = u32(params.settings.x) % 4u;
    let p = vec2<i32>(id.xy * 2u + vec2<u32>(turn & 1u, turn >> 1u));
    let stored = depth_at(p);
    if stored <= 0.0 || params.eye.w < 0.5 {
        textureStore(result, vec2<i32>(id.xy), none);
        return;
    }
    let surface = world_at(p, stored);
    let n = normal_at(p, surface);
    let to_eye = params.eye.xyz - surface;
    let distance_to_eye = length(to_eye);
    let ray = reflect(-to_eye / distance_to_eye, n);
    if dot(ray, n) <= 0.0 {
        textureStore(result, vec2<i32>(id.xy), none);
        return;
    }
    let start = FIRST_STEP + FIRST_STEP_PER_METRE * distance_to_eye;
    let hit = march(surface + n * start, ray, start);
    if hit.w <= 0.0 {
        textureStore(result, vec2<i32>(id.xy), none);
        return;
    }
    let colour = previous_colour(hit.xyz);
    textureStore(result, vec2<i32>(id.xy), vec4<f32>(colour.rgb, colour.a * hit.w));
}

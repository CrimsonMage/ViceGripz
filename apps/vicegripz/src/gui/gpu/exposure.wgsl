// The automatic exposure (`air.wgsl` comes before this file), as the
// title's `avgLuminanceCompute` and `CalculateExposure` programs make it:
// a histogram of the frame's log luminance over the part of the screen
// the timecycle meters (its spot meter), each pixel counted by its
// distance where the timecycle weighs them so; the mean luminance of the
// pixels between the darkest and the brightest shares it leaves out;
// the log2 exposure from the title's curve of that mean (its
// visual settings' `Exposure.curve`, a second blended in) or, in the
// key value's mode, the key over the mean corrected by the compensation
// curve; within the timecycle's limits (the log2 of what the light is
// multiplied by), shifted by `postfx_exposure`; the exposure moving
// toward that a step each frame (the next frame is drawn with it). Then the title's local exposure's bilateral grid: the frame's log
// luminance by place (64 pixels a cell) and by brightness (32 levels
// between its darkest and brightest), which the tone curve's pass reads
// (`grade.wgsl`).

@group(0) @binding(5) var depth: texture_depth_multisampled_2d;
@group(0) @binding(10) var<storage, read_write> state: ExposureState;
@group(0) @binding(12) var lit: texture_2d<f32>;
@group(0) @binding(13) var<storage, read_write> histogram: Histogram;
@group(0) @binding(22) var<storage, read_write> grid: array<atomic<i32>>;
@group(0) @binding(23) var<storage, read_write> cell_means: array<f32>;

struct ExposureState {
    exposure: f32,
    log_exposure: f32,
    scene: f32,
    compensation: f32,
}

// The pixels counted by brightness, the same counts weighted by their
// distance (times `WEIGHT_SCALE`), and the frame's darkest and brightest
// exposed luminance (as their bits: positive floats order as integers;
// the darkest kept inverted, so that both start from zero).
struct Histogram {
    counts: array<atomic<u32>, 64>,
    weighted: array<atomic<u32>, 64>,
    brightest: atomic<u32>,
    darkest_inverted: atomic<u32>,
}

const BINS: u32 = 64u;
// The log2 luminances the histogram spans (cd/m²).
const LOG_LOW: f32 = -14.0;
const LOG_HIGH: f32 = 18.0;
// The share of the way to the target exposure a frame moves (the title
// moves by its frame time times `Adaptation.step.size.mult` within step
// limits; the viewer's pictures wait a fixed number of frames, so a fixed
// share is kept: untraced).
const STEP: f32 = 0.08;
// A distance weight's fixed point.
const WEIGHT_SCALE: f32 = 256.0;
// The local exposure's grid: pixels a cell a side, brightness levels, and
// the fixed point its sums are kept in.
const GRID_CELL: u32 = 64u;
const GRID_LEVELS: u32 = 32u;
const GRID_SCALE: f32 = 512.0;
// The luminance weights the title's exposure programs use.
const LUMINANCE: vec3<f32> = vec3<f32>(0.2125, 0.7154, 0.0721);
// The brightest a half float holds: a brighter or non-finite pixel is held
// to it (one bad pixel would otherwise spoil the range and its cells).
const HALF_MAX: f32 = 65504.0;

// A pixel's exposed luminance, held to what the target can hold (0 for
// a pixel that is not a number).
fn exposed_luminance(c: vec3<f32>) -> f32 {
    let l = dot(c, LUMINANCE);
    return select(clamp(l, 0.0, HALF_MAX), 0.0, l != l);
}

var<workgroup> local_bins: array<atomic<u32>, 64>;
var<workgroup> local_weighted: array<atomic<u32>, 64>;

// The distance (m) to what pixel `p` shows (far for the sky).
fn distance_at(p: vec2<u32>) -> f32 {
    var d = 0.0;
    for (var s = 0; s < 4; s++) {
        d = max(d, textureLoad(depth, vec2<i32>(p), s));
    }
    if d <= 0.0 {
        return 1e9;
    }
    let ndc = vec2<f32>((f32(p.x) + 0.5) * air.screen.z * 2.0 - 1.0, 1.0 - (f32(p.y) + 0.5) * air.screen.w * 2.0);
    let w = air.unclip * vec4<f32>(ndc, d, 1.0);
    return length(w.xyz / w.w - air.eye.xyz);
}

// How much a pixel `distance` metres away counts (the title's: smoothly
// from the near weight to the middle one, then to the far one).
fn distance_weight(distance: f32) -> f32 {
    if air.depth_weights.w < 0.5 {
        return 1.0;
    }
    let near = air.depth_weights.x;
    let middle = air.depth_weights.y;
    let far = air.depth_weights.z;
    let w = air.depth_weight_values;
    if distance < middle {
        return mix(w.x, w.y, smoothstep(near, max(middle, near + 1e-3), distance));
    }
    return mix(w.y, w.z, smoothstep(middle, max(far, middle + 1e-3), distance));
}

// Whether pixel `p` of a target `size` lies in the metered part.
fn metered(p: vec2<u32>, size: vec2<u32>) -> bool {
    let low = vec2<u32>(floor(air.spot.xy * vec2<f32>(size)));
    let high = vec2<u32>(floor(air.spot.zw * vec2<f32>(size)));
    return all(p >= low) && all(p < high);
}

// Every second pixel each way of the metered part into the histogram,
// and the frame's brightest and darkest.
@compute @workgroup_size(16, 16, 1)
fn cs_histogram(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) index: u32) {
    if index < BINS {
        atomicStore(&local_bins[index], 0u);
        atomicStore(&local_weighted[index], 0u);
    }
    workgroupBarrier();
    let size = textureDimensions(lit);
    let p = id.xy * 2u;
    if p.x < size.x && p.y < size.y {
        let exposed = exposed_luminance(textureLoad(lit, p, 0).rgb);
        let luminance = exposed / max(state.exposure, 1e-12);
        if exposed > 0.0 {
            atomicMax(&histogram.brightest, bitcast<u32>(exposed));
            atomicMax(&histogram.darkest_inverted, ~bitcast<u32>(exposed));
        }
        if luminance > 0.0 && metered(p, size) {
            let t = (log2(luminance) - LOG_LOW) / (LOG_HIGH - LOG_LOW);
            let bin = u32(clamp(t, 0.0, 0.9999) * f32(BINS));
            atomicAdd(&local_bins[bin], 1u);
            atomicAdd(&local_weighted[bin], u32(distance_weight(distance_at(p)) * WEIGHT_SCALE));
        }
    }
    workgroupBarrier();
    if index < BINS {
        atomicAdd(&histogram.counts[index], atomicLoad(&local_bins[index]));
        atomicAdd(&histogram.weighted[index], atomicLoad(&local_weighted[index]));
    }
}

// The mean luminance of the counted pixels between the shares left out
// at either end (counted as they are; the title's `meanKept`), each bin
// by its pixels' mean distance weight (the title's way); 0 for none.
fn trimmed_mean() -> f32 {
    var total = 0u;
    for (var b = 0u; b < BINS; b++) {
        total += atomicLoad(&histogram.counts[b]);
    }
    if total == 0u {
        return 0.0;
    }
    let low = f32(total) * air.exposure.y;
    let high = f32(total) * (1.0 - air.exposure.z);
    var below = 0.0;
    var sum = 0.0;
    var weight = 0.0;
    for (var b = 0u; b < BINS; b++) {
        let count = f32(atomicLoad(&histogram.counts[b]));
        let mean_weight = f32(atomicLoad(&histogram.weighted[b])) / WEIGHT_SCALE / max(count, 1.0);
        // The part of this bin's pixels between the two cuts.
        let kept = max(min(below + count, high) - max(below, low), 0.0) * mean_weight;
        let luminance = exp2(LOG_LOW + (f32(b) + 0.5) / f32(BINS) * (LOG_HIGH - LOG_LOW));
        sum += kept * luminance;
        weight += kept;
        below += count;
    }
    return sum / max(weight, 1e-6);
}

// One of the title's exposure curves at mean luminance `l`: the log2
// exposure.
fn exposure_curve(curve: vec4<f32>, l: f32) -> f32 {
    return curve.x * log(max(l + curve.z, 1e-8)) + curve.w * l + curve.y - 10.0;
}

// The control point `k` of the modifier's compensation curve.
fn curve_point(k: u32) -> vec2<f32> {
    let v = air.exposure_points[k / 2u];
    return select(v.xy, v.zw, k % 2u == 1u);
}

// The point at `t` along the modifier's curve, its control points read
// as a Bezier curve's (de Casteljau's halving: `modifiers.rs`).
fn curve_along(t: f32) -> vec2<f32> {
    var p: array<vec2<f32>, 7>;
    for (var k = 0u; k < 7u; k++) {
        p[k] = curve_point(k);
    }
    for (var level = 6u; level > 0u; level--) {
        for (var k = 0u; k < level; k++) {
            p[k] = mix(p[k], p[k + 1u], t);
        }
    }
    return p[0];
}

// The modifier's compensation at `ev` stops: the curve's x met by halving.
fn modifier_compensation(ev: f32) -> f32 {
    let x = clamp(ev, curve_point(0u).x, curve_point(6u).x);
    var low = 0.0;
    var high = 1.0;
    for (var i = 0; i < 32; i++) {
        let middle = 0.5 * (low + high);
        if curve_along(middle).x < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    return curve_along(0.5 * (low + high)).y;
}

fn has_modifier_curve() -> bool {
    return air.exposure_points[3].z > 0.5;
}

// The timecycle's compensation for a scene of `ev` stops on its curve.
fn compensation_at(ev: f32) -> f32 {
    if has_modifier_curve() {
        return modifier_compensation(ev);
    }
    let range = air.exposure_curve.z - air.exposure_curve.y;
    let t = clamp((ev - air.exposure_curve.y) / range, 0.0, 1.0);
    return air.exposure_curve.w + (air.exposure_more.x - air.exposure_curve.w) * pow(t, air.exposure_more.y);
}

// The log2 exposure the title's `CalculateExposure` takes a scene of mean
// luminance `l` to, before its limits: its curves, or in the key value's
// mode the key over the mean corrected by the compensation curve at that
// (its input the exposure itself, within the curve's input range).
fn exposure_for(l: f32) -> vec2<f32> {
    if air.exposure_mode.y < 0.5 {
        return vec2<f32>(mix(exposure_curve(air.exposure_curve_a, l), exposure_curve(air.exposure_curve_b, l), air.exposure_mode.x), 0.0);
    }
    let ev = log2(air.exposure.x / max(l, 1e-6));
    let compensation = compensation_at(ev);
    return vec2<f32>(ev + compensation, compensation);
}

@compute @workgroup_size(1, 1, 1)
fn cs_adapt() {
    let mean = trimmed_mean();
    let ev = exposure_for(mean);
    // Within the timecycle's limits on the log2 of the multiplier (equal
    // limits fix the exposure, as a script's modifier does), shifted.
    let limited = clamp(ev.x, air.exposure.w, air.exposure_curve.x);
    let target_log = clamp(limited + air.exposure_more.z, air.exposure.w, air.exposure_curve.x);
    let scene = log2(max(mean, 1e-8));
    let compensation = ev.y;
    var log_exposure = target_log;
    let started = state.exposure > 0.0 && abs(state.log_exposure - target_log) < 8.0;
    if started {
        log_exposure = mix(state.log_exposure, target_log, STEP);
    }
    state.log_exposure = log_exposure;
    state.exposure = exp2(log_exposure);
    state.scene = scene;
    state.compensation = compensation;
    for (var b = 0u; b < BINS; b++) {
        atomicStore(&histogram.counts[b], 0u);
        atomicStore(&histogram.weighted[b], 0u);
    }
}

// The cells of the grid across and down for the frame's size.
fn grid_cells() -> vec2<u32> {
    return (vec2<u32>(air.screen.xy) + GRID_CELL - 1u) / GRID_CELL;
}

// The frame's darkest and brightest exposed log2 luminance.
fn exposed_range() -> vec2<f32> {
    let brightest = bitcast<f32>(atomicLoad(&histogram.brightest));
    let darkest = bitcast<f32>(~atomicLoad(&histogram.darkest_inverted));
    return vec2<f32>(log2(max(darkest, 0.0) + 1e-8), log2(max(brightest, 0.0) + 1e-8));
}

// The title's bilateral grid: each pixel's log2 luminance (exposed, every
// second pixel each way) split between the two brightness levels about
// it in its cell, with its weight, in fixed point.
@compute @workgroup_size(16, 16, 1)
fn cs_grid(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(lit);
    let p = id.xy * 2u;
    if p.x >= size.x || p.y >= size.y {
        return;
    }
    let range = exposed_range();
    let log_luminance = log2(exposed_luminance(textureLoad(lit, p, 0).rgb) + 1e-8);
    let t = clamp((log_luminance - range.x) / max(range.y - range.x, 1e-8), 0.0, 1.0);
    let level = t * f32(GRID_LEVELS - 1u);
    let below = u32(floor(level));
    let above = min(below + 1u, GRID_LEVELS - 1u);
    let f = level - f32(below);
    let cells = grid_cells();
    let cell = (p.y / GRID_CELL) * cells.x + p.x / GRID_CELL;
    let at_below = (cell * GRID_LEVELS + below) * 2u;
    let at_above = (cell * GRID_LEVELS + above) * 2u;
    atomicAdd(&grid[at_below], i32((1.0 - f) * log_luminance * GRID_SCALE));
    atomicAdd(&grid[at_below + 1u], i32((1.0 - f) * GRID_SCALE));
    atomicAdd(&grid[at_above], i32(f * log_luminance * GRID_SCALE));
    atomicAdd(&grid[at_above + 1u], i32(f * GRID_SCALE));
}

// Each cell's mean log2 luminance over all its levels: the blurred
// brightness the local exposure falls back on (the title blurs a picture
// of the log luminance; its blur passes are not traced, the cells' means
// read bilinearly stand in).
@compute @workgroup_size(8, 8, 1)
fn cs_grid_cells(@builtin(global_invocation_id) id: vec3<u32>) {
    let cells = grid_cells();
    if id.x >= cells.x || id.y >= cells.y {
        return;
    }
    let cell = id.y * cells.x + id.x;
    var sum = 0.0;
    var weight = 0.0;
    for (var level = 0u; level < GRID_LEVELS; level++) {
        let at = (cell * GRID_LEVELS + level) * 2u;
        sum += f32(atomicLoad(&grid[at]));
        weight += f32(atomicLoad(&grid[at + 1u]));
    }
    cell_means[cell] = select(exposed_range().x, sum / weight, weight > 0.0);
}

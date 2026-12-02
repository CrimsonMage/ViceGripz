// The automatic exposure (`air.wgsl` comes before this file): a
// histogram of the frame's log luminance, then the mean between the
// darkest and the brightest shares the timecycle leaves out, taken to its
// key value and corrected by its compensation curve, the exposure moving
// toward that a step each frame (the next frame is drawn with it).

@group(0) @binding(10) var<storage, read_write> state: ExposureState;
@group(0) @binding(12) var lit: texture_2d<f32>;
@group(0) @binding(13) var<storage, read_write> histogram: array<atomic<u32>, 64>;

struct ExposureState {
    exposure: f32,
    log_exposure: f32,
    scene: f32,
    compensation: f32,
}

const BINS: u32 = 64u;
// The log2 luminances the histogram spans (cd/m²).
const LOG_LOW: f32 = -14.0;
const LOG_HIGH: f32 = 18.0;
// The scene's log2 luminance less this is the compensation curve's
// input (its stops are of another scale, not known: chosen so that a
// sunlit street, some 2^11 cd/m², gets close to three stops more light
// and a room by day two).
const CURVE_OFFSET: f32 = 13.0;
// The compensation darkens a dark scene by as much as the curve says
// (its dark end, four stops): a night street lit by its lamps keeps a
// dark sky and dark corners with the lamps' pools and points bright, as
// the title's nights are seen. (Before the world's lamps were drawn at
// night this was held at 0, as a moonlit street alone went black.)
const COMPENSATION_CEILING: f32 = 4.0;
// Nor brightens one beyond this many stops: the curve's bright end (four
// stops more) whitened a view into a hazy morning sky.
const COMPENSATION_FLOOR: f32 = -2.2;
// EV at ISO 100 less the log2 luminance (cd/m²).
const EV100: f32 = 3.0;
// The share of the way to the target exposure a frame moves.
const STEP: f32 = 0.08;

var<workgroup> local_bins: array<atomic<u32>, 64>;

// Every second pixel each way into the histogram.
@compute @workgroup_size(16, 16, 1)
fn cs_histogram(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) index: u32) {
    if index < BINS {
        atomicStore(&local_bins[index], 0u);
    }
    workgroupBarrier();
    let size = textureDimensions(lit);
    let p = id.xy * 2u;
    if p.x < size.x && p.y < size.y {
        let c = textureLoad(lit, p, 0).rgb;
        let luminance = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)) / max(state.exposure, 1e-12);
        if luminance > 0.0 {
            let t = (log2(luminance) - LOG_LOW) / (LOG_HIGH - LOG_LOW);
            let bin = u32(clamp(t, 0.0, 0.9999) * f32(BINS));
            atomicAdd(&local_bins[bin], 1u);
        }
    }
    workgroupBarrier();
    if index < BINS {
        atomicAdd(&histogram[index], atomicLoad(&local_bins[index]));
    }
}

// The mean log2 luminance of the counted pixels between the shares left
// out at either end.
fn trimmed_mean() -> f32 {
    var total = 0u;
    for (var b = 0u; b < BINS; b++) {
        total += atomicLoad(&histogram[b]);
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
        let count = f32(atomicLoad(&histogram[b]));
        // The part of this bin's pixels between the two cuts.
        let kept = max(min(below + count, high) - max(below, low), 0.0);
        let centre = LOG_LOW + (f32(b) + 0.5) / f32(BINS) * (LOG_HIGH - LOG_LOW);
        sum += kept * centre;
        weight += kept;
        below += count;
    }
    return sum / max(weight, 1.0);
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

@compute @workgroup_size(1, 1, 1)
fn cs_adapt() {
    let scene = trimmed_mean();
    // A modifier's curve is the title's own and taken whole; the cycle's
    // power curve is held to the stops above.
    let curve_compensation = compensation_at(scene - CURVE_OFFSET);
    let compensation = select(clamp(curve_compensation, COMPENSATION_FLOOR, COMPENSATION_CEILING), curve_compensation, has_modifier_curve());
    // The scene's stops after the compensation and the fixed shift,
    // within the timecycle's limits (read as EV at ISO 100: log2 of the
    // luminance times 100 / 12.5).
    let stops = clamp(scene + compensation - air.exposure_more.z + EV100, air.exposure.w, air.exposure_curve.x) - EV100;
    let target_log = log2(air.exposure.x) - stops;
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
        atomicStore(&histogram[b], 0u);
    }
}

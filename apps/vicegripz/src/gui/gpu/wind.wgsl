// The title's wind and the sea it raises, as every program that moves
// something takes them: the frame's wind table (`WindBlock`, made by
// `crate::wind_table`, the evaluator's feed 54) with its one function,
// the wind at a point (`wind_at`); and the sea's waves (`SeaState`, made
// by `crate::ocean`, feed 53) with the slope one wave gives a point
// (`sea_wave`). Joined to the scene's program (the block in
// `FrameUniforms`) and to every program after the shared air (in `Air`).
//
// The title's gust shape and its two noise layers are textures of its own
// not found in the dump; value noise stands in for them (inferred), the
// same as `wind_table.rs` computes on the CPU.

// One frame's wind table (feed 54 item 1a; `WindTable::floats`).
struct WindBlock {
    // xyz the unit direction the wind blows toward (T[160..168]), w 1
    // when on (0: everything stands as modelled).
    direction: vec4<f32>,
    // x the speed near the ground, y aloft (m/s, T[176], T[180]), z the
    // ramp between them per metre of height (T[172]), w WIND_SCALE
    // (T[280]).
    speeds: vec4<f32>,
    // The first noise layer: xy its scroll offset (T[184..188]), z its
    // frequency (T[192]), w how far it jitters a gust front (T[196]).
    noise1: vec4<f32>,
    // The second: xy its offset (T[200..204]), z its frequency (T[208]);
    // w the clock (seconds).
    noise2: vec4<f32>,
    // rgb the gusts' strength by channel (T[212..220]), w the fronts.
    gusts: vec4<f32>,
    // Per gust front (the 60-byte records of slot 32): its position and
    // speed, its direction and texture scale, its velocity and intensity,
    // its perpendicular.
    fronts: array<vec4<f32>, 8>,
}

// Cells across the stand-ins' tiles (`wind_table.rs`): the first noise
// layer, the second, the gust shape.
const WIND_NOISE1_CELLS: i32 = 128;
const WIND_NOISE2_CELLS: i32 = 64;
const WIND_SHAPE_CELLS: i32 = 8;

// A hash of a word (PCG's output step; `wind_table::hash`).
fn wind_hash(x: u32) -> u32 {
    let state = x * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// A number from 0 to 1 for lattice cell `cell` of a tile `cells` wide
// (wrapping) and channel `channel`.
fn wind_lattice(cell: vec2<i32>, cells: i32, channel: u32) -> f32 {
    let x = u32(((cell.x % cells) + cells) % cells);
    let y = u32(((cell.y % cells) + cells) % cells);
    return f32(wind_hash((x * 73856093u) ^ (y * 19349663u) ^ (channel * 83492791u))) / 4294967296.0;
}

// Value noise in three channels (0 to 1) at `uv` (1 a tile) over a tile
// `cells` wide: the stand-in for the title's noise textures.
fn wind_noise(uv: vec2<f32>, cells: i32) -> vec3<f32> {
    let p = uv * f32(cells);
    let base = floor(p);
    let f = p - base;
    let s = f * f * (3.0 - 2.0 * f);
    let cell = vec2<i32>(base);
    var out = vec3<f32>(0.0);
    for (var channel = 0u; channel < 3u; channel++) {
        let a = wind_lattice(cell, cells, channel);
        let b = wind_lattice(cell + vec2<i32>(1, 0), cells, channel);
        let c = wind_lattice(cell + vec2<i32>(0, 1), cells, channel);
        let d = wind_lattice(cell + vec2<i32>(1, 1), cells, channel);
        out[channel] = mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
    }
    return out;
}

// The gust shape at a front's coordinates (the stand-in for the title's
// shape texture: patches that blow and patches that do not).
fn wind_gust_shape(uv: vec2<f32>) -> f32 {
    return smoothstep(0.35, 0.8, wind_noise(uv, WIND_SHAPE_CELLS).x);
}

// The global wind at `p` (feed 54 item 1c step 3).
fn wind_global_at(w: WindBlock, p: vec3<f32>) -> vec3<f32> {
    return w.direction.xyz * mix(w.speeds.x, w.speeds.y, saturate(w.speeds.z * p.z));
}

// What the gust fronts add at `p` (item 1c step 5): each front's shape
// about it, jittered by the first noise layer, times its intensity, the
// second layer by channel and the first's direction; the largest by
// channel, summed, times the fastest front's velocity.
fn wind_gusts_at(w: WindBlock, p: vec3<f32>) -> vec3<f32> {
    let n1 = wind_noise((p.xy - w.noise1.xy) * w.noise1.z, WIND_NOISE1_CELLS);
    let n2 = wind_noise((p.xy - w.noise2.xy) * w.noise2.z, WIND_NOISE2_CELLS);
    let towards = n1 / max(length(n1), 1e-6);
    var most = vec3<f32>(0.0);
    var fastest = vec3<f32>(0.0);
    var fastest_speed = -1.0;
    let fronts = u32(w.gusts.w);
    for (var r = 0u; r < fronts; r++) {
        let position = w.fronts[4u * r];
        let direction = w.fronts[4u * r + 1u];
        let velocity = w.fronts[4u * r + 2u];
        let perpendicular = w.fronts[4u * r + 3u];
        var d = p - position.xyz;
        d = vec3<f32>(d.xy + w.noise1.w * (n1.xy * 2.0 - 1.0), d.z);
        let uv = vec2<f32>(dot(perpendicular.xyz, d), -dot(direction.xyz, d)) * direction.w;
        most = max(most, velocity.w * w.gusts.rgb * n2 * wind_gust_shape(uv) * towards);
        let speed = dot(velocity.xyz, velocity.xyz);
        if speed > fastest_speed {
            fastest_speed = speed;
            fastest = velocity.xyz;
        }
    }
    return fastest * (most.x + most.y + most.z);
}

// The wind that moves things at `p` (item 1c step 7): WIND_SCALE times
// the global wind and the gusts; nothing while the wind is off.
fn wind_at(w: WindBlock, p: vec3<f32>) -> vec3<f32> {
    if w.direction.w < 0.5 {
        return vec3<f32>(0.0);
    }
    return w.speeds.w * (wind_global_at(w, p) + wind_gusts_at(w, p));
}

// ---- The sea ----

// The sea's waves (`crate::ocean`): a wind-driven spectrum sampled into
// waves, the largest first.
struct SeaState {
    // x the Beaufort number, y the wind speed the waves stand for (m/s),
    // z the waves, w the tide's offset (m).
    state: vec4<f32>,
    // Per wave: xy its wavenumber vector (radians a metre, along the way
    // it travels), z its amplitude (m), w its phase (radians).
    waves: array<vec4<f32>, 64>,
}

// How the pixel sees the water: its footprint across the view (metres),
// how much longer it is along the view (one over the squared sine of the
// grazing angle, less one), and the view's way across the water.
struct SeaFootprint {
    size: f32,
    stretch: f32,
    along: vec2<f32>,
}

// The footprint of a pixel `pixel_metres` across, seen along `view` (unit,
// from the eye).
fn sea_footprint(view: vec3<f32>, pixel_metres: f32) -> SeaFootprint {
    var out: SeaFootprint;
    let grazing = max(abs(view.z), 0.02);
    out.size = pixel_metres;
    out.stretch = 1.0 / (grazing * grazing) - 1.0;
    let flat = view.xy;
    out.along = select(vec2<f32>(1.0, 0.0), flat / max(length(flat), 1e-6), dot(flat, flat) > 1e-12);
    return out;
}

// What one wave gives the surface at `p` after `seconds`, its amplitude
// times `weight` (the depth's budget): xy the slope it adds where the
// pixel resolves it, zw the variance of the slope it leaves unresolved
// along the view and across it. The phase moves at the deep-water
// dispersion the title's ocean uses, omega = sqrt(g k) (feed 53 1.3,
// read); a wave fades out where it is finer than the footprint (the
// title's mip and slope variance roll-off, water-shading 2c, stood in
// for), its slope going into the variance.
fn sea_wave(wave: vec4<f32>, weight: f32, p: vec2<f32>, seconds: f32, footprint: SeaFootprint) -> vec4<f32> {
    let k = length(wave.xy);
    if k < 1e-6 {
        return vec4<f32>(0.0);
    }
    let direction = wave.xy / k;
    let phase = dot(wave.xy, p) - sqrt(9.81 * k) * seconds + wave.w;
    let along = dot(direction, footprint.along);
    // Half a wave per pixel is the finest the pixel can show (k times
    // the footprint at pi); the wave fades out well before it (to a third
    // at four pixels a wave), so the sum does not alias into speckle.
    let seen = k * footprint.size / 3.14159265;
    let resolved = exp(-4.0 * seen * seen * (1.0 + along * along * footprint.stretch));
    let slope = wave.z * weight * k;
    let unresolved = 0.5 * slope * slope * (1.0 - resolved * resolved);
    return vec4<f32>(-direction * slope * sin(phase) * resolved, unresolved * along * along, unresolved * (1.0 - along * along));
}

// The share of a wave of amplitude `amplitude` the depth allows, and
// what is left after it (`left` and the result's y: the square of the
// depth not yet taken; feed 53 3.1: the title fills its layers'
// amplitudes from the water's depth, the largest first). Done here per
// wave, the waves taken together in quadrature as random waves add
// (inferred; summed outright, the long waves of a storm took all of a
// harbour's few metres and left it a mirror).
fn sea_depth_budget(amplitude: f32, left: f32) -> vec2<f32> {
    let square = amplitude * amplitude;
    let used = min(left, square);
    return vec2<f32>(sqrt(used / max(square, 1e-12)), left - used);
}

// The normal of a slope (z up; `down` turns it for a surface seen from
// below).
fn sea_normal(slope: vec2<f32>, down: bool) -> vec3<f32> {
    return normalize(vec3<f32>(-slope, 1.0) * select(1.0, -1.0, down));
}

// The frame's light onto the window (`air.wgsl` comes before this file):
// the title's local exposure where the timecycle turns it on (each part
// of the picture taken toward its own brightness through the bilateral
// grid `exposure.wgsl` fills), then the timecycle's filmic tone curve
// (Hable's, with its parameters) over the exposed light, encoded as
// sRGB, opaque (the sky is drawn).

@group(0) @binding(4) var graded: texture_2d<f32>;
// The bilateral grid: per cell and brightness level, the weighted sum of
// log2 luminance and the weight (fixed point); each cell's mean; the
// frame's brightest and darkest exposed luminance (`exposure.wgsl`).
@group(0) @binding(22) var<storage, read> grid: array<i32>;
@group(0) @binding(23) var<storage, read> cell_means: array<f32>;
@group(0) @binding(24) var<storage, read> histogram: Histogram;

struct Histogram {
    counts: array<u32, 64>,
    weighted: array<u32, 64>,
    brightest: u32,
    darkest_inverted: u32,
}

const GRID_CELL: f32 = 64.0;
const GRID_LEVELS: u32 = 32u;
const LUMINANCE: vec3<f32> = vec3<f32>(0.2125, 0.7154, 0.0721);
// log2 of a middle grey, 0.18: the local exposure's pivot.
const MIDDLE_GREY_STOPS: f32 = 2.473931;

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

fn grid_cells() -> vec2<i32> {
    return vec2<i32>(ceil(air.screen.xy / GRID_CELL));
}

// The grid's sums at a cell and level (weighted log2 luminance, weight).
fn grid_at(cell: vec2<i32>, level: i32) -> vec2<f32> {
    let cells = grid_cells();
    let c = clamp(cell, vec2<i32>(0), cells - 1);
    let at = (u32(c.y * cells.x + c.x) * GRID_LEVELS + u32(clamp(level, 0, i32(GRID_LEVELS) - 1))) * 2u;
    return vec2<f32>(f32(grid[at]), f32(grid[at + 1u]));
}

// The grid read trilinearly at `cell` (in cells, their middles at the
// halves) and `level` (in levels).
fn grid_read(cell: vec2<f32>, level: f32) -> vec2<f32> {
    let base = vec2<i32>(floor(cell));
    let f = cell - floor(cell);
    let low = i32(floor(level));
    let fl = level - floor(level);
    var sum = vec2<f32>(0.0);
    for (var k = 0; k < 8; k++) {
        let o = vec2<i32>(k & 1, (k >> 1) & 1);
        let up = (k >> 2) & 1;
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1) * select(1.0 - fl, fl, up == 1);
        sum += w * grid_at(base + o, low + up);
    }
    return sum;
}

// The cells' means read bilinearly at `cell`.
fn blurred(cell: vec2<f32>) -> f32 {
    let cells = grid_cells();
    let base = vec2<i32>(floor(cell));
    let f = cell - floor(cell);
    var sum = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1);
        let c = clamp(base + o, vec2<i32>(0), cells - 1);
        let w = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        sum += w * cell_means[c.y * cells.x + c.x];
    }
    return sum;
}

// The title's local exposure of the exposed `light` at the pixel `p`:
// its brightness's base (the grid sliced at the pixel's own brightness,
// toward the blurred brightness by the timecycle's share) taken about a
// middle grey by the shadows' or the highlights' contrast, the detail
// over it by the detail's.
fn local_exposure(light: vec3<f32>, p: vec2<f32>) -> vec3<f32> {
    let brightest = bitcast<f32>(histogram.brightest);
    let darkest = bitcast<f32>(~histogram.darkest_inverted);
    let low = log2(max(darkest, 0.0) + 1e-8);
    let high = log2(max(brightest, 0.0) + 1e-8);
    let luminance = dot(light, LUMINANCE);
    let pixel = log2(1e-8 + select(clamp(luminance, 0.0, 65504.0), 0.0, luminance != luminance));
    let t = clamp((pixel - low) / max(high - low, 1e-8), 0.0, 1.0);
    let cell = p / GRID_CELL - 0.5;
    let g = grid_read(cell, t * f32(GRID_LEVELS - 1u));
    let blur = blurred(cell);
    let sliced = select(g.x / g.y, blur, abs(g.y) < 0.001 * 512.0);
    let base = mix(sliced, blur, air.local_more.x);
    let from_grey = base + MIDDLE_GREY_STOPS;
    let contrast = select(air.local_exposure.y, air.local_exposure.z, from_grey > 0.0);
    let gain = exp2(contrast * from_grey + air.local_exposure.w * (pixel - base) - MIDDLE_GREY_STOPS - pixel);
    return light * gain;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(graded));
    let at = clamp(vec2<i32>(in.uv * vec2<f32>(size)), vec2<i32>(0), size - 1);
    var exposed = max(textureLoad(graded, at, 0).rgb, vec3<f32>(0.0));
    if air.local_exposure.x > 0.5 {
        exposed = local_exposure(exposed, vec2<f32>(at) + 0.5);
    }
    let light = exposed * air.tonemap_more.w;
    let white = filmic(vec3<f32>(air.tonemap_more.z));
    let mapped = clamp(filmic(light) / white, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(to_srgb(mapped), 1.0);
}

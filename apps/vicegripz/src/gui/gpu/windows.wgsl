// The night's lit windows as the title draws them (`windows.rs`): its two
// `DistantObjects` passes over the windows of the maps, ported from the
// evaluator's capture (feed `interior-day-and-reflections`, A1.3, and the
// programs `VS_DistantWindowEmissives` and `PS_DistantWindowEmissives`).
//
// - `DISTANT_WINDOW_EMISSIVES_DEFERRED`: a box per window, its pixel
//   program acting on the G-buffer's interior-window pixels alone, which
//   it lights by DEFERRED_MULTIPLIER times the box's colour. Our frame is
//   shaded forward, so the boxes write that factor into layer 0 of the
//   window light target, before the colour pass; there an interior's
//   window (`families/interior.wgsl`, the programs the title's G-buffer
//   marks as interior windows) multiplies its room's light by it
//   (`scene.wgsl`, `night_window_factor`).
// - `DISTANT_WINDOW_EMISSIVES`: a quad per window, added in a forward
//   pass, on pixels that are not interior windows (both pixel programs
//   read the pixel's material class, an id modulo 30: the deferred acts
//   on classes 4, 23 and 24, the forward on the others): the window's colour
//   times GLOW_MULTIPLIER times its look's texel to the power
//   GLOW_TEXTURE_POWER. Ours writes that glow into layer 1, and the
//   colour pass adds it to what is not an interior's window
//   (`far_window_glow`).
//
// Both take a window's size from a curve by its distance, times a growth
// with depth (READ in the vertex program). Ours, not the title's: a
// pixel is lit only where the frame's own surface lies in the window's
// box or on its quad's plane (the depth buffer read back to a place),
// so no light lies outside a drawn building; and the quad's light is
// spread over each pixel by how much of the pixel the window covers, so
// a window smaller than a pixel neither vanishes nor flickers.

struct Params {
    // World to clip space, depth reversed, columns first; and back.
    clip: mat4x4<f32>,
    unclip: mat4x4<f32>,
    // xyz the eye, w a pixel's size in metres a metre away.
    eye: vec4<f32>,
    // The target's width and height and their inverses.
    screen: vec4<f32>,
}

// A window as `lamps.rs` hands it among the frame's lights: a corner, its
// width and its height as vectors (the window lies back from the corner
// along both), and its light's colour (the title's bytes over 255; black
// where it is not lit); the last two vectors are a light's plane and
// cone scale (`PointLight` of `scene.wgsl`), unused by a window.
struct WindowRecord {
    corner: vec4<f32>,
    across: vec4<f32>,
    up: vec4<f32>,
    light: vec4<f32>,
    unused: array<vec4<f32>, 2>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> windows: array<WindowRecord>;
@group(0) @binding(2) var scene_depth: texture_depth_multisampled_2d;

// The deferred pass's constants (the evaluator's capture, the constant
// block b25 of space 1, MEASURED): the multiplier on a room's light
// (+32), and the box's size by distance as a base and three steps
// (weights +0..+12 at distances +16..+28; visualsettings.dat's
// `deferredQuadScales` 1 throughout).
const DEFERRED_MULTIPLIER = 50.0;
const DEFERRED_SIZE_WEIGHTS = vec4<f32>(1.0, 0.0, 0.0, 0.0);
const DEFERRED_SIZE_DISTANCES = vec4<f32>(0.0, 50.0, 200.0, 500.0);
// The forward glow's constants (the same block, MEASURED): its
// multiplier per unit of colour (+80: 250 per byte over 255) and the
// power of its look's texel (+96).
const GLOW_MULTIPLIER = 250.0;
const GLOW_TEXTURE_POWER = 1.3;
// The glow's size by distance: visualsettings.dat's `additiveQuadScales`
// 0, 0.2, 0.5, 1 at `additiveQuadDistances` 80, 100, 200, 500 (READ),
// as the vertex program's base and steps (inferred: how the title fills
// its block from the file is not read). No glow nearer than 80 m.
const GLOW_SIZE_WEIGHTS = vec4<f32>(0.0, 0.2, 0.3, 0.5);
const GLOW_SIZE_DISTANCES = vec4<f32>(80.0, 100.0, 200.0, 500.0);
// The growth with depth (READ): the vertex program multiplies the size
// by the window's depth over a divisor, held between 1 and 4. The
// divisor is two values not read (inferred: the depth at which a pixel
// spans GROWTH_METRES_PER_PIXEL, so a far window keeps some pixels).
const GROWTH_RANGE = vec2<f32>(1.0, 4.0);
const GROWTH_METRES_PER_PIXEL = 0.5;
// How deep a window's box reaches either side of its glass (inferred:
// the title takes it from a per-group table not read).
const BOX_HALF_DEPTH = 0.5;
// Ours: how far off a quad's plane a surface may lie and still take its
// glow (a coarser model's facade stands off the windows' glass): at
// least PLANE_TOLERANCE metres, or PLANE_TOLERANCE_PIXELS pixels far off.
const PLANE_TOLERANCE = 1.0;
const PLANE_TOLERANCE_PIXELS = 2.0;
// The stand-in for the title's atlas of window looks (16 by 16 cells,
// `windowemissives.textureAtlasGridSize`; which texture it is is not
// found): a flat white texel.
const LOOK_TEXEL = 1.0;
// A slanted facade's footprint grows by one over the cosine, held here.
const LEAST_FACING = 0.25;

// A box's twelve triangles over its eight corners (bit 0 back along the
// width, bit 1 along the height, bit 2 behind the glass). Both faces
// are drawn (the fragment's test is what decides), so the box covers
// its pixels with the eye inside it too.
const BOX_CORNERS = array<u32, 36>(
    0u, 2u, 1u, 1u, 2u, 3u,
    4u, 5u, 6u, 5u, 7u, 6u,
    0u, 1u, 4u, 1u, 5u, 4u,
    2u, 6u, 3u, 3u, 6u, 7u,
    0u, 4u, 2u, 2u, 4u, 6u,
    1u, 3u, 5u, 3u, 7u, 5u);
// A quad's two triangles over its four corners.
const QUAD_CORNERS = array<u32, 6>(0u, 2u, 1u, 1u, 2u, 3u);

// What a window's pixels take of it: its middle, its width and height
// as drawn (scaled), its glass's normal, and its colour.
struct Shape {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) middle: vec3<f32>,
    @location(1) @interpolate(flat) across: vec3<f32>,
    @location(2) @interpolate(flat) up: vec3<f32>,
    @location(3) @interpolate(flat) normal: vec3<f32>,
    @location(4) @interpolate(flat) colour: vec3<f32>,
}

// The title's size curve: a base plus three steps, each ramping in over
// its pair of distances.
fn size_curve(weights: vec4<f32>, distances: vec4<f32>, depth: f32) -> f32 {
    let ramps = clamp((vec3<f32>(depth) - distances.xyz) / max(distances.yzw - distances.xyz, vec3<f32>(1e-3)), vec3<f32>(0.0), vec3<f32>(1.0));
    return weights.x + dot(weights.yzw, ramps);
}

// The growth of a window at `depth` metres along the view.
fn growth(depth: f32) -> f32 {
    return clamp(depth * params.eye.w / GROWTH_METRES_PER_PIXEL, GROWTH_RANGE.x, GROWTH_RANGE.y);
}

// A pixel's size in metres on a surface `depth` metres along the view.
fn pixel_metres(depth: f32) -> f32 {
    return depth * params.eye.w;
}

// The middle of window `w`: back from its corner by half of each edge.
fn middle_of(w: WindowRecord) -> vec3<f32> {
    return w.corner.xyz - 0.5 * (w.across.xyz + w.up.xyz);
}

fn depth_along_view(p: vec3<f32>) -> f32 {
    return (params.clip * vec4<f32>(p, 1.0)).w;
}

// A shape that draws nothing (outside the clip volume).
fn nothing() -> Shape {
    var out: Shape;
    out.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    return out;
}

// The shape of window `w` scaled by `scale` about its middle.
fn shape_of(w: WindowRecord, scale: f32) -> Shape {
    var out: Shape;
    out.middle = middle_of(w);
    out.across = w.across.xyz * scale;
    out.up = w.up.xyz * scale;
    out.normal = normalize(cross(w.across.xyz, w.up.xyz));
    out.colour = w.light.rgb;
    return out;
}

// Corner `corner` of the shape (bits as BOX_CORNERS), its width and
// height grown by `margin` metres each side, its depth `half_depth`.
fn corner_at(s: Shape, corner: u32, margin: f32, half_depth: f32) -> vec3<f32> {
    let side = vec3<f32>(f32(corner & 1u), f32((corner >> 1u) & 1u), f32((corner >> 2u) & 1u)) - 0.5;
    let across = s.across * (1.0 + 2.0 * margin / max(length(s.across), 1e-4));
    let up = s.up * (1.0 + 2.0 * margin / max(length(s.up), 1e-4));
    return s.middle - side.x * across - side.y * up - side.z * 2.0 * half_depth * s.normal;
}

// The deferred pass's box about window `index`.
@vertex
fn vs_box(@builtin(vertex_index) vertex: u32, @builtin(instance_index) index: u32) -> Shape {
    let w = windows[index];
    let depth = depth_along_view(middle_of(w));
    let scale = size_curve(DEFERRED_SIZE_WEIGHTS, DEFERRED_SIZE_DISTANCES, depth) * growth(depth);
    if scale <= 0.0 {
        return nothing();
    }
    var out = shape_of(w, scale);
    out.clip = params.clip * vec4<f32>(corner_at(out, BOX_CORNERS[vertex], 0.0, BOX_HALF_DEPTH), 1.0);
    return out;
}

// The forward glow's quad about window `index`, a pixel wider each way
// (its light is spread over the pixels it touches, `fs_glow`).
@vertex
fn vs_glow(@builtin(vertex_index) vertex: u32, @builtin(instance_index) index: u32) -> Shape {
    let w = windows[index];
    let middle = middle_of(w);
    let depth = depth_along_view(middle);
    let scale = size_curve(GLOW_SIZE_WEIGHTS, GLOW_SIZE_DISTANCES, depth) * growth(depth);
    if scale <= 0.0 || max(w.light.r, max(w.light.g, w.light.b)) <= 0.0 || depth <= 0.0 {
        return nothing();
    }
    var out = shape_of(w, scale);
    let facing = max(abs(dot(out.normal, normalize(params.eye.xyz - middle))), LEAST_FACING);
    let margin = pixel_metres(depth) / facing;
    out.clip = params.clip * vec4<f32>(corner_at(out, QUAD_CORNERS[vertex], margin, 0.0), 1.0);
    return out;
}

// The frame's surface at a pixel, as a place in the world; w 0 where
// nothing is drawn (the sky).
fn surface_at(pixel: vec2<f32>) -> vec4<f32> {
    let p = vec2<i32>(pixel);
    let stored = textureLoad(scene_depth, p, 0);
    if stored <= 0.0 {
        return vec4<f32>(0.0);
    }
    let ndc = vec2<f32>((f32(p.x) + 0.5) * params.screen.z * 2.0 - 1.0, 1.0 - (f32(p.y) + 0.5) * params.screen.w * 2.0);
    let w = params.unclip * vec4<f32>(ndc, stored, 1.0);
    return vec4<f32>(w.xyz / w.w, 1.0);
}

// Where `offset` (from the shape's middle) lies across its width and
// height, in shares of them (0 the middle, ±0.5 the edges; the two edges
// need not be square), and off its glass in metres.
fn local_place(s: Shape, offset: vec3<f32>) -> vec3<f32> {
    let aa = dot(s.across, s.across);
    let au = dot(s.across, s.up);
    let uu = dot(s.up, s.up);
    let qa = dot(offset, s.across);
    let qu = dot(offset, s.up);
    let determinant = max(aa * uu - au * au, 1e-8);
    // Back from the corner is the way the edges point: the shares are
    // taken against them.
    let x = -(qa * uu - qu * au) / determinant;
    let y = -(qu * aa - qa * au) / determinant;
    return vec3<f32>(x, y, dot(offset, s.normal));
}

// The share of a pixel `footprint` wide about `x` that lies within
// -0.5 to 0.5 (a box filter).
fn covered(x: f32, footprint: f32) -> f32 {
    let f = max(footprint, 1e-4);
    return clamp(min(x + 0.5 * f, 0.5) - max(x - 0.5 * f, -0.5), 0.0, f) / f;
}

// Layer 0: the deferred factor (the room light's multiplier, and 1 where
// a box covers the surface), where the frame's surface lies in the box.
@fragment
fn fs_box(in: Shape) -> @location(0) vec4<f32> {
    let surface = surface_at(in.clip.xy);
    if surface.w <= 0.0 {
        discard;
    }
    let place = local_place(in, surface.xyz - in.middle);
    if max(abs(place.x), abs(place.y)) > 0.5 || abs(place.z) > BOX_HALF_DEPTH {
        discard;
    }
    return vec4<f32>(DEFERRED_MULTIPLIER * in.colour, 1.0);
}

// Layer 1: the far glow (cd/m², the title's units), where the frame's
// surface lies on the quad's plane, by how much of the pixel the window
// covers.
@fragment
fn fs_glow(in: Shape) -> @location(1) vec4<f32> {
    let surface = surface_at(in.clip.xy);
    if surface.w <= 0.0 {
        discard;
    }
    let place = local_place(in, surface.xyz - in.middle);
    let depth = max(depth_along_view(surface.xyz), 1e-3);
    if abs(place.z) > max(PLANE_TOLERANCE, PLANE_TOLERANCE_PIXELS * pixel_metres(depth)) {
        discard;
    }
    let facing = max(abs(dot(in.normal, normalize(params.eye.xyz - surface.xyz))), LEAST_FACING);
    let footprint = pixel_metres(depth) / facing;
    let share = covered(place.x, footprint / max(length(in.across), 1e-4)) * covered(place.y, footprint / max(length(in.up), 1e-4));
    if share <= 0.0 {
        discard;
    }
    let glow = in.colour * GLOW_MULTIPLIER * pow(LOOK_TEXEL, GLOW_TEXTURE_POWER) * share;
    return vec4<f32>(glow, 0.0);
}

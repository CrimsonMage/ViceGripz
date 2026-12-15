// The 3D views' models: instanced, shaded by the families of `look.rs`
// with the reflectance model of the title's deferred lighting (as read
// from its programs): GGX distribution, height-correlated Smith
// visibility, Schlick's Fresnel with a reflectance at grazing angles
// taken from the one at normal incidence, and a Burley diffuse with
// retro-reflection. Light: one sun with cascaded shadows, and the sky as
// image-based light (irradiance and prefiltered reflections made by
// `ibl.wgsl`), occluded by the screen-space ambient occlusion
// (`ssao.wgsl`). Colours are linear; the picture is tone-mapped when it
// is put on the window (`composite.wgsl`). Depth is reversed (1 at the
// near plane, 0 at the far) in a 32-bit float buffer.

enable wgpu_binding_array;

struct FrameUniforms {
    // The camera to clip space, columns first, depth reversed.
    clip: mat4x4<f32>,
    // The world to each shadow cascade's clip space.
    shadow: array<mat4x4<f32>, 3>,
    // xyz the eye, w the exposure.
    eye: vec4<f32>,
    // xyz toward the sun, w its strength.
    sun: vec4<f32>,
    // rgb the sun's colour, a the sky light's strength.
    sun_colour: vec4<f32>,
    // The far end of each cascade along the view, w their count.
    splits: vec4<f32>,
    // x the families' shading on, y the emissive materials' scale, one
    // unit for every family (0 unlit; the lights' scale lit under the
    // fixed day and night, cd/m² per unit under the timecycle), z grime
    // level, w flat.
    switches: vec4<f32>,
    // The target's width and height and their inverses.
    screen: vec4<f32>,
    // xyz the direction looked in, w the ambient occlusion's strength.
    forward: vec4<f32>,
    // x the lights that light hair (the first of `lights`; surfaces take
    // those of their cell of `light_grid`), y the
    // lights drawn as glows (all of them), z what their colours (candela)
    // are multiplied by (1 under the timecycle), w the
    // share of the sky's light that reaches what stands indoors (1 under
    // the fixed day and night).
    lights: vec4<f32>,
    // The frame's wind table (`wind.wgsl`): what sways the plants
    // (`families/flora.wgsl`) and runs the water's waves.
    wind: WindBlock,
    // x 1 at night, 0 by day (the emissive layers' night multiplier); y
    // 1 where the sun's shadows were traced by rays (`ray_shadow`); z 1
    // where the screen's reflections were traced (`screen_reflections`);
    // w the standing water's tint map's place in the texture table (0
    // none: `standing_tint`).
    hour: vec4<f32>,
    // x the rooms the rooms' buffer holds (`rooms`), y the standing
    // water's density map's place in the texture table (0 none), z how
    // wet the world is and w how soaked (0 to 1: the timecycle's rain).
    indoor: vec4<f32>,
    // The sea's waves (`wind.wgsl`).
    sea: SeaState,
    // What the temporal resolve (`temporal.wgsl`) asks of the frame,
    // all 0 where it does not run: x the screen doors' phase, 0 to 63
    // (the title moves their noise each frame for the resolve to
    // average); y the mip bias of the materials' textures (`biased`).
    temporal: vec4<f32>,
}

// A texture read's gradient scaled by the frame's mip bias, for the
// reads that pass their own gradients (the others pass the bias). The
// resolve averages the frames' jittered pixels, a pixel-wide box over
// the picture; the textures are read that much sharper to keep their
// detail, as the title's samplers (read at its two-thirds-sized render)
// are biased by its ratio (the evaluator's ground-fidelity note, 3.2:
// inferred).
fn biased(gradient: vec2<f32>) -> vec2<f32> {
    return gradient * exp2(frame.temporal.y);
}

// A light near the eye: its place and reach in metres, its colour as
// linear light at a metre's distance, its kind (1 point, 2 spot, 4
// capsule; capsules are lit as points here, spots in their cone).
struct PointLight {
    place: vec4<f32>,
    colour: vec4<f32>,
    // A spot's direction, and the cosine of its cone's half angle (-1:
    // all round).
    cone: vec4<f32>,
    // What its glow is drawn with (`lamps.rs`, `vs_glow`): rgb the
    // colour, w what is drawn: a distant list's point by its category (0
    // to 2; 4 to 6 when it stands in for a light effect drawn here), a corona (GLOW_CORONA plus its size), a lit window
    // (16: drawn by `windows.wgsl`, its place, colour and cone its corner
    // and edges), or nothing (below 0).
    glow: vec4<f32>,
    // Its clip plane in the title's record form (`lamps.rs`; all zero
    // none): `light_shape`.
    plane: vec4<f32>,
    // x a spot's cone scale, 1 / (cos inner - cos outer); yzw unused.
    shape: vec4<f32>,
}

// What changes per drawn part.
struct PartUniforms {
    // The tint (rgb, as picked: sRGB) and whether it applies (a).
    tint: vec4<f32>,
    // The material's values: bumpiness, specular scale, fresnel, hard alpha.
    values: vec4<f32>,
    family: u32,
    // Bit n: texture slot n is bound (colour, layer, grime, normal,
    // specular, emissive, packed, detail, palette); bit 8 hair cards
    // (the palette's bit is 9).
    flags: u32,
    // 0 the solid pass, 1 the blended; a shadow pass's cascade.
    pass_: u32,
    // Bit 0 the wireframe; bits 8 to 15 a garment's layer; 16 to 23 a
    // hair part's slot; 24 to 31 a vehicle part's slot map plus one.
    wire: u32,
    // x the material's emissive multiplier.
    more: vec4<f32>,
}

@group(0) @binding(0) var<uniform> frame: FrameUniforms;
@group(0) @binding(1) var linear_repeat: sampler;
@group(0) @binding(2) var linear_clamp: sampler;
@group(0) @binding(3) var shadow_compare: sampler_comparison;
@group(0) @binding(4) var shadow_map: texture_depth_2d_array;
@group(0) @binding(5) var irradiance: texture_cube<f32>;
@group(0) @binding(6) var prefiltered: texture_cube<f32>;
@group(0) @binding(7) var env_lut: texture_2d<f32>;
@group(0) @binding(8) var ambient_occlusion: texture_2d<f32>;
@group(0) @binding(9) var<storage, read> lights: array<PointLight>;
// Which lights reach which part of the view (`light_grid.rs`): per cell
// the first of its lights in the list after the cells and how many,
// then the list of the lights' numbers.
@group(0) @binding(11) var<storage, read> light_grid: array<u32>;
// The rooms' light (`gpu/rooms.rs`): per room two vectors (where its
// openings start and how many; the sun's light bounced about it, lux),
// then per opening its four corners (the first's w its weight).
@group(0) @binding(10) var<storage, read> rooms: array<vec4<f32>>;
// The sun's shadows traced by rays this frame (`raytrace.wgsl`), where
// `frame.hour.y` is 1: per pixel the distance from the eye of the surface
// traced, negative where it is in shadow.
@group(0) @binding(16) var ray_shadow: texture_2d<f32>;
// The screen's reflections at half resolution (`reflect.wgsl`): the
// colour as the previous frame's picture holds it (times its exposure),
// how sure the hit is.
@group(0) @binding(17) var screen_reflections: texture_2d<f32>;
// The night's window light (`windows.wgsl`), drawn after the depth pass:
// layer 0 the title's factor on an interior window's room light (rgb; a
// 1 where a window's box covers the pixel), layer 1 a far window's glow
// (cd/m²) on what is not an interior's window.
@group(0) @binding(18) var window_light: texture_2d_array<f32>;
// Every texture the frame's materials sample, bound once for the frame
// (`materials.rs`): a material's record names its maps by their place here
// (`MapSlots`), place 0 a white texel. Sized for the backends that cannot
// write an unsized array (DX12); the device's table may hold fewer, and
// no place past it is named.
@group(1) @binding(0) var material_textures: binding_array<texture_2d<f32>, 4096>;
// The detail atlas (a 2D array, the frame's), and the materials' cube maps
// (`cubes.rs`) by their place in the record's `cubes`: x an interior's
// room colour (sRGB), y its light; place 0 a one-texel grey cube.
@group(1) @binding(1) var t_atlas: texture_2d_array<f32>;
@group(1) @binding(2) var material_cubes: binding_array<texture_cube<f32>, 256>;

// A four-layer material's values (one component per layer where not
// said): two coordinate transforms (scale xy, offset zw), which a layer
// takes (1 the first), the bumpiness, and the height blend's contrast,
// threshold and softness.
struct UberValues {
    transform_a: vec4<f32>,
    transform_b: vec4<f32>,
    uv_set: vec4<f32>,
    bumpiness: vec4<f32>,
    contrast: vec4<f32>,
    threshold: vec4<f32>,
    softness: vec4<f32>,
    // The overlay's mode (1 multiply, else by the colour's luminance),
    // intensity and amount; the tint's mode (1 multiply, else by
    // luminance), scale and amount; switches: tint, the overlay masked by
    // the surface map's alpha, the tint so masked, the overlay's set.
    overlay_mode: vec4<f32>,
    overlay_intensity: vec4<f32>,
    overlay_amount: vec4<f32>,
    tint_mode: vec4<f32>,
    tint_scale: vec4<f32>,
    tint_amount: vec4<f32>,
    switches: vec4<f32>,
    // A two-layer material's blend mask weights; whether to invert it,
    // its coordinate set, how much the material maps mask the tints,
    // whether the blend mask is there.
    masks: vec4<f32>,
    mask_switches: vec4<f32>,
    // A standard-like material's tint colour (as stored, sRGB) and the
    // packed map's mask of the tint; the hardening, the specular
    // antialiasing, the grazing roughening.
    surface_tint: vec4<f32>,
    surface_terms: vec4<f32>,
    // A four-layer material's wide normal map's coordinate set (x: 1 the
    // first, 2 the second, 0 not drawn; `uber_wide_normal`).
    wide_set: vec4<f32>,
    // A four-layer material's height scale and bias per layer, as the
    // weathering reads its heights (`uber_weathering_height`).
    height_scale: vec4<f32>,
    height_bias: vec4<f32>,
    // A four-layer material's switch per layer that hands the layer's
    // share to the tile's terrain term (1 the ground shows; `ground.wgsl`).
    terrain_switches: vec4<f32>,
}

// The draw's material: its record among the frame's, a uniform reached by
// the draw's dynamic offset (`materials.rs`). The last group, so changing
// it per draw rebinds nothing else (group 2 is the strand programs' own).
// A material's maps' places in `material_textures` (`look::Uber`'s
// slots, in this order): colour, second layer, grime, normal, specular,
// emissive, packed, detail, tint palette, then a four-layer material's
// colours, normal maps, surface maps and mask, the overlay, and its wide
// normal map (`uber_wide_normal`). Colour
// maps come through sRGB views (linear when sampled). Named fields, not
// an array indexed by a constant passed to a function: an index read
// straight from the record is one the shader can prove is the same over
// the draw, so no device needs indexing that varies per pixel.
struct MapSlots {
    colour: u32,
    layer: u32,
    dirt: u32,
    normal: u32,
    specular: u32,
    emissive: u32,
    packed: u32,
    detail: u32,
    palette: u32,
    colour0: u32,
    colour1: u32,
    colour2: u32,
    colour3: u32,
    normal0: u32,
    normal1: u32,
    normal2: u32,
    normal3: u32,
    surface0: u32,
    surface1: u32,
    surface2: u32,
    surface3: u32,
    mask: u32,
    overlay: u32,
    wide_normal: u32,
}

struct MaterialRecord {
    uber: UberValues,
    maps: MapSlots,
    // Its cube maps' places in `material_cubes`: x the room colour, y
    // its light.
    cubes: vec4<u32>,
}
@group(3) @binding(0) var<uniform> record: MaterialRecord;

var<immediate> part: PartUniforms;

const PLAIN: u32 = 0u;
const PAINT: u32 = 1u;
const CHROME: u32 = 2u;
const GLASS: u32 = 3u;
const LAMP: u32 = 4u;
const RUBBER: u32 = 5u;
const DECAL: u32 = 6u;
const SKIN: u32 = 7u;
const HAIR: u32 = 8u;
const EYE: u32 = 9u;
const CLOTH: u32 = 10u;
const JEWEL: u32 = 11u;
const GUN: u32 = 12u;
const LENS: u32 = 13u;
const FOLIAGE: u32 = 14u;
const COAT: u32 = 15u;
const WATER: u32 = 16u;

const PI: f32 = 3.14159265;
// Added to an instance's palette row when it stands indoors (`view3d.rs`).
const INDOORS: f32 = 256.0;
// The share of the direct light's illuminance bounced about a room.
const INDOOR_BOUNCE: f32 = 0.006;
const AMBIENT: f32 = 0.38;
// Mips of the prefiltered sky (roughness 0 to 1).
const PREFILTER_MIPS: f32 = 5.0;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv2: vec2<f32>,
    @location(4) shade: vec2<f32>,
    // The tangent, the bitangent's sign fourth (zero where the mesh has
    // none); the first colour stream.
    @location(9) tangent: vec4<f32>,
    @location(10) colour: vec4<f32>,
    // The second colour stream (red how much of a second layer shows; a
    // four-layer material's weights with their share in alpha).
    @location(11) second: vec4<f32>,
    // An interior window's room (zero for any other part): its place on
    // the room cell's front, its height in metres and depth over height,
    // and its codes (`families/interior.wgsl`).
    @location(12) room_place: vec2<f32>,
    @location(13) room_size: vec2<f32>,
    @location(14) room_codes: vec4<f32>,
}

struct Instance {
    @location(5) row0: vec4<f32>,
    @location(6) row1: vec4<f32>,
    @location(7) row2: vec4<f32>,
    // Its colour (red, green, blue packed in one whole number,
    // `view3d::packed_colour`), how much of it covers and whether as the
    // complement (`view3d::list_fade`), its palette row.
    @location(8) colour: vec4<f32>,
    // The colour a scattered prop's leaves are tinted toward and how much
    // (zero for none; `families/flora.wgsl`).
    @location(15) tint: vec4<f32>,
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) uv2: vec2<f32>,
    @location(3) shade: vec2<f32>,
    @location(4) world: vec3<f32>,
    // The instance's colour, its fourth the palette row plus `INDOORS`
    // times one more than its room: not interpolated, as interpolated a
    // constant comes out a hair off (1535.9998 for room 5's row 0, whose
    // `% INDOORS` is the last row), row and room flickering pixel by pixel.
    @location(5) @interpolate(flat) colour: vec4<f32>,
    @location(6) tangent: vec4<f32>,
    @location(7) stream: vec4<f32>,
    @location(8) second: vec4<f32>,
    // An interior window's room (`families/interior.wgsl`): its place on
    // the room cell's front (xy) and the room's size (zw), its codes. On
    // a four-layer part (no room) `room_cell` is the second set's tangent
    // frame (`uber_sample`) and `room_codes` its third colour stream.
    @location(10) room_cell: vec4<f32>,
    @location(12) room_codes: vec4<f32>,
    // The tint palette's colours at the vertex (`palette_tint`): by the
    // first colour stream's blue in the instance's row, and by the second
    // stream's alpha in the next row. Looked up at the vertices and the
    // colours interpolated, as the title's mesh program does: the column
    // interpolated across a triangle swept through every entry between
    // the corners', and the entries are not in an order of colour (a
    // kerb drew in bands of red, blue and yellow where its corners' all
    // pick greys).
    @location(9) palette_first: vec3<f32>,
    @location(11) palette_second: vec3<f32>,
    // The instance's tint colour and how much (`Instance::tint`).
    @location(13) @interpolate(flat) tint: vec4<f32>,
    // How much of the instance covers, and 1 where it covers the
    // complement of that share (`dither_fade`); third, the object's scale
    // (the length of its transform's first row), constant over the
    // instance as these are.
    @location(14) @interpolate(flat) fade: vec3<f32>,
}

// The instance's colour unpacked, its palette row fourth.
fn instance_colour(i: Instance) -> vec4<f32> {
    let packed = u32(i.colour.x);
    let rgb = vec3<f32>(vec3<u32>(packed >> 16u, packed >> 8u, packed) & vec3<u32>(255u)) / 255.0;
    return vec4<f32>(rgb, i.colour.w);
}

// Lets a fragment of an instance fading in or out (a prop of an instance
// list near an end of its range) cover only its share of the pixel: by a
// threshold per pixel (interleaved gradient noise), as the title's culler
// fades its batches (a screen door, never blending). The title moves the
// pattern each frame for its temporal resolve to average; with none here
// a moving pattern would shimmer, so it stands still.
// The complement covers exactly the pixels the plain share leaves, so a
// list dithering out and the coarser one dithering in over the same band
// never both draw or both miss a pixel.
// How far the screen door's noise moves a frame, in pixels along both
// axes (the title's, read: its noise taken at the pixel plus this times
// the frame's phase).
const DOOR_STEP: f32 = 5.588238;

fn dither_fade(in: Varyings) {
    if in.fade.x >= 1.0 && in.fade.y < 0.5 {
        return;
    }
    let threshold = fract(52.982918 * fract(dot(floor(in.position.xy) + DOOR_STEP * frame.temporal.x, vec2<f32>(0.06711056, 0.00583715))));
    let covers = select((threshold < in.fade.x), (threshold >= in.fade.x), (in.fade.y >= 0.5));
    // Through the sample mask the scene's entry points return
    // (`flora_coverage`), not a discard.
    flora_coverage &= select(0u, 0xffffffffu, covers);
}

fn place(i: Instance, p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(i.row0, q), dot(i.row1, q), dot(i.row2, q));
}

fn turn(i: Instance, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(i.row0.xyz, v), dot(i.row1.xyz, v), dot(i.row2.xyz, v));
}

// A strand's ribbon turned to face `toward` (a unit direction to the
// eye or the sun), as the title's strand program draws its strands: the
// vertex lies on the strand (`normal` its direction, `uv2.x` the signed
// half width) and moves across it, square to the strand and to
// `toward`; the ribbon's normal faces `toward`. Marked by `shade.x` < 0
// (`hair.rs`, `facing_ribbons`). The world place and the normal.
fn facing_strand(world: vec3<f32>, along: vec3<f32>, half_width: f32, toward: vec3<f32>) -> array<vec3<f32>, 2> {
    let t = normalize(along);
    var side = cross(t, toward);
    if dot(side, side) < 1e-10 {
        side = cross(t, vec3<f32>(0.0, 0.0, 1.0));
    }
    side = normalize(side);
    return array<vec3<f32>, 2>(world + side * half_width, normalize(cross(side, t)));
}

@vertex
fn vs_main(v: Vertex, i: Instance) -> Varyings {
    var out = transformed(v, i);
    let row = instance_colour(i).w % INDOORS;
    out.palette_first = palette_tint(v.colour.b, row);
    out.palette_second = palette_tint(v.second.a, row + 1.0);
    return out;
}

// The depth pass's: as `vs_main` without the tint palette, which the
// depth pass's material group does not bind (`gpu/materials.rs`).
@vertex
fn vs_depth(v: Vertex, i: Instance) -> Varyings {
    return transformed(v, i);
}

// A vertex placed, turned, moved by the wind and its attributes passed
// on (all but the palette's colours).
fn transformed(v: Vertex, i: Instance) -> Varyings {
    var out: Varyings;
    var world = place(i, v.position);
    out.normal = turn(i, v.normal);
    out.tangent = vec4<f32>(turn(i, v.tangent.xyz), v.tangent.w);
    out.stream = v.colour;
    out.second = v.second;
    out.room_cell = vec4<f32>(v.room_place, v.room_size);
    out.room_codes = v.room_codes;
    // A four-layer part has no room: its second set's tangent frame rides
    // in the room's words instead (`gpu::second_frame_words`), turned as
    // the first is; so does a two-layer part's second layer's.
    if has(11u) || (two_layer_terms().z == 1.0 && !has_room()) {
        out.room_cell = vec4<f32>(turn(i, vec3<f32>(v.room_place, v.room_size.x)), v.room_size.y);
    }
    // Grass has no room: its instance's up axis rides here instead, the
    // ground's normal it is shaded toward (`grass_normal`).
    if flora_program() == FLORA_GRASS {
        out.room_codes = vec4<f32>(normalize(vec3<f32>(i.row0.z, i.row1.z, i.row2.z)), 1.0);
    }
    // The plants' wind, a cable's thickness (`families/flora.wgsl`).
    let moved = flora_vertex(FloraVertex(world, out.normal, out.tangent, v.uv, v.uv2, v.colour, v.second), v, i, false);
    world = moved.world;
    out.normal = moved.normal;
    out.tangent = moved.tangent;
    out.stream = moved.stream;
    out.second = moved.second;
    if v.shade.x < 0.0 {
        // A strand keeps its direction for the hair's lighting, and is
        // drawn at least a pixel wide (`families/hair.wgsl`).
        out.tangent = vec4<f32>(normalize(out.normal), STRAND_MARK);
        let faced = facing_strand(world, out.normal, strand_drawn_half(v.uv2.x, world), normalize(frame.eye.xyz - world));
        world = faced[0];
        out.normal = faced[1];
    }
    out.uv = moved.uv;
    out.uv2 = moved.uv2;
    out.shade = vec2<f32>(max(v.shade.x, 0.0), v.shade.y);
    out.world = world;
    out.colour = instance_colour(i);
    out.fade = vec3<f32>(i.colour.yz, length(i.row0.xyz));
    out.tint = i.tint;
    out.position = frame.clip * vec4<f32>(world, 1.0);
    // An outer garment is drawn as if 6 mm nearer per layer (the depth
    // is reversed: nearer is greater).
    let layer = f32((part.wire >> 8u) & 0xffu);
    out.position.z *= 1.0 + layer * 0.006 / max(out.position.w, 1e-3);
    return out;
}

// Into a shadow cascade (`part.pass_`).
@vertex
fn vs_shadow(v: Vertex, i: Instance) -> Varyings {
    var out: Varyings;
    var world = place(i, v.position);
    out.normal = turn(i, v.normal);
    out.tangent = vec4<f32>(0.0);
    out.stream = v.colour;
    out.second = v.second;
    let moved = flora_vertex(FloraVertex(world, out.normal, out.tangent, v.uv, v.uv2, v.colour, v.second), v, i, true);
    world = moved.world;
    out.normal = moved.normal;
    out.tangent = moved.tangent;
    out.stream = moved.stream;
    out.second = moved.second;
    if v.shade.x < 0.0 {
        out.tangent = vec4<f32>(normalize(out.normal), STRAND_MARK);
        let half_width = select(-1.0, 1.0, v.uv2.x >= 0.0) * max(abs(v.uv2.x), STRAND_SHADOW_HALF_WIDTH);
        let faced = facing_strand(world, out.normal, half_width, normalize(frame.sun.xyz));
        world = faced[0];
        out.normal = faced[1];
    }
    out.uv = moved.uv;
    out.uv2 = moved.uv2;
    out.shade = vec2<f32>(max(v.shade.x, 0.0), v.shade.y);
    out.world = world;
    out.colour = instance_colour(i);
    out.fade = vec3<f32>(i.colour.yz, length(i.row0.xyz));
    out.tint = i.tint;
    out.position = frame.shadow[min(part.pass_, 2u)] * vec4<f32>(world, 1.0);
    // Every other grown strand casts (`families/hair.wgsl`,
    // `strand_casts`); the others' vertices meet off the map.
    if v.shade.x < 0.0 && !strand_casts(v.uv, v.uv2.x) {
        out.position = vec4<f32>(-4.0, -4.0, 0.0, 1.0);
    }
    return out;
}

// A model of points alone (the flat mode, markers).
@vertex
fn vs_points(@location(0) position: vec3<f32>, i: Instance) -> Varyings {
    var out: Varyings;
    let world = place(i, position);
    out.normal = vec3<f32>(0.0, 0.0, 1.0);
    out.tangent = vec4<f32>(0.0);
    out.stream = vec4<f32>(1.0);
    out.second = vec4<f32>(0.0);
    out.uv = vec2<f32>(0.0);
    out.uv2 = vec2<f32>(0.0);
    out.shade = vec2<f32>(1.0);
    out.world = world;
    out.colour = instance_colour(i);
    out.fade = vec3<f32>(i.colour.yz, length(i.row0.xyz));
    out.tint = i.tint;
    out.position = frame.clip * vec4<f32>(world, 1.0);
    return out;
}

fn has(bit: u32) -> bool {
    return (part.flags & (1u << bit)) != 0u;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    let k = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(k, vec3<f32>(1.0 / 2.4)) - 0.055, k * 12.92, k <= vec3<f32>(0.0031308));
}

// The colour that the composite's tone curve (`composite.wgsl`) turns
// into `c`: the flat and plain paths come out as they were.
fn untonemapped(c: vec3<f32>) -> vec3<f32> {
    let y = clamp(c, vec3<f32>(0.0), vec3<f32>(0.98));
    let qa = 2.43 * y - 2.51;
    let qb = 0.59 * y - 0.03;
    let qc = 0.14 * y;
    return (-qb - sqrt(max(qb * qb - 4.0 * qa * qc, vec3<f32>(0.0)))) / (2.0 * qa);
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// ---- The title's reflectance model ----

fn d_ggx(noh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = noh * noh * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}

// Height-correlated Smith visibility (the 1/(4 NoL NoV) folded in).
fn v_smith(nov: f32, nol: f32, a: f32) -> f32 {
    let a2 = a * a;
    let v = nol * sqrt(nov * nov * (1.0 - a2) + a2);
    let l = nov * sqrt(nol * nol * (1.0 - a2) + a2);
    return 0.5 / max(v + l, 1e-5);
}

// The reflectance at grazing angles: 1 for anything but the darkest.
fn f90_of(f0: vec3<f32>) -> f32 {
    return clamp(16.5 * (f0.r + f0.g + f0.b), 0.0, 1.0);
}

fn f_schlick(f0: vec3<f32>, f90: f32, voh: f32) -> vec3<f32> {
    let p = pow(1.0 - voh, 5.0);
    return f0 + (vec3<f32>(f90) - f0) * p;
}

// Burley's diffuse with retro-reflection, renormalised; `a` = roughness².
fn diffuse_burley(nol: f32, nov: f32, loh: f32, a: f32) -> f32 {
    let fl = pow(1.0 - nol, 5.0);
    let fv = pow(1.0 - nov, 5.0);
    let rr = 2.0 * a * loh * loh;
    let lambert = (1.0 + (0.5 * a - 1.0) * fl) * (1.0 + (0.5 * a - 1.0) * fv);
    let retro = rr * (fl + fv + fl * fv * (rr - 1.0));
    return (1.0 / PI - 0.10750 * a) * (lambert + retro);
}

// What a surface is for the lighting: the title's G-buffer quantities.
struct Surface {
    albedo: vec3<f32>,
    // Reflectance at normal incidence.
    f0: vec3<f32>,
    // Perceptual roughness (1 - gloss).
    roughness: f32,
    normal: vec3<f32>,
    // Occlusion of the sky light (the mesh's and the material's).
    occlusion: f32,
    emissive: vec3<f32>,
    alpha: f32,
    // Wetness inputs for the lighting (no wetness is drawn from them yet):
    // how deep a puddle would stand (the four-layer materials', from
    // their layers' heights), and how much the surface soaks (the
    // standard-like materials': `surface_porosity`). 0 for others.
    puddle: f32,
    porosity: f32,
}

// The reflectance of a dielectric: 0.04 scaled by one plus the
// material's `fresnel`, lowered for the darkest albedos.
fn dielectric_f0(albedo: vec3<f32>, fresnel: f32, specular: f32) -> vec3<f32> {
    let base = clamp(0.04 * (1.0 + fresnel), 0.0, 1.0);
    let dark = clamp((max(albedo.r, max(albedo.g, albedo.b)) - 0.01) / 0.07, 0.0, 1.0);
    return vec3<f32>(base * dark * specular);
}

// The sun's light on a surface through one lobe of the model.
struct Lobes {
    diffuse: vec3<f32>,
    specular: vec3<f32>,
}

fn sun_light(s: Surface, l: vec3<f32>, v: vec3<f32>, wrap: vec3<f32>) -> Lobes {
    let n = s.normal;
    let h = normalize(l + v);
    let nol_raw = dot(n, l);
    let nol = clamp(nol_raw, 0.0, 1.0);
    let nov = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let noh = clamp(dot(n, h), 0.0, 1.0);
    let voh = clamp(dot(v, h), 0.0, 1.0);
    let loh = clamp(dot(l, h), 0.0, 1.0);
    let a = max(0.001, s.roughness * s.roughness);
    let f = f_schlick(s.f0, f90_of(s.f0), voh);
    let spec = f * d_ggx(noh, a) * v_smith(nov, nol, a) * nol;
    // Skin's light reaches round the terminator, red the farthest.
    let wrapped = clamp((vec3<f32>(nol_raw) + wrap) / (1.0 + wrap), vec3<f32>(0.0), vec3<f32>(1.0));
    let diff = diffuse_burley(max(nol, 0.05), nov, loh, a) * (vec3<f32>(1.0) - f) * wrapped;
    var out: Lobes;
    out.diffuse = diff;
    out.specular = spec;
    // The special looks' lobes (`families/lobes.wgsl`), then the
    // characters' skin and garments (`families/peds.wgsl`).
    return peds_light(lobes_light(out, s, l, v), s, l, v);
}

// The cells of the lights' grid (`light_grid.rs`): tiles across and
// down, and slices along the depth, the first to GRID_NEAR metres, the
// others even in the logarithm of the depth to GRID_FAR.
const GRID_TILES = vec2<u32>(64u, 36u);
const GRID_SLICES = 24u;
const GRID_NEAR = 2.0;
const GRID_FAR = 2000.0;

// The cell of the lights' grid a point of the surface at pixel `pixel`
// and depth `depth` along the view lies in.
fn grid_cell(pixel: vec2<f32>, depth: f32) -> u32 {
    let tile = min(vec2<u32>(pixel * frame.screen.zw * vec2<f32>(GRID_TILES)), GRID_TILES - 1u);
    var slice = 0u;
    if depth >= GRID_NEAR {
        let t = log(depth / GRID_NEAR) / log(GRID_FAR / GRID_NEAR);
        slice = min(1u + u32(t * f32(GRID_SLICES - 1u)), GRID_SLICES - 1u);
    }
    return (slice * GRID_TILES.y + tile.y) * GRID_TILES.x + tile.x;
}

// A distant list's light lights surfaces only in the title's band of
// light volumes (the evaluator's feed 38, measured in its frames): none
// nearer than LOD_LIGHTS.x to the eye, whole from LOD_LIGHTS.y (the
// handover lies between 74 and 109 m; near, a light effect lights, and a
// list light without one lights nothing), out to its category's end
// (small, medium, large), eased out over the last tenth; beyond, its
// point alone is drawn (`vs_glow`). Glow w 0 to 2 a list light, 4 to 6
// one that stands in for a light effect drawn here: both alike.
const LOD_LIGHTS = vec2<f32>(100.0, 150.0);
const LOD_LIGHTS_END = vec3<f32>(500.0, 1500.0, 3500.0);
const GLOW_STOOD_IN = 4.0;

fn lod_share(light: PointLight) -> f32 {
    let w = light.glow.w;
    let distant = (w >= 0.0 && w < 3.0) || (w >= GLOW_STOOD_IN && w < GLOW_STOOD_IN + 3.0);
    if !distant {
        return 1.0;
    }
    let distance_to_eye = distance(light.place.xyz, frame.eye.xyz);
    let end = LOD_LIGHTS_END[u32(clamp(w % GLOW_STOOD_IN, 0.0, 2.0))];
    return smoothstep(LOD_LIGHTS.x, LOD_LIGHTS.y, distance_to_eye) * (1.0 - smoothstep(0.9 * end, end, distance_to_eye));
}

// What of a light reaches the point `world` (`l` toward the light), as
// the title's light volumes take it (the evaluator's feed on distant
// lights, §2): a spot's cone c = sat((cos to its way - cos outer) x
// scale), C = c² - c³ + 3c⁵ - 2c⁷; its clip plane P = sat(dot(plane.xyz,
// world - light) + plane.w)², 1 without one.
fn light_shape(light: PointLight, world: vec3<f32>, l: vec3<f32>) -> f32 {
    var shape = 1.0;
    if light.cone.w > -0.99 {
        let c = clamp((dot(-l, light.cone.xyz) - light.cone.w) * light.shape.x, 0.0, 1.0);
        let c2 = c * c;
        shape = c * (c2 * c2 * (3.0 - 2.0 * c2) + c - c2);
    }
    if any(light.plane != vec4<f32>(0.0)) {
        let p = clamp(dot(light.plane.xyz, world - light.place.xyz) + light.plane.w, 0.0, 1.0);
        shape *= p * p;
    }
    return shape;
}

// The lights that reach a surface (those its grid cell lists, of its
// room `room` or seen from it through its portals: `rooms.wgsl`), each
// through the same lobes as the sun, falling off as the inverse square
// of the distance, eased to nothing at the light's reach.
fn point_lights(s: Surface, world: vec3<f32>, v: vec3<f32>, wrap: vec3<f32>, pixel: vec2<f32>, room: u32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let cell = grid_cell(pixel, dot(world - frame.eye.xyz, frame.forward.xyz));
    let first = light_grid[2u * cell];
    let count = light_grid[2u * cell + 1u];
    let listed = 2u * GRID_TILES.x * GRID_TILES.y * GRID_SLICES;
    for (var k = 0u; k < count; k++) {
        // Its place and reach alone first: most of a cell's lights do not
        // reach the surface, and the rest of a light is five times as much
        // to read.
        let index = light_grid[listed + first + k];
        let place = lights[index].place;
        let to_light = place.xyz - world;
        let d2 = max(dot(to_light, to_light), 0.04);
        let reach = place.w;
        let window = clamp(1.0 - (d2 * d2) / (reach * reach * reach * reach), 0.0, 1.0);
        if window <= 0.0 {
            continue;
        }
        let light = lights[index];
        if !light_reaches(light_room(light), place.xyz, room, world) {
            continue;
        }
        let l = to_light * inverseSqrt(d2);
        // Its share and shape before its lobes, which cost the most.
        let shape = light_shape(light, world, l) * lod_share(light);
        if shape <= 0.0 {
            continue;
        }
        let lobes = sun_light(s, l, v, wrap);
        sum += (s.albedo * lobes.diffuse + lobes.specular) * light.colour.rgb * frame.lights.z * (window * window / d2) * shape;
    }
    return sum;
}

// ---- Light from the sky ----

fn sky_specular(r: vec3<f32>, roughness: f32) -> vec3<f32> {
    return textureSampleLevel(prefiltered, linear_clamp, r, roughness * PREFILTER_MIPS).rgb;
}

// The title's environment table: x scale and y bias of the reflectance,
// z the diffuse's integral, w the sheen's.
fn env_terms(nov: f32, roughness: f32) -> vec4<f32> {
    return textureSampleLevel(env_lut, linear_clamp, vec2<f32>(nov, roughness), 0.0);
}

// ---- Light through a room's openings ----

// The irradiance a quad of uniform radiance 1 gives a surface at `p` with
// normal `n` (Lambert's formula for a polygon: half the sum over its
// edges of the angle each subtends times the cosine of its plane to `n`),
// none from behind the surface.
fn quad_irradiance(p: vec3<f32>, n: vec3<f32>, c0: vec3<f32>, c1: vec3<f32>, c2: vec3<f32>, c3: vec3<f32>) -> f32 {
    let corners = array<vec3<f32>, 4>(c0 - p, c1 - p, c2 - p, c3 - p);
    var sum = 0.0;
    for (var i = 0; i < 4; i++) {
        let a = normalize(corners[i]);
        let b = normalize(corners[(i + 1) % 4]);
        let edge = cross(a, b);
        let length_of = length(edge);
        if length_of > 1e-6 {
            sum += acos(clamp(dot(a, b), -1.0, 1.0)) * dot(n, edge / length_of);
        }
    }
    // The winding faces either way: the side the surface sees is lit.
    return max(abs(sum) * 0.5, 0.0) * select(0.0, 1.0, dot(n, (c0 + c1 + c2 + c3) * 0.25 - p) > 0.0);
}

// The light of room `room` on a surface at `p` (normal `n`), as the
// irradiance cube gives it (irradiance over pi): the surroundings seen
// through each of its openings (blurred, in the opening's direction), and
// the direct light bounced about it (from its sunlit patch first:
// `rooms.wgsl`).
fn room_light(room: u32, p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let header = rooms[ROOM_HEADER * room];
    let first = u32(header.x);
    let count = min(u32(header.y), 16u);
    var sum = rooms[ROOM_HEADER * room + 1u].rgb / PI + patch_light(room, p, n);
    for (var k = 0u; k < count; k++) {
        let at = first + 4u * k;
        let c0 = rooms[at];
        let c1 = rooms[at + 1u].xyz;
        let c2 = rooms[at + 2u].xyz;
        let c3 = rooms[at + 3u].xyz;
        let centre = (c0.xyz + c1 + c2 + c3) * 0.25;
        let toward = normalize(centre - p);
        let through = textureSampleLevel(prefiltered, linear_clamp, toward, 0.8 * PREFILTER_MIPS).rgb;
        sum += through * quad_irradiance(p, n, c0.xyz, c1, c2, c3) / PI * c0.w;
    }
    return sum;
}

// ---- Shadows ----

fn cascade_of(world: vec3<f32>) -> u32 {
    let along = dot(world - frame.eye.xyz, frame.forward.xyz);
    var c = 0u;
    let count = u32(frame.splits.w);
    if count > 1u && along > frame.splits.x {
        c = 1u;
    }
    if count > 2u && along > frame.splits.y {
        c = 2u;
    }
    return c;
}

// How far behind the nearest caster a point still counts as lit, in the
// cascade's texels (with the normal's push of 1.5 texels and the 3 x 3
// filter, enough against a surface shadowing itself).
const SHADOW_BIAS_TEXELS: f32 = 3.0;

fn sun_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if frame.splits.w < 0.5 {
        return 1.0;
    }
    let c = cascade_of(world);
    // Pushed out along the normal by a share of the cascade's texel.
    let texel = 2.0 / (length(frame.shadow[c][0].xyz) * 2048.0);
    let moved = world + n * texel * 1.5;
    let p = frame.shadow[c] * vec4<f32>(moved, 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || p.z > 1.0 || p.z < 0.0 {
        return 1.0;
    }
    // Reversed depth: lit where the stored depth is not nearer the sun
    // by more than the bias, a few of the cascade's texels (`across`,
    // metres, from the first row's scale) in clip depth (the depth row's
    // scale is the clip depth per metre). A fixed bias
    // in clip depth was 40 cm over the cascades' 800 m of depth: a head
    // never shadowed the hair behind it, nor hair the hair under it.
    let m = frame.shadow[c];
    let across = 2.0 / (length(vec3<f32>(m[0][0], m[1][0], m[2][0])) * 2048.0);
    let bias = SHADOW_BIAS_TEXELS * across * length(vec3<f32>(m[0][2], m[1][2], m[2][2]));
    let step = 1.0 / 2048.0;
    var lit = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            lit += textureSampleCompareLevel(shadow_map, shadow_compare, uv + vec2<f32>(f32(x), f32(y)) * step, i32(c), p.z + bias);
        }
    }
    return lit / 9.0;
}

// How far a fragment may be from the surface traced at its pixel and
// still take its ray: a share of its distance and a few centimetres (the
// trace reads the pixel's first sample, the fragment its centre).
const RAY_MATCH_SHARE: f32 = 0.01;
const RAY_MATCH_BASE: f32 = 0.05;

// The sun's visibility at a fragment: the ray traced at its pixel where
// it was traced at this surface, else the cascades (hair strands and
// glass, which the depth pass does not hold; a pixel's edges).
fn sun_visibility(pixel: vec2<f32>, world: vec3<f32>, n: vec3<f32>) -> f32 {
    if frame.hour.y > 0.5 {
        let traced = textureLoad(ray_shadow, vec2<i32>(pixel), 0).r;
        let distance = length(world - frame.eye.xyz);
        if abs(abs(traced) - distance) <= RAY_MATCH_SHARE * distance + RAY_MATCH_BASE {
            return select(0.0, 1.0, traced > 0.0);
        }
    }
    return sun_shadow(world, n);
}

// ---- The surfaces of the families ----

struct Sampled {
    colour: vec4<f32>,
    layer: vec4<f32>,
    dirt: vec4<f32>,
    normal: vec4<f32>,
    specular: vec4<f32>,
    emissive: vec4<f32>,
    packed: vec4<f32>,
    detail: vec4<f32>,
    // A four-layer material's puddle depth (`uber_puddle`), 0 for others.
    puddle: f32,
    // A four-layer material's height as the weathering reads it, about
    // mid-grey (`uber_weathering_height`); 0 for others.
    ground_height: f32,
    // A two-layer material's second normal map (`layer_normal`), at the
    // second layer's coordinates; flat for others.
    layer_normal: vec4<f32>,
    // A four-layer material's wide normal map (rgb) and its strength by
    // the layers' weights (a; `uber_wide_normal`); 0 strength for others.
    wide_normal: vec4<f32>,
}

fn sample_all(uv: vec2<f32>, uv2: vec2<f32>) -> Sampled {
    var s: Sampled;
    s.colour = textureSampleBias(material_textures[record.maps.colour], linear_repeat, uv, frame.temporal.y);
    s.layer = textureSampleBias(material_textures[record.maps.layer], linear_repeat, uv2, frame.temporal.y);
    s.dirt = textureSampleBias(material_textures[record.maps.dirt], linear_repeat, uv, frame.temporal.y);
    s.normal = textureSampleBias(material_textures[record.maps.normal], linear_repeat, uv, frame.temporal.y);
    s.specular = textureSampleBias(material_textures[record.maps.specular], linear_repeat, uv, frame.temporal.y);
    s.emissive = textureSampleBias(material_textures[record.maps.emissive], linear_repeat, uv, frame.temporal.y);
    s.packed = textureSampleBias(material_textures[record.maps.packed], linear_repeat, uv, frame.temporal.y);
    s.detail = textureSampleBias(material_textures[record.maps.detail], linear_repeat, uv, frame.temporal.y);
    s.layer_normal = vec4<f32>(0.5, 0.5, 1.0, 1.0);
    s.wide_normal = vec4<f32>(0.5, 0.5, 1.0, 0.0);
    if two_layer_terms().z == 1.0 {
        s.layer_normal = textureSampleBias(material_textures[record.maps.normal2], linear_repeat, uv2, frame.temporal.y);
    }
    return s;
}

// The normal map: x and y from its first two channels, z made from
// them before the bumpiness `strength` scales the slope (as the title's
// programs decode it), in the frame of the mesh's tangent `t` (its
// bitangent the sign times the normal crossed with it: up the texture,
// v growing downward), else in the frame of the surface's slopes and of
// its coordinates across the screen.
fn mapped_normal(n: vec3<f32>, t: vec4<f32>, texel: vec4<f32>, strength: f32, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> vec3<f32> {
    var xy = texel.rg * 2.0 - 1.0;
    let z = sqrt(max(1e-4, 1.0 - dot(xy, xy)));
    xy *= strength;
    let bent = surface_frame(n, t, dp1, dp2, duv1, duv2) * vec3<f32>(xy, z);
    if dot(bent, bent) < 1e-10 {
        return n;
    }
    return normalize(bent);
}

// A normal map's frame at the surface of normal `n` (its columns the
// tangent, the bitangent and `n`): the mesh's tangent `t` (its bitangent
// the sign times the normal crossed with it: up the texture, v growing
// downward), else the frame of the surface's slopes and of its
// coordinates across the screen.
fn surface_frame(n: vec3<f32>, t: vec4<f32>, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> mat3x3<f32> {
    if dot(t.xyz, t.xyz) > 0.25 {
        let tangent = normalize(t.xyz - n * dot(n, t.xyz));
        return mat3x3<f32>(tangent, cross(n, tangent) * select(1.0, -1.0, t.w < 0.0), n);
    }
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let along_u = dp2perp * duv1.x + dp1perp * duv2.x;
    let along_v = dp2perp * duv1.y + dp1perp * duv2.y;
    let scale = inverseSqrt(max(max(dot(along_u, along_u), dot(along_v, along_v)), 1e-20));
    return mat3x3<f32>(along_u * scale, -along_v * scale, n);
}

// The sea's normal (the flat sea and the mesh water): the weather's
// waves (`wind.wgsl`: `sea_wave`, the frame's `SeaState`), each faded
// out where it is finer than the pixel's footprint (`footprint` metres
// across the view, longer along it at grazing angles), so the far sea
// does not shimmer, all running by the wind's clock.
fn water_normal(world: vec3<f32>, n: vec3<f32>, footprint: f32) -> vec3<f32> {
    let seen = sea_footprint(normalize(world - frame.eye.xyz), footprint);
    var slope = vec2<f32>(0.0);
    let count = min(u32(frame.sea.state.z), 64u);
    for (var k = 0u; k < count; k++) {
        slope += sea_wave(frame.sea.waves[k], 1.0, world.xy, frame.wind.noise2.w, seen).xy;
    }
    return sea_normal(slope, n.z < 0.0);
}

// A cheap hash for the paint's flakes.
fn hash2(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<f32>(dot(p, vec2<f32>(127.1, 311.7)), dot(p, vec2<f32>(269.5, 183.3)));
    return fract(sin(q) * 43758.5453);
}

// Value noise in 0..1 over a lattice: smooth between hashed corners.
fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash2(i).x;
    let b = hash2(i + vec2<f32>(1.0, 0.0)).x;
    let c = hash2(i + vec2<f32>(0.0, 1.0)).x;
    let d = hash2(i + vec2<f32>(1.0, 1.0)).x;
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Skin's fine relief where no map gives it (a head names no textures,
// so neither its normal map nor its pores are known): a slope from a
// fine noise over the texture coordinates (pores some 2 mm apart on a
// head's unwrap), as a normal-map texel, faded out where the noise is
// finer than the pixel so it does not shimmer.
fn skin_pores(uv: vec2<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> vec4<f32> {
    let cells = 320.0;
    let footprint = max(length(duv1), length(duv2)) * cells;
    let fade = clamp(1.5 - footprint, 0.0, 1.0);
    let e = 0.35;
    let p = uv * cells;
    let gx = value_noise(p + vec2<f32>(e, 0.0)) - value_noise(p - vec2<f32>(e, 0.0));
    let gy = value_noise(p + vec2<f32>(0.0, e)) - value_noise(p - vec2<f32>(0.0, e));
    return vec4<f32>(0.5 + 0.06 * fade * gx, 0.5 + 0.06 * fade * gy, 1.0, 1.0);
}

// A tone that varies a little over the skin, as skin's does (a few
// per cent, in patches some centimetres across): the picked colour
// alone reads as plastic.
fn skin_mottle(uv: vec2<f32>) -> vec3<f32> {
    let blotch = value_noise(uv * 18.0) * 0.6 + value_noise(uv * 47.0) * 0.4;
    // Redder where the patch is darker (blood under thin skin).
    return mix(vec3<f32>(1.03, 0.99, 0.98), vec3<f32>(0.97, 0.98, 0.99), blotch);
}

// The direction of a hair's strands across the surface: along the
// texture's v (hair cards run root to tip down the texture).
fn strand_direction(n: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> vec3<f32> {
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    let along = b - n * dot(n, b);
    if dot(along, along) < 1e-12 {
        return normalize(cross(n, vec3<f32>(0.0, 0.0, 1.0)) + vec3<f32>(1e-3, 0.0, 0.0));
    }
    return normalize(along);
}

// The tint palette's colour for the colour stream's blue `blue` and the
// placement's row `row`, as the title's mesh program (`MS_VS_Transform`)
// reads it: the palette's width tells its shape (the low three bits k:
// rows of 256 >> k entries, the rows the width over that), the row is
// clamped to the last, the column is the blue in 255ths rounded.
fn palette_tint(blue: f32, row: f32) -> vec3<f32> {
    let size = textureDimensions(material_textures[record.maps.palette]);
    let width = size.x;
    let k = width & 7u;
    // A strip too wide for the device comes folded into a grid, a row of
    // entries per texel row (`gpu::fit_to`).
    let folded = size.y > 1u;
    let entries = select(256u >> k, width, folded);
    let rows = select(max(width >> (8u - k), 1u), size.y, folded);
    let row_index = min(u32(max(row, 0.0) + 0.5), rows - 1u);
    let column = u32(blue * 255.0 + 0.5);
    // The vertex program loads the strip at row * entries + column without
    // clamping the column (a column past its row reads on into the next);
    // past the strip's end the load reads nothing (zero, alpha too), so no
    // tint: clamped, it read the strip's last texel, the padding colour.
    let at = row_index * entries + column;
    if at >= select(width, rows * entries, folded) {
        return vec3<f32>(1.0);
    }
    return textureLoad(material_textures[record.maps.palette], select(vec2<u32>(at, 0u), vec2<u32>(at % entries, at / entries), folded), 0).rgb;
}

// The strands cut out of a hair card (`hair.rs`): across it (its first
// coordinate, offset per card) thin strands, thinner toward the tip
// (its second coordinate), each ending at its own length. The coverage
// and a brightness per strand.
fn strand_cover(uv: vec2<f32>) -> vec2<f32> {
    let x = uv.x * 7.0;
    let id = floor(x);
    let f = fract(x) - 0.5;
    let r = hash2(vec2<f32>(id, 3.7));
    let half_width = mix(0.5, 0.2, uv.y) * mix(0.75, 1.0, r.x);
    let body = 1.0 - smoothstep(half_width * 0.6, half_width, abs(f));
    let tip = 1.0 - smoothstep(0.7 + 0.3 * r.y - 0.25, 0.7 + 0.3 * r.y, uv.y);
    return vec2<f32>(body * tip, mix(0.75, 1.2, r.y));
}

// Depth only (the depth pass and the shadows): holes are cut.
@fragment
fn fs_depth(in: Varyings) -> @builtin(sample_mask) u32 {
    let c = textureSampleBias(material_textures[record.maps.colour], linear_repeat, in.uv, frame.temporal.y);
    let f = part.family;
    if has(0u) && f != DECAL && f != GLASS && cut_away(f, c.a, in.uv, in.position.xy) {
        discard;
    }
    if has(8u) && strand_cover(in.uv).x < 0.3 {
        discard;
    }
    flora_cut(c.a, in);
    dither_fade(in);
    return flora_coverage;
}

// Depth only for the sun's shadows: as the depth pass, but a leaf casts
// solid wherever twice its alpha reaches 90/255, with no facing test and no
// screen door (the title's shadow program, the evaluator's feed 40; its
// per-instance fade and per-draw factor taken as 1): a canopy holds its
// shade inside, where the colour pass's cut let the sun through.
const LEAF_SHADOW_CUT: f32 = 90.0 / 255.0;
// A translucent leaf's front diffuse falls by this share at full
// translucency (traced: times 1 - 0.6 sat(2t)); a leaf without a specular
// map lets this much of the sun through (ours).
const LEAF_FRONT_CUT: f32 = 0.6;
const LEAF_THROUGH: f32 = 0.35;

@fragment
fn fs_shadow(in: Varyings) -> @builtin(sample_mask) u32 {
    let c = textureSample(material_textures[record.maps.colour], linear_repeat, in.uv);
    let f = part.family;
    if flora_program() == FLORA_LEAVES {
        if 2.0 * select(1.0, c.a, has(0u)) < LEAF_SHADOW_CUT {
            discard;
        }
        dither_fade(in);
        return 0xffffffffu;
    }
    if has(0u) && f != DECAL && f != GLASS && cut_away(f, c.a, in.uv, in.position.xy) {
        discard;
    }
    if has(8u) && !grown_strand(in.tangent) && strand_cover(in.uv).x < 0.3 {
        discard;
    }
    flora_cut(c.a, in);
    dither_fade(in);
    return flora_coverage;
}

// The face's own normal, turned toward the eye, and a fixed sun.
@fragment
fn fs_flat(in: Varyings) -> @location(0) vec4<f32> {
    var n = normalize(cross(dpdx(in.world), dpdy(in.world)));
    if dot(n, frame.eye.xyz - in.world) < 0.0 {
        n = -n;
    }
    let lit = dot(n, frame.sun.xyz);
    let light = AMBIENT + (1.0 - AMBIENT) * max(lit, 0.0) + 0.12 * max(-lit, 0.0);
    return vec4<f32>(untonemapped(to_linear(in.colour.rgb * light)), 1.0);
}

// The edges of the triangles, in one colour.
@fragment
fn fs_wire(in: Varyings) -> @location(0) vec4<f32> {
    return vec4<f32>(untonemapped(to_linear(part.tint.rgb)), 1.0);
}

// The plain path (the families' shading off): the colour lit by a sun
// and a constant ambient, as before.
fn plain_path(colour: vec3<f32>, in: Varyings) -> vec4<f32> {
    let direct = dot(normalize(in.normal), frame.sun.xyz);
    let light = AMBIENT * in.shade.y + (1.0 - AMBIENT) * max(direct, 0.0) + 0.12 * max(-direct, 0.0);
    return vec4<f32>(untonemapped(to_linear(colour * light)), 1.0);
}

// The colour pass: the surface's colour and the samples of the pixel it
// covers (all but where a plant's or cable's program covers a share:
// `flora_coverage`).
struct Covered {
    @location(0) colour: vec4<f32>,
    @builtin(sample_mask) samples: u32,
}

@fragment
fn fs_main(in: Varyings, @builtin(front_facing) front: bool) -> Covered {
    dither_fade(in);
    let colour = shade(in, front);
    return Covered(colour, flora_coverage);
}

// How much of the pixel a decal covers: by its colour's and vertices'
// alpha (`decal_alpha`), or a lettering's by its distance field alone.
fn decal_coverage(f: u32, colour_alpha: f32, textured: bool, in: Varyings, duv_dx: vec2<f32>, duv_dy: vec2<f32>) -> f32 {
    let by_alpha = decal_alpha(select(0.0, colour_alpha, textured), vertex_alpha(in), in.uv, in.uv2);
    return select(by_alpha, 1.0, is_lettering(f)) * lettering_coverage(f, in.uv, duv_dx, duv_dy, in.world);
}

// The first colour stream's alpha as a coverage or dirt weight: 1 on a
// vehicle's part, whose alpha names the part (its paint slot, feed 77
// §9.3), not a weight.
fn vertex_alpha(in: Varyings) -> f32 {
    return select(in.stream.a, 1.0, has(31u));
}

fn shade(in: Varyings, front: bool) -> vec4<f32> {
    let studio = frame.switches.x > 0.5;
    let f = part.family;
    // Every texture is read up front, where the flow is uniform (the
    // part's flags are the same over a draw).
    // An eye's iris seen through its cornea (`families/peds.wgsl`).
    let uv = eye_uv(parallax_uv(in.uv, in.world, in.normal, in.tangent), in.world, in.normal, in.tangent);
    var t = sample_all(uv, in.uv2);
    if has(11u) {
        t = uber_sample(t, in.uv, in.uv2, in.second, in.stream, in.room_codes, in.world, in.normal, in.tangent, in.room_cell);
    }
    if has(19u) {
        t = with_detail(t, uv, in.fade.z);
    }
    t = flora_sample(t, in);
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let duv1 = dpdx(in.uv);
    let duv2 = dpdy(in.uv);
    // The second layer's coordinates (`layer_normal`).
    let layer_duv1 = dpdx(in.uv2);
    let layer_duv2 = dpdy(in.uv2);
    // How fast the normal turns: a character's skin's curvature
    // (`families/peds.wgsl`).
    let dn1 = dpdx(in.normal);
    let dn2 = dpdy(in.normal);
    // An interior window's room place (`families/interior.wgsl`).
    let place_dx = dpdx(in.room_cell.xy);
    let place_dy = dpdy(in.room_cell.xy);
    let ao_texel = textureLoad(ambient_occlusion, vec2<i32>(in.position.xy), 0).r;

    let tinted = part.tint.a > 0.5;
    let tint = to_linear(part.tint.rgb);
    let textured = has(0u);
    var colour = vec4<f32>(select(vec3<f32>(0.78), part.tint.rgb, tinted), 1.0);
    // A two-layer material's second layer's weight (`layer_weight`), which
    // its colour, normal (`layer_normal`) and metalness are mixed by.
    var second_weight = 0.0;
    // Hair cards: the solid pass covers by the strands' coverage (alpha
    // to coverage), the blended pass lays the faint fringes over it.
    let strands = has(8u);
    let cover = strand_cover(in.uv);
    if f == HAIR && !strands && !textured && part.pass_ == 1u {
        discard;
    }
    // A grown strand is shaded by the hair's resolve alone, once a pixel
    // (`families/hair.wgsl`, `fs_hair_resolve`).
    let grown = strands && grown_strand(in.tangent);
    if strands && studio && !grown {
        if (part.pass_ == 0u && cover.x < 0.3) || (part.pass_ == 1u && (cover.x >= 0.3 || cover.x < 0.02)) {
            discard;
        }
    }
    if textured {
        colour = t.colour;
        let soft = studio && (f == HAIR || f == DECAL);
        if !soft && cut_away(f, colour.a, in.uv, in.position.xy) {
            discard;
        }
        if studio && f == HAIR && ((part.pass_ == 0u) != (colour.a >= 0.5)) {
            discard;
        }
        if has(1u) {
            var share = layer_share(layer_input(in.shade.x, in.uv, in.uv2));
            var alpha = colour.a;
            // A two-layer decal covers by its layers' alphas as its
            // program does (`decal_layers`): a highway's edge lines are
            // painted by the second layer alone.
            if f == DECAL {
                let layers = decal_layers(colour.a, t.layer.a, share);
                alpha = layers.x;
                share = layers.y;
            } else {
                share = layer_weight(share, t.layer.a);
            }
            colour = vec4<f32>(layer_mix(colour.rgb, t.layer.rgb, share, in.palette_first, in.palette_second, uv, in.uv2), alpha);
            second_weight = share;
        }
        // A grime map is laid on only as a traced program lays it (bit 12,
        // `families/world.wgsl`'s `dirt_cover`; the four layers their own
        // way); untraced, it is not drawn (multiplied in, a near-black
        // grime map blackened a wall). A vehicle's paint keeps its dirt.
        if has(2u) && !has(12u) && f == PAINT {
            let level = select(1.0, frame.switches.z, studio);
            colour = vec4<f32>(colour.rgb * mix(vec3<f32>(1.0), t.dirt.rgb, level), colour.a);
        }
    }
    // The holes the plants' and cables' programs make.
    flora_cut(colour.a, in);
    if !studio {
        return plain_path(colour.rgb, in);
    }
    // The colour textures are sampled through sRGB views: linear here.
    var albedo = back_colour(select(to_linear(colour.rgb), colour.rgb, textured), front);
    if has(10u) {
        albedo = garment_palette(to_srgb(t.colour.rgb));
    } else if has(9u) && !has(17u) {
        albedo *= surface_tint(in.palette_first, tint_alpha(t.packed));
    } else if has(22u) {
        albedo *= surface_tint(vec3<f32>(1.0), tint_alpha(t.packed));
    }
    // Lettering is the tint palette's colour (each glyph its own column),
    // times the decal's colour at the near level, alone at the far one
    // (`look::lettering`).
    if lettering_from_palette(f) {
        albedo = in.palette_first;
    } else if is_lettering(f) {
        albedo = select(to_linear(colour.rgb), colour.rgb, textured) * in.palette_first;
    }
    // A two-layer decal weighs its dirt by the second colour stream's
    // green, not the first's alpha (traced in
    // `standard_2lyr_retroreflection_decal_blend`, the evaluator's feed 52:
    // by the alpha a highway line took more than twice its dirt).
    let dirt = dirt_cover(in.uv2, select(vertex_alpha(in), in.second.g, f == DECAL && has(1u)));
    albedo = dirt_colour(albedo, dirt);

    let v = normalize(frame.eye.xyz - in.world);
    var n = normalize(in.normal);
    if !front {
        n = -n;
    }
    let geometric = n;
    // Seen from behind the normal is turned; the bitangent stays.
    let back_sign = select(-1.0, 1.0, front);
    let frame_tangent = vec4<f32>(in.tangent.xyz, in.tangent.w * back_sign);
    let layered = two_layer_terms();
    if has(3u) {
        n = mapped_normal(n, frame_tangent, t.normal, select(part.values.x, layered.x, layered.w == 1.0), dp1, dp2, duv1, duv2);
    }
    if layered.z == 1.0 {
        // The second layer's set's frame rides in the room's words; an
        // interior's room has them, and its layer is lit in the first's.
        let layer_frame = select(vec4<f32>(in.room_cell.xyz, in.room_cell.w * back_sign), frame_tangent, has_room());
        let share = select(second_weight, max(0.0, second_weight - in.second.g), has_room());
        n = layer_normal(n, geometric, layer_frame, t.layer_normal, layered.y, share, dp1, dp2, layer_duv1, layer_duv2);
    }
    if has(11u) && t.wide_normal.a > 0.0 {
        // A four-layer material's wide normal map, in its set's frame (the
        // second's rides in the room's words) and taken away by the third
        // colour stream's green (in the room's codes).
        let on_second = record.uber.wide_set.x == 2.0;
        let wide_frame = select(frame_tangent, vec4<f32>(in.room_cell.xyz, in.room_cell.w * back_sign), on_second);
        let scale = wide_transform().xy;
        let wide_duv1 = select(duv1, layer_duv1, on_second) * scale;
        let wide_duv2 = select(duv2, layer_duv2, on_second) * scale;
        let frame = surface_frame(geometric, wide_frame, dp1, dp2, wide_duv1, wide_duv2);
        n = uber_wide_normal(n, frame, t.wide_normal, t.wide_normal.a * (1.0 - in.room_codes.g));
    }
    if has(20u) {
        n = decal_target_normal(n, geometric, decal_coverage(f, colour.a, textured, in, duv1, duv2));
    }

    var s: Surface;
    s.normal = n;
    s.occlusion = in.shade.y;
    s.puddle = t.puddle;
    s.porosity = surface_porosity(tint_alpha(t.packed));
    s.emissive = vec3<f32>(0.0);
    s.alpha = 1.0;
    var metal = 0.0;
    var roughness = 0.6;
    var wrap = vec3<f32>(0.0);
    var coat = 0.0;
    var coat_roughness = 0.04;
    var coat_f0 = COAT_F0;
    // The coat's normal: the surface's, or a sheet of standing water's.
    var coat_normal = geometric;
    var sheen = 0.0;

    switch f {
        case 1u: { // paint: the picked colour, flakes, under a clear coat
            albedo = select(vec3<f32>(0.4, 0.02, 0.02), tint, tinted);
            if has(2u) {
                albedo *= mix(vec3<f32>(1.0), t.dirt.rgb, frame.switches.z);
            }
            roughness = 0.42;
            metal = 0.15;
            coat = 1.0;
            coat_roughness = 0.035;
            // Flakes: the title tiles a three-channel flake texture at a
            // per-vehicle density (not read); here a faint tilt of the
            // normal by a fine hash, only under the coat's sharp lobe.
            let cell = hash2(floor(in.world.xy * 2400.0 + in.world.z * 977.0));
            s.normal = normalize(n + (vec3<f32>(cell, 0.5) - 0.5) * 0.04);
        }
        case 2u: { // chrome
            albedo = select(vec3<f32>(0.92, 0.91, 0.88), albedo, textured);
            metal = 1.0;
            roughness = 0.12;
        }
        case 3u, 13u: { // glass, a lens
            albedo = vec3<f32>(0.02, 0.025, 0.03);
            roughness = 0.03;
        }
        case 4u: { // lamp
            roughness = 0.2;
            if frame.switches.y > 0.0 {
                // The emissive map is read through an sRGB view, as the
                // title's are (BC1 sRGB): already linear.
                var glow = select(albedo, t.emissive.rgb, has(5u));
                if glow_alone() {
                    glow *= emissive_vertex_colour(in);
                }
                s.emissive = glow * emissive_colour() * max(part.more.x, 0.05) * frame.switches.y;
            }
            if glow_alone() {
                albedo = vec3<f32>(0.0);
            }
        }
        case 5u: { // rubber
            albedo = select(vec3<f32>(0.025), albedo * 0.5, textured);
            roughness = 0.85;
        }
        case 7u: { // skin: the picked tone, the title's skin lobes
            // Its colour map is in no database: the picked tone, mottled.
            if !textured {
                albedo = select(vec3<f32>(0.6, 0.4, 0.3), tint, tinted) * skin_mottle(in.uv);
            }
            // Without a normal map (a head's), pores of its own.
            if !has(3u) {
                s.normal = mapped_normal(n, frame_tangent, skin_pores(in.uv, duv1, duv2), part.values.x, dp1, dp2, duv1, duv2);
            }
            // The title's skin lobes, diffusion and transmission
            // (`families/peds.wgsl`, through `sun_light`).
            roughness = SKIN_ROUGHNESS;
        }
        case 8u: { // hair: strands, tinted
            albedo = select(albedo, tint, tinted && !textured);
            if textured && tinted {
                albedo = tint * (0.35 + 0.9 * luminance(albedo));
            }
            if strands {
                albedo = hair_strand_colour(albedo, in, cover.y);
            } else if !textured {
                // A shell under the cards: the hair's colour in shadow.
                albedo *= 0.55;
                s.occlusion *= 0.6;
            }
            roughness = 0.45;
        }
        case 9u: { // eye: a wet cornea over the iris
            roughness = 0.35;
            coat = 1.0;
            coat_roughness = 0.015;
        }
        case 10u: { // cloth: the slot's colour (a garment's first map
            // is an index into per-character colours that are not read)
            if !textured || tinted {
                albedo = select(vec3<f32>(0.3), tint, tinted);
            }
            roughness = 0.82;
            sheen = 0.5;
            if has(6u) {
                // The second packed map (as the garment program reads it):
                // blue a brightness offset about a half, green how much of
                // it applies; red masks a per-character tint not read.
                let offset = clamp(albedo + vec3<f32>(2.0 * t.packed.b - 1.0), vec3<f32>(0.0), vec3<f32>(1.0));
                albedo = mix(albedo, offset, t.packed.g);
            }
        }
        case 14u: { // foliage: cut out, two-sided, lit through (below)
            roughness = 0.7;
            if has(4u) {
                roughness = clamp(t.specular.g, 0.05, 1.0);
            }
        }
        case 15u: { // a clear coat over the colour
            roughness = 0.4;
            coat = 1.0;
            coat_roughness = 0.04;
        }
        case 17u: { // the batched props' lowest level (`families/props.wgsl`)
            let lowest = prop_lowest(textured, in.palette_first);
            albedo = select(albedo, lowest.albedo, lowest.drawn);
            metal = select(metal, lowest.metal, lowest.drawn);
            roughness = select(roughness, lowest.roughness, lowest.drawn);
        }
        case 16u: { // water: dark, smooth, waves in its normal
            albedo = vec3<f32>(0.004, 0.018, 0.022);
            roughness = 0.04;
            s.normal = water_normal(in.world, geometric, min(length(dp1), length(dp2)));
        }
        case 11u: { // jewellery
            albedo = select(vec3<f32>(0.9, 0.75, 0.45), albedo, textured);
            metal = 1.0;
            roughness = 0.22;
        }
        case 12u: { // a weapon: `weapon_standard` as `standard` (its colour,
            // the specular map's red the metalness and green the
            // roughness); the `weapon` shader (its first map an index into
            // per-weapon colours not read) in the picked finish
            if !textured {
                albedo = select(vec3<f32>(0.03), tint, tinted);
            }
            metal = 0.6;
            roughness = 0.38;
            // `weapon_standard`'s specular map is metalness and roughness;
            // the `weapon` shader's (it has no colour) is its region ids.
            if has(4u) && textured {
                metal = t.specular.r;
                roughness = clamp(t.specular.g, 0.02, 1.0);
            }
            if has(5u) {
                s.emissive = t.emissive.rgb * 4.0;
            }
        }
        default: { // plain, decals: the colour; the specular map's
            // red is the metalness and its green the perceptual
            // roughness, as the `standard` program reads them
            if has(4u) {
                metal = t.specular.r;
                roughness = clamp(t.specular.g, 0.02, 1.0);
            }
        }
    }
    // The plant, cable, emissive-layer and glass programs
    // (`families/flora.wgsl`).
    if flora_program() != FLORA_NONE {
        let shaded = flora_surface(FloraSurface(albedo, metal, roughness, s.normal, s.emissive, s.occlusion), t, in, v);
        albedo = shaded.albedo;
        metal = shaded.metal;
        roughness = shaded.roughness;
        s.normal = shaded.normal;
        s.emissive = shaded.emissive;
        s.occlusion = shaded.occlusion;
    }
    // A two-layer material's second layer has its own material map (the
    // title's `standard_2lyr_interior`, traced): the metalness goes from
    // the first layer's to its by the layer's weight (the share times the
    // second colour's alpha); the roughness is the second layer's alone
    // wherever that alpha is not 0 (a window's glass, its blinds), not
    // blended.
    if has(1u) && has(4u) && layer_has_material() {
        let second = textureSampleBias(material_textures[record.maps.surface2], linear_repeat, in.uv2, frame.temporal.y);
        metal = mix(metal, second.r, second_weight);
        roughness = select(roughness, clamp(second.g, 0.02, 1.0), t.layer.a > 0.0);
    }
    // Bit 31: a vehicle's or weapon's material (`families/vehicle.wgsl`).
    var vehicle: VehicleSurface;
    vehicle.alpha = -1.0;
    if has(31u) {
        vehicle = vehicle_surface(t, albedo, tint, tinted, textured, in, s.normal, v);
        albedo = vehicle.albedo;
        metal = vehicle.metal;
        roughness = vehicle.roughness;
        coat = vehicle.coat;
        coat_roughness = vehicle.coat_roughness;
        coat_f0 = vehicle.coat_f0;
        s.normal = vehicle.normal;
        s.emissive = vehicle.emissive;
    }
    roughness = clamp(surface_roughness(roughness, dirt_roughness(dirt), n, v), 0.02, 1.0);
    s.albedo = albedo * (1.0 - metal);
    s.f0 = mix(dielectric_f0(albedo, part.values.z, part.values.y), albedo, metal);
    // Under a vehicle's clear coat the base's reflectance is against the
    // coat, not air (`vehicle_paint.wgsl`).
    if has(31u) && coat > 0.0 {
        s.f0 = under_coat_f0(s.f0, coat, coat_f0);
    }
    s.roughness = roughness;
    // Rain on the world's surfaces (`families/wet.wgsl`): the albedo
    // darkened where porous, the base seen through water, and a water
    // lobe over it by the layer's weight.
    var wetness = 0.0;
    if wet_applies(f, coat, in) {
        wetness = wet_number(t.packed, in.stream.g, geometric.z, s.normal.z);
        let facing = dot(s.normal, v);
        let height = weathering_height(t, length(frame.eye.xyz - in.world), facing);
        let wet = wet_look(wetness, height, facing, in.world, s.albedo, s.f0, s.roughness, s.normal);
        s.albedo = wet.albedo;
        s.normal = wet.ground_normal;
        s.f0 = under_coat_f0(s.f0, wet.weight, WATER_F0);
        coat = wet.weight;
        coat_f0 = WATER_F0;
        coat_roughness = wet.roughness;
        coat_normal = wet.normal;
    }
    // An interior's window: its colour covers the glass by its alpha, the
    // room behind shows through the rest (`families/interior.wgsl`).
    // By night its room's light is multiplied by its window's box, and
    // what is not an interior's window takes the far windows' glow.
    if has_room() {
        let window = interior_window(in, select(1.0, colour.a, textured), select(1.0, t.layer.a, has(1u)), s.albedo, t.emissive, geometric, v, dp1, dp2, place_dx, place_dy);
        s.albedo = window.albedo;
        s.emissive += window.emissive * night_window_factor(in.position.xy);
        s.occlusion = 1.0;
    } else {
        s.emissive += far_window_glow(in.position.xy);
    }
    // The special looks' lobes for this pixel (`families/lobes.wgsl`).
    lobes_begin(LobeInput(uv, t.packed.a, s.normal, vec4<f32>(in.tangent.xyz, in.tangent.w * select(-1.0, 1.0, front))));
    // Wet beads return no light (the title's mask times one less the
    // wetness number).
    lobe_state.retroreflection *= 1.0 - wetness;
    // The characters' lobes for this pixel (`families/peds.wgsl`).
    peds_begin(f, s.albedo, dn1, dn2, dp1, dp2);

    let l = normalize(frame.sun.xyz);
    let sun = frame.sun_colour.rgb * frame.sun.w;
    let shadow = sun_visibility(in.position.xy, in.world, geometric);
    let nov = clamp(abs(dot(s.normal, v)), 1e-4, 1.0);
    let lobes = sun_light(s, l, v, wrap);
    // A leaf's translucency is what its specular map's red lacks of one
    // (the title lights such pixels as translucent: the evaluator's feed
    // 40); its front takes less of the sun the more it lets through.
    // Grass is lit as the leaves are, its second map's red the same
    // translucency (feed 43).
    let blades = flora_program() == FLORA_LEAVES || flora_program() == FLORA_GRASS;
    let leaf_translucency = select(0.0, 1.0 - t.specular.r, blades && has(4u));
    let leaf_front = 1.0 - LEAF_FRONT_CUT * clamp(2.0 * leaf_translucency, 0.0, 1.0);
    var direct = (s.albedo * lobes.diffuse * leaf_front + lobes.specular) * sun * shadow;
    direct += point_lights(s, in.world, v, wrap, in.position.xy, surface_room(in.colour.w));
    // Leaves let the sun through from behind (by their translucency, or a
    // stand-in share without a specular map), and so does any material
    // that states a translucency (`part.more.w`; a garment's `more.w` is a
    // palette row, so cloth is left out): thin fabric, lampshades. The
    // title's forward lobe and its table by n.l are not read.
    let translucency = select(clamp(part.more.w, 0.0, 1.0), 0.0, f == CLOTH);
    let leaf_share = select(LEAF_THROUGH, leaf_translucency, leaf_translucency > 0.0);
    let lets_through = select(translucency, max(translucency, leaf_share), f == FOLIAGE);
    if lets_through > 0.0 {
        // Grass takes it by its shaded normal, mostly the ground's (the
        // title's lookup by -L.N, feed 44): front-lit, none comes through;
        // by the blade's own face, half the blades let the high sun
        // through and the lawn went light and lime.
        let through_normal = select(geometric, s.normal, flora_program() == FLORA_GRASS);
        let through = clamp(-dot(through_normal, l), 0.0, 1.0);
        direct += s.albedo * through * lets_through * sun * shadow;
    }
    // The sun through thin skin is shadowed where it enters, on the far
    // side, not where it leaves (`families/peds.wgsl`).
    if f == SKIN {
        let depth = min(2.0 * ped_state.radius, 0.05);
        let entering = sun_shadow(in.world - geometric * depth, -geometric);
        direct += s.albedo * skin_transmission(s.normal, l, v) * sun * (entering - shadow);
    }

    // The sky: diffuse from the irradiance, reflections from the
    // prefiltered sky by the table of the title's integrator.
    let env = env_terms(nov, s.roughness);
    let f90 = f90_of(s.f0);
    let r = reflect(-v, s.normal);
    let ssao = mix(1.0, ao_texel, frame.forward.w);
    let occlusion = s.occlusion * ssao;
    // Indoors the sky's light comes through the windows only, and the
    // direct light that comes in is bounced about the room (the title's
    // probes; here a share of it, by the timecycle's interior tint).
    let indoors = in.colour.w >= INDOORS - 0.5;
    let room = u32(max(floor(in.colour.w / INDOORS) - 1.0, 0.0));
    let in_room = indoors && f32(room) < frame.indoor.x;
    let sky = frame.sun_colour.a * select(1.0, frame.lights.w, indoors);
    var diffuse_sky = textureSampleLevel(irradiance, linear_clamp, s.normal, 0.0).rgb * s.albedo * env.z;
    if in_room {
        // In a known room: the sky through its openings and the sun's
        // light bounced about it, not the share of the open sky.
        diffuse_sky = room_light(room, in.world, s.normal) * s.albedo * env.z / max(sky, 1e-6);
    }
    // The screen's reflection where it found what this pixel mirrors,
    // the sky's elsewhere (both before the sky's strength `sky`).
    // (Not for what is drawn over the depth pass's surfaces: their trace
    // is the surface's behind them.)
    let over_solid = f == GLASS || f == LENS || f == WATER || flora_transmits();
    let mirrored = select(screen_reflection(in.position.xy, s.roughness), vec4<f32>(0.0), over_solid);
    let missed = sky_specular(r, s.roughness) * sky_miss_share(distance(in.world, frame.eye.xyz), over_solid);
    let environment = mix(missed, mirrored.rgb / max(sky, 1e-6), mirrored.a);
    var specular_sky = environment * (s.f0 * env.x + vec3<f32>(f90 * env.y));
    if f == SKIN {
        specular_sky = skin_sky_specular(r, nov, s.f0);
    }
    var ambient = (diffuse_sky + specular_sky * mix(0.4, 1.0, occlusion)) * occlusion * sky;
    if sheen > 0.0 {
        // A garment's sheen of the sky, in its colour and roughness
        // (`families/peds.wgsl`).
        ambient += textureSampleLevel(irradiance, linear_clamp, s.normal, 0.0).rgb * ped_state.sheen * env_terms(nov, CLOTH_SHEEN_ROUGHNESS).w * occlusion * sky;
    }
    if indoors && !in_room {
        ambient += s.albedo * frame.sun_colour.rgb * frame.sun.w * (1.0 - frame.lights.w) * INDOOR_BOUNCE / PI * occlusion;
    }

    // Strands and cards are lit as fibres along their direction
    // (`families/hair.wgsl`); shells and textured fur as surfaces.
    if f == HAIR && strands {
        let strand = hair_direction(in.tangent, strand_direction(s.normal, dp1, dp2, duv1, duv2));
        let hair = hair_light(s.albedo, strand, s.normal, v, l, in.world, shadow, occlusion, sky, hair_properties(in));
        direct = hair.direct;
        ambient = hair.ambient;
    }

    var lit = direct + ambient + s.emissive;

    // A clear coat (paint) or a wet cornea (eyes): a sharp lobe of
    // reflectance 0.02 over what is under it.
    if coat > 0.0 {
        lit = coat_over_f0(lit, coat, coat_f0, coat_roughness, coat_normal, v, l, sun * shadow, sky, occlusion);
    }

    var alpha = 1.0;
    if flora_transmits() {
        // Glass's and liquids' transmission (`families/flora.wgsl`).
        let blended = flora_blend(lit, s, colour, in, v);
        lit = blended.rgb;
        alpha = blended.a;
    } else if f == WATER {
        let fv = 0.02 + 0.98 * pow(1.0 - nov, 5.0);
        alpha = clamp(0.75 + fv, 0.0, 1.0);
    } else if f == GLASS || f == LENS {
        let fv = 0.04 + 0.96 * pow(1.0 - nov, 5.0);
        alpha = clamp(select(0.32, vehicle.alpha, vehicle.alpha >= 0.0) + fv, 0.0, 0.95);
        let tinted_glass = select(vec3<f32>(0.55, 0.62, 0.66), tint, tinted);
        lit = lit + sky_specular(r, 0.03) * fv * sky + tinted_glass * 0.02 * sky;
    } else if f == DECAL {
        // The title's decal programs: the colour's alpha times the
        // vertices' alpha, raised to a power and scaled (`more.yz`: a
        // blending decal's colour opacity; a scale of 0 is a decal of the
        // normal alone, not drawn here). The plain `standard_decal` (and
        // `_ground`) is the blending decal's program with one opacity for
        // every target (traced: same mesh program, pixel program without
        // the per-target tail), so scale 1, power 1 and no bit 20 draw it.
        // Lettering is cut out of its font atlas's distance field alone.
        let a = decal_coverage(f, colour.a, textured, in, duv1, duv2);
        alpha = part.more.y * pow(max(a, 1e-4), part.more.z);
    } else if f == HAIR && grown {
        alpha = 1.0;
    } else if f == HAIR && strands {
        alpha = select(cover.x, clamp((cover.x - 0.3) / 0.25 + 0.25, 0.0, 1.0), part.pass_ == 0u);
    } else if f == HAIR {
        alpha = select(colour.a, 1.0, part.pass_ == 0u);
    }
    if alpha < 0.01 {
        discard;
    }
    return vec4<f32>(lit * frame.eye.w, alpha);
}

// The factor of the windows' boxes on an interior window's room light at
// `pixel` (`windows.wgsl`): 1 where no box covers it, and by day (the
// title's boxes are drawn at night; by day it draws none).
fn night_window_factor(pixel: vec2<f32>) -> vec3<f32> {
    if frame.hour.x <= 0.5 {
        return vec3<f32>(1.0);
    }
    let factor = textureLoad(window_light, vec2<i32>(pixel), 0, 0);
    return mix(vec3<f32>(1.0), factor.rgb, factor.a);
}

// The far windows' glow at `pixel` (`windows.wgsl`), cd/m².
fn far_window_glow(pixel: vec2<f32>) -> vec3<f32> {
    if frame.hour.x <= 0.5 {
        return vec3<f32>(0.0);
    }
    return textureLoad(window_light, vec2<i32>(pixel), 1, 0).rgb;
}

// The roughness the screen's reflections are whole up to, and gone by:
// they are traced as mirrors (`reflect.wgsl`), so a rough surface keeps
// the sky's prefiltered reflection. (The title traces a GGX lobe at every
// roughness and denoises; not done here.)
const SCREEN_REFLECTION_ROUGHNESS = vec2<f32>(0.15, 0.45);

// The share of the sky a reflection that found nothing takes, by how far
// the reflecting surface is from the eye (the title's miss program for
// opaque surfaces, read and measured: the evaluator's feed 39): a fifth
// near, all of it only 10 km away. Near, a reflection that meets nothing
// is most often one whose geometry is missing, not open sky. The title's
// own misses are those its ray tracing confirmed; ours are those the
// screen's trace did not find. What is drawn over the depth pass (glass,
// water, liquids) keeps all of it.
const SKY_MISS_NEAR: f32 = 0.2;
const SKY_MISS_WHOLE_AT: f32 = 10000.0;

fn sky_miss_share(distance_to_eye: f32, over_solid: bool) -> f32 {
    if over_solid || frame.hour.z < 0.5 {
        return 1.0;
    }
    return mix(SKY_MISS_NEAR, 1.0, clamp(distance_to_eye / SKY_MISS_WHOLE_AT, 0.0, 1.0));
}

// The screen's reflection at the pixel `pixel`, as absolute light, and
// how much of it to take (0 where it found nothing, or the frame traced
// none, or the surface is rough).
fn screen_reflection(pixel: vec2<f32>, roughness: f32) -> vec4<f32> {
    if frame.hour.z < 0.5 {
        return vec4<f32>(0.0);
    }
    let found = textureSampleLevel(screen_reflections, linear_clamp, pixel * frame.screen.zw, 0.0);
    let smooth_share = 1.0 - smoothstep(SCREEN_REFLECTION_ROUGHNESS.x, SCREEN_REFLECTION_ROUGHNESS.y, roughness);
    return vec4<f32>(found.rgb / max(frame.eye.w, 1e-12), clamp(found.a, 0.0, 1.0) * smooth_share);
}

// ---- The lights' glows ----

// The title's distant lights (`VS_DistantLights3d`, `PS_DistantLights`,
// with its constants as the title sets them from `visualsettings.dat`'s
// `distantlights.*`): a point of a fixed share of the view (8 pixels
// across at 2560 by 1440), added to what is in front of it, as bright as
// its colour times its intensity times BRIGHTNESS_PER_DEPTH times the
// projection's horizontal scale over its depth (so it follows the zoom:
// the title's constant read 162.019 at a scale of 1.26578), dimmed by
// the air, times HDR_INTENSITY, fading in with distance by its category,
// and twinkling far off.
const DISTANT_SIZE = vec2<f32>(0.00625, 0.0111111);
const DISTANT_BRIGHTNESS_PER_DEPTH = 128.0;
const DISTANT_EXTINCTION = 0.0007;
const DISTANT_HDR_INTENSITY = 20.0;
// Where each category's points start and finish fading in (metres).
const DISTANT_FADE_START = vec3<f32>(30.0, 37.0, 70.0);
const DISTANT_FADE_END = vec3<f32>(37.0, 100.0, 150.0);
// No point nearer than this, by category: nearer, a list light is its
// light volume (`lod_share`), not a point too. The title's CPU hands its
// point pass only lights at about the far end of the volumes' band; the
// evaluator's frame held none nearer than 498, 1,171 and 3,289 m (a
// large one at 3,246 m a volume and no point), and where the title
// starts the set is not found, so these are those nearest ones (the
// feed on distant lights, §1). The fade-in above never acts beyond them.
const DISTANT_FROM = vec3<f32>(498.0, 1171.0, 3289.0);
// The twinkle: none nearer than TWINKLE_FROM, its full amount at
// TWINKLE_TO, kept between TWINKLE_RANGE's ends.
const TWINKLE_FROM = 100.0;
const TWINKLE_TO = 5000.0;
const TWINKLE_AMOUNT = 100.0;
const TWINKLE_RANGE = vec2<f32>(0.15, 1.85);
// A corona (`misc.coronas.*`): its radius a share of the view's height
// per unit of its size (`constantSizeScaleGlobal`), or its size in metres
// times `sizeScaleGlobal` where that is larger; its brightness its colour
// times its intensity times `intensityScaleGlobal` times
// `constantSizeIntensityGlobal`, faded out toward its range.
const GLOW_CORONA = 8.0;
const CORONA_SCREEN = 0.0085;
const CORONA_SIZE_SCALE = 0.35;
const CORONA_INTENSITY = 2.5 * 150.0;
const CORONA_FADE = vec2<f32>(200.0, 300.0);

struct Glow {
    @builtin(position) clip: vec4<f32>,
    // The corner of the square (-1 to 1), the light's colour, and 1 for
    // a distant point, 0 for a corona.
    @location(0) corner: vec2<f32>,
    @location(1) colour: vec3<f32>,
    @location(2) @interpolate(flat) point: f32,
}

// A smooth noise of `p` (value noise on a unit grid), 0 to 1.
fn noise2(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let h = vec4<f32>(dot(cell, vec2(127.1, 311.7)), dot(cell + vec2(1.0, 0.0), vec2(127.1, 311.7)), dot(cell + vec2(0.0, 1.0), vec2(127.1, 311.7)), dot(cell + vec2(1.0, 1.0), vec2(127.1, 311.7)));
    let r = fract(sin(h) * 43758.5453);
    return mix(mix(r.x, r.y, u.x), mix(r.z, r.w, u.x), u.y);
}

// The brightness of distant light `light` at `distance` and `depth`
// along the view (before its colour): its fade by category, the air,
// and its twinkle (the title's noise over the world, drifting with
// time).
fn distant_brightness(light: PointLight, distance: f32, depth: f32) -> f32 {
    let category = u32(clamp(light.glow.w % GLOW_STOOD_IN, 0.0, 2.0));
    let starts = DISTANT_FADE_START;
    let ends = DISTANT_FADE_END;
    let fade = clamp((distance - starts[category]) / (ends[category] - starts[category]), 0.0, 1.0) * step(DISTANT_FROM[category], distance);
    let far = clamp((depth - TWINKLE_FROM) / (TWINKLE_TO - TWINKLE_FROM), 0.0, 1.0);
    let wobble = noise2(light.place.xy / 8.0 + vec2<f32>(frame.wind.noise2.w * 0.064)) - 0.5;
    let twinkle = clamp(1.0 + far * wobble * TWINKLE_AMOUNT, TWINKLE_RANGE.x, TWINKLE_RANGE.y);
    // The projection's horizontal scale: 1 / tan(half the horizontal angle).
    let x_scale = length(vec3<f32>(frame.clip[0][0], frame.clip[1][0], frame.clip[2][0]));
    return fade * fade * DISTANT_BRIGHTNESS_PER_DEPTH * x_scale / max(depth, 1e-4) * exp(-DISTANT_EXTINCTION * depth) * DISTANT_HDR_INTENSITY * twinkle;
}

// A square about light `index`, facing the eye: a distant point of a
// fixed share of the view, or a corona. (The windows after the lights
// are drawn by `windows.wgsl`.)
@vertex
fn vs_glow(@builtin(vertex_index) corner_index: u32, @builtin(instance_index) index: u32) -> Glow {
    let corners = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
    let light = lights[index];
    let corner = corners[corner_index];
    var out: Glow;
    out.corner = corner;
    let centre = frame.clip * vec4<f32>(light.place.xyz, 1.0);
    let to_light = light.place.xyz - frame.eye.xyz;
    let distance = length(to_light);
    let depth = dot(to_light, frame.forward.xyz);
    out.point = 1.0;
    var half_size = 0.5 * DISTANT_SIZE * centre.w;
    var colour = light.glow.rgb * distant_brightness(light, distance, depth);
    if light.glow.w >= GLOW_CORONA {
        out.point = 0.0;
        let size = light.glow.w - GLOW_CORONA;
        // The projection's vertical scale: 1 / tan(half the vertical angle).
        let focal = length(vec3<f32>(frame.clip[0][1], frame.clip[1][1], frame.clip[2][1]));
        let half_height = max(2.0 * CORONA_SCREEN * size * centre.w, size * CORONA_SIZE_SCALE * focal);
        half_size = vec2<f32>(half_height * frame.screen.y * frame.screen.z, half_height);
        let fade = 1.0 - smoothstep(CORONA_FADE.x, CORONA_FADE.y, distance);
        colour = light.glow.rgb * CORONA_INTENSITY * fade;
    }
    if light.glow.w < 0.0 || depth <= 0.0 {
        colour = vec3<f32>(0.0);
        half_size = vec2<f32>(0.0);
    }
    out.clip = centre + vec4<f32>(corner * half_size, 0.0, 0.0);
    out.colour = colour;
    return out;
}

@fragment
fn fs_glow(in: Glow) -> @location(0) vec4<f32> {
    let r2 = dot(in.corner, in.corner);
    if r2 >= 1.0 {
        discard;
    }
    // A distant point: its sprite's falloff squared, as the title squares
    // its sprite texture; a corona: a bright core in a soft halo.
    let falloff = 1.0 - sqrt(r2);
    let shape = select(exp(-r2 * 9.0) + 0.15 * exp(-r2 * 2.5), falloff * falloff, in.point > 0.5);
    return vec4<f32>(in.colour * shape * frame.eye.w, 0.0);
}

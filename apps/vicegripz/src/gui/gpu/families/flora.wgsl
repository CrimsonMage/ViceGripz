// ---- The plant, cable and emissive-layer families ----
//
// Ported by hand from the title's own programs (their native code, read
// instruction by instruction; `vg_content::look::flora` says which
// program a material runs and lays out its values). Joined after
// `scene.wgsl` (`device::SCENE_WGSL`); the scene calls four hooks:
// `flora_vertex` (the vertex stages: the wind, a cable's thickness),
// `flora_sample` (where every texture is read, in uniform flow),
// `flora_cut` (the holes a program makes) and `flora_surface` (what the
// surface is before it is lit). Tree imposters' cards are drawn here too
// (`FLORA_IMPOSTER`), over atlases the viewer makes (`gpu/imposter.rs`).
//
// The wind is the frame's wind table (`wind.wgsl`, `wind_at`: the
// title's global wind and gust fronts, the evaluator's feed 54). What the
// title reads at run time and the viewer does not have is stood in for,
// and said so where it is: the wind's volumes about the camera (none),
// its turbulence texture (value noise), its wind curve (smoothstep), the
// per-model buffer of branches a tree's mesh program bends them by (a
// sway that grows with the height), and the per-draw distances of the
// fades.

// The program of a part (bits 25 to 28 of its flags; 0 none).
const FLORA_NONE: u32 = 0u;
const FLORA_LEAVES: u32 = 1u;
const FLORA_TRUNK: u32 = 2u;
const FLORA_GRASS: u32 = 3u;
const FLORA_CABLE: u32 = 4u;
const FLORA_EMISSIVE: u32 = 5u;
const FLORA_GLASS: u32 = 6u;
const FLORA_LIQUID: u32 = 7u;
const FLORA_IMPOSTER: u32 = 8u;
const FLORA_TERRAIN: u32 = 9u;
const FLORA_TERRAIN_TWO_LAYERS: u32 = 10u;

const FLORA_TAU: f32 = 6.2831853;
// Cells of the value noise across the unit square the title's noise
// texture is read over (its size is not known).
const FLORA_NOISE_CELLS: f32 = 64.0;
// The distance a cable has faded out by: it fades from a tenth to three
// quarters of it. The title's is a per-draw value, not read here; 1,200 to
// 2,800 m on its captured frames, so power lines reach past a kilometre.
// The middle of that.
const CABLE_FADE_DISTANCE: f32 = 2000.0;
// The stand-in for a tree's branches bending in the wind: metres of sway
// per metre of wind speed per square metre of height.
const BEND_PER_HEIGHT: f32 = 0.0004;
// A tree's height where its branch records (which hold it) are not read:
// the measured tree's 7.96 m (feed 60), for where the wind is sampled.
const TREE_HEIGHT: f32 = 8.0;

fn flora_program() -> u32 {
    return (part.flags >> 25u) & 0xfu;
}

// Whether the part's shader is a wind variant (bit 29).
fn flora_wind_variant() -> bool {
    return (part.flags & (1u << 29u)) != 0u;
}

// Whether the view's wind is on (off: everything stands as modelled).
fn flora_moving() -> bool {
    return frame.wind.direction.w > 0.5;
}

// The wind's clock (seconds), and over two pi (the title's phases run by
// it: feed 60, `tau`).
fn flora_clock() -> f32 {
    return frame.wind.noise2.w;
}

fn flora_tau() -> f32 {
    return flora_clock() / FLORA_TAU;
}

// The one wind sample of a tree, in its model's axes (feed 60 3a, read):
// at 0.8 of its height above its root, the wind that moves things
// (`wind_at`) put along the instance's axes made unit (its scale left
// out).
fn tree_wind(i: Instance) -> vec3<f32> {
    let up = normalize(vec3<f32>(i.row0.z, i.row1.z, i.row2.z));
    let e = wind_at(frame.wind, place(i, vec3<f32>(0.0)) + 0.8 * TREE_HEIGHT * up);
    let x = normalize(vec3<f32>(i.row0.x, i.row1.x, i.row2.x));
    let y = normalize(vec3<f32>(i.row0.y, i.row1.y, i.row2.y));
    return vec3<f32>(dot(e, x), dot(e, y), dot(e, up));
}

// The title's wind curve (a 128-texel ramp, `curveX` for branches and
// grass's bend, `curveY` for leaves and grass's sway: feed 60) is not
// read; smoothstep stands in for its rise from calm to windy.
fn wind_curve(t: f32) -> f32 {
    return smoothstep(0.0, 1.0, saturate(t));
}

// Row `k` of the part's program values (`look::flora`'s layout per
// program), where a four-layer material keeps its values.
fn flora_row(k: u32) -> vec4<f32> {
    switch k {
        case 0u: { return record.uber.transform_a; }
        case 1u: { return record.uber.transform_b; }
        case 2u: { return record.uber.uv_set; }
        case 3u: { return record.uber.bumpiness; }
        case 4u: { return record.uber.contrast; }
        case 5u: { return record.uber.threshold; }
        default: { return record.uber.softness; }
    }
}

// ---- Noise ----

fn flora_hash2(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<f32>(dot(p, vec2<f32>(127.1, 311.7)), dot(p, vec2<f32>(269.5, 183.3)));
    return fract(sin(q) * 43758.5453);
}

fn flora_value_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = flora_hash2(cell).x;
    let b = flora_hash2(cell + vec2<f32>(1.0, 0.0)).x;
    let c = flora_hash2(cell + vec2<f32>(0.0, 1.0)).x;
    let d = flora_hash2(cell + vec2<f32>(1.0, 1.0)).x;
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// The stand-in for the title's noise texture: three channels of value
// noise read over the unit square, in -1 to 1 (as the programs remap
// it).
fn flora_noise3(p: vec2<f32>) -> vec3<f32> {
    let q = p * FLORA_NOISE_CELLS;
    let n = vec3<f32>(flora_value_noise(q), flora_value_noise(q + vec2<f32>(17.3, 5.1)), flora_value_noise(q + vec2<f32>(-9.7, 31.9)));
    return n * 2.0 - 1.0;
}

// ---- Coverage in place of the title's screen door ----
//
// The title's leaves, grass and cables keep a share of their pixels by a
// screen door (interleaved gradient noise, moved every frame) that its
// temporal filter averages into a soft edge. Without that filter a still
// picture shows the door as speckle, so the share is covered here with
// the pixel's samples instead: of its four, as many as the share asks
// (an ordered threshold per pixel rounding between counts), which ones
// turned per pixel and per surface (the title offsets its noise by the
// leaf's coordinates, so leaves one behind another fill each other's
// holes; one pattern for all would leave the same holes in every layer). The resolved pixel then holds the share the title's
// filter would give, alike in the depth and colour passes and from frame
// to frame (in a shadow cascade, one sample: a stable door).

// The samples of a pixel the colour and depth targets hold
// (`device::SAMPLES`).
const PIXEL_SAMPLES: u32 = 4u;

// The samples the current fragment covers (all unless a program of these
// families covers a share: `flora_cut`); the scene's fragment entry
// points return it as their sample mask.
var<private> flora_coverage: u32 = 0xffffffffu;

// Bayer's ordered threshold of a pixel, in 0 to 1.
fn ordered_threshold(pixel: vec2<f32>) -> f32 {
    let p = vec2<u32>(pixel) & vec2<u32>(3u);
    let bayer = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
    return (f32(bayer[p.y * 4u + p.x]) + 0.5) / 16.0;
}

// The sample mask covering the share `share` of the pixel at `pixel`, for
// the surface numbered `surface` (any number that differs between
// surfaces one behind another).
fn coverage_mask(share: f32, pixel: vec2<f32>, surface: u32) -> u32 {
    // Turned each frame by the doors' phase where the temporal resolve
    // averages the frames (`frame.temporal`), so over the frames every
    // sample takes its turn.
    let phase = u32(frame.temporal.x);
    let shift = vec2<f32>(f32((surface + phase) % 4u), f32(((surface + phase) / 4u) % 4u));
    let count = u32(clamp(floor(clamp(share, 0.0, 1.0) * f32(PIXEL_SAMPLES) + ordered_threshold(pixel + shift)), 0.0, f32(PIXEL_SAMPLES)));
    let run = (1u << count) - 1u;
    let p = vec2<u32>(pixel);
    let turn = (p.x + 3u * p.y + surface + phase) % PIXEL_SAMPLES;
    let all = (1u << PIXEL_SAMPLES) - 1u;
    return ((run << turn) | (run >> (PIXEL_SAMPLES - turn))) & all;
}

// The number of the surface a fragment is on, as the title offsets its
// screen door's noise: by its coordinates' v in tenths (here u too, and
// the instance's palette row).
fn surface_number(in: Varyings) -> u32 {
    let v = u32(i32(floor(10.0 * in.uv.y)) & 63);
    let u = u32(i32(floor(10.0 * in.uv.x)) & 63);
    return v * 7u + u * 3u + u32(max(in.colour.w, 0.0)) * 13u;
}

// Covers the share `share` of the pixel (the title's screen door).
fn cover_share(share: f32, in: Varyings) {
    flora_coverage &= coverage_mask(share, in.position.xy, surface_number(in));
}

// A random number per instance, from where it stands.
fn instance_seed(i: Instance) -> vec2<f32> {
    return flora_hash2(vec2<f32>(i.row0.w, i.row1.w) * 0.173 + vec2<f32>(i.row2.w * 0.37, 0.0));
}

// ---- The vertex stages ----

// What a vertex program of these families gives: the place, the normal
// and tangent, both sets of coordinates (a cable passes its own) and
// the two colour streams (an imposter passes its views in them).
struct FloraVertex {
    world: vec3<f32>,
    normal: vec3<f32>,
    tangent: vec4<f32>,
    uv: vec2<f32>,
    uv2: vec2<f32>,
    stream: vec4<f32>,
    second: vec4<f32>,
}

// The tangent frame of a vertex in the model: tangent, bitangent,
// normal (a frame made from the normal where the mesh has no tangent).
fn model_frame(v: Vertex) -> array<vec3<f32>, 3> {
    let n = normalize(v.normal);
    var t = v.tangent.xyz;
    if dot(t, t) < 0.25 {
        t = cross(n, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9));
    }
    t = normalize(t - n * dot(n, t));
    let sign = select(1.0, -1.0, v.tangent.w < 0.0);
    return array<vec3<f32>, 3>(t, cross(n, t) * sign, n);
}

// The leaves' flutter (`trees_standard_wind`, feed 60 item 4, read): how
// much the wind moves them rises from calm to windy between two wind
// speeds, by the tree's one wind sample (`tree_wind`, |E_m|) through the
// wind curve; two noises scrolling at two speeds, from a place and
// direction random per leaf, by the clock over two pi plus a lag per
// unit of weight, are mixed by it; the leaf moves along its tangent,
// bitangent and normal by their amplitudes (calm to windy) times the
// colour stream's blue in hundredths. In the model, before the instance
// places it.
fn leaf_flutter(v: Vertex, i: Instance) -> vec3<f32> {
    let speeds = flora_row(2u);
    let wind_speed = length(tree_wind(i));
    let windy = wind_curve((wind_speed - speeds.x) / max(speeds.y - speeds.x, 1e-3));
    let phase = flora_tau() + flora_row(3u).x * v.colour.b;
    let at = flora_hash2(instance_seed(i) * 91.7 + vec2<f32>(v.colour.g * 255.0, 1.3));
    let angle = flora_hash2(at.yx + vec2<f32>(3.1, 7.7)).x * FLORA_TAU;
    let direction = vec2<f32>(cos(angle), sin(angle));
    let slow = flora_noise3(at + direction * 0.01 * speeds.z * phase);
    let fast = flora_noise3(at + direction * 0.01 * speeds.w * phase);
    let n = mix(slow, fast, windy);
    let along = flora_row(4u);
    let normal_amount = flora_row(5u);
    let f = model_frame(v);
    let amount = vec3<f32>(mix(along.x, along.y, windy), mix(along.z, along.w, windy), mix(normal_amount.x, normal_amount.y, windy));
    return 0.01 * v.colour.b * (n.x * amount.x * f[0] + n.y * amount.y * f[1] + n.z * amount.z * f[2]);
}

// A smooth triangle wave of period one, 0 to 1.
fn smooth_triangle(x: f32) -> f32 {
    let t = abs(fract(x + 0.5) * 2.0 - 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// The leaves' micro-movement (the shaders without wind; traced in part:
// the waves' frequencies and the amplitudes' pair are the program's, the
// time's scale and the distance's fade are not): two sums of smooth
// triangle waves from a phase per leaf (the colour stream's green and
// the instance), weighed by the material's two amplitudes, move the
// leaf along its normal by the colour stream's red (across) and blue
// (up).
fn leaf_micro_movement(v: Vertex, i: Instance, world: vec3<f32>) -> vec3<f32> {
    let t = flora_clock();
    let phase = v.colour.g + instance_seed(i).x;
    let near = (smooth_triangle(phase + 0.333 * t) + smooth_triangle(phase + 0.289 * t) + smooth_triangle(phase + 0.270 * t)) / 3.0 - 0.5;
    let far = (smooth_triangle(phase + 0.176 * t) + smooth_triangle(phase + 0.496 * t) + smooth_triangle(phase + 0.0628 * t)) / 3.0 - 0.5;
    let amplitudes = flora_row(5u).xy;
    let fade = clamp(length(world - frame.eye.xyz) / 150.0, 0.0, 1.0);
    let w = mix(amplitudes.x * near, amplitudes.y * far, fade);
    let n = normalize(v.normal);
    return 0.25 * w * vec3<f32>(n.x * v.colour.r, n.y * v.colour.r, n.z * v.colour.b);
}

// A stand-in for a tree's branches bending in the wind (the title bends
// each branch about its pivot by a per-model buffer of branches,
// `vg_content::branches`, not yet bound here): the whole tree leans with
// its one wind sample (`tree_wind`), more the higher above its root and
// the stronger the wind, swaying slowly. The same for its leaves and its
// trunk, so they move together. In the model, as the title adds its
// branches' bend (feed 60 3e).
fn stand_in_bend(v: Vertex, i: Instance) -> vec3<f32> {
    let e = tree_wind(i);
    let wind_speed = length(e.xy);
    if wind_speed < 1e-4 {
        return vec3<f32>(0.0);
    }
    let height = max(v.position.z, 0.0);
    let seed = instance_seed(i).y;
    let t = flora_clock();
    let sway = 0.65 + 0.25 * sin(FLORA_TAU * (0.21 * t + seed)) + 0.1 * sin(FLORA_TAU * (0.53 * t + 2.0 * seed));
    let lean = BEND_PER_HEIGHT * wind_speed * height * height * sway;
    let across = e.xy / wind_speed;
    // Bent, a branch's tip comes down a little as it goes over.
    return vec3<f32>(across * lean, -0.5 * lean * lean / max(height, 0.5));
}

// Grass swaying (`grass_batch_wind`, feed 54 item 2b, read): the wind
// that moves things at the instance (`wind_at`) and its speed s.
// Layer 1, the sway: from a place and direction random per instance, two
// noises scrolling at two speeds (by the clock over two pi plus a lag per
// unit of the tip's weight) are mixed by how windy it is (s between two
// speeds, through the wind curve), and the blade's tip (the colour
// stream's red, in hundredths) moves along the instance's three axes by
// amplitudes that go from calm to windy. Layer 2, the bend: the blade
// leans along the wind, more the higher up it, by two amplitudes mixed by
// how windy it is (s between two other speeds), each times a noise. The
// layers' weights and layer 2's values are the material's (`look::flora`,
// rows 4 and 5; 0 where not given). Layer 3 (the archetype's travelling
// waves) is not read. In the world.
fn grass_sway(v: Vertex, i: Instance, world: vec3<f32>) -> vec3<f32> {
    let speeds = flora_row(1u);
    let amplitudes = flora_row(2u);
    let first = flora_row(3u);
    let layers = flora_row(4u);
    let bend = flora_row(5u);
    let tip = 0.01 * v.colour.r;
    let e = wind_at(frame.wind, place(i, vec3<f32>(0.0)));
    let s = length(e);
    let windy = wind_curve((s - speeds.x) / max(speeds.y - speeds.x, 1e-3));
    let at = instance_seed(i);
    let angle = flora_hash2(at.yx + vec2<f32>(5.3, 1.9)).x * FLORA_TAU;
    let direction = vec2<f32>(cos(angle), sin(angle));
    let time = flora_tau() + first.z * v.colour.r;
    let slow = flora_noise3(at + direction * 0.01 * speeds.z * time);
    let fast = flora_noise3(at + direction * 0.01 * speeds.w * time);
    let n = mix(slow, fast, windy);
    let axis0 = normalize(vec3<f32>(i.row0.x, i.row1.x, i.row2.x));
    let axis1 = normalize(vec3<f32>(i.row0.y, i.row1.y, i.row2.y));
    let axis2 = normalize(vec3<f32>(i.row0.z, i.row1.z, i.row2.z));
    let sway = tip * (n.x * mix(amplitudes.z, amplitudes.w, windy) * axis0 + n.y * mix(first.x, first.y, windy) * axis1 + n.z * mix(amplitudes.x, amplitudes.y, windy) * axis2);
    // Layer 2 (its speeds layers.w to bend.x; amplitudes bend.yz; the
    // height's softening bend.w).
    let bent = wind_curve((s - layers.w) / max(bend.x - layers.w, 1e-3));
    let height = max(v.position.z, 0.0);
    let toward = select(vec3<f32>(0.0), e / s, s > 1e-4);
    let lean = toward * (bend.w + 1.0) * height * mix(bend.y * slow.z, bend.z * fast.z, bent) / max(bend.w + height, 1e-3);
    return layers.y * sway + layers.z * lean;
}

// A cable (`MSNC_VS_Cable`, traced). The mesh is a strip along the
// cable, each point twice; its "normal" is the cable's direction, the
// first set's x -1 or 1 across it, the second set's x the radius and y how
// much it sways, the colour stream's red and green the sway's phases. (The
// program takes the side from the second set's sign; as read here that
// set's x is 0 to 1 and its y runs below 0, so the side is the first set's
// and the sway's weight is kept to 0 to 1.) The wind
// swings it (in x, y, and up as it swings out); the strip is widened
// across the view to the radius, padded by half its own width in pixels
// up to half a pixel (so a far cable stays thin; in a shadow cascade,
// across the sun, to the radius). It passes the coordinates
// across (0 to 1) and along (scaled), and in the second set its coverage
// of the pixel and the alpha its screen door keeps.
fn cable_vertex(base: FloraVertex, v: Vertex, shadow: bool) -> FloraVertex {
    var out = base;
    let values = flora_row(0u);
    var p = base.world;
    if flora_moving() {
        // The title's cable reads no wind table but a per-frame table of
        // its own (feed 54 2d, values not obtained): the ground wind here.
        let strength = wind_global_at(frame.wind, p).xy * frame.wind.speeds.w * 0.25;
        let t = flora_clock();
        let dx = sin(values.z * strength.x * sin(FLORA_TAU * fract(0.31 * t + v.colour.r)));
        let dy = sin(values.z * strength.y * sin(FLORA_TAU * fract(0.27 * t + v.colour.g)));
        p += vec3<f32>(dx, dy, dx * dx + dy * dy) * clamp(v.uv2.y, 0.0, 1.0);
    }
    let along = normalize(base.normal);
    let side_sign = select(-1.0, 1.0, v.uv.x >= 0.0);
    let radius = values.x * abs(v.uv2.x);
    // The cable from the eye's side (the title's camera-relative place).
    let to_eye = frame.eye.xyz - p;
    let toward = select(to_eye, frame.sun.xyz, shadow);
    var side = cross(toward, along);
    if dot(side, side) < 1e-12 {
        side = cross(vec3<f32>(0.0, 0.0, 1.0), along);
    }
    side = normalize(side);
    let depth = max(0.01, -dot(frame.forward.xyz, to_eye));
    let focal = length(vec3<f32>(frame.clip[0][1], frame.clip[1][1], frame.clip[2][1]));
    let pixels_per_metre = frame.screen.y * 0.5 * focal / depth;
    let radius_pixels = radius * pixels_per_metre;
    var width = (radius_pixels + 0.5 * clamp(radius_pixels, 0.0, 1.0)) / pixels_per_metre;
    if shadow {
        width = radius;
    }
    out.world = p + side * width * side_sign;
    // The title measures the coverage against the whole target's height
    // (its pixels per metre over the half height, as here, doubled).
    let coverage = min(1.0, 2.0 * radius_pixels);
    let distance = length(to_eye);
    let fade = 1.0 - smoothstep(0.1 * CABLE_FADE_DISTANCE, 0.75 * CABLE_FADE_DISTANCE, distance);
    let alpha = max(0.5 * fade, max(values.y * fade, coverage));
    out.uv = vec2<f32>(0.5 * (v.uv.x + 1.0), values.w * v.uv.y);
    out.uv2 = vec2<f32>(coverage, alpha);
    // The face's normal (away from the eye; the pixel stage rounds it)
    // and the cable's direction as the tangent.
    out.normal = normalize(cross(side, along));
    out.tangent = vec4<f32>(along, 1.0);
    return out;
}

// Where a vertex of a part of these families lies once the wind has
// moved it (and a cable has its thickness): `base` as the instance
// places it; `shadow` in a shadow cascade's pass.
fn flora_vertex(base: FloraVertex, v: Vertex, i: Instance, shadow: bool) -> FloraVertex {
    var out = base;
    let program = flora_program();
    if program == FLORA_CABLE {
        return cable_vertex(base, v, shadow);
    }
    if program == FLORA_IMPOSTER {
        return imposter_vertex(base, v, i, shadow);
    }
    if !flora_moving() {
        return out;
    }
    if program == FLORA_LEAVES && flora_wind_variant() {
        out.world += turn(i, leaf_flutter(v, i) + stand_in_bend(v, i));
    } else if program == FLORA_LEAVES {
        out.world += turn(i, leaf_micro_movement(v, i, base.world));
    } else if program == FLORA_TRUNK && flora_wind_variant() {
        // A plain `trunk` stands still (its own small deformation is not
        // traced yet).
        out.world += turn(i, stand_in_bend(v, i));
    } else if program == FLORA_GRASS && flora_wind_variant() {
        out.world += grass_sway(v, i, base.world);
    }
    return out;
}

// ---- The textures ----

// The emissive layer's coordinates (`PS_DeferredTextured` of
// `standard_emissive_layer`): the set its values choose (row 1 w), turned
// by a cosine and a sine (row 3 xy; 1, 0 leaves them).
fn emissive_uv(uv: vec2<f32>, uv2: vec2<f32>) -> vec2<f32> {
    let chosen = select(uv, uv2, flora_row(1u).w > 0.5);
    let turn = flora_row(3u).xy;
    return vec2<f32>(turn.x * chosen.x - turn.y * chosen.y, turn.y * chosen.x + turn.x * chosen.y);
}

// The textures as the program reads them: `t` as `sample_all` read them,
// with what these programs read otherwise. Called where the flow is
// uniform (the flags are the same over a draw).
fn flora_sample(t: Sampled, in: Varyings) -> Sampled {
    var out = t;
    if flora_program() == FLORA_EMISSIVE {
        out.emissive = textureSampleBias(material_textures[record.maps.emissive], linear_repeat, emissive_uv(in.uv, in.uv2), frame.temporal.y);
    }
    if flora_program() == FLORA_IMPOSTER {
        // The atlases hold their values times the coverage.
        let colour = imposter_colour(in);
        let coverage = max(colour.a, 1e-4);
        out.colour = vec4<f32>(colour.rgb / coverage, colour.a);
        out.packed = imposter_packed(in) / coverage;
    }
    if flora_program() == FLORA_TERRAIN_TWO_LAYERS {
        out = terrain_layers(out, in);
    }
    return out;
}

// ---- The holes ----

// The level of detail the colour texture is read at.
fn colour_level(uv: vec2<f32>) -> f32 {
    let texels = uv * vec2<f32>(textureDimensions(material_textures[record.maps.colour]));
    let dx = dpdx(texels);
    let dy = dpdy(texels);
    return 0.5 * log2(max(max(dot(dx, dx), dot(dy, dy)), 1e-8));
}

// The leaves' holes (`PS_PropFoliageDeferredTo_GBuffer`, traced): where
// the leaf is seen edge on the alpha must stand above a threshold that
// rises toward the edge (its base, the power of the facing, a cap; not
// tested where base and power are 0), then a screen door keeps the
// alpha times its scale times the title's per-frame door scale (2: the
// evaluator's feed 40; here the pixel's samples: `cover_share`).
const LEAF_DOOR_SCALE: f32 = 2.0;

// The weight of the leaves' and grass's antialiasing of the roughness
// (one plus the frame's 0.5, measured in the captured frames: the
// evaluator's tree-canopy note, D6; `surface_roughness`).
const BLADE_ANTIALIASING: f32 = 1.5;
fn leaves_cut(alpha: f32, in: Varyings) {
    let values = flora_row(0u);
    let a = clamp(alpha, 0.0, 1.0);
    let face = cross(dpdx(in.world), dpdy(in.world));
    if values.x != 0.0 || values.y != 0.0 {
        let facing = abs(dot(normalize(in.world - frame.eye.xyz), normalize(face)));
        let threshold = min(values.z, values.x + 1.0 - pow(facing, values.y));
        if threshold > a {
            discard;
        }
    }
    cover_share(a * values.w * LEAF_DOOR_SCALE, in);
}

// The title's per-frame alpha threshold for grass past the magnified
// texture (measured on its frames: 32/255). A low cut keeps a thin blade
// about two mip levels longer than one half did, and is its only defence
// against blades thinning out with distance (feed 43).
const GRASS_CUT: f32 = 32.0 / 255.0;
// Metres from the eye the grass's normal starts and finishes moving
// further toward the ground's (the wind variant's push; the title scales
// it by a wind-alignment factor not read, 1 here).
const GRASS_PUSH = vec2<f32>(10.0, 15.0);

// A grass instance's tint (the grass lists' instances, `grass.rs`; the
// title's grass program, feed 43): with T the instance's colour squared
// (by a weight per vertex not read, 1 here), the albedo goes toward
// sat(16 × the material's recolour × its luminance) × T by the second
// map's blue; a material without a recolour keeps its albedo. An instance
// without a tint colour (alpha 0) is left as it is.
fn grass_tint(albedo: vec3<f32>, t: Sampled, in: Varyings) -> vec3<f32> {
    let recolour = flora_row(4u).x;
    if recolour == 0.0 || in.tint.a == 0.0 || !has(4u) {
        return albedo;
    }
    let tint = mix(vec3<f32>(1.0), in.tint.rgb * in.tint.rgb, in.tint.a);
    let luminance = dot(albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
    return mix(albedo, clamp(16.0 * recolour * luminance, 0.0, 1.0) * tint, t.specular.b);
}

// Grass's shaded normal (feed 43): the blade's own normal-mapped one
// leaned toward the ground's under the instance (its up axis, carried in
// `room_codes`) by the material's share, more from 10 to 25 m in the wind
// variant; so the blades light as the ground beneath them does.
fn grass_normal(blade: vec3<f32>, in: Varyings) -> vec3<f32> {
    let ground = normalize(in.room_codes.xyz);
    let distance_to_eye = distance(in.world, frame.eye.xyz);
    let push = select(0.0, clamp((distance_to_eye - GRASS_PUSH.x) / GRASS_PUSH.y, 0.0, 1.0), flora_wind_variant());
    return normalize(mix(blade, ground, clamp(flora_row(0u).z + push, 0.0, 1.0)));
}

// Grass's holes (`PS_DeferredTexturedStdNC`, traced): the alpha times its
// scale; where the texture is magnified a screen door keeps twice it,
// elsewhere a test at [`GRASS_CUT`] (`edge_share`).
fn grass_cut(alpha: f32, in: Varyings) {
    let a = clamp(alpha * flora_row(0u).x, 0.0, 1.0);
    let edge = edge_share(a, GRASS_CUT);
    if colour_level(in.uv) <= 0.0 {
        cover_share(min(1.0, 2.0 * a), in);
    } else if edge <= 0.0 {
        discard;
    } else {
        cover_share(edge, in);
    }
}

// The share of a pixel an alpha test at `cut` keeps: the title tests
// once a pixel and its temporal resolve smooths the stair-stepped edge
// over frames; with no resolve here the test is spread over the pixel's
// samples instead, by how far the alpha stands past the cut against its
// change across the pixel (ours: the same edge, four steps deep). Taken
// before any branch, as its derivatives must be.
fn edge_share(alpha: f32, cut: f32) -> f32 {
    return clamp((alpha - cut) / max(fwidth(alpha), 1e-4) + 0.5, 0.0, 1.0);
}

// The holes a part's program makes (the depth, shadow and colour passes
// alike): `alpha` the colour texture's (1 without one).
fn flora_cut(alpha: f32, in: Varyings) {
    switch flora_program() {
        case FLORA_LEAVES: {
            leaves_cut(select(1.0, alpha, has(0u)), in);
        }
        case FLORA_GRASS: {
            grass_cut(select(1.0, alpha, has(0u)), in);
        }
        case FLORA_CABLE: {
            // The cable's screen door: its coverage and fade (the vertex
            // stage's alpha).
            cover_share(in.uv2.y, in);
        }
        case FLORA_IMPOSTER: {
            // The atlas's coverage, read alike in every pass (the depth
            // pass's `alpha` is of one view only); nothing before the
            // atlas is made.
            if !has(0u) {
                discard;
            }
            cover_share(imposter_colour(in).a, in);
        }
        default: {}
    }
}

// ---- The surface ----

// What a surface is before it is lit: the scene's quantities a family's
// program may change.
struct FloraSurface {
    albedo: vec3<f32>,
    metal: f32,
    roughness: f32,
    normal: vec3<f32>,
    emissive: vec3<f32>,
    occlusion: f32,
}

// The colour a vertex gives the emissive layer: the second colour stream
// (white on the neon signs measured; the first stream's blue is the tint
// palette's column, near 0, and would take the glow's blue away), white
// where the mesh has none.
fn emissive_vertex_colour(in: Varyings) -> vec3<f32> {
    if dot(in.second, in.second) == 0.0 {
        return vec3<f32>(1.0);
    }
    return in.second.rgb;
}

// The emissive layer's glow (`PS_DeferredTextured` of
// `standard_emissive_layer`, traced): the emissive map times the vertex
// colour (`emissive_vertex_colour`) and the tint, raised to the exponent per channel, times
// the day's multiplier (by night the night's, where it states one at 0 or
// more), faded as the surface turns from the eye (a power, where it
// states one), and tinted by the albedo by its share. The title then
// multiplies per instance colours that are made at run time (taken as
// 1). In the scene's emissive unit (the frame's emissive scale: 0 by
// the fixed day), with no scale of its own, as the title writes it.
fn emissive_layer(s: FloraSurface, t: Sampled, in: Varyings, v: vec3<f32>) -> vec3<f32> {
    let values = flora_row(0u);
    let tint = flora_row(1u).rgb;
    let exponent = flora_row(2u).rgb;
    let vertex = emissive_vertex_colour(in);
    var glow = pow(max(t.emissive.rgb * vertex * tint, vec3<f32>(0.0)), exponent);
    let night = values.y >= 0.0 && frame.hour.x > 0.5;
    glow *= select(values.x, values.y, night);
    if values.w > 0.0 {
        glow *= pow(clamp(dot(v, normalize(in.normal)), 0.0, 1.0), values.w);
    }
    glow *= mix(vec3<f32>(1.0), s.albedo * vertex, values.z);
    return glow * frame.switches.y;
}

// The roughness of leaves and grass: the specular map's green, rising
// toward grazing angles by the material's factor (the title's programs
// then add a term against the normal's aliasing: `surface_roughness`).
fn grazing_roughness(green: f32, rise: f32, n: vec3<f32>, v: vec3<f32>) -> f32 {
    let nov = clamp(abs(dot(n, v)), 0.0, 1.0);
    return clamp(green * (1.0 + rise * pow(1.0 - nov, 10.0)), 0.0, 1.0);
}

// Leaves (`PS_PropFoliageDeferredTo_GBuffer`, traced): the colour
// tinted toward the instance's colour (`leaf_tint`), the normal map (as the scene reads it), the roughness rising at grazing
// angles, no metal; the specular map's red is written inverted beside
// the normal, read here as the leaves' cavity (its occlusion). The
// colour stream is the wind's, not an occlusion.
// The leaves' tint (`PS_PropFoliageDeferredTo_GBuffer`, traced): toward
// the instance's colour times the colour's luminance (Rec. 709) times the
// material's luminance scale (row 1 z), by the specular map's alpha times
// the second colour stream's alpha times the instance's share times the
// material's weight scale (row 1 y).
fn leaf_tint(albedo: vec3<f32>, t: Sampled, in: Varyings) -> vec3<f32> {
    let scales = flora_row(1u);
    let gloss_alpha = select(1.0, t.specular.a, has(4u));
    let weight = clamp(gloss_alpha * in.second.a * in.tint.a * scales.y, 0.0, 1.0);
    let toward = dot(albedo, vec3<f32>(0.2126, 0.7152, 0.0722)) * scales.z * in.tint.rgb;
    return mix(albedo, toward, weight);
}

fn leaves_surface(s: FloraSurface, t: Sampled, v: vec3<f32>, rise: f32) -> FloraSurface {
    var out = s;
    out.metal = 0.0;
    out.occlusion = 1.0;
    if has(4u) {
        // The specular map's red is the translucency (the lighting reads
        // it), not an occlusion.
        out.roughness = grazing_roughness(t.specular.g, rise, s.normal, v);
    }
    return out;
}

// A cable's surface (`PS_Cable_Deferred`, traced): the face's normal
// turned about the cable across it (a round tube: the program turns it by
// half a turn per unit of its signed coordinate; from the first set's -1
// to 1 here, a quarter turn each side, so the edges are the silhouette), bent by the normal map at half its slope, and turned toward the
// eye where the cable covers less than a pixel; the colour texture times
// the material's two colours blended by the colour stream's alpha; the
// metalness and the gloss the material's, both colour and gloss dimmed
// where the cable is thin; no occlusion.
fn cable_surface(s: FloraSurface, t: Sampled, in: Varyings, v: vec3<f32>) -> FloraSurface {
    var out = s;
    let along = normalize(in.tangent.xyz);
    let face = normalize(in.normal);
    let angle = 0.5 * 3.14159265 * (2.0 * in.uv.x - 1.0);
    let turned = face * cos(angle) + cross(along, face) * sin(angle) + along * dot(along, face) * (1.0 - cos(angle));
    var n = -turned;
    if has(3u) {
        let r = t.normal.r;
        let g = t.normal.g;
        let up = sqrt(max(1e-4, 1.0 - (2.0 * r - 1.0) * (2.0 * r - 1.0) - (2.0 * g - 1.0) * (2.0 * g - 1.0)));
        n = normalize(along * (r - 0.5) + cross(n, along) * (g - 0.5) + n * up);
    }
    let coverage = in.uv2.x;
    out.normal = normalize(mix(v, n, coverage * coverage));
    let thin = max(0.35, coverage * coverage);
    let colour = mix(flora_row(1u).rgb, flora_row(2u).rgb, in.stream.a);
    out.albedo = select(vec3<f32>(1.0), s.albedo, has(0u)) * colour * thin;
    out.metal = flora_row(1u).w;
    out.roughness = 1.0 - flora_row(2u).w * thin;
    out.occlusion = 1.0;
    return out;
}

// The surface a part of these families has (`s` as the scene's family
// made it).
fn flora_surface(s: FloraSurface, t: Sampled, in: Varyings, v: vec3<f32>) -> FloraSurface {
    var out = s;
    switch flora_program() {
        case FLORA_LEAVES: {
            out = leaves_surface(s, t, v, flora_row(1u).x);
            out.albedo = leaf_tint(out.albedo, t, in);
        }
        case FLORA_GRASS: {
            out = leaves_surface(s, t, v, flora_row(0u).y);
            out.albedo = grass_tint(out.albedo, t, in);
            out.normal = grass_normal(out.normal, in);
        }
        case FLORA_TRUNK: {
            // The trunk's colour stream is the wind's (its red the
            // branch), not an occlusion.
            out.occlusion = 1.0;
        }
        case FLORA_CABLE: {
            out = cable_surface(s, t, in, v);
        }
        case FLORA_EMISSIVE: {
            out.emissive = emissive_layer(s, t, in, v);
        }
        case FLORA_IMPOSTER: {
            out = imposter_surface(s, t, in);
        }
        case FLORA_TERRAIN, FLORA_TERRAIN_TWO_LAYERS: {
            out = terrain_surface(s, t, in, v);
        }
        case FLORA_GLASS, FLORA_LIQUID: {
            // The colour texture is what the forward pass lights (glass's
            // family stands a dark colour in for it).
            if has(0u) {
                out.albedo = t.colour.rgb;
            }
            out.metal = 0.0;
        }
        default: {}
    }
    return out;
}

// ---- The far terrain ----

// The title's per-frame values for its far terrain (measured in its
// frames, the same in each): the push of the normal toward the eye by the
// blades, whole to 50 m and gone at 2 km; the grass's remap bias; the
// distance it fades in over (whole from 50 m); the grass amount at which
// the normal is all grass; the blades' threshold and its width.
const TERRAIN_PUSH_END: f32 = 2000.0;
const TERRAIN_PUSH_SPAN: f32 = 1950.0;
const TERRAIN_GRASS_BIAS: f32 = 0.05;
const TERRAIN_FADE_PER_METRE: f32 = 0.02;
const TERRAIN_ALL_GRASS: f32 = 0.25;
const TERRAIN_BLADES: vec2<f32> = vec2<f32>(0.2, 0.1);

// The far terrain's surface (`terrain_lod_grass_wetness`, traced): the
// bump map is the normal in the world's axes (no tangent frame; the
// mesh's normal where none is bound), pushed toward the eye by the mask's
// green (the blades) near; where the mask's red says grass and its green
// says blades, the normal turns toward the eye from 50 m out, so a far
// meadow reads soft, not shaded like bare rock. The specular map's green
// is the gloss and its blue the roughness toward grazing (a half no
// change); never metal. The title jitters the turned normal by a noise
// texture of its own, not read here (its threshold taken as 1). Its
// sheen (`terrain_sheen`) is read by the weathering alone, as a height:
// what the lighting does with it was not traced.
fn terrain_surface(s: FloraSurface, t: Sampled, in: Varyings, v: vec3<f32>) -> FloraSurface {
    var out = s;
    out.metal = 0.0;
    let distance = length(frame.eye.xyz - in.world);
    let mask = select(vec4<f32>(0.0), t.packed, has(6u));
    var bump = s.normal;
    if has(3u) {
        bump = t.normal.rgb * 2.0 - 1.0;
    }
    let push = clamp((TERRAIN_PUSH_END - distance) / TERRAIN_PUSH_SPAN, 0.0, 1.0);
    let base = normalize(bump + v * mask.g * push);
    let grass = clamp((mask.r + TERRAIN_GRASS_BIAS) / (1.0 + TERRAIN_GRASS_BIAS), 0.0, 1.0);
    let fade = clamp(TERRAIN_FADE_PER_METRE * distance, 0.0, 1.0);
    let blades = clamp((mask.g - TERRAIN_BLADES.x) / TERRAIN_BLADES.y, 0.0, 1.0);
    let toward_eye = normalize(mix(base, v, blades));
    out.normal = normalize(mix(base, toward_eye, clamp(grass / TERRAIN_ALL_GRASS, 0.0, 1.0) * fade));
    if has(4u) {
        let grazing = pow(1.0 - clamp(dot(out.normal, v), 0.0, 1.0), 10.0);
        out.roughness = clamp((1.0 - t.specular.g) * (1.0 + (2.0 * t.specular.b - 1.0) * grazing), 0.02, 1.0);
    }
    return out;
}

// The far terrain's sheen term (traced, the evaluator's terrain note 1.6),
// which the weathering reads back as its height (`families/wet.wgsl`'s
// `weathering_height`): the specular map's red less 126/255, plus the
// blades' sheen where they stand (0.2 on low grass to 2 on full, by the
// grass amount past a quarter), faded in as the grass's turn is (whole
// from 50 m), times the distance scale, over the facing. The blades'
// noise is not read, as in `terrain_surface`.
const TERRAIN_BLADE_SHEEN: vec2<f32> = vec2<f32>(0.2, 2.0);
const TERRAIN_SHEEN_GRASS_FROM: f32 = 0.25;
fn terrain_sheen(t: Sampled, distance: f32, facing: f32) -> f32 {
    let mask = select(vec4<f32>(0.0), t.packed, has(6u));
    let surface = select(SHEEN_HEIGHT_MIDDLE, t.specular.r, has(4u));
    let grass = clamp((mask.r + TERRAIN_GRASS_BIAS) / (1.0 + TERRAIN_GRASS_BIAS), 0.0, 1.0);
    let lush = clamp((grass - TERRAIN_SHEEN_GRASS_FROM) / (1.0 - TERRAIN_SHEEN_GRASS_FROM), 0.0, 1.0);
    let blades = clamp((mask.g - TERRAIN_BLADES.x) / TERRAIN_BLADES.y, 0.0, 1.0);
    let fade = clamp(TERRAIN_FADE_PER_METRE * distance, 0.0, 1.0);
    let term = surface - SHEEN_HEIGHT_MIDDLE + mix(TERRAIN_BLADE_SHEEN.x, TERRAIN_BLADE_SHEEN.y, lush) * blades;
    return sheen_distance_scale(distance) * term * fade / max(SHEEN_FACING_FLOOR, facing);
}

// The two-layer far terrain (`terrain_lod_2lyr_grass_wetness`, traced:
// the evaluator's terrain note 2.1): each of its four maps (colour, bump,
// specular, mask) is mixed texel by texel with its second, read at the
// second coordinates, by the second colour stream's green, before
// anything else; no height blend and no noise on the weight. From there
// it is the one-layer program (`terrain_surface`), the bump mixed before
// it is unpacked and made unit there. The title reads both layers with
// clamped coordinates; the first layer here keeps the shared sampling.
// The second maps are in the first four-layer colour, normal and surface
// slots and the mask's (`look::TERRAIN_SECOND_SLOTS`).
fn terrain_layers(t: Sampled, in: Varyings) -> Sampled {
    var out = t;
    let weight = in.second.g;
    out.colour = mix(t.colour, textureSampleBias(material_textures[record.maps.colour0], linear_clamp, in.uv2, frame.temporal.y), weight);
    out.normal = mix(t.normal, textureSampleBias(material_textures[record.maps.normal0], linear_clamp, in.uv2, frame.temporal.y), weight);
    out.specular = mix(t.specular, textureSampleBias(material_textures[record.maps.surface0], linear_clamp, in.uv2, frame.temporal.y), weight);
    out.packed = mix(t.packed, textureSampleBias(material_textures[record.maps.mask], linear_clamp, in.uv2, frame.temporal.y), weight);
    return out;
}

// ---- Glass and liquids ----

// Whether the part is glass or a liquid (`flora_blend` makes its alpha).
fn flora_transmits() -> bool {
    let program = flora_program();
    return program == FLORA_GLASS || program == FLORA_LIQUID;
}

// What light comes through glass or a liquid
// (`PS_BreakableGlassNoCrack`, `PS_BreakableGlassAlphaTransmission`, the
// liquids' `PS_AlphaTransmission`; traced): absorbed per channel along a
// path, the thickness (the least, or where it is below 0 the formula's,
// the least mixed toward it by the colour stream's alpha) grown toward
// grazing by 1 / |N·V| by its share and capped; T = exp(-absorption ·
// path). How opaque it is: the colour texture's alpha (times the colour
// stream's where the least thickness is below 0) over a divisor.
// The title blends the background by T per channel and adds the lit
// surface (reflection, and the opaque share lit); refraction is on where
// the index is not 1. Here, with one alpha and no copy of the scene: the
// background is kept by the mean of what comes through, the lit share and
// the sky's reflection are added, and the tint stands in as the light
// behind the surface (the sky's irradiance from behind) taken by the
// difference of each channel from the mean. Where the device blends by a
// second source (`families/transmit.wgsl`) the background is kept by what
// comes through per channel, exactly, and no tint is stood in. Not drawn:
// refraction, the liquids' colour table. `lit` the surface lit as opaque;
// the colour and alpha to blend with.
fn flora_blend(lit: vec3<f32>, s: Surface, colour: vec4<f32>, in: Varyings, v: vec3<f32>) -> vec4<f32> {
    let values = flora_row(0u);
    let path_values = flora_row(1u);
    // A vehicle's window: its absorption by its window tint
    // (`vehicle_paint.wgsl`).
    let absorption = values.rgb * window_absorb_tint(in.stream.a);
    let least = values.w;
    let formula = max(0.0, path_values.x);
    let base = select(mix(least, formula, in.stream.a), formula, least < 0.0);
    let nov = max(abs(dot(s.normal, v)), 1e-4);
    let grown = select(base, base / nov, path_values.y > 0.0);
    let path = mix(base, min(path_values.z, grown), abs(path_values.y));
    let through = exp(-absorption * max(path, 0.0));
    let texture_alpha = select(1.0, colour.a, has(0u));
    let alpha_in = texture_alpha * select(1.0, in.stream.a, least < 0.0);
    let opacity = clamp(alpha_in / max(path_values.w, 1e-4), 0.0, 1.0);
    let sky = frame.sun_colour.a;
    let fresnel = f_schlick(s.f0, f90_of(s.f0), nov);
    var reflection = sky_specular(reflect(-v, s.normal), s.roughness) * fresnel * sky;
    var kept = (1.0 - opacity) * through;
    var shown = opacity;
    // `standard_alpha` (an opaque threshold stated, row 2's y): the
    // coverage dims what comes through by the reflectance and the
    // absorption, and the colour shows only from the threshold up, opaque
    // at 1; the reflection is weighed by the coverage.
    let threshold = flora_row(2u).y;
    if threshold >= 0.0 {
        shown = clamp((alpha_in - threshold) / max(1.0 - threshold, 1e-4), 0.0, 1.0);
        kept = mix(vec3<f32>(1.0), (1.0 - fresnel * opacity) * through, opacity) * (1.0 - shown);
        reflection *= opacity;
    }
    let kept_mean = (kept.r + kept.g + kept.b) / 3.0;
    let behind = textureSampleLevel(irradiance, linear_clamp, -v, 0.0).rgb * sky;
    let tint = (kept - vec3<f32>(kept_mean)) * behind;
    let alpha = clamp(1.0 - kept_mean, 0.02, 1.0);
    // For the second blend source: the light sent and what comes through.
    transmitted_light = max(lit * shown + reflection, vec3<f32>(0.0));
    transmitted_kept = kept;
    let radiance = lit * shown + reflection + tint;
    return vec4<f32>(max(radiance, vec3<f32>(0.0)) / alpha, alpha);
}

// What glass or a liquid sends and lets through, per channel (set by
// `flora_blend`; the second blend source's pass returns them).
var<private> transmitted_light: vec3<f32> = vec3<f32>(0.0);
var<private> transmitted_kept: vec3<f32> = vec3<f32>(1.0);

// ---- Tree imposters ----
//
// A forest's far trees are cards (the instanced lists' coarser level);
// the title draws each over an atlas of the tree it renders at run time
// (the cards' own textures are 4x4 placeholders), its octahedral
// billboard program picking the three of 8 x 8 views nearest the
// direction the tree is seen from and blending them by that direction's
// weights among them. Here the viewer makes such an atlas of each tree
// (`gpu/imposter.rs`): the views on a hemi-octahedron about the tree's
// middle, a tile each; the colour times the coverage (sRGB, slot 0) and
// the normal in the model's space with how much the leaves take of the
// instance's tint, times the coverage (slot 6). The card is turned to the eye (to the sun in a shadow
// cascade) and each view read where the ray through the card meets that
// view's plane through the middle, so the three line up. Values: row 0
// the tree's middle in its model's space and its radius; row 1 x its
// leaves' tint luminance scale.

// Views a side of the atlas (as `gpu/imposter.rs` makes them; the size
// of their tiles is the atlas's own).
const IMPOSTER_FRAMES: u32 = 8u;

// The unit direction at `uv` (0 to 1 each way) of the hemi-octahedron:
// the upper half of an octahedron, turned an eighth so that its rim is
// the square's edge.
fn imposter_decode(uv: vec2<f32>) -> vec3<f32> {
    let q = uv * 2.0 - 1.0;
    let p = vec2<f32>(q.x + q.y, q.x - q.y) * 0.5;
    return normalize(vec3<f32>(p, 1.0 - abs(p.x) - abs(p.y)));
}

// Where the unit direction `d` lies on the hemi-octahedron (from below:
// as from the rim).
fn imposter_encode(d: vec3<f32>) -> vec2<f32> {
    let up = vec3<f32>(d.xy, max(d.z, 0.0));
    let p = up.xy / max(abs(up.x) + abs(up.y) + up.z, 1e-6);
    return vec2<f32>(p.x + p.y, p.x - p.y) * 0.5 + 0.5;
}

// The direction view `view` was drawn from.
fn imposter_frame_direction(view: u32) -> vec3<f32> {
    let tile = vec2<f32>(f32(view % IMPOSTER_FRAMES), f32(view / IMPOSTER_FRAMES));
    return imposter_decode(tile / f32(IMPOSTER_FRAMES - 1u));
}

// The right and up of a view toward `toward` (up the world's up; the
// model's first axis to the right seen from straight above).
fn imposter_axes(toward: vec3<f32>) -> array<vec3<f32>, 2> {
    var right = cross(vec3<f32>(0.0, 0.0, 1.0), toward);
    if dot(right, right) < 1e-8 {
        right = vec3<f32>(1.0, 0.0, 0.0);
    }
    right = normalize(right);
    return array<vec3<f32>, 2>(right, cross(toward, right));
}

// The three views nearest a direction and their weights: the cell of
// the views' grid it falls in, and the half of that cell (two triangles
// of three views each).
struct ImposterViews {
    frames: vec3<u32>,
    weights: vec3<f32>,
}

fn imposter_views(toward: vec3<f32>) -> ImposterViews {
    let last = f32(IMPOSTER_FRAMES - 1u);
    let grid = imposter_encode(toward) * last;
    let cell = min(floor(grid), vec2<f32>(last - 1.0));
    let f = grid - cell;
    var corners: array<vec2<f32>, 3>;
    var out: ImposterViews;
    if f.x + f.y <= 1.0 {
        corners = array<vec2<f32>, 3>(cell, cell + vec2<f32>(1.0, 0.0), cell + vec2<f32>(0.0, 1.0));
        out.weights = vec3<f32>(1.0 - f.x - f.y, f.x, f.y);
    } else {
        corners = array<vec2<f32>, 3>(cell + vec2<f32>(1.0, 1.0), cell + vec2<f32>(0.0, 1.0), cell + vec2<f32>(1.0, 0.0));
        out.weights = vec3<f32>(f.x + f.y - 1.0, 1.0 - f.x, 1.0 - f.y);
    }
    for (var k = 0u; k < 3u; k++) {
        out.frames[k] = u32(corners[k].x) + u32(corners[k].y) * IMPOSTER_FRAMES;
    }
    return out;
}

// Where view `view` is read for the card's corner `corner` (model
// space): where the ray along `ray` through it meets the view's plane
// through the middle, across the view's tile (0 to 1).
fn imposter_view_uv(corner: vec3<f32>, ray: vec3<f32>, centre: vec3<f32>, radius: f32, view: u32) -> vec2<f32> {
    let toward = imposter_frame_direction(view);
    let axes = imposter_axes(toward);
    let across = dot(ray, toward);
    let along = dot(corner - centre, toward) / select(min(across, -1e-4), max(across, 1e-4), across >= 0.0);
    let local = corner - ray * along - centre;
    return vec2<f32>(0.5 + 0.5 * dot(local, axes[0]) / radius, 0.5 - 0.5 * dot(local, axes[1]) / radius);
}

// A card's corner (the card model's points: -0.5 to 0.5 in x and y) as
// big as the tree's sphere, turned to the eye (to the sun in a shadow
// cascade) in the model's space. The three views and where each is read
// are passed on: the first's coordinates in `uv`, the second's in `uv2`,
// the third's in the tangent's xy with the three tiles in its z; the
// model's first two axes in the world (for the atlas's normals) in the
// streams' xyz, the first two weights in their w.
fn imposter_vertex(base: FloraVertex, v: Vertex, i: Instance, shadow: bool) -> FloraVertex {
    var out = base;
    let sphere = flora_row(0u);
    let centre = sphere.xyz;
    let radius = max(sphere.w, 1e-3);
    let axis_x = vec3<f32>(i.row0.x, i.row1.x, i.row2.x);
    let axis_y = vec3<f32>(i.row0.y, i.row1.y, i.row2.y);
    let axis_z = vec3<f32>(i.row0.z, i.row1.z, i.row2.z);
    let origin = vec3<f32>(i.row0.w, i.row1.w, i.row2.w);
    // The world into the model's space: the rows of the inverse of the
    // instance's turn and scale (a vector times this matrix).
    let det = dot(axis_x, cross(axis_y, axis_z));
    let to_model = mat3x3<f32>(cross(axis_y, axis_z), cross(axis_z, axis_x), cross(axis_x, axis_y)) * (1.0 / det);
    let eye = (frame.eye.xyz - origin) * to_model;
    var toward = normalize(eye - centre);
    if shadow {
        toward = normalize(frame.sun.xyz * to_model);
    }
    let level = dot(toward.xy, toward.xy) < 1e-8;
    let seen = select(normalize(vec3<f32>(toward.xy, max(toward.z, 0.0))), vec3<f32>(0.0, 0.0, 1.0), level);
    let axes = imposter_axes(seen);
    let corner = centre + (v.position.x * axes[0] + v.position.y * axes[1]) * (2.0 * radius);
    out.world = place(i, corner);
    out.normal = normalize(turn(i, seen));
    let ray = select(corner - eye, toward, shadow);
    let views = imposter_views(seen);
    out.uv = imposter_view_uv(corner, ray, centre, radius, views.frames.x);
    out.uv2 = imposter_view_uv(corner, ray, centre, radius, views.frames.y);
    let third = imposter_view_uv(corner, ray, centre, radius, views.frames.z);
    let tiles = views.frames.x + views.frames.y * 64u + views.frames.z * 4096u;
    out.tangent = vec4<f32>(third, f32(tiles), 0.0);
    out.stream = vec4<f32>(normalize(axis_x), views.weights.x);
    out.second = vec4<f32>(normalize(axis_y), views.weights.y);
    return out;
}

// The three views' tiles and weights, as the vertex stage passed them.
fn imposter_frames(in: Varyings) -> vec3<u32> {
    let tiles = u32(round(in.tangent.z));
    return vec3<u32>(tiles & 63u, (tiles >> 6u) & 63u, (tiles >> 12u) & 63u);
}

fn imposter_weights(in: Varyings) -> vec3<f32> {
    return vec3<f32>(in.stream.w, in.second.w, max(1.0 - in.stream.w - in.second.w, 0.0));
}

// Where view `view`'s texel at `uv` is in an atlas `size` texels wide,
// the filter kept inside its tile (xy), and 1 where `uv` is on the tile
// at all, 0 outside it (z).
fn imposter_place(size: u32, uv: vec2<f32>, view: u32) -> vec3<f32> {
    let edge = 0.5 * f32(IMPOSTER_FRAMES) / f32(size);
    let inside = clamp(uv, vec2<f32>(edge), vec2<f32>(1.0 - edge));
    let tile = vec2<f32>(f32(view % IMPOSTER_FRAMES), f32(view / IMPOSTER_FRAMES));
    let within = all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0));
    return vec3<f32>((tile + inside) / f32(IMPOSTER_FRAMES), select(0.0, 1.0, within));
}

// The colour atlas's three views blended (values times the coverage).
// The colour and packed atlases are read by functions of their own so
// that each names its map: a map passed in would be an index the shader
// cannot prove is the same over a draw.
fn imposter_colour(in: Varyings) -> vec4<f32> {
    let frames = imposter_frames(in);
    let w = imposter_weights(in);
    let size = textureDimensions(material_textures[record.maps.colour]).x;
    let a = imposter_place(size, in.uv, frames.x);
    let b = imposter_place(size, in.uv2, frames.y);
    let c = imposter_place(size, in.tangent.xy, frames.z);
    return textureSampleBias(material_textures[record.maps.colour], linear_clamp, a.xy, frame.temporal.y) * (a.z * w.x)
        + textureSampleBias(material_textures[record.maps.colour], linear_clamp, b.xy, frame.temporal.y) * (b.z * w.y)
        + textureSampleBias(material_textures[record.maps.colour], linear_clamp, c.xy, frame.temporal.y) * (c.z * w.z);
}

// The packed atlas's three views blended, as `imposter_colour`.
fn imposter_packed(in: Varyings) -> vec4<f32> {
    let frames = imposter_frames(in);
    let w = imposter_weights(in);
    let size = textureDimensions(material_textures[record.maps.packed]).x;
    let a = imposter_place(size, in.uv, frames.x);
    let b = imposter_place(size, in.uv2, frames.y);
    let c = imposter_place(size, in.tangent.xy, frames.z);
    return textureSampleBias(material_textures[record.maps.packed], linear_clamp, a.xy, frame.temporal.y) * (a.z * w.x)
        + textureSampleBias(material_textures[record.maps.packed], linear_clamp, b.xy, frame.temporal.y) * (b.z * w.y)
        + textureSampleBias(material_textures[record.maps.packed], linear_clamp, c.xy, frame.temporal.y) * (c.z * w.z);
}

// The card's surface: the atlas's colour tinted as the leaves are
// (`leaf_tint`: toward the instance's colour by the atlas's weight times
// the instance's share), and its normal turned from the model's space into
// the world; no metal, rough as leaves seen from afar, no occlusion of its
// own.
fn imposter_surface(s: FloraSurface, t: Sampled, in: Varyings) -> FloraSurface {
    var out = s;
    let axis_x = normalize(in.stream.xyz);
    let axis_y = normalize(in.second.xyz);
    let modelled = t.packed.xyz * 2.0 - 1.0;
    let n = axis_x * modelled.x + axis_y * modelled.y + cross(axis_x, axis_y) * modelled.z;
    if dot(n, n) > 1e-6 {
        out.normal = normalize(n);
    }
    let weight = clamp(t.packed.w * in.tint.a, 0.0, 1.0);
    let toward = dot(t.colour.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)) * flora_row(1u).x * in.tint.rgb;
    out.albedo = mix(t.colour.rgb, toward, weight);
    out.metal = 0.0;
    out.roughness = 0.8;
    out.occlusion = 1.0;
    return out;
}

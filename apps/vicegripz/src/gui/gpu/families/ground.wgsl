// ---- The ground tiles' terrain term (`vg_content::ground_tiles`, `gpu/ground.rs`) ----
//
// Joined after `world.wgsl` (`sources.rs`). A four-layer material's
// layers may hand their share to the ground under them, and the ground
// joins their height blend as a fifth candidate: the tile's terrain term,
// the title's four-layer programs' reading of the 512 m ground tile the
// pixel stands on (the evaluator's ground-kinds note). The window lays
// the tiles nearest the eye in `ground_table` in the title's own layouts
// (`ground_tiles::table`): a head (the tile count), a block per tile (its
// corner, its sub-tiles' and maps' places in the frame's texture table),
// and its kinds' rows.
//
// Drawn: the tile's own colour, normal, roughness and height from its
// 128 m sub-tile maps (the title's path wherever its virtual texture has
// no page: it then applies no wide normal map either), on cliffs the
// kinds' own maps projected along the world's x and y with their tints,
// the kinds' microdetail, their height contrast, the height blend and the
// share. Not drawn: the view-ray offset, the one-channel map the wetness
// reads. The kinds' maps are read at most 512 texels a side.

@group(0) @binding(20) var<storage, read> ground_table: array<u32>;

const GROUND_HEAD_WORDS: u32 = 4u;
const GROUND_TILE_WORDS: u32 = 96u;
const GROUND_ROW_WORDS: u32 = 32u;
const GROUND_MOST_TILES: u32 = 4u;
const GROUND_TILE_SIDE: f32 = 512.0;
/// The least divisor of a sub-tile height's ratio: keeps a map that is
/// black where it is read from making the height endless (ours; the
/// title divides as it is).
const GROUND_SMALLEST_DIVISOR: f32 = 1.0 / 255.0;
const GROUND_NONE: u32 = 0xffffffffu;
// Word offsets in a tile's block (the title's byte offsets over four).
const GROUND_CORNER: u32 = 12u;
const GROUND_COLOURS: u32 = 16u;
const GROUND_NORMALS: u32 = 32u;
const GROUND_SURFACES: u32 = 48u;
const GROUND_MASKS: u32 = 64u;
// The tile maps: slot k (3 to 11) at GROUND_TILE_MAP + k - 3.
const GROUND_TILE_MAP: u32 = 80u;
const GROUND_WEIGHT_MAP: u32 = 80u;
const GROUND_KIND_MAP: u32 = 81u;
const GROUND_LAST_SUB_TILE: u32 = 90u;
const GROUND_FIRST_ROW: u32 = 93u;
const GROUND_ROW_COUNT: u32 = 94u;
// A kind's row: the terrain term's height contrast (+80).
const GROUND_ROW_HEIGHT_CONTRAST: u32 = 20u;
// The kind maps' taps: half a texel of the 2048-texel weight map apart.
const GROUND_WEIGHT_TEXELS: f32 = 2048.0;

fn ground_word(at: u32) -> u32 {
    if at >= arrayLength(&ground_table) {
        return 0u;
    }
    return ground_table[at];
}

fn ground_float(at: u32) -> f32 {
    return bitcast<f32>(ground_word(at));
}

// The first word of the block of the tile under `world` (seen from
// above), or GROUND_NONE.
fn ground_tile_at(world: vec2<f32>) -> u32 {
    let count = min(ground_word(0u), GROUND_MOST_TILES);
    for (var n = 0u; n < count; n++) {
        let block = GROUND_HEAD_WORDS + GROUND_TILE_WORDS * n;
        let inside = world - vec2<f32>(ground_float(block + GROUND_CORNER), ground_float(block + GROUND_CORNER + 1u));
        if all(inside >= vec2<f32>(0.0)) && all(inside < vec2<f32>(GROUND_TILE_SIDE)) {
            return block;
        }
    }
    return GROUND_NONE;
}

// Where `world` lies in its tile: u east, v south (the maps' rows run
// north to south), 0 to 1.
fn ground_uv(block: u32, world: vec2<f32>) -> vec2<f32> {
    let inside = (world - vec2<f32>(ground_float(block + GROUND_CORNER), ground_float(block + GROUND_CORNER + 1u))) / GROUND_TILE_SIDE;
    return vec2<f32>(inside.x, 1.0 - inside.y);
}

// The texel of the map at `place` that holds `uv` (the title's point
// sampler, clamped at the edge).
fn ground_texel(place: u32, uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(material_textures[place], 0));
    let at = clamp(vec2<i32>(floor(uv * vec2<f32>(size))), vec2<i32>(0), size - 1);
    return textureLoad(material_textures[place], at, 0);
}

// The four kinds a texel of the kind map names (a row number a channel).
fn ground_kind_numbers(place: u32, uv: vec2<f32>) -> vec4<u32> {
    return vec4<u32>(round(ground_texel(place, uv) * 255.0));
}

// Their weights: the weight map's red, green and blue, the fourth what
// they leave of one.
fn ground_kind_weights(place: u32, uv: vec2<f32>) -> vec4<f32> {
    let w = ground_texel(place, uv).rgb;
    return vec4<f32>(w, clamp(1.0 - w.r - w.g - w.b, 0.0, 1.0));
}

// The kinds at `uv` and their weights (traced; the note's 3a): the kind
// and weight maps read at the four texels about the point, each channel's
// weight filtered between them only where a neighbour names the same
// kind; the channel's kind is the first tap's.
struct GroundKinds {
    rows: vec4<u32>,
    weights: vec4<f32>,
}

fn ground_kinds(block: u32, uv: vec2<f32>) -> GroundKinds {
    let kind_map = ground_word(block + GROUND_KIND_MAP);
    let weight_map = ground_word(block + GROUND_WEIGHT_MAP);
    let half = 0.5 / GROUND_WEIGHT_TEXELS;
    let a = uv + vec2<f32>(-half, -half);
    let b = uv + vec2<f32>(half, -half);
    let c = uv + vec2<f32>(-half, half);
    let d = uv + vec2<f32>(half, half);
    let kind_a = ground_kind_numbers(kind_map, a);
    let kind_b = ground_kind_numbers(kind_map, b);
    let kind_c = ground_kind_numbers(kind_map, c);
    let kind_d = ground_kind_numbers(kind_map, d);
    let weight_a = ground_kind_weights(weight_map, a);
    let weight_b = ground_kind_weights(weight_map, b);
    let weight_c = ground_kind_weights(weight_map, c);
    let weight_d = ground_kind_weights(weight_map, d);
    let f = fract(GROUND_WEIGHT_TEXELS * uv - 0.5);
    var out: GroundKinds;
    out.rows = kind_a;
    for (var s = 0u; s < 4u; s++) {
        let bottom = weight_a[s] + f.x * select(0.0, weight_b[s] - weight_a[s], kind_b[s] == kind_a[s]);
        let upper = weight_c[s] + f.x * select(0.0, weight_d[s] - weight_c[s], kind_d[s] == kind_c[s]);
        let top = select(bottom, upper, kind_c[s] == kind_a[s]);
        out.weights[s] = mix(bottom, top, f.y);
    }
    return out;
}

// A kind's row's values (word offsets: the title's byte offsets over
// four) and its textures' places.
const ROW_SCALE_BIAS: u32 = 0u;
const ROW_UV_SET: u32 = 4u;
const ROW_TINT_BLEND: u32 = 5u;
const ROW_TINT_INTENSITY: u32 = 6u;
const ROW_BUMPINESS: u32 = 7u;
const ROW_HEIGHT_CONTRAST: u32 = 8u;
const ROW_HEIGHT_BIAS: u32 = 9u;
const ROW_SOFTNESS: u32 = 10u;
const ROW_GROUND_TINT_BLEND: u32 = 12u;
const ROW_GROUND_TINT_INTENSITY: u32 = 13u;
const ROW_DETAIL_SLICE: u32 = 15u;
const ROW_DETAIL: u32 = 16u;
const ROW_TEXTURES: u32 = 28u;

fn ground_row(block: u32, kind: u32) -> u32 {
    return ground_word(block + GROUND_FIRST_ROW) + GROUND_ROW_WORDS * kind;
}

fn ground_row_vec4(row: u32, at: u32) -> vec4<f32> {
    return vec4<f32>(ground_float(row + at), ground_float(row + at + 1u), ground_float(row + at + 2u), ground_float(row + at + 3u));
}

// A kind's coordinates' scale (xy) and offset (zw): its row's where its
// set is 1, else a repeat of 100 a tile.
fn ground_scale_bias(row: u32) -> vec4<f32> {
    return select(vec4<f32>(100.0, 100.0, 0.0, 0.0), ground_row_vec4(row, ROW_SCALE_BIAS), ground_float(row + ROW_UV_SET) == 1.0);
}

// The terrain term's height (traced; the note's 3b): the ground's height
// (`summed`: the cliffs' sum less 126/255 and the tile's by its share)
// about 126/255, its contrast the kinds' (+80) weighed, at least 0.01.
fn ground_height(block: u32, kinds: GroundKinds, summed: f32) -> f32 {
    let row_count = ground_word(block + GROUND_ROW_COUNT);
    var contrast = 0.0;
    for (var s = 0u; s < 4u; s++) {
        if kinds.rows[s] < row_count {
            contrast += kinds.weights[s] * ground_float(ground_row(block, kinds.rows[s]) + GROUND_ROW_HEIGHT_CONTRAST);
        }
    }
    return max(0.01, clamp(contrast * summed + UBER_HEIGHT_MIDDLE, 0.0, 1.0));
}

// The frame the scene decodes a four-layer part's normal in
// (`surface_frame` with the mesh's tangent; the world's east where a mesh
// has none): its columns the tangent, the bitangent and the normal.
fn ground_frame(geometric: vec3<f32>, tangent: vec4<f32>) -> mat3x3<f32> {
    let n = normalize(geometric);
    let along = select(vec3<f32>(1.0, 0.0, 0.0), tangent.xyz, dot(tangent.xyz, tangent.xyz) > 0.25);
    let t = normalize(along - n * dot(n, along));
    return mat3x3<f32>(t, cross(n, t) * select(1.0, -1.0, tangent.w < 0.0), n);
}

// The ground's values: its colour, its slope (in the scene's normal
// frame), its roughness, and its height summed for `ground_height`.
struct GroundValues {
    colour: vec3<f32>,
    slope: vec2<f32>,
    roughness: f32,
    height: f32,
}

// The tile's own values at `uv` from its 128 m sub-tile maps (traced;
// the note's 5.1): sub-tile 4 row + column, row 0 the south one, read
// across its own 0 to 1; colour (sRGB), the world's normal's x and y in
// the normal map (made into the mesh's frame), roughness one less the
// surface's green, height a ratio: the surface's red over the mask
// map's green where the sub-tile has a mask map, else the surface's blue
// over the normal map's blue (traced, the note's 3d; the numerator alone
// leaves the height near nothing). `du`, `dv`: the tile uv's change
// across the screen.
fn ground_sub_tile(block: u32, uv: vec2<f32>, frame: mat3x3<f32>, du: vec2<f32>, dv: vec2<f32>) -> GroundValues {
    let last = ground_word(block + GROUND_LAST_SUB_TILE);
    let cell = clamp(floor(4.0 * vec2<f32>(uv.x, 1.0 - uv.y)), vec2<f32>(0.0), vec2<f32>(3.0));
    let sub_tile = min(last, u32(4.0 * cell.y + cell.x));
    let across = select(4.0, 1.0, last == 0u);
    let at = select(fract(4.0 * uv), uv, last == 0u);
    let colour = textureSampleGrad(material_textures[ground_word(block + GROUND_COLOURS + sub_tile)], linear_clamp, at,biased(du * across), biased(dv * across));
    let normal = textureSampleGrad(material_textures[ground_word(block + GROUND_NORMALS + sub_tile)], linear_clamp, at,biased(du * across), biased(dv * across));
    let surface = textureSampleGrad(material_textures[ground_word(block + GROUND_SURFACES + sub_tile)], linear_clamp, at,biased(du * across), biased(dv * across));
    let level = normal.rg * 2.0 - 1.0;
    let up = vec3<f32>(level, sqrt(max(1e-4, 1.0 - dot(level, level))));
    let mask_map = ground_word(block + GROUND_MASKS + sub_tile);
    var height = surface.b / max(normal.b, GROUND_SMALLEST_DIVISOR);
    if mask_map != 0u {
        let mask = textureSampleGrad(material_textures[mask_map], linear_clamp, at,biased(du * across), biased(dv * across));
        height = surface.r / max(mask.g, GROUND_SMALLEST_DIVISOR);
    }
    return GroundValues(colour.rgb, (transpose(frame) * up).xy, 1.0 - surface.g, height);
}

// How a cliff's kinds are projected (traced; the note's 3e): along the
// world's x, along its y, and the tile's own (z), weighed by the normal's
// axes to the twelfth, the sides by how far the slope is past 0.7 of
// upright, the top by how upright it is; one weight of a quarter or more
// alone takes the whole. All on the top where the slope is under about
// 45 degrees.
fn ground_projections(n: vec3<f32>) -> vec3<f32> {
    let a = abs(n);
    let side = 0.7 - a.z;
    if side <= 0.0 {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    let raw = vec3<f32>(pow(a.x, 12.0) * side, pow(a.y, 12.0) * side, pow(a.z, 12.0) * (0.3 + a.z));
    let w = raw / max(raw.x + raw.y + raw.z, 1e-20);
    let strong = vec3<f32>(w >= vec3<f32>(0.25));
    if strong.x + strong.y + strong.z == 1.0 {
        return strong;
    }
    return w;
}

// One kind's textures at a cliff: its colour, normal and surface, each
// the x and y projections' weighed (`sides`: their weights, renormalised).
struct GroundKindTexels {
    colour: vec4<f32>,
    normal: vec4<f32>,
    surface: vec4<f32>,
}

fn ground_kind_texels(row: u32, place: vec3<u32>, tile: vec3<f32>, sides: vec2<f32>, d_tile: mat2x3<f32>) -> GroundKindTexels {
    let scale_bias = ground_scale_bias(row);
    // Along x: (v, h); along y: (u, h); both the row's second scale and
    // offset across the height (as read).
    let along_x = vec2<f32>(scale_bias.y * tile.y + scale_bias.w, scale_bias.y * tile.z + scale_bias.w);
    let along_y = vec2<f32>(scale_bias.x * tile.x + scale_bias.z, scale_bias.y * tile.z + scale_bias.w);
    let x_dx = vec2<f32>(scale_bias.y * d_tile[0].y, scale_bias.y * d_tile[0].z);
    let x_dy = vec2<f32>(scale_bias.y * d_tile[1].y, scale_bias.y * d_tile[1].z);
    let y_dx = vec2<f32>(scale_bias.x * d_tile[0].x, scale_bias.y * d_tile[0].z);
    let y_dy = vec2<f32>(scale_bias.x * d_tile[1].x, scale_bias.y * d_tile[1].z);
    var out: GroundKindTexels;
    out.colour = sides.x * textureSampleGrad(material_textures[place.x], linear_repeat, along_x,biased(x_dx), biased(x_dy)) + sides.y * textureSampleGrad(material_textures[place.x], linear_repeat, along_y,biased(y_dx), biased(y_dy));
    out.normal = sides.x * textureSampleGrad(material_textures[place.y], linear_repeat, along_x,biased(x_dx), biased(x_dy)) + sides.y * textureSampleGrad(material_textures[place.y], linear_repeat, along_y,biased(y_dx), biased(y_dy));
    out.surface = sides.x * textureSampleGrad(material_textures[place.z], linear_repeat, along_x,biased(x_dx), biased(x_dy)) + sides.y * textureSampleGrad(material_textures[place.z], linear_repeat, along_y,biased(y_dx), biased(y_dy));
    return out;
}

fn ground_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2125, 0.7154, 0.0721));
}

// A kind's colour tinted (traced; the note's 3e): toward the ground tint
// colour times its luminance where the surface's alpha (or what it lacks
// of one, by the tint blend's sign) and the ground tint blend say, then
// toward the tint colour times that luminance by the tint blend.
fn ground_tinted(row: u32, colour: vec3<f32>, cover: f32, ground_tint: vec3<f32>, tint: vec3<f32>) -> vec3<f32> {
    let tint_blend = ground_float(row + ROW_TINT_BLEND);
    let ground_mask = ground_float(row + ROW_GROUND_TINT_BLEND) * select(cover, 1.0 - cover, tint_blend > 0.0);
    let first = mix(colour, ground_float(row + ROW_GROUND_TINT_INTENSITY) * ground_tint * ground_luma(colour), ground_mask);
    return mix(first, ground_float(row + ROW_TINT_INTENSITY) * tint * ground_luma(first), tint_blend * cover);
}

// The cliff's sums (traced; the note's 3e): the four kinds' textures on
// the x and y projections, their weights the kind maps' sharpened by the
// kinds' heights (each kind's contrast, bias and softness), summed times
// the sides' share; the slope as the textures' (each scaled by the kind's
// bumpiness), in the mesh's frame as they are (not turned per axis). A
// kind whose colour is not on the GPU takes no part.
fn ground_cliff(block: u32, kinds: GroundKinds, uv: vec2<f32>, tile: vec3<f32>, projections: vec3<f32>, d_tile: mat2x3<f32>) -> GroundValues {
    let sides = projections.xy / max(projections.x + projections.y, 1e-6);
    let row_count = ground_word(block + GROUND_ROW_COUNT);
    let ground_tint = textureSampleLevel(material_textures[ground_word(block + GROUND_TILE_MAP + 3u)], linear_clamp, uv * 0.984375 + 1.0 / 128.0, 0.0).rgb;
    let tint = textureSampleLevel(material_textures[ground_word(block + GROUND_TILE_MAP + 4u)], linear_clamp, uv * 0.9921875 + 1.0 / 256.0, 0.0).rgb;
    var texels: array<GroundKindTexels, 4>;
    var sharpened = vec4<f32>(0.0);
    for (var s = 0u; s < 4u; s++) {
        let row = ground_row(block, kinds.rows[s]);
        let place = vec3<u32>(ground_word(row + ROW_TEXTURES), ground_word(row + ROW_TEXTURES + 1u), ground_word(row + ROW_TEXTURES + 2u));
        if kinds.rows[s] >= row_count || place.x == 0u || kinds.weights[s] <= 0.0 {
            continue;
        }
        texels[s] = ground_kind_texels(row, place, tile, sides, d_tile);
        let height = (texels[s].surface.b - ground_float(row + ROW_HEIGHT_BIAS)) * ground_float(row + ROW_HEIGHT_CONTRAST);
        sharpened[s] = clamp(max(0.01, height) * kinds.weights[s], 0.0, 1.0);
    }
    let most = max(max(max(sharpened.x, sharpened.y), max(sharpened.z, sharpened.w)), 1e-4);
    var weights = vec4<f32>(0.0);
    for (var s = 0u; s < 4u; s++) {
        let softness = ground_float(ground_row(block, kinds.rows[s]) + ROW_SOFTNESS);
        let power = 20.0 - 19.0 * clamp((softness - 0.2) * 1.754386, 0.0, 1.0);
        weights[s] = select(0.0, max(pow(sharpened[s] / most, power) - 0.001, 0.0), sharpened[s] > 0.0);
    }
    weights = weights * (1.0 - projections.z) / max(dot(weights, vec4<f32>(1.0)), 1e-6);
    var out = GroundValues(vec3<f32>(0.0), vec2<f32>(0.0), 0.0, 0.0);
    for (var s = 0u; s < 4u; s++) {
        if weights[s] <= 0.0 {
            continue;
        }
        let row = ground_row(block, kinds.rows[s]);
        let bumpiness = ground_float(row + ROW_BUMPINESS);
        out.colour += weights[s] * ground_tinted(row, texels[s].colour.rgb, texels[s].surface.a, ground_tint, tint);
        out.slope += weights[s] * (texels[s].normal.rg * 2.0 - 1.0) * select(1.0, bumpiness, bumpiness != 1.0 && bumpiness > 0.0);
        out.roughness += weights[s] * texels[s].surface.g;
        out.height += weights[s] * texels[s].surface.b;
    }
    return out;
}

// The kinds' microdetail (traced; the note's 3c), slot by slot: each
// kind's slice of the detail atlas over its own coordinates times its
// repeat, darkening the colour and the roughness by its colour strength
// and bending the normal by its normal strength, all faded out from 10 to
// 15 m of view depth. A grey stand-in atlas bends nothing.
fn ground_detail(block: u32, kinds: GroundKinds, uv: vec2<f32>, values: GroundValues, view_depth: f32, du: vec2<f32>, dv: vec2<f32>) -> GroundValues {
    let fade = clamp(1.0 - 0.2 * (view_depth - 10.0), 0.0, 1.0);
    let row_count = ground_word(block + GROUND_ROW_COUNT);
    var out = values;
    if fade <= 0.0 {
        return out;
    }
    for (var s = 0u; s < 4u; s++) {
        if kinds.rows[s] >= row_count {
            continue;
        }
        let row = ground_row(block, kinds.rows[s]);
        let detail = ground_row_vec4(row, ROW_DETAIL);
        let colour_strength = clamp(fade * detail.x, 0.0, 1.0);
        let normal_strength = clamp(fade * detail.y, 0.0, 1.0);
        let bend = clamp(fade * max(1.0, detail.y), 0.0, 1.0);
        if colour_strength + normal_strength == 0.0 {
            continue;
        }
        let scale_bias = ground_scale_bias(row);
        let repeat = scale_bias.xy * detail.zw;
        let at = (scale_bias.xy * uv + scale_bias.zw) * detail.zw;
        let texel = textureSampleGrad(t_atlas, linear_repeat, at, i32(round(ground_float(row + ROW_DETAIL_SLICE))),biased(du * repeat), biased(dv * repeat));
        let w = kinds.weights[s];
        let d = texel.xy * 2.0 - 1.0;
        out.colour *= 1.0 - colour_strength * w * d.x;
        out.roughness *= 1.0 - colour_strength * w * (2.0 * texel.z - 1.0);
        let z = sqrt(max(1e-4, 1.0 - dot(out.slope, out.slope)));
        let bent = bend * w * d;
        let bent_z = sqrt(max(1e-4, 1.0 - dot(bent, bent)));
        out.slope = normalize(vec3<f32>(out.slope + normal_strength * bent, z * mix(1.0, bent_z, normal_strength))).xy;
    }
    return out;
}

// The terrain term at a pixel: whether a tile is under it, how much the
// ground shows by the mesh (`amount`, the third colour stream's blue's
// high four bits over 15: the note's q), and the ground's colour, slope
// (in the scene's normal frame), roughness and height.
struct GroundTerm {
    found: bool,
    amount: f32,
    colour: vec3<f32>,
    slope: vec2<f32>,
    roughness: f32,
    height: f32,
}

// The terrain term from the tile's own maps, on cliffs its kinds'
// projected (the sides' sums plus the tile's by the top's share; the
// slope mixed toward the tile's by that share), then the kinds'
// microdetail. `world_dx`, `world_dy`: the position's change across the
// screen.
fn ground_term(world: vec3<f32>, geometric: vec3<f32>, tangent: vec4<f32>, third_blue: f32, world_dx: vec3<f32>, world_dy: vec3<f32>) -> GroundTerm {
    var out: GroundTerm;
    let block = ground_tile_at(world.xy);
    if block == GROUND_NONE {
        return out;
    }
    out.found = true;
    out.amount = f32(u32(round(third_blue * 255.0)) >> 4u) / 15.0;
    let uv = ground_uv(block, world.xy);
    // The tile's (u, v, height) and its change across the screen.
    let tile = vec3<f32>(uv, (world.z - ground_float(block + GROUND_CORNER + 2u)) / GROUND_TILE_SIDE);
    let d_tile = mat2x3<f32>(vec3<f32>(world_dx.x, -world_dx.y, world_dx.z), vec3<f32>(world_dy.x, -world_dy.y, world_dy.z)) * (1.0 / GROUND_TILE_SIDE);
    let kinds = ground_kinds(block, uv);
    let own = ground_sub_tile(block, uv, ground_frame(geometric, tangent), d_tile[0].xy, d_tile[1].xy);
    var values = own;
    var summed = own.height - UBER_HEIGHT_MIDDLE;
    let projections = ground_projections(normalize(geometric));
    if projections.z < 1.0 {
        let cliff = ground_cliff(block, kinds, uv, tile, projections, d_tile);
        values.colour = cliff.colour + projections.z * own.colour;
        values.roughness = cliff.roughness + projections.z * own.roughness;
        values.slope = mix(cliff.slope, own.slope, projections.z);
        summed = cliff.height - UBER_HEIGHT_MIDDLE + projections.z * own.height;
    }
    let view_depth = (frame.clip * vec4<f32>(world, 1.0)).w;
    values = ground_detail(block, kinds, uv, values, view_depth, d_tile[0].xy, d_tile[1].xy);
    out.colour = values.colour;
    out.slope = values.slope;
    out.roughness = values.roughness;
    if out.amount > 0.0 {
        out.height = ground_height(block, kinds, summed);
    }
    return out;
}

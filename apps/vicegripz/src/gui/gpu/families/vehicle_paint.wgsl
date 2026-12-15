// ---- A vehicle's paint records (`look::paint`, `gpu/vehicle_records.rs`) ----
//
// Joined after `scene.wgsl` (`sources.rs`). The title's vehicle programs
// (`standard_vehicle_2lyr`'s variation program and its wheel, tyre and
// glass kin; the evaluator's feed 75) find a pixel's paint through
// per-vehicle tables, which the window builds on the CPU in the same
// layouts and binds here:
//
//   vehicle_records: a header of four words (the first word of the slot
//   maps, of the paint records, of the layer records; the slot maps'
//   count), the vehicle record (1,580 bytes), the slot maps (260 words
//   each), the paint records (100 bytes each), the layer records (76
//   bytes each, three a paint: 3 p + k, k = 0 the base, 1 wear layer B,
//   2 wear layer A).
//
// The buffer holds the view's vehicle's records from word 0, then the
// world's traffic's, a block per model and preset; an instance names its
// block's first word in its tint bytes (`records_first_word`; vehicles
// take no leaf tint), and every index below is from there.
//
// A draw's slot map is bits 24 to 31 of `part.wire`, plus one (0: none).
// Its pixel's slot is the map's word at round(255 a), a the first colour
// stream's alpha (0 where that word is 256 or more), and its paint the
// map's word 256 plus the slot (READ).
//
// Every offset below is the title's (READ); what is not is marked.

@group(0) @binding(19) var<storage, read> vehicle_records: array<u32>;

// The first word of the pixel's vehicle's records (`vehicle_surface`
// sets it from the instance).
var<private> records_first: u32 = 0u;

// The first word of an instance's records from its tint bytes, the
// lowest first (each byte sent as byte / 255; `world/traffic/paint.rs`).
fn records_first_word(tint: vec4<f32>) -> u32 {
    let bytes = vec4<u32>(round(clamp(tint, vec4<f32>(0.0), vec4<f32>(1.0)) * 255.0));
    return bytes.x | (bytes.y << 8u) | (bytes.z << 16u) | (bytes.w << 24u);
}

// A word of the pixel's vehicle's records.
fn record_word(index: u32) -> u32 {
    return vehicle_records[records_first + index];
}

const RECORDS_HEADER_WORDS: u32 = 4u;
const PAINT_RECORD_WORDS: u32 = 25u;
const LAYER_RECORD_WORDS: u32 = 19u;
const SLOT_MAP_WORDS: u32 = 260u;
const SLOT_MAP_FIRST_PAINT: u32 = 256u;

// The paint record's fields (`look::paint::paint_offset`).
const PAINT_LAYER_B_SCALE: u32 = 8u;
const PAINT_LAYER_B_BIAS: u32 = 12u;
const PAINT_LAYER_B_SHARPNESS: u32 = 16u;
const PAINT_LAYER_B_UV: u32 = 20u;
const PAINT_LAYER_A_SCALE: u32 = 24u;
const PAINT_LAYER_A_BIAS: u32 = 28u;
const PAINT_LAYER_A_SHARPNESS: u32 = 32u;
const PAINT_LAYER_A_UV: u32 = 36u;
const PAINT_FLAGS: u32 = 48u;
const PAINT_PLACE_WEIGHT: u32 = 52u;
const PAINT_LAYER_A_GREEN_PLACE: u32 = 64u;
const PAINT_LAYER_A_RED_BLUE: u32 = 68u;
const PAINT_LAYER_B_THRESHOLD: u32 = 72u;
const PAINT_GRIME_SCALES: u32 = 92u;
const PAINT_WINDOW_TINT: u32 = 96u;

// The paint record's flags (`look::paint::paint_flag`).
const PAINT_FLAG_LAYER_A: u32 = 1u;
const PAINT_FLAG_LAYER_B_MASK_FROM_A: u32 = 2u;
const PAINT_FLAG_DIRT_MASKED: u32 = 8u;
const PAINT_FLAG_NO_LAYER_B: u32 = 256u;
const PAINT_FLAG_RAMP: u32 = 268435456u;

// The layer record's fields (`look::paint::layer_offset`).
const LAYER_RAMP_COLOUR: u32 = 4u;
const LAYER_ABSORPTION: u32 = 12u;
const LAYER_OWN_COLOUR: u32 = 16u;
const LAYER_METAL_ROUGHNESS: u32 = 24u;
const LAYER_COAT: u32 = 60u;
const LAYER_FLAKES: u32 = 64u;

// The coat word's flags (`look::paint::coat_flag`).
const COAT_FIXED_ROUGHNESS: u32 = 16777216u;
const COAT_HIGH_REFLECTANCE: u32 = 134217728u;

// The vehicle record's fields (`look::paint::vehicle_offset`).
const VEHICLE_COAT_LOSS: u32 = 40u;
const VEHICLE_GRIME_STRENGTH: u32 = 44u;
const VEHICLE_DISC_GLOW_DAY: u32 = 180u;
const VEHICLE_DISC_GLOW_NIGHT: u32 = 184u;
const VEHICLE_DIRT_ROUGHNESS: u32 = 200u;
const VEHICLE_DIRT_COLOUR: u32 = 240u;
const VEHICLE_DIRT_AMOUNT: u32 = 352u;
const VEHICLE_DIRT_WEIGHT: u32 = 392u;
const VEHICLE_TYRE_DIRT_BANDS: u32 = 416u;
const VEHICLE_DIRT_UV_SCALE: u32 = 484u;
const VEHICLE_TYRE_DIRT_UV_SCALE: u32 = 488u;
const VEHICLE_DIRT_LEVEL: u32 = 536u;
const VEHICLE_LAYER_A_SHOWN: u32 = 544u;
const VEHICLE_LAYER_B_SHOWN: u32 = 548u;
const VEHICLE_DIRT_LOW: u32 = 700u;
const VEHICLE_DIRT_HIGH: u32 = 704u;
const VEHICLE_TYRE_DIRT_LOW: u32 = 908u;
const VEHICLE_TYRE_DIRT_HIGH: u32 = 912u;
const VEHICLE_UV_SCALE: u32 = 956u;

// The coat's reflectance at normal incidence: 0.04, or 0.08 with the
// coat word's bit 27 (READ).
const PAINT_COAT_F0: f32 = 0.04;
const PAINT_COAT_F0_HIGH: f32 = 0.08;

// The flakes' cells a unit of coordinates at a size of 1 (READ: N =
// ceil(sqrt(max(1, 7698.0044 / max(1e-4, size^2))))), and the frame
// table's footprint scale (GROUND+1656, not read in the dump: 1, a
// stand-in).
const FLAKE_CELL_AREA: f32 = 7698.0044;
const FLAKE_FOOTPRINT_SCALE: f32 = 1.0;
// The flakes' cap on t^4 / 2 in their tilt's distribution (READ).
const FLAKE_TILT_CAP: f32 = 0.0037408713;
// The flake coordinates' offset (READ: uvF = uv * VEH+956 + 256).
const FLAKE_UV_OFFSET: f32 = 256.0;

// The draw's slot map plus one (0: the part has no paint records).
fn vehicle_slot_map() -> u32 {
    return part.wire >> 24u;
}

// Whether the draw has paint records to read. Tested on the draw's word
// alone, so that the flow stays uniform where maps are sampled (the
// window writes the records before it draws, `draw.rs`'s `write_frame`).
fn has_vehicle_paint() -> bool {
    return vehicle_slot_map() > 0u;
}

// A float of the vehicle record at byte `offset`.
fn vehicle_float(offset: u32) -> f32 {
    return bitcast<f32>(record_word(RECORDS_HEADER_WORDS + offset / 4u));
}

// The paint a pixel takes: its slot by the first colour stream's alpha
// through the draw's slot map, plus the map's first paint (READ).
fn vehicle_paint_of(alpha: f32) -> u32 {
    let map = record_word(0u) + (vehicle_slot_map() - 1u) * SLOT_MAP_WORDS;
    var slot = record_word(map + u32(round(clamp(alpha, 0.0, 1.0) * 255.0)));
    if slot >= 256u {
        slot = 0u;
    }
    return record_word(map + SLOT_MAP_FIRST_PAINT) + slot;
}

// A word of paint record `paint` at byte `offset`.
fn paint_word(paint: u32, offset: u32) -> u32 {
    return record_word(record_word(1u) + paint * PAINT_RECORD_WORDS + offset / 4u);
}

// A word of layer `k` of paint `paint` at byte `offset`.
fn layer_word(paint: u32, k: u32, offset: u32) -> u32 {
    return record_word(record_word(2u) + (3u * paint + k) * LAYER_RECORD_WORDS + offset / 4u);
}

// A half float's value from its 16 bits (by hand: the built-in unpacking
// needs a device capability not every adapter has).
fn half_value(bits: u32) -> f32 {
    let sign = select(1.0, -1.0, (bits & 0x8000u) != 0u);
    let exponent = (bits >> 10u) & 0x1fu;
    let mantissa = f32(bits & 0x3ffu);
    if exponent == 0u {
        return sign * mantissa * 5.9604645e-8;
    }
    if exponent == 31u {
        return sign * 65504.0;
    }
    return sign * exp2(f32(exponent) - 15.0) * (1.0 + mantissa / 1024.0);
}

// A word's two half floats, the low half first.
fn halves_of(word: u32) -> vec2<f32> {
    return vec2<f32>(half_value(word & 0xffffu), half_value(word >> 16u));
}

// A word's four bytes, 0 to 255, byte 0 first.
fn word_bytes(word: u32) -> vec4<f32> {
    return unpack4x8unorm(word) * 255.0;
}

// The window tint's absorbed colour a vehicle's glass takes, per channel
// (feed 75 §5.4, READ: where the window's paint record's +96 is not 0,
// the absorb colour is mix(its bytes / 255, the material's lookup, VEH+32);
// VEH+32 is taken as 0 and the lookup texture is not read, so the
// record decides; 1 for what is not a vehicle's).
fn window_absorb_tint(alpha: f32) -> vec3<f32> {
    if !has_vehicle_paint() {
        return vec3<f32>(1.0);
    }
    let tint = paint_word(vehicle_paint_of(alpha), PAINT_WINDOW_TINT);
    if (tint & 0xffffffu) == 0u {
        return vec3<f32>(1.0);
    }
    return unpack4x8unorm(tint).rgb;
}

// One layer record as the lighting takes it.
struct PaintLayer {
    colour: vec3<f32>,
    metal: f32,
    roughness: f32,
    coat: f32,
    coat_roughness: f32,
    coat_f0: f32,
    // Density, size, tilt (0 to 1) and the extra byte.
    flakes: vec4<f32>,
}

// Layer `k` of paint `paint`, its metal and roughness blended between
// their ends by the `materiala` map's red and green (READ). The colour is
// the record's own (linear); a palette colour (own colour 0) is read from
// the title's palette array, which the dump does not hold: the window
// writes the palette colour itself (feed 73 §7).
fn paint_layer(paint: u32, k: u32, material: vec2<f32>) -> PaintLayer {
    var layer: PaintLayer;
    layer.colour = unpack4x8unorm(layer_word(paint, k, LAYER_OWN_COLOUR)).rgb;
    let ends = unpack4x8unorm(layer_word(paint, k, LAYER_METAL_ROUGHNESS));
    layer.metal = mix(ends.x, ends.y, material.x);
    layer.roughness = mix(ends.z, ends.w, material.y);
    let coat_word = layer_word(paint, k, LAYER_COAT);
    let coat = unpack4x8unorm(coat_word);
    if (coat_word & COAT_FIXED_ROUGHNESS) != 0u {
        layer.roughness = coat.z;
    }
    layer.coat = coat.x;
    layer.coat_roughness = coat.y;
    layer.coat_f0 = select(PAINT_COAT_F0, PAINT_COAT_F0_HIGH, (coat_word & COAT_HIGH_REFLECTANCE) != 0u);
    layer.flakes = unpack4x8unorm(layer_word(paint, k, LAYER_FLAKES));
    return layer;
}

// The base of a colour-shift paint (flag bit 28, READ): the three layer
// records are its stops, their ramp colours (+4) and every per-layer
// value blended by weights over u, the place map's green (bit 27, the
// ramp along an object axis, is not drawn).
fn ramp_layer(paint: u32, material: vec2<f32>, u: f32) -> PaintLayer {
    let weights = vec3<f32>(clamp(1.0 - 2.0 * u, 0.0, 1.0), clamp(1.0 - 2.0 * abs(u - 0.5), 0.0, 1.0), clamp(2.0 * u - 1.0, 0.0, 1.0));
    var out: PaintLayer;
    out.colour = vec3<f32>(0.0);
    out.metal = 0.0;
    out.roughness = 0.0;
    out.coat = 0.0;
    out.coat_roughness = 0.0;
    out.coat_f0 = 0.0;
    out.flakes = vec4<f32>(0.0);
    for (var k = 0u; k < 3u; k++) {
        let layer = paint_layer(paint, k, material);
        let w = weights[k];
        out.colour += w * unpack4x8unorm(layer_word(paint, k, LAYER_RAMP_COLOUR)).rgb;
        out.metal += w * layer.metal;
        out.roughness += w * layer.roughness;
        out.coat += w * layer.coat;
        out.coat_roughness += w * layer.coat_roughness;
        out.coat_f0 += w * layer.coat_f0;
        out.flakes += w * layer.flakes;
    }
    return out;
}

// A wear layer's sharpened mask per channel: the vertex colour times the
// mask by the record's scale plus its bias (bytes over 255), raised to
// one over the sharpness squared (READ).
fn wear_sharpened(vertex: vec3<f32>, mask: vec3<f32>, scale: u32, bias: u32, sharpness: u32) -> vec3<f32> {
    let raw = clamp(vertex * (word_bytes(scale).rgb * mask + word_bytes(bias).rgb) / 255.0, vec3<f32>(0.0), vec3<f32>(1.0));
    let sharp = unpack4x8unorm(sharpness).rgb;
    return pow(raw, 1.0 / max(vec3<f32>(1e-5), sharp * sharp));
}

// A threshold ramp: (x - offset / 255) * 255 / range, held to 0..1.
fn wear_ramp(x: f32, offset: f32, range: f32) -> f32 {
    return clamp((x - offset / 255.0) * 255.0 / max(range, 1e-3), 0.0, 1.0);
}

// What the paint's records give a pixel's surface.
struct PaintSurface {
    albedo: vec3<f32>,
    metal: f32,
    roughness: f32,
    coat: f32,
    coat_roughness: f32,
    coat_f0: f32,
    // The coat's absorption: albedo and reflectance colour times this.
    absorbed: vec3<f32>,
    normal: vec3<f32>,
}

// The maps a paint reads, sampled where the flow is uniform.
struct PaintMaps {
    // The place map (the first layer's colour) and its `materiala` map's
    // red and green.
    place: vec4<f32>,
    material: vec2<f32>,
    mask_a: vec3<f32>,
    mask_b: vec3<f32>,
    dirt: vec3<f32>,
    grime: vec3<f32>,
}

// The coordinates a wear layer reads its mask by: the second set times
// the record's half scale (times the vehicle's scale for layer A) plus
// its offset bytes over 255 (READ; the set is the third in the title's
// vertex, which the window's vertex lacks: the second stands for it).
fn wear_uv(uv2: vec2<f32>, word: u32, scale: f32) -> vec2<f32> {
    let half_scale = halves_of(word).x;
    let offset = unpack4x8unorm(word).zw;
    return uv2 * half_scale * scale + offset;
}

// The paint's maps for a pixel at `uv2` (the second set).
fn paint_maps(t: Sampled, uv2: vec2<f32>, paint: u32) -> PaintMaps {
    var maps: PaintMaps;
    maps.place = t.colour;
    maps.material = select(vec2<f32>(0.5), t.specular.rg, record.uber.transform_a.w > 0.5 && has(4u));
    let scale = vehicle_float(VEHICLE_UV_SCALE);
    maps.mask_a = textureSampleBias(material_textures[record.maps.normal2], linear_repeat, wear_uv(uv2, paint_word(paint, PAINT_LAYER_A_UV), scale), frame.temporal.y).rgb;
    maps.mask_b = textureSampleBias(material_textures[record.maps.normal3], linear_repeat, wear_uv(uv2, paint_word(paint, PAINT_LAYER_B_UV), 1.0), frame.temporal.y).rgb;
    maps.dirt = textureSampleBias(material_textures[record.maps.surface3], linear_repeat, uv2 * scale * vehicle_float(VEHICLE_DIRT_UV_SCALE), frame.temporal.y).rgb;
    let grime_scale = word_bytes(paint_word(paint, PAINT_GRIME_SCALES)).w * 0.196;
    maps.grime = textureSampleBias(material_textures[record.maps.surface0], linear_repeat, uv2 * grime_scale * scale, frame.temporal.y).rgb;
    return maps;
}

// Wear layer A's and B's weights (READ): A from its sharpened mask
// thresholded per channel and by the place map, shown by VEH+544; B from
// its own mask (or A's, flag bit 1), over its threshold, under A, shown
// by VEH+548.
fn wear_weights(paint: u32, vertex: vec3<f32>, maps: PaintMaps) -> vec2<f32> {
    let flags = paint_word(paint, PAINT_FLAGS);
    var weight_a = 0.0;
    if (flags & PAINT_FLAG_LAYER_A) != 0u {
        let sharp = wear_sharpened(vertex, maps.mask_a, paint_word(paint, PAINT_LAYER_A_SCALE), paint_word(paint, PAINT_LAYER_A_BIAS), paint_word(paint, PAINT_LAYER_A_SHARPNESS));
        let green_place = word_bytes(paint_word(paint, PAINT_LAYER_A_GREEN_PLACE));
        let red_blue = word_bytes(paint_word(paint, PAINT_LAYER_A_RED_BLUE));
        let place = maps.place.b * halves_of(paint_word(paint, PAINT_PLACE_WEIGHT)).x;
        let a0 = wear_ramp(sharp.r, red_blue.x, red_blue.y) + wear_ramp(sharp.g, green_place.x, green_place.y) + wear_ramp(sharp.b, red_blue.z, red_blue.w) + wear_ramp(place, green_place.z, green_place.w);
        weight_a = clamp(vehicle_float(VEHICLE_LAYER_A_SHOWN) * clamp(a0, 0.0, 1.0), 0.0, 1.0);
    }
    var weight_b = 0.0;
    if (flags & PAINT_FLAG_NO_LAYER_B) == 0u {
        let mask = select(maps.mask_b, maps.mask_a, (flags & PAINT_FLAG_LAYER_B_MASK_FROM_A) != 0u);
        let sharp = wear_sharpened(vertex, mask, paint_word(paint, PAINT_LAYER_B_SCALE), paint_word(paint, PAINT_LAYER_B_BIAS), paint_word(paint, PAINT_LAYER_B_SHARPNESS));
        let b0 = clamp(sharp.r + sharp.g + sharp.b, 0.0, 1.0);
        let threshold = word_bytes(paint_word(paint, PAINT_LAYER_B_THRESHOLD));
        weight_b = vehicle_float(VEHICLE_LAYER_B_SHOWN) * (1.0 - weight_a) * wear_ramp(b0, threshold.x, threshold.y);
    }
    return vec2<f32>(weight_a, weight_b);
}

// The coat's absorption over the three layer records' +12 halves (READ):
// sigma per channel, a depth growing toward grazing angles to a cap.
fn coat_absorption(paint: u32, nov: f32, share: f32) -> vec3<f32> {
    let first = halves_of(layer_word(paint, 0u, LAYER_ABSORPTION));
    let second = halves_of(layer_word(paint, 1u, LAYER_ABSORPTION));
    let third = halves_of(layer_word(paint, 2u, LAYER_ABSORPTION));
    let sigma = vec3<f32>(first.x, first.y, second.x);
    let depth = max(0.0, second.y);
    let grown = select(depth, depth / max(nov, 1e-4), third.x > 0.0);
    let path = max(0.0, depth + abs(third.x) * (min(third.y, grown) - depth));
    return 1.0 + share * (exp(-sigma * path) - 1.0);
}

// The title's flake hash: a linear congruential step on the low 24 bits,
// folded by a shift of 12 (READ).
fn flake_step(x: u32) -> u32 {
    let y = 12616645u * (x & 0xffffffu) + 1013904223u;
    return y ^ (y >> 12u);
}

// A hash's value in 0..1 (its low 24 bits times 2^-24, READ).
fn flake_unit(x: u32) -> f32 {
    return f32(x & 0xffffffu) * 5.9604645e-8;
}

// A flake's tilt off the normal as a tangent-plane offset, for the
// nearest flake among the 3 x 3 cells about `cell_uv` (Worley), or 0
// where that cell holds none (a flake is there where its hash is under
// the density cubed). The tilt is drawn from the GGX distribution of the
// tilt t (READ: alpha^2 = sqrt(t^2 - min(cap, t^4 / 2)), the polar angle
// from u1, the azimuth 2 pi u2).
fn flake_tilt(cell_uv: vec2<f32>, density_cubed: f32, tilt: f32) -> vec2<f32> {
    let base = floor(cell_uv);
    var nearest = 4.0;
    var offset = vec2<f32>(0.0);
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let cell = base + vec2<f32>(f32(i), f32(j));
            let ci = vec2<i32>(cell);
            var h = flake_step(flake_step(u32(ci.x)) ^ u32(ci.y));
            let jitter_x = flake_unit(h);
            h = flake_step(h);
            let jitter_y = flake_unit(h);
            h = flake_step(h);
            let there = flake_unit(h);
            h = flake_step(h);
            let u1 = flake_unit(h);
            h = flake_step(h);
            let u2 = flake_unit(h);
            let d = dot(cell + vec2<f32>(jitter_x, jitter_y) - cell_uv, cell + vec2<f32>(jitter_x, jitter_y) - cell_uv);
            if d < nearest {
                nearest = d;
                let alpha2 = sqrt(max(tilt * tilt - min(FLAKE_TILT_CAP, 0.5 * tilt * tilt * tilt * tilt), 0.0));
                let sin2 = clamp(1.0 - (1.0 - u1) / (1.0 + u1 * (alpha2 - 1.0)), 0.0, 1.0);
                let azimuth = 6.2831853 * fract(u2);
                offset = select(vec2<f32>(0.0), sqrt(sin2) * vec2<f32>(cos(azimuth), sin(azimuth)), there < density_cubed);
            }
        }
    }
    return offset;
}

// An orthonormal tangent frame about `n` (the flakes' tilts are random
// in azimuth, so any frame serves).
fn flake_frame(n: vec3<f32>) -> mat2x3<f32> {
    let up = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9);
    let tangent = normalize(cross(up, n));
    return mat2x3<f32>(tangent, cross(n, tangent));
}

// The flakes of a layer (READ): cells of the size byte over the flake
// coordinates, the footprint's level L = log2 of the pixel's span in
// cells; at L near 0 the cell pattern bends the normal by its flake's
// tilt, past it two levels' patterns blend by fract(L), the tilt fading
// by 2^-L, and the roughness widens by d^3 t^2 (1 - 2^-L) in its square.
// Returns the bent normal and the widened roughness.
fn paint_flakes(flakes: vec4<f32>, flake_uv: vec2<f32>, span: f32, n: vec3<f32>, roughness: f32) -> vec4<f32> {
    let density_cubed = flakes.x * flakes.x * flakes.x;
    let tilt = flakes.z;
    if density_cubed <= 0.0 || tilt <= 0.0 {
        return vec4<f32>(n, roughness);
    }
    let cells = ceil(sqrt(max(1.0, FLAKE_CELL_AREA / max(1e-4, flakes.y * flakes.y))));
    let level = max(0.0, log2(max(1e-4, span * cells * FLAKE_FOOTPRINT_SCALE)));
    let fade = exp2(-level);
    let widened = roughness * roughness + density_cubed * tilt * tilt * (1.0 - fade);
    let coarse = floor(level);
    let first = flake_tilt(flake_uv * cells * exp2(-coarse), density_cubed, tilt);
    let second = flake_tilt(flake_uv * cells * exp2(-coarse - 1.0), density_cubed, tilt);
    let offset = mix(first, second, fract(level)) * fade;
    let frame = flake_frame(n);
    let bent = normalize(n * sqrt(max(0.0, 1.0 - dot(offset, offset))) + frame * offset);
    return vec4<f32>(bent, sqrt(widened));
}

// The simple dirt's amount (READ in part: the dirt map's first channel
// by the first dirt layer's weight, at least the dirt amount's share of
// it, between the vehicle's dirt ends, by its level; the per-vertex dirt
// multipliers and the smoothsteps of their bands are not read).
fn paint_dirt(maps: PaintMaps) -> f32 {
    let layer = max(vehicle_float(VEHICLE_DIRT_WEIGHT) * maps.dirt.x, vehicle_float(VEHICLE_DIRT_AMOUNT) * maps.dirt.x);
    return clamp(mix(vehicle_float(VEHICLE_DIRT_LOW), vehicle_float(VEHICLE_DIRT_HIGH), layer) * vehicle_float(VEHICLE_DIRT_LEVEL) * layer, 0.0, 1.0);
}

// A paint's surface at a pixel (READ unless marked): the base and the
// two wear layers mixed by their weights (wBase = 1 - wA - wB), each a
// layer record's colour, metal and roughness; the base's flakes and clear
// coat (amount and roughness by wBase), the coat's absorption, then the
// dirt (the vehicle's dirt colour, rougher, the coat taken off by
// VEH+40: the complex dirt's terms) and the grime map (1 - VEH+44 (1 -
// map) per channel). `share` is the colour texture's share (0 all paint).
fn paint_surface(t: Sampled, in: Varyings, n: vec3<f32>, v: vec3<f32>, base: vec3<f32>, share: f32) -> PaintSurface {
    let paint = vehicle_paint_of(in.stream.a);
    let maps = paint_maps(t, in.uv2, paint);
    let flags = paint_word(paint, PAINT_FLAGS);
    var main = paint_layer(paint, 0u, maps.material);
    if (flags & PAINT_FLAG_RAMP) != 0u {
        main = ramp_layer(paint, maps.material, maps.place.g);
    }
    let wear_b = paint_layer(paint, 1u, maps.material);
    let wear_a = paint_layer(paint, 2u, maps.material);
    let weights = wear_weights(paint, in.stream.rgb, maps);
    let weight_base = clamp(1.0 - weights.x - weights.y, 0.0, 1.0);
    var out: PaintSurface;
    let paint_colour = weight_base * main.colour + weights.x * wear_a.colour + weights.y * wear_b.colour;
    out.albedo = mix(paint_colour, base, share);
    out.metal = weight_base * main.metal + weights.x * wear_a.metal + weights.y * wear_b.metal;
    var roughness = weight_base * main.roughness + weights.x * wear_a.roughness + weights.y * wear_b.roughness;
    // The flakes bend the base's normal only.
    let flake_uv = in.uv2 * vehicle_float(VEHICLE_UV_SCALE) + FLAKE_UV_OFFSET;
    let span = max(length(dpdx(flake_uv)), length(dpdy(flake_uv)));
    let flaked = paint_flakes(main.flakes * vec4<f32>(1.0, 1.0, weight_base, 1.0), flake_uv, span, n, roughness);
    out.normal = flaked.xyz;
    roughness = flaked.w;
    out.coat = main.coat * weight_base * (1.0 - share);
    out.coat_roughness = main.coat_roughness * weight_base;
    out.coat_f0 = main.coat_f0;
    // Under the coat the base is at least as rough as the coat (READ).
    roughness += out.coat * (max(roughness, out.coat_roughness) - roughness);
    out.absorbed = coat_absorption(paint, clamp(abs(dot(n, v)), 1e-4, 1.0), weight_base);
    // Dirt and grime. A paint flagged so (a cabin's) takes no simple dirt
    // (READ, feed 77 §9.4; the title also needs the flag record's word 6
    // bit 17, taken as set: inferred).
    let dirt = select(paint_dirt(maps), 0.0, (flags & PAINT_FLAG_DIRT_MASKED) != 0u);
    let dirt_colour = vec3<f32>(vehicle_float(VEHICLE_DIRT_COLOUR), vehicle_float(VEHICLE_DIRT_COLOUR + 4u), vehicle_float(VEHICLE_DIRT_COLOUR + 8u));
    out.albedo = mix(out.albedo, dirt_colour, dirt);
    roughness = mix(roughness, vehicle_float(VEHICLE_DIRT_ROUGHNESS), dirt);
    out.coat *= 1.0 - dirt * vehicle_float(VEHICLE_COAT_LOSS);
    out.albedo *= 1.0 - vehicle_float(VEHICLE_GRIME_STRENGTH) * (1.0 - maps.grime) * frame.switches.z;
    out.roughness = clamp(roughness, 0.02, 1.0);
    return out;
}

// A tyre's dirt (READ in part, feed 75 §7): its own dirt map (in wear
// layer B's slot) at the second set times VEH+488, the three bands' (map
// - 0.5) by VEH+416, with the simple dirt by max, between VEH+908 and
// +912 by VEH+536 (the bands' per-vertex heights and the per-instance
// bytes not read: one band for all).
fn tyre_dirt(t: Sampled, in: Varyings) -> f32 {
    let scale = vehicle_float(VEHICLE_UV_SCALE);
    let map = textureSampleBias(material_textures[record.maps.normal3], linear_repeat, in.uv2 * scale * vehicle_float(VEHICLE_TYRE_DIRT_UV_SCALE), frame.temporal.y).rgb;
    let simple = textureSampleBias(material_textures[record.maps.surface3], linear_repeat, in.uv2 * scale * vehicle_float(VEHICLE_DIRT_UV_SCALE), frame.temporal.y).x;
    let banded = clamp(frame.switches.z + (map.x - 0.5) * vehicle_float(VEHICLE_TYRE_DIRT_BANDS), 0.0, 1.0);
    let dirt = max(banded * simple, vehicle_float(VEHICLE_DIRT_AMOUNT) * simple);
    return clamp(mix(vehicle_float(VEHICLE_TYRE_DIRT_LOW), vehicle_float(VEHICLE_TYRE_DIRT_HIGH), dirt) * vehicle_float(VEHICLE_DIRT_LEVEL) * dirt, 0.0, 1.0);
}

// The vehicle's dirt colour (VEH+240).
fn vehicle_dirt_colour() -> vec3<f32> {
    return vec3<f32>(vehicle_float(VEHICLE_DIRT_COLOUR), vehicle_float(VEHICLE_DIRT_COLOUR + 4u), vehicle_float(VEHICLE_DIRT_COLOUR + 8u));
}

// A brake disc's glow (READ, feed 75 §6.5): the vertex mask (the second
// colour stream's blue) times its light record's colour and intensity,
// times mix(VEH+180, VEH+184, night). The light record is not in the
// dump's lamp tables by day (all off); the brake lights' switch stands
// for its intensity, white for its colour.
fn disc_glow(in: Varyings, braking: f32) -> vec3<f32> {
    let night = select(0.0, 1.0, frame.hour.x > 0.5);
    let heat = mix(vehicle_float(VEHICLE_DISC_GLOW_DAY), vehicle_float(VEHICLE_DISC_GLOW_NIGHT), night);
    return vec3<f32>(in.second.b * braking * heat);
}

// A clear coat's base reflectance re-expressed under the coat (READ):
// the base's index against the coat's, n = (1 + sqrt Fc0) / (1 - sqrt
// Fc0), blended in by the coat's amount.
fn under_coat_f0(f0: vec3<f32>, coat: f32, coat_f0: f32) -> vec3<f32> {
    let root = sqrt(coat_f0);
    let index = (1.0 + root) / (1.0 - root);
    let s = sqrt(clamp(f0, vec3<f32>(0.0), vec3<f32>(1.0)));
    let under = clamp(((1.0 + index) * s + 1.0 - index) / ((1.0 - index) * s + 1.0 + index), vec3<f32>(0.0), vec3<f32>(1.0));
    return f0 + coat * (under * under - f0);
}

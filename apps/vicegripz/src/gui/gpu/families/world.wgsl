// The world's material families (`look.rs`): the four-layer blend with
// its tints and overlay, the dirt shaders' dirt, the two-layer share, the
// parallax, the cut-outs' alpha test and the garments' tint palette, as
// the title's programs do them (traced). Joined to `scene.wgsl`
// (`device::SCENE_WGSL`), whose bindings and helpers they use.

// A four-layer material's layers blended as its programs blend them
// (`look::Uber`): the mask's red, green and blue weigh layers 0 to 2,
// what is left layer 3; each weight is sharpened by its layer's height
// (above a threshold, times a contrast, raised to a power its softness
// gives), then all are made to sum to one. The colour, the normal and
// the roughness blend by these weights and go on as the plain path's
// colour, normal map and specular map (no metal).
fn uber_layer_uv(k: u32, uv: vec2<f32>, uv2: vec2<f32>) -> vec2<f32> {
    if record.uber.uv_set[k] == 1.0 {
        return uv * record.uber.transform_a.xy + record.uber.transform_a.zw;
    }
    return uv2 * record.uber.transform_b.xy + record.uber.transform_b.zw;
}

// A layer's colour tinted by the first colour stream and with the overlay
// laid over it (traced in the four-layer programs, the evaluator's feed
// 37): the tint is the stream's colour by a scale, multiplied in
// (clamped) or by the colour's luminance, by an amount, masked where
// asked by the surface map's alpha (by what it lacks of one on a layer
// whose overlay is laid by luminance); the overlay by its intensity,
// multiplied in (clamped) or by luminance (not), by its amount (so masked
// where asked); the stream's alpha takes the overlay away, back to the
// tinted colour.
fn uber_layer_colour(k: u32, albedo: vec3<f32>, surface_alpha: f32, first: vec4<f32>, overlay: vec3<f32>) -> vec3<f32> {
    let tint = record.uber.tint_scale[k] * to_linear(first.rgb);
    let target_tint = select(tint * luminance(albedo), clamp(albedo * tint, vec3<f32>(0.0), vec3<f32>(1.0)), record.uber.tint_mode[k] == 1.0);
    let by_luminance = record.uber.overlay_mode[k] != 1.0 && record.uber.overlay_amount[k] > 0.0;
    let tint_mask = select(surface_alpha, 1.0 - surface_alpha, by_luminance);
    let amount = select(record.uber.tint_amount[k], clamp(tint_mask * record.uber.tint_amount[k], 0.0, 1.0), record.uber.switches.z != 0.0);
    let tinted = mix(albedo, target_tint, amount);
    let base = select(albedo, tinted, record.uber.switches.x != 0.0);
    let d = record.uber.overlay_intensity[k] * overlay;
    let laid = select(luminance(base) * d, clamp(base * d, vec3<f32>(0.0), vec3<f32>(1.0)), record.uber.overlay_mode[k] == 1.0);
    let cover = select(record.uber.overlay_amount[k], clamp(surface_alpha * record.uber.overlay_amount[k], 0.0, 1.0), record.uber.switches.y != 0.0);
    return mix(mix(base, laid, cover), tinted, first.a);
}

fn uber_sample(t: Sampled, base: vec2<f32>, base2: vec2<f32>, second: vec4<f32>, first: vec4<f32>, world: vec3<f32>, geometric: vec3<f32>, tangent: vec4<f32>) -> Sampled {
    // The parallax's shift is in the layers' own coordinates; the mask
    // and the overlay are read where they are.
    let shift = uber_parallax(base, base2, dpdx(base), dpdy(base), dpdx(base2), dpdy(base2), second, world, geometric, tangent);
    let uv = base;
    let uv2 = base2;
    let uv0 = uber_layer_uv(0u, uv, uv2) + shift;
    let uv1 = uber_layer_uv(1u, uv, uv2) + shift;
    let uv2_ = uber_layer_uv(2u, uv, uv2) + shift;
    let uv3 = uber_layer_uv(3u, uv, uv2) + shift;
    let surface = array<vec4<f32>, 4>(
        textureSample(material_textures[record.maps.surface0], linear_repeat, uv0),
        textureSample(material_textures[record.maps.surface1], linear_repeat, uv1),
        textureSample(material_textures[record.maps.surface2], linear_repeat, uv2_),
        textureSample(material_textures[record.maps.surface3], linear_repeat, uv3),
    );
    let colour = array<vec4<f32>, 4>(
        textureSample(material_textures[record.maps.colour0], linear_repeat, uv0),
        textureSample(material_textures[record.maps.colour1], linear_repeat, uv1),
        textureSample(material_textures[record.maps.colour2], linear_repeat, uv2_),
        textureSample(material_textures[record.maps.colour3], linear_repeat, uv3),
    );
    let normal = array<vec4<f32>, 4>(
        textureSample(material_textures[record.maps.normal0], linear_repeat, uv0),
        textureSample(material_textures[record.maps.normal1], linear_repeat, uv1),
        textureSample(material_textures[record.maps.normal2], linear_repeat, uv2_),
        textureSample(material_textures[record.maps.normal3], linear_repeat, uv3),
    );
    let weights = uber_weights(vec4<f32>(surface[0].b, surface[1].b, surface[2].b, surface[3].b), textureSample(material_textures[record.maps.mask], linear_repeat, uv).rgb, second);
    let overlay = textureSample(material_textures[record.maps.overlay], linear_repeat, select(uv2, uv, record.uber.switches.w == 1.0)).rgb;
    var out = t;
    out.puddle = uber_puddle(vec4<f32>(surface[0].b, surface[1].b, surface[2].b, surface[3].b), weights, second);
    var albedo = vec3<f32>(0.0);
    var slope = vec2<f32>(0.0);
    var roughness = 0.0;
    for (var k = 0u; k < 4u; k++) {
        albedo += uber_layer_colour(k, colour[k].rgb, surface[k].a, first, overlay) * weights[k];
        // Each layer's slope scaled by its own bumpiness.
        slope += (normal[k].rg * 2.0 - 1.0) * select(1.0, record.uber.bumpiness[k], record.uber.bumpiness[k] > 0.0) * weights[k];
        roughness += surface[k].g * weights[k];
    }
    out.colour = vec4<f32>(albedo, 1.0);

    out.normal = vec4<f32>(clamp(slope * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0, 1.0);
    out.specular = vec4<f32>(0.0, roughness, 0.0, 1.0);
    return out;
}

// Parallax (bit 15, the `pxm` shaders; traced in their pixel programs):
// the coordinates are marched along the view in the tangent frame over the
// height in the packed map's blue, from the top down in up to fifteen
// even steps (fewer as the view stands up from the surface), stopping at
// the first height above the ray; the shift is the height scale times
// the view's slope (the material's values fourth: bumpiness.x scale,
// .y bias), faded out from 3 to 18 metres away.
fn parallax_uv(uv: vec2<f32>, world: vec3<f32>, normal: vec3<f32>, tangent: vec4<f32>) -> vec2<f32> {
    if !has(15u) || tangent.w == 0.0 {
        return uv;
    }
    let n = normalize(normal);
    let t = normalize(tangent.xyz - n * dot(n, tangent.xyz));
    let b = cross(n, t) * tangent.w;
    let to_eye = frame.eye.xyz - world;
    let fade = 1.0 - clamp((length(to_eye) - 3.0) / 15.0, 0.0, 1.0);
    let v = normalize(to_eye);
    let along = vec3<f32>(dot(v, t), dot(v, b), dot(v, n));
    let steps = floor(15.0 - 14.0 * clamp(abs(along.z), 0.0, 1.0));
    // v grows down the texture, against the bitangent.
    let shift = vec2<f32>(along.x, -along.y) / max(along.z, 0.1) * record.uber.bumpiness.x * fade;
    let dx = dpdx(uv);
    let dy = dpdy(uv);
    var height = 1.0;
    var at = uv;
    for (var k = 0; k < 15; k++) {
        if f32(k) >= steps || fade <= 0.0 {
            break;
        }
        if textureSampleGrad(material_textures[record.maps.packed], linear_repeat, at, dx, dy).b >= height {
            break;
        }
        height -= 1.0 / steps;
        at -= shift / steps;
    }
    // The bias as further depth along the view (the trace leaves its
    // exact use open).
    return at - shift * record.uber.bumpiness.y;
}

// A two-layer material's second layer's share (traced in standard_2lyr's
// programs): the second colour stream's red, hardened by the softness
// (1 / softness², toward a step), scaled by the intensity (at most 3) and
// offset (bit 14; the material's values third: uv_set = softness,
// intensity, offset). Without bit 14 the red as it is.
// Whether a two-layer material's second layer's material map is bound
// (in the third surface map's slot, `look::LAYER_MATERIAL_SLOT`): the
// blend's row's fourth value is 1 (bits are all taken).
fn layer_has_material() -> bool {
    return !has(11u) && !has(31u) && record.uber.uv_set.w == 1.0;
}

fn layer_share(red: f32) -> f32 {
    if !has(14u) {
        return red;
    }
    let softness = record.uber.uv_set.x;
    let k = 1.0 / max(softness * softness, 0.001);
    let hardened = clamp(red / max(0.01, k + (1.0 - k) * red), 0.0, 1.0);
    return clamp(hardened * min(record.uber.uv_set.y, 3.0) + record.uber.uv_set.z, 0.0, 1.0);
}

// A two-layer decal's coverage and colour share, as
// `standard_2lyr_retroreflection_decal_blend`'s program forms them (the
// evaluator's feed 52, read): the second layer's weight B is its alpha
// times the hardened share; the alpha is the first layer's where the
// second is clear, the second's times B where the first is clear, else
// the two mixed by B; the colours mix by B, the second layer alone where
// the first is clear. Returns (alpha, colour share).
fn decal_layers(first_alpha: f32, second_alpha: f32, share: f32) -> vec2<f32> {
    let weight = second_alpha * share;
    if second_alpha == 0.0 {
        return vec2<f32>(first_alpha, weight);
    }
    if first_alpha < 0.025 {
        return vec2<f32>(second_alpha * weight, 1.0);
    }
    return vec2<f32>(mix(first_alpha, second_alpha, weight), weight);
}

// A dirt shader's dirt (bit 12; `look::with_dirt`; the material's values
// where a four-layer material's are: transform_a = bias xy, factor,
// colour intensity; transform_b.xyz = roughness, overlay, threshold).
// What it gives: the dirt's colour (rgb) and how much shows (a).
fn dirt_cover(uv2: vec2<f32>, vertex_alpha: f32) -> vec4<f32> {
    if !has(12u) {
        return vec4<f32>(0.0);
    }
    // A two-layer material's grime: its own scale against the layer's
    // (`look::LAYERED_DIRT_SCALE_ROW`, z 1 where stated).
    var at = uv2;
    if has(1u) && !has(18u) && record.uber.overlay_mode.z == 1.0 {
        let r = record.uber.overlay_mode.xy;
        at = vec2<f32>(r.x * uv2.x, 1.0 - r.y * (1.0 - uv2.y));
    }
    let d = textureSample(material_textures[record.maps.dirt], linear_repeat, at + record.uber.transform_a.xy);
    let level = record.uber.transform_a.z;
    let m = d.a * vertex_alpha;
    var amount = m * level;
    if record.uber.transform_b.z != 0.0 {
        amount = clamp(m - 1.0 + level, 0.0, 1.0);
    }
    return vec4<f32>(d.rgb, amount);
}

fn dirt_colour(albedo: vec3<f32>, dirt: vec4<f32>) -> vec3<f32> {
    if !has(12u) {
        return albedo;
    }
    let w = clamp(record.uber.transform_a.w * dirt.a, 0.0, 1.0);
    var toward = dirt.rgb;
    if record.uber.transform_b.y != 0.0 {
        let base = mix(albedo, vec3<f32>(luminance(albedo)), w);
        toward = select(1.0 - 2.0 * (1.0 - toward) * (1.0 - base), 2.0 * toward * base, toward < vec3<f32>(0.5));
    }
    return mix(albedo, toward, w);
}

fn dirt_roughness(dirt: vec4<f32>) -> f32 {
    return select(0.0, record.uber.transform_b.x * dirt.a, has(12u));
}

// The cut a texture's alpha makes: hair and decals keep their soft
// edges for the blended pass; the rest is cut at 0.19 (or half for a
// material whose alpha is hard).
// Whether a cut-out surface's pixel is cut away (the title's alpha test,
// traced in its programs): `hardalphablend` (values.w) eases the colour's
// alpha toward a hard step at one half, less so where the texture is read
// at a coarser level, and the pixel goes where an interleaved gradient
// noise stands above that alpha (screen-door coverage for a soft cut, a
// clean edge for a hard one; the title moves the noise each frame, here
// it stays). Hair is cut at one half; parts without bit 13 (shaders that
// are not cut-outs) are not cut.
fn cut_away(f: u32, alpha: f32, uv: vec2<f32>, pixel: vec2<f32>) -> bool {
    if !has(13u) {
        return false;
    }
    if f == HAIR {
        return alpha < 0.5;
    }
    var a = alpha;
    let hard = part.values.w;
    if hard > 0.0 {
        let texels = uv * vec2<f32>(textureDimensions(material_textures[record.maps.colour]));
        let dx = dpdx(texels);
        let dy = dpdy(texels);
        let level = max(0.5 * log2(max(max(dot(dx, dx), dot(dy, dy)), 1e-8)), 0.0);
        let t = hard * clamp(1.0 - level, 0.0, 1.0);
        let width = max(1.0 - t, 1e-3);
        a = mix(a, clamp((a - (0.5 - width)) / (2.0 * width), 0.0, 1.0), t);
    }
    let noise = fract(52.98292 * fract(0.0671106 * pixel.x + 0.0058372 * pixel.y));
    return noise > a;
}

// A garment's colour through its tint palette (read from the title's
// character program): the colour texture's green is the column, the
// part's rows (`more.yzw`, -1 none) the rows; the second row's texel is
// blended in by the texture's red, the third's by its blue. Point
// samples (whole texels), linear colour.
fn palette_texel(column: f32, row: f32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(material_textures[record.maps.palette]));
    let x = clamp(i32(column * f32(size.x)), 0, size.x - 1);
    let y = clamp(i32(row), 0, size.y - 1);
    return textureLoad(material_textures[record.maps.palette], vec2<i32>(x, y), 0).rgb;
}

fn garment_palette(coordinates: vec3<f32>) -> vec3<f32> {
    let rows = part.more.yzw;
    var c = palette_texel(coordinates.g, rows.x);
    if rows.y >= 0.0 && rows.y != rows.x {
        c = mix(c, palette_texel(coordinates.g, rows.y), coordinates.r);
    }
    if rows.z >= 0.0 {
        c = mix(c, palette_texel(coordinates.g, rows.z), coordinates.b);
    }
    return c;
}

// A decal's alpha before its opacity: the colour's alpha times the
// vertices', or for a height-blended decal (bit 16, `look::HeightBlend`)
// the colour's alpha times the share its height wins against the
// vertices' alpha (traced in `standard_decal_hbb`'s pixel program): the
// height (the mask's slot, its channels weighed by `threshold`) between
// the least and the most height (`contrast.xy`), and the two sides raised
// to a power the softness gives (`contrast.z`).
fn decal_alpha(colour_alpha: f32, vertex_alpha: f32, uv: vec2<f32>, uv2: vec2<f32>) -> f32 {
    if !has(16u) {
        return colour_alpha * vertex_alpha;
    }
    let r = record.uber.contrast;
    let raw = dot(textureSample(material_textures[record.maps.mask], linear_repeat, select(uv2, uv, r.w == 1.0)), record.uber.threshold);
    let h = clamp((raw - r.x) / max(r.y - r.x, 1e-4), 0.0, 0.9999);
    let k = 1.0 + 19.0 * r.z;
    let sides = vec2<f32>(h * vertex_alpha, (1.0 - h) * (1.0 - vertex_alpha));
    let w = pow(sides / max(max(sides.x, sides.y), 1e-4), vec2<f32>(k));
    return colour_alpha * w.x / max(w.x + w.y, 1e-6);
}

// A lettering decal's coverage (`look::lettering`), its font atlas's
// red a distance field (in the second layer's normal slot; `masks.x`
// says it is there: a decal has no layers). The near level (traced in
// `standard_decal_blend_text`'s pixel program, the evaluator's feed 48)
// covers wholly where the field reaches its threshold (`masks.z`), a hard
// test, the threshold lowered by up to `masks.w` as the eye goes from 15
// to 25 m off and beyond, so a far glyph is about a texel and a half
// bolder. The far level (`distance_map`, standard-variants note 4)
// smooths the edge at 0.5 over twenty times the coordinates' largest
// step across a pixel. Any other part is covered whole.
fn lettering_coverage(f: u32, uv: vec2<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>, world: vec3<f32>) -> f32 {
    if f != DECAL || record.uber.masks.x <= 0.0 {
        return 1.0;
    }
    let distance = textureSampleLevel(material_textures[record.maps.normal1], linear_clamp, uv, 0.0).r;
    if record.uber.masks.y > 0.0 {
        let step = max(max(abs(duv_dx.x), abs(duv_dx.y)), max(abs(duv_dy.x), abs(duv_dy.y)));
        let width = max(10.0 * step, 1e-4);
        return smoothstep(0.5 - width, 0.5 + width, distance);
    }
    let far = length(frame.eye.xyz - world);
    let bolder = min(1.0, smoothstep(15.0, 25.0, far) * 0.01 * far * saturate(0.01 * far));
    let threshold = max(0.02, record.uber.masks.z - min(record.uber.masks.w, bolder));
    return select(0.0, 1.0, distance >= threshold);
}

// Whether a decal is lettering (`look::lettering`): its coverage is its
// field's alone, neither its colour's alpha nor its vertices'.
fn is_lettering(f: u32) -> bool {
    return f == DECAL && record.uber.masks.x > 0.0;
}

// Whether a lettering decal takes its colour from the tint palette alone
// (`distance_map`, the far level: `masks.y`).
fn lettering_from_palette(f: u32) -> bool {
    return f == DECAL && record.uber.masks.x > 0.0 && record.uber.masks.y > 0.0;
}

// A two-layer material's layers mixed by the second layer's share, each
// tinted first where the material tints them (bit 17, `look::layer_tints`,
// traced in `standard_2lyr`'s programs): times one and its palette colour
// mixed by its tint (`softness.xy`), the colour the palette's row gives
// by the first colour stream's blue (`by_first`), or (`softness.zw` 2)
// the next row's by the second stream's alpha (`by_second`; both looked
// up at the vertices, `Varyings::palette_first`). With masks (bit 21)
// each tint is masked by its layer's material map's alpha
// (`layer_tint_amounts`).
fn layer_mix(first: vec3<f32>, second: vec3<f32>, share: f32, by_first: vec3<f32>, by_second: vec3<f32>, uv: vec2<f32>, uv2: vec2<f32>) -> vec3<f32> {
    if !has(17u) {
        return mix(first, second, share);
    }
    let tints = vec4<f32>(layer_tint_amounts(record.uber.softness.xy, uv, uv2), record.uber.softness.zw);
    let t0 = select(by_first, by_second, tints.z >= 1.1);
    let t1 = select(by_first, by_second, tints.w >= 1.1);
    return mix(first * mix(vec3<f32>(1.0), t0, tints.x), second * mix(vec3<f32>(1.0), t1, tints.y), share);
}

// An emissive material's glow colour (bit 18, `look::emissive_colour`:
// its `emissivecolormultiplier`), white for others.
fn emissive_colour() -> vec3<f32> {
    return select(vec3<f32>(1.0), record.uber.overlay_mode.xyz, has(18u));
}

// A material's microdetail (bit 19, `look::detail_values`, traced in
// `standard`'s deferred program): a layer of the detail atlas read by the
// coordinates turned and scaled, times the object's scale. Its red and
// green bend the normal map's xy (n (1 - n.e / 2) + e), its blue around
// one half brightens or darkens the colour and moves the roughness down
// or up, all by the mask. The values: `overlay_intensity` the intensity,
// the scale xy, the mask (below 0: the packed map's red);
// `overlay_amount` the layer (below 0: picked by the packed map's green
// from 2-bit fields of `tint_mode.yzw`), the rotation in degrees, the
// colour's amount, the roughness's amount down; `tint_mode.x` its amount
// up; `tint_scale.x` the anti-tiling switch (`detail_texel`).
fn with_detail(t: Sampled, uv: vec2<f32>, scale: f32) -> Sampled {
    let a = record.uber.overlay_intensity;
    let b = record.uber.overlay_amount;
    let c = record.uber.tint_mode;
    let mask = select(a.w, t.packed.r, a.w < 0.0);
    var layer = b.x;
    if b.x < 0.0 {
        let shift = min(u32(t.packed.g * 16.0), 15u) * 2u;
        let fields = (vec3<u32>(bitcast<u32>(c.y), bitcast<u32>(c.z), bitcast<u32>(c.w)) >> vec3<u32>(shift)) & vec3<u32>(3u);
        layer = f32(fields.x | (fields.y << 2u) | (fields.z << 4u));
    }
    let turn = fract(b.y / 360.0) * 6.2831853;
    let turned = vec2<f32>(cos(turn) * uv.x - sin(turn) * uv.y, sin(turn) * uv.x + cos(turn) * uv.y);
    let d = detail_texel(turned * a.yz * scale, i32(round(layer)), record.uber.tint_scale.x != 0.0);
    let e = (d.xy * 2.0 - 1.0) * a.x * mask;
    let z = clamp(0.5 + (d.z - 0.5) * mask, 0.0, 1.0);
    var out = t;
    let n = t.normal.xy * 2.0 - 1.0;
    out.normal = vec4<f32>((n * (1.0 - dot(n, e) * 0.5) + e) * 0.5 + 0.5, t.normal.zw);
    out.colour = vec4<f32>(t.colour.rgb * (1.0 + b.z * (2.0 * z - 1.0)), t.colour.a);
    let rough = t.specular.g + b.w * clamp(1.0 - 2.0 * z, 0.0, 1.0) + 0.5 * c.x * clamp(2.0 * z - 1.0, 0.0, 1.0);
    out.specular = vec4<f32>(t.specular.r, clamp(rough, 0.0, 1.0), t.specular.ba);
    return out;
}

// A texel of the detail atlas's layer `layer` at `uv`; against tiling
// (traced in `standard`'s program) read twice, at offsets that a noise
// at a fiftieth of the coordinates steps through (eight steps: the sine
// of each step's number times 0.477), blended by where between the steps
// the noise is, eased by the two texels' difference. The title's noise is
// a global texture in none of the texture databases; the scene's value
// noise stands in.
fn detail_texel(uv: vec2<f32>, layer: i32, against_tiling: bool) -> vec3<f32> {
    if !against_tiling {
        return textureSample(t_atlas, linear_repeat, uv, layer).rgb;
    }
    let gx = dpdx(uv);
    let gy = dpdy(uv);
    let k = value_noise(uv * 0.02) * 8.0;
    let step = floor(k);
    let first = sin(6.2831853 * fract(0.47746 * step));
    let second = sin(6.2831853 * fract(0.47746 * (step + 1.0)));
    let a = textureSampleGrad(t_atlas, linear_repeat, uv + first, layer, gx, gy).rgb;
    let b = textureSampleGrad(t_atlas, linear_repeat, uv + second, layer, gx, gy).rgb;
    let t = clamp(fract(k) - 0.1 * (dot(a, vec3<f32>(1.0)) - dot(b, vec3<f32>(1.0))), 0.0, 1.0);
    return mix(a, b, t);
}


// A blending decal's normal where its normal is written at another
// opacity than its colour (bit 20, `look::decal_targets`: each target a
// scale times the alpha `a` to a power, `tint_amount.xy` the normal's):
// drawn in one pass at the colour's opacity, its normal is drawn back
// toward the surface's by the normal's share of it. (The roughness's,
// `tint_amount.zw`, would blend against the surface's roughness, which a
// pass drawn over it does not know.)
fn decal_target_normal(n: vec3<f32>, geometric: vec3<f32>, a: f32) -> vec3<f32> {
    let p = max(a, 1e-4);
    let colour = part.more.y * pow(p, part.more.z);
    let normal = record.uber.tint_amount.x * pow(p, record.uber.tint_amount.y);
    return normalize(mix(geometric, n, clamp(normal / max(colour, 1e-4), 0.0, 1.0)));
}

// The two layers' tint amounts masked by their material maps' alpha (bit
// 21, `look::LayerMasks`): times one less `mask_switches.z` of what the
// alpha lacks of one.
fn layer_tint_amounts(amounts: vec2<f32>, uv: vec2<f32>, uv2: vec2<f32>) -> vec2<f32> {
    if !has(21u) {
        return amounts;
    }
    let alpha = vec2<f32>(textureSample(material_textures[record.maps.surface0], linear_repeat, uv).a, textureSample(material_textures[record.maps.surface1], linear_repeat, uv2).a);
    return amounts * (1.0 - record.uber.mask_switches.z * (1.0 - alpha));
}

// The second layer's share before its hardening (`layer_share`): the
// second colour stream's red, times one and the blend mask's channels
// weighed (`masks`; inverted, read by the first set or the second, as
// `mask_switches` says) where the material has the mask (bit 21).
fn layer_input(red: f32, uv: vec2<f32>, uv2: vec2<f32>) -> f32 {
    if !has(21u) || record.uber.mask_switches.w == 0.0 {
        return red;
    }
    let m = dot(textureSample(material_textures[record.maps.mask], linear_repeat, select(uv2, uv, record.uber.mask_switches.y == 1.0)), record.uber.masks);
    return clamp(red * (1.0 + select(m, 1.0 - m, record.uber.mask_switches.x != 0.0)), 0.0, 1.0);
}

// A standard-like material's tint (bit 22, `look::standard_surface`,
// traced in `standard`'s program): one moved toward the palette's colour
// and then toward the tint colour, by amounts the packed map's alpha
// gives: m = 1 - (1 - alpha) mask, the palette's share m hardened toward
// smoothstep(2m) by the hardening, the colour's share the hardening times
// smoothstep(2 (1/2 - (1 - alpha) mask)). Others take the palette's colour
// outright.
fn surface_tint(palette: vec3<f32>, packed_alpha: f32) -> vec3<f32> {
    if !has(22u) {
        return palette;
    }
    let lack = (1.0 - packed_alpha) * record.uber.surface_tint.w;
    let m = 1.0 - lack;
    let hardening = record.uber.surface_terms.x;
    let a = m + hardening * (smoothstep(0.0, 1.0, clamp(2.0 * m, 0.0, 1.0)) - m);
    let b = hardening * smoothstep(0.0, 1.0, clamp((0.5 - lack) * 2.0, 0.0, 1.0));
    return mix(mix(vec3<f32>(1.0), palette, a), to_linear(record.uber.surface_tint.rgb), b);
}

// A standard-like material's roughness (bit 22): raised at grazing angles
// by the grazing roughening (times one and it times (1 - n.v)^10), then
// by an antialiasing term from how fast the normal turns across the pixel
// (the square root of at most 0.18 of the antialiasing over 2 pi times
// the normal's variance).
fn surface_roughness(roughness: f32, n: vec3<f32>, v: vec3<f32>) -> f32 {
    let variance = dot(dpdx(n), dpdx(n)) + dot(dpdy(n), dpdy(n));
    if !has(22u) {
        return roughness;
    }
    let grazing = roughness * (1.0 + record.uber.surface_terms.z * pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 10.0));
    return grazing + sqrt(min(0.18, record.uber.surface_terms.y * 0.15915494 * variance));
}

// The four layers' parallax (bit 23, the `pxm` and `spx` shaders; traced
// in their deferred programs, the evaluator's feed 37): the weights at the
// coordinates as they are pick the dominant layer d, and its coordinates
// (after its transform) are marched over its height (its surface map's
// blue) along the view in the tangent frame, from a start moved by its
// height bias (`mask_switches`), until the height is reached. The reach is
// small: its depth (`masks`) times 0.02 times its weight and the cube of
// the largest weight, faded out from 3 to 18 metres; the steps fall from
// eight to one with the distance and the slant. The shift is in the
// layers' own coordinates, the same for all four. Not read: the world map
// and the third colour stream that cut it further.
const UBER_PARALLAX_SCALE: f32 = 0.02;
const UBER_PARALLAX_STEPS: vec2<f32> = vec2<f32>(8.0, 7.0);
fn uber_parallax(uv: vec2<f32>, uv2: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, dx2: vec2<f32>, dy2: vec2<f32>, second: vec4<f32>, world: vec3<f32>, normal: vec3<f32>, tangent: vec4<f32>) -> vec2<f32> {
    if !has(23u) || tangent.w == 0.0 {
        return vec2<f32>(0.0);
    }
    let to_eye = frame.eye.xyz - world;
    let far = clamp((length(to_eye) - 3.0) / 15.0, 0.0, 1.0);
    if far >= 1.0 {
        return vec2<f32>(0.0);
    }
    var heights = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        heights[k] = uber_height(k, uber_layer_uv(k, uv, uv2), vec2<f32>(0.0), vec2<f32>(0.0), false);
    }
    let w = uber_weights(heights, textureSampleLevel(material_textures[record.maps.mask], linear_repeat, uv, 0.0).rgb, second);
    var d = 0u;
    for (var k = 1u; k < 4u; k++) {
        if w[k] > w[d] {
            d = k;
        }
    }
    let n = normalize(normal);
    let t = normalize(tangent.xyz - n * dot(n, tangent.xyz));
    let b = cross(n, t) * tangent.w;
    let v = normalize(to_eye);
    let along = vec3<f32>(dot(v, t), dot(v, b), dot(v, n));
    let slant = clamp(0.2 * (1.0 - abs(along.z)) + 0.8 * far, 0.0, 1.0);
    let steps = max(1.0, floor(UBER_PARALLAX_STEPS.x - UBER_PARALLAX_STEPS.y * slant));
    let reach = record.uber.masks[d] * UBER_PARALLAX_SCALE * w[d] * clamp(w[d] * w[d] * w[d], 0.0, 1.0) * (1.0 - far);
    let shift = vec2<f32>(along.x, -along.y) / max(along.z, 0.5) * reach;
    // The layer's gradients through its (affine) transform.
    let here = uber_layer_uv(d, uv, uv2);
    let gx = uber_layer_uv(d, uv + dx, uv2 + dx2) - here;
    let gy = uber_layer_uv(d, uv + dy, uv2 + dy2) - here;
    var height = 1.0;
    var at = shift * record.uber.mask_switches[d];
    for (var k = 0; k < 8; k++) {
        if f32(k) >= steps {
            break;
        }
        if uber_height(d, here + at, gx, gy, true) >= height {
            break;
        }
        height -= 1.0 / steps;
        at -= shift / steps;
    }
    return at;
}

// Layer `k`'s height (its surface map's blue) at `uv`, by the gradients
// given where `grad`.
fn uber_height(k: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, grad: bool) -> f32 {
    var texel = vec4<f32>(0.0);
    switch k {
        case 0u: { texel = select(textureSampleLevel(material_textures[record.maps.surface0], linear_repeat, uv, 0.0), textureSampleGrad(material_textures[record.maps.surface0], linear_repeat, uv, dx, dy), grad); }
        case 1u: { texel = select(textureSampleLevel(material_textures[record.maps.surface1], linear_repeat, uv, 0.0), textureSampleGrad(material_textures[record.maps.surface1], linear_repeat, uv, dx, dy), grad); }
        case 2u: { texel = select(textureSampleLevel(material_textures[record.maps.surface2], linear_repeat, uv, 0.0), textureSampleGrad(material_textures[record.maps.surface2], linear_repeat, uv, dx, dy), grad); }
        default: { texel = select(textureSampleLevel(material_textures[record.maps.surface3], linear_repeat, uv, 0.0), textureSampleGrad(material_textures[record.maps.surface3], linear_repeat, uv, dx, dy), grad); }
    }
    return texel.b;
}

// The four layers' weights (`uber_sample`): the mask's, toward the second
// colour stream's by its alpha, sharpened by the layers' heights.
fn uber_weights(heights: vec4<f32>, m: vec3<f32>, second: vec4<f32>) -> vec4<f32> {
    let from_mask = vec4<f32>(m, clamp(1.0 - m.r - m.g - m.b, 0.0, 1.0));
    let c = second.rgb;
    let from_vertices = vec4<f32>(c, clamp(1.0 - c.r - c.g - c.b, 0.0, 1.0));
    let mask = mix(from_mask, from_vertices, second.a);
    var sharpened = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        sharpened[k] = clamp(max(0.01, (heights[k] - record.uber.threshold[k]) * record.uber.contrast[k]) * mask[k], 0.0, 1.0);
    }
    let most = max(max(max(sharpened.x, sharpened.y), max(sharpened.z, sharpened.w)), 1e-4);
    var weights = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let power = 20.0 - 19.0 * clamp((record.uber.softness[k] - 0.2) * 1.7544, 0.0, 1.0);
        weights[k] = max(pow(sharpened[k] / most, power) - 0.001, 0.0);
    }
    return weights / max(dot(weights, vec4<f32>(1.0)), 1e-4);
}

// A four-layer material's puddle depth (traced in its resolve and pixel
// program): one less the second colour stream's red, times the layers'
// heights against their depth and offset (`surface_tint`, `surface_terms`
// here: the uber rows the standard-like surface does not use), weighed.
fn uber_puddle(heights: vec4<f32>, weights: vec4<f32>, second: vec4<f32>) -> f32 {
    let each = 0.8 * record.uber.surface_tint * weights * (heights + record.uber.surface_terms - 1.0);
    return (1.0 - second.r) * dot(each, vec4<f32>(1.0));
}

// A standard-like material's porosity (bit 22, traced in `standard`'s
// program, where it is written for the lighting): the translucency
// (`part.more.w`) and what the packed map's alpha lacks of one past the
// tint's mask. 0 for others.
fn surface_porosity(packed_alpha: f32) -> f32 {
    if !has(22u) {
        return 0.0;
    }
    return clamp(part.more.w + clamp((1.0 - packed_alpha) - record.uber.surface_tint.w, 0.0, 1.0), 0.0, 1.0);
}

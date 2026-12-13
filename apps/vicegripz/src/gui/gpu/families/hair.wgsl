// ---- Hair: strands lit along their direction ----
//
// The grown strands (`hair.rs`, `facing_ribbons`) and the hair cards, lit
// as fibres rather than as a surface: what a strand reflects depends on
// its direction (`t`), not on a normal. A port of the title's hair
// lighting (`TL_PS_PBR_MATERIAL_HAIR`, read in its translation), a fibre
// model of the paths through the strand:
//
// - R, reflected off the cuticle: white, shifted toward the root;
// - TT, through the fibre and out the far side: coloured by the
//   absorption along its path, bright with the light behind;
// - TRT, in, reflected off the far wall and out again: coloured twice
//   over, shifted toward the tip (the tinted second highlight);
// - the rest (TRRT and on), spread evenly about the strand.
//
// Each path is its longitudinal lobe times its azimuthal lobe times its
// absorption `A`: with `f` the Fresnel term and `T` the transmittance of
// one crossing, TT `(1 - f)^2 T`, TRT `(1 - f)^2 f T^2`, the rest
// `(1 - f)^2 f^2 T^3 / (1 - f T)`. Everything but the absorption's sums
// is read from the title's own tables, kept in the dump and uploaded as
// they are (`gpu/hair_tables.rs`): the longitudinal lobes by the light's
// and the eye's angles to the strand and the roughness, read at three
// widths; the azimuthal by the eye's angle, the azimuth and the offset
// across the fibre, in two stacked tables (the strands' own spread and a
// wider one); the fibre's Fresnel term and path by the eye's angle; the
// scattering's colour per channel. The light that has gone through other
// strands first is the title's series: once (`k A_TT` times the lobes
// read wider) and twice (`(k A_TT)^2` times lobes spread evenly about
// the strand). Joined to `scene.wgsl` (`device::SCENE_WGSL`), whose
// bindings and helpers it uses.

// The title's tables (`gpu/hair_tables.rs`).
@group(0) @binding(12) var hair_longitudinal: texture_3d<f32>;
@group(0) @binding(13) var hair_azimuthal: texture_3d<f32>;
@group(0) @binding(14) var hair_surface: texture_2d<f32>;
@group(0) @binding(15) var hair_scattering: texture_3d<f32>;

// The strand's material, per strand type, from its style's row of the
// title's property atlas (the evaluator's feed 68, A2), carried by its
// resolve into the G-buffer its hair lighting reads; the channels are
// named as the title's material database names what bakes them (feed
// 72, `vg_content::groom::library`):
// - R, the roughness (beta): the lobes' width (the tables' third
//   coordinate), the light through other strands read at
//   `0.25 + 0.5 beta` and that step again (`hair_bsdf`);
// - G, the binormal roughness: enters as `0.5 + 0.4 G`, the scattering
//   table's second coordinate and the share of the light through a
//   strand passed on (`hair_pass_on`);
// - B, the translucency: a weight of the light coming round the strand
//   whatever the light's direction, faded with the distance from the eye
//   (`hair_round_light`; only where the record's +80 bit 10 is set, as
//   it is on the captured player's hair).
// Where the style's rows resolve (`hair_rows`) they are read; elsewhere
// (face hair, fur, a style the library does not name) each is the value
// most of the captured frame's rows hold (inferred stand-ins). The title
// scales R by `1 - 0.7 a`, `a` a per-character amount (wetness-like,
// inferred) read through tables not ported: 0 here, dry.
const STAND_IN_PROPERTIES: vec3<f32> = vec3<f32>(0.5, 0.9, 1.0);
// B's fade with the distance from the eye: `sat(1.1111112 - 222.22223 k
// d)`, `d` the view depth and `k` the frame's `tan` of half the vertical
// field of view (its constant at +4, 0.444391 in the captured frame, one
// over the projection's 2.25027) times a view constant at +344, 1/2048:
// a fade by the strand's size on the screen, nothing within about 2.3 m
// at that view, gone by 23 m.
const HAIR_FADE_NEAR: f32 = 1.1111112;
const HAIR_FADE_SLOPE: f32 = 222.22223;
const HAIR_FADE_SCALE: f32 = 1.0 / 2048.0;
// The title's absorption of a strand of colour `c`: `0.04785 log2(c)^2`
// per unit of path (`T = 2^(-sigma path)`; the program's logarithm and
// exponential are base two, with no factor of `ln 2` beside them).
const HAIR_ABSORPTION: f32 = 0.04785012;
// The rows of the two stacked azimuthal tables: `c` (the azimuth's
// cosine as `cos * 0.5 + 0.5`) read at `AZIMUTH_ROWS c`, and at
// `AZIMUTH_UPPER + AZIMUTH_ROWS c` for the wider table.
const AZIMUTH_ROWS: f32 = 0.48412699;
const AZIMUTH_UPPER: f32 = 0.515873;
// The offsets across the fibre the strands are averaged over (they are
// thinner than a pixel, where the title knows each pixel's offset):
// Gauss-Legendre's four points on [-1, 1] (each taken on both sides),
// and their weights (summing to 1 over the four).
const HAIR_OFFSETS: vec2<f32> = vec2<f32>(0.33998104, 0.86113631);
const HAIR_OFFSET_WEIGHTS: vec2<f32> = vec2<f32>(0.32607258, 0.17392742);

// The fourth of a strand's tangent: the vertex program keeps a grown
// strand's direction there (`vs_main`).
const STRAND_MARK: f32 = 2.0;

struct HairLit {
    direct: vec3<f32>,
    ambient: vec3<f32>,
}

// What a strand does with the light whatever the light's direction (the
// title works these out once a pixel): the eye's angle to it, the
// paths' absorption and the scattering's colour.
struct HairView {
    sin_r: f32,
    // The azimuthal table's first coordinate, `|sin|^3` of the eye's angle.
    azimuth_x: f32,
    fresnel: f32,
    tt: vec3<f32>,
    trt: vec3<f32>,
    rest: vec3<f32>,
    scattering: vec3<f32>,
    // The roughness (property R) and the share passed on (from G).
    roughness: f32,
    pass_on: f32,
    // The translucency (property B) faded with the distance
    // (`hair_round_light`).
    round: f32,
}

// The strand of direction `t`, colour `colour` and material `properties`
// (`hair_properties`) seen from `v`: the Fresnel term and the path
// through the fibre from the surface table at the squared sine of the
// eye's angle, each path's absorption from them, and the scattering's
// colour per channel at the colour, the share passed on and the
// roughness.
fn hair_view(t: vec3<f32>, v: vec3<f32>, colour: vec3<f32>, properties: vec3<f32>) -> HairView {
    var out: HairView;
    out.sin_r = clamp(dot(v, t), -1.0, 1.0);
    let sin2 = out.sin_r * out.sin_r;
    out.azimuth_x = sin2 * abs(out.sin_r);
    let surface = textureSampleLevel(hair_surface, linear_clamp, vec2<f32>(sin2, 0.5), 0.0);
    let fresnel = surface.x;
    out.fresnel = fresnel;
    let darkness = log2(max(colour, vec3<f32>(1e-7)));
    let through = exp2(-HAIR_ABSORPTION * darkness * darkness * surface.w);
    let entry = (1.0 - fresnel) * (1.0 - fresnel);
    out.tt = entry * through;
    out.trt = entry * fresnel * through * through;
    out.rest = entry * fresnel * fresnel * through * through * through / max(vec3<f32>(1.0) - fresnel * through, vec3<f32>(1e-4));
    out.roughness = properties.x;
    out.pass_on = hair_pass_on(properties.y);
    out.scattering = vec3<f32>(
        textureSampleLevel(hair_scattering, linear_clamp, vec3<f32>(colour.r, out.pass_on, out.roughness), 0.0).x,
        textureSampleLevel(hair_scattering, linear_clamp, vec3<f32>(colour.g, out.pass_on, out.roughness), 0.0).x,
        textureSampleLevel(hair_scattering, linear_clamp, vec3<f32>(colour.b, out.pass_on, out.roughness), 0.0).x,
    );
    return out;
}

// The translucency (property B) as the lighting weighs it at `world`:
// faded out with the strand's view depth over the field of view's
// `tan`, as the title fades it (`HAIR_FADE_SCALE`).
fn hair_round_light(world: vec3<f32>, translucency: f32) -> f32 {
    let c = frame.clip;
    let depth = abs(c[0][3] * world.x + c[1][3] * world.y + c[2][3] * world.z + c[3][3]);
    let tan_half = 1.0 / max(length(vec3<f32>(c[0][1], c[1][1], c[2][1])), 1e-6);
    return translucency * clamp(HAIR_FADE_NEAR - HAIR_FADE_SLOPE * HAIR_FADE_SCALE * tan_half * depth, 0.0, 1.0);
}

// The share of the light through one strand passed on, from the binormal
// roughness (property G).
fn hair_pass_on(binormal_roughness: f32) -> f32 {
    return 0.5 + 0.4 * binormal_roughness;
}

// ---- A grown style's rows ----
//
// Where the title's library names a style's sets, its colour row and its
// property row ride in its material's packed slot (`assembled/hair.rs`,
// `rows_texture`): sixteen texels from root to tip, eight rows, the
// colour row's four bands (sRGB, as the title's colour atlas holds them)
// then the property row's (linear), a band per strand type. A strand's
// type is its second colour stream's red byte, which the visibility
// buffer keeps (`strand_texel`).
const HAIR_ROWS_SLOT: u32 = 6u;
const HAIR_ROW_SAMPLES: f32 = 16.0;
const HAIR_ROWS: f32 = 8.0;
const HAIR_BANDS: u32 = 4u;

// Whether the fragment is of a grown strand whose style has its rows (a
// hair card's material may bind the packed slot for itself).
fn hair_rows(in: Varyings) -> bool {
    return has(HAIR_ROWS_SLOT) && grown_strand(in.tangent);
}

// The strand's type: its band of each row.
fn hair_band(in: Varyings) -> u32 {
    return u32(round(in.second.r * 255.0)) & (HAIR_BANDS - 1u);
}

// The rows texture's row `row` at the strand's share along (filtered
// between the sixteen samples, as an atlas row is read).
fn hair_row(in: Varyings, row: u32) -> vec4<f32> {
    let along = clamp(in.uv.y, 0.0, 1.0) * (HAIR_ROW_SAMPLES - 1.0) + 0.5;
    let at = vec2<f32>(along / HAIR_ROW_SAMPLES, (f32(row) + 0.5) / HAIR_ROWS);
    return textureSampleLevel(material_textures[record.maps.packed], linear_clamp, at, 0.0);
}

// The strand's material (roughness, binormal roughness, translucency):
// its property row's band where the style has its rows, else the
// stand-ins.
fn hair_properties(in: Varyings) -> vec3<f32> {
    if !hair_rows(in) {
        return STAND_IN_PROPERTIES;
    }
    return hair_row(in, HAIR_BANDS + hair_band(in)).rgb;
}

// The azimuthal lobes (R, TT, TRT) of the strands' own spread and of the
// wider one, averaged over the offsets across the fibre.
struct HairAzimuth {
    own: vec4<f32>,
    wide: vec4<f32>,
}

fn hair_azimuth(azimuth_x: f32, cos_phi: f32) -> HairAzimuth {
    let c = clamp(cos_phi * 0.5 + 0.5, 0.0, 1.0);
    var out: HairAzimuth;
    out.own = vec4<f32>(0.0);
    out.wide = vec4<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        let h = HAIR_OFFSETS[k / 2] * select(1.0, -1.0, k % 2 == 1);
        let across = h * 0.5 + 0.5;
        let weight = HAIR_OFFSET_WEIGHTS[k / 2];
        out.own += weight * textureSampleLevel(hair_azimuthal, linear_clamp, vec3<f32>(azimuth_x, AZIMUTH_ROWS * c, across), 0.0);
        out.wide += weight * textureSampleLevel(hair_azimuthal, linear_clamp, vec3<f32>(azimuth_x, AZIMUTH_UPPER + AZIMUTH_ROWS * c, across), 0.0);
    }
    return out;
}

// The title's weight on a strand's lobes for a light toward `l` at the
// azimuth of cosine `cos_phi`: by how much the strand's side faces the
// light (`n` its normal toward the eye, averaged over the fibre's
// round, the offsets on both sides) and how much comes round it whatever
// the light's direction (`round`, property B faded): `((1 - round) lit
// sat(1 + c) + round) (1.5 - 0.5 round)`, the title's, with `c` (a
// normalised product of the light-and-tangent family, not read) taken
// as the azimuth's cosine.
fn hair_facing(t: vec3<f32>, n: vec3<f32>, l: vec3<f32>, cos_phi: f32, round: f32) -> f32 {
    let side = normalize(cross(t, n) + vec3<f32>(0.0, 0.0, 1e-6));
    let front = cross(side, t);
    var lit = 0.0;
    for (var k = 0; k < 2; k++) {
        let h = HAIR_OFFSETS[k];
        let facing_part = front * sqrt(1.0 - h * h);
        lit += HAIR_OFFSET_WEIGHTS[k] * (max(dot(facing_part + side * h, l), 0.0) + max(dot(facing_part - side * h, l), 0.0));
    }
    return ((1.0 - round) * lit * clamp(cos_phi + 1.0, 0.0, 1.0) + round) * (1.5 - 0.5 * round);
}

// The light a strand of direction `t` (normal `n`) sends toward the eye
// (`view`) from a light toward `l`, per unit of the light's radiance,
// summed as the title sums its lobes: R white; TT, TRT and the rest by
// their absorption; then the light that crossed one and two other
// strands; all weighed by how the strand faces the light.
fn hair_bsdf(t: vec3<f32>, n: vec3<f32>, l: vec3<f32>, v: vec3<f32>, view: HairView) -> vec3<f32> {
    let sin_i = clamp(dot(l, t), -1.0, 1.0);
    let cos_i = sqrt(max(1.0 - sin_i * sin_i, 0.0));
    // The azimuth between the light and the eye about the strand.
    let lp = l - t * sin_i;
    let vp = v - t * view.sin_r;
    let cos_phi = dot(lp, vp) * inverseSqrt(max(dot(lp, lp) * dot(vp, vp), 1.1920929e-7));

    // The longitudinal lobes at the strands' roughness and at the two
    // wider widths the title reads for the light from other strands.
    let angles = clamp(vec2<f32>(sin_i, view.sin_r) * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    let once_width = 0.25 + 0.5 * view.roughness;
    let own = textureSampleLevel(hair_longitudinal, linear_clamp, vec3<f32>(angles, view.roughness), 0.0);
    let once = textureSampleLevel(hair_longitudinal, linear_clamp, vec3<f32>(angles, once_width), 0.0);
    let twice = textureSampleLevel(hair_longitudinal, linear_clamp, vec3<f32>(angles, 0.25 + 0.5 * once_width), 0.0);
    let azimuth = hair_azimuth(view.azimuth_x, cos_phi);

    // The title's blends of the two azimuthal tables, R's and TRT's with
    // a part spread as the cosine of the light's angle.
    let wide_r = mix(azimuth.wide.x, cos_i / PI, 0.333);
    let wide_trt = mix(azimuth.wide.z, cos_i, 0.25);
    let n_r = mix(azimuth.own.x, wide_r, 0.333);
    let n_tt = mix(azimuth.own.y, azimuth.wide.y, 0.333);
    let n_trt = mix(azimuth.own.z, wide_trt, 0.25);
    let even = 1.0 / (2.0 * PI);

    let f = view.fresnel;
    let reflected = f * own.x * n_r;
    let single = own.y * n_tt * view.tt + own.z * n_trt * view.trt + own.w * even * view.rest;
    let after_one = once.y * azimuth.wide.y * view.tt + once.z * wide_trt * view.trt + once.w * even * view.rest + vec3<f32>(f * wide_r * once.x);
    let passed = view.pass_on * view.tt;
    let after_two = (vec3<f32>(f * twice.x) + twice.y * view.tt + twice.z * view.trt + twice.w * view.rest) * even + passed * passed * cos_i * even;
    let scattered = (single + passed * after_one + passed * passed * after_two) * view.scattering;
    return (vec3<f32>(reflected) + scattered) * hair_facing(t, n, l, cos_phi, view.round);
}

// The strand's colour from root (`in.uv.y` 0) to tip (1). The title's:
// its colour atlas's ramp (the style's colour row, the strand type's
// band, along t) times `mix(1, tint, strength x root.a)`, the tint read
// off a palette ramp at the root map's green and blended across up to
// three rows by its red and blue (`vg_content::groom::atlas`). The row
// is read where the style has its rows (`hair_rows`); the tint's record
// and maps are not found, so it is left out (1). Elsewhere the stand-in:
// `colour` a little darker at the root, where the strands lie over one
// another, and lighter toward the tip, `bright` a brightness of its own
// per strand.
fn hair_strand_colour(colour: vec3<f32>, in: Varyings, bright: f32) -> vec3<f32> {
    if hair_rows(in) {
        return to_linear(hair_row(in, hair_band(in)).rgb);
    }
    let root_to_tip = mix(0.72, 1.08, smoothstep(0.0, 0.85, in.uv.y));
    return colour * root_to_tip * bright;
}

// The direction a hair's fragment runs: a grown strand's own (kept in
// the tangent, `STRAND_MARK`), else along a card's texture (`fallback`).
fn hair_direction(tangent: vec4<f32>, fallback: vec3<f32>) -> vec3<f32> {
    if tangent.w > STRAND_MARK - 0.5 && dot(tangent.xyz, tangent.xyz) > 1e-8 {
        return normalize(tangent.xyz);
    }
    return fallback;
}

// The hair of material `properties` (`hair_properties`) lit by the sun
// (`l`, under `shadow`), the lights about `world` and the sky (by `sky`
// and `occlusion`); `n` the strand's normal (toward the eye).
fn hair_light(colour: vec3<f32>, t: vec3<f32>, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, world: vec3<f32>, shadow: f32, occlusion: f32, sky: f32, properties: vec3<f32>) -> HairLit {
    var out: HairLit;
    let sun = frame.sun_colour.rgb * frame.sun.w;
    var view = hair_view(t, v, colour, properties);
    view.round = hair_round_light(world, properties.z);
    out.direct = hair_bsdf(t, n, l, v, view) * sun * shadow;
    let count = u32(frame.lights.x);
    for (var k = 0u; k < count; k++) {
        let light = lights[k];
        let to_light = light.place.xyz - world;
        let d2 = max(dot(to_light, to_light), 0.04);
        let reach = light.place.w;
        let window = clamp(1.0 - (d2 * d2) / (reach * reach * reach * reach), 0.0, 1.0);
        if window <= 0.0 {
            continue;
        }
        let l = to_light * inverseSqrt(d2);
        out.direct += hair_bsdf(t, n, l, v, view) * light.colour.rgb * frame.lights.z * (window * window / d2) * light_shape(light, world, l);
    }
    // The sky: its light about the strand (the plane square to it, seen
    // from the eye) in the strand's colour. The title's hair lighting has
    // no sheen of the sky's own (its ambient comes through the usual
    // indirect terms, a cube map read at a level of `0.65 + 0.35 beta`,
    // not ported): none here.
    let facing = normalize(v - t * dot(v, t) + vec3<f32>(0.0, 0.0, 1e-4));
    let around = textureSampleLevel(irradiance, linear_clamp, facing, 0.0).rgb;
    out.ambient = around * colour * occlusion * sky;
    return out;
}

// ---- Strands as drawn: widened to the pixel, covering their share ----
//
// As the title's strand program (`VS_HairStrandGeometry`) draws a strand:
// no narrower than its footprint at its distance (clamped to 1e-6 to
// 0.01 m), its own width over the drawn width its coverage, times
// `1 + boost x 720/255 / screen height` (the instance record's byte at
// +141: 0 for the protagonist's hair in the captured frame, so none).
// The footprint is two pixels: the program's constant (the high half of
// `user_data[12]`, over 256) times the distance was 0.001234 m a metre
// away, twice the pixel's height at the frame's projection (2 / (2.25027
// x 1440) = 0.000617 m). The visibility pass keeps a strand's pixel
// where that coverage passes the title's interleaved gradient noise
// (below, `fs_hair_vis`).

// The narrowest and widest footprint a strand is widened to, metres.
const STRAND_FOOTPRINT_MIN: f32 = 1e-6;
// The pixels a strand's footprint spans.
const STRAND_FOOTPRINT_PIXELS: f32 = 2.0;
const STRAND_FOOTPRINT_MAX: f32 = 0.01;
// The coverage boost: its scale, and the record's byte (not found: 0).
const STRAND_BOOST_SCALE: f32 = 2.8235295;
const STRAND_BOOST_BYTE: f32 = 0.0;
// Into a shadow map a strand is drawn at least this half wide, metres.
// The title draws its strands into its shadow maps as depth where
// interleaved noise passes `sat(2 x` a per-groom opacity`)`, not found;
// here every other strand casts, whole (a half, inferred), so the
// shadow pass keeps its depth test early (`vs_shadow`, `strand_casts`).
const STRAND_SHADOW_HALF_WIDTH: f32 = 0.0006;

// Whether a fragment is of a grown strand (its direction kept in the
// tangent, `STRAND_MARK`), not of a hair card.
fn grown_strand(tangent: vec4<f32>) -> bool {
    return tangent.w > STRAND_MARK - 0.5;
}

// A strand's footprint at `world`, metres: the view's clip `w` there
// times the pixel's height at a unit of `w` (from the clip matrix's
// second row, whose length is the projection's vertical scale), times
// `STRAND_FOOTPRINT_PIXELS`, clamped.
fn strand_footprint(world: vec3<f32>) -> f32 {
    let c = frame.clip;
    let w = c[0][3] * world.x + c[1][3] * world.y + c[2][3] * world.z + c[3][3];
    let vertical = length(vec3<f32>(c[0][1], c[1][1], c[2][1]));
    let pixel = 2.0 * abs(w) / max(vertical * frame.screen.y, 1e-6);
    return clamp(STRAND_FOOTPRINT_PIXELS * pixel, STRAND_FOOTPRINT_MIN, STRAND_FOOTPRINT_MAX);
}

// The signed half width a strand's vertex is moved across it: its own
// (`half_width`), at least half the pixel's footprint at `world`.
fn strand_drawn_half(half_width: f32, world: vec3<f32>) -> f32 {
    return select(-1.0, 1.0, half_width >= 0.0) * max(abs(half_width), 0.5 * strand_footprint(world));
}

// The share of the drawn width a strand of width `own_width` covers at
// `world`.
fn strand_coverage(own_width: f32, world: vec3<f32>) -> f32 {
    let boost = 1.0 + STRAND_BOOST_BYTE * STRAND_BOOST_SCALE / max(frame.screen.y, 1.0);
    return clamp(own_width / strand_footprint(world), 0.0, 1.0) * boost;
}

// Whether a grown strand's vertex casts into the shadow maps: every
// other strand by its number (its column, `uv.x`; the vertex's side,
// `half_width`'s sign, moved it one on).
fn strand_casts(uv: vec2<f32>, half_width: f32) -> bool {
    let column = u32(max(round(uv.x * 7.0), 0.0)) - select(0u, 1u, half_width > 0.0);
    return (column & 1u) == 0u;
}

// ---------------------------------------------------------------------
// The visibility buffer, as the title draws its grown strands
// (`PS_HairStrandVBuffer`, then `hair_resolve`; the evaluator's feed 56,
// section 1d; `gpu/hair_vis.rs`). The strands are rasterised into a
// single-sample target that keeps, per pixel, which strand is nearest
// and where along it, never shading there; then one draw per hair part
// shades each pixel its strands won, once, into the colour pass by depth.

// Which strand won each pixel (`hair_vis.rs`, `ID_FORMAT`): its
// direction (octahedral, two 16-bit halves) first, then its part's slot
// plus one (0: none), its number and how far along it (`strand_texel`);
// and that strand's depth.
@group(2) @binding(0) var hair_ids: texture_2d<u32>;
@group(2) @binding(1) var hair_depth: texture_depth_2d;

// The title's keep test: interleaved gradient noise at the pixel, its
// coordinates moved by a step per strand and frame, (strand + 37 +
// frame) mod 64 of them, so each frame keeps other pixels of a strand
// and the temporal filter averages them into its coverage (here the
// hair's own average of still frames, `fs_hair_blur`).
const KEEP_NOISE_X: f32 = 0.06711056;
const KEEP_NOISE_Y: f32 = 0.00583715;
const KEEP_NOISE_SCALE: f32 = 52.982918;
const KEEP_NOISE_STEP: f32 = 5.588238;
// The instance record's quad mask (+140 byte 3): a bit per pixel of each
// 2x2 quad a strand may cover (0xf, every pixel, for the protagonist's
// hair in the captured frame).
const STRAND_QUAD_MASK: u32 = 0xfu;
// The texel's second word: bits 0 to 7 the slot plus one, 8 to 15 the
// strand's number (`assembled/hair.rs`, `STRAND_NUMBERS`), 16 and 17 its
// type (`hair_band`), 20 to 31 how far along it in 4,095ths.
const STRAND_SLOT_MASK: u32 = 0xffu;
const STRAND_NUMBER_SHIFT: u32 = 8u;
const STRAND_NUMBER_MASK: u32 = 0xffu;
const STRAND_BAND_SHIFT: u32 = 16u;
const STRAND_ALONG_SHIFT: u32 = 20u;
const STRAND_ALONG_STEPS: f32 = 4095.0;

// The pixel's threshold for strand number `strand` in frame number
// `frame_number`.
fn strand_keep_threshold(pixel: vec2<f32>, strand: u32, frame_number: u32) -> f32 {
    let moved = floor(pixel) + KEEP_NOISE_STEP * f32((strand + 37u + frame_number) & 63u);
    return fract(KEEP_NOISE_SCALE * fract(dot(moved, vec2<f32>(KEEP_NOISE_X, KEEP_NOISE_Y))));
}

// Whether the quad mask lets a strand cover the pixel at `pixel`.
fn quad_keeps(pixel: vec2<f32>) -> bool {
    let p = vec2<u32>(pixel) & vec2<u32>(1u);
    return ((STRAND_QUAD_MASK >> (p.x | (p.y << 1u))) & 1u) != 0u;
}

// A unit direction folded onto the octahedron and into [0, 1]².
fn octahedral(direction: vec3<f32>) -> vec2<f32> {
    let n = direction / (abs(direction.x) + abs(direction.y) + abs(direction.z));
    var folded = n.xy;
    if n.z < 0.0 {
        folded = (1.0 - abs(n.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
    }
    return folded * 0.5 + 0.5;
}

// The direction `octahedral` folded.
fn from_octahedral(packed: vec2<f32>) -> vec3<f32> {
    let e = packed * 2.0 - 1.0;
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let under = max(-n.z, 0.0);
    n.x += select(under, -under, n.x >= 0.0);
    n.y += select(under, -under, n.y >= 0.0);
    return normalize(n);
}

// A hair part's slot among those the visibility pass draws
// (`draw/hair.rs`): bits 16 to 23 of the part's wire word.
fn hair_slot() -> u32 {
    return (part.wire >> 16u) & 0xffu;
}

// A grown strand's number: its column of the ribbons' coordinates
// (`assembled/hair.rs`, `facing_ribbons`).
fn strand_number(uv: vec2<f32>) -> u32 {
    return u32(max(floor(uv.x * 7.0), 0.0));
}

// The texel a strand's fragment leaves: its direction, then its slot,
// number, type and how far along it.
fn strand_texel(in: Varyings, strand: u32) -> vec2<u32> {
    let along = u32(round(clamp(in.uv.y, 0.0, 1.0) * STRAND_ALONG_STEPS));
    let second = (hair_slot() + 1u) | ((strand & STRAND_NUMBER_MASK) << STRAND_NUMBER_SHIFT) | (hair_band(in) << STRAND_BAND_SHIFT) | (along << STRAND_ALONG_SHIFT);
    return vec2<u32>(pack2x16unorm(octahedral(normalize(in.tangent.xyz))), second);
}

// The visibility pass: a strand's fragment is kept where the pixel's
// threshold falls under its coverage (its own width over the footprint,
// `strand_coverage`) and leaves its texel, nearest winning by depth. The
// frame's number comes in the part's pass word (`draw/hair.rs`).
@fragment
fn fs_hair_vis(in: Varyings) -> @location(0) vec2<u32> {
    let strand = strand_number(in.uv);
    if !quad_keeps(in.position.xy) || strand_keep_threshold(in.position.xy, strand, part.pass_) >= strand_coverage(in.uv2.y, in.world) {
        discard;
    }
    return strand_texel(in, strand);
}

// The resolve's vertices: one triangle over the view, the instance's
// constants, and the way from clip space back to the world.
struct HairResolveVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) colour: vec4<f32>,
    @location(1) @interpolate(flat) tint: vec4<f32>,
    @location(2) @interpolate(flat) fade: vec3<f32>,
    @location(3) @interpolate(flat) unclip0: vec4<f32>,
    @location(4) @interpolate(flat) unclip1: vec4<f32>,
    @location(5) @interpolate(flat) unclip2: vec4<f32>,
    @location(6) @interpolate(flat) unclip3: vec4<f32>,
}

// What the resolve writes: the strand's colour, at the strand's depth
// (tested against the scene's, sample by sample).
struct HairResolved {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

// The inverse of `m`, by its cofactors (each element of the result is
// its cofactor over the determinant; `m[c][r]` is column c, row r).
fn inverse_matrix(m: mat4x4<f32>) -> mat4x4<f32> {
    let a00 = m[0][0]; let a01 = m[0][1]; let a02 = m[0][2]; let a03 = m[0][3];
    let a10 = m[1][0]; let a11 = m[1][1]; let a12 = m[1][2]; let a13 = m[1][3];
    let a20 = m[2][0]; let a21 = m[2][1]; let a22 = m[2][2]; let a23 = m[2][3];
    let a30 = m[3][0]; let a31 = m[3][1]; let a32 = m[3][2]; let a33 = m[3][3];
    // The 2x2 minors of the first two columns and of the last two.
    let b00 = a00 * a11 - a01 * a10;
    let b01 = a00 * a12 - a02 * a10;
    let b02 = a00 * a13 - a03 * a10;
    let b03 = a01 * a12 - a02 * a11;
    let b04 = a01 * a13 - a03 * a11;
    let b05 = a02 * a13 - a03 * a12;
    let b06 = a20 * a31 - a21 * a30;
    let b07 = a20 * a32 - a22 * a30;
    let b08 = a20 * a33 - a23 * a30;
    let b09 = a21 * a32 - a22 * a31;
    let b10 = a21 * a33 - a23 * a31;
    let b11 = a22 * a33 - a23 * a32;
    let determinant = b00 * b11 - b01 * b10 + b02 * b09 + b03 * b08 - b04 * b07 + b05 * b06;
    return mat4x4<f32>(
        a11 * b11 - a12 * b10 + a13 * b09, a02 * b10 - a01 * b11 - a03 * b09, a31 * b05 - a32 * b04 + a33 * b03, a22 * b04 - a21 * b05 - a23 * b03,
        a12 * b08 - a10 * b11 - a13 * b07, a00 * b11 - a02 * b08 + a03 * b07, a32 * b02 - a30 * b05 - a33 * b01, a20 * b05 - a22 * b02 + a23 * b01,
        a10 * b10 - a11 * b08 + a13 * b06, a01 * b08 - a00 * b10 - a03 * b06, a30 * b04 - a31 * b02 + a33 * b00, a21 * b02 - a20 * b04 - a23 * b00,
        a11 * b07 - a10 * b09 - a12 * b06, a00 * b09 - a01 * b07 + a02 * b06, a31 * b01 - a30 * b03 - a32 * b00, a20 * b03 - a21 * b01 + a22 * b00,
    ) * (1.0 / determinant);
}

@vertex
fn vs_hair_resolve(@builtin(vertex_index) corner: u32, i: Instance) -> HairResolveVaryings {
    var out: HairResolveVaryings;
    let at = vec2<f32>(f32((corner << 1u) & 2u), f32(corner & 2u));
    out.position = vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0);
    out.colour = instance_colour(i);
    out.tint = i.tint;
    out.fade = vec3<f32>(i.colour.yz, length(i.row0.xyz));
    let unclip = inverse_matrix(frame.clip);
    out.unclip0 = unclip[0];
    out.unclip1 = unclip[1];
    out.unclip2 = unclip[2];
    out.unclip3 = unclip[3];
    return out;
}

// The strand a pixel's texel names, as the ribbons' vertex program would
// have passed it on (`transformed`): its place from the depth, its
// direction, a normal toward the eye, its number, type and how far along
// it.
fn resolved_strand(r: HairResolveVaryings, texel: vec2<u32>, depth: f32) -> Varyings {
    var out: Varyings;
    let clip_xy = vec2<f32>(r.position.x * frame.screen.z * 2.0 - 1.0, 1.0 - r.position.y * frame.screen.w * 2.0);
    let placed = mat4x4<f32>(r.unclip0, r.unclip1, r.unclip2, r.unclip3) * vec4<f32>(clip_xy, depth, 1.0);
    let world = placed.xyz / placed.w;
    let along_strand = from_octahedral(unpack2x16unorm(texel.x));
    let faced = facing_strand(world, along_strand, 0.0, normalize(frame.eye.xyz - world));
    let strand = (texel.y >> STRAND_NUMBER_SHIFT) & STRAND_NUMBER_MASK;
    out.position = vec4<f32>(r.position.xy, depth, 1.0);
    out.world = world;
    out.normal = faced[1];
    out.tangent = vec4<f32>(along_strand, STRAND_MARK);
    out.uv = vec2<f32>((f32(strand) + 0.5) / 7.0, f32(texel.y >> STRAND_ALONG_SHIFT) / STRAND_ALONG_STEPS);
    out.uv2 = vec2<f32>(0.0);
    out.shade = vec2<f32>(0.0, 1.0);
    out.colour = r.colour;
    out.tint = r.tint;
    out.fade = r.fade;
    // The ribbons' colour streams: white, and the strand's type.
    out.stream = vec4<f32>(1.0);
    out.second = vec4<f32>(f32((texel.y >> STRAND_BAND_SHIFT) & (HAIR_BANDS - 1u)) / 255.0, 0.0, 0.0, 0.0);
    out.room_cell = vec4<f32>(0.0);
    out.room_codes = vec4<f32>(0.0);
    let row = r.colour.w % INDOORS;
    out.palette_first = palette_tint(1.0, row);
    out.palette_second = palette_tint(0.0, row + 1.0);
    return out;
}

// The resolve, one draw per hair part (its slot, `hair_slot`): each
// pixel whose texel names the part is shaded once, at the strand's
// depth; the pixels the keep noise left empty show what lies behind
// until the blur (`fs_hair_blur`).
@fragment
fn fs_hair_resolve(r: HairResolveVaryings) -> HairResolved {
    let pixel = vec2<i32>(r.position.xy);
    let texel = textureLoad(hair_ids, pixel, 0).xy;
    if (texel.y & STRAND_SLOT_MASK) != hair_slot() + 1u {
        discard;
    }
    let depth = textureLoad(hair_depth, pixel, 0);
    return HairResolved(shade(resolved_strand(r, texel, depth), true), depth);
}

// ---- The hair blur (`VS_TiledHairBlur`, `PS_SingleDrawBlurLow`) ----
//
// The title blurs its picture after its temporal filter where there is
// hair: each pixel with a hair pixel among its eight neighbours or itself
// takes a 3x3 Gaussian of the picture along the screen's axes (weights 1
// at the centre, `w` on the edges, `w^2` at the corners, `w =
// 2^(-0.7213475 / sigma^2)`, which is `e^(-1 / (2 sigma^2))`), with no
// depth test; the rest passes through. The title's sigma is two per-draw
// values lerped by the hair's projected size, not found
// (`HAIR_BLUR_SIGMA`, inferred).
//
// Before it, the title's temporal filter averages the frames, each of
// which kept other pixels of every strand (`strand_keep_threshold`), so
// a strand reads as its coverage, not as scattered dots. This renderer
// has no temporal filter: near the hair, the blur first averages the
// picture with the frames before it while the view stands still (each
// pixel `mix(history, picture, weight)`, the weight one over the frames
// averaged, at least one in 64: the noise's cycle; `draw/hair.rs` starts
// it again when the view or its strands change), and keeps that average
// for the next frame. A stand-in for the title's filter, whose own
// weights are not read: still views only, nothing reprojected.

// The picture before the blur (a copy of the view's resolved picture).
@group(2) @binding(2) var hair_blur_source: texture_2d<f32>;
// The average of the frames before, near the hair (`hair_vis.rs`).
@group(2) @binding(3) var hair_history: texture_2d<f32>;
// The scene's depth after the colour pass (the blur's group alone): a
// strand's pixel the scene hides is not the hair's.
@group(2) @binding(4) var hair_scene_depth: texture_depth_multisampled_2d;

// The share of this frame in the average: x (1 starts it again).
struct HairAverage {
    weight: vec4<f32>,
}
var<immediate> hair_average: HairAverage;

// The blur's two outputs: the picture, and the average kept for the next
// frame.
struct HairBlurred {
    @location(0) picture: vec4<f32>,
    @location(1) history: vec4<f32>,
}

// The blur's exponent over sigma squared, and sigma in pixels (inferred).
const HAIR_BLUR_EXPONENT: f32 = 0.7213475;
const HAIR_BLUR_SIGMA: f32 = 1.0;

@vertex
fn vs_hair_blur(@builtin(vertex_index) corner: u32) -> @builtin(position) vec4<f32> {
    let at = vec2<f32>(f32((corner << 1u) & 2u), f32(corner & 2u));
    return vec4<f32>(at * 2.0 - 1.0, 0.0, 1.0);
}

// Whether any hair part kept the pixel at `pixel`.
fn hair_kept(pixel: vec2<i32>) -> bool {
    return (textureLoad(hair_ids, pixel, 0).y & STRAND_SLOT_MASK) != 0u;
}

// The average of the frames at `pixel`: this frame's picture mixed into
// the history by the frame's weight.
fn hair_averaged(pixel: vec2<i32>) -> vec4<f32> {
    let picture = textureLoad(hair_blur_source, pixel, 0);
    return mix(textureLoad(hair_history, pixel, 0), picture, hair_average.weight.x);
}

// Whether the hair shows at `pixel`: a part kept it, and the scene's
// depth there (its first sample, which the resolve wrote where the strand
// won) is not nearer than the strand's. The visibility pass tests its
// own depth alone, so strands behind the body are kept in its target;
// averaged and blurred there, the body's own moves would smear.
fn hair_shows(pixel: vec2<i32>) -> bool {
    return hair_kept(pixel) && textureLoad(hair_depth, pixel, 0) >= textureLoad(hair_scene_depth, pixel, 0) - HAIR_SHOWN_DEPTH;
}

// How much nearer than a strand the scene's depth may be where the
// strand shows (reversed depth: the resolve writes the strand's own).
const HAIR_SHOWN_DEPTH: f32 = 1e-7;

// Whether the hair shows at a pixel of the 3x3 about `pixel`.
fn near_hair(pixel: vec2<i32>, last: vec2<i32>) -> bool {
    var near = false;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            near = near || hair_shows(clamp(pixel + vec2<i32>(dx, dy), vec2<i32>(0), last));
        }
    }
    return near;
}

@fragment
fn fs_hair_blur(@builtin(position) position: vec4<f32>) -> HairBlurred {
    let pixel = vec2<i32>(position.xy);
    let last = vec2<i32>(textureDimensions(hair_blur_source)) - 1;
    if !near_hair(pixel, last) {
        let picture = textureLoad(hair_blur_source, pixel, 0);
        return HairBlurred(picture, picture);
    }
    let edge = exp2(-HAIR_BLUR_EXPONENT / (HAIR_BLUR_SIGMA * HAIR_BLUR_SIGMA));
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let weight = pow(edge, f32(abs(dx) + abs(dy)));
            sum += weight * hair_averaged(clamp(pixel + vec2<i32>(dx, dy), vec2<i32>(0), last));
            total += weight;
        }
    }
    return HairBlurred(sum / total, hair_averaged(pixel));
}

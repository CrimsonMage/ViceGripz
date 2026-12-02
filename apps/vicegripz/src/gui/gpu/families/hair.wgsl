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

// The fibre's reflectance at normal incidence: ((1 - n) / (1 + n))^2 of
// its index of refraction, 1.55 (the sky's sheen).
const HAIR_F0: f32 = 0.0465;
// The strands' roughness: the longitudinal and scattering tables' third
// coordinate. The title's comes per pixel from its G-buffer (written by
// its strand program from each groom's values), widened under a cloudy
// sky; not traced: a stand-in.
const HAIR_ROUGHNESS: f32 = 0.38;
// How much of the sky's light scatters on through the hair.
const HAIR_SCATTER: f32 = 0.7;
// The title's absorption of a strand of colour `c`: `0.04785 log2(c)^2`
// per unit of path (`T = 2^(-sigma path)`).
const HAIR_ABSORPTION: f32 = 0.04785012;
// The share of the light through one strand that goes on into the next:
// the title's per-pixel `0.5 + 0.0267 n` of a 4-bit G-buffer field (not
// traced; a stand-in at its middle).
const HAIR_PASS_ON: f32 = 0.7;
// How much of the light reaches a strand's side away from it (the
// title's per-pixel G-buffer value times a fade with distance, `a`): its
// lobes are weighed by `((1 - a) max(N.L, 0) max(cos phi + 1, 0) + a)
// (1.5 - 0.5 a)`, `N` the strand's normal across the fibre (not traced;
// a stand-in at the middle).
const HAIR_THROUGH: f32 = 0.5;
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
}

// The strand of direction `t` and colour `colour` seen from `v`: the
// Fresnel term and the path through the fibre from the surface table at
// the squared sine of the eye's angle, each path's absorption from them,
// and the scattering's colour per channel at the colour, the share passed
// on and the roughness.
fn hair_view(t: vec3<f32>, v: vec3<f32>, colour: vec3<f32>) -> HairView {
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
    let pass_on = HAIR_PASS_ON;
    out.scattering = vec3<f32>(
        textureSampleLevel(hair_scattering, linear_clamp, vec3<f32>(colour.r, pass_on, HAIR_ROUGHNESS), 0.0).x,
        textureSampleLevel(hair_scattering, linear_clamp, vec3<f32>(colour.g, pass_on, HAIR_ROUGHNESS), 0.0).x,
        textureSampleLevel(hair_scattering, linear_clamp, vec3<f32>(colour.b, pass_on, HAIR_ROUGHNESS), 0.0).x,
    );
    return out;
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
// round, the offsets on both sides) and how much comes through
// (`HAIR_THROUGH`).
fn hair_facing(t: vec3<f32>, n: vec3<f32>, l: vec3<f32>, cos_phi: f32) -> f32 {
    let side = normalize(cross(t, n) + vec3<f32>(0.0, 0.0, 1e-6));
    let front = cross(side, t);
    var lit = 0.0;
    for (var k = 0; k < 2; k++) {
        let h = HAIR_OFFSETS[k];
        let facing_part = front * sqrt(1.0 - h * h);
        lit += HAIR_OFFSET_WEIGHTS[k] * (max(dot(facing_part + side * h, l), 0.0) + max(dot(facing_part - side * h, l), 0.0));
    }
    let a = HAIR_THROUGH;
    return ((1.0 - a) * lit * clamp(cos_phi + 1.0, 0.0, 1.0) + a) * (1.5 - 0.5 * a);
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
    let own = textureSampleLevel(hair_longitudinal, linear_clamp, vec3<f32>(angles, HAIR_ROUGHNESS), 0.0);
    let twice = textureSampleLevel(hair_longitudinal, linear_clamp, vec3<f32>(angles, 0.25 * HAIR_ROUGHNESS + 0.375), 0.0);
    let once = textureSampleLevel(hair_longitudinal, linear_clamp, vec3<f32>(angles, 0.5 * HAIR_ROUGHNESS + 0.25), 0.0);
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
    let passed = HAIR_PASS_ON * view.tt;
    let after_two = (vec3<f32>(f * twice.x) + twice.y * view.tt + twice.z * view.trt + twice.w * view.rest) * even + passed * passed * cos_i * even;
    let scattered = (single + passed * after_one + passed * passed * after_two) * view.scattering;
    return (vec3<f32>(reflected) + scattered) * hair_facing(t, n, l, cos_phi);
}

// The strand's colour from root (`along` 0) to tip (1): a little darker
// at the root, where the strands lie over one another, and lighter
// toward the tip; `bright` a brightness of its own per strand.
fn hair_strand_colour(colour: vec3<f32>, along: f32, bright: f32) -> vec3<f32> {
    let root_to_tip = mix(0.72, 1.08, smoothstep(0.0, 0.85, along));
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

// The hair lit by the sun (`l`, under `shadow`), the lights about
// `world` and the sky (by `sky` and `occlusion`); `n` the strand's
// normal (toward the eye).
fn hair_light(colour: vec3<f32>, t: vec3<f32>, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, world: vec3<f32>, shadow: f32, occlusion: f32, sky: f32) -> HairLit {
    var out: HairLit;
    let sun = frame.sun_colour.rgb * frame.sun.w;
    let view = hair_view(t, v, colour);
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
        out.direct += hair_bsdf(t, n, to_light * inverseSqrt(d2), v, view) * light.colour.rgb * frame.lights.z * (window * window / d2);
    }
    // The sky: its light about the strand (the plane square to it, seen
    // from the eye) scattered in the strand's colour, and the cuticle's
    // reflection along the cone of R (the eye's direction mirrored in the
    // plane square to the strand).
    let facing = normalize(v - t * dot(v, t) + vec3<f32>(0.0, 0.0, 1e-4));
    let around = textureSampleLevel(irradiance, linear_clamp, facing, 0.0).rgb;
    let mirrored = v - 2.0 * dot(v, t) * t;
    // The cuticle's reflectance at R's angle, as much of it as the strand
    // shows across the view: a strand seen end-on (toward the eye) shows
    // a point, not a grazing mirror (it lit tips and brow edges white).
    let across_view = sqrt(max(1.0 - dot(v, t) * dot(v, t), 0.0));
    let sheen = sky_specular(mirrored, HAIR_ROUGHNESS) * HAIR_F0 * across_view;
    out.ambient = (around * colour * HAIR_SCATTER + sheen) * occlusion * sky;
    return out;
}


// ---- Hair: strands lit along their direction ----
//
// The grown strands (`hair.rs`, `facing_ribbons`) and the hair cards, lit
// as fibres rather than as a surface: what a strand reflects depends on
// its direction (`t`), not on a normal. The title's hair lighting
// (`TL_PS_PBR_MATERIAL_HAIR`, read in its translation for the facts
// only) is a fibre model of three paths through the strand:
//
// - R, reflected off the cuticle: white, shifted toward the root;
// - TT, through the fibre and out the far side: coloured by the
//   absorption along its path, bright with the light behind;
// - TRT, in, reflected off the far wall and out again: coloured twice
//   over, shifted toward the tip (the tinted second highlight);
//
// each weighed by the Fresnel term `f` at its angle and the absorption
// `a` along its path (TT `(1 - f)^2 a`, TRT `(1 - f)^2 f a^2 / (1 - f a)`,
// as the title's sums run), with a longitudinal lobe about the shifted
// angle and an azimuthal share. The title reads its lobes' azimuthal
// shares and path lengths from tables built at run time (not in the
// dump); here they are the published closed forms of that model
// (Marschner et al. 2003; the fits of Karis 2016). Its multiple
// scattering is a wrapped diffuse in the strand's colour. Joined to
// `scene.wgsl` (`device::SCENE_WGSL`), whose bindings and helpers it
// uses.

// The cuticle's tilt (radians): R shifts by twice it toward the root,
// TT by it and TRT by four times it toward the tip.
const HAIR_TILT: f32 = 0.035;
// The fibre's reflectance at normal incidence: ((1 - n) / (1 + n))^2 of
// its index of refraction, 1.55.
const HAIR_F0: f32 = 0.0465;
// The strands' roughness (the longitudinal lobes' width).
const HAIR_ROUGHNESS: f32 = 0.38;
// How much of the light scatters on through the hair (the diffuse).
const HAIR_SCATTER: f32 = 0.7;

// The fourth of a strand's tangent: the vertex program keeps a grown
// strand's direction there (`vs_main`).
const STRAND_MARK: f32 = 2.0;

struct HairLit {
    direct: vec3<f32>,
    ambient: vec3<f32>,
}

// A normalised Gaussian of width `b` at `x`.
fn hair_gaussian(b: f32, x: f32) -> f32 {
    return exp(-0.5 * x * x / (b * b)) / (sqrt(2.0 * PI) * b);
}

// The fibre's Fresnel reflectance at `cos_theta` (Schlick).
fn hair_fresnel(cos_theta: f32) -> f32 {
    return HAIR_F0 + (1.0 - HAIR_F0) * pow(1.0 - clamp(cos_theta, 0.0, 1.0), 5.0);
}

// The light a strand of direction `t` and colour `colour` sends toward
// `v` from a light toward `l`, per unit of the light's radiance: the
// three paths and the scattered part.
fn hair_bsdf(t: vec3<f32>, v: vec3<f32>, l: vec3<f32>, colour: vec3<f32>) -> vec3<f32> {
    let sin_l = clamp(dot(l, t), -1.0, 1.0);
    let sin_v = clamp(dot(v, t), -1.0, 1.0);
    let cos_d = cos(0.5 * abs(asin(sin_v) - asin(sin_l)));
    // The azimuth between the light and the eye about the strand.
    let lp = l - t * sin_l;
    let vp = v - t * sin_v;
    let cos_phi = dot(lp, vp) * inverseSqrt(dot(lp, lp) * dot(vp, vp) + 1e-4);
    let cos_half_phi = sqrt(clamp(0.5 + 0.5 * cos_phi, 0.0, 1.0));
    let r2 = HAIR_ROUGHNESS * HAIR_ROUGHNESS;
    let angle = sin_l + sin_v;
    // The colour taken as the absorption along a crossing (Karis 2016):
    // the deeper the path, the higher the power.
    let a = max(colour, vec3<f32>(1e-4));

    // R: the cuticle's white reflection.
    let r_lobe = hair_gaussian(r2 * sqrt(2.0) * cos_half_phi + 1e-3, angle + 2.0 * HAIR_TILT);
    let r = r_lobe * 0.25 * cos_half_phi * hair_fresnel(sqrt(clamp(0.5 + 0.5 * dot(v, l), 0.0, 1.0)));

    // TT: through the fibre, toward the light behind.
    let eta = 1.19 / cos_d + 0.36 * cos_d;
    let k = 1.0 / eta;
    let h = cos_half_phi * (1.0 + k * (0.6 - 0.8 * cos_phi));
    let f_tt = hair_fresnel(cos_d * sqrt(clamp(1.0 - h * h, 0.0, 1.0)));
    let a_tt = pow(a, vec3<f32>(0.5 * sqrt(max(1.0 - h * h * k * k, 0.0)) / cos_d));
    let tt = hair_gaussian(0.5 * r2 + 1e-3, angle - HAIR_TILT) * exp(-3.65 * cos_phi - 3.98) * (1.0 - f_tt) * (1.0 - f_tt) * a_tt;

    // TRT: back off the far wall, coloured twice (the tinted highlight),
    // its inner reflections summed as the title sums them.
    let f_trt = hair_fresnel(cos_d * 0.5);
    let a_trt = pow(a, vec3<f32>(0.8 / cos_d));
    let a_trt_sum = a_trt * a_trt / max(vec3<f32>(1.0) - f_trt * a_trt, vec3<f32>(1e-4));
    let trt = hair_gaussian(2.0 * r2 + 1e-3, angle - 4.0 * HAIR_TILT) * exp(17.0 * cos_phi - 16.78) * (1.0 - f_trt) * (1.0 - f_trt) * f_trt * a_trt_sum;

    // The scattered part: wrapped about the strand (Kajiya and Kay's
    // diffuse, the sine between strand and light) in the strand's colour.
    let across = sqrt(max(1.0 - sin_l * sin_l, 0.0));
    let scattered = colour * HAIR_SCATTER / PI * mix(0.5 + 0.5 * dot(normalize(vp + 1e-5), normalize(lp + 1e-5)), across, 0.5);
    return vec3<f32>(r) + tt + trt + scattered;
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
// `world` and the sky (by `sky` and `occlusion`).
fn hair_light(colour: vec3<f32>, t: vec3<f32>, v: vec3<f32>, l: vec3<f32>, world: vec3<f32>, shadow: f32, occlusion: f32, sky: f32) -> HairLit {
    var out: HairLit;
    let sun = frame.sun_colour.rgb * frame.sun.w;
    out.direct = hair_bsdf(t, v, l, colour) * sun * shadow;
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
        out.direct += hair_bsdf(t, v, to_light * inverseSqrt(d2), colour) * light.colour.rgb * frame.lights.z * (window * window / d2);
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

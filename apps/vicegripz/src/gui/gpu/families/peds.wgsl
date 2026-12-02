// ---- The characters' skin and garments ----
//
// Skin as the title lights it (`TL_PS_PBR_MATERIAL_SKIN`, the tiled
// lighting program for skin pixels, read in its translation) and blurs
// it (`subsurfacescatter`'s `PS_SSSResolve`):
//
// - specular: two GGX lobes, each with the height-correlated Smith
//   visibility, Schlick's Fresnel and the title's fit of the multiple
//   scattering (`1 + f0 (1 / E - 1)`, E a polynomial in N·V and the
//   roughness), the second lobe mixed over the first by a weight;
// - diffuse: Lambert's `(1 - F) / pi` per light (no retro-reflection), its
//   irradiance blurred afterwards by the Burley normalized diffusion
//   profile `s (e^(-s r) + e^(-s r / 3)) / (8 pi)` per channel, sampled by
//   the profile's inverse CDF and weighed by its inverse density, as the
//   title's resolve samples the screen;
// - transmission: light through thin parts, Burley's transmittance
//   `(e^(-x / d) + 3 e^(-x / (3 d))) / 4` through the thickness `x`, times
//   `0.17182 (0.75 (1.25 + L·V)^(-3/2) + 2)` (a Henyey-Greenstein phase of
//   g = 0.5 over a floor), added to the diffuse before the albedo.
//
// The renderer draws forward, so the resolve's screen-space blur is
// evaluated in place: the same samples are laid on a sphere of the
// surface's own curvature (from the normal's change across the pixel)
// and the light each receives is weighed by the profile, the result
// standing for the blurred irradiance (`skin_diffusion`). The thickness
// for the transmission is that sphere's diameter.
//
// Runtime data the title fills and the dump does not hold, stood in for
// and named so: the profile table (`t93`: per channel scattering
// distances, a thickness range), the lobes' mix and the second lobe's
// roughness (a material table and a G-buffer channel the skin's maps
// write; the maps are in no database).
//
// The lighting's falloff table (`t77`) is made by the title's
// `deferred_lighting` program `PS_AreaLightIlluminance` (traced): the
// illuminance of a spherical light cut by the horizon (Snyder's form),
// normalised to N·L for a light wholly above it, at x the signed root of
// N·L and y the light's size (its distance in radii `1 + 99 y²`); its
// first channel for the surface, its second for the far side (-N·L) under
// a light of distance `d^(2/3)`. Skin reads the row y = 1: the diffuse's
// falloff N·L (a light of sin² = 1e-4) and the transmission's the far
// side's under sin² = 100^(-2/3) (`sphere_light_falloff`).
//
// Garments (`ped_standard_muv*`, lit by the title's
// `TL_PS_PBR_MATERIAL_SHEEN_ANISOTROPY_SSS`): their standard lobes and a
// sheen, Estevez and Kulla's "Charlie" distribution with their fitted
// shadowing `1 / ((1 + Lambda(N·V) + Lambda(N·L)) 4 N·L N·V)`, the fit's
// five terms moved between their two roughness ends by `1 - (1 - a)^2`
// as the program moves them (traced). The sheen's colour and roughness
// come from the title's fabric library at run time (not read): stand-ins.
//
// Joined to `scene.wgsl` (`device::SCENE_WGSL`), whose bindings and
// helpers it uses; the hook is `peds_light` at the end of `sun_light`,
// its per-pixel state set by `peds_begin`.

// The skin's lobes (stand-ins: the title's come from the skin's
// specular maps and a material table).
const SKIN_ROUGHNESS: f32 = 0.5;
const SKIN_SECOND_ROUGHNESS: f32 = 0.3;
const SKIN_SECOND_LOBE: f32 = 0.15;
// The profile's scattering distance per channel, in millimetres (the
// title's `1 / s` per channel from its profile table; stand-ins of the
// usual red-reaching skin). The samples are spread by the largest.
const SKIN_SCATTER_MM: vec3<f32> = vec3<f32>(1.0, 0.35, 0.2);
// Samples of the profile per light (the title takes 4 or 8 by the
// kernel's size on screen).
const SKIN_SAMPLES: u32 = 8u;
// The curvature radius the diffusion is laid on, in metres: a flat
// surface's light is not blurred, a thin one's is wrapped round (its
// diameter also the thickness for the transmission).
const SKIN_RADIUS_MIN: f32 = 0.003;
const SKIN_RADIUS_MAX: f32 = 0.5;
// The falloff table's light for the far side in skin's row (y = 1: a
// distance of 100 radii, raised to 2/3), as sin² of its angular radius.
const SKIN_BACK_LIGHT_SIN2: f32 = 0.046415888;

// A garment's sheen (stand-ins: the title's fabric records give them):
// its roughness, and its colour as a share of the root of the albedo.
const CLOTH_SHEEN_ROUGHNESS: f32 = 0.5;
const CLOTH_SHEEN: f32 = 0.5;

// What the characters' lobes take per pixel: whether the pixel is skin,
// the radius of its curvature (metres), a garment's sheen colour (0 for
// anything else).
struct PedState {
    skin: f32,
    radius: f32,
    sheen: vec3<f32>,
}
// Zero at the start of every invocation: a pixel that never reaches
// `peds_begin` takes none of the characters' lobes.
var<private> ped_state: PedState;

// Sets the characters' state for this pixel: `family` the part's, its
// albedo, the geometric normal's and the place's change across the pixel
// (`dn1`, `dn2`; `dp1`, `dp2`).
fn peds_begin(family: u32, albedo: vec3<f32>, dn1: vec3<f32>, dn2: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>) {
    ped_state.skin = select(0.0, 1.0, family == SKIN);
    ped_state.sheen = select(vec3<f32>(0.0), CLOTH_SHEEN * sqrt(max(albedo, vec3<f32>(0.0))), family == CLOTH);
    let turn = sqrt(dot(dn1, dn1) + dot(dn2, dn2));
    let step = sqrt(dot(dp1, dp1) + dot(dp2, dp2));
    ped_state.radius = clamp(step / max(turn, 1e-6), SKIN_RADIUS_MIN, SKIN_RADIUS_MAX);
}

// The title's fit of a GGX lobe's single-scattering albedo, as the
// factor `1 / E - 1` its multiple scattering adds back (scaled by f0).
fn skin_multiple_scattering(nov: f32, a: f32) -> f32 {
    let in_nov = (((4.51786 * nov - 13.70343) * nov + 15.88844) * nov - 9.11368) * nov + 3.09507;
    let in_a = ((0.73343 * a - 2.61748) * a + 2.77203) * a - 0.20276;
    return 1.0 / (1.0 + -1.4594 * nov * in_nov * a * in_a) - 1.0;
}

// One of skin's specular lobes at perceptual roughness `roughness`: the
// light reflected (with N·L) and the Fresnel term the diffuse loses.
struct SkinLobe {
    specular: vec3<f32>,
    fresnel: vec3<f32>,
}

fn skin_lobe(s: Surface, l: vec3<f32>, v: vec3<f32>, roughness: f32) -> SkinLobe {
    let n = s.normal;
    let h = normalize(l + v);
    let nol = clamp(dot(n, l), 0.0, 1.0);
    let nov = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let noh = clamp(dot(n, h), 0.0, 1.0);
    let voh = clamp(dot(v, h), 0.0, 1.0);
    let a = max(0.001, roughness * roughness);
    var out: SkinLobe;
    out.fresnel = f_schlick(s.f0, f90_of(s.f0), voh);
    let compensation = vec3<f32>(1.0) + s.f0 * skin_multiple_scattering(nov, a);
    out.specular = out.fresnel * d_ggx(noh, a) * v_smith(nov, nol, a) * nol * compensation;
    return out;
}

// The irradiance skin's diffusion leaves at a point of normal `n` lit
// from `l`, per channel, against N·L where nothing is blurred: the
// Burley profile's samples (radius by its inverse CDF, as the title's
// resolve takes them, the turn stratified with them) laid on a sphere of
// radius `radius` (metres) tangent at the point, each lit by its own
// normal, weighed by the profile per channel over its density.
fn skin_diffusion(n: vec3<f32>, l: vec3<f32>, radius: f32) -> vec3<f32> {
    let d_mm = max(SKIN_SCATTER_MM.r, max(SKIN_SCATTER_MM.g, SKIN_SCATTER_MM.b));
    let s = vec3<f32>(1.0) / SKIN_SCATTER_MM;
    // A frame about the normal.
    let helper = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.9);
    let across = normalize(cross(helper, n));
    let along = cross(n, across);
    var lit = vec3<f32>(0.0);
    var weights = vec3<f32>(0.0);
    for (var i = 0u; i < SKIN_SAMPLES; i++) {
        let share = f32(i) / f32(SKIN_SAMPLES);
        let u = 1.0 - (f32(i) + 0.5) / f32(SKIN_SAMPLES);
        // The profile's inverse CDF (the title's closed form).
        let g = 1.0 + 4.0 * u * (2.0 * u + sqrt(4.0 * u * u + 1.0));
        let root = pow(g, -1.0 / 3.0);
        let c = root * root * g + 1.0 + root;
        let r_mm = d_mm * 3.0 * log(c / (4.0 * u));
        let inverse_density = 8.0 * PI * d_mm * c * c * c / (4.0 * u * (16.0 * u * u + c * c));
        let w = s / (8.0 * PI) * (exp(-s * r_mm) + exp(-s * r_mm / 3.0)) * inverse_density;
        // Where the sample lands on the sphere, and its normal there.
        let angle = 2.0 * PI * share;
        let tangent = across * cos(angle) + along * sin(angle);
        let bend = 0.001 * r_mm / radius;
        let normal_there = n * cos(bend) + tangent * sin(bend);
        lit += w * max(dot(normal_there, l), 0.0);
        weights += w;
    }
    return lit / max(weights, vec3<f32>(1e-8));
}

// Burley's transmittance through `thickness_mm` per channel.
fn skin_transmittance(thickness_mm: f32) -> vec3<f32> {
    let x = thickness_mm / SKIN_SCATTER_MM;
    return 0.25 * (exp(-x) + 3.0 * exp(-x / 3.0));
}

// The falloff table's value (`PS_AreaLightIlluminance`, traced): the
// illuminance at cosine `c` from a spherical light of angular radius
// with sin² `sin2`, cut by the horizon, over the illuminance it gives when
// wholly above it (so N·L where it is).
fn sphere_light_falloff(c_in: f32, sin2: f32) -> f32 {
    let c = clamp(c_in, -0.999, 0.999);
    if c * c > sin2 {
        return max(c, 0.0);
    }
    let sin_t = sqrt(1.0 - c * c);
    let cot_a = sqrt(1.0 / sin2 - 1.0);
    let x = c / sin_t * cot_a;
    let y = sqrt(max(1.0 - x * x, 0.0)) * sin_t;
    let e = (sin2 * (c * (PI - acos(clamp(x, -1.0, 1.0))) - y * cot_a) + atan(y / cot_a)) / PI;
    return max(e, 0.0) / sin2;
}

// The light through skin from `l` toward `v` (before the albedo), with
// the falloff table's second channel in skin's row about the far side.
fn skin_transmission(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let phase = 0.75 * pow(1.25 + dot(l, v), -1.5) + 2.0;
    let behind = sphere_light_falloff(-dot(n, l), SKIN_BACK_LIGHT_SIN2);
    let thickness_mm = 2000.0 * ped_state.radius;
    return 0.17182007 * skin_transmittance(thickness_mm) * phase * behind;
}

// Estevez and Kulla's fit of the sheen's shadowing exponent at `x`
// (a cosine, below a half) for the blend `p` of its roughness ends.
fn sheen_fit(x: f32, p: f32) -> f32 {
    let a = 25.3245 - 3.7771988 * p;
    let b = 3.32435 + 0.50551987 * p;
    let c = 0.16801 + 0.030220002 * p;
    let d = -1.27393 - 0.70367 * p;
    let e = -4.85967 + 0.5391302 * p;
    return a / (1.0 + b * pow(max(x, 1e-6), c)) + d * x + e;
}

// The sheen's Lambda at the cosine `x`: the fit below a half, mirrored
// about it above.
fn sheen_lambda(x: f32, p: f32) -> f32 {
    if x < 0.5 {
        return exp(sheen_fit(x, p));
    }
    return exp(2.0 * sheen_fit(0.5, p) - sheen_fit(1.0 - x, p));
}

// A garment's sheen from `l` toward `v` (with N·L), in its colour.
fn cloth_sheen(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let nol = clamp(dot(n, l), 0.0, 1.0);
    let nov = clamp(abs(dot(n, v)), 1e-4, 1.0);
    if nol <= 0.0 {
        return vec3<f32>(0.0);
    }
    let h = normalize(l + v);
    let noh = clamp(dot(n, h), 0.0, 1.0);
    let a = max(0.001, CLOTH_SHEEN_ROUGHNESS * CLOTH_SHEEN_ROUGHNESS);
    let p = 1.0 - (1.0 - a) * (1.0 - a);
    let sin_h = sqrt(max(0.0, 1.0 - noh * noh));
    let d = (2.0 + 1.0 / a) * pow(sin_h, 1.0 / a) / (2.0 * PI);
    let visibility = 1.0 / ((1.0 + sheen_lambda(nov, p) + sheen_lambda(nol, p)) * 4.0 * nov * nol);
    return ped_state.sheen * d * visibility * nol;
}

// The hook in the scene's BRDF: the standard lobes `standard` of a light
// from `l`, a garment's sheen added, or skin's lobes in their place.
fn peds_light(standard: Lobes, s: Surface, l: vec3<f32>, v: vec3<f32>) -> Lobes {
    if any(ped_state.sheen > vec3<f32>(0.0)) {
        var out = standard;
        out.specular += cloth_sheen(s.normal, l, v);
        return out;
    }
    if ped_state.skin < 0.5 {
        return standard;
    }
    let first = skin_lobe(s, l, v, SKIN_ROUGHNESS);
    let second = skin_lobe(s, l, v, SKIN_SECOND_ROUGHNESS);
    var out: Lobes;
    out.specular = mix(first.specular, second.specular, SKIN_SECOND_LOBE);
    let kept = vec3<f32>(1.0) - mix(first.fresnel, second.fresnel, SKIN_SECOND_LOBE);
    out.diffuse = kept / PI * skin_diffusion(s.normal, l, ped_state.radius) + skin_transmission(s.normal, l, v);
    return out;
}

// The sky's reflection on skin: its two lobes' prefiltered light, by the
// title's environment table, mixed as the direct light's.
fn skin_sky_specular(r: vec3<f32>, nov: f32, f0: vec3<f32>) -> vec3<f32> {
    let f90 = f90_of(f0);
    let first = env_terms(nov, SKIN_ROUGHNESS);
    let second = env_terms(nov, SKIN_SECOND_ROUGHNESS);
    let a = sky_specular(r, SKIN_ROUGHNESS) * (f0 * first.x + vec3<f32>(f90 * first.y));
    let b = sky_specular(r, SKIN_SECOND_ROUGHNESS) * (f0 * second.x + vec3<f32>(f90 * second.y));
    return mix(a, b, SKIN_SECOND_LOBE);
}

// ---- The eyes' iris under the cornea ----
//
// The title's eye program (`ped_standard_eye`'s `PS_DeferredPedTexturedNC`,
// read in its translation) reads the iris at coordinates moved from the
// texture's middle: the offset from (0.5, 0.5) plus the view's slant
// across the surface times a depth (an affine term per character), held
// within the iris's radius (0.20833 of the texture, traced), then scaled
// for the pupil's size (per character; not done here). So the iris lies
// below the cornea and moves against it as the eye turns. The cornea's
// reflection is the scene's clear coat (reflectance 0.02 rising to 1 at
// grazing angles, as the title's eye lighting takes it). Its tear film's
// thin-film colour (a spectral table built at run time) is not drawn.

// The iris's radius in the eye's texture (traced).
const EYE_IRIS_RADIUS: f32 = 0.20833;
// The iris's depth under the cornea at its middle, in texture units per
// unit of the view's slant (a stand-in for the title's per-character
// term).
const EYE_IRIS_DEPTH: f32 = 0.05;

// The eye texture's coordinates for the iris seen through the cornea at
// `uv` (an eye's part only; the place, normal and tangent of the pixel).
// Called where the flow is uniform (it takes derivatives).
fn eye_uv(uv: vec2<f32>, world: vec3<f32>, normal: vec3<f32>, tangent: vec4<f32>) -> vec2<f32> {
    let dp1 = dpdx(world);
    let dp2 = dpdy(world);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    if part.family != EYE || !has(0u) {
        return uv;
    }
    let n = normalize(normal);
    // The texture's frame on the surface: the mesh's tangent, else the
    // one its coordinates make across the screen.
    var t: vec3<f32>;
    var b: vec3<f32>;
    if dot(tangent.xyz, tangent.xyz) > 0.25 {
        t = normalize(tangent.xyz - n * dot(n, tangent.xyz));
        b = cross(n, t) * select(1.0, -1.0, tangent.w < 0.0);
    } else {
        let dp2perp = cross(dp2, n);
        let dp1perp = cross(n, dp1);
        t = normalize(dp2perp * duv1.x + dp1perp * duv2.x + vec3<f32>(1e-9));
        b = -normalize(dp2perp * duv1.y + dp1perp * duv2.y + vec3<f32>(1e-9));
    }
    let v = normalize(frame.eye.xyz - world);
    let from_middle = uv - vec2<f32>(0.5);
    let r = length(from_middle) / EYE_IRIS_RADIUS;
    if r >= 1.0 {
        return uv;
    }
    // Deepest at the middle, none at the iris's rim; v grows down the
    // texture, against the bitangent.
    let depth = EYE_IRIS_DEPTH * (1.0 - r * r);
    var moved = from_middle - vec2<f32>(dot(v, t), -dot(v, b)) * depth;
    let reach = length(moved);
    if reach > EYE_IRIS_RADIUS {
        moved *= EYE_IRIS_RADIUS / reach;
    }
    return vec2<f32>(0.5) + moved;
}

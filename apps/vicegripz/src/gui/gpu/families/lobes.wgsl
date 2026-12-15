// ---- The special looks' lobes ----
//
// The title lights its special looks (retroreflection, clear coat,
// anisotropy, ...) by separate tiled-lighting programs, picked per pixel by a
// material id in the G-buffer; each is the standard program with one lobe
// changed or added. Here they are added where the scene's BRDF is
// evaluated for each light (`sun_light`, one hook: `lobes_light`), from a
// state set once per pixel before the lighting (`lobes_begin`); the clear
// coat is laid over the lit colour (`coat_over`).
//
// A part takes a lobe by its translated program (bit 30, the number in
// row 13's w, `families/interior.wgsl`), or by its family's values
// (the clear coat of the families in `scene.wgsl`). The characters' lobes
// (skin, eyes, hair, garments' sheen) are the character shaders'.

const XLATE_RETROREFLECTION: u32 = 2u;
const XLATE_ANISOTROPY: u32 = 3u;
const XLATE_IRIDESCENCE: u32 = 4u;

// What the lobes take per pixel: the retroreflector's mask, the
// anisotropy's strength and direction (0 where the part has none).
struct LobeState {
    retroreflection: f32,
    // A thin film's thickness in nanometres (0 none) and index.
    film: f32,
    film_index: f32,
    anisotropy: f32,
    // The direction the highlight stretches along (a unit vector square
    // to the normal) and the one across it.
    along: vec3<f32>,
    across: vec3<f32>,
}

// What `lobes_begin` reads: the colour's coordinates, the packed map's
// alpha, the shading normal and the mesh's tangent (the bitangent's sign
// fourth; 0 where the mesh has none).
struct LobeInput {
    uv: vec2<f32>,
    packed_alpha: f32,
    normal: vec3<f32>,
    tangent: vec4<f32>,
}
// Zero at the start of every invocation (a private variable's start
// value), so a pixel that never reaches `lobes_begin` takes no lobe; every
// path to `sun_light` (`shade`, from `fs_main` and `fs_transmit`) sets it
// first.
var<private> lobe_state: LobeState;

// The retroreflector's mask (traced in `standard_retroreflection`'s
// deferred program, written to the G-buffer's target2.w): its mask
// texture's red, else the packed map's alpha inverted, over a threshold,
// plus a bias (row 4: the bias, the threshold, whether it reflects back
// whole, a decal's paint, whether the mask texture is named).
fn retroreflection_mask(mask: vec4<f32>, packed_alpha: f32) -> f32 {
    if xlate_program() != XLATE_RETROREFLECTION {
        return 0.0;
    }
    let terms = record.uber.contrast;
    if terms.z > 0.5 {
        return 1.0;
    }
    if terms.w > 0.5 && textureDimensions(material_textures[record.maps.normal0]).x > 1u {
        return mask.r;
    }
    return clamp(terms.x + clamp(1.0 - packed_alpha - terms.y, 0.0, 1.0), 0.0, 1.0);
}

// Sets the lobes' state for this pixel.
fn lobes_begin(input: LobeInput) {
    // The lobe's texture, read where the flow is uniform (a four-layer
    // slot: these materials have no layers), at the coordinates scaled by
    // the anisotropy's tiling (1 for the others).
    let terms = record.uber.contrast;
    let scale = select(vec2<f32>(1.0), terms.yz, xlate_program() == XLATE_ANISOTROPY);
    let texel = textureSampleBias(material_textures[record.maps.normal0], linear_repeat, input.uv * scale, frame.temporal.y);
    lobe_state.retroreflection = retroreflection_mask(texel, input.packed_alpha);
    iridescence_begin(texel);
    anisotropy_begin(texel, input.normal, input.tangent);
}

// The anisotropy (traced in `standard_anisotropy`'s deferred program,
// which hands its direction and strength to the lighting in target5.xy):
// the tangent turned about the normal by the material's turn (row 4's x,
// in half turns), the strength its texture's blue (row 4: the turn, the
// texture's tiling xy, whether it is named; else a half).
fn anisotropy_begin(texel: vec4<f32>, n: vec3<f32>, tangent: vec4<f32>) {
    lobe_state.anisotropy = 0.0;
    if xlate_program() != XLATE_ANISOTROPY {
        return;
    }
    let terms = record.uber.contrast;
    var t = tangent.xyz - n * dot(n, tangent.xyz);
    if dot(t, t) < 1e-10 {
        t = cross(vec3<f32>(0.0, 0.0, 1.0), n) + vec3<f32>(1e-3, 0.0, 0.0);
    }
    t = normalize(t);
    let b = cross(n, t) * select(1.0, -1.0, tangent.w < 0.0);
    let turn = terms.x * PI;
    lobe_state.along = normalize(t * cos(turn) + b * sin(turn));
    lobe_state.across = cross(n, lobe_state.along);
    let named = terms.w > 0.5 && textureDimensions(material_textures[record.maps.normal0]).x > 1u;
    lobe_state.anisotropy = select(0.5, texel.b, named);
}

// The anisotropic GGX lobe (Burley's widths along and across, Heitz's
// height-correlated visibility) in place of the standard one.
fn anisotropic_specular(s: Surface, l: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let n = s.normal;
    let nol = clamp(dot(n, l), 0.0, 1.0);
    let nov = clamp(abs(dot(n, v)), 1e-4, 1.0);
    if nol <= 0.0 {
        return vec3<f32>(0.0);
    }
    let h = normalize(l + v);
    let t = lobe_state.along;
    let b = lobe_state.across;
    let a = max(0.001, s.roughness * s.roughness);
    let k = clamp(lobe_state.anisotropy, -0.95, 0.95);
    let at = max(a * (1.0 + k), 0.001);
    let ab = max(a * (1.0 - k), 0.001);
    let th = dot(t, h) / at;
    let bh = dot(b, h) / ab;
    let noh = clamp(dot(n, h), 0.0, 1.0);
    let d_term = th * th + bh * bh + noh * noh;
    let d = 1.0 / (PI * at * ab * d_term * d_term);
    let lambda_v = nol * length(vec3<f32>(at * dot(t, v), ab * dot(b, v), nov));
    let lambda_l = nov * length(vec3<f32>(at * dot(t, l), ab * dot(b, l), nol));
    let visibility = 0.5 / max(lambda_v + lambda_l, 1e-5);
    let f = f_schlick(s.f0, f90_of(s.f0), clamp(dot(v, h), 0.0, 1.0));
    return f * d * visibility * nol;
}

// A glass-bead retroreflector (the title's RETROREFLECTION lobe in its
// tiled lighting, traced: the evaluator's retro-decal note, 6.2): a GGX
// distribution in the angle between the light and the eye (it peaks
// where the light sits at the eye) of a fixed width, not the surface's
// roughness; the Smith masking of the light refracted into the beads
// (index 1.5) twice, and of the light and the eye; the cover's
// transmittance both ways (Schlick's at 0.04); over pi, tinted by the
// albedo. The title's strength on it (its weather table's [300]) is 1.
fn retroreflection_lobe(s: Surface, l: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let n = s.normal;
    let nol = clamp(dot(n, l), 0.0, 1.0);
    if nol <= 0.0 {
        return vec3<f32>(0.0);
    }
    let nov = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let toward_eye = clamp(dot(l, v), 0.0, 1.0);
    let width2 = RETRO_WIDTH * RETRO_WIDTH;
    let spread = toward_eye * toward_eye * (width2 - 1.0) + 1.0;
    let distribution = width2 / (spread * spread);
    let refracted = max(1e-4, 1.0 - (1.0 - nol * nol) / 2.25);
    let masking = retro_masking(refracted) * retro_masking(refracted) * retro_masking(nol * nol) * retro_masking(nov * nov);
    let through = 0.96 * (1.0 - pow(1.0 - nov, 5.0)) * 0.96 * (1.0 - pow(1.0 - nol, 5.0));
    return s.albedo * (through * nol * distribution * masking / (nov * PI));
}

// The retroreflector's lobe width: the square of the title's weather
// table's [292] (0.75, measured in the captured frames), for every light.
const RETRO_WIDTH: f32 = 0.5625;

// The Smith masking of one direction of squared cosine `cos2` at the
// retroreflector's width.
fn retro_masking(cos2: f32) -> f32 {
    return 2.0 / (1.0 + sqrt(1.0 + RETRO_WIDTH * RETRO_WIDTH * (1.0 - cos2) / cos2));
}

// The hook in the scene's BRDF: the standard lobes `standard` of a light
// from `l` with the special lobes the pixel takes added.
fn lobes_light(standard: Lobes, s: Surface, l: vec3<f32>, v: vec3<f32>) -> Lobes {
    var out = standard;
    if lobe_state.anisotropy != 0.0 {
        out.specular = anisotropic_specular(s, l, v);
    }
    if lobe_state.film > 0.0 {
        out.specular = iridescent_specular(s, l, v);
    }
    if lobe_state.retroreflection > 0.0 {
        out.specular += lobe_state.retroreflection * retroreflection_lobe(s, l, v);
    }
    return out;
}

// A thin film over the surface (traced in `standard_iridescence`'s
// deferred program: the thickness its texture's red raised to an
// exponent times a thickness, the film's index handed over as (index -
// 1) / 2). Row 4: the thickness (in hundreds of nanometres, our reading of
// its scale), the exponent, the index, whether the texture is named.
fn iridescence_begin(texel: vec4<f32>) {
    lobe_state.film = 0.0;
    if xlate_program() != XLATE_IRIDESCENCE {
        return;
    }
    let terms = record.uber.contrast;
    let named = terms.w > 0.5 && textureDimensions(material_textures[record.maps.normal0]).x > 1u;
    let map = select(1.0, pow(max(texel.r, 1e-4), terms.y), named);
    lobe_state.film = max(terms.x * map * 100.0, 0.0);
    lobe_state.film_index = max(terms.z, 1.0);
}

// Belcour and Barla's thin-film interference (2017): the response of the
// eye's three cones to a path difference `opd` (nanometres) shifted by
// `shift`, as linear sRGB (their Gaussian fit of the CIE functions).
fn film_sensitivity(opd: f32, shift: vec3<f32>) -> vec3<f32> {
    let phase = 2.0 * PI * opd * 1e-9;
    let value = vec3<f32>(5.4856e-13, 4.4201e-13, 5.2481e-13);
    let place = vec3<f32>(1.6810e+06, 1.7953e+06, 2.2084e+06);
    let spread = vec3<f32>(4.3278e+09, 9.3046e+09, 6.6121e+09);
    var xyz = value * sqrt(2.0 * PI * spread) * cos(place * phase + shift) * exp(-phase * phase * spread);
    xyz.x += 9.7470e-14 * sqrt(2.0 * PI * 4.5282e+09) * cos(2.2399e+06 * phase + shift.x) * exp(-4.5282e+09 * phase * phase);
    xyz /= 1.0685e-7;
    let to_srgb = mat3x3<f32>(
        vec3<f32>(3.2404542, -0.9692660, 0.0556434),
        vec3<f32>(-1.5371385, 1.8760108, -0.2040259),
        vec3<f32>(-0.4985314, 0.0415560, 1.0572252),
    );
    return to_srgb * xyz;
}

// The reflectance of a film of `thickness` nm and index `film_index` in air
// over a base of reflectance `f0`, at the cosine `cos_air` (Belcour and
// Barla: Airy's sum to the second order, the interfaces by Schlick).
fn film_fresnel(cos_air: f32, thickness: f32, film_index: f32, f0: vec3<f32>) -> vec3<f32> {
    // The film fades out below 30 nm.
    let index = mix(1.0, film_index, smoothstep(0.0, 30.0, thickness));
    let sin2_film = (1.0 - cos_air * cos_air) / (index * index);
    if sin2_film >= 1.0 {
        return vec3<f32>(1.0);
    }
    let cos_film = sqrt(1.0 - sin2_film);
    let r0_top = ((index - 1.0) / (index + 1.0)) * ((index - 1.0) / (index + 1.0));
    let r_top = r0_top + (1.0 - r0_top) * pow(1.0 - cos_air, 5.0);
    let t_top = 1.0 - r_top;
    let root = sqrt(clamp(f0, vec3<f32>(0.0), vec3<f32>(0.99)));
    let base_index = (1.0 + root) / (1.0 - root);
    let r0_base = ((base_index - index) / (base_index + index)) * ((base_index - index) / (base_index + index));
    let r_base = r0_base + (1.0 - r0_base) * pow(1.0 - cos_film, 5.0);
    // Phase: a half turn for light inside the film off its upper side
    // (Belcour and Barla's pi - phi12), another off the base where the
    // base's index is higher than the film's.
    let shift = vec3<f32>(PI) + select(vec3<f32>(0.0), vec3<f32>(PI), base_index > vec3<f32>(index));
    let opd = 2.0 * index * thickness * cos_film;
    let r_both = clamp(r_top * r_base, vec3<f32>(1e-5), vec3<f32>(0.9999));
    let r_root = sqrt(r_both);
    let once = t_top * t_top * r_base / (1.0 - r_both);
    var sum = r_top + once;
    var order = once - t_top;
    for (var m = 1; m <= 2; m++) {
        order *= r_root;
        sum += order * 2.0 * film_sensitivity(f32(m) * opd, f32(m) * shift);
    }
    return max(sum, vec3<f32>(0.0));
}

// The standard GGX lobe with the film's reflectance in place of Schlick's.
fn iridescent_specular(s: Surface, l: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let n = s.normal;
    let nol = clamp(dot(n, l), 0.0, 1.0);
    let nov = clamp(abs(dot(n, v)), 1e-4, 1.0);
    let h = normalize(l + v);
    let a = max(0.001, s.roughness * s.roughness);
    let f = film_fresnel(clamp(dot(v, h), 0.0, 1.0), lobe_state.film, lobe_state.film_index, s.f0);
    return f * d_ggx(clamp(dot(n, h), 0.0, 1.0), a) * v_smith(nov, nol, a) * nol;
}

// A clear coat's reflectance at normal incidence, as the scene drew it
// (the CLEARCOAT program's own terms are not traced yet).
const COAT_F0: f32 = 0.02;

// A clear coat of strength `coat` and roughness `coat_roughness` over the
// lit colour `base` (the title's CLEARCOAT lobe): a GGX lobe of the sun
// (`sun`, its light with the shadow) and of the sky (`sky` its strength)
// on the coat's normal `normal`, the coat's own Fresnel taking its share
// of the light from what lies under it.
fn coat_over(base: vec3<f32>, coat: f32, coat_roughness: f32, normal: vec3<f32>, v: vec3<f32>, l: vec3<f32>, sun: vec3<f32>, sky: f32, occlusion: f32) -> vec3<f32> {
    return coat_over_f0(base, coat, COAT_F0, coat_roughness, normal, v, l, sun, sky, occlusion);
}

// The same with the coat's reflectance at normal incidence `f0` (a
// vehicle's paint states 0.04 or 0.08: feed 75 §3).
fn coat_over_f0(base: vec3<f32>, coat: f32, f0: f32, coat_roughness: f32, normal: vec3<f32>, v: vec3<f32>, l: vec3<f32>, sun: vec3<f32>, sky: f32, occlusion: f32) -> vec3<f32> {
    let h = normalize(l + v);
    let voh = clamp(dot(v, h), 0.0, 1.0);
    let fc = f0 + (1.0 - f0) * pow(1.0 - voh, 5.0);
    let nol = clamp(dot(normal, l), 0.0, 1.0);
    let nov = clamp(abs(dot(normal, v)), 1e-4, 1.0);
    let a = max(0.001, coat_roughness * coat_roughness);
    let coat_sun = fc * d_ggx(clamp(dot(normal, h), 0.0, 1.0), a) * v_smith(nov, nol, a) * nol * sun;
    let fv = f0 + (1.0 - f0) * pow(1.0 - nov, 5.0);
    let coat_sky = sky_specular(reflect(-v, normal), coat_roughness) * fv * sky * mix(0.5, 1.0, occlusion);
    return base * (1.0 - fv * coat) + (coat_sun + coat_sky) * coat;
}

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

// What the lobes take per pixel: the retroreflector's mask, the
// anisotropy's strength and direction (0 where the part has none).
struct LobeState {
    retroreflection: f32,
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
// plus a bias (row 4: the bias, the threshold, 0, whether the mask
// texture is named).
fn retroreflection_mask(mask: vec4<f32>, packed_alpha: f32) -> f32 {
    if xlate_program() != XLATE_RETROREFLECTION {
        return 0.0;
    }
    let terms = uber.contrast;
    if terms.w > 0.5 && textureDimensions(t_normal0).x > 1u {
        return mask.r;
    }
    return clamp(terms.x + clamp(1.0 - packed_alpha - terms.y, 0.0, 1.0), 0.0, 1.0);
}

// Sets the lobes' state for this pixel.
fn lobes_begin(input: LobeInput) {
    // The lobe's texture, read where the flow is uniform (a four-layer
    // slot: these materials have no layers), at the coordinates scaled by
    // the anisotropy's tiling (1 for the others).
    let terms = uber.contrast;
    let scale = select(vec2<f32>(1.0), terms.yz, xlate_program() == XLATE_ANISOTROPY);
    let texel = textureSample(t_normal0, linear_repeat, input.uv * scale);
    lobe_state.retroreflection = retroreflection_mask(texel, input.packed_alpha);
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
    let terms = uber.contrast;
    var t = tangent.xyz - n * dot(n, tangent.xyz);
    if dot(t, t) < 1e-10 {
        t = cross(vec3<f32>(0.0, 0.0, 1.0), n) + vec3<f32>(1e-3, 0.0, 0.0);
    }
    t = normalize(t);
    let b = cross(n, t) * select(1.0, -1.0, tangent.w < 0.0);
    let turn = terms.x * PI;
    lobe_state.along = normalize(t * cos(turn) + b * sin(turn));
    lobe_state.across = cross(n, lobe_state.along);
    let named = terms.w > 0.5 && textureDimensions(t_normal0).x > 1u;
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

// A glass-bead retroreflector (the title's RETROREFLECTION lobe, traced):
// light is bent into the beads' cover (Snell, index 1.5), sent back the
// way it came and bent out again. The lobe is the GGX distribution about
// the refracted view's mirror (it peaks where the light comes from the
// eye), with the Smith visibility on the refracted directions and the
// cover's transmittance both ways (Schlick's at 0.04), tinted by the
// albedo. The title's polynomial fits of the multiple scattering are left
// out.
fn retroreflection_lobe(s: Surface, l: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let n = s.normal;
    let nol = dot(n, l);
    let nov = dot(n, v);
    if nol <= 0.0 || nov <= 0.0 {
        return vec3<f32>(0.0);
    }
    // The refracted cosines (1 - sin² / 1.5²) and directions (the part
    // along the surface shrunk by the index), toward the outside.
    let cos_l = sqrt(max(0.0, 1.0 - (1.0 - nol * nol) * 0.44444448));
    let cos_v = sqrt(max(0.0, 1.0 - (1.0 - nov * nov) * 0.44444448));
    let inner_l = normalize(n * cos_l + (l - n * nol) / 1.5);
    let inner_v = normalize(n * cos_v + (v - n * nov) / 1.5);
    let back = 2.0 * cos_v * n - inner_v;
    let h = normalize(inner_l + back);
    let a = max(0.001, s.roughness * s.roughness);
    let through = 0.96 * (1.0 - pow(1.0 - nol, 5.0)) * 0.96 * (1.0 - pow(1.0 - nov, 5.0));
    return s.albedo * d_ggx(clamp(dot(n, h), 0.0, 1.0), a) * v_smith(cos_v, cos_l, a) * through * nol;
}

// The hook in the scene's BRDF: the standard lobes `standard` of a light
// from `l` with the special lobes the pixel takes added.
fn lobes_light(standard: Lobes, s: Surface, l: vec3<f32>, v: vec3<f32>) -> Lobes {
    var out = standard;
    if lobe_state.anisotropy != 0.0 {
        out.specular = anisotropic_specular(s, l, v);
    }
    if lobe_state.retroreflection > 0.0 {
        out.specular += lobe_state.retroreflection * retroreflection_lobe(s, l, v);
    }
    return out;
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
    let h = normalize(l + v);
    let voh = clamp(dot(v, h), 0.0, 1.0);
    let fc = COAT_F0 + (1.0 - COAT_F0) * pow(1.0 - voh, 5.0);
    let nol = clamp(dot(normal, l), 0.0, 1.0);
    let nov = clamp(abs(dot(normal, v)), 1e-4, 1.0);
    let a = max(0.001, coat_roughness * coat_roughness);
    let coat_sun = fc * d_ggx(clamp(dot(normal, h), 0.0, 1.0), a) * v_smith(nov, nol, a) * nol * sun;
    let fv = COAT_F0 + (1.0 - COAT_F0) * pow(1.0 - nov, 5.0);
    let coat_sky = sky_specular(reflect(-v, normal), coat_roughness) * fv * sky * mix(0.5, 1.0, occlusion);
    return base * (1.0 - fv * coat) + (coat_sun + coat_sky) * coat;
}

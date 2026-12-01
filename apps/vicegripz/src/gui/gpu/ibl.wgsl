// The sky as light, made on the GPU: a procedural clear sky (the sun's
// disc left out: the sun is drawn as its own light), or the timecycle's
// sky and lit ground (`sky.wgsl`'s surroundings, the `_table` entry
// points, made again as the hour changes), its irradiance, its reflection prefiltered for each roughness, and the
// table of the environment's reflectance by the integrator the title's
// own (`PS_IntegrateEnvBRDF`) uses: GGX samples with the
// height-correlated Smith visibility, Schlick's Fresnel split into a
// scale and a bias, the renormalised Burley diffuse, and a sheen lobe.

struct Params {
    // xyz toward the sun.
    sun: vec4<f32>,
    // The roughness of the mip being made.
    roughness: f32,
    // The side of the face being made, in texels.
    size: u32,
    samples: u32,
    pad: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var cube_out: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(2) var table_out: texture_storage_2d<rgba16float, write>;
// The surroundings as a latitude-longitude table (`sky.wgsl`).
@group(0) @binding(3) var surroundings: texture_2d<f32>;
@group(0) @binding(4) var surroundings_sampler: sampler;

const PI: f32 = 3.14159265;

// The sky's radiance toward `d` (z up), in the scene's units.
fn sky(d: vec3<f32>) -> vec3<f32> {
    let sun = normalize(params.sun.xyz);
    let up = clamp(d.z, -1.0, 1.0);
    let zenith = vec3<f32>(0.16, 0.34, 0.80);
    let horizon = vec3<f32>(0.70, 0.80, 0.95);
    let above = mix(horizon, zenith, pow(clamp(up, 0.0, 1.0), 0.45));
    // The ground: a warm grey lit by the sun and the sky.
    let ground = vec3<f32>(0.20, 0.18, 0.16);
    var c = mix(ground, above, smoothstep(-0.06, 0.02, up));
    // The glow about the sun and the brighter horizon toward it.
    let toward = max(dot(d, sun), 0.0);
    c += vec3<f32>(1.0, 0.85, 0.6) * (pow(toward, 32.0) * 0.6 + pow(toward, 4.0) * 0.12) * smoothstep(-0.05, 0.05, up);
    return c;
}

// The direction of texel `p` of cube face `face`.
fn cube_direction(face: u32, p: vec2<u32>, size: u32) -> vec3<f32> {
    let uv = (vec2<f32>(p) + 0.5) / f32(size) * 2.0 - 1.0;
    var d: vec3<f32>;
    switch face {
        case 0u: { d = vec3<f32>(1.0, -uv.y, -uv.x); }
        case 1u: { d = vec3<f32>(-1.0, -uv.y, uv.x); }
        case 2u: { d = vec3<f32>(uv.x, 1.0, uv.y); }
        case 3u: { d = vec3<f32>(uv.x, -1.0, -uv.y); }
        case 4u: { d = vec3<f32>(uv.x, -uv.y, 1.0); }
        default: { d = vec3<f32>(-uv.x, -uv.y, -1.0); }
    }
    return normalize(d);
}

fn hammersley(i: u32, n: u32) -> vec2<f32> {
    var b = i;
    b = (b << 16u) | (b >> 16u);
    b = ((b & 0x55555555u) << 1u) | ((b & 0xAAAAAAAAu) >> 1u);
    b = ((b & 0x33333333u) << 2u) | ((b & 0xCCCCCCCCu) >> 2u);
    b = ((b & 0x0F0F0F0Fu) << 4u) | ((b & 0xF0F0F0F0u) >> 4u);
    b = ((b & 0x00FF00FFu) << 8u) | ((b & 0xFF00FF00u) >> 8u);
    return vec2<f32>(f32(i) / f32(n), f32(b) * 2.3283064365386963e-10);
}

// A frame about `n`: its tangent and bitangent.
fn frame_of(n: vec3<f32>) -> mat3x3<f32> {
    let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.z) < 0.999);
    let t = normalize(cross(up, n));
    let b = cross(n, t);
    return mat3x3<f32>(t, b, n);
}

// A half vector about z with the GGX distribution of `a` (= roughness²).
fn ggx_half(xi: vec2<f32>, a: f32) -> vec3<f32> {
    let phi = 2.0 * PI * xi.x;
    let cos2 = (1.0 - xi.y) / (1.0 + (a * a - 1.0) * xi.y);
    let c = sqrt(cos2);
    let s = sqrt(1.0 - cos2);
    return vec3<f32>(s * cos(phi), s * sin(phi), c);
}

// The `i`th of `n` directions about the third axis of `basis`, spread by
// the cosine.
fn cosine_direction(basis: mat3x3<f32>, i: u32, n: u32) -> vec3<f32> {
    let xi = hammersley(i, n);
    let r = sqrt(xi.y);
    let phi = 2.0 * PI * xi.x;
    return basis * vec3<f32>(r * cos(phi), r * sin(phi), sqrt(max(0.0, 1.0 - xi.y)));
}

// The `i`th of `n` directions of light about the mirror direction `n_dir`
// for roughness `a` (= roughness²), and its weight (zero below).
fn mirror_direction(n_dir: vec3<f32>, basis: mat3x3<f32>, i: u32, n: u32, a: f32) -> vec4<f32> {
    let h = basis * ggx_half(hammersley(i, n), a);
    let l = 2.0 * dot(n_dir, h) * h - n_dir;
    return vec4<f32>(l, max(dot(n_dir, l), 0.0));
}

// The timecycle's surroundings toward `d`.
fn surroundings_toward(d: vec3<f32>) -> vec3<f32> {
    let u = fract(atan2(d.y, d.x) / (2.0 * PI) + 1.0);
    let v = 0.5 - asin(clamp(d.z, -1.0, 1.0)) / PI;
    return textureSampleLevel(surroundings, surroundings_sampler, vec2<f32>(u, v), 0.0).rgb;
}

// The mean of the sky's radiance over the hemisphere about the texel's
// direction, weighted by the cosine (what a white Lambert surface sends
// back).
@compute @workgroup_size(8, 8, 1)
fn cs_irradiance(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.size || id.y >= params.size {
        return;
    }
    let n = cube_direction(id.z, id.xy, params.size);
    let basis = frame_of(n);
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < params.samples; i++) {
        sum += sky(cosine_direction(basis, i, params.samples));
    }
    textureStore(cube_out, id.xy, id.z, vec4<f32>(sum / f32(params.samples), 1.0));
}

// As `cs_irradiance`, of the timecycle's surroundings.
@compute @workgroup_size(8, 8, 1)
fn cs_irradiance_table(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.size || id.y >= params.size {
        return;
    }
    let n = cube_direction(id.z, id.xy, params.size);
    let basis = frame_of(n);
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < params.samples; i++) {
        sum += surroundings_toward(cosine_direction(basis, i, params.samples));
    }
    textureStore(cube_out, id.xy, id.z, vec4<f32>(sum / f32(params.samples), 1.0));
}

// The sky seen in a mirror of this roughness (normal, view and
// reflection taken alike), GGX samples weighted by their cosine.
@compute @workgroup_size(8, 8, 1)
fn cs_prefilter(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.size || id.y >= params.size {
        return;
    }
    let n = cube_direction(id.z, id.xy, params.size);
    if params.roughness < 0.01 {
        textureStore(cube_out, id.xy, id.z, vec4<f32>(sky(n), 1.0));
        return;
    }
    let basis = frame_of(n);
    let a = max(0.001, params.roughness * params.roughness);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var i = 0u; i < params.samples; i++) {
        let l = mirror_direction(n, basis, i, params.samples, a);
        sum += sky(l.xyz) * l.w;
        weight += l.w;
    }
    textureStore(cube_out, id.xy, id.z, vec4<f32>(sum / max(weight, 1e-4), 1.0));
}

// As `cs_prefilter`, of the timecycle's surroundings.
@compute @workgroup_size(8, 8, 1)
fn cs_prefilter_table(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.size || id.y >= params.size {
        return;
    }
    let n = cube_direction(id.z, id.xy, params.size);
    if params.roughness < 0.01 {
        textureStore(cube_out, id.xy, id.z, vec4<f32>(surroundings_toward(n), 1.0));
        return;
    }
    let basis = frame_of(n);
    let a = max(0.001, params.roughness * params.roughness);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var i = 0u; i < params.samples; i++) {
        let l = mirror_direction(n, basis, i, params.samples, a);
        sum += surroundings_toward(l.xyz) * l.w;
        weight += l.w;
    }
    textureStore(cube_out, id.xy, id.z, vec4<f32>(sum / max(weight, 1e-4), 1.0));
}

fn v_smith(nov: f32, nol: f32, a: f32) -> f32 {
    let a2 = a * a;
    return 0.5 / max(nol * sqrt(nov * nov * (1.0 - a2) + a2) + nov * sqrt(nol * nol * (1.0 - a2) + a2), 1e-6);
}

// The table: x the reflectance at normal incidence's scale, y the bias
// (times the reflectance at grazing angles), z the diffuse's integral, w
// the sheen's; across, the cosine of the view; down, the perceptual
// roughness.
@compute @workgroup_size(8, 8, 1)
fn cs_table(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.size || id.y >= params.size {
        return;
    }
    let nov = max((f32(id.x) + 0.5) / f32(params.size), 1e-3);
    let roughness = (f32(id.y) + 0.5) / f32(params.size);
    let a = max(0.001, roughness * roughness);
    let v = vec3<f32>(sqrt(1.0 - nov * nov), 0.0, nov);
    var scale = 0.0;
    var bias = 0.0;
    var diffuse = 0.0;
    var sheen = 0.0;
    let n = params.samples;
    for (var i = 0u; i < n; i++) {
        let xi = hammersley(i, n);
        // Specular: GGX half vectors.
        let h = ggx_half(xi, a);
        let l = 2.0 * dot(v, h) * h - v;
        let nol = clamp(l.z, 0.0, 1.0);
        let noh = clamp(h.z, 0.0, 1.0);
        let voh = clamp(dot(v, h), 0.0, 1.0);
        if nol > 0.0 {
            let g = v_smith(nov, nol, a) * nol * voh / max(noh, 1e-4) * 4.0;
            let fc = pow(1.0 - voh, 5.0);
            scale += (1.0 - fc) * g;
            bias += fc * g;
        }
        // Diffuse: cosine-weighted light directions.
        let r = sqrt(xi.y);
        let phi = 2.0 * PI * xi.x;
        let ld = vec3<f32>(r * cos(phi), r * sin(phi), sqrt(max(0.0, 1.0 - xi.y)));
        let hd = normalize(v + ld);
        let lohd = clamp(dot(ld, hd), 0.0, 1.0);
        let nold = clamp(ld.z, 0.0, 1.0);
        let fd90 = a * (0.5 + 2.0 * lohd * lohd);
        let fl = pow(1.0 - nold, 5.0);
        let fv = pow(1.0 - nov, 5.0);
        diffuse += (1.0 + (fd90 - 1.0) * fl) * (1.0 + (fd90 - 1.0) * fv) * (1.0 - 0.33775 * a);
        // Sheen: Charlie's distribution with Neubelt's visibility, over
        // the same cosine-weighted directions.
        let sin_h = sqrt(max(0.0, 1.0 - clamp(hd.z, 0.0, 1.0) * clamp(hd.z, 0.0, 1.0)));
        let inv = 1.0 / a;
        let d = (2.0 + inv) * pow(sin_h, inv) / (2.0 * PI);
        let vis = 1.0 / max(4.0 * (nold + nov - nold * nov), 1e-4);
        sheen += d * vis * PI;
    }
    let k = 1.0 / f32(n);
    textureStore(table_out, id.xy, vec4<f32>(scale * k, bias * k, diffuse * k, sheen * k));
}

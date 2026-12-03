// ---- The title's G-buffer lit by ViceGripz's own lighting ----
//
// Joined after the scene's program (`sources.rs`), so it lights with the
// same sun, shadows, lights, sky and ambient occlusion as the families
// (`shade` in `scene.wgsl`, its plain opaque path). The G-buffer is the one
// the title's own G-buffer programs write (`gpu/title/live.rs`); what each
// target holds was read from `PS_DeferredTextured`'s translation:
//
// - target 0 (sRGB): the diffuse colour, the albedo times one minus the
//   metalness; alpha a flag not read here;
// - target 1: red one minus the roughness (after the program's own
//   widening for the normal's spread over a quad); green, blue and alpha
//   24 bits of the normal, two 12-bit octahedral coordinates (x low);
// - target 2: rgb the reflectance at normal incidence f0, stored as
//   sqrt(1 - sqrt(1 - f0)); alpha not read here;
// - target 3 (emissive, wetness, the material's kind) is not read: its
//   inputs are frame constants and draw records the path feeds zeros;
// - target 6 (the bridge's, `title/room.rs`): the drawn placement's
//   palette row and room packed as its instance colour's w, so a pixel is
//   lit indoors and in its room as the families light their instances.
//
// Two programs: `fs_title_depth` puts the G-buffer's depth into the view's
// depth (the depth pass), `fs_title_light` lights each covered pixel into
// the colour pass, tested against that depth so what the families draw in
// front of it hides it.

@group(1) @binding(0) var title_colour: texture_2d<f32>;
@group(1) @binding(1) var title_normal: texture_2d<f32>;
@group(1) @binding(2) var title_specular: texture_2d<f32>;
@group(1) @binding(3) var title_depth: texture_depth_2d;
// The inverse of the frame's clip matrix (depth reversed), columns first.
@group(1) @binding(4) var<uniform> title_unclip: mat4x4<f32>;
@group(1) @binding(5) var title_room: texture_2d<f32>;

@vertex
fn vs_title_full(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

// The G-buffer's depth at a pixel; 0 (the far plane, reversed) where the
// title's programs drew nothing.
fn title_depth_at(pixel: vec2<f32>) -> f32 {
    return textureLoad(title_depth, vec2<i32>(pixel), 0);
}

@fragment
fn fs_title_depth(@builtin(position) position: vec4<f32>) -> @builtin(frag_depth) f32 {
    let depth = title_depth_at(position.xy);
    if depth <= 0.0 {
        discard;
    }
    return depth;
}

// Two 12-bit octahedral coordinates in three bytes back to a unit normal.
fn title_unpack_normal(texel: vec4<f32>) -> vec3<f32> {
    let bytes = vec3<u32>(round(texel.gba * 255.0));
    let bits = bytes.x | (bytes.y << 8u) | (bytes.z << 16u);
    let e = vec2<f32>(f32(bits & 0xfffu), f32(bits >> 12u)) / 2047.5 - 1.0;
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let fold = max(-n.z, 0.0);
    n.x += select(fold, -fold, n.x >= 0.0);
    n.y += select(fold, -fold, n.y >= 0.0);
    return normalize(n);
}

// The world position of a pixel at a depth.
fn title_world(pixel: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(pixel.x * frame.screen.z * 2.0 - 1.0, 1.0 - pixel.y * frame.screen.w * 2.0);
    let world = title_unclip * vec4<f32>(ndc, depth, 1.0);
    return world.xyz / world.w;
}

struct TitleLit {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fs_title_light(@builtin(position) position: vec4<f32>) -> TitleLit {
    let depth = title_depth_at(position.xy);
    if depth <= 0.0 {
        discard;
    }
    let pixel = vec2<i32>(position.xy);
    let colour = textureLoad(title_colour, pixel, 0);
    let packed = textureLoad(title_normal, pixel, 0);
    let stored_f0 = textureLoad(title_specular, pixel, 0).rgb;
    let one_minus = 1.0 - stored_f0 * stored_f0;
    var s: Surface;
    s.albedo = colour.rgb;
    s.f0 = 1.0 - one_minus * one_minus;
    s.roughness = clamp(1.0 - packed.r, 0.02, 1.0);
    s.normal = title_unpack_normal(packed);
    s.occlusion = 1.0;
    s.emissive = vec3<f32>(0.0);
    s.alpha = 1.0;
    let world = title_world(position.xy, depth);
    let room = textureLoad(title_room, pixel, 0).r;
    var out: TitleLit;
    out.colour = vec4<f32>(title_lit(s, world, position.xy, room), 1.0);
    out.depth = depth;
    return out;
}

// A G-buffer target shown unlit (the diagnostic `VG_TITLE_SHOW`, `light.rs`):
// the colour target as it is, or the decoded normal as colour, divided by the
// frame's exposure so that the grade shows it near its stored value.
@fragment
fn fs_title_albedo(@builtin(position) position: vec4<f32>) -> TitleLit {
    let depth = title_depth_at(position.xy);
    if depth <= 0.0 {
        discard;
    }
    var out: TitleLit;
    out.colour = vec4<f32>(textureLoad(title_colour, vec2<i32>(position.xy), 0).rgb / frame.eye.w, 1.0);
    out.depth = depth;
    return out;
}

@fragment
fn fs_title_normal(@builtin(position) position: vec4<f32>) -> TitleLit {
    let depth = title_depth_at(position.xy);
    if depth <= 0.0 {
        discard;
    }
    let normal = title_unpack_normal(textureLoad(title_normal, vec2<i32>(position.xy), 0));
    var out: TitleLit;
    out.colour = vec4<f32>((normal * 0.5 + 0.5) / frame.eye.w, 1.0);
    out.depth = depth;
    return out;
}

// `shade`'s light on an opaque surface: the sun through the shadow
// cascades, the lights of the pixel's cell kept to its room, the sky's
// irradiance and reflections under the ambient occlusion (indoors the
// sky's share through the windows, a known room's own light, or the sun's
// light bounced about a room not known), at the frame's exposure.
// `packed` is the placement's palette row and room (`INDOORS`).
fn title_lit(s: Surface, world: vec3<f32>, pixel: vec2<f32>, packed: f32) -> vec3<f32> {
    let v = normalize(frame.eye.xyz - world);
    let l = normalize(frame.sun.xyz);
    let sun = frame.sun_colour.rgb * frame.sun.w;
    let shadow = sun_shadow(world, s.normal);
    let nov = clamp(abs(dot(s.normal, v)), 1e-4, 1.0);
    let no_wrap = vec3<f32>(0.0);
    let lobes = sun_light(s, l, v, no_wrap);
    var direct = (s.albedo * lobes.diffuse + lobes.specular) * sun * shadow;
    direct += point_lights(s, world, v, no_wrap, pixel, surface_room(packed));
    let env = env_terms(nov, s.roughness);
    let f90 = f90_of(s.f0);
    let r = reflect(-v, s.normal);
    let ao_texel = textureLoad(ambient_occlusion, vec2<i32>(pixel), 0).r;
    let occlusion = s.occlusion * mix(1.0, ao_texel, frame.forward.w);
    let indoors = packed >= INDOORS - 0.5;
    let room = u32(max(floor(packed / INDOORS) - 1.0, 0.0));
    let in_room = indoors && f32(room) < frame.indoor.x;
    let sky = frame.sun_colour.a * select(1.0, frame.lights.w, indoors);
    var diffuse_sky = textureSampleLevel(irradiance, linear_clamp, s.normal, 0.0).rgb * s.albedo * env.z;
    if in_room {
        diffuse_sky = room_light(room, world, s.normal) * s.albedo * env.z / max(sky, 1e-6);
    }
    let specular_sky = sky_specular(r, s.roughness) * (s.f0 * env.x + vec3<f32>(f90 * env.y));
    var ambient = (diffuse_sky + specular_sky * mix(0.4, 1.0, occlusion)) * occlusion * sky;
    if indoors && !in_room {
        ambient += s.albedo * frame.sun_colour.rgb * frame.sun.w * (1.0 - frame.lights.w) * INDOOR_BOUNCE / PI * occlusion;
    }
    return (direct + ambient + s.emissive) * frame.eye.w;
}

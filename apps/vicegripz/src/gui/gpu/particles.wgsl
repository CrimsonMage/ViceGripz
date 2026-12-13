// The title's ptx sprite renderer (`particles.rs`; the evaluator's feed
// 50, §3.3 and §3.4), after the shared air (`air.wgsl`): one quad per
// particle pulled from a storage buffer of points (six vertices each, no
// vertex buffers), facing the camera or along its direction, its four
// corner extents, its turn about the texture's centre, flipbook frames A
// and B blended. Drawn into the timecycle's exposed light (`lit`) after
// the atmosphere: the scene's depth is many-sampled, so the depth test
// and the soft fade are done here against its first sample.
//
// Output is premultiplied (blend one, one minus source alpha); additive
// particles write alpha 0, which is the title's dual-source rule with a
// transmittance of 1 (feed 50 §5).

// The exposure carried from frame to frame (`exposure.wgsl`).
struct ExposureState {
    exposure: f32,
    log_exposure: f32,
    scene: f32,
    compensation: f32,
}

// One point as `particles.rs` packs it.
struct SpritePoint {
    // xyz the pivot (world), w the turn (radians).
    position_rotation: vec4<f32>,
    // Colour and alpha (linear).
    colour: vec4<f32>,
    // The corners' reach: left, right, bottom, top (metres).
    extents: vec4<f32>,
    // xyz a direction, w a length: over 0.001 the sprite lies along it.
    direction: vec4<f32>,
    // Frames A and B, the blend toward B, the emissive brightness.
    frames: vec4<f32>,
    // The flipbook's columns and rows, the flags (`FLAG_` below), unused.
    look: vec4<u32>,
}

// The frame's camera for the sprites, and the renderer's constants.
struct SpriteView {
    // xyz the camera's right; w what an emissive brightness of 1 is in
    // cd/m².
    right: vec4<f32>,
    // xyz its up; w the depth gap (metres) over which soft sprites fade.
    up: vec4<f32>,
    // w the distance from the eye (metres) sprites have faded in by.
    forward: vec4<f32>,
}

@group(0) @binding(5) var scene_depth: texture_depth_multisampled_2d;
@group(0) @binding(6) var shadow_map: texture_depth_2d_array;
@group(0) @binding(7) var shadow_compare: sampler_comparison;
@group(0) @binding(9) var irradiance: texture_cube<f32>;
@group(0) @binding(10) var<storage, read> exposure_state: ExposureState;
@group(0) @binding(30) var<storage, read> sprite_points: array<SpritePoint>;
@group(0) @binding(31) var<uniform> sprite_view: SpriteView;
// A batch's texture (its colour, shape atlas, alpha atlas or emissive
// sprite), its colour ramp and the alpha atlas under its colour (white
// where it has none).
@group(1) @binding(0) var sprite_texture: texture_2d<f32>;
@group(1) @binding(1) var ramp_texture: texture_2d<f32>;
@group(1) @binding(2) var sprite_sampler: sampler;
@group(1) @binding(3) var alpha_texture: texture_2d<f32>;

// The flags: how it is lit (two bits), whether it adds, whether it is
// soft, how its texture is read (three bits from bit 4), whether an
// alpha atlas lies under its colour, whether its alpha is in red (a
// one-channel atlas) rather than in alpha.
const LIGHTING_MASK: u32 = 3u;
const LIGHTING_TRANSLUCENT: u32 = 1u;
const LIGHTING_EMISSIVE: u32 = 2u;
const FLAG_ADDITIVE: u32 = 4u;
const FLAG_SOFT: u32 = 8u;
const TEXTURE_SHIFT: u32 = 4u;
const TEXTURE_COLOUR: u32 = 0u;
const TEXTURE_SHAPE_RAMP: u32 = 1u;
const TEXTURE_ALPHA: u32 = 2u;
const TEXTURE_EMISSIVE: u32 = 3u;
const FLAG_ALPHA_ATLAS: u32 = 128u;
const FLAG_ALPHA_RED: u32 = 256u;

// The ramp's row a shape atlas reads (of four). (inferred: which row the
// title picks is not traced)
const RAMP_ROW: f32 = 0.125;

// The six corners of a quad, two triangles: 0/1 across, 0/1 up.
const CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
);

struct SpriteVaryings {
    @builtin(position) clip: vec4<f32>,
    // The corner's place in a frame (0..1, turned about the centre).
    @location(0) frame_uv: vec2<f32>,
    // Frames A and B: column and row each.
    @location(1) @interpolate(flat) cells: vec4<f32>,
    // The flipbook's columns and rows, the blend toward B.
    @location(2) @interpolate(flat) grid_blend: vec3<f32>,
    // Colour times its light times the exposure, and alpha.
    @location(3) colour: vec4<f32>,
    // How far along the view the corner is (metres).
    @location(4) view_depth: f32,
    @location(5) @interpolate(flat) flags: u32,
}

// The direct light at world point `p` (lux): the sun's and the moon's
// through the air, tinted as the timecycle says (`atmosphere.wgsl`'s).
fn direct_light_on_sprite(p: vec3<f32>) -> vec3<f32> {
    let at = vec3<f32>((p.xy - air.eye.xy) * 0.001, air.planet.x + max(p.z, 0.0) * 0.001);
    let r = length(at);
    let up = at / r;
    let sun = air.sun_light.rgb * transmittance(r, dot(up, air.sun.xyz));
    let moon = air.moon_light.rgb * transmittance(r, dot(up, air.moon.xyz));
    return (sun + moon) * air.direct_tint.rgb;
}

// Whether the direct light reaches `p` (1) or a cascade's caster is in
// the way (0); 1 beyond the cascades (`atmosphere.wgsl`'s).
fn sprite_in_light(p: vec3<f32>) -> f32 {
    let count = u32(air.splits.w);
    if count == 0u {
        return 1.0;
    }
    let along = dot(p - air.eye.xyz, air.forward.xyz);
    var c = 0u;
    if count > 1u && along > air.splits.x {
        c = 1u;
    }
    if count > 2u && along > air.splits.y {
        c = 2u;
    }
    let s = air.shadow[c] * vec4<f32>(p, 1.0);
    let uv = vec2<f32>(s.x * 0.5 + 0.5, 0.5 - s.y * 0.5);
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || s.z > 1.0 || s.z < 0.0 {
        return 1.0;
    }
    return textureSampleCompareLevel(shadow_map, shadow_compare, uv, i32(c), s.z + 0.0005);
}

// The light a sprite at `p` facing `toward_eye` sends per unit of its
// colour (cd/m²): its own for emissive sprites; else the direct light
// where the shadow cascades let it through at the pivot, wrapped about
// the facing (or from any side for translucent ones), and
// the sky's. Per particle, a first cut of the title's light atlas
// (feed 50 §3.5, §5). (inferred)
fn sprite_light(p: vec3<f32>, toward_eye: vec3<f32>, lighting: u32, emissive: f32) -> vec3<f32> {
    if lighting == LIGHTING_EMISSIVE {
        return vec3<f32>(emissive * sprite_view.right.w);
    }
    let light_toward = select(air.moon.xyz, air.sun.xyz, air.sun.z > -0.02);
    var facing = 0.5 + 0.5 * dot(toward_eye, light_toward);
    if lighting == LIGHTING_TRANSLUCENT {
        facing = 1.0;
    }
    let direct = direct_light_on_sprite(p) * sprite_in_light(p) * facing / PI;
    let sky_above = textureSampleLevel(irradiance, table_sampler, vec3<f32>(0.0, 0.0, 1.0), 0.0).rgb;
    let sky_facing = textureSampleLevel(irradiance, table_sampler, toward_eye, 0.0).rgb;
    return direct + 0.5 * (sky_above + sky_facing);
}

// Column and row of frame `frame` in a grid `columns` across.
fn cell_of(frame: f32, columns: u32) -> vec2<f32> {
    let f = u32(max(frame, 0.0));
    return vec2<f32>(f32(f % columns), f32(f / columns));
}

@vertex
fn vs_sprite(@builtin(vertex_index) vertex: u32) -> SpriteVaryings {
    let point = sprite_points[vertex / 6u];
    let corner = CORNERS[vertex % 6u];
    let pivot = point.position_rotation.xyz;
    let toward_eye = normalize(air.eye.xyz - pivot);
    var right = sprite_view.right.xyz;
    var up = sprite_view.up.xyz;
    var top = point.extents.w;
    if point.direction.w > 0.001 {
        // Along its motion: up its direction, stretched by the length,
        // turned about it to face the eye.
        up = normalize(point.direction.xyz);
        right = normalize(cross(up, toward_eye));
        top += point.direction.w;
    }
    let across = mix(-point.extents.x, point.extents.y, corner.x);
    let along = mix(-point.extents.z, top, corner.y);
    let world = pivot + right * across + up * along;

    // The turn is of the texture about its centre (feed 50 §3.3).
    let angle = point.position_rotation.w;
    let c = cos(angle);
    let s = sin(angle);
    let centred = vec2<f32>(corner.x, 1.0 - corner.y) - 0.5;
    let turned = vec2<f32>(centred.x * c - centred.y * s, centred.x * s + centred.y * c) + 0.5;

    let columns = max(point.look.x, 1u);
    let flags = point.look.z;
    var out: SpriteVaryings;
    out.clip = air.clip * vec4<f32>(world, 1.0);
    out.frame_uv = turned;
    out.cells = vec4<f32>(cell_of(point.frames.x, columns), cell_of(point.frames.y, columns));
    out.grid_blend = vec3<f32>(f32(columns), f32(max(point.look.y, 1u)), point.frames.z);
    let light = sprite_light(pivot, toward_eye, flags & LIGHTING_MASK, point.frames.w);
    out.colour = vec4<f32>(point.colour.rgb * light * exposure_state.exposure, point.colour.a);
    out.view_depth = dot(world - air.eye.xyz, air.forward.xyz);
    out.flags = flags;
    return out;
}

// The texture at frame `cell`, the frame's place `uv` kept inside the
// frame (a turned corner would reach the next).
fn frame_sample(cell: vec2<f32>, uv: vec2<f32>, grid: vec2<f32>) -> vec4<f32> {
    let inside = clamp(uv, vec2<f32>(0.002), vec2<f32>(0.998));
    return textureSample(sprite_texture, sprite_sampler, (cell + inside) / grid);
}

// The alpha atlas at frame `cell`, as `frame_sample`.
fn atlas_sample(cell: vec2<f32>, uv: vec2<f32>, grid: vec2<f32>) -> vec4<f32> {
    let inside = clamp(uv, vec2<f32>(0.002), vec2<f32>(0.998));
    return textureSample(alpha_texture, sprite_sampler, (cell + inside) / grid);
}

// An atlas texel's alpha: its red where it has one channel.
fn atlas_alpha(texel: vec4<f32>, red: bool) -> f32 {
    return select(texel.a, texel.r, red);
}

// The scene's distance along the view at pixel `pixel` (metres); far
// where nothing is drawn.
fn scene_view_depth(pixel: vec2<f32>, depth: f32) -> f32 {
    if depth <= 0.0 {
        return 1e9;
    }
    let ndc = vec2<f32>(pixel.x * air.screen.z * 2.0 - 1.0, 1.0 - pixel.y * air.screen.w * 2.0);
    let w = air.unclip * vec4<f32>(ndc, depth, 1.0);
    return dot(w.xyz / w.w - air.eye.xyz, air.forward.xyz);
}

// Colour and alpha of the texture as the batch reads it.
fn texture_look(texel: vec4<f32>, mode: u32, red: bool) -> vec4<f32> {
    switch mode {
        case TEXTURE_SHAPE_RAMP: {
            let ramp = textureSampleLevel(ramp_texture, sprite_sampler, vec2<f32>(texel.r, RAMP_ROW), 0.0).rgb;
            return vec4<f32>(ramp, texel.r);
        }
        case TEXTURE_ALPHA: {
            return vec4<f32>(1.0, 1.0, 1.0, atlas_alpha(texel, red));
        }
        case TEXTURE_EMISSIVE: {
            return vec4<f32>(texel.rgb, saturate(max(texel.r, max(texel.g, texel.b))));
        }
        default: {
            return texel;
        }
    }
}

@fragment
fn fs_sprite(in: SpriteVaryings) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.clip.xy);
    let depth = textureLoad(scene_depth, pixel, 0);
    // Reversed depth: what is drawn nearer has the greater value.
    if in.clip.z < depth {
        discard;
    }
    let grid = in.grid_blend.xy;
    let a = frame_sample(in.cells.xy, in.frame_uv, grid);
    let b = frame_sample(in.cells.zw, in.frame_uv, grid);
    let atlas_a = atlas_sample(in.cells.xy, in.frame_uv, grid);
    let atlas_b = atlas_sample(in.cells.zw, in.frame_uv, grid);
    let red = (in.flags & FLAG_ALPHA_RED) != 0u;
    let look = texture_look(mix(a, b, in.grid_blend.z), (in.flags >> TEXTURE_SHIFT) & 7u, red);
    var alpha = look.a * in.colour.a;
    if (in.flags & FLAG_ALPHA_ATLAS) != 0u {
        alpha *= atlas_alpha(mix(atlas_a, atlas_b, in.grid_blend.z), red);
    }
    if (in.flags & FLAG_SOFT) != 0u {
        // Quadratic in the gap to what is behind (feed 50 §3.4.3, with
        // one range for every sprite: inferred).
        let gap = max(scene_view_depth(in.clip.xy, depth) - in.view_depth, 0.0) / sprite_view.up.w;
        alpha *= saturate(gap * gap);
    }
    // Faded in from the eye.
    alpha *= saturate(in.view_depth / sprite_view.forward.w - 0.5);
    if alpha <= 0.0005 {
        discard;
    }
    let light = look.rgb * in.colour.rgb * alpha;
    let additive = (in.flags & FLAG_ADDITIVE) != 0u;
    return vec4<f32>(light, select(alpha, 0.0, additive));
}

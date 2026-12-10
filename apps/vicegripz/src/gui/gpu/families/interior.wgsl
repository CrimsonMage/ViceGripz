// ---- An interior's room behind its windows (part bit 30) ----
//
// `standard_interior`'s deferred program, traced (`look::room`): the
// window is glass over a room that is not modelled. The eye's ray is
// bent by the glass and walked into a box behind it, in the window's own
// frame (across, up, in); where it leaves the box the room's cube is read
// (the box squeezed to a cube about its middle, so the walls meet the
// cube's faces), turned by the room's quarter turn about its up. A card
// of furniture from a four-quadrant atlas stands across the room at a
// share of its depth. The room is lit by the window's daylight and, by
// night, by its lamps (its light cube, the glow's multiplier); seen
// through the glass it is dimmed by the glass's reflectance and tinted
// by what the glass absorbs on the way (Beer and Lambert over the
// thickness, longer at a slant). The window's colour is its frame and the
// grime on the glass: its alpha is how much of the glass is covered,
// which hides the room as the title's program does (`room_gates`).
//
// What a window's vertices carry (`gpu::CpuModel`,
// `look::room::WindowPoint`, the varyings `room_*`): the place on the
// front of its room cell (0 to 1, x to the right and y down), the room's
// height in metres and its depth over its height, and the codes: red's
// low two bits the quarter turn, green a fifth of the cell's width over
// its height, blue the card (255 none), alpha a twentieth of the rooms
// across the cell. The material's values (`look::room::Room::rows`) in
// the rows of `UberValues` named here.

// The share of rooms whose lamps are on by night (ours: the title picks
// by run-time state not read).
const ROOM_LIT_SHARE: f32 = 0.7;
// The room's glow per unit of its multiplier, in the scene's emissive
// scale (a seventh of the emissive layers', `families/flora.wgsl`: a
// room's lamps lighting its walls, not a sign's tubes seen bare).
const ROOM_GLOW_PER_MULTIPLIER: f32 = 0.003;

// The values: the card's depth (a share of the room's), the glass's
// refractive index, the glow's multipliers by day and by night (below 0:
// the day's); the absorption per metre (rgb) and the share that passes
// untinted; the thickness, the longest path, the glow's fall-off, the
// glass's scale on the room's light (below 0: off); the glow's exponent
// (rgb).
fn room_terms() -> vec4<f32> {
    return uber.contrast;
}
fn room_absorption() -> vec4<f32> {
    return uber.threshold;
}
fn room_glass() -> vec4<f32> {
    return uber.tint_amount;
}
fn room_glow_exponent() -> vec3<f32> {
    return uber.switches.xyz;
}

// The translated program a part runs (bit 30, `draw.rs`): its number in
// row 13's w, 0 for none. Only a part without a plant, cable or
// emissive-layer program has it (those use the bits above 24 for theirs).
const XLATE_NONE: u32 = 0u;
const XLATE_ROOM: u32 = 1u;
fn xlate_program() -> u32 {
    if !has(30u) || flora_program() != FLORA_NONE {
        return XLATE_NONE;
    }
    return u32(round(uber.switches.w));
}

// Whether the part is an interior's window.
fn has_room() -> bool {
    return xlate_program() == XLATE_ROOM;
}

// What the window gives the lighting: how much of its colour stays (the
// glass's cover) and the light coming out of the room.
struct Window {
    // The pane's base colour, lit by the sun and the sky as any surface's.
    albedo: vec3<f32>,
    emissive: vec3<f32>,
}

// The room's box: its half width and half height across the window and
// its depth, in metres, and the ray's start on its front (the room's
// middle across at 0).
struct RoomBox {
    half: vec2<f32>,
    depth: f32,
    start: vec3<f32>,
    // Which room of the cell (0 the leftmost).
    index: f32,
}

fn room_box(place: vec2<f32>, size: vec2<f32>, codes: vec4<f32>) -> RoomBox {
    let height = max(size.x, 0.01);
    let across = max(1.0, round(20.0 * codes.a));
    let cell_width = 5.0 * codes.g * height;
    let width = select(height, cell_width / across, cell_width > 0.0);
    let x = place.x * across;
    var out: RoomBox;
    out.half = vec2<f32>(width, height) * 0.5;
    out.depth = max(size.y * height, 0.01);
    out.start = vec3<f32>((fract(x) - 0.5) * width, (0.5 - fract(place.y)) * height, 0.0);
    out.index = floor(x);
    return out;
}

// The distance along `ray` (in the box's frame: x across, y up, z in)
// from `start` to where it leaves the box.
fn box_exit(b: RoomBox, ray: vec3<f32>) -> f32 {
    let tiny = select(vec3<f32>(-1e-5), vec3<f32>(1e-5), ray >= vec3<f32>(0.0));
    let safe = select(ray, tiny, abs(ray) < vec3<f32>(1e-5));
    let wall = vec3<f32>(select(-b.half.x, b.half.x, ray.x > 0.0), select(-b.half.y, b.half.y, ray.y > 0.0), b.depth);
    let t = (wall - b.start) / safe;
    return max(min(min(t.x, t.y), t.z), 0.0);
}

// The cube's direction for a point of the box: the box squeezed to the
// unit cube about its middle, in the cube's frame (up +z, the back wall
// -y, the right hand -x), turned by `turn` quarters about the up.
fn room_direction(b: RoomBox, hit: vec3<f32>, turn: u32) -> vec3<f32> {
    let squeezed = vec3<f32>(hit.x / b.half.x, hit.y / b.half.y, (hit.z - 0.5 * b.depth) / (0.5 * b.depth));
    let d = vec3<f32>(-squeezed.x, -squeezed.z, squeezed.y);
    switch turn {
        case 1u: { return vec3<f32>(-d.y, d.x, d.z); }
        case 2u: { return vec3<f32>(-d.x, -d.y, d.z); }
        case 3u: { return vec3<f32>(d.y, -d.x, d.z); }
        default: { return d; }
    }
}

// The window's frame from the room place's slopes across the screen:
// across (the place's x growing) and up (its y falling), square to `n`;
// the mesh's tangent where the slopes give none.
fn room_frame(n: vec3<f32>, tangent: vec4<f32>, dp1: vec3<f32>, dp2: vec3<f32>, dx: vec2<f32>, dy: vec2<f32>) -> array<vec3<f32>, 2> {
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    var across = dp2perp * dx.x + dp1perp * dy.x;
    across -= n * dot(n, across);
    if dot(across, across) < 1e-20 {
        across = tangent.xyz - n * dot(n, tangent.xyz);
    }
    if dot(across, across) < 1e-20 {
        across = cross(vec3<f32>(0.0, 0.0, 1.0), n) + vec3<f32>(1e-3, 0.0, 0.0);
    }
    across = normalize(across);
    return array<vec3<f32>, 2>(across, cross(n, across));
}

// The card across the room (the atlas's quadrant by the codes' blue; 255
// none): its colour and coverage where `ray` from the box's front meets
// it before `exit`.
fn room_card(b: RoomBox, ray: vec3<f32>, exit: f32, card: f32, footprint: vec2<f32>) -> vec4<f32> {
    let code = u32(round(card * 255.0));
    if code == 255u || textureDimensions(t_colour0).x <= 1u || ray.z <= 1e-4 {
        return vec4<f32>(0.0);
    }
    let along = room_terms().x * b.depth / ray.z;
    if along >= exit {
        return vec4<f32>(0.0);
    }
    let hit = b.start + ray * along;
    let at = vec2<f32>(hit.x / (2.0 * b.half.x) + 0.5, 0.5 - hit.y / (2.0 * b.half.y));
    if any(at < vec2<f32>(0.0)) || any(at > vec2<f32>(1.0)) {
        return vec4<f32>(0.0);
    }
    // Fifteen codes a step: steps in twos pick the quadrant (the first
    // none moved, the second right, the third down, the rest both), the
    // odd steps mirror the card.
    let step = select(9u, code / 15u, code < 151u);
    let quadrant = 1u + step / 2u;
    let x = select(at.x, 1.0 - at.x, (step & 1u) == 1u);
    let offset = vec2<f32>(select(0.0, 0.5, quadrant == 2u || quadrant > 3u), select(0.0, 0.5, quadrant >= 3u));
    let uv = vec2<f32>(x, at.y) * 0.5 + offset;
    let texel = textureSampleGrad(t_colour0, linear_clamp, uv, vec2<f32>(footprint.x * 0.5, 0.0), vec2<f32>(0.0, footprint.y * 0.5));
    return vec4<f32>(texel.rgb, clamp(texel.a * 2.0, 0.0, 1.0));
}

// The glass's tint: its absorption over its thickness, the path longer at
// a slant (the refracted ray's), up to the longest path.
fn glass_tint(refracted_cos: f32) -> vec3<f32> {
    let glass = room_glass();
    let path = min(glass.x / max(refracted_cos, 0.1), glass.y);
    let absorption = room_absorption();
    return mix(exp(-absorption.rgb * path), vec3<f32>(1.0), clamp(absorption.w, 0.0, 1.0));
}

// What the glass lets through toward the eye: what its reflectance
// leaves (Schlick's, from the material's `fresnel`), tinted.
fn glass_through(nov: f32, refracted_cos: f32) -> vec3<f32> {
    let f0 = clamp(0.04 * (1.0 + part.values.z), 0.0, 1.0);
    let reflected = f0 + (1.0 - f0) * pow(1.0 - nov, 5.0);
    return (1.0 - reflected) * glass_tint(refracted_cos);
}

// The glow's multiplier: the day's, or by night the night's where it is
// 0 or more.
fn room_glow_multiplier() -> f32 {
    let terms = room_terms();
    return select(terms.z, terms.w, terms.w >= 0.0 && frame.hour.x > 0.5);
}

// How much of the room's light passes the window's colour of cover
// `alpha` (0 clear glass, 1 solid frame), the title's: what the cover
// leaves open, times the glass's scale where it is on, cut to a tenth
// and less past 40/255 of cover (the grime's colour shows from there).
fn room_gates(alpha: f32) -> f32 {
    let open = clamp(1.0 - alpha, 0.0, 1.0);
    let scale = room_glass().w;
    if scale < 0.0 || alpha <= 0.05 {
        return open;
    }
    let clear = 0.15686275;
    let glass = select(0.1 * (1.0 - clamp(1.1860465 * (alpha - clear), 0.0, 1.0)), 1.0 - 0.9 * clamp(6.375 * alpha, 0.0, 1.0), alpha < clear);
    return open * scale * glass;
}

// How far the room's colour gives way to the frame's own (the facade's
// albedo) at a cover of `alpha`, the title's: from a fifth of cover up,
// and a little in a band about a tenth.
fn frame_share(alpha: f32) -> f32 {
    let band = select(0.0, 0.4, alpha > 0.09803922 && alpha < 0.1764706);
    return clamp(clamp(1.2438895 * (alpha - 0.19607), 0.0, 1.0) + band, 0.0, 1.0);
}

// The emissive map's glow (where it is bound): the map times the glow's
// colour raised to its exponent, by the multiplier, faded as the window
// turns from the eye (a power, where one is stated).
fn window_glow(emissive: vec4<f32>, nov: f32) -> vec3<f32> {
    if !has(5u) {
        return vec3<f32>(0.0);
    }
    var glow = pow(max(emissive.rgb * emissive_colour(), vec3<f32>(0.0)), room_glow_exponent()) * room_glow_multiplier();
    let falloff = room_glass().z;
    if falloff > 0.0 {
        glow *= pow(nov, falloff);
    }
    return glow * ROOM_GLOW_PER_MULTIPLIER * frame.switches.y;
}

// Whether the lamps of a room are on by night: a share of rooms, picked
// by a hash of the window's codes and which room of its cell it is.
fn room_lit(codes: vec4<f32>, index: f32) -> bool {
    let bytes = round(codes * 255.0);
    return hash2(vec2<f32>(bytes.r + 256.0 * bytes.b + 17.0 * index, bytes.g + 256.0 * bytes.a)).x < ROOM_LIT_SHARE;
}

// The window at a pixel: `place_dx`, `place_dy` the room place's slopes
// across the screen, `dp1`, `dp2` the world's; `alpha` the colour's (the
// glass's cover), `layer_alpha` the second layer's (1 where there is
// none), `facade` the frame's albedo, `n` the window's normal toward the
// eye.
fn interior_window(in: Varyings, alpha: f32, layer_alpha: f32, facade: vec3<f32>, emissive: vec4<f32>, n: vec3<f32>, v: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>, place_dx: vec2<f32>, place_dy: vec2<f32>) -> Window {
    var out: Window;
    // Without a room the grime's colour shows from a sixth of cover up
    // (traced: alpha under 40 of 255 is clear glass), the glass dark.
    out.albedo = facade * clamp((alpha - 0.15686) * 1.18605, 0.0, 1.0);
    let nov = clamp(dot(n, v), 1e-4, 1.0);
    out.emissive = window_glow(emissive, nov);
    if textureDimensions(t_room).x <= 1u {
        return out;
    }
    let axes = room_frame(n, in.tangent, dp1, dp2, place_dx, place_dy);
    // The eye's ray bent into the glass (a refractive index of 1 bends
    // nothing), in the box's frame.
    let index = max(room_terms().y, 1.0);
    let bent = refract(-v, n, 1.0 / index);
    let ray_world = select(bent, -v, dot(bent, bent) < 1e-6);
    let ray = vec3<f32>(dot(ray_world, axes[0]), dot(ray_world, axes[1]), max(-dot(ray_world, n), 1e-4));
    let b = room_box(in.room_cell.xy, in.room_cell.zw, in.room_codes);
    let exit = box_exit(b, ray);
    let hit = b.start + ray * exit;
    let direction = room_direction(b, hit, u32(round(in.room_codes.r * 255.0)) & 3u);
    // The mip: a face's texels over the pixel's footprint on the front,
    // grown with the distance walked in behind it.
    let across = max(1.0, round(20.0 * in.room_codes.a));
    let footprint = vec2<f32>(max(length(place_dx), length(place_dy)) * across, max(length(place_dx), length(place_dy)));
    let behind = 1.0 + exit / max(length(frame.eye.xyz - in.world), 0.1);
    let side = f32(textureDimensions(t_room).x);
    let level = log2(max(max(footprint.x, footprint.y) * side * behind, 1.0));
    var colour = textureSampleLevel(t_room, linear_clamp, direction, level).rgb;
    let card = room_card(b, ray, exit, in.room_codes.b, footprint * (1.0 + room_terms().x * b.depth / max(length(frame.eye.xyz - in.world), 0.1)));
    colour = mix(mix(colour, card.rgb, card.a), facade, frame_share(alpha));
    let refracted_cos = ray.z / max(length(ray), 1e-4);
    let tint = glass_tint(refracted_cos);
    // The room's colour is the pane's base colour (the evaluator's feeds
    // 34 and 39, traced): seen through the glass twice tinted, where it is
    // open (its second layer not quite whole), weighed against the
    // facade's by what the second layer lacks of one; so by day the
    // room's white ceiling panels are lit by the sun and the sky as the
    // facade is, and a room on a shaded face is dim. The title's pane is
    // opaque: nothing behind it shows.
    let open = select(0.0, clamp(1.0 - alpha, 0.0, 1.0), 1.0 - layer_alpha >= 0.02);
    out.albedo = mix(facade, tint * tint * mix(facade, colour, open), 1.0 - layer_alpha);
    // By night its lamps light it where they are on (its light cube,
    // white where it has none).
    let has_light = textureDimensions(t_room_light).x > 1u;
    let lamp = select(vec3<f32>(1.0), textureSampleLevel(t_room_light, linear_clamp, direction, level).rgb, has_light);
    let lit = select(0.0, 1.0, room_lit(in.room_codes, b.index) || frame.hour.x <= 0.5);
    let lamps = lamp * room_glow_multiplier() * ROOM_GLOW_PER_MULTIPLIER * frame.switches.y * lit;
    out.emissive += colour * lamps * room_gates(alpha) * glass_through(nov, refracted_cos);
    return out;
}

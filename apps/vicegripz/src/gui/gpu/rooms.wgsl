// ---- Lights kept to their rooms (`gpu/rooms.rs`, `lamps.rs`) ----
//
// A light that stands in an interior's room lights that room, and what
// is seen from it through its portals; a surface in a room is lit by the
// lights of other rooms (or of the outside) only through the room's
// portals: the line from the surface to the light must pass through one
// of the room's gates that leads to the light's room. Walls cast no
// shadows of the lights here, so without this a cell's lamp lit the
// cells beside it and the building's face outside.

// The room a light stands in, as `lamps.rs` packs it into its colour's
// w (its kind plus ROOM_STEP times the room): 0 outside, a room of
// `rooms` from 1, or ROOM_UNNUMBERED (a room not numbered: it lights no
// room known). A surface's room the same way, or ANY_ROOM for a surface
// that stands indoors in a room not known (lit by every light).
const ROOM_STEP: f32 = 8.0;
const ROOM_OUTSIDE: u32 = 0u;
const ROOM_UNNUMBERED: u32 = 65535u;
const ANY_ROOM: u32 = 0xffffffffu;
// Gates a room is tested through at most.
const MOST_GATES: u32 = 32u;
// Vectors before a room's openings in `rooms` (`gpu/rooms.rs` HEADER).
const ROOM_HEADER: u32 = 5u;

fn light_room(light: PointLight) -> u32 {
    return u32(floor((light.colour.w + 0.5) / ROOM_STEP));
}

// The room of a surface whose instance colour's w is `packed` (palette
// row plus INDOORS times one more than its room: `view3d.rs`).
fn surface_room(packed: f32) -> u32 {
    if packed < INDOORS - 0.5 {
        return ROOM_OUTSIDE;
    }
    let room = u32(max(floor(packed / INDOORS) - 1.0, 0.0));
    return select(ANY_ROOM, room + 1u, f32(room) < frame.indoor.x);
}

// Whether the segment from `p` to `q` passes through the quad of corners
// `c0` to `c3` (in order round it, flat and convex).
fn crosses_quad(p: vec3<f32>, q: vec3<f32>, c0: vec3<f32>, c1: vec3<f32>, c2: vec3<f32>, c3: vec3<f32>) -> bool {
    let n = cross(c2 - c0, c3 - c1);
    let d = q - p;
    let towards = dot(d, n);
    if abs(towards) < 1e-8 {
        return false;
    }
    let t = dot(c0 - p, n) / towards;
    if t <= 0.0 || t >= 1.0 {
        return false;
    }
    let x = p + d * t;
    let e0 = dot(cross(c1 - c0, x - c0), n);
    let e1 = dot(cross(c2 - c1, x - c1), n);
    let e2 = dot(cross(c3 - c2, x - c2), n);
    let e3 = dot(cross(c0 - c3, x - c3), n);
    return (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 && e3 >= 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0 && e3 <= 0.0);
}

// Whether a gate of `room` (from 1) that leads to `other` lets through
// the line from `p` to `q`.
fn through_gate(room: u32, other: u32, p: vec3<f32>, q: vec3<f32>) -> bool {
    let header = rooms[ROOM_HEADER * (room - 1u)];
    let first = u32(header.z);
    let count = min(u32(header.w), MOST_GATES);
    for (var k = 0u; k < count; k++) {
        let at = first + 4u * k;
        let c0 = rooms[at];
        if u32(c0.w + 0.5) == other && crosses_quad(p, q, c0.xyz, rooms[at + 1u].xyz, rooms[at + 2u].xyz, rooms[at + 3u].xyz) {
            return true;
        }
    }
    return false;
}

// Whether the light of room `light_in` at `light_at` reaches a surface
// of room `room` at `at`.
fn light_reaches(light_in: u32, light_at: vec3<f32>, room: u32, at: vec3<f32>) -> bool {
    if room == light_in || room == ANY_ROOM {
        return true;
    }
    if room != ROOM_OUTSIDE {
        return light_in != ROOM_UNNUMBERED && through_gate(room, light_in, at, light_at);
    }
    // Outside: a room's light through that room's gates to the outside.
    if light_in == ROOM_UNNUMBERED || f32(light_in) > frame.indoor.x {
        return false;
    }
    return through_gate(light_in, ROOM_OUTSIDE, light_at, at);
}

// ---- The sun's patch in a room (`gpu/rooms.rs`) ----

// The light of room `room`'s sunlit patch on a surface at `p` (normal
// `n`), as irradiance over pi: the patch a lit face of the reflected
// power it holds, giving it back by the cosine both ways over the square
// of the distance (no nearer than the patch's own size).
fn patch_light(room: u32, p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let place = rooms[ROOM_HEADER * room + 2u];
    let power = rooms[ROOM_HEADER * room + 4u].rgb;
    if place.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let facing = rooms[ROOM_HEADER * room + 3u].xyz;
    let to = p - place.xyz;
    let d2 = max(dot(to, to), place.w / PI);
    let way = to * inverseSqrt(max(dot(to, to), 1e-6));
    let cosines = max(dot(facing, way), 0.0) * max(dot(n, -way), 0.0);
    return power * cosines / (PI * d2) / PI;
}

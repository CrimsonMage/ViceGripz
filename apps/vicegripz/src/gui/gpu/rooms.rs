//! The rooms' light for the GPU (`rooms` of `scene.wgsl`): per room
//! [`HEADER`] vectors (where its openings start and how many there are,
//! where its gates start and how many; the light the sun that comes in
//! bounces about it, in lux; the sunlit patch: its middle and area, the
//! way it faces, the light it gives back), then per opening four (its
//! corners, the first's fourth its weight), then per gate four (its
//! corners, the first's fourth the room it leads to: `RoomLight::gates`).
//!
//! The sun that comes in through a room's own windows (the way it shines
//! in only: a window facing away from the sun lets none in) lands on a
//! patch of the room's faces, where the line from the window's middle
//! along the sunlight leaves the room's box. The patch gives the light
//! back as a lit face of albedo [`ROOM_ALBEDO`] (`scene.wgsl`: a face
//! lit by it is lit as by a small lamp there), the first bounce; the
//! bounces after it are spread over every face evenly (the albedo again
//! and again, one over one less it). A neighbour's window, whose sun
//! falls in the neighbour, adds to the even share only, weakened.
//!
//! The rooms' own lamps (`lamps.rs`: a light's room is packed with its
//! kind) light it directly (`point_lights`, kept to the room); what their
//! light gives back is spread evenly as well (all the light a lamp sends
//! out, its intensity over its cone's solid angle, times the albedo again
//! and again over the room's faces): without it a lamp's room was black
//! wherever the lamp did not shine straight.

use super::RoomLight;

/// The mean reflectance of a room's faces for the light bounced about it.
const ROOM_ALBEDO: f32 = 0.3;
/// Lights reaching less than this (metres) light only what is at them
/// (a tube's glow): they give no light back to the room.
const LAMP_REACH: f32 = 1.0;
/// Vectors before a room's openings in the buffer (`ROOM_HEADER` of
/// `scene.wgsl`).
pub const HEADER: usize = 5;

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// An opening's area times its normal (from the cross of its diagonals).
fn area_normal(c: &[[f32; 3]; 4]) -> [f32; 3] {
    cross(sub(c[2], c[0]), sub(c[3], c[1])).map(|v| v * 0.5)
}

fn middle_of(c: &[[f32; 3]; 4]) -> [f32; 3] {
    std::array::from_fn(|a| (c[0][a] + c[1][a] + c[2][a] + c[3][a]) * 0.25)
}

/// Where the sun lands in a room and what it gives back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Patch {
    /// Its middle, the way it faces (into the room), its area (m²).
    pub place: [f32; 3],
    pub facing: [f32; 3],
    pub area: f32,
    /// The light it reflects (lumens by colour).
    pub power: [f32; 3],
}

/// The sun's light in a room: the even share of its later bounces (lux)
/// and the patch it lands on, if it comes in through a window of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sunlit {
    pub even: [f32; 3],
    pub patch: Option<Patch>,
}

const DARK: Sunlit = Sunlit { even: [0.0; 3], patch: None };

/// Where the line from `from` along `way` leaves the box (middle and half
/// axes), and the inward normal of the face it leaves through.
fn exit(space: &([f32; 3], [[f32; 3]; 3]), from: [f32; 3], way: [f32; 3]) -> Option<([f32; 3], [f32; 3])> {
    let (middle, axes) = space;
    let mut nearest: Option<(f32, usize, f32)> = None;
    for (a, axis) in axes.iter().enumerate() {
        let length2 = dot(*axis, *axis);
        if length2 < 1e-8 {
            return None;
        }
        // The place and the way in units of the half axis.
        let at = dot(sub(from, *middle), *axis) / length2;
        let along = dot(way, *axis) / length2;
        if along.abs() < 1e-8 {
            continue;
        }
        let side = along.signum();
        let t = (side - at) / along;
        if t > 0.0 && nearest.is_none_or(|(best, _, _)| t < best) {
            nearest = Some((t, a, side));
        }
    }
    let (t, a, side) = nearest?;
    let axis = axes[a];
    let length = dot(axis, axis).sqrt();
    let place = std::array::from_fn(|k| from[k] + way[k] * t);
    Some((place, axis.map(|v| -side * v / length)))
}

/// Whether the sun (`toward` it) shines into the room (its middle
/// `inside`, if known) through the opening of middle `middle` and area
/// normal `n`, not out of it.
fn shines_in(inside: Option<[f32; 3]>, middle: [f32; 3], n: [f32; 3], toward: [f32; 3]) -> bool {
    inside.is_none_or(|m| dot(sub(m, middle), n).signum() == -dot(toward, n).signum())
}

/// The sun's light in `room` from the direct light (`toward` it, `light`
/// lux by colour) that comes in through its openings.
pub fn sunlit(room: &RoomLight, toward: [f32; 3], light: [f32; 3]) -> Sunlit {
    if room.surface <= 0.0 || toward[2] <= 0.0 {
        return DARK;
    }
    let inside = room.space.map(|(middle, _)| middle);
    let (mut entering, mut own) = (0.0, 0.0);
    let (mut landed, mut facing) = ([0.0; 3], [0.0; 3]);
    for (corners, weight) in &room.openings {
        let (n, middle) = (area_normal(corners), middle_of(corners));
        if !shines_in(inside, middle, n, toward) {
            continue;
        }
        let through = dot(n, toward).abs();
        entering += through * weight;
        let landing = room.space.as_ref().filter(|_| *weight >= 1.0).and_then(|space| exit(space, middle, toward.map(|v| -v)));
        if let Some((place, normal)) = landing {
            own += through;
            for k in 0..3 {
                landed[k] += place[k] * through;
                facing[k] += normal[k] * through;
            }
        }
    }
    if entering <= 0.0 {
        return DARK;
    }
    let later = ROOM_ALBEDO * ROOM_ALBEDO / (1.0 - ROOM_ALBEDO);
    let first = (entering - own) * ROOM_ALBEDO;
    let spread = (entering * later + first) / room.surface;
    let patch = (own > 0.0).then(|| {
        let length = dot(facing, facing).sqrt().max(1e-6);
        Patch { place: landed.map(|v| v / own), facing: facing.map(|v| v / length), area: own / toward[2].max(0.1), power: light.map(|v| v * own * ROOM_ALBEDO) }
    });
    Sunlit { even: light.map(|v| v * spread), patch }
}

/// The light the lamps of each room send out (lumens by colour), by the
/// room's number from 1 less one: the lights of `lights` (`PointLight`s:
/// colour times candela, times `scale`; the room in the fourth of the
/// colour over `room_step`) that reach at least [`LAMP_REACH`].
pub fn lamp_power(lights: &[crate::gui::lamps::GpuLight], (scale, room_step): (f32, f32), rooms: usize) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0; 3]; rooms];
    for light in lights.iter().filter(|l| l[3] >= LAMP_REACH) {
        let room = (light[7] / room_step).floor() as usize;
        let Some(power) = room.checked_sub(1).and_then(|r| out.get_mut(r)) else {
            continue;
        };
        let cone = light[11];
        let solid_angle = if cone > -0.99 { 2.0 * std::f32::consts::PI * (1.0 - cone) } else { 4.0 * std::f32::consts::PI };
        for k in 0..3 {
            power[k] += light[4 + k] * scale * solid_angle;
        }
    }
    out
}

/// The header vectors of `room` (its openings at `at`, its gates after
/// them) with the direct light `direct` (toward it, lux by colour) and
/// its lamps' light `lamps` (lumens by colour).
fn header(room: &RoomLight, at: usize, direct: Option<([f32; 3], [f32; 3])>, lamps: [f32; 3]) -> [[f32; 4]; HEADER] {
    let gates_at = at + 4 * room.openings.len();
    let mut lit = direct.map_or(DARK, |(toward, light)| sunlit(room, toward, light));
    let spread = ROOM_ALBEDO / (1.0 - ROOM_ALBEDO) / room.surface.max(1.0);
    for k in 0..3 {
        lit.even[k] += lamps[k] * spread;
    }
    let patch = lit.patch.unwrap_or(Patch { place: [0.0; 3], facing: [0.0, 0.0, 1.0], area: 0.0, power: [0.0; 3] });
    [
        [at as f32, room.openings.len() as f32, gates_at as f32, room.gates.len() as f32],
        [lit.even[0], lit.even[1], lit.even[2], 0.0],
        [patch.place[0], patch.place[1], patch.place[2], patch.area],
        [patch.facing[0], patch.facing[1], patch.facing[2], 0.0],
        [patch.power[0], patch.power[1], patch.power[2], 0.0],
    ]
}

/// The vectors of `rooms` for the GPU and how many rooms they hold (those
/// that fit in `most` vectors), with the direct light and each room's
/// lamps' light (`lamp_power`; none for a room past its end) for the
/// bounce.
pub fn vectors(rooms: &[RoomLight], (direct, lamps): (Option<([f32; 3], [f32; 3])>, &[[f32; 3]]), most: usize) -> (Vec<[f32; 4]>, u32) {
    let fits = rooms
        .iter()
        .scan(0usize, |used, r| {
            *used += HEADER + 4 * (r.openings.len() + r.gates.len());
            Some(*used)
        })
        .take_while(|&used| used <= most)
        .count();
    let rooms = &rooms[..fits];
    let mut headers = Vec::with_capacity(HEADER * rooms.len());
    let mut openings = Vec::new();
    let mut at = HEADER * rooms.len();
    let quad = |out: &mut Vec<[f32; 4]>, corners: &[[f32; 3]; 4], first_w: f32| {
        for (k, c) in corners.iter().enumerate() {
            out.push([c[0], c[1], c[2], if k == 0 { first_w } else { 0.0 }]);
        }
    };
    for (n, room) in rooms.iter().enumerate() {
        headers.extend(header(room, at, direct, lamps.get(n).copied().unwrap_or([0.0; 3])));
        for (corners, weight) in &room.openings {
            quad(&mut openings, corners, *weight);
        }
        for (corners, leads_to) in &room.gates {
            quad(&mut openings, corners, f32::from(*leads_to));
        }
        at += 4 * (room.openings.len() + room.gates.len());
    }
    headers.extend(openings);
    (headers, rooms.len() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> [[f32; 3]; 4] {
        // 2 m by 1 m in the plane y = 0, facing along y.
        [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 0.0, 1.0], [0.0, 0.0, 1.0]]
    }

    /// A room 4 m deep beyond the window (y 0 to 4), 2 m wide, 3 m high
    /// from 1 m below the window's sill.
    fn room() -> RoomLight {
        let space = ([1.0, 2.0, 0.5], [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 1.5]]);
        RoomLight { openings: vec![(window(), 1.0)], surface: 60.0, gates: Vec::new(), space: Some(space) }
    }

    #[test]
    fn the_sun_through_a_window_lands_on_a_patch_and_bounces() {
        // The sun low and from outside (y below 0): 2 m² of 1000 lux.
        let lit = sunlit(&room(), [0.0, -0.8, 0.6], [1000.0, 900.0, 800.0]);
        let patch = lit.patch.expect("a patch");
        // From the window's middle (1, 0, 0.5) along (0, 0.8, -0.6) the
        // line leaves through the floor (z -1) after 2 m along y.
        assert!((patch.place[2] + 1.0).abs() < 1e-4 && (patch.place[1] - 2.0).abs() < 1e-4, "{patch:?}");
        assert!((patch.facing[2] - 1.0).abs() < 1e-5);
        let entering = 2.0 * 0.8 * 1000.0;
        assert!((patch.power[0] - entering * ROOM_ALBEDO).abs() < 1e-2);
        let even = entering * ROOM_ALBEDO * ROOM_ALBEDO / (1.0 - ROOM_ALBEDO) / 60.0;
        assert!((lit.even[0] - even).abs() < 1e-3, "{lit:?}");
    }

    #[test]
    fn no_sun_comes_in_from_the_far_side_or_below_the_horizon() {
        // The sun on the room's side of the window: it shines out.
        assert_eq!(sunlit(&room(), [0.0, 0.8, 0.6], [1000.0; 3]), DARK);
        assert_eq!(sunlit(&room(), [0.0, -0.8, -0.1], [1000.0; 3]), DARK);
    }

    #[test]
    fn a_rooms_lamps_light_it_evenly_and_a_glow_does_not() {
        let mut lamp = [0.0f32; crate::gui::lamps::LIGHT_FLOATS];
        lamp[..8].copy_from_slice(&[0.0, 0.0, 2.5, 6.0, 100.0, 100.0, 100.0, 1.0 + 8.0 * 2.0]);
        lamp[11] = -1.0;
        let glow = { let mut g = lamp; g[3] = 0.2; g };
        let outside = { let mut o = lamp; o[7] = 1.0; o };
        let power = lamp_power(&[lamp, glow, outside], (1.0, 8.0), 3);
        let all_round = 100.0 * 4.0 * std::f32::consts::PI;
        assert_eq!(power[0], [0.0; 3]);
        assert!((power[1][0] - all_round).abs() < 1e-2, "{power:?}");
        let rooms = [RoomLight { surface: 50.0, ..RoomLight::default() }, RoomLight { surface: 50.0, ..RoomLight::default() }];
        let (v, _) = vectors(&rooms, (None, &power), 64);
        let even = all_round * ROOM_ALBEDO / (1.0 - ROOM_ALBEDO) / 50.0;
        assert_eq!(v[1][0], 0.0);
        assert!((v[HEADER + 1][0] - even).abs() < 1e-2);
    }

    #[test]
    fn rooms_pack_into_headers_then_openings() {
        let rooms = vec![
            RoomLight { openings: vec![(window(), 0.3)], surface: 10.0, gates: vec![(window(), 2)], space: None },
            RoomLight { openings: vec![], surface: 5.0, gates: Vec::new(), space: None },
        ];
        let (v, count) = vectors(&rooms, (None, &[]), 64);
        assert_eq!(count, 2);
        assert_eq!(v.len(), 2 * HEADER + 4 + 4);
        // The first room's openings start after the headers, its gates
        // after its openings, each with the room it leads to.
        let first = 2 * HEADER;
        assert_eq!(v[0], [first as f32, 1.0, (first + 4) as f32, 1.0]);
        assert_eq!(v[HEADER], [(first + 8) as f32, 0.0, (first + 8) as f32, 0.0]);
        assert_eq!(v[first], [0.0, 0.0, 0.0, 0.3]);
        assert_eq!(v[first + 4], [0.0, 0.0, 0.0, 2.0]);
        // What does not fit is left out whole.
        assert_eq!(vectors(&rooms, (None, &[]), HEADER + 7).1, 0);
        assert_eq!(vectors(&rooms, (None, &[]), HEADER + 8).1, 1);
    }
}

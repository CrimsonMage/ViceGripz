//! The rooms' light for the GPU (`rooms` of `scene.wgsl`): per room two
//! vectors (where its openings start and how many there are; the light
//! the sun that comes in bounces about it, in lux), then per opening four
//! (its corners, the first's fourth its weight).
//!
//! The bounce: the sun's light through each opening (its area times the
//! cosine to the opening, times its weight) lands in the room and is
//! spread over its faces, reflected by an albedo of [`ROOM_ALBEDO`] and
//! again and again (one over one less the albedo): a room the sun shines
//! into is lit warm all over, one it does not reach is not.

use super::RoomLight;

/// The mean reflectance of a room's faces for the light bounced about it.
const ROOM_ALBEDO: f32 = 0.3;

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// An opening's area times its normal (from the cross of its diagonals).
fn area_normal(c: &[[f32; 3]; 4]) -> [f32; 3] {
    cross(sub(c[2], c[0]), sub(c[3], c[1])).map(|v| v * 0.5)
}

/// The light bounced about `room` from the direct light (`toward` it,
/// `light` lux by colour) that comes in through its openings.
pub fn bounce(room: &RoomLight, toward: [f32; 3], light: [f32; 3]) -> [f32; 3] {
    if room.surface <= 0.0 || toward[2] <= 0.0 {
        return [0.0; 3];
    }
    let entering: f32 = room
        .openings
        .iter()
        .map(|(corners, weight)| {
            let n = area_normal(corners);
            (n[0] * toward[0] + n[1] * toward[1] + n[2] * toward[2]).abs() * weight
        })
        .sum();
    let spread = entering * ROOM_ALBEDO / (1.0 - ROOM_ALBEDO) / room.surface;
    light.map(|v| v * spread)
}

/// The vectors of `rooms` for the GPU and how many rooms they hold (those
/// that fit in `most` vectors), with the direct light for the bounce.
pub fn vectors(rooms: &[RoomLight], direct: Option<([f32; 3], [f32; 3])>, most: usize) -> (Vec<[f32; 4]>, u32) {
    let fits = rooms
        .iter()
        .scan(0usize, |used, r| {
            *used += 2 + 4 * r.openings.len();
            Some(*used)
        })
        .take_while(|&used| used <= most)
        .count();
    let rooms = &rooms[..fits];
    let mut headers = Vec::with_capacity(2 * rooms.len());
    let mut openings = Vec::new();
    let mut at = 2 * rooms.len();
    for room in rooms {
        headers.push([at as f32, room.openings.len() as f32, 0.0, 0.0]);
        let light = direct.map_or([0.0; 3], |(toward, light)| bounce(room, toward, light));
        headers.push([light[0], light[1], light[2], 0.0]);
        for (corners, weight) in &room.openings {
            for (k, c) in corners.iter().enumerate() {
                openings.push([c[0], c[1], c[2], if k == 0 { *weight } else { 0.0 }]);
            }
        }
        at += 4 * room.openings.len();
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

    #[test]
    fn the_sun_through_a_window_lights_its_room() {
        let room = RoomLight { openings: vec![(window(), 1.0)], surface: 60.0 };
        // The sun low and straight in: 2 m² of 1000 lux over 60 m².
        let lit = bounce(&room, [0.0, 0.8, 0.6], [1000.0, 900.0, 800.0]);
        let expected = 2.0 * 0.8 * 1000.0 * ROOM_ALBEDO / (1.0 - ROOM_ALBEDO) / 60.0;
        assert!((lit[0] - expected).abs() < 1e-3, "{lit:?}");
        // Along the window's plane, or under the horizon: nothing comes in.
        assert_eq!(bounce(&room, [1.0, 0.0, 0.0001], [1000.0; 3])[0].round(), 0.0);
        assert_eq!(bounce(&room, [0.0, 0.8, -0.1], [1000.0; 3]), [0.0; 3]);
    }

    #[test]
    fn rooms_pack_into_headers_then_openings() {
        let rooms = vec![RoomLight { openings: vec![(window(), 0.3)], surface: 10.0 }, RoomLight { openings: vec![], surface: 5.0 }];
        let (v, count) = vectors(&rooms, None, 64);
        assert_eq!(count, 2);
        assert_eq!(v.len(), 4 + 4);
        // The first room's openings start after the headers.
        assert_eq!(v[0], [4.0, 1.0, 0.0, 0.0]);
        assert_eq!(v[2], [8.0, 0.0, 0.0, 0.0]);
        assert_eq!(v[4], [0.0, 0.0, 0.0, 0.3]);
        // What does not fit is left out whole.
        assert_eq!(vectors(&rooms, None, 5).1, 0);
        assert_eq!(vectors(&rooms, None, 6).1, 1);
    }
}

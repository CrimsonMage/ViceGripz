//! The rooms behind an interior's windows (`standard_interior`; traced
//! in its deferred pixel program and the mesh program that feeds it).
//! A window does not model the room behind it: the program walks the eye's
//! ray into a box behind the glass and reads a cube map of a room where
//! the ray leaves the box, with a flat card of furniture standing in the
//! middle of the room (`families/interior.wgsl` draws it).
//!
//! What it reads:
//!
//! * the room's cube (the walls, floor and ceiling of one room; its up is
//!   +z and its back wall -y), a cube of its light (the lamps' glow, not
//!   every material has one) and a flat atlas of four cards of furniture
//!   in its quadrants;
//! * per vertex, the window's place on the front of its room cell (0 to
//!   1, x to the right and y down: a third set of coordinates), the
//!   room's size (a fourth set: x the depth over the height, one less its
//!   y the height in metres) and a colour stream of codes: red's low two
//!   bits the room's quarter turn about its up, green a fifth of the
//!   cell's width over its height, blue which card stands in it (255
//!   none), alpha a twentieth of the rooms across the cell;
//! * where a switch says the vertices do not give the size, the material
//!   gives the height, the width over the height and the depth over the
//!   height;
//! * the glass: its thickness, how it absorbs light on the way through
//!   (Beer and Lambert, per channel) and its refractive index; and the
//!   emissive map's glow, by day and by night.
//!
//! The values' names are not known: they are found by the hashes of
//! their names as the material lists them.

use crate::model::Material;
use crate::schema::hash;

/// The texture parameters: the room's cube, its light's cube, the card
/// atlas.
const ROOM_CUBE: u32 = 0x17d3_b5c2;
const LIGHT_CUBE: u32 = 0x633a_ef4d;
const CARD_ATLAS: u32 = 0x6994_ef3f;
/// The room's size where the material gives it: the height in metres,
/// the width over the height, the depth over the height; and the switch
/// (1: the vertices give the size).
const HEIGHT: u32 = 0x2881_a0ff;
const ASPECT: u32 = 0x423c_65a2;
const DEPTH: u32 = 0x6e91_0098;
const SIZE_BY_VERTICES: u32 = 0x6ad7_14d8;
/// Where the card stands, as a share of the room's depth.
const CARD_DEPTH: u32 = 0xeb3b_e113;
/// The glass: its refractive index (1 bends nothing), its absorption per
/// metre (rgb) with the share that passes untinted, its thickness in
/// metres and the longest path through it.
const REFRACTIVE_INDEX: u32 = 0xb1c9_dc1e;
const ABSORPTION: u32 = 0x1c25_0a16;
const THICKNESS: u32 = 0x0f2e_7960;
const LONGEST_PATH: u32 = 0x5775_351a;
/// The glass's scale on the room's light, and its switch (1: on). Their
/// names are not known; the title's interior program reads them (0x188
/// and 0x198 into its values: `families/interior.wgsl`'s `room_gates`).
const GLASS_SCALE: u32 = 0x4c9a_8b79;
const GLASS_SCALE_ON: u32 = 0xfcb8_b63c;
/// The glow: its multiplier by night (below 0: the day's), its fall-off
/// as the window turns from the eye (a power) and its exponent per
/// channel.
const NIGHT_MULTIPLIER: u32 = 0x823d_5749;
const FALLOFF: u32 = 0x7fbc_292c;
const EXPONENT: u32 = 0x5fcb_8723;

/// The rows of values the GPU takes (`families/interior.wgsl`).
pub const ROOM_ROWS: usize = 4;

/// An interior's room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Room {
    /// The room's cube and its light's cube (keys; the second may be
    /// missing).
    pub cubes: [Option<u64>; 2],
    /// The card atlas (a key), if it is found.
    pub atlas: Option<u64>,
    /// The size the material gives, as f32 bits (the height in metres,
    /// the width over the height, the depth over the height), where its
    /// switch says the vertices do not give it.
    pub size: Option<[u32; 3]>,
    /// As f32 bits: the card's depth (a share of the room's), the glass's
    /// refractive index, the glow's multiplier by day and by night; the
    /// absorption (rgb) and the share passing untinted; the thickness,
    /// the longest path, the glow's fall-off, the glass's scale on the
    /// room's light (below 0: off); the glow's exponent (rgb).
    pub rows: [[u32; 4]; ROOM_ROWS],
}

/// A window vertex's room as the GPU takes it (`gpu::CpuModel`): its
/// place on the front of the room cell, the room's height in metres and
/// its depth over its height, and the codes (the colour stream's bytes,
/// green the cell's width over its height in fifths).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowPoint {
    pub place: [f32; 2],
    pub size: [f32; 2],
    pub codes: [u8; 4],
}

impl Room {
    /// The room of `material` (of the shader named `shader`), whose
    /// texture parameters `key` finds by their hashes; none if it is not
    /// an interior's or its room's cube is not found.
    pub fn of(shader: &str, material: &Material, key: impl Fn(u32) -> Option<u64>) -> Option<Room> {
        if !shader.contains("interior") {
            return None;
        }
        let room = key(ROOM_CUBE)?;
        let one = |parameter: u32, otherwise: f32| {
            material.value(parameter).map_or(otherwise, |v| v.value[0])
        };
        let size = (one(SIZE_BY_VERTICES, 0.0) != 1.0)
            .then(|| [one(HEIGHT, 2.5), one(ASPECT, 1.0), one(DEPTH, 1.0)].map(f32::to_bits));
        let absorption = material.value(ABSORPTION).map_or([0.0; 4], |v| v.value);
        let exponent = material
            .value(EXPONENT)
            .filter(|v| v.count >= 3)
            .map_or([1.0; 3], |v| [v.value[0], v.value[1], v.value[2]]);
        let rows = [
            [
                one(CARD_DEPTH, 0.5),
                one(REFRACTIVE_INDEX, 1.0),
                one(hash("emissivemultiplier"), 1.0),
                one(NIGHT_MULTIPLIER, -1.0),
            ],
            absorption,
            [
                one(THICKNESS, 0.0),
                one(LONGEST_PATH, 1.0),
                one(FALLOFF, 0.0),
                if one(GLASS_SCALE_ON, 0.0) == 1.0 { one(GLASS_SCALE, 1.0) } else { -1.0 },
            ],
            [exponent[0], exponent[1], exponent[2], 0.0],
        ];
        Some(Room {
            cubes: [Some(room), key(LIGHT_CUBE)],
            atlas: key(CARD_ATLAS),
            size,
            rows: rows.map(|row| row.map(f32::to_bits)),
        })
    }

    /// A window vertex's room from its extra coordinates (`extra`: the
    /// place on the cell's front, then the size set) and its codes: the
    /// vertices' size, or the material's where it gives it (its width
    /// then written into the codes' green).
    pub fn point(&self, extra: [f32; 4], codes: [u8; 4]) -> WindowPoint {
        let place = [extra[0], extra[1]];
        let Some(size) = self.size.map(|s| s.map(f32::from_bits)) else {
            return WindowPoint {
                place,
                size: [(1.0 - extra[3]).max(0.01), extra[2].max(0.01)],
                codes,
            };
        };
        let [height, aspect, depth] = size;
        let width = (aspect / 5.0 * 255.0).round().clamp(1.0, 255.0) as u8;
        WindowPoint {
            place,
            size: [height.max(0.01), depth.max(0.01)],
            codes: [codes[0], width, codes[2], codes[3]],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;

    fn value(parameter: u32, v: [f32; 4], count: u8) -> Value {
        Value {
            parameter,
            offset: 0,
            count,
            value: v,
        }
    }

    fn one(parameter: u32, v: f32) -> Value {
        value(parameter, [v, 0.0, 0.0, 0.0], 1)
    }

    #[test]
    fn a_room_needs_an_interior_shader_and_its_cube() {
        let material = Material::default();
        let found = |p: u32| (p == ROOM_CUBE).then_some(7);
        assert!(Room::of("standard", &material, found).is_none());
        assert!(Room::of("standard_interior", &material, |_| None).is_none());
        let room = Room::of("standard_interior", &material, found).unwrap();
        assert_eq!(room.cubes, [Some(7), None]);
        assert_eq!(room.atlas, None);
    }

    #[test]
    fn the_glass_scale_counts_only_where_its_switch_is_on() {
        let found = |p: u32| (p == ROOM_CUBE).then_some(7);
        let scale = |values: Vec<Value>| f32::from_bits(Room::of("standard_2lyr_interior", &Material { values, ..Material::default() }, found).unwrap().rows[2][3]);
        assert_eq!(scale(vec![one(GLASS_SCALE_ON, 1.0), one(GLASS_SCALE, 0.75)]), 0.75);
        assert_eq!(scale(vec![one(GLASS_SCALE_ON, 0.0), one(GLASS_SCALE, 0.75)]), -1.0);
        assert_eq!(scale(vec![one(GLASS_SCALE, 0.75)]), -1.0);
    }

    #[test]
    fn the_vertices_give_the_size_where_the_switch_says_so() {
        let material = Material {
            values: vec![
                one(SIZE_BY_VERTICES, 1.0),
                one(HEIGHT, 2.5),
                one(ABSORPTION, 15.0),
            ],
            ..Material::default()
        };
        let room = Room::of("standard_interior", &material, |_| Some(1)).unwrap();
        assert_eq!(room.size, None);
        // Height one less the fourth coordinate's y, depth its x.
        let point = room.point([0.25, 0.5, 1.0, -3.05], [3, 102, 30, 26]);
        assert_eq!(point.place, [0.25, 0.5]);
        assert!((point.size[0] - 4.05).abs() < 1e-5 && point.size[1] == 1.0);
        assert_eq!(point.codes, [3, 102, 30, 26]);
        assert_eq!(f32::from_bits(room.rows[1][0]), 15.0);
    }

    #[test]
    fn else_the_material_gives_the_size_and_the_width() {
        let material = Material {
            values: vec![one(HEIGHT, 3.0), one(ASPECT, 2.0), one(DEPTH, 1.5)],
            ..Material::default()
        };
        let room = Room::of("standard_interior", &material, |_| Some(1)).unwrap();
        let point = room.point([0.0, 0.0, 9.0, 9.0], [1, 0, 255, 26]);
        assert_eq!(point.size, [3.0, 1.5]);
        // Width over height 2: two fifths of 255.
        assert_eq!(point.codes, [1, 102, 255, 26]);
    }
}

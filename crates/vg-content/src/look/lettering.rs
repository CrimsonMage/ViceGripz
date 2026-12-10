//! Lettering drawn by a distance field: the words, figures, arrows and
//! route shields on upright sign faces, each glyph a quad cut from a font
//! atlas (`families/world.wgsl`'s `lettering_coverage` draws them). Road
//! paint is other decals.
//!
//! * `standard_decal_blend_text` (a sign's near level; traced
//!   in its G-buffer pixel program, the evaluator's feed 48): a blending
//!   decal covering where the font atlas's distance field (`fontdiffusemap`,
//!   one channel of 512 by 512: letters, digits, arrows, route shields)
//!   reaches a threshold, a hard test, the threshold lowered a little
//!   with the distance so a far glyph is bolder; the colour's and the
//!   vertices' alpha are not read. Its colour is the tint palette's
//!   (each glyph its own column) times the decal's colour.
//! * `distance_map` (the same models' far level; traced in its pixel
//!   program, the evaluator's standard-variants note 4): the same atlas
//!   (`distancemap`), coloured by the tint palette alone (no colour
//!   texture), with no lighting terms.
//!
//! Without the field each glyph's quad had been drawn whole: a sign's
//! words came out as rows of white blocks.
//!
//! The textures and values are found by the hashes of their parameters'
//! names as the material lists them.

use crate::model::Material;

/// The text decal's font atlas (`fontdiffusemap`).
const FONT_ATLAS: u32 = 0xcdab_98a0;
/// The far level's atlas (`distancemap`).
const DISTANCE_ATLAS: u32 = 0x0dbc_5a4e;
/// The text decal's threshold (0.5 measured), how much lower it goes
/// with the distance (0.05) and the switch of that (1).
const THRESHOLD: u32 = 0x601e_5d15;
const BOLDER: u32 = 0x73aa_c108;
const BOLDER_SWITCH: u32 = 0xf21f_cdee;

/// A material's lettering: the atlas it is cut from, whether its colour
/// is the tint palette's alone (the far level; else the palette's times
/// the decal's colour), and the near level's threshold and how much lower
/// it goes far off (f32 bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lettering {
    pub atlas: u64,
    pub palette_colour: bool,
    pub threshold: [u32; 2],
}

impl Lettering {
    /// The lettering of a material of the shader named `shader`, where it
    /// is one and its atlas is found (`find` gives the texture of a
    /// parameter).
    pub fn of(shader: &str, material: &Material, find: impl Fn(u32) -> Option<u64>) -> Option<Lettering> {
        let (parameter, palette_colour) = match shader {
            "distance_map" => (DISTANCE_ATLAS, true),
            name if name.ends_with("_text") => (FONT_ATLAS, false),
            _ => return None,
        };
        let value = |hash: u32, default: f32| material.value(hash).map_or(default, |v| v.value[0]);
        let bolder = if value(BOLDER_SWITCH, 1.0) == 0.0 { 0.0 } else { value(BOLDER, 0.05) };
        let threshold = [value(THRESHOLD, 0.5), bolder].map(f32::to_bits);
        find(parameter).map(|atlas| Lettering { atlas, palette_colour, threshold })
    }

    /// The row the program reads it by (the layer masks' row, which a
    /// decal has not): 1; 1 where the colour is the palette's alone; the
    /// threshold and how much lower it goes far off.
    pub fn row(&self) -> [u32; 4] {
        let [threshold, bolder] = self.threshold;
        [1.0f32.to_bits(), if self.palette_colour { 1.0f32.to_bits() } else { 0 }, threshold, bolder]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;

    #[test]
    fn the_text_decal_and_the_far_level_take_their_atlases() {
        let find = |p: u32| Some(u64::from(p));
        let bare = Material::default();
        let near = Lettering::of("standard_decal_blend_text", &bare, find).unwrap();
        assert_eq!((near.atlas, near.palette_colour), (u64::from(FONT_ATLAS), false));
        assert_eq!(near.threshold, [0.5f32.to_bits(), 0.05f32.to_bits()]);
        let far = Lettering::of("distance_map", &bare, find).unwrap();
        assert_eq!((far.atlas, far.palette_colour), (u64::from(DISTANCE_ATLAS), true));
        assert_eq!(Lettering::of("standard_decal_blend", &bare, find), None);
        // An atlas not found draws no lettering.
        assert_eq!(Lettering::of("distance_map", &bare, |_| None), None);
    }

    #[test]
    fn the_threshold_is_the_materials_and_its_switch_turns_the_bolding_off() {
        let value = |parameter: u32, v: f32| Value { parameter, offset: 0, count: 1, value: [v, 0.0, 0.0, 0.0] };
        let material = Material { values: vec![value(THRESHOLD, 0.4), value(BOLDER, 0.1), value(BOLDER_SWITCH, 0.0)], ..Material::default() };
        let near = Lettering::of("standard_decal_blend_text", &material, |p| Some(u64::from(p))).unwrap();
        assert_eq!(near.threshold, [0.4f32.to_bits(), 0]);
        assert_eq!(near.row()[2..], [0.4f32.to_bits(), 0]);
    }
}

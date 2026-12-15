//! The four-layer materials (`standard_uber_4lyr_*`): their textures in
//! the GPU's order and their values from the second block of constants,
//! as their programs read them.

use std::path::Path;

use super::{MATERIAL_ROWS, MaterialValues, TEXTURE_SLOTS};
use crate::model::Material;
use crate::textures::Library;

/// Textures of a four-layer material the GPU binds: each layer's colour,
/// normal map and surface map, the mask that weighs them, the overlay,
/// the wide normal map.
pub const UBER_TEXTURES: usize = 15;

/// The four-layer wide normal map's inset: a 512-texel map's coordinates
/// scaled and moved so its edges' texels are read at their middles.
const WIDE_INSET: (f32, f32) = (0.996_093_75, 0.001_953_125);

/// A four-layer material (`standard_uber_4lyr_*`, the most used shaders
/// after `standard`: a third of the world's materials), as its programs
/// read it (traced in its ray-traced resolve and pixel programs):
///
/// * its sixteen textures stand in one order (their names are not
///   known): the surface maps of layers 1 and 3, the mask, a map of the
///   parallax's steps, the surface maps of layers 0 and 2, the normal
///   map of layer 3, the wide normal map, the colour of layer 2, the normal maps
///   of layers 1 and 2, the colours of layers 1, 3 and 0, the normal map
///   of layer 0, an overlay colour;
/// * a surface map's green is the roughness, its blue the height;
/// * the mask's red, green and blue weigh layers 0 to 2, what is left
///   layer 3; the weights are sharpened by the layers' heights (a
///   threshold, a contrast and a softness per layer);
/// * the layers' values are in the material's second block of constants:
///   two coordinate transforms (scale xy, offset zw) at 0x00 and 0x10,
///   which one each layer takes at 0x20 (1 the first), the bumpiness per
///   layer at 0x60, and contrast, threshold and softness per layer at
///   0xf0, 0x100 and 0x110 (0x20 lower in the `dfm` shaders without
///   `dpm`);
/// * each layer is tinted by the first colour stream (a scale and an
///   amount per layer, by multiplying or by the colour's luminance) and an
///   overlay colour (a sixteenth texture) is laid over it (an intensity,
///   an amount and how per layer); these values start at 0x130 in the
///   `dpm` shaders, 0x120 in the others, 0x100 in the `dfm` ones without
///   `dpm`: the overlay's mode, intensity and amount, the tint's mode,
///   scale and amount per layer, then whether to tint (+0x60), whether the
///   surface map's alpha masks the overlay (+0x74) and the tint (+0x78);
///   the overlay's coordinate set is at 0x78;
/// * the parallax shaders (`pxm`, `spx`) march the coordinates over the
///   dominant layer's height (its surface map's blue): the depth per layer
///   at 0xe0, a height bias per layer at 0xd0 (the `dpm` ones displace
///   by tessellation instead);
/// * the same two give a puddle's depth for the lighting's wetness in
///   every one that states them (rows 16 and 17; the parallax reads them
///   there too);
/// * a wide normal map over all the layers (the eighth texture), read on
///   the set 0x90 names (1 the first, 2 the second, else the third, not
///   carried) through the transform at 0x80 (scale xy, offset zw; moved
///   half a texel in from each edge of a 512 map where 0x94 is over 1),
///   and bent in by a strength per layer at 0xc0 weighed by the layers'
///   weights (rows 14, 15 and 18; not in the `dfm` shaders without `dpm`,
///   whose offsets are not traced);
/// * each layer's height as the weathering reads it (the surface map's
///   blue around 126/255, scaled by 0xa0 and moved by 0xb0 per layer;
///   rows 19 and 20; 0 in the `dfm` shaders without `dpm`, flat).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Uber {
    /// Colours of layers 0 to 3, their normal maps, their surface maps,
    /// the mask, the overlay.
    pub textures: [Option<u64>; UBER_TEXTURES],
    /// As f32 bits: the two transforms, the coordinate set per layer, the
    /// bumpiness, the contrast, the threshold and the softness per layer;
    /// the overlay's mode, intensity and amount, the tint's mode, scale
    /// and amount per layer; the switches (tint, overlay by the mask,
    /// tint by the mask, the overlay's coordinate set); the wide normal
    /// map's transform and strengths per layer; the puddle's (and the
    /// parallax's) depth and offset per layer; the wide normal map's set;
    /// the weathering's height scale and bias per layer.
    pub values: MaterialValues,
    /// A parallax shader (`pxm`, `spx`): it marches over rows 16 and 17.
    pub parallax: bool,
}

impl Uber {
    /// Positions of the textures in the material's order: colours,
    /// normal maps, surface maps (layers 0 to 3), the mask, the overlay,
    /// the wide normal map (the title's eighth word; its seventh, the
    /// shared detail array, is not in the file).
    const ORDER: [usize; UBER_TEXTURES] = [13, 11, 8, 12, 14, 9, 10, 6, 4, 0, 5, 1, 2, 15, 7];

    pub(super) fn of(shader: &str, material: &Material, library: &Library, own: Option<&Path>) -> Option<Uber> {
        if !shader.contains("uber_4lyr") || material.textures.len() != 16 {
            return None;
        }
        let key = |k: usize| material.textures.get(k).and_then(|t| library.key(t, own));
        let parallax = shader.contains("_pxm") || shader.contains("_spx");
        Some(Uber { textures: Self::ORDER.map(key), values: Self::values_of(shader, &material.second), parallax })
    }

    /// The values a material's second block of constants holds for the
    /// shader named `shader` (as f32 bits; 0 where the block is short).
    pub(super) fn values_of(shader: &str, second: &[u8]) -> MaterialValues {
        let deforming = shader.contains("_dfm") && !shader.contains("_dpm");
        let sharpening = if deforming { 0xd0 } else { 0xf0 };
        let tints = if deforming { 0x100 } else if shader.contains("_dpm") { 0x130 } else { 0x120 };
        let word = |at: usize| second.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or_default()));
        let float4 = |at: usize| -> [u32; 4] { std::array::from_fn(|k| word(at + 4 * k)) };
        let switches = [word(tints + 0x60), word(tints + 0x74), word(tints + 0x78), word(0x78)];
        // The puddle's depth and offset per layer, the parallax's march
        // depth and height bias in the shaders that march (not in the
        // `dfm` ones without `dpm`, which drop them and never march).
        let (puddle_depth, puddle_offset) = if deforming { ([0; 4], [0; 4]) } else { (float4(0xe0), float4(0xd0)) };
        let (wide_transform, wide_strengths, wide_set) = if deforming { ([0; 4], [0; 4], 0) } else { Self::wide_normal(&word) };
        let (height_scale, height_bias) = if deforming { ([0; 4], [0; 4]) } else { (float4(0xa0), float4(0xb0)) };
        // Each layer's switch that hands its share to the tile's terrain
        // term (1 the ground under it shows; the evaluator's ground-kinds
        // note, 5.4).
        let terrain_switches = if deforming { [0; 4] } else { float4(0x30) };
        [
            float4(0x00),
            float4(0x10),
            float4(0x20),
            float4(0x60),
            float4(sharpening),
            float4(sharpening + 0x10),
            float4(sharpening + 0x20),
            float4(tints),
            float4(tints + 0x10),
            float4(tints + 0x20),
            float4(tints + 0x30),
            float4(tints + 0x40),
            float4(tints + 0x50),
            switches,
            wide_transform,
            wide_strengths,
            puddle_depth,
            puddle_offset,
            [wide_set, 0, 0, 0],
            height_scale,
            height_bias,
            terrain_switches,
        ]
    }

    /// The wide normal map's transform (the half-texel inset folded in
    /// where 0x94 asks for it), its strength per layer, and its set as
    /// f32 bits (1 the first, 2 the second; 0, and no strength, for the
    /// third, which is not carried), from the second block's `word`s.
    fn wide_normal(word: &impl Fn(usize) -> u32) -> ([u32; 4], [u32; 4], u32) {
        let float = |at: usize| f32::from_bits(word(at));
        let set = float(0x90);
        if set != 1.0 && set != 2.0 {
            return ([0; 4], [0; 4], 0);
        }
        let [sx, sy, ox, oy] = [0x80, 0x84, 0x88, 0x8c].map(float);
        let transform = if float(0x94) > 1.0 { [sx * WIDE_INSET.0, sy * WIDE_INSET.0, ox * WIDE_INSET.0 + WIDE_INSET.1, oy * WIDE_INSET.0 + WIDE_INSET.1] } else { [sx, sy, ox, oy] };
        let strengths = std::array::from_fn(|k| word(0xc0 + 4 * k));
        (transform.map(f32::to_bits), strengths, set.to_bits())
    }

    /// The values as floats (`values`' order).
    pub fn floats(&self) -> [[f32; 4]; MATERIAL_ROWS] {
        self.values.map(|v| v.map(f32::from_bits))
    }
}

// The look sizes its slots by these textures.
const _: () = assert!(TEXTURE_SLOTS == 9 + UBER_TEXTURES);

//! The batched props' lowest level (`prop_batch_slod` and its kin; the
//! `prop` family): the values its pixel program reads, as traced in the
//! program's translation (`PS_DeferredTextured_*`). The level has no
//! maps: its colour is the tint palette's (the mesh program fetches the
//! texel and hands it over), its metalness and roughness two values of
//! its own; the roughness then grows toward grazing angles and by the
//! normal's spread as a standard material's does (`Look::surface`). The
//! props' higher levels are `standard` programs and draw as such.
//!
//! The values' names are not known: they are found by the hashes of
//! their names as the material lists them.

use crate::model::Material;

/// The lowest level's metalness and roughness.
const METAL: u32 = 0x2ebb_bd7c;
const ROUGHNESS: u32 = 0x7327_db0c;
/// How much rougher it gets toward grazing angles, and the strength of
/// its specular anti-aliasing (the same values a standard material has).
const GRAZING: u32 = 0x8f29_6ec1;
const ANTI_ALIAS: u32 = 0xa31b_f40f;

/// The lowest level's values, as f32 bits: its metalness and roughness
/// (the GPU's row, `families/props.wgsl`), and the standard surface rows
/// (`Look::surface`: no tint of the material's own, so the palette's
/// colour stays whole; the anti-aliasing and the grazing factor). None
/// where the material does not state the metalness and roughness.
pub fn lowest(material: &Material) -> Option<([u32; 4], [[u32; 4]; 2])> {
    let one = |parameter: u32| material.value(parameter).map(|v| v.value[0]);
    let (metal, roughness) = (one(METAL)?, one(ROUGHNESS)?);
    let surface = [[0.0; 4], [0.0, one(ANTI_ALIAS).unwrap_or(0.0), one(GRAZING).unwrap_or(0.0), 0.0]];
    Some(([metal, roughness, 0.0, 0.0].map(f32::to_bits), surface.map(|row| row.map(f32::to_bits))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;

    fn value(parameter: u32, offset: u16, v: f32) -> Value {
        Value { parameter, offset, count: 1, value: [v, 0.0, 0.0, 0.0] }
    }

    #[test]
    fn the_lowest_level_reads_its_metal_roughness_and_surface_terms() {
        let material = Material {
            values: vec![value(METAL, 0x28, 0.25), value(ROUGHNESS, 0x2c, 0.75), value(GRAZING, 0x38, 1.5), value(ANTI_ALIAS, 0x88, 0.5)],
            ..Material::default()
        };
        let (row, surface) = lowest(&material).unwrap();
        assert_eq!(row.map(f32::from_bits), [0.25, 0.75, 0.0, 0.0]);
        assert_eq!(surface.map(|r| r.map(f32::from_bits)), [[0.0; 4], [0.0, 0.5, 1.5, 0.0]]);
    }

    #[test]
    fn without_its_metal_and_roughness_it_is_not_the_lowest_level() {
        assert_eq!(lowest(&Material::default()), None);
        let half = Material { values: vec![value(METAL, 0, 1.0)], ..Material::default() };
        assert_eq!(lowest(&half), None);
    }
}

//! The special looks the title lights by programs of their own (its
//! tiled lighting picks one per pixel by a material id the G-buffer
//! carries): which a material takes and the values its G-buffer program
//! hands over (`families/lobes.wgsl` draws them).
//!
//! * A retroreflector (`standard_retroreflection`, `_batch`, `_dirt`,
//!   `_decal_blend`, `prop_batch_retroreflection`; traced in its deferred
//!   pixel program): material id 9 (25 where a switch is set), its mask
//!   in target2.w: the red of its mask texture, else the packed map's
//!   alpha inverted over a threshold, plus a bias.
//! * Anisotropy (`standard_anisotropy`, `standard_fabric_anisotropy*`):
//!   its direction and strength in target5.xy, from a texture read at the
//!   coordinates scaled by a tiling (its blue the strength) and a turn of
//!   the tangent in half turns.
//! * Iridescence (`standard_iridescence*`): a thin film, its thickness a
//!   texture's red raised to an exponent times a thickness, its index
//!   handed over as (index - 1) / 2.
//!
//! The values' names are not known: they are found by the hashes of
//! their names as the material lists them.

use crate::model::Material;

/// The retroreflector's mask texture.
const RETROREFLECTION_MASK: u32 = 0xdecb_a2cd;
/// The mask's bias and threshold where it comes from the packed map.
const MASK_BIAS: u32 = 0x8b85_82ac;
const MASK_THRESHOLD: u32 = 0x3819_99f3;
/// The anisotropy's texture, turn (half turns) and tiling (xy).
const ANISOTROPY_MAP: u32 = 0x2559_8509;
const ANISOTROPY_TURN: u32 = 0x38a8_69cc;
const ANISOTROPY_TILING: u32 = 0x4823_f23b;
/// The thin film's thickness map, its exponent, thickness and index.
const FILM_MAP: u32 = 0x4a96_01ba;
const FILM_EXPONENT: u32 = 0x44ca_7f19;
const FILM_THICKNESS: u32 = 0x9e64_d03b;
const FILM_INDEX: u32 = 0xe299_0fcc;

/// Which special look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Retroreflection,
    Anisotropy,
    Iridescence,
}

/// A material's special look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lobe {
    pub kind: Kind,
    /// Its texture (a key), if it names one that is found.
    pub texture: Option<u64>,
    /// As f32 bits, the GPU's row: a retroreflector's mask bias and
    /// threshold, whether it reflects back whole (a decal); an anisotropy's turn and tiling xy; a film's
    /// thickness, exponent and index; last whether the texture is named
    /// (1).
    pub row: [u32; 4],
}

impl Lobe {
    /// The special look of `material` (of the shader named `shader`),
    /// whose texture parameters `key` finds by their hashes; none for the
    /// standard look.
    pub fn of(shader: &str, material: &Material, key: impl Fn(u32) -> Option<u64>) -> Option<Lobe> {
        let one = |parameter: u32, otherwise: f32| {
            material.value(parameter).map_or(otherwise, |v| v.value[0])
        };
        let named = |texture: Option<u64>| if texture.is_some() { 1.0 } else { 0.0 };
        if shader.contains("retroreflection") {
            // A retroreflecting decal (a road marking's paint) reflects
            // back wherever it is drawn: its own mask texture is not read
            // (there are hundreds, one a marking, and they crowded the
            // world's textures out).
            let decal = shader.contains("decal");
            let texture = key(RETROREFLECTION_MASK).filter(|_| !decal);
            let whole = if decal { 1.0 } else { 0.0 };
            let row = [
                one(MASK_BIAS, 0.0),
                one(MASK_THRESHOLD, 0.0),
                whole,
                named(texture),
            ];
            return Some(Lobe {
                kind: Kind::Retroreflection,
                texture,
                row: row.map(f32::to_bits),
            });
        }
        if shader.contains("anisotropy") {
            let texture = key(ANISOTROPY_MAP);
            let tiling = material
                .value(ANISOTROPY_TILING)
                .filter(|v| v.count >= 2)
                .map_or([1.0, 1.0], |v| [v.value[0], v.value[1]]);
            let row = [
                one(ANISOTROPY_TURN, 0.0),
                tiling[0],
                tiling[1],
                named(texture),
            ];
            return Some(Lobe {
                kind: Kind::Anisotropy,
                texture,
                row: row.map(f32::to_bits),
            });
        }
        if shader.contains("iridescence") {
            let texture = key(FILM_MAP);
            let row = [
                one(FILM_THICKNESS, 0.0),
                one(FILM_EXPONENT, 1.0),
                one(FILM_INDEX, 1.5),
                named(texture),
            ];
            return Some(Lobe {
                kind: Kind::Iridescence,
                texture,
                row: row.map(f32::to_bits),
            });
        }
        None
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

    #[test]
    fn a_retroreflector_takes_its_mask_and_its_packed_terms() {
        let material = Material {
            values: vec![
                value(MASK_BIAS, [0.1, 0.0, 0.0, 0.0], 1),
                value(MASK_THRESHOLD, [0.5, 0.0, 0.0, 0.0], 1),
            ],
            ..Material::default()
        };
        assert!(Lobe::of("standard", &material, |_| Some(1)).is_none());
        let lobe = Lobe::of("standard_retroreflection", &material, |p| {
            (p == RETROREFLECTION_MASK).then_some(9)
        })
        .unwrap();
        assert_eq!((lobe.kind, lobe.texture), (Kind::Retroreflection, Some(9)));
        assert_eq!(lobe.row.map(f32::from_bits), [0.1, 0.5, 0.0, 1.0]);
        let unmasked = Lobe::of("prop_batch_retroreflection", &material, |_| None).unwrap();
        assert_eq!(f32::from_bits(unmasked.row[3]), 0.0);
        // A decal's mask texture is not read: it reflects back whole.
        let decal = Lobe::of(
            "standard_2lyr_retroreflection_decal_blend",
            &material,
            |_| Some(9),
        )
        .unwrap();
        assert_eq!(decal.texture, None);
        assert_eq!(decal.row.map(f32::from_bits), [0.1, 0.5, 1.0, 0.0]);
    }

    #[test]
    fn a_film_takes_its_thickness_exponent_and_index() {
        let one = |parameter: u32, v: f32| value(parameter, [v, 0.0, 0.0, 0.0], 1);
        let material = Material {
            values: vec![
                one(FILM_THICKNESS, 1.5),
                one(FILM_EXPONENT, 2.0),
                one(FILM_INDEX, 1.7),
            ],
            ..Material::default()
        };
        let lobe = Lobe::of("standard_iridescence_dirt", &material, |_| None).unwrap();
        assert_eq!((lobe.kind, lobe.texture), (Kind::Iridescence, None));
        assert_eq!(lobe.row.map(f32::from_bits), [1.5, 2.0, 1.7, 0.0]);
    }

    #[test]
    fn an_anisotropy_takes_its_turn_and_tiling() {
        let material = Material {
            values: vec![
                value(ANISOTROPY_TURN, [0.25, 0.0, 0.0, 0.0], 1),
                value(ANISOTROPY_TILING, [4.0, 2.0, 0.0, 0.0], 2),
            ],
            ..Material::default()
        };
        let lobe = Lobe::of("standard_fabric_anisotropy", &material, |p| {
            (p == ANISOTROPY_MAP).then_some(3)
        })
        .unwrap();
        assert_eq!((lobe.kind, lobe.texture), (Kind::Anisotropy, Some(3)));
        assert_eq!(lobe.row.map(f32::from_bits), [0.25, 4.0, 2.0, 1.0]);
    }
}

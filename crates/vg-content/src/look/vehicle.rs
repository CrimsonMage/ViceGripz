//! Vehicles' and weapons' materials as their shaders' programs read them
//! (the window's `families/vehicle.wgsl` draws them): which kind of
//! surface a material is, the values its program takes from it, and the
//! textures it reads.
//!
//! Traced in the title's programs:
//!
//! * `standard_vehicle_2lyr` (and its `_lod`, `_cutout`, `_secmo`,
//!   `_prop` variants) draws a vehicle with its *vehicle variation* pixel
//!   program, which reads the first layer only: its colour, normal map
//!   (`lyr0bumpiness`), `materiala` map (red the metalness, green the
//!   roughness) and `materialb` map (its alpha, less a material value, a
//!   material of its own in the G-buffer, not drawn here), by the set of
//!   coordinates `lyr0uvset` names. The
//!   paint's colour, its metal and roughness ranges and its wear layers
//!   come from per-part records the game fills from the vehicle's colours;
//!   the colour texture is mixed with the paint by a material value
//!   ([`TEXTURE_SHARE`]: 0 all paint, 1 all texture).
//! * `weapon` reads no colour: its specular map's red is a region id
//!   (`min(7, 63 r)`), each region coloured and finished from per-weapon
//!   records.
//!
//! The material values the programs read whose names are not known are
//! asked by the hashes of their names, as the shaders' descriptions list
//! them with their offsets in the material's constants.

use crate::model::Material;
use crate::schema::hash;

/// `standard_vehicle_2lyr`'s value at 0xd0 of its constants: how much of
/// the colour texture shows over the paint (name not known).
pub const TEXTURE_SHARE: u32 = 0x5f88_dae9;

/// What kind of surface a vehicle's or weapon's material is; its number
/// is what the program tells them apart by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The body's two-layer material: paint where its colour texture
    /// gives way, under a clear coat.
    Paint = 1,
    /// A two-layer material drawn by its textures alone (an interior, a
    /// grille, a badge's surround).
    Trim = 2,
    Glass = 3,
    /// A lamp's emissive surface.
    Lamp = 4,
    Tyre = 5,
    /// A rim's metal.
    Wheel = 6,
    /// A lamp's cover: coloured, blended.
    Lens = 7,
    /// The `weapon` shader: regions by the specular map's red.
    WeaponRegions = 8,
    /// `weapon_standard`: colour, normal, metal and roughness maps.
    WeaponStandard = 9,
}

impl Kind {
    /// The kind a shader's name says (lower case), if it is a vehicle's
    /// or a weapon's; decals and adverts keep their family and are none.
    pub fn of_shader(name: &str) -> Option<Kind> {
        if name.starts_with("weapon") {
            return Some(if name.starts_with("weapon_standard") { Kind::WeaponStandard } else { Kind::WeaponRegions });
        }
        if !name.contains("vehicle") || ["decal", "licenseplate", "advert", "signs", "clip_wind"].iter().any(|w| name.contains(w)) {
            return None;
        }
        let kind = if name.contains("glass") {
            Kind::Glass
        } else if name.contains("tyre") {
            Kind::Tyre
        } else if name.contains("wheel") || name.contains("brakedisc") {
            Kind::Wheel
        } else if name.contains("emissive") {
            Kind::Lamp
        } else if name.contains("reflector") || name.contains("alpha") {
            Kind::Lens
        } else {
            Kind::Paint
        };
        Some(kind)
    }
}

/// A vehicle's or weapon's material as its program takes it: the kind,
/// and its values as f32 bits in the layout of the first three rows of
/// the GPU's material values (`families/vehicle.wgsl`): the kind, the
/// colour texture's share, 0, and whether the metal and roughness map is
/// read; the clear coat's strength and roughness and the flakes' density
/// and strength; the emissive multiplier, the glass's opacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shading {
    pub kind: Kind,
    pub values: [[u32; 4]; 3],
}

/// The values a coat of paint is drawn with, where the paint's own (its
/// per-part records) are not read: a coat of reflectance 0.02 nearly
/// smooth, flakes a fifth of a millimetre apart.
const COAT: [f32; 4] = [1.0, 0.03, 5000.0, 0.06];

/// How opaque glass is seen square on, before its tint texture's alpha
/// (the title's glass draws forward; its program is not traced).
const GLASS_OPACITY: f32 = 0.35;

impl Shading {
    /// The shading of `material`, drawn with the shader named `shader`
    /// (lower case), where it is a vehicle's or a weapon's; `mapped`: its
    /// metal and roughness map is bound.
    pub fn of(shader: &str, material: &Material, mapped: bool) -> Option<Shading> {
        let kind = Kind::of_shader(shader)?;
        let value = |parameter: u32, default: f32| material.value(parameter).map_or(default, |v| v.value[0]);
        let share = if kind == Kind::Paint { value(TEXTURE_SHARE, 0.0) } else { 1.0 };
        let coat = if kind == Kind::Paint { COAT } else { [0.0; 4] };
        let glass_opacity = if matches!(kind, Kind::Glass | Kind::Lens) { GLASS_OPACITY } else { 0.0 };
        let floats = [
            [f32::from(kind as u8), share, 0.0, f32::from(u8::from(mapped))],
            coat,
            [value(hash("emissivemultiplier"), 1.0), glass_opacity, 0.0, 0.0],
        ];
        let mut values = [[0u32; 4]; 3];
        for (slot, row) in values.iter_mut().zip(floats) {
            *slot = row.map(f32::to_bits);
        }
        Some(Shading { kind, values })
    }

    /// As a paint that shows no texture: a two-layer material whose colour
    /// is in no database stands for paint wholly.
    pub fn all_paint(mut self) -> Shading {
        self.values[0][1] = 0f32.to_bits();
        self
    }

    /// The same values drawn as `kind` (a body's material without textures
    /// is a window; one that shows its texture whole is trim): a coat only
    /// on paint, an opacity only on glass.
    pub fn with_kind(mut self, kind: Kind) -> Shading {
        self.kind = kind;
        self.values[0][0] = f32::from(kind as u8).to_bits();
        if kind != Kind::Paint {
            self.values[1] = [0; 4];
        }
        let opacity = if matches!(kind, Kind::Glass | Kind::Lens) { GLASS_OPACITY } else { 0.0 };
        self.values[2][1] = opacity.to_bits();
        self
    }

    /// The colour texture's share against the paint.
    pub fn texture_share(&self) -> f32 {
        f32::from_bits(self.values[0][1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;

    #[test]
    fn shader_names_say_the_kind() {
        assert_eq!(Kind::of_shader("standard_vehicle_2lyr"), Some(Kind::Paint));
        assert_eq!(Kind::of_shader("standard_vehicle_2lyr_lod"), Some(Kind::Paint));
        assert_eq!(Kind::of_shader("standard_vehicle_2lyr_tyre_inst"), Some(Kind::Tyre));
        assert_eq!(Kind::of_shader("standard_vehicle_2lyr_wheel_inst"), Some(Kind::Wheel));
        assert_eq!(Kind::of_shader("standard_vehicle_glass"), Some(Kind::Glass));
        assert_eq!(Kind::of_shader("standard_vehicle_emissive_animated_bones"), Some(Kind::Lamp));
        assert_eq!(Kind::of_shader("standard_vehicle_alpha"), Some(Kind::Lens));
        assert_eq!(Kind::of_shader("weapon"), Some(Kind::WeaponRegions));
        assert_eq!(Kind::of_shader("weapon_standard_dirt"), Some(Kind::WeaponStandard));
        assert_eq!(Kind::of_shader("standard_vehicle_2lyr_decal"), None);
        assert_eq!(Kind::of_shader("standard_2lyr"), None);
    }

    #[test]
    fn a_paint_reads_its_texture_share() {
        let value = |parameter: u32, v: f32| Value { parameter, offset: 0, count: 1, value: [v, 0.0, 0.0, 0.0] };
        let material = Material { values: vec![value(TEXTURE_SHARE, 0.25), value(hash("emissivemultiplier"), 3.0)], ..Material::default() };
        let paint = Shading::of("standard_vehicle_2lyr", &material, true).unwrap();
        assert_eq!(paint.kind, Kind::Paint);
        assert_eq!(paint.values[0].map(f32::from_bits), [1.0, 0.25, 0.0, 1.0]);
        assert_eq!(f32::from_bits(paint.values[2][0]), 3.0);
        assert_eq!(paint.all_paint().texture_share(), 0.0);
        let trim = paint.with_kind(Kind::Trim);
        assert_eq!((trim.kind, trim.values[1], f32::from_bits(trim.values[0][0])), (Kind::Trim, [0; 4], 2.0));
        assert_eq!(f32::from_bits(paint.with_kind(Kind::Glass).values[2][1]), GLASS_OPACITY);
        // A tyre shows its texture whole.
        let tyre = Shading::of("standard_vehicle_2lyr_tyre_inst", &material, false).unwrap();
        assert_eq!(tyre.values[0].map(f32::from_bits), [5.0, 1.0, 0.0, 0.0]);
    }
}

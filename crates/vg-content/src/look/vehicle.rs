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

/// Which of a vehicle's lights a lamp's surface is, by the bone it rides
/// on (`headlight_l`, `taillight_r`, `brakelight_m`, `indicator_lf`,
/// `reversinglight_l`, ...; the title switches each light by its bone):
/// the number is the light's bit in the view's switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LampGroup {
    Head = 0,
    Tail = 1,
    Brake = 2,
    Indicator = 3,
    Reverse = 4,
    /// Any other lamp (an interior's, a dashboard's, a siren's).
    Other = 5,
}

impl LampGroup {
    pub const ALL: [LampGroup; 6] = [LampGroup::Head, LampGroup::Tail, LampGroup::Brake, LampGroup::Indicator, LampGroup::Reverse, LampGroup::Other];
    /// The lights lit by default: a parked car with its lights on.
    pub const DEFAULT_ON: u32 = 1 << LampGroup::Head as u32 | 1 << LampGroup::Tail as u32 | 1 << LampGroup::Other as u32;

    /// The light the bone named `bone` carries.
    pub fn of_bone(bone: &str) -> LampGroup {
        let b = bone.to_ascii_lowercase();
        let words: [(&str, LampGroup); 6] = [
            ("head", LampGroup::Head),
            ("tail", LampGroup::Tail),
            ("brake", LampGroup::Brake),
            ("indicator", LampGroup::Indicator),
            ("revers", LampGroup::Reverse),
            ("blinker", LampGroup::Indicator),
        ];
        words.iter().find(|(w, _)| b.contains(w)).map_or(LampGroup::Other, |(_, g)| *g)
    }

    /// The light a lamp whose bone says nothing is taken for by where it
    /// stands along the vehicle (`along`: its middle's place on the
    /// vehicle's length, -1 the back, 1 the front; the title's vehicles
    /// face +y): headlights at the front, tail lights at the back, others
    /// (an interior's, a dashboard's) between. A guess by position.
    pub fn by_place(along: f32) -> LampGroup {
        if along > 0.4 {
            LampGroup::Head
        } else if along < -0.4 {
            LampGroup::Tail
        } else {
            LampGroup::Other
        }
    }

    /// Its name as the view's switches and the self-test say it.
    pub fn name(self) -> &'static str {
        match self {
            LampGroup::Head => "head",
            LampGroup::Tail => "tail",
            LampGroup::Brake => "brake",
            LampGroup::Indicator => "indicator",
            LampGroup::Reverse => "reverse",
            LampGroup::Other => "other",
        }
    }
}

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
    /// The kind a shader's name says (lower case) on a vehicle or a
    /// weapon; decals and adverts keep their family and are none. A
    /// vehicle's lamps are drawn by `standard_emissive*` shaders too
    /// (`standard_emissive_animated_bones`: lit by their bones).
    pub fn of_shader(name: &str) -> Option<Kind> {
        if name.starts_with("weapon") {
            return Some(if name.starts_with("weapon_standard") { Kind::WeaponStandard } else { Kind::WeaponRegions });
        }
        if name.starts_with("standard_emissive") {
            return Some(Kind::Lamp);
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
        } else if name.contains("emissive") || name.contains("reflector") {
            // A reflector is a lamp's bowl, lit with its light.
            Kind::Lamp
        } else if name.contains("alpha") {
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
/// and strength; the emissive multiplier, the glass's opacity, a lamp's
/// light ([`LampGroup`]).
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
            [value(hash("emissivemultiplier"), 1.0), glass_opacity, f32::from(LampGroup::Other as u8), 0.0],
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

    /// As the lamp of the light `group` (its switch in the third row's z).
    pub fn of_lamp_group(mut self, group: LampGroup) -> Shading {
        self.values[2][2] = f32::from(group as u8).to_bits();
        self
    }

    /// The light a lamp belongs to ([`Shading::of_lamp_group`]); `None`
    /// for a lamp told apart pixel by pixel ([`Shading::lamp_by_place`]).
    pub fn lamp_group(&self) -> Option<LampGroup> {
        LampGroup::ALL.get(f32::from_bits(self.values[2][2]) as usize).copied()
    }

    /// As a lamp whose light is told by where each of its pixels stands
    /// along the vehicle ([`LampGroup::by_place`], one mesh may hold the
    /// head and the tail lights): in the second row (a lamp has no coat)
    /// the vehicle's back and front on its long axis and that axis (0 x,
    /// 1 y); the group past the lights'.
    pub fn lamp_by_place(mut self, back: f32, front: f32, axis: u8) -> Shading {
        self.values[2][2] = f32::from(LampGroup::ALL.len() as u8).to_bits();
        self.values[1] = [back, front, f32::from(axis), 0.0].map(f32::to_bits);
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
        assert_eq!(Kind::of_shader("standard_vehicle_2lyr_reflector"), Some(Kind::Lamp));
        assert_eq!(Kind::of_shader("standard_emissive_animated_bones"), Some(Kind::Lamp));
        assert_eq!(Kind::of_shader("weapon"), Some(Kind::WeaponRegions));
        assert_eq!(Kind::of_shader("weapon_standard_dirt"), Some(Kind::WeaponStandard));
        assert_eq!(Kind::of_shader("standard_vehicle_2lyr_decal"), None);
        assert_eq!(Kind::of_shader("standard_2lyr"), None);
    }

    #[test]
    fn lamps_belong_to_lights_by_their_bones() {
        assert_eq!(LampGroup::of_bone("headlight_l"), LampGroup::Head);
        assert_eq!(LampGroup::of_bone("taillight_r"), LampGroup::Tail);
        assert_eq!(LampGroup::of_bone("brakelight_m"), LampGroup::Brake);
        assert_eq!(LampGroup::of_bone("indicator_lf"), LampGroup::Indicator);
        assert_eq!(LampGroup::of_bone("reversinglight_l"), LampGroup::Reverse);
        assert_eq!(LampGroup::of_bone("interiorlight"), LampGroup::Other);
        assert_eq!((LampGroup::by_place(0.9), LampGroup::by_place(-0.8), LampGroup::by_place(0.1)), (LampGroup::Head, LampGroup::Tail, LampGroup::Other));
        let lamp = Shading::of("standard_vehicle_emissive_layer", &Material::default(), false).unwrap();
        assert_eq!(lamp.lamp_group(), Some(LampGroup::Other));
        assert_eq!(lamp.of_lamp_group(LampGroup::Brake).lamp_group(), Some(LampGroup::Brake));
        let placed = lamp.lamp_by_place(-2.0, 2.0, 1);
        assert_eq!((placed.lamp_group(), f32::from_bits(placed.values[1][1])), (None, 2.0));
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

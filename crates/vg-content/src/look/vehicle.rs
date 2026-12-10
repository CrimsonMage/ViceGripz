//! Vehicles' and weapons' materials as their shaders' programs read them
//! (the window's `families/vehicle.wgsl` draws them): which kind of
//! surface a material is, the values its program takes from it, and the
//! textures it reads.
//!
//! Traced in the title's programs:
//!
//! * `standard_vehicle_2lyr` (and its `_lod`, `_cutout`, `_secmo`,
//!   `_prop`, `_wheel_inst`, `_tyre_inst` variants) draws a vehicle with
//!   its *vehicle variation* pixel program: its first layer's colour,
//!   normal map and `materiala` map (red blending the metalness, green the
//!   roughness between the paint's ends), and the paint itself from the
//!   per-part paint and layer records (`paint.rs`: a base and two wear
//!   layers, flakes, a clear coat), mixed with the colour texture by a
//!   material value ([`TEXTURE_SHARE`]: 0 all paint, 1 all texture). Its
//!   other maps ([`maps_of`]): the wear layers' masks, the dirt map, the
//!   grime map.
//! * `weapon` reads no colour: its specular map's red is a region id
//!   (`min(7, 63 r)`), each region coloured and finished from per-weapon
//!   records.
//!
//! The material values the programs read whose names are not known are
//! asked by the hashes of their names, as the shaders' descriptions list
//! them with their offsets in the material's constants.

use crate::model::Material;
use crate::schema::hash;

use super::paint::PaintUse;
use super::tint;

/// `standard_vehicle_2lyr`'s value at 0xd0 of its constants: how much of
/// the colour texture shows over the paint (name not known).
pub const TEXTURE_SHARE: u32 = 0x5f88_dae9;

/// The texture parameters of the maps the two-layer program reads beside
/// its first layer's, by their names' hashes, with the material texture
/// record's word each is (feed 77 §9.2, MEASURED on the live records:
/// the record's 22 words are the parameters in order): wear layer A's
/// mask (word 10), wear layer B's (word 19), the dirt map (word 18), the
/// grime map (`dusttexture`, word 21); the tyre's dirt map (word 9, feed
/// 75 §7). A cabin's textile names the shared fabric pattern masks in
/// words 10 and 19, so it is grained by the same machinery.
pub mod map {
    pub const LAYER_A_MASK: u32 = 0xb9f4_bdac;
    pub const LAYER_B_MASK: u32 = 0x6401_11c6;
    pub const DIRT: u32 = 0x7bac_e7bd;
    pub const GRIME: u32 = 0xfb03_ae36;
    pub const TYRE_DIRT: u32 = 0x84d2_2f74;
}

/// The maps a vehicle's material whose shader is named `shader` reads
/// beside its first layer's, in the order of `Look::vehicle_maps`: wear
/// layer A's mask, wear layer B's (a tyre's dirt map instead: a tyre has
/// no wear layer B), the dirt map, the grime map; `find` gives a texture
/// parameter's key.
pub fn maps_of(shader: &str, find: impl Fn(u32) -> Option<u64>) -> [Option<u64>; 4] {
    let second = if shader.contains("tyre") { map::TYRE_DIRT } else { map::LAYER_B_MASK };
    [map::LAYER_A_MASK, second, map::DIRT, map::GRIME].map(find)
}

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
/// and strength (0: the paint records hold the paint's); the emissive
/// multiplier, the glass's opacity, a lamp's light ([`LampGroup`]). Row
/// 0's third value is 1 on a brake disc (`_emissive_brakedisc_inst`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shading {
    pub kind: Kind,
    pub values: [[u32; 4]; 3],
    /// A lamp's emissive layer's values (`flora::Program::Emissive`'s
    /// first three rows: the day and night multipliers, the occlusion's
    /// share, the view falloff; the tint and the coordinate set; the
    /// exponents), in the material rows [`PROGRAM_ROWS`]; 0 where the
    /// material is not an emissive layer (row 2's w says it is).
    pub program: [[u32; 4]; 3],
}

/// The material rows a vehicle's emissive layer's values take
/// ([`Shading::program`]): rows the vehicle's parts do not otherwise use.
pub const PROGRAM_ROWS: [usize; 3] = [3, 16, 17];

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
        let glass_opacity = if matches!(kind, Kind::Glass | Kind::Lens) { GLASS_OPACITY } else { 0.0 };
        let disc = f32::from(u8::from(shader.contains("brakedisc")));
        let floats = [
            [f32::from(kind as u8), share, disc, f32::from(u8::from(mapped))],
            [0.0; 4],
            [value(hash("emissivemultiplier"), 1.0), glass_opacity, f32::from(LampGroup::Other as u8), 0.0],
        ];
        let mut values = [[0u32; 4]; 3];
        for (slot, row) in values.iter_mut().zip(floats) {
            *slot = row.map(f32::to_bits);
        }
        let mut shading = Shading { kind, values, program: [[0; 4]; 3] };
        if let Some(emissive) = super::flora::vehicle_program(shader, material).filter(|f| f.program == super::flora::Program::Emissive) {
            shading.program.copy_from_slice(&emissive.values[..3]);
            shading.values[2][3] = 1f32.to_bits();
        }
        Some(shading)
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

    /// The paint a part of this kind takes among the vehicle's records
    /// (`paint::PaintUse`; `tint` the part's picked colour, primary or
    /// secondary), none for a weapon's.
    pub fn paint_use(&self, tint: u8) -> Option<PaintUse> {
        match self.kind {
            Kind::Paint if tint == tint::SECONDARY => Some(PaintUse::Secondary),
            Kind::Paint => Some(PaintUse::Primary),
            Kind::Trim | Kind::Lamp => Some(PaintUse::Trim),
            Kind::Wheel => Some(PaintUse::Rim),
            Kind::Tyre => Some(PaintUse::Tyre),
            Kind::Glass | Kind::Lens => Some(PaintUse::Glass),
            Kind::WeaponRegions | Kind::WeaponStandard => None,
        }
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
        assert_eq!((paint.paint_use(tint::SECONDARY), trim.paint_use(tint::NONE)), (Some(PaintUse::Secondary), Some(PaintUse::Trim)));
        assert_eq!(f32::from_bits(paint.with_kind(Kind::Glass).values[2][1]), GLASS_OPACITY);
        // A tyre shows its texture whole.
        let tyre = Shading::of("standard_vehicle_2lyr_tyre_inst", &material, false).unwrap();
        assert_eq!(tyre.values[0].map(f32::from_bits), [5.0, 1.0, 0.0, 0.0]);
        let disc = Shading::of("standard_vehicle_2lyr_emissive_brakedisc_inst", &material, false).unwrap();
        assert_eq!((disc.kind, f32::from_bits(disc.values[0][2])), (Kind::Wheel, 1.0));
    }

    #[test]
    fn a_tyre_reads_its_dirt_map_where_the_body_reads_layer_bs_mask() {
        let find = |p: u32| Some(u64::from(p));
        assert_eq!(maps_of("standard_vehicle_2lyr", find)[1], Some(u64::from(map::LAYER_B_MASK)));
        assert_eq!(maps_of("standard_vehicle_2lyr_tyre_inst", find)[1], Some(u64::from(map::TYRE_DIRT)));
    }
}

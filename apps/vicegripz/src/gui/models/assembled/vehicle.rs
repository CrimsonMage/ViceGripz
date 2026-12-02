//! A vehicle's or weapon's part shaded as its shader's program reads it
//! (`vg_content::look::vehicle`, drawn by `gpu/families/vehicle.wgsl`):
//! the kind from the shader's name, the family the window draws it in,
//! and which of the picked colours stands for its paint.

use vg_content::look::vehicle::{Kind, LampGroup, Shading};
use vg_content::look::{Family, Look, Role, shader_families};
use vg_content::model;
use vg_content::skeleton::Skeleton;

use super::super::super::world::Data;

/// `look` with the shading of `material`'s shader, where that is a
/// vehicle's or a weapon's. A body's material whose colour is in no
/// database (`Family::Paint`, its tint picked) is paint; one whose colour
/// a database holds is trim, drawn by its textures (the program mixes the
/// texture with the paint by the material's share, 0 on every material
/// looked at: the per-part paint records it is mixed with, not read, must
/// carry the texture's parts' colours). A material with no textures stays
/// glass.
/// A vehicle's two-layer colour textures stored in a plain format (BC7)
/// are masks the program reads into its paint records, not colours
/// (drawn as colour they come out yellow and violet): they stay unread,
/// and so does any colour the part was given that is not its own (the
/// first sRGB texture a material names, standing in where it names none).
pub(super) fn shaded(mut look: Look, material: &model::Material, data: &Data) -> Look {
    let Some(library) = data.library.as_ref() else {
        return look;
    };
    let Some(name) = shader_families(library).name(material.shader) else {
        return look;
    };
    let Some(shading) = Shading::of(name, material, look.specular.is_some()) else {
        return look;
    };
    let shading = match (shading.kind, look.family) {
        (_, Family::Glass) => shading.with_kind(Kind::Glass),
        (Kind::Paint, Family::Paint) => shading.all_paint(),
        (Kind::Paint, _) => shading.with_kind(Kind::Trim),
        _ => shading,
    };
    look.family = match shading.kind {
        Kind::Paint => Family::Paint,
        Kind::Glass | Kind::Lens => Family::Glass,
        Kind::Lamp => Family::Lamp,
        Kind::Tyre => Family::Rubber,
        Kind::Wheel => Family::Chrome,
        Kind::WeaponRegions | Kind::WeaponStandard => Family::Gun,
        Kind::Trim => Family::Plain,
    };
    // The vehicle's program reads the first layer only; the vehicle's
    // values take the rows a plant's or emissive layer's program would.
    look.flora = None;
    look.layer = None;
    look.layer_blend = None;
    let own_colour = |id: u64| material.textures.iter().any(|t| t.id == id && matches!(Role::of(t.parameter), Role::Colour | Role::Layer(0)));
    look.colour = look.colour.filter(|&id| own_colour(id));
    look.vehicle = Some(shading);
    look
}

/// A lamp's look with the light it belongs to: the bone most of its
/// points ride on (`bones`, one a point, in `body`'s order) names it
/// ([`LampGroup::of_bone`]); others as they are.
pub(super) fn with_lamp_group(mut look: Look, bones: &[u16], body: Option<&Skeleton>) -> Look {
    let Some(shading) = look.vehicle.filter(|s| s.kind == Kind::Lamp) else {
        return look;
    };
    let name = most_common(bones).and_then(|b| body?.bones.get(usize::from(b))?.name.as_deref());
    look.vehicle = Some(shading.of_lamp_group(name.map_or(LampGroup::Other, LampGroup::of_bone)));
    look
}

/// The value most of `values` hold.
fn most_common(values: &[u16]) -> Option<u16> {
    let mut counts = std::collections::HashMap::new();
    for &v in values {
        *counts.entry(v).or_insert(0usize) += 1;
    }
    counts.into_iter().max_by_key(|&(v, n)| (n, std::cmp::Reverse(v))).map(|(v, _)| v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bone_most_points_ride_on_wins() {
        assert_eq!(most_common(&[3, 1, 3, 2]), Some(3));
        assert_eq!(most_common(&[]), None);
    }
}

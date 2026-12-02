//! A vehicle's or weapon's part shaded as its shader's program reads it
//! (`vg_content::look::vehicle`, drawn by `gpu/families/vehicle.wgsl`):
//! the kind from the shader's name, the family the window draws it in,
//! and which of the picked colours stands for its paint.

use vg_content::look::vehicle::{Kind, LampGroup, Shading};
use vg_content::look::{Family, Look, Role, shader_families};
use vg_content::mesh::Mesh;
use vg_content::model::{self, PartBones};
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
/// points ride on names it ([`LampGroup::of_bone`]); others as they are.
/// A point's bone is its rigid bone, else (a skinned lamp, as
/// `standard_emissive_animated_bones` draws) its first influence through
/// the part's bones (`part_bones`, a vehicle's a mask of the skeleton's
/// bones in `body`'s order).
pub(super) fn with_lamp_group(mut look: Look, mesh: &Mesh, part_bones: impl FnOnce() -> Option<PartBones>, body: Option<&Skeleton>) -> Look {
    let Some(shading) = look.vehicle.filter(|s| s.kind == Kind::Lamp) else {
        return look;
    };
    let bones = point_bones(mesh, part_bones);
    let name = most_common(&bones).and_then(|b| body?.bones.get(usize::from(b))?.name.as_deref());
    look.vehicle = Some(shading.of_lamp_group(name.map_or(LampGroup::Other, LampGroup::of_bone)));
    look
}

/// The skeleton's bone each point of `mesh` rides on (its rigid bone, or
/// its first influence through the part's mask of bones).
fn point_bones(mesh: &Mesh, part_bones: impl FnOnce() -> Option<PartBones>) -> Vec<u16> {
    if !mesh.bones.is_empty() {
        return mesh.bones.clone();
    }
    let Some(PartBones::Mask(mask)) = part_bones() else {
        return Vec::new();
    };
    mesh.skin.iter().filter_map(|influences| mask.get(usize::from(influences[0])).and_then(|&b| u16::try_from(b).ok())).collect()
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
    fn a_skinned_lamps_bones_go_through_the_parts_mask() {
        let mut mesh = Mesh { skin: vec![[1; 16], [0; 16], [1; 16]], ..Mesh::default() };
        assert_eq!(point_bones(&mesh, || Some(PartBones::Mask(vec![7, 40]))), vec![40, 7, 40]);
        mesh.bones = vec![3, 3, 3];
        assert_eq!(point_bones(&mesh, || None), vec![3, 3, 3]);
    }

    #[test]
    fn the_bone_most_points_ride_on_wins() {
        assert_eq!(most_common(&[3, 1, 3, 2]), Some(3));
        assert_eq!(most_common(&[]), None);
    }
}

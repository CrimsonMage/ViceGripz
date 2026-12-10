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
    // The part's paint among the vehicle's records (`look::paint`).
    look.vehicle_paint = shading.paint_use(look.tint).map_or(0, |u| u as u8 + 1);
    // The vehicle's program reads the first layer only and no two-layer
    // masks; the vehicle's values take the rows a plant's or emissive
    // layer's program would.
    look.flora = None;
    look.layer = None;
    look.layer_blend = None;
    look.layer_masks = None;
    look.layer_material = None;
    let own_colour = |id: u64| material.textures.iter().any(|t| t.id == id && matches!(Role::of(t.parameter), Role::Colour | Role::Layer(0)));
    look.colour = look.colour.filter(|&id| own_colour(id));
    // A window or a lamp's cover is the absorbing glass of
    // `standard_alpha` (`flora::vehicle_program`), its absorption tinted
    // by the window tint in its paint record (`flora.wgsl`'s
    // `flora_blend`), not the vehicle program's.
    if let Some(glass) = vg_content::look::flora::vehicle_program(name, material).filter(|f| f.transmits()) {
        look.flora = Some(glass);
        look.vehicle = None;
        return look;
    }
    look.vehicle = Some(shading);
    look
}

/// A lamp's look with the light it belongs to: the bone most of its
/// points ride on names it ([`LampGroup::of_bone`]); where no bone names
/// one, or the mesh reaches across most of the vehicle, each pixel by
/// where it stands along the vehicle
/// ([`LampGroup::by_place`]; the vehicle's length from `body`'s bones). A point's bone is its rigid
/// bone, else (a skinned lamp, as `standard_emissive_animated_bones`
/// draws) its first influence through the part's bones (`part_bones`, a
/// vehicle's a mask of the skeleton's bones in `body`'s order).
pub(super) fn with_lamp_group(mut look: Look, mesh: &Mesh, part_bones: impl FnOnce() -> Option<PartBones>, body: Option<&Skeleton>) -> Look {
    let Some(shading) = look.vehicle.filter(|s| s.kind == Kind::Lamp) else {
        return look;
    };
    let bones = point_bones(mesh, part_bones);
    let named = most_common(&bones).and_then(|b| body?.bones.get(usize::from(b))?.name.as_deref()).map(LampGroup::of_bone);
    let length = body.and_then(length_of);
    // One mesh may hold the lamps of both ends (the akane's reflectors, on
    // one bone): across most of the vehicle it is told apart by place.
    let spans_vehicle = length.is_some_and(|(back, front, axis)| spans(mesh, usize::from(axis)) > 0.6 * (front - back).abs());
    look.vehicle = Some(match (named, length) {
        (Some(group), _) if group != LampGroup::Other && !spans_vehicle => shading.of_lamp_group(group),
        (_, Some((back, front, axis))) => shading.lamp_by_place(back, front, axis),
        _ => shading.of_lamp_group(LampGroup::Other),
    });
    look
}

/// How far `mesh`'s points reach along `axis`.
fn spans(mesh: &Mesh, axis: usize) -> f32 {
    let (lo, hi) = mesh.points.iter().map(|p| p[axis]).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    (hi - lo).max(0.0)
}

/// Bones at a vehicle's front and back, the first pair a skeleton has
/// telling which way it faces.
const FRONT_AND_BACK: [(&str, &str); 3] = [("bumper_f", "bumper_r"), ("bonnet", "boot"), ("headlight_l", "taillight_l")];

/// The vehicle's back and front on its long axis (0 x, 1 y) and the axis,
/// from its skeleton: the axis and the way it faces from a front bone and
/// a back bone ([`FRONT_AND_BACK`]), the ends from all its bones (none
/// for a skeleton without such bones or under half a metre long).
fn length_of(body: &Skeleton) -> Option<(f32, f32, u8)> {
    let at = |name: &str| body.bones.iter().find(|b| b.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name))).map(|b| b.at);
    let (front, back) = FRONT_AND_BACK.iter().find_map(|(f, b)| Some((at(f)?, at(b)?)))?;
    let axis = usize::from((front[1] - back[1]).abs() >= (front[0] - back[0]).abs());
    let (lo, hi) = body.bones.iter().map(|b| b.at[axis]).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if hi - lo < 0.5 {
        return None;
    }
    let ends = if front[axis] > back[axis] { (lo, hi) } else { (hi, lo) };
    Some((ends.0, ends.1, axis as u8))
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
    fn a_vehicles_length_runs_from_its_back_bone_to_its_front_bone() {
        let bone = |name: &str, x: f32| vg_content::skeleton::Bone { name: Some(name.to_owned()), parent: None, at: [x, 0.1, 0.0], turn: [0.0, 0.0, 0.0, 1.0] };
        // Facing -x: the front bone at the low end.
        let body = Skeleton { bones: vec![bone("bumper_f", -2.0), bone("chassis", 0.0), bone("bumper_r", 2.0)], signature: 0 };
        assert_eq!(length_of(&body), Some((2.0, -2.0, 0)));
        assert_eq!(length_of(&Skeleton { bones: vec![bone("chassis", 0.1)], signature: 0 }), None);
    }

    #[test]
    fn a_mesh_reaches_across_its_points() {
        let mesh = Mesh { points: vec![[0.0, -1.5, 0.0], [0.0, 1.8, 0.0]], ..Mesh::default() };
        assert!((spans(&mesh, 1) - 3.3).abs() < 1e-6);
        assert_eq!(spans(&Mesh::default(), 0), 0.0);
    }

    #[test]
    fn the_bone_most_points_ride_on_wins() {
        assert_eq!(most_common(&[3, 1, 3, 2]), Some(3));
        assert_eq!(most_common(&[]), None);
    }
}

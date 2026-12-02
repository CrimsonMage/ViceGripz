//! A broken prop drawn part by part: its model posed on the CPU, each
//! vertex moved with the group its bone belongs to (the fragment's
//! groups name their bones, `vg_content::fragment::Group::bone`), and
//! handed to the GPU as a model of its own, drawn with the prop's
//! instance matrix (the renderer's choice: no per-part transforms on the
//! GPU for a handful of props).
//!
//! A vertex's bone is its mesh's rigid bone where the mesh has them (the
//! vehicles' parts), else its heaviest skin bone: fragments' skins number
//! the skeleton's bones themselves (no part palette).

use vg_content::assembly::{IDENTITY, Matrix, mul};
use vg_content::fragment::Group;
use vg_content::look::Look;
use vg_content::scene;
use vg_content::world::ModelEntry;

use super::super::Data;
use crate::gui::gpu::CpuModel;
use crate::physics::Pose;

/// A fragment's model ready to be posed: its meshes with a bone per
/// vertex, its parts' looks, and the group each skeleton bone moves with.
pub(super) struct Posable {
    model: scene::Loaded,
    looks: Vec<Look>,
    bone_group: Vec<Option<u16>>,
}

/// The group each bone moves with: its own group's where a group names
/// it, else its parent's (up the skeleton).
fn bone_groups(parents: &[Option<usize>], groups: &[Group]) -> Vec<Option<u16>> {
    let own = |bone: usize| groups.iter().position(|g| usize::from(g.bone) == bone).map(|g| g as u16);
    (0..parents.len())
        .map(|bone| {
            let mut at = Some(bone);
            for _ in 0..parents.len() {
                let b = at?;
                if let Some(g) = own(b) {
                    return Some(g);
                }
                at = parents[b];
            }
            None
        })
        .collect()
}

/// The bone of each vertex of `mesh`: its rigid bones, else its
/// heaviest skin bone.
fn vertex_bones(mesh: &vg_content::mesh::Mesh) -> Vec<u16> {
    if mesh.bones.len() == mesh.points.len() {
        return mesh.bones.clone();
    }
    mesh.skin.iter().map(|i| (0..8).max_by_key(|&k| i[8 + k]).map_or(0, |k| i[k])).collect()
}

/// Reads the model of the fragment `entry` and how its bones go with
/// `groups` (on the props' thread).
pub(super) fn posable(data: &Data, entry: &ModelEntry, groups: &[Group]) -> Option<Posable> {
    let archive = data.archives.get(usize::from(entry.archive))?;
    let system = vg_content::image::load_system(archive.file.bytes(), &archive.items, entry.item as usize).ok()??;
    let skeleton = vg_content::skeleton::read(&system, entry.at as usize)?;
    let parents: Vec<Option<usize>> = skeleton.bones.iter().map(|b| b.parent).collect();
    let mut model = scene::load(&data.archives, entry).ok()?;
    for part in &mut model.parts {
        part.mesh.bones = vertex_bones(&part.mesh);
    }
    let looks = scene::part_looks(&model, data.library.as_ref());
    Some(Posable { model, looks, bone_group: bone_groups(&parents, groups) })
}

/// A pose as a matrix (rows of the turn, the place last).
pub(super) fn matrix_of_pose(pose: &Pose) -> Matrix {
    let [x, y, z, w] = pose.rotation;
    let turn = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    std::array::from_fn(|r| [turn[r][0], turn[r][1], turn[r][2], pose.position[r]])
}

/// The inverse of a turn-and-place matrix.
fn inverse_rigid(m: &Matrix) -> Matrix {
    let t = [m[0][3], m[1][3], m[2][3]];
    std::array::from_fn(|r| {
        let row = [m[0][r], m[1][r], m[2][r]];
        [row[0], row[1], row[2], -(row[0] * t[0] + row[1] * t[1] + row[2] * t[2])]
    })
}

/// How each group has moved against the drawn body: its body's pose seen
/// from the drawn body's (`None` for a group that moves with it).
pub(super) fn group_moves(drawn: &Pose, group_poses: &[Option<Pose>]) -> Vec<Option<Matrix>> {
    let from_drawn = inverse_rigid(&matrix_of_pose(drawn));
    group_poses.iter().map(|pose| pose.map(|p| mul(&from_drawn, &matrix_of_pose(&p)))).collect()
}

/// The model posed by `moves` (one per group) and the box of its posed
/// points, in the model's own space.
pub(super) fn posed(posable: &Posable, moves: &[Option<Matrix>]) -> (CpuModel, [f32; 3], [f32; 3]) {
    let by_bone: std::collections::HashMap<usize, Matrix> = posable
        .bone_group
        .iter()
        .enumerate()
        .filter_map(|(bone, g)| Some((bone, (*moves.get(usize::from((*g)?))?)?)))
        .filter(|(_, m)| *m != IDENTITY)
        .collect();
    let mut model = posable.model.clone();
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for part in &mut model.parts {
        part.mesh = vg_content::rigid::posed(&part.mesh, &by_bone);
        for p in &part.mesh.points {
            for k in 0..3 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
    }
    (CpuModel::new(&model, &posable.looks), low, high)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(bone: u16) -> Group {
        Group { name: 0, bone, parent: None, pieces: 0..0, strength: -1.0 }
    }

    #[test]
    fn a_bone_moves_with_the_nearest_group_up_the_skeleton() {
        // 0 root, 1 on 0, 2 on 1, 3 on 2; groups name bones 1 and 3.
        let parents = [None, Some(0), Some(1), Some(2)];
        assert_eq!(bone_groups(&parents, &[group(1), group(3)]), vec![None, Some(0), Some(0), Some(1)]);
    }

    #[test]
    fn a_group_seen_from_the_drawn_body_is_its_move() {
        let drawn = Pose { position: [10.0, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0] };
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let part = Pose { position: [10.0, 2.0, 0.0], rotation: [0.0, 0.0, half, half] };
        let moves = group_moves(&drawn, &[None, Some(drawn), Some(part)]);
        assert!(moves[0].is_none());
        let still = moves[1].unwrap();
        assert!((0..3).all(|r| (0..4).all(|c| (still[r][c] - IDENTITY[r][c]).abs() < 1e-6)));
        let moved = moves[2].unwrap();
        // The part's x axis turned to y and moved 2 along y.
        let x = vg_content::assembly::apply(&moved, [1.0, 0.0, 0.0]);
        assert!((x[0]).abs() < 1e-5 && (x[1] - 3.0).abs() < 1e-5);
    }

    #[test]
    fn a_skinned_vertex_takes_its_heaviest_bone() {
        let mut mesh = vg_content::mesh::Mesh { points: vec![[0.0; 3]; 2], ..Default::default() };
        let mut a = [0u16; 16];
        a[0] = 3;
        a[1] = 4;
        a[8] = 55;
        a[9] = 200;
        let mut b = [0u16; 16];
        b[0] = 7;
        b[8] = 255;
        mesh.skin = vec![a, b];
        assert_eq!(vertex_bones(&mesh), vec![4, 7]);
    }
}

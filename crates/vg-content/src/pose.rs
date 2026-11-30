//! Posing a character: linear blend skinning of its parts, and a relaxed
//! standing pose built from its skeleton.
//!
//! A character's parts are stored in the bind pose of one skeleton (the
//! body type's). A skinned point names up to eight bones by number into
//! its part's palette (`model::palette`: the hashes of the bones' names)
//! with weights out of 255 (`mesh::Influences`). Posed, a point moves by
//! the weighted sum of its bones' moves from the bind pose, each the
//! bone's posed frame times the inverse of its bound frame.
//!
//! The parts' points and the skeleton's places share one space: the
//! pelvis at the origin, the feet about a metre below (the boxes the
//! drawables state stand on the ground instead, a metre higher; the
//! points do not). A skinned point lies by the bones it names: a
//! finger's points by the finger's bones.
//!
//! The relaxed pose turns the bind pose's arms down to the sides with a
//! slight bend at the elbow, and bends the knees a little, by bones of
//! the usual names (`SKEL_L_UpperArm`, `SKEL_R_Calf`, ...): an engine's
//! convention, no data of a title.

use std::collections::HashMap;

use crate::assembly::{IDENTITY, Matrix, apply, apply_direction, inverse_rigid, mul};
use crate::mesh::Mesh;
use crate::schema::hash_lower;
use crate::skeleton::Skeleton;

/// How a character stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stance {
    /// As stored: the bind pose (arms out).
    Bind,
    /// Arms down at the sides, elbows and knees a little bent.
    #[default]
    Relaxed,
}

/// A skeleton ready for posing: each bone's bound frame (in the parts'
/// space), its parent and children, and the bones by the hash of their
/// names.
#[derive(Debug, Clone)]
pub struct Rig {
    pub bind: Vec<Matrix>,
    pub parents: Vec<Option<usize>>,
    children: Vec<Vec<usize>>,
    by_hash: HashMap<u32, usize>,
    names: Vec<Option<String>>,
    /// The main bones (`SKEL_...`) as segments from each to its main
    /// child, in the bind pose: what a point bound to bones the rig lacks
    /// follows instead (the nearest).
    segments: Vec<(usize, [f32; 3], [f32; 3])>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let l = dot(v, v).sqrt();
    (l > 1e-6).then(|| v.map(|c| c / l))
}

/// A turn by `angle` radians about the unit axis `axis`.
pub fn turn_about(axis: [f32; 3], angle: f32) -> Matrix {
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    let [x, y, z] = axis;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
    ]
}

/// The shortest turn that takes the unit direction `from` to `to`.
fn turn_between(from: [f32; 3], to: [f32; 3]) -> Matrix {
    let cos = dot(from, to).clamp(-1.0, 1.0);
    match unit(cross(from, to)) {
        Some(axis) => turn_about(axis, cos.acos()),
        None => IDENTITY,
    }
}

/// `turn` made to turn about the point `pivot` instead of the origin.
fn about(turn: &Matrix, pivot: [f32; 3]) -> Matrix {
    let moved = apply(turn, pivot);
    let mut m = *turn;
    for (r, row) in m.iter_mut().enumerate() {
        row[3] = pivot[r] - moved[r];
    }
    m
}

fn place(m: &Matrix) -> [f32; 3] {
    [m[0][3], m[1][3], m[2][3]]
}

impl Rig {
    /// The rig of `skeleton`, its frames lifted by `height` (0 for the
    /// parts of the skeleton's own drawables).
    pub fn of(skeleton: &Skeleton, height: f32) -> Rig {
        let count = skeleton.bones.len();
        let mut children = vec![Vec::new(); count];
        for (i, b) in skeleton.bones.iter().enumerate() {
            if let Some(p) = b.parent.filter(|&p| p < count) {
                children[p].push(i);
            }
        }
        let bind = skeleton
            .bones
            .iter()
            .map(|b| {
                let mut m = b.matrix();
                m[2][3] += height;
                m
            })
            .collect();
        let by_hash = skeleton.bones.iter().enumerate().filter_map(|(i, b)| Some((hash_lower(b.name.as_deref()?), i))).collect();
        let main = |i: usize| skeleton.bones[i].name.as_deref().is_some_and(|n| n.starts_with("SKEL_") && !n.contains("ROOT"));
        let bind: Vec<Matrix> = bind;
        let segments = (0..count)
            .filter(|&i| main(i))
            .flat_map(|i| {
                let ends: Vec<usize> = children[i].iter().copied().filter(|&c| main(c)).collect();
                let from = place(&bind[i]);
                let tips: Vec<[f32; 3]> = if ends.is_empty() { vec![from] } else { ends.iter().map(|&c| place(&bind[c])).collect() };
                tips.into_iter().map(move |to| (i, from, to))
            })
            .collect();
        Rig {
            bind,
            parents: skeleton.bones.iter().map(|b| b.parent).collect(),
            children,
            by_hash,
            names: skeleton.bones.iter().map(|b| b.name.clone()).collect(),
            segments,
        }
    }

    /// The bone whose name hashes to `hash`.
    pub fn bone(&self, hash: u32) -> Option<usize> {
        self.by_hash.get(&hash).copied()
    }

    /// The bone of the name `name` (the hash of its lower case).
    pub fn named(&self, name: &str) -> Option<usize> {
        self.bone(hash_lower(name))
    }

    /// The bone and every bone under it.
    fn subtree(&self, bone: usize) -> Vec<usize> {
        let mut out = vec![bone];
        let mut at = 0;
        while at < out.len() {
            out.extend(self.children[out[at]].iter().copied());
            at += 1;
        }
        out
    }

    /// Turns the bone `bone` and all under it by `turn` about the
    /// bone's own place in `posed`.
    fn turn_subtree(&self, posed: &mut [Matrix], bone: usize, turn: &Matrix) {
        let m = about(turn, place(&posed[bone]));
        for b in self.subtree(bone) {
            posed[b] = mul(&m, &posed[b]);
        }
    }

    /// Every bone's frame in the stance `stance`.
    pub fn posed(&self, stance: Stance) -> Vec<Matrix> {
        let mut posed = self.bind.clone();
        if stance == Stance::Relaxed {
            self.relax(&mut posed);
        }
        posed
    }

    /// The relaxed pose: each arm turned down beside the body, the elbow
    /// bent forward, the knees bent a little. The front is toward -y
    /// (where a character's toes and face point in its bind pose).
    fn relax(&self, posed: &mut [Matrix]) {
        const FRONT: [f32; 3] = [0.0, -1.0, 0.0];
        for (side, sign) in [("L", 1.0f32), ("R", -1.0)] {
            let (Some(upper), Some(fore), Some(hand)) =
                (self.named(&format!("SKEL_{side}_UpperArm")), self.named(&format!("SKEL_{side}_Forearm")), self.named(&format!("SKEL_{side}_Hand")))
            else {
                continue;
            };
            // The upper arm down, a little out from the side and forward.
            if let (Some(now), Some(down)) = (unit(sub(place(&posed[fore]), place(&posed[upper]))), unit([sign * 0.16, -0.06, -1.0])) {
                self.turn_subtree(posed, upper, &turn_between(now, down));
            }
            // The forearm bent forward at the elbow.
            if let Some(arm) = unit(sub(place(&posed[hand]), place(&posed[fore])))
                && let Some(axis) = unit(cross(arm, FRONT))
            {
                self.turn_subtree(posed, fore, &turn_about(axis, 0.28));
            }
            // The hand in line with the forearm, turned a touch inward.
            if let Some(arm) = unit(sub(place(&posed[hand]), place(&posed[fore]))) {
                self.turn_subtree(posed, hand, &turn_about(arm, sign * -0.15));
            }
        }
        for side in ["L", "R"] {
            let (Some(thigh), Some(calf), foot) =
                (self.named(&format!("SKEL_{side}_Thigh")), self.named(&format!("SKEL_{side}_Calf")), self.named(&format!("SKEL_{side}_Foot")))
            else {
                continue;
            };
            // About the side-to-side axis: the knee forward, the foot
            // back under it, the foot level again.
            let across = [1.0, 0.0, 0.0];
            self.turn_subtree(posed, thigh, &turn_about(across, -0.06));
            self.turn_subtree(posed, calf, &turn_about(across, 0.12));
            if let Some(foot) = foot {
                self.turn_subtree(posed, foot, &turn_about(across, -0.06));
            }
        }
    }

    /// The main bone nearest the point `p` of the bind pose.
    pub fn nearest(&self, p: [f32; 3]) -> Option<usize> {
        let distance = |&(_, a, b): &(usize, [f32; 3], [f32; 3])| {
            let ab = sub(b, a);
            let t = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-9)).clamp(0.0, 1.0);
            let q = [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t];
            dot(sub(p, q), sub(p, q))
        };
        self.segments.iter().min_by(|x, y| distance(x).total_cmp(&distance(y))).map(|s| s.0)
    }

    /// Each bone's move from the bind pose to `posed`.
    pub fn skins(&self, posed: &[Matrix]) -> Vec<Matrix> {
        self.bind.iter().zip(posed).map(|(b, p)| mul(p, &inverse_rigid(b))).collect()
    }

    /// A skeleton placed in `posed` (for the overlay of bones).
    pub fn skeleton(&self, posed: &[Matrix]) -> Skeleton {
        let bones = posed
            .iter()
            .enumerate()
            .map(|(i, m)| crate::skeleton::Bone { name: self.names[i].clone(), parent: self.parents[i], at: place(m), turn: quaternion(m) })
            .collect();
        Skeleton { bones, signature: 0 }
    }
}

/// The quaternion (x, y, z, w) of a turn's matrix.
fn quaternion(m: &Matrix) -> [f32; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, 0.25 * s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [(m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[1][0] - m[0][1]) / s]
    }
}

/// How a part's palette maps onto the rig: per palette entry the rig's
/// bone, found by its hash, else through the part's own skeleton (a
/// garment's extra bones hang from the body's: the nearest parent the
/// rig has), else none (the point stays where it is).
pub fn map_palette(rig: &Rig, palette: &[u32], own: Option<&Skeleton>) -> Vec<Option<usize>> {
    palette
        .iter()
        .map(|&h| {
            rig.bone(h).or_else(|| {
                let own = own?;
                let mut at = own.bones.iter().position(|b| b.name.as_deref().is_some_and(|n| hash_lower(n) == h))?;
                for _ in 0..own.bones.len() {
                    at = own.bones[at].parent?;
                    if let Some(found) = own.bones[at].name.as_deref().and_then(|n| rig.bone(hash_lower(n))) {
                        return Some(found);
                    }
                }
                None
            })
        })
        .collect()
}

/// Moves a skinned mesh's points and normals by its bones' moves
/// (`skins`), its palette mapped onto the rig by `bones`. The weight of
/// bones the rig lacks (a garment's own, whose skeleton is in no plain
/// payload) goes to the main bone nearest the point. A mesh without a
/// skin stays as it is.
pub fn skin_mesh(mesh: &mut Mesh, rig: &Rig, bones: &[Option<usize>], skins: &[Matrix]) {
    if mesh.skin.len() != mesh.points.len() {
        return;
    }
    for (i, influences) in mesh.skin.iter().enumerate() {
        // A point with no weights at all is not skinned: it stays.
        if influences[8..].iter().all(|&w| w == 0) {
            continue;
        }
        let (mut m, total) = blend(influences, bones, skins);
        let rest = 1.0 - total;
        if rest > 0.01 {
            let nearest = rig.nearest(mesh.points[i]).and_then(|b| skins.get(b));
            add_scaled(&mut m, nearest.unwrap_or(&IDENTITY), rest);
        }
        mesh.points[i] = apply(&m, mesh.points[i]);
        if let Some(n) = mesh.normals.get_mut(i) {
            *n = unit(apply_direction(&m, *n)).unwrap_or(*n);
        }
    }
}

/// The weighted sum of a point's bones' moves that the rig has, and the
/// share of the weight they hold.
fn blend(influences: &[u8; 16], bones: &[Option<usize>], skins: &[Matrix]) -> (Matrix, f32) {
    let mut m = [[0.0f32; 4]; 3];
    let mut total = 0.0;
    for k in 0..8 {
        let weight = f32::from(influences[8 + k]) / 255.0;
        let skin = bones.get(usize::from(influences[k])).copied().flatten().and_then(|b| skins.get(b));
        if let (true, Some(skin)) = (weight > 0.0, skin) {
            total += weight;
            add_scaled(&mut m, skin, weight);
        }
    }
    (m, total)
}

/// `m` += `skin` × `weight`.
fn add_scaled(m: &mut Matrix, skin: &Matrix, weight: f32) {
    for (row, s) in m.iter_mut().zip(skin) {
        for (c, v) in row.iter_mut().zip(s) {
            *c += v * weight;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::Bone;

    fn bone(name: &str, parent: Option<usize>, at: [f32; 3]) -> Bone {
        Bone { name: Some(name.to_owned()), parent, at, turn: [0.0, 0.0, 0.0, 1.0] }
    }

    /// A made-up figure in a T pose: pelvis, a left arm along +x, a left
    /// leg down.
    fn figure() -> Skeleton {
        Skeleton {
            bones: vec![
                bone("SKEL_ROOT", None, [0.0, 0.0, 0.0]),
                bone("SKEL_L_UpperArm", Some(0), [0.2, 0.0, 0.5]),
                bone("SKEL_L_Forearm", Some(1), [0.5, 0.0, 0.5]),
                bone("SKEL_L_Hand", Some(2), [0.75, 0.0, 0.5]),
                bone("SKEL_L_Thigh", Some(0), [0.1, 0.0, -0.1]),
                bone("SKEL_L_Calf", Some(4), [0.1, 0.0, -0.5]),
                bone("SKEL_L_Foot", Some(5), [0.1, 0.0, -0.9]),
            ],
            signature: 0,
        }
    }

    fn close(a: [f32; 3], b: [f32; 3], within: f32) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < within)
    }

    #[test]
    fn the_relaxed_pose_brings_the_arm_down_and_keeps_the_shoulder() {
        let rig = Rig::of(&figure(), 1.0);
        let posed = rig.posed(Stance::Relaxed);
        assert!(close(place(&posed[1]), [0.2, 0.0, 1.5], 1e-5), "the shoulder stays");
        let hand = place(&posed[3]);
        assert!(hand[2] < 1.5 - 0.4, "the hand is low: {hand:?}");
        assert!(hand[0] > 0.2 && hand[0] < 0.45, "beside the body: {hand:?}");
        assert!(hand[1] < 0.0, "the elbow bent forward: {hand:?}");
        // The arm keeps its length.
        let length = |a: [f32; 3], b: [f32; 3]| dot(sub(a, b), sub(a, b)).sqrt();
        assert!((length(place(&posed[2]), place(&posed[1])) - 0.3).abs() < 1e-4);
        assert_eq!(rig.posed(Stance::Bind), rig.bind);
    }

    #[test]
    fn a_skinned_point_moves_with_its_weighted_bones_and_an_unbound_one_stays() {
        let rig = Rig::of(&figure(), 0.0);
        let posed = rig.posed(Stance::Relaxed);
        let skins = rig.skins(&posed);
        let names = ["SKEL_L_Forearm", "SKEL_L_Hand"];
        let palette: Vec<u32> = names.iter().map(|n| hash_lower(n)).collect();
        let map = map_palette(&rig, &palette, None);
        assert_eq!(map, vec![Some(2), Some(3)]);
        let mut mesh = Mesh::plain(vec![[0.75, 0.0, 0.5], [0.6, 0.0, 0.5], [0.0, 0.0, 0.0]], vec![[0, 1, 2]]);
        let mut wrist = [0u8; 16];
        wrist[0] = 1;
        wrist[8] = 255;
        let mut half = [0u8; 16];
        (half[1], half[8], half[9]) = (1, 128, 127);
        mesh.skin = vec![wrist, half, [0u8; 16]];
        skin_mesh(&mut mesh, &rig, &map, &skins);
        assert!(close(mesh.points[0], place(&posed[3]), 1e-4), "{:?} {:?}", mesh.points[0], place(&posed[3]));
        assert!(mesh.points[1][2] < 0.4);
        // Weighted to nothing: not skinned, it stays.
        assert_eq!(mesh.points[2], [0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_garments_own_bone_hangs_from_the_bodys() {
        let rig = Rig::of(&figure(), 0.0);
        let own = Skeleton { bones: vec![bone("SKEL_L_Forearm", None, [0.0; 3]), bone("CLOTH_SLEEVE", Some(0), [0.0; 3])], signature: 0 };
        let map = map_palette(&rig, &[hash_lower("CLOTH_SLEEVE"), 1234], Some(&own));
        assert_eq!(map, vec![Some(2), None]);
    }
}

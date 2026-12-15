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
//! A clip's pose (`anim::pose`) sets bones' turns and places against
//! their parents, in the convention of the skeleton's own bones; the
//! bones a clip leaves out keep their bind pose's.
//!
//! The relaxed pose (where no clip is read) turns the bind pose's arms
//! down to the sides with a slight bend at the elbow, and bends the knees
//! a little, by bones of the usual names (`SKEL_L_UpperArm`,
//! `SKEL_R_Calf`, ...): an engine's convention, no data of a title.

use std::collections::HashMap;

use crate::assembly::{IDENTITY, Matrix, apply, apply_direction, inverse_rigid, mul};
use crate::mesh::{Influences, Mesh};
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
    /// A clip's pose ([`Rig::posed_by`]), by its number among the clips
    /// offered.
    Clip(u16),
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

    /// Every bone's frame in a clip's pose: each bone's turn and place
    /// against its parent as the clip sets them, else as bound, chained
    /// from the roots.
    pub fn posed_by(&self, pose: &crate::anim::Pose) -> Vec<Matrix> {
        let count = self.bind.len();
        let mut hashes = vec![None; count];
        for (&h, &i) in &self.by_hash {
            hashes[i] = Some(h);
        }
        let mut posed = self.bind.clone();
        for i in self.parents_first() {
            let parent = self.parents[i].filter(|&p| p < count);
            let bound = match parent {
                Some(p) => mul(&inverse_rigid(&self.bind[p]), &self.bind[i]),
                None => self.bind[i],
            };
            let local = match hashes[i].and_then(|h| pose.get(&h)) {
                Some(set) => set_local(bound, set),
                None => bound,
            };
            posed[i] = match parent {
                Some(p) => mul(&posed[p], &local),
                None => local,
            };
        }
        posed
    }

    /// The bones in an order where each comes after its parent (a loop of
    /// parents, which no skeleton should have, is left at the end).
    fn parents_first(&self) -> Vec<usize> {
        let roots = (0..self.bind.len()).filter(|&i| self.parents[i].is_none_or(|p| p >= self.bind.len()));
        let mut order: Vec<usize> = roots.collect();
        let mut at = 0;
        while at < order.len() {
            order.extend(self.children[order[at]].iter().copied());
            at += 1;
        }
        let seen: std::collections::HashSet<usize> = order.iter().copied().collect();
        order.extend((0..self.bind.len()).filter(|i| !seen.contains(i)));
        order
    }

    /// Every bone's frame in the stance `stance` (a clip's stance is
    /// [`Rig::posed_by`]'s; here the bind pose).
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

    /// Adds the bones of a part's own skeleton that the rig lacks under
    /// the bone `under` (the head, for a face rig: its bones stand in
    /// that bone's frame, `FACIAL_C_FacialRoot` and `FB_RetargetingRoot`
    /// without a parent): each keeps its parent within the part's
    /// skeleton, a root hangs from `under`. A face rig's bones then pose
    /// and skin as the body's do ([`Rig::reposed`]). Nothing is added
    /// without `under`.
    pub fn attach(&mut self, own: &Skeleton, under: &str) {
        let Some(head) = self.named(under) else {
            return;
        };
        let frame = self.bind[head];
        let mut index = vec![None; own.bones.len()];
        for i in own_parents_first(own) {
            let bone = &own.bones[i];
            let Some(name) = bone.name.as_deref() else {
                continue;
            };
            let hash = hash_lower(name);
            if let Some(found) = self.bone(hash) {
                index[i] = Some(found);
                continue;
            }
            let parent = bone.parent.and_then(|p| index.get(p).copied().flatten()).unwrap_or(head);
            let at = self.bind.len();
            self.bind.push(mul(&frame, &bone.matrix()));
            self.parents.push(Some(parent));
            self.children.push(Vec::new());
            self.children[parent].push(at);
            self.names.push(Some(name.to_owned()));
            self.by_hash.insert(hash, at);
            index[i] = Some(at);
        }
    }

    /// `posed` with the bones `pose` sets (and every bone under them)
    /// posed again: each such bone's turn and place against its parent as
    /// `pose` sets them, else as bound, on its parent's posed frame. A
    /// face's bones moved over a body already posed, by a clip or the
    /// relaxed stance.
    pub fn reposed(&self, posed: &[Matrix], pose: &crate::anim::Pose) -> Vec<Matrix> {
        let mut out = posed.to_vec();
        let count = self.bind.len().min(out.len());
        let mut moved = vec![false; count];
        let mut hashes = vec![None; count];
        for (&h, &i) in self.by_hash.iter().filter(|(_, i)| **i < count) {
            hashes[i] = Some(h);
        }
        for i in self.parents_first().into_iter().filter(|&i| i < count) {
            let parent = self.parents[i].filter(|&p| p < count);
            let set = hashes[i].and_then(|h| pose.get(&h));
            moved[i] = set.is_some() || parent.is_some_and(|p| moved[p]);
            if !moved[i] {
                continue;
            }
            let bound = match parent {
                Some(p) => mul(&inverse_rigid(&self.bind[p]), &self.bind[i]),
                None => self.bind[i],
            };
            let local = set.map_or(bound, |s| set_local(bound, s));
            out[i] = match parent {
                Some(p) => mul(&out[p], &local),
                None => local,
            };
        }
        out
    }

    /// A bone's turn and place against its parent in the bind pose (as a
    /// rig program reads them), by the hash of its name.
    pub fn bound_local(&self, hash: u32) -> Option<([f32; 3], [f32; 4])> {
        let i = self.bone(hash)?;
        let local = match self.parents[i] {
            Some(p) => mul(&inverse_rigid(&self.bind[p]), &self.bind[i]),
            None => self.bind[i],
        };
        Some((place(&local), quaternion(&local)))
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

    /// How far a clip's pose is from being made for this skeleton: the
    /// mean distance (metres) between the places the pose sets its bones
    /// at and the bones' own places against their parents in the bind
    /// pose: the lengths of the bones, which tell one animal's skeleton
    /// from another's (a cow's from a deer's, a medium dog's from a small
    /// one's) where their bones share names. `None` where the pose is
    /// not this skeleton's: fewer than half its bones are the
    /// skeleton's, or fewer than two places to compare.
    pub fn misfit(&self, pose: &crate::anim::Pose) -> Option<f32> {
        let found = pose.keys().filter(|h| self.bone(**h).is_some()).count();
        if found * 2 < pose.len() {
            return None;
        }
        let gaps: Vec<f32> = pose
            .iter()
            .filter_map(|(h, set)| {
                let bone = self.bone(*h)?;
                let at = set.place?;
                let local = match self.parents[bone] {
                    Some(p) => mul(&inverse_rigid(&self.bind[p]), &self.bind[bone]),
                    None => self.bind[bone],
                };
                Some(dot(sub(at, place(&local)), sub(at, place(&local))).sqrt())
            })
            .collect();
        (gaps.len() >= 2).then(|| gaps.iter().sum::<f32>() / gaps.len() as f32)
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

/// The bones of a part's own skeleton, each after its parent.
fn own_parents_first(own: &Skeleton) -> Vec<usize> {
    let mut order: Vec<usize> = (0..own.bones.len()).filter(|&i| own.bones[i].parent.is_none_or(|p| p >= own.bones.len())).collect();
    let mut at = 0;
    while at < order.len() {
        let parent = order[at];
        order.extend((0..own.bones.len()).filter(|&i| own.bones[i].parent == Some(parent)));
        at += 1;
    }
    order
}

/// A bone's frame against its parent (`bound`) with the turn and place a
/// clip sets in place of its own.
fn set_local(bound: Matrix, set: &crate::anim::BonePose) -> Matrix {
    let turn = set.turn.unwrap_or_else(|| quaternion(&bound));
    let at = set.place.unwrap_or_else(|| place(&bound));
    crate::skeleton::Bone { name: None, parent: None, at, turn }.matrix()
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
/// rig has, or the main bone the extra bone's name says it rides on,
/// [`garment_driver`]; a face rig's bones ride on the head,
/// [`facial_driver`]), else none ([`settle_by_place`] places those).
///
/// With `rings` off (a body is worn under the garment), the ring bones
/// [`garment_driver`] would give a main bone are left without one: they
/// follow the body's skin beneath instead ([`skin_mesh`]'s `under`),
/// which blends the main bones as the skin does; riding on one main bone
/// each, a shirt's hem (on the spine) and a trouser's waist (on the
/// pelvis) drew apart in a clip's pose and showed the skin between.
pub fn map_palette(rig: &Rig, palette: &[u32], own: Option<&Skeleton>, rings: bool) -> Vec<Option<usize>> {
    palette
        .iter()
        .map(|&h| {
            rig.bone(h).or_else(|| {
                let own = own?;
                let first = own.bones.iter().position(|b| b.name.as_deref().is_some_and(|n| hash_lower(n) == h))?;
                let mut at = first;
                for _ in 0..own.bones.len() {
                    let Some(parent) = own.bones[at].parent else {
                        break;
                    };
                    at = parent;
                    if let Some(found) = own.bones[at].name.as_deref().and_then(|n| rig.bone(hash_lower(n))) {
                        return Some(found);
                    }
                }
                let ring = || garment_driver(rig, own.bones[first].name.as_deref()?).filter(|_| rings);
                ring().or_else(|| facial_driver(rig, own, first))
            })
        })
        .collect()
}

/// The head bone, for a bone of a part's own face rig (`FACIAL_...`,
/// `FB_...`: the eyes' and the face's bones, stored in the head bone's
/// frame under a root of their own that no body skeleton has): the face
/// rides on the head. A bone whose chain of parents names no such bone
/// gets none.
fn facial_driver(rig: &Rig, own: &Skeleton, bone: usize) -> Option<usize> {
    let mut at = Some(bone);
    for _ in 0..own.bones.len() {
        let b = &own.bones[at?];
        if b.name.as_deref().is_some_and(|n| n.starts_with("FACIAL_") || n.starts_with("FB_")) {
            return rig.named("SKEL_Head");
        }
        at = b.parent;
    }
    None
}

/// The main bone a garment's own bone rides on, by its name. A garment's
/// deforming bones are named `GM_<layer>_<side>_<bone><segment>_<where>`
/// (`GM_L01_L_Thigh01_CF`: the first ring of the left thigh, centre
/// front), stored without a parent at a place in the main bone's own
/// frame; such a bone moves with `SKEL_<side>_<bone>` (`SKEL_<bone>` for
/// the centre, whose number is part of the bone's name: `Spine0`). The
/// knee's ring rides on the calf, the buttock's on the thigh.
pub fn garment_driver(rig: &Rig, name: &str) -> Option<usize> {
    let mut words = name.split('_');
    if words.next()? != "GM" {
        return None;
    }
    let (_layer, side, bone) = (words.next()?, words.next()?, words.next()?);
    let stem = bone.trim_end_matches(|c: char| c.is_ascii_digit());
    let stem = match stem {
        "Knee" => "Calf",
        "ThighButt" | "Butt" => "Thigh",
        other => other,
    };
    let candidates = match side {
        "C" => [format!("SKEL_{bone}"), format!("SKEL_{stem}")],
        _ => [format!("SKEL_{side}_{stem}"), format!("SKEL_{side}_{bone}")],
    };
    candidates.iter().find_map(|c| rig.named(c))
}

/// Gives each palette entry `map` leaves without a bone but that weighs
/// on points of `mesh` the main bone nearest the weighted middle of its
/// points (in the bind pose): the bone moves those points together, as
/// the title's garment bones (children of main bones) do, instead of
/// each point following whatever main bone is nearest to it, which tore
/// a sleeve from the arm under it.
pub fn settle_by_place(map: &mut [Option<usize>], rig: &Rig, mesh: &Mesh) {
    let mut sums = vec![([0.0f32; 3], 0.0f32); map.len()];
    for (p, influences) in mesh.points.iter().zip(&mesh.skin) {
        for k in 0..8 {
            let (bone, weight) = (usize::from(influences[k]), f32::from(influences[8 + k]));
            if let Some(sum) = sums.get_mut(bone).filter(|_| weight > 0.0) {
                for a in 0..3 {
                    sum.0[a] += p[a] * weight;
                }
                sum.1 += weight;
            }
        }
    }
    for (entry, (sum, weight)) in map.iter_mut().zip(sums) {
        if entry.is_none() && weight > 0.0 {
            *entry = rig.nearest(sum.map(|c| c / weight));
        }
    }
}

/// Moves a skinned mesh's points, normals and tangents by its bones'
/// moves (`skins`), its palette mapped onto the rig by `bones`: linear
/// blend skinning as the title's skinning programs do it
/// (`CS_PedStandardSkinning_*`), each weight over the sum of the point's
/// weights. The share of bones the rig lacks (a garment's own, whose
/// skeleton is in no plain payload) goes to the main bone nearest the
/// point, or, with `under` (the skin of the body beneath), follows the
/// body's skin nearest the point. A mesh without a skin stays as it is.
pub fn skin_mesh(mesh: &mut Mesh, rig: &Rig, bones: &[Option<usize>], skins: &[Matrix], under: Option<&SkinField>) {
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
        if rest > 1e-4 {
            match under.and_then(|f| f.nearest(mesh.points[i])) {
                Some(skin) => {
                    for &(bone, weight) in skin {
                        add_scaled(&mut m, skins.get(bone).unwrap_or(&IDENTITY), rest * weight);
                    }
                }
                None => {
                    let nearest = rig.nearest(mesh.points[i]).and_then(|b| skins.get(b));
                    add_scaled(&mut m, nearest.unwrap_or(&IDENTITY), rest);
                }
            }
        }
        mesh.points[i] = apply(&m, mesh.points[i]);
        if let Some(n) = mesh.normals.get_mut(i) {
            *n = unit(apply_direction(&m, *n)).unwrap_or(*n);
        }
        for t in [mesh.tangents.get_mut(i), mesh.tangents2.get_mut(i)].into_iter().flatten() {
            let turned = unit(apply_direction(&m, [t[0], t[1], t[2]])).unwrap_or([t[0], t[1], t[2]]);
            *t = [turned[0], turned[1], turned[2], t[3]];
        }
    }
}

/// The body's skin as a field a garment's points can follow: each point
/// of the body sections (in the bind pose) with its bones on the rig and
/// their shares, found by the nearest point. A garment is made over the
/// body; where its own bones are in no skeleton of the plain payloads,
/// following the skin beneath keeps it on the body when the body moves
/// (a sleeve with the arm in it), as the title's garment rig does.
#[derive(Debug, Clone, Default)]
pub struct SkinField {
    cells: HashMap<[i32; 3], Vec<usize>>,
    points: Vec<[f32; 3]>,
    skins: Vec<Vec<(usize, f32)>>,
}

/// The side of a cell of the field, and how far a point looks for skin.
const CELL: f32 = 0.04;
const REACH: f32 = 0.12;

fn cell_of(p: [f32; 3]) -> [i32; 3] {
    p.map(|c| (c / CELL).floor() as i32)
}

impl SkinField {
    /// Adds the points of a body section whose bones all map onto the rig.
    pub fn add(&mut self, mesh: &Mesh, bones: &[Option<usize>]) {
        for (p, influences) in mesh.points.iter().zip(&mesh.skin) {
            let sum: f32 = influences[8..].iter().map(|&w| f32::from(w)).sum();
            let skin: Option<Vec<(usize, f32)>> =
                (0..8).filter(|&k| influences[8 + k] > 0).map(|k| Some((bones.get(usize::from(influences[k])).copied().flatten()?, f32::from(influences[8 + k]) / sum))).collect();
            let Some(skin) = skin.filter(|s| !s.is_empty()) else {
                continue;
            };
            self.cells.entry(cell_of(*p)).or_default().push(self.points.len());
            self.points.push(*p);
            self.skins.push(skin);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// The bones and shares of the body's point nearest `p`, within reach.
    pub fn nearest(&self, p: [f32; 3]) -> Option<&[(usize, f32)]> {
        let centre = cell_of(p);
        let span = (REACH / CELL).ceil() as i32;
        let mut best: Option<(f32, usize)> = None;
        for dx in -span..=span {
            for dy in -span..=span {
                for dz in -span..=span {
                    let Some(list) = self.cells.get(&[centre[0] + dx, centre[1] + dy, centre[2] + dz]) else {
                        continue;
                    };
                    for &i in list {
                        let d = dot(sub(self.points[i], p), sub(self.points[i], p));
                        if d < REACH * REACH && best.is_none_or(|b| d < b.0) {
                            best = Some((d, i));
                        }
                    }
                }
            }
        }
        best.map(|(_, i)| self.skins[i].as_slice())
    }
}

/// The weighted sum of a point's bones' moves that the rig has, each
/// weight over the sum of all the point's weights, and the share of the
/// whole they hold.
fn blend(influences: &Influences, bones: &[Option<usize>], skins: &[Matrix]) -> (Matrix, f32) {
    let mut m = [[0.0f32; 4]; 3];
    let sum: f32 = influences[8..].iter().map(|&w| f32::from(w)).sum();
    let mut total = 0.0;
    for k in 0..8 {
        let weight = f32::from(influences[8 + k]) / sum.max(1.0);
        let skin = bones.get(usize::from(influences[k])).copied().flatten().and_then(|b| skins.get(b));
        if let (true, Some(skin)) = (weight > 0.0, skin) {
            total += weight;
            add_scaled(&mut m, skin, weight);
        }
    }
    (m, total)
}

/// The weighted sum of bones' moves (`skins`) by `(bone, weight)` pairs
/// (weights adding up to 1); `None` if no pair names a bone `skins` has.
pub fn weighted(skins: &[Matrix], parts: &[(usize, f32)]) -> Option<Matrix> {
    let mut m = [[0.0f32; 4]; 3];
    let mut total = 0.0;
    for &(bone, weight) in parts {
        if let Some(skin) = skins.get(bone) {
            add_scaled(&mut m, skin, weight);
            total += weight;
        }
    }
    if total <= 1e-6 {
        return None;
    }
    // Weights of bones the rig lacks: the rest shared out over the found.
    for row in &mut m {
        row.iter_mut().for_each(|v| *v /= total);
    }
    Some(m)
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

    #[test]
    fn a_face_rig_hangs_from_the_head_and_moves_with_its_pose() {
        let mut body = figure();
        body.bones.push(bone("SKEL_Head", Some(0), [0.0, -0.02, 0.6]));
        let mut rig = Rig::of(&body, 0.0);
        let head = rig.named("SKEL_Head").unwrap();
        // The lid 1 cm in front of the root, in the head's frame.
        let face = Skeleton { bones: vec![bone("FB_RetargetingRoot", None, [0.0; 3]), bone("FB_Retargeting_L_EyeLid", Some(0), [0.0, -0.01, 0.0])], signature: 0 };
        rig.attach(&face, "SKEL_Head");
        let lid = rig.named("FB_Retargeting_L_EyeLid").unwrap();
        assert_eq!(rig.parents[lid], rig.named("FB_RetargetingRoot"));
        assert_eq!(rig.parents[rig.named("FB_RetargetingRoot").unwrap()], Some(head));
        let (local_at, local_turn) = rig.bound_local(hash_lower("FB_Retargeting_L_EyeLid")).unwrap();
        assert!(dot(sub(local_at, [0.0, -0.01, 0.0]), sub(local_at, [0.0, -0.01, 0.0])) < 1e-10, "{local_at:?}");
        assert!((local_turn[3].abs() - 1.0).abs() < 1e-5);
        // Attached twice: nothing more.
        let count = rig.bind.len();
        rig.attach(&face, "SKEL_Head");
        assert_eq!(rig.bind.len(), count);
        // The lid moved 5 mm down by a pose; the rest stays.
        let posed = rig.posed(Stance::Bind);
        let set = crate::anim::BonePose { turn: None, place: Some([0.0, -0.01, -0.005]) };
        let moved = rig.reposed(&posed, &[(hash_lower("FB_Retargeting_L_EyeLid"), set)].into());
        let lid_at = place(&moved[lid]);
        let expected = apply(&rig.bind[head], [0.0, -0.01, -0.005]);
        assert!(dot(sub(lid_at, expected), sub(lid_at, expected)) < 1e-10, "{lid_at:?} {expected:?}");
        assert_eq!(moved[head], posed[head]);
    }

    #[test]
    fn a_clip_made_for_a_skeleton_fits_it_better_than_anothers() {
        let rig = Rig::of(&figure(), 0.0);
        let set = |place: [f32; 3]| crate::anim::BonePose { turn: None, place: Some(place) };
        let own: crate::anim::Pose = [(hash_lower("SKEL_L_UpperArm"), set([0.2, 0.0, 0.5])), (hash_lower("SKEL_L_Thigh"), set([0.1, 0.0, -0.1]))].into();
        let longer: crate::anim::Pose = [(hash_lower("SKEL_L_UpperArm"), set([0.4, 0.0, 0.9])), (hash_lower("SKEL_L_Thigh"), set([0.1, 0.0, -0.3]))].into();
        let strange: crate::anim::Pose = [(hash_lower("TAIL_1"), set([0.0; 3])), (hash_lower("TAIL_2"), set([0.0; 3])), (hash_lower("SKEL_L_Thigh"), set([0.0; 3]))].into();
        let fits = rig.misfit(&own).unwrap();
        assert!(fits < 1e-4 && rig.misfit(&longer).unwrap() > 0.1, "{fits}");
        assert_eq!(rig.misfit(&strange), None);
    }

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
    fn a_clips_pose_sets_turns_and_places_against_the_parents() {
        let rig = Rig::of(&figure(), 0.0);
        let mut pose = crate::anim::Pose::new();
        // The upper arm turned a quarter about y: the arm, along +x, now
        // points down (-z); the forearm placed 0.4 out instead of 0.3.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        pose.insert(hash_lower("SKEL_L_UpperArm"), crate::anim::BonePose { turn: Some([0.0, s, 0.0, s]), place: None });
        pose.insert(hash_lower("SKEL_L_Forearm"), crate::anim::BonePose { turn: None, place: Some([0.4, 0.0, 0.0]) });
        let posed = rig.posed_by(&pose);
        assert!(close(place(&posed[1]), [0.2, 0.0, 0.5], 1e-5), "the shoulder stays");
        assert!(close(place(&posed[2]), [0.2, 0.0, 0.1], 1e-5), "{:?}", place(&posed[2]));
        assert!(close(place(&posed[3]), [0.2, 0.0, -0.15], 1e-5), "{:?}", place(&posed[3]));
        // Bones the clip leaves out keep their bind pose.
        assert_eq!(posed[4], rig.bind[4]);
        assert_eq!(rig.posed_by(&crate::anim::Pose::new()).len(), rig.bind.len());
    }

    #[test]
    fn a_skinned_point_moves_with_its_weighted_bones_and_an_unbound_one_stays() {
        let rig = Rig::of(&figure(), 0.0);
        let posed = rig.posed(Stance::Relaxed);
        let skins = rig.skins(&posed);
        let names = ["SKEL_L_Forearm", "SKEL_L_Hand"];
        let palette: Vec<u32> = names.iter().map(|n| hash_lower(n)).collect();
        let map = map_palette(&rig, &palette, None, true);
        assert_eq!(map, vec![Some(2), Some(3)]);
        let mut mesh = Mesh::plain(vec![[0.75, 0.0, 0.5], [0.6, 0.0, 0.5], [0.0, 0.0, 0.0]], vec![[0, 1, 2]]);
        let mut wrist = [0u16; 16];
        wrist[0] = 1;
        wrist[8] = 255;
        let mut half = [0u16; 16];
        (half[1], half[8], half[9]) = (1, 128, 127);
        mesh.skin = vec![wrist, half, [0u16; 16]];
        skin_mesh(&mut mesh, &rig, &map, &skins, None);
        assert!(close(mesh.points[0], place(&posed[3]), 1e-4), "{:?} {:?}", mesh.points[0], place(&posed[3]));
        assert!(mesh.points[1][2] < 0.4);
        // Weighted to nothing: not skinned, it stays.
        assert_eq!(mesh.points[2], [0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_garments_ring_bone_rides_on_the_main_bone_its_name_says() {
        let rig = Rig::of(&figure(), 0.0);
        assert_eq!(garment_driver(&rig, "GM_L01_L_Calf02_CB"), Some(5));
        assert_eq!(garment_driver(&rig, "GM_L01_L_Knee_O"), Some(5));
        assert_eq!(garment_driver(&rig, "GM_L01_L_ThighButt_CB"), Some(4));
        assert_eq!(garment_driver(&rig, "GM_L01_L_UpperArm01_I"), Some(1));
        assert_eq!(garment_driver(&rig, "GM_L01_C_Spine0_CF"), None);
        assert_eq!(garment_driver(&rig, "SKEL_L_Calf"), None);
        // Stored without a parent in the garment's own skeleton.
        let own = Skeleton { bones: vec![bone("GM_L01_L_Thigh01_CF", None, [0.13, 0.1, 0.0])], signature: 0 };
        let map = map_palette(&rig, &[hash_lower("GM_L01_L_Thigh01_CF")], Some(&own), true);
        assert_eq!(map, vec![Some(4)]);
        // Over a body the ring follows the skin beneath instead.
        assert_eq!(map_palette(&rig, &[hash_lower("GM_L01_L_Thigh01_CF")], Some(&own), false), vec![None]);
    }

    #[test]
    fn a_bone_nobody_names_rides_on_the_main_bone_nearest_its_points() {
        let rig = Rig::of(&figure(), 0.0);
        // Two points along the forearm, one weighted to a known bone too.
        let mut mesh = Mesh::plain(vec![[0.55, 0.0, 0.52], [0.7, 0.0, 0.48], [0.1, 0.0, -0.3]], vec![[0, 1, 2]]);
        let mut a = [0u16; 16];
        (a[0], a[8]) = (0, 255);
        let mut b = [0u16; 16];
        (b[0], b[1], b[8], b[9]) = (0, 1, 200, 55);
        mesh.skin = vec![a, b, [0u16; 16]];
        let mut map = vec![None, Some(4)];
        settle_by_place(&mut map, &rig, &mesh);
        assert_eq!(map, vec![Some(2), Some(4)]);
    }

    #[test]
    fn a_weighted_move_blends_the_bones_it_finds() {
        let a = turn_about([0.0, 0.0, 1.0], 0.0);
        let mut b = IDENTITY;
        b[0][3] = 1.0;
        let m = weighted(&[a, b], &[(0, 0.5), (1, 0.5)]).unwrap();
        assert!((m[0][3] - 0.5).abs() < 1e-6);
        // A bone the moves lack: the rest shared over the found.
        let m = weighted(&[a, b], &[(1, 0.5), (7, 0.5)]).unwrap();
        assert!((m[0][3] - 1.0).abs() < 1e-6);
        assert!(weighted(&[a], &[(3, 1.0)]).is_none());
    }

    #[test]
    fn weights_are_shares_of_their_sum() {
        let rig = Rig::of(&figure(), 0.0);
        let posed = rig.posed(Stance::Relaxed);
        let skins = rig.skins(&posed);
        let mut mesh = Mesh::plain(vec![[0.75, 0.0, 0.5]], vec![]);
        // Weights that add up to 200, not 255: the bone still takes all.
        let mut wrist = [0u16; 16];
        (wrist[0], wrist[8]) = (0, 200);
        mesh.skin = vec![wrist];
        skin_mesh(&mut mesh, &rig, &[Some(3)], &skins, None);
        assert!(close(mesh.points[0], place(&posed[3]), 1e-4), "{:?}", mesh.points[0]);
    }

    #[test]
    fn a_point_on_no_known_bone_follows_the_skin_beneath() {
        let rig = Rig::of(&figure(), 0.0);
        let posed = rig.posed(Stance::Relaxed);
        let skins = rig.skins(&posed);
        // The body: a point on the forearm bound to it.
        let mut body = Mesh::plain(vec![[0.6, 0.0, 0.5]], vec![]);
        let mut forearm = [0u16; 16];
        (forearm[0], forearm[8]) = (0, 255);
        body.skin = vec![forearm];
        let mut field = SkinField::default();
        field.add(&body, &[Some(2)]);
        // A sleeve's point 2 cm over it, on a bone no skeleton has.
        let mut sleeve = Mesh::plain(vec![[0.6, 0.0, 0.52]], vec![]);
        sleeve.skin = vec![forearm];
        skin_mesh(&mut sleeve, &rig, &[None], &skins, Some(&field));
        let mut alone = body.clone();
        skin_mesh(&mut alone, &rig, &[Some(2)], &skins, None);
        assert!(close(sub(sleeve.points[0], alone.points[0]), apply_direction(&skins[2], [0.0, 0.0, 0.02]), 1e-4));
        // Out of reach: no skin to follow.
        assert!(field.nearest([0.6, 0.0, 1.0]).is_none());
    }

    #[test]
    fn a_face_rigs_bones_ride_on_the_head() {
        let mut figure = figure();
        figure.bones.push(bone("SKEL_Head", Some(0), [0.0, 0.0, 0.6]));
        let rig = Rig::of(&figure, 0.0);
        let own = Skeleton { bones: vec![bone("FACIAL_C_FacialRoot", None, [0.0; 3]), bone("FB_L_Eyeball", Some(0), [0.05, 0.07, 0.03]), bone("CLOTH_X", None, [0.0; 3])], signature: 0 };
        let map = map_palette(&rig, &[hash_lower("FB_L_Eyeball"), hash_lower("CLOTH_X")], Some(&own), false);
        assert_eq!(map, vec![Some(7), None]);
    }

    #[test]
    fn a_garments_own_bone_hangs_from_the_bodys() {
        let rig = Rig::of(&figure(), 0.0);
        let own = Skeleton { bones: vec![bone("SKEL_L_Forearm", None, [0.0; 3]), bone("CLOTH_SLEEVE", Some(0), [0.0; 3])], signature: 0 };
        let map = map_palette(&rig, &[hash_lower("CLOTH_SLEEVE"), 1234], Some(&own), true);
        assert_eq!(map, vec![Some(2), None]);
    }
}

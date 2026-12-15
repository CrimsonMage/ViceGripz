//! Rigid parts on bones: a vehicle's doors, bonnet, boot and wheels.
//!
//! A vehicle body has no skin. Each of its points rides on one bone of
//! the vehicle's skeleton ([`crate::mesh::Block::rigid_bones`], kept in
//! [`Mesh::bones`]), stored where the part stands at rest in the body's
//! space. Posed, a part goes with its bone: [`posed`] moves each point by
//! its bone's move. A damaged panel takes the place of the intact one:
//! [`without_bones`] leaves out the triangles on the bones the damaged
//! part rides on.
//!
//! The body's optional fittings ([`EXTRAS`]: sirens, wipers ...) are
//! found by their bones' names and can be left out the same way.
//!
//! [`Panels`] says how far the doors, bonnet and boot are open and how
//! far the front wheels turn; [`moves`] makes of it a move per bone in
//! the body's space, each bone carried along by its moved parents (a
//! door's window and trim go with the door).

use std::collections::{HashMap, HashSet};

use crate::assembly::{apply, apply_direction, mul, Matrix, IDENTITY};
use crate::mesh::Mesh;
use crate::skeleton::Skeleton;

/// How far a vehicle's panels are open, in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Panels {
    /// The side doors, swung out about their hinges.
    pub doors: f32,
    /// The bonnet, lifted about its hinge.
    pub bonnet: f32,
    /// The boot, lifted about its hinge.
    pub boot: f32,
    /// The front wheels' turn, to the left above 0.
    pub steer: f32,
}

impl Panels {
    /// Whether nothing is open or turned.
    pub fn is_rest(&self) -> bool {
        *self == Panels::default()
    }
}

/// What a bone named `name` does when the panels open: swings out about
/// the vertical (a side door), lifts about the crosswise axis (bonnet,
/// boot: `true` for the bonnet, whose panel lies in front of its hinge),
/// or turns about the vertical (a front wheel's steering).
enum Hinge {
    Door,
    Lid { bonnet: bool },
    Steer,
}

fn hinge(name: &str) -> Option<Hinge> {
    let name = name.to_ascii_lowercase();
    // The side doors (driver's and passenger's, front and rear); not
    // the droop or trim bones, which hang off the door or the body.
    let door = ["door_dside_f", "door_pside_f", "door_dside_r", "door_pside_r"];
    if door.contains(&name.as_str()) {
        return Some(Hinge::Door);
    }
    match name.as_str() {
        "bonnet" => Some(Hinge::Lid { bonnet: true }),
        "boot" => Some(Hinge::Lid { bonnet: false }),
        "wheel_turn_lf" | "wheel_turn_rf" => Some(Hinge::Steer),
        _ => None,
    }
}

/// A turn of `degrees` about `axis` (0 x, 1 y, 2 z) through `pivot`.
fn turn_about(axis: usize, degrees: f32, pivot: [f32; 3]) -> Matrix {
    let (s, c) = degrees.to_radians().sin_cos();
    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut r = IDENTITY;
    r[a][a] = c;
    r[a][b] = -s;
    r[b][a] = s;
    r[b][b] = c;
    // Through the pivot: p' = R (p - pivot) + pivot.
    let moved = apply_direction(&r, pivot);
    for row in 0..3 {
        r[row][3] = pivot[row] - moved[row];
    }
    r
}

/// A wheel's frame turned `degrees` about the vertical through where it
/// stands (a front wheel steered).
pub fn steered(frame: &Matrix, degrees: f32) -> Matrix {
    if degrees == 0.0 {
        return *frame;
    }
    mul(&turn_about(2, degrees, [frame[0][3], frame[1][3], frame[2][3]]), frame)
}

/// The middle of each panel's points ([`middles`]), by its hinge bone:
/// which way the panel lies from its hinge.
pub type Middles = HashMap<usize, [f32; 3]>;

/// The move of each bone of `skeleton` (by its number) as `panels` say,
/// in the body's space; bones that do not move are left out. A door
/// swings about the vertical through its bone, a lid (the bonnet, the
/// boot) about the crosswise axis, each the way that takes the middle
/// of its points (`middles`) away from the body's middle line (a door:
/// out, to the side or the back) or up (a lid); a panel whose middle is
/// not known is taken to lie behind its hinge (a door, the boot) or in
/// front of it (the bonnet). The front wheels turn about their bones.
/// Every bone under a moved one goes with it.
pub fn moves(skeleton: &Skeleton, panels: &Panels, middles: &Middles) -> HashMap<usize, Matrix> {
    let own: Vec<Option<Matrix>> = skeleton
        .bones
        .iter()
        .enumerate()
        .map(|(i, bone)| own_turn(bone.name.as_deref().and_then(hinge)?, bone.at, panels, middles.get(&i).copied()))
        .collect();
    carried(skeleton, &own)
}

/// The turn of one hinged bone standing at `at`, if its panel opens:
/// the sense that takes the panel's middle (`middle`, else a guess) out
/// or up.
fn own_turn(h: Hinge, at: [f32; 3], panels: &Panels, middle: Option<[f32; 3]>) -> Option<Matrix> {
    let (axis, degrees, guess) = match h {
        Hinge::Door => (2, panels.doors, [at[0], at[1] - 1.0, at[2]]),
        Hinge::Lid { bonnet: true } => (0, panels.bonnet, [at[0], at[1] + 1.0, at[2]]),
        Hinge::Lid { bonnet: false } => (0, panels.boot, [at[0], at[1] - 1.0, at[2]]),
        Hinge::Steer => return (panels.steer != 0.0).then(|| turn_about(2, panels.steer, at)),
    };
    if degrees == 0.0 {
        return None;
    }
    let middle = middle.unwrap_or(guess);
    // How good a turn is: a door's middle far from the middle line, a
    // lid's high.
    let score = |m: &Matrix| {
        let p = apply(m, middle);
        if axis == 2 { p[0] * p[0] + p[1] * p[1] } else { p[2] }
    };
    let (one, other) = (turn_about(axis, degrees, at), turn_about(axis, -degrees, at));
    Some(if score(&one) >= score(&other) { one } else { other })
}

/// Each bone's move from the bones' own turns (`own`): its own after
/// those of every bone above it, the root's last; bones that do not
/// move are left out. Parents may come after their children.
fn carried(skeleton: &Skeleton, own: &[Option<Matrix>]) -> HashMap<usize, Matrix> {
    let mut out = HashMap::new();
    for i in 0..skeleton.bones.len() {
        let mut chain = Vec::new();
        let mut at = Some(i);
        // A loop in the parents ends after as many steps as bones.
        for _ in 0..=skeleton.bones.len() {
            let Some(b) = at else {
                break;
            };
            chain.extend(own[b]);
            at = skeleton.bones[b].parent.filter(|&p| p != b);
        }
        if let Some((&first, above)) = chain.split_first() {
            out.insert(i, above.iter().fold(first, |m, parent| mul(parent, &m)));
        }
    }
    out
}

/// `mesh` with each point moved by its bone's move, its normals and
/// tangents turned alike; a mesh without bones as it is.
pub fn posed(mesh: &Mesh, moves: &HashMap<usize, Matrix>) -> Mesh {
    if mesh.bones.len() != mesh.points.len() || moves.is_empty() {
        return mesh.clone();
    }
    let mut out = mesh.clone();
    for (i, &bone) in mesh.bones.iter().enumerate() {
        let Some(m) = moves.get(&usize::from(bone)) else {
            continue;
        };
        out.points[i] = apply(m, out.points[i]);
        if let Some(n) = out.normals.get_mut(i) {
            *n = apply_direction(m, *n);
        }
        for t in [out.tangents.get_mut(i), out.tangents2.get_mut(i)].into_iter().flatten() {
            let d = apply_direction(m, [t[0], t[1], t[2]]);
            *t = [d[0], d[1], d[2], t[3]];
        }
    }
    out
}

/// `mesh` without the triangles that have a point on any of `hidden`.
pub fn without_bones(mesh: &Mesh, hidden: &HashSet<usize>) -> Mesh {
    if mesh.bones.len() != mesh.points.len() || hidden.is_empty() {
        return mesh.clone();
    }
    let on_hidden = |i: u32| mesh.bones.get(i as usize).is_some_and(|&b| hidden.contains(&usize::from(b)));
    let triangles = mesh.triangles.iter().filter(|t| !t.iter().any(|&i| on_hidden(i))).copied().collect();
    Mesh { triangles, ..mesh.clone() }
}

/// The middle of the points of `meshes` on each hinged panel of
/// `skeleton` (its hinge bone or any bone under it), by the hinge bone.
pub fn middles<'a>(skeleton: &Skeleton, meshes: impl IntoIterator<Item = &'a Mesh> + Clone) -> Middles {
    let mut out = Middles::new();
    for (i, bone) in skeleton.bones.iter().enumerate() {
        if bone.name.as_deref().and_then(hinge).is_none() {
            continue;
        }
        let panel = under(skeleton, i);
        let (mut sum, mut n) = ([0.0f32; 3], 0usize);
        for mesh in meshes.clone() {
            for (p, b) in mesh.points.iter().zip(&mesh.bones) {
                if panel.contains(&usize::from(*b)) {
                    (0..3).for_each(|a| sum[a] += p[a]);
                    n += 1;
                }
            }
        }
        if n > 0 {
            out.insert(i, sum.map(|c| c / n as f32));
        }
    }
    out
}

/// Bone `bone` of `skeleton` and every bone under it.
pub fn under(skeleton: &Skeleton, bone: usize) -> HashSet<usize> {
    let mut out: HashSet<usize> = [bone].into();
    // Parents may come after children: go round until nothing is added.
    loop {
        let before = out.len();
        for (i, b) in skeleton.bones.iter().enumerate() {
            if b.parent.is_some_and(|p| out.contains(&p)) {
                out.insert(i);
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

/// The bones the points of `meshes` ride on.
pub fn bones_of<'a>(meshes: impl IntoIterator<Item = &'a Mesh>) -> HashSet<usize> {
    meshes.into_iter().flat_map(|m| m.bones.iter().map(|&b| usize::from(b))).collect()
}

/// The optional fittings of a vehicle body, each the bones whose names
/// start with one of its words (and every bone under them): a body's
/// points on them can be left out like a part. The title has no
/// `extra_N` bones; these are what its emergency and work vehicles carry
/// on the body itself.
pub const EXTRAS: &[(&str, &[&str])] = &[
    ("Sirens and light bars", &["siren", "lightbar", "emg_"]),
    ("Interior fittings", &["int_acc"]),
    ("Roof fittings", &["roof_acc", "roofrack", "aerial"]),
    ("Wipers", &["wiper_"]),
];

/// The bones of `skeleton` of an extra of [`EXTRAS`] named `extra`.
pub fn extra_bones(skeleton: &Skeleton, extra: &str) -> Vec<usize> {
    let Some((_, words)) = EXTRAS.iter().find(|(name, _)| *name == extra) else {
        return Vec::new();
    };
    let lower = |b: &crate::skeleton::Bone| b.name.as_deref().map(str::to_ascii_lowercase).unwrap_or_default();
    skeleton.bones.iter().enumerate().filter(|(_, b)| words.iter().any(|w| lower(b).starts_with(w))).map(|(i, _)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::Bone;

    fn bone(name: &str, parent: Option<usize>, at: [f32; 3]) -> Bone {
        Bone { name: Some(name.into()), parent, at, turn: [0.0, 0.0, 0.0, 1.0] }
    }

    fn skeleton() -> Skeleton {
        Skeleton {
            bones: vec![
                bone("chassis", None, [0.0; 3]),
                bone("door_pside_f", Some(0), [1.0, 1.0, 0.5]),
                bone("window_rf", Some(1), [1.0, 0.5, 1.0]),
                bone("bonnet", Some(0), [0.0, 1.5, 1.0]),
            ],
            signature: 0,
        }
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn fittings_are_found_by_their_bones_names() {
        let body = Skeleton { bones: vec![bone("chassis", None, [0.0; 3]), bone("siren1", Some(0), [0.0; 3]), bone("wiper_arm_lf", Some(0), [0.0; 3]), bone("siren_case_ext_1", Some(0), [0.0; 3])], signature: 0 };
        assert_eq!(extra_bones(&body, "Sirens and light bars"), vec![1, 3]);
        assert_eq!(extra_bones(&body, "Wipers"), vec![2]);
    }

    #[test]
    fn a_door_swings_out_and_takes_its_window() {
        let moves = moves(&skeleton(), &Panels { doors: 90.0, ..Panels::default() }, &Middles::new());
        // The door's back edge (behind the hinge) goes out to +x.
        assert!(close(apply(&moves[&1], [1.0, 0.0, 0.5]), [2.0, 1.0, 0.5]));
        // The window under the door goes with it; the body stays.
        assert!(close(apply(&moves[&2], [1.0, 0.0, 1.0]), [2.0, 1.0, 1.0]));
        assert!(!moves.contains_key(&0) && !moves.contains_key(&3));
    }

    #[test]
    fn a_lid_lifts_the_edge_away_from_its_hinge() {
        // A bonnet hinged at its front: its back edge lifts.
        let mut mesh = Mesh::plain(vec![[0.0, 1.0, 1.0], [0.5, 0.5, 1.0], [-0.5, 0.5, 1.0]], vec![[0, 1, 2]]);
        mesh.bones = vec![3; 3];
        let middles = middles(&skeleton(), [&mesh]);
        assert!(middles[&3][1] < 1.5);
        let moves = moves(&skeleton(), &Panels { bonnet: 90.0, ..Panels::default() }, &middles);
        assert!(close(apply(&moves[&3], [0.0, 0.5, 1.0]), [0.0, 1.5, 2.0]));
    }

    #[test]
    fn the_bonnet_lifts_its_front() {
        let moves = moves(&skeleton(), &Panels { bonnet: 90.0, ..Panels::default() }, &Middles::new());
        assert!(close(apply(&moves[&3], [0.0, 2.5, 1.0]), [0.0, 1.5, 2.0]));
    }

    #[test]
    fn points_go_with_their_bones_and_damaged_panels_go() {
        let mut mesh = Mesh::plain(vec![[1.0, 0.0, 0.5], [1.0, 0.5, 0.5], [1.0, 0.2, 0.0], [0.0, 1.0, 0.0], [0.0, 2.0, 0.0]], vec![[0, 1, 2], [2, 3, 4]]);
        mesh.bones = vec![1, 1, 1, 0, 0];
        let moves = moves(&skeleton(), &Panels { doors: 90.0, ..Panels::default() }, &Middles::new());
        let out = posed(&mesh, &moves);
        // The door's points move, the body's stay.
        assert!(close(out.points[0], [2.0, 1.0, 0.5]));
        assert!(close(out.points[3], mesh.points[3]));
        let hidden: HashSet<usize> = [1].into();
        // A triangle with any point on the door goes.
        assert!(without_bones(&mesh, &hidden).triangles.is_empty());
        assert_eq!(bones_of([&mesh]), [0, 1].into());
        assert_eq!(under(&skeleton(), 1), [1, 2].into());
    }
}

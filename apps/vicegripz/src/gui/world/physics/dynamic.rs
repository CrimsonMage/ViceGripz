//! Movable props: the fragments placed about the eye made rigid bodies
//! from their own physics data (`vg_content::fragment`: mass, moments of
//! inertia, damping, gravity factor, the pieces' bounds), asleep where
//! they stand until something touches them; drawn where the simulation
//! puts them, by their instances' matrices, which the view sends to the
//! GPU each frame. A shove pushes the prop under the middle of the view;
//! a break parts it into its groups of pieces.
//!
//! Which fragments the title keeps fixed is not traced: every fragment
//! placed is movable here. A shove breaks off the groups no stronger than
//! it (the groups' strengths are the fragment's; their units are not
//! traced: taken as newton seconds). A broken prop's model is drawn whole with its
//! heaviest part (the parts' own drawing needs the renderer's per-part
//! transforms).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use vg_content::fragment::{self, Group, Piece};
use vg_content::model::Root;
use vg_content::world::ModelEntry;

use super::super::Data;
use super::broken::{self, Posable};
use crate::gui::gpu::CpuModel;
use crate::physics::collision::{body_colliders, from_axes};
use crate::physics::{BodyDesc, BodyId, ColliderDesc, Material, Owner, Physics, Pose, groups};

/// Fragments within this distance of the eye (in 3D) are made bodies...
pub(super) const NEAR: f32 = 30.0;
/// ...and given up past this one. (The viewer's budget, not the title's:
/// a tower about the eye holds thousands of fragments on its floors.)
const FAR: f32 = 45.0;
/// The most props simulated at once, the nearest kept.
const MOST: usize = 256;
/// Bodies made in one frame (a burst of new bodies stalls a step).
const MADE_PER_FRAME: usize = 16;

/// What the props' thread is asked to read: a fragment's physics, or
/// (once it broke) its model to pose part by part.
enum Ask {
    Body(u32, ModelEntry),
    Model(u32, ModelEntry, Vec<Group>),
}

/// What the props' thread read.
pub(super) enum Made {
    Body { placement: u32, body: Option<BodyParts> },
    Model { placement: u32, posable: Option<Posable> },
}

/// The key a broken prop's posed model goes to the GPU by (no model of
/// an archive has such a high archive number).
fn posed_key(placement: u32) -> u64 {
    0xfe << 56 | u64::from(placement)
}

/// A fragment's body: its colliders (in its own space), mass, centre of
/// mass, inertia, damping, gravity factor, and its pieces for breaking.
pub(super) struct BodyParts {
    colliders: Vec<ColliderDesc>,
    mass: f32,
    centre: [f32; 3],
    inertia: [f32; 3],
    linear_damping: f32,
    angular_damping: f32,
    gravity_factor: f32,
    pieces: Vec<Piece>,
    groups: Vec<Group>,
}

/// A prop in the simulation.
struct Prop {
    body: BodyId,
    /// The placement's scale across and upward, kept in its matrix.
    scale: [f32; 2],
    /// The parts it broke into (beside `body`, which is drawn).
    parts: Vec<BodyId>,
    pieces: Vec<Piece>,
    groups: Vec<Group>,
    material: Material,
    /// It has moved since it was placed.
    moved: bool,
    /// Its model, for drawing it part by part once broken.
    entry: ModelEntry,
    /// The body each group went to when it broke.
    group_bodies: Vec<Option<BodyId>>,
    /// Its model ready to pose (once broken and read), and the box of the
    /// last pose drawn.
    posable: Option<Posable>,
    posed_box: Option<([f32; 3], [f32; 3])>,
}

/// The movable props about the eye.
pub(super) struct Dynamic {
    requests: Sender<Ask>,
    /// Posed models of props given up, to take off the GPU.
    evict: Vec<u64>,
    made: Receiver<Made>,
    pending: HashSet<u32>,
    /// Placements whose model has no physics to read.
    without: HashSet<u32>,
    props: HashMap<u32, Prop>,
    /// An instance's model was changed (to its posed model) since
    /// [`Dynamic::take_models_changed`] last asked.
    models_changed: bool,
}

/// The centre of mass of the pieces (by their masses).
fn centre_of(pieces: &[Piece]) -> Option<[f32; 3]> {
    let total: f32 = pieces.iter().map(|p| p.mass).sum();
    (total > 0.0).then(|| std::array::from_fn(|k| pieces.iter().map(|p| p.position[k] * p.mass).sum::<f32>() / total))
}

/// Rapier's damping (a term by the speed) from the title's damping
/// vectors: the speed terms' largest component, linear and angular.
fn damping(physics: &fragment::Physics) -> (f32, f32) {
    let largest = |v: [f32; 3]| v.into_iter().fold(0.0, f32::max);
    (largest(physics.damping[1]), largest(physics.damping[4]))
}

/// A fragment's body out of its image's system segment.
fn body_parts(system: &[u8], material: Material) -> Option<BodyParts> {
    let physics = fragment::read(system)?;
    let bound = physics.bound.as_ref()?;
    let colliders = body_colliders(bound, material, groups::PROP, groups::STATIC_WORLD | groups::PROP | groups::VEHICLE | groups::CAMERA);
    if colliders.is_empty() {
        return None;
    }
    let (linear_damping, angular_damping) = damping(&physics);
    Some(BodyParts {
        colliders,
        mass: physics.mass,
        centre: centre_of(&physics.pieces).unwrap_or([0.0; 3]),
        inertia: physics.inertia,
        linear_damping,
        angular_damping,
        gravity_factor: physics.gravity_factor,
        pieces: physics.pieces,
        groups: physics.groups,
    })
}

impl Dynamic {
    /// Starts the thread that reads fragments' physics from `data`.
    pub(super) fn new(data: Arc<Data>, material: Material) -> Dynamic {
        let (requests, incoming) = channel::<Ask>();
        let (send, made) = channel();
        std::thread::spawn(move || {
            for ask in incoming {
                let made = match ask {
                    Ask::Body(placement, entry) => {
                        let body = data.archives.get(usize::from(entry.archive)).and_then(|archive| {
                            let system = vg_content::image::load_system(archive.file.bytes(), &archive.items, entry.item as usize).ok()??;
                            body_parts(&system, material)
                        });
                        Made::Body { placement, body }
                    }
                    Ask::Model(placement, entry, groups) => Made::Model { placement, posable: broken::posable(&data, &entry, &groups) },
                };
                if send.send(made).is_err() {
                    break;
                }
            }
        });
        Dynamic { requests, evict: Vec::new(), made, pending: HashSet::new(), without: HashSet::new(), props: HashMap::new(), models_changed: false }
    }

    /// Asks for the fragments placed within [`NEAR`] of `eye` (of
    /// `placements`, given with their models; at most [`MOST`], the
    /// nearest), and gives up the props past [`FAR`].
    pub(super) fn choose(&mut self, physics: &mut Physics, data: &Data, placements: &[u32], eye: [f32; 3]) {
        let away = |p: [f32; 3]| (0..3).map(|k| (p[k] - eye[k]).powi(2)).sum::<f32>().sqrt();
        let mut wanted: Vec<(f32, u32, ModelEntry)> = placements
            .iter()
            .filter(|n| !self.props.contains_key(n) && !self.pending.contains(n) && !self.without.contains(n))
            // The view's numbers also mark scenario points (a high bit):
            // only placements are props.
            .filter_map(|&n| Some((n, data.world.index.placements.get(n as usize)?)))
            .filter(|(_, p)| away(p.position) < NEAR)
            .filter_map(|(n, p)| Some((away(p.position), n, *data.world.model(p.model).filter(|e| e.root == Root::Fragment)?)))
            .collect();
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let room = MOST.saturating_sub(self.props.len() + self.pending.len());
        for (_, n, entry) in wanted.into_iter().take(room) {
            self.pending.insert(n);
            let _ = self.requests.send(Ask::Body(n, entry));
        }
        let far: Vec<u32> = self.props.iter().filter(|(_, prop)| physics.body_pose(prop.body).is_none_or(|pose| away(pose.position) > FAR)).map(|(&n, _)| n).collect();
        for n in far {
            if let Some(prop) = self.props.remove(&n) {
                if prop.posed_box.is_some() {
                    self.evict.push(posed_key(n));
                }
                physics.remove_body(prop.body);
                prop.parts.into_iter().for_each(|b| {
                    physics.remove_body(b);
                });
            }
        }
    }

    /// Makes bodies of what the thread read, asleep at their placements.
    pub(super) fn add_made(&mut self, physics: &mut Physics, data: &Data, material: Material) -> usize {
        let mut added = 0;
        let made: Vec<Made> = self.made.try_iter().take(MADE_PER_FRAME).collect();
        for made in made {
            let (placement, parts) = match made {
                Made::Body { placement, body } => (placement, body),
                Made::Model { placement, posable } => {
                    if let Some(prop) = self.props.get_mut(&placement) {
                        prop.posable = posable;
                    }
                    continue;
                }
            };
            self.pending.remove(&placement);
            let Some(parts) = parts else {
                self.without.insert(placement);
                continue;
            };
            let Some(p) = data.world.index.placements.get(placement as usize) else {
                continue;
            };
            let Some(&entry) = data.world.model(p.model) else {
                continue;
            };
            let turn = p.turn();
            let column = |c: usize| [turn[0][c], turn[1][c], turn[2][c]];
            let pose = Pose { position: p.position, rotation: from_axes(column(0), column(1), column(2)) };
            let desc = BodyDesc {
                mass: Some(parts.mass),
                centre_of_mass: Some(parts.centre),
                inertia: Some(parts.inertia),
                gravity_scale: parts.gravity_factor,
                linear_damping: parts.linear_damping,
                angular_damping: parts.angular_damping,
                asleep: true,
                owner: Owner::Region,
                ..BodyDesc::dynamic(pose)
            };
            let body = physics.add_body(&desc, &parts.colliders);
            let group_bodies = vec![None; parts.groups.len()];
            let prop = Prop { body, scale: p.scale, parts: Vec::new(), pieces: parts.pieces, groups: parts.groups, material, moved: false, entry, group_bodies, posable: None, posed_box: None };
            self.props.insert(placement, prop);
            added += 1;
        }
        added
    }

    /// The drawn instances of the props the simulation has moved: their
    /// matrices set from the bodies' poses (by the placement numbers of
    /// `numbers`, the instances' own), every frame once a prop has moved
    /// (a region chosen again makes its instance afresh where it was
    /// placed).
    ///
    /// A broken prop whose model is read is drawn part by part: its model
    /// posed while its parts move, returned to go to the GPU under its own
    /// key (with the keys of posed models no longer wanted).
    /// `on_gpu` says whether a posed model is still there (the view evicts
    /// models its plan does not want): one gone is posed again.
    pub(super) fn draw_moved(&mut self, physics: &Physics, numbers: &[u32], instances: &mut [super::super::Instance], on_gpu: &dyn Fn(u64) -> bool) -> (Vec<(u64, CpuModel)>, Vec<u64>) {
        let moving: HashSet<BodyId> = physics.moving().map(|(b, _)| b).collect();
        let mut posed = Vec::new();
        for (&n, prop) in &mut self.props {
            prop.moved |= moving.contains(&prop.body);
            let parts_move = prop.posed_box.is_none() || !on_gpu(posed_key(n)) || moving.contains(&prop.body) || prop.parts.iter().any(|b| moving.contains(b));
            if let (Some(posable), Some(drawn), true) = (&prop.posable, physics.body_pose(prop.body), parts_move) {
                let poses: Vec<Option<Pose>> = prop.group_bodies.iter().map(|b| b.and_then(|b| physics.body_pose(b))).collect();
                let (model, low, high) = broken::posed(posable, &broken::group_moves(&drawn, &poses));
                prop.posed_box = Some((low, high));
                posed.push((posed_key(n), model));
            }
        }
        let evict = std::mem::take(&mut self.evict);
        if !self.props.values().any(|p| p.moved) {
            return (posed, evict);
        }
        for (i, n) in numbers.iter().enumerate() {
            let Some(prop) = self.props.get(n).filter(|p| p.moved) else {
                continue;
            };
            let (Some(pose), Some(instance)) = (physics.body_pose(prop.body), instances.get_mut(i)) else {
                continue;
            };
            instance.matrix = matrix_of(&pose, prop.scale);
            if let Some((low, high)) = prop.posed_box {
                if instance.model != posed_key(*n) {
                    self.models_changed = true;
                }
                (instance.model, instance.low, instance.high) = (posed_key(*n), low, high);
            }
        }
        (posed, evict)
    }

    /// Whether [`Dynamic::draw_moved`] changed an instance's model since
    /// this was last asked (the view then finds the runs of the region's
    /// models again: `View3d::show_layers_kept`).
    pub(super) fn take_models_changed(&mut self) -> bool {
        std::mem::take(&mut self.models_changed)
    }

    /// The prop a body is (or is a part of).
    fn prop_of(&self, body: BodyId) -> Option<u32> {
        self.props.iter().find(|(_, p)| p.body == body || p.parts.contains(&body)).map(|(&n, _)| n)
    }

    /// Gives the prop hit by the ray from `origin` along `direction` a push
    /// changing its speed by `speed` metres a second along the ray, at the
    /// point hit; groups that hang on another and are not stronger than
    /// the push (the title's strengths, taken as newton seconds: their
    /// units are not traced) break off. Whether something was pushed.
    pub(super) fn shove(&mut self, physics: &mut Physics, origin: [f32; 3], direction: [f32; 3], speed: f32) -> bool {
        let Some(hit) = physics.cast_ray(origin, direction, 100.0, groups::PROP, None) else {
            return false;
        };
        let Some((body, n)) = hit.body.and_then(|b| Some((b, self.prop_of(b)?))) else {
            return false;
        };
        let mass = physics.mass(body).unwrap_or(0.0);
        let length = (direction.iter().map(|v| v * v).sum::<f32>()).sqrt().max(1e-6);
        let push = speed * mass;
        physics.apply_impulse(body, direction.map(|v| v / length * push), hit.point);
        let Some(prop) = self.props.get(&n).filter(|p| p.parts.is_empty()) else {
            return true;
        };
        let breaking: Vec<bool> = prop.groups.iter().map(|g| g.parent.is_some() && g.strength >= 0.0 && push >= g.strength).collect();
        if breaking.contains(&true) {
            let groups = prop.groups.clone();
            self.split(physics, n, &|piece| breaking_ancestor(&groups, &breaking, piece.group));
        }
        true
    }

    /// Parts the prop hit by the ray into its groups of pieces, each a
    /// body of its pieces' bounds and masses, moving as the whole did.
    /// Whether something broke.
    pub(super) fn break_apart(&mut self, physics: &mut Physics, origin: [f32; 3], direction: [f32; 3]) -> bool {
        let Some(n) = physics.cast_ray(origin, direction, 100.0, groups::PROP, None).and_then(|hit| hit.body).and_then(|b| self.prop_of(b)) else {
            return false;
        };
        self.split(physics, n, &|piece| piece.group)
    }

    /// Parts prop `n` by `key` of its pieces: one body per key, moving as
    /// the whole did; the heaviest is drawn. Whether it parted.
    fn split(&mut self, physics: &mut Physics, n: u32, key: &dyn Fn(&Piece) -> u16) -> bool {
        let Some(prop) = self.props.get_mut(&n) else {
            return false;
        };
        let keys: std::collections::BTreeSet<u16> = prop.pieces.iter().map(key).collect();
        let Some(pose) = physics.body_pose(prop.body).filter(|_| keys.len() > 1 && prop.parts.is_empty()) else {
            return false;
        };
        let velocity = physics.velocity(prop.body).unwrap_or_default();
        let mut bodies: Vec<(f32, BodyId)> = Vec::new();
        for k in keys {
            let pieces: Vec<&Piece> = prop.pieces.iter().filter(|p| key(p) == k).collect();
            if let Some(body) = group_body(physics, &pieces, pose, prop.material) {
                physics.set_velocity(body, velocity.0, velocity.1);
                bodies.push((pieces.iter().map(|p| p.mass).sum(), body));
                for piece in &pieces {
                    if let Some(slot) = prop.group_bodies.get_mut(usize::from(piece.group)) {
                        *slot = Some(body);
                    }
                }
            }
        }
        if bodies.is_empty() {
            return false;
        }
        physics.remove_body(prop.body);
        bodies.sort_by(|a, b| b.0.total_cmp(&a.0));
        prop.body = bodies[0].1;
        prop.parts = bodies[1..].iter().map(|(_, b)| *b).collect();
        // Its model, to draw it part by part.
        let _ = self.requests.send(Ask::Model(n, prop.entry, prop.groups.clone()));
        true
    }

    /// The prop nearest `eye` (its body's pose), for the self-test to look
    /// at.
    pub(super) fn nearest(&self, physics: &Physics, eye: [f32; 3]) -> Option<[f32; 3]> {
        self.props
            .values()
            .filter_map(|p| physics.body_pose(p.body).map(|pose| pose.position))
            .min_by(|a, b| {
                let d = |p: &[f32; 3]| (0..3).map(|k| (p[k] - eye[k]).powi(2)).sum::<f32>();
                d(a).total_cmp(&d(b))
            })
    }

    /// Whether fragments asked for are still being read.
    pub(super) fn busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Props in the simulation, and parts of broken ones.
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.props.len(), self.props.values().map(|p| p.parts.len()).sum())
    }
}

/// The nearest group from `group` up its parents that breaks off
/// (`breaking`, by group); `u16::MAX` where none does (it stays with the
/// root).
fn breaking_ancestor(groups: &[Group], breaking: &[bool], group: u16) -> u16 {
    let mut at = Some(group);
    for _ in 0..groups.len() {
        let Some(g) = at else {
            break;
        };
        if breaking.get(usize::from(g)).copied().unwrap_or(false) {
            return g;
        }
        at = groups.get(usize::from(g)).and_then(|x| x.parent);
    }
    u16::MAX
}

/// One group's pieces as a body at the whole prop's `pose`.
fn group_body(physics: &mut Physics, pieces: &[&Piece], pose: Pose, material: Material) -> Option<BodyId> {
    let mass: f32 = pieces.iter().map(|p| p.mass).sum();
    if mass <= 0.0 {
        return None;
    }
    let mut colliders = Vec::new();
    for piece in pieces {
        let Some(bound) = &piece.bound else {
            continue;
        };
        let place = crate::physics::collision::Transform { rotation: piece.rotation, position: piece.position };
        for mut c in body_colliders(bound, material, groups::PROP, groups::STATIC_WORLD | groups::PROP | groups::VEHICLE | groups::CAMERA) {
            c.pose = Pose { position: place.apply(c.pose.position), rotation: crate::physics::collision::multiply(place.rotation, c.pose.rotation) };
            colliders.push(c);
        }
    }
    if colliders.is_empty() {
        return None;
    }
    let owned: Vec<Piece> = pieces.iter().map(|p| (*p).clone()).collect();
    let desc = BodyDesc { mass: Some(mass), centre_of_mass: centre_of(&owned), owner: Owner::Region, ..BodyDesc::dynamic(pose) };
    Some(physics.add_body(&desc, &colliders))
}

/// An instance's matrix (rows of the turn times the scale, the position
/// last) from a body's pose and the placement's scale.
fn matrix_of(pose: &Pose, scale: [f32; 2]) -> [[f32; 4]; 3] {
    let [x, y, z, w] = pose.rotation;
    let turn = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let s = [scale[0], scale[0], scale[1]];
    std::array::from_fn(|r| [turn[r][0] * s[0], turn[r][1] * s[1], turn[r][2] * s[2], pose.position[r]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quarter_turn_about_z_gives_its_matrix() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let m = matrix_of(&Pose { position: [1.0, 2.0, 3.0], rotation: [0.0, 0.0, half, half] }, [2.0, 1.0]);
        // x goes to y (scaled by 2), the position last.
        assert!((m[1][0] - 2.0).abs() < 1e-5 && m[0][0].abs() < 1e-5);
        assert_eq!([m[0][3], m[1][3], m[2][3]], [1.0, 2.0, 3.0]);
    }

    #[test]
    fn a_piece_goes_with_the_nearest_group_up_that_breaks() {
        let group = |parent: Option<u16>| Group { name: 0, bone: 0, parent, pieces: 0..0, strength: 1.0 };
        // 0 the root, 1 on 0, 2 on 1; only 1 breaks.
        let groups = [group(None), group(Some(0)), group(Some(1))];
        let breaking = [false, true, false];
        assert_eq!(breaking_ancestor(&groups, &breaking, 2), 1);
        assert_eq!(breaking_ancestor(&groups, &breaking, 1), 1);
        assert_eq!(breaking_ancestor(&groups, &breaking, 0), u16::MAX);
    }

    #[test]
    fn the_centre_of_mass_weighs_the_pieces() {
        let piece = |x: f32, mass: f32| Piece { rotation: [0.0, 0.0, 0.0, 1.0], position: [x, 0.0, 0.0], inertia: [1.0; 3], mass, bound: None, type_flags: 0, include_flags: 0, group: 0 };
        assert_eq!(centre_of(&[piece(0.0, 3.0), piece(4.0, 1.0)]), Some([1.0, 0.0, 0.0]));
        assert_eq!(centre_of(&[]), None);
    }
}

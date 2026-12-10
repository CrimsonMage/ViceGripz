//! A detailed head moved by its face network (`vg_content::face_network`):
//! the heads that own one (the named cutscene characters and both story
//! players) take the title's per-vertex face motion from the face
//! controls the mood, its layers, the blinks and a spoken line set, on
//! top of the face rig.
//!
//! Such a head keeps its own skin (the head, neck and the face rig's
//! bones, the jaw among them, as stored) instead of the coarser head's
//! carried skin (`face.rs`, `Route::Carried`, the stand-in for heads
//! without a network): each frame its rest points move by the network's
//! translations, its normals are rebuilt from the moved points, and then
//! it is skinned to the posed rig, as the title orders it (the feed's
//! steps 4 to 6). The network is read and folded off the window's thread
//! when a head that has one is built; the panel's switch and the
//! self-test's `network:on|off` compare it with the carried skin.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use eframe::egui;
use vg_content::anim::rig::Controls;
use vg_content::face_network::{self, Link, Network};
use vg_content::mesh::Mesh;
use vg_content::pose::Rig;
use vg_content::skeleton::Skeleton;

use super::super::super::kit;
use super::super::super::world::Data;
use super::face::FaceAnim;

/// A built head that has a face network: which it is, its links, and its
/// mesh before posing with its own skin and palette on the rig.
pub struct NetworkHead {
    /// The head's model, and the hash it is placed by (its members'
    /// names' 32-bit hash).
    pub model: u32,
    pub head: u32,
    pub links: Arc<Vec<Link>>,
    pub bind: Mesh,
    /// Its own palette, and that mapped on the rig.
    pub palette: Vec<u32>,
    pub map: Vec<Option<usize>>,
    /// The faces' normals of the rest points over their welded positions
    /// (`face_network::welded_face_normals`).
    rest_faces: Vec<[f32; 3]>,
}

impl NetworkHead {
    /// The head of the geometry `geometry` of `image` (the model and the
    /// hash it is placed by `ids`) when its bone stream carries the links
    /// of a network head, one per point of `mesh`: `mesh` with its own
    /// skin and its palette `palette`, not yet mapped on a rig
    /// ([`Self::mapped`]). `None` for a head without.
    pub fn of(
        image: &vg_content::image::Image,
        geometry: &vg_content::model::Geometry,
        (model, head): (u32, u32),
        mesh: &Mesh,
        palette: &[u32],
    ) -> Option<NetworkHead> {
        let links = face_network::links::of_geometry(image, geometry)
            .filter(|l| l.len() == mesh.points.len())?;
        let rest_faces = face_network::welded_face_normals(&mesh.points, &mesh.triangles, &links);
        Some(NetworkHead {
            model,
            head,
            links: Arc::new(links),
            bind: mesh.clone(),
            palette: palette.to_vec(),
            map: Vec::new(),
            rest_faces,
        })
    }

    /// The head with its palette mapped on `rig` as any piece's is (its
    /// own skeleton `own`; `rings` and settled by place where no body's
    /// skin lies beneath it: `pose::map_palette`).
    pub fn mapped(mut self, rig: &Rig, own: Option<&Skeleton>, rings: bool) -> NetworkHead {
        self.map = vg_content::pose::map_palette(rig, &self.palette, own, rings);
        if rings {
            vg_content::pose::settle_by_place(&mut self.map, rig, &self.bind);
        }
        self
    }

    /// The mesh with each point moved by `moves` (one per point) and its
    /// normals rebuilt from the moved points.
    pub fn moved(&self, moves: &[[f32; 3]]) -> Mesh {
        let mut mesh = self.bind.clone();
        for (p, m) in mesh.points.iter_mut().zip(moves) {
            for a in 0..3 {
                p[a] += m[a];
            }
        }
        if mesh.normals.len() == mesh.points.len() {
            mesh.normals = face_network::moved_normals(
                &self.bind.normals,
                &self.rest_faces,
                &mesh.points,
                &mesh.triangles,
                &self.links,
            );
        }
        mesh
    }
}

/// The network a head's members make, read and folded.
type Loaded = Result<Network, String>;

/// The face network's state in the Characters panel.
pub struct NetworkState {
    /// Whether a head that has a network moves by it (the panel's
    /// switch); off, it takes the coarser head's carried skin.
    pub on: bool,
    /// The network of the head (by its hash) last read.
    network: Option<(u32, Arc<Network>)>,
    loading: Option<(u32, Receiver<Loaded>)>,
    /// The head whose network did not read, and why.
    failed: Option<(u32, String)>,
    /// Milliseconds the last frame's network took (slots to vertex
    /// moves), and the moved mesh with its normals.
    spent: Cell<(f64, f64)>,
}

impl NetworkState {
    pub fn new() -> NetworkState {
        NetworkState {
            on: true,
            network: None,
            loading: None,
            failed: None,
            spent: Cell::new((0.0, 0.0)),
        }
    }

    /// Whether no network is being read.
    pub fn settled(&self) -> bool {
        self.loading.is_none()
    }

    /// The network head of `anim` and its network, when switched on and
    /// read.
    fn ready<'a>(&'a self, anim: &'a FaceAnim) -> Option<(&'a NetworkHead, &'a Network)> {
        let head = anim
            .parts
            .iter()
            .find_map(|p| p.network.as_ref())
            .filter(|_| self.on)?;
        let (hash, network) = self.network.as_ref()?;
        (*hash == head.head).then_some((head, network.as_ref()))
    }

    /// Each point's move of the network head of `anim` for `controls`
    /// (the move-network parameters 0), when switched on and read.
    pub fn moves(&self, anim: &FaceAnim, controls: &Controls) -> Option<Vec<[f32; 3]>> {
        let (head, network) = self.ready(anim)?;
        let started = Instant::now();
        let moves = face_network::links::vertex_moves(
            &head.links,
            network.points(),
            &network.point_moves(controls),
        );
        self.spent
            .set((started.elapsed().as_secs_f64() * 1e3, self.spent.get().1));
        Some(moves)
    }

    /// Takes the network read, or why it was not; whether one came.
    fn take_loaded(&mut self) -> bool {
        let Some((head, receiver)) = &self.loading else {
            return false;
        };
        let head = *head;
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("the reading thread failed".into())
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
        };
        self.loading = None;
        match result {
            Ok(network) => {
                self.network = Some((head, Arc::new(network)));
                true
            }
            Err(why) => {
                self.failed = Some((head, why));
                false
            }
        }
    }

    /// Notes how long moving the mesh took (milliseconds).
    pub fn note_mesh_time(&self, milliseconds: f64) {
        self.spent.set((self.spent.get().0, milliseconds));
    }
}

/// Reads and folds the network of the head `head` (the model `model`),
/// its vertices linked by `links`, from the model's archive.
fn load(data: &Data, cache: &std::path::Path, model: u32, head: u32, links: &[Link]) -> Loaded {
    let entry = data
        .world
        .index
        .models
        .get(model as usize)
        .ok_or("the head's model is not in the index")?;
    let archive = data
        .archives
        .get(usize::from(entry.archive))
        .ok_or("the head's archive is not open")?;
    let members = face_network::members::face_members(cache, &archive.path, &archive.items);
    if members.list.is_empty() {
        return Err("the archive's face members are not listed (they are read once through the native tables: set VG_RPF9_WORKSPACE)".into());
    }
    face_network::load(archive.file.bytes(), &archive.items, &members, head, links)
}

impl super::Assembled {
    /// Once a frame: a network read taken, and the built head's network
    /// read when it has one not read yet.
    pub(super) fn network_tick(&mut self, cx: &super::Context, ctx: &egui::Context) {
        if self.face.network.take_loaded() {
            self.face_resend();
        }
        let Some(head) = self
            .face
            .anim
            .as_ref()
            .and_then(|a| a.parts.iter().find_map(|p| p.network.as_ref()))
        else {
            return;
        };
        let state = &mut self.face.network;
        let known = |h: Option<u32>| h == Some(head.head);
        if known(state.network.as_ref().map(|n| n.0))
            || known(state.loading.as_ref().map(|l| l.0))
            || known(state.failed.as_ref().map(|f| f.0))
        {
            return;
        }
        let (data, cache, ctx) = (Arc::clone(cx.data), PathBuf::from(cx.cache), ctx.clone());
        let (model, hash, links) = (head.model, head.head, Arc::clone(&head.links));
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(load(&data, &cache, model, hash, &links));
            ctx.request_repaint();
        });
        state.loading = Some((hash, receive));
    }

    /// The face network's row of the Characters panel: its switch and
    /// what it is.
    pub(super) fn network_controls(&mut self, ui: &mut egui::Ui) {
        let head = self
            .face
            .anim
            .as_ref()
            .and_then(|a| a.parts.iter().find_map(|p| p.network.as_ref()))
            .map(|h| {
                (
                    h.head,
                    h.links.len(),
                    h.links.iter().filter(|l| l.point().is_some()).count(),
                )
            });
        let mut on = self.face.network.on;
        if kit::toggle(
            ui,
            &mut on,
            "",
            "Face network",
            "Heads that own a face network (the named cutscene characters, the story players) move by it: the title's per-vertex face motion from the face's controls, on their own skin; off, they follow the face rig by the coarser head's skin",
        ) {
            self.network_step(if on { "on" } else { "off" });
        }
        let state = &self.face.network;
        let (graph_ms, mesh_ms) = state.spent.get();
        let what = match head {
            None => "the head shown has no face network (or the coarser head is drawn)".to_owned(),
            Some((h, ..)) if state.loading.as_ref().is_some_and(|l| l.0 == h) => {
                "reading and folding the head's face network...".to_owned()
            }
            Some((h, vertices, linked)) => match (&state.network, &state.failed) {
                (Some((n, network)), _) if *n == h => format!(
                    "{}; {linked} of the head's {vertices} vertices linked; a frame: {graph_ms:.2} ms for the network, {mesh_ms:.2} ms to move, skin and build the face's models",
                    network.summary()
                ),
                (_, Some((n, why))) if *n == h => format!("the face network does not read: {why}"),
                _ => "the face network waits".to_owned(),
            },
        };
        ui.weak(what);
    }

    /// The self-test's step `network:on|off`.
    pub(super) fn network_step(&mut self, value: &str) {
        self.face.network.on = value != "off";
        self.face_resend();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_head_keeps_its_unmoved_points_and_turns_its_normals() {
        let mut bind = Mesh::plain(
            vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
            vec![[0, 1, 2], [1, 3, 2]],
        );
        bind.normals = vec![[0.0, 0.0, 1.0]; 4];
        let rest_faces = face_network::welded_face_normals(&bind.points, &bind.triangles, &[]);
        let head = NetworkHead {
            model: 0,
            head: 0,
            links: Arc::new(Vec::new()),
            bind,
            palette: Vec::new(),
            map: Vec::new(),
            rest_faces,
        };
        let moved = head.moved(&[[0.0; 3], [0.0; 3], [0.0; 3], [0.0, 0.0, 0.5]]);
        assert_eq!(moved.points[3], [1.0, 1.0, 0.5]);
        assert_eq!(moved.points[0], [0.0, 0.0, 0.0]);
        assert_eq!(moved.normals[0], [0.0, 0.0, 1.0]);
        assert!(moved.normals[3][2] < 0.99);
    }

    #[test]
    fn the_network_waits_until_read() {
        let state = NetworkState::new();
        assert!(state.on && state.settled());
        assert!(state.network.is_none());
    }
}

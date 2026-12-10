//! A detailed head's face network: the title's per-vertex face motion of
//! the heads that own one (the named cutscene characters and both story
//! players), driven by the same face controls as the face rig (the
//! evaluator's feed, *Facial movement*: the rig chain's steps 3 to 6, its
//! formula and graph sections).
//!
//! The chain, each step a module, in the title's order:
//!
//! 1. **Slots** ([`scheme`]): the head's compute scheme (`.#cps`, named
//!    by its face set-up, `.#fc`) lists the face controls (78) and named
//!    float parameters (75-77) that fill its formula's input slots.
//! 2. **Formula** ([`formula`]): the scheme's own graph's program (the
//!    `.#cgc` of the archive-40 graph of the scheme's name) turns the
//!    slots into the face graph's input features (437 or 445), in half
//!    floats, step by step.
//! 3. **Graph** ([`graph`]): the head's face graph (`.#cg`, weights in
//!    its `.#cgc`) clamps the features to 0..1, then maps them linearly
//!    (no bias, no activation) to a translation per graph point (5,154
//!    points, three halves each). Folded at load into one matrix of only
//!    the points the head's vertices use (1,287 of them in the story
//!    players' heads), a frame is one matrix-vector product.
//! 4. **Extract** ([`links`]): each vertex moves by its point's
//!    translation, through the link records its bone stream carries.
//! 5. **Normals** ([`moved_normals`]): rebuilt from the moved points;
//!    then the head is skinned to the rig's bones, the jaw included, as
//!    any skinned mesh.
//!
//! Left out, each for want of data: the identity offset (the title adds
//! one per vertex from a table read at the canonical vertex number; the
//! `.#fid`'s records are in no order found), sticky lips (pairs of lip
//! points pulled together; the pair table was not found) and the stretch
//! bytes (strength 0 as shipped). The parameters' source (the ped's move
//! network) is not decoded: they are 0, so the formula's 37 oscillator
//! features stay off.

pub mod formula;
pub mod graph;
pub mod half;
pub mod links;
pub mod members;
pub mod scheme;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use crate::anim::rig::Controls;
use crate::scan::Item;

pub use formula::{Arithmetic, Formula};
pub use graph::{Folded, Graph};
pub use links::Link;
pub use members::Members;
pub use scheme::Scheme;

/// Halves a graph point's translation takes.
pub const POINT_HALVES: usize = 3;

/// A head's face network made ready: its scheme, its formula and its
/// graph folded to the points its vertices use.
#[derive(Debug, Clone)]
pub struct Network {
    pub scheme: Scheme,
    pub formula: Formula,
    pub graph: Graph,
    pub folded: Folded,
    /// The graph points folded, ascending: the rows of `folded` are their
    /// translations' halves, three a point.
    points: Vec<u32>,
    /// How the formula computes (the title: half floats).
    pub arithmetic: Arithmetic,
}

impl Network {
    /// The network of the face graph `graph` (its `.#cgc`'s graphics
    /// segment `constants`), the scheme `scheme` and its formula
    /// `formula`, folded to the graph points `points`.
    pub fn new(
        graph: Graph,
        constants: &[u8],
        formula: Formula,
        scheme: Scheme,
        points: Vec<u32>,
    ) -> Result<Network, String> {
        if formula.outputs != graph.inputs() {
            return Err(format!(
                "the formula writes {} features, the face graph reads {}",
                formula.outputs,
                graph.inputs()
            ));
        }
        if scheme.width() > formula.inputs() {
            return Err(format!(
                "the scheme fills {} slots, the formula reads {}",
                scheme.width(),
                formula.inputs()
            ));
        }
        let wanted: Vec<usize> = points
            .iter()
            .flat_map(|&p| (0..POINT_HALVES).map(move |k| POINT_HALVES * p as usize + k))
            .collect();
        if wanted.iter().any(|&o| o >= graph.outputs()) {
            return Err(format!(
                "a link names a point past the graph's {} outputs",
                graph.outputs()
            ));
        }
        let folded = graph
            .fold(constants, &wanted)
            .ok_or("the face graph does not fold (a tensor outside its arena or weights)")?;
        Ok(Network {
            scheme,
            formula,
            graph,
            folded,
            points,
            arithmetic: Arithmetic::Half,
        })
    }

    /// The graph points whose translations [`Self::point_moves`] gives.
    pub fn points(&self) -> &[u32] {
        &self.points
    }

    /// The formula's input slots for `controls` and the named float
    /// parameters `parameters` (missing ones 0).
    pub fn slots(&self, controls: &Controls, parameters: &HashMap<u32, f32>) -> Vec<f32> {
        self.scheme
            .slot_vector(controls, parameters, self.formula.inputs())
    }

    /// The face graph's input features for the slots `slots`.
    pub fn features(&self, slots: &[f32]) -> Vec<f32> {
        self.formula.run(slots, self.arithmetic)
    }

    /// Each folded point's translation for the features `features`.
    pub fn moves_of_features(&self, features: &[f32]) -> Vec<[f32; 3]> {
        self.folded
            .apply(features)
            .chunks_exact(POINT_HALVES)
            .map(|t| [t[0], t[1], t[2]])
            .collect()
    }

    /// Each folded point's translation for `controls` (the parameters 0):
    /// the whole chain.
    pub fn point_moves(&self, controls: &Controls) -> Vec<[f32; 3]> {
        self.moves_of_features(&self.features(&self.slots(controls, &HashMap::new())))
    }

    /// A line saying what the network is made of.
    pub fn summary(&self) -> String {
        let steps = self
            .formula
            .program
            .iter()
            .map(|i| i.step + 1)
            .max()
            .unwrap_or(0);
        let parameters = self.scheme.outputs.len();
        let controls = self.scheme.slots.len();
        format!(
            "scheme {:08x} ({controls} controls, {parameters} parameters), formula of {} instructions in {steps} steps, graph {} → {} in {} records, {} points moved",
            self.scheme.hash,
            self.formula.program.len(),
            self.graph.inputs(),
            self.graph.outputs(),
            self.graph.records.len(),
            self.points.len()
        )
    }
}

/// A memory image's system segment and graphics segment at `item`.
fn image(bytes: &[u8], items: &[Item], item: u32) -> Result<crate::image::Image, String> {
    crate::image::load(bytes, items, item as usize).map_err(|e| format!("item {item}: {e}"))
}

/// The network of the head whose drawable's name has the 32-bit hash
/// `head`, its vertices linked by `links`, from the archive whose bytes
/// are `bytes` (its scan `items`, its face members `members`). The
/// scheme is the first the head's `.#fc` names whose formula writes the
/// face graph's input (inferred: the set-up's fields are not decoded, and
/// the story players name two such schemes with one program).
pub fn load(
    bytes: &[u8],
    items: &[Item],
    members: &Members,
    head: u32,
    links: &[Link],
) -> Result<Network, String> {
    let member = |hash: u32, extension: &str| {
        members
            .item(hash, extension)
            .ok_or_else(|| format!("no {extension} named {hash:08x}"))
    };
    let graph_system = image(bytes, items, member(head, members::GRAPH)?)?.system;
    let graph = Graph::read(&graph_system).ok_or("the face graph's op list does not read")?;
    let constants = image(bytes, items, member(head, members::CONSTANTS)?)?.graphics;
    let setup_item = member(head, members::SETUP)?;
    let setup = items
        .get(setup_item as usize)
        .ok_or("the set-up lies past the scan")
        .and_then(|item| {
            crate::scan::read(bytes, item, usize::MAX).map_err(|_| "the set-up does not unpack")
        })?;
    let (scheme, formula) = scheme::named_schemes(&setup)
        .into_iter()
        .filter(|&hash| members.has(hash, members::SCHEME))
        .find_map(|hash| scheme_of(bytes, items, members, hash, graph.input_bytes))
        .ok_or("no scheme the set-up names has a formula that writes the face graph's input")?;
    Network::new(graph, &constants, formula, scheme, links::points(links))
}

/// The scheme `hash` and its formula, where its formula graph writes
/// `input_bytes` (the face graph's input).
fn scheme_of(
    bytes: &[u8],
    items: &[Item],
    members: &Members,
    hash: u32,
    input_bytes: u32,
) -> Option<(Scheme, Formula)> {
    let formula_graph = image(bytes, items, members.item(hash, members::GRAPH)?)
        .ok()?
        .system;
    if !Graph::is_formula(&formula_graph) || graph::sizes(&formula_graph)?.1 != input_bytes {
        return None;
    }
    let formula = Formula::read(
        &image(bytes, items, members.item(hash, members::CONSTANTS)?)
            .ok()?
            .graphics,
    )?;
    let scheme = Scheme::read(
        &image(bytes, items, members.item(hash, members::SCHEME)?)
            .ok()?
            .system,
    )?;
    Some((scheme, formula))
}

/// Each vertex's faces' normal over its welded position: the faces of
/// every vertex that `links` give the same welded position (B - 1: the
/// copies of a point along a seam of the texture or the normals) summed
/// together, so the copies turn alike; a vertex without one, its own
/// faces (as [`crate::mesh::face_normals`]).
pub fn welded_face_normals(
    points: &[[f32; 3]],
    triangles: &[[u32; 3]],
    links: &[Link],
) -> Vec<[f32; 3]> {
    let span = links
        .iter()
        .filter_map(Link::welded)
        .max()
        .map_or(0, |w| w as usize + 1);
    let group = |v: usize| {
        links
            .get(v)
            .and_then(Link::welded)
            .map_or(span + v, |w| w as usize)
    };
    let mut sums = vec![[0f32; 3]; span + points.len()];
    for t in triangles {
        let corner = |k: usize| points.get(t[k] as usize).copied();
        let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) else {
            continue;
        };
        let (u, w) = (sub(b, a), sub(c, a));
        let face = [
            u[1] * w[2] - u[2] * w[1],
            u[2] * w[0] - u[0] * w[2],
            u[0] * w[1] - u[1] * w[0],
        ];
        for &v in t {
            let sum = &mut sums[group(v as usize)];
            for axis in 0..3 {
                sum[axis] += face[axis];
            }
        }
    }
    (0..points.len()).map(|v| unit(sums[group(v)])).collect()
}

/// `a - b`.
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

/// `v` at length 1 (zero stays zero).
fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length > 1e-12 {
        v.map(|c| c / length)
    } else {
        v
    }
}

/// Normals rebuilt from moved points: each vertex's stored normal turned
/// by how its faces' normal over its welded position changed from
/// `rest_faces` (that of the rest points, [`welded_face_normals`]) to
/// the moved points' (the title rebuilds them from the moved points,
/// `CS_ReconstructBlendshapeNormals`; how it keeps the stored detail is
/// not read: inferred). Summed over the welded position, the copies of a
/// point along a seam turn alike, leaving no line. A vertex whose faces
/// did not move keeps its normal.
pub fn moved_normals(
    stored: &[[f32; 3]],
    rest_faces: &[[f32; 3]],
    moved: &[[f32; 3]],
    triangles: &[[u32; 3]],
    links: &[Link],
) -> Vec<[f32; 3]> {
    let moved_faces = welded_face_normals(moved, triangles, links);
    stored
        .iter()
        .zip(rest_faces.iter().zip(&moved_faces))
        .map(|(n, (rest, now))| {
            let v: [f32; 3] = std::array::from_fn(|a| n[a] + now[a] - rest[a]);
            let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if length > 1e-6 {
                v.map(|c| c / length)
            } else {
                *n
            }
        })
        .collect()
}

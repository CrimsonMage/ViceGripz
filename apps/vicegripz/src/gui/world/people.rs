//! People in the World view: the persons the title's model sets place at
//! scenario points, standing at the points about the eye.
//!
//! A point names a model set (`marks::point_details`); a set of people
//! lists profiles with their probabilities, and a profile names a ped
//! model and the outfits it may wear (`vg_content::people`). Each point
//! picks a person by the set's probabilities and one of its allowed
//! outfits (seeded by the point: the title's rule is not read), and the
//! person is assembled as the Models view assembles that character in
//! that outfit (`people/shop.rs`), standing relaxed where the point is,
//! facing its way, at the point's hours. What the title does at a point
//! (sitting, leaning, the scenario's clip) is not played: everyone
//! stands. At most [`Budget::most`] people within [`Budget::radius`] of
//! the eye, of at most [`Budget::kinds`] persons assembled at once.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};

use eframe::egui;
use vg_content::assembly::{self, Matrix};
use vg_content::people::Person;

use super::Data;
use super::named::Gathered;
use crate::gui::gpu::Gpu;
use crate::gui::view3d::Instance;

mod facts;
mod panel;
mod shop;

use facts::{Facts, Standing};
use shop::{Assembled, Shop};

/// How many people the World view stands about the eye.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Budget {
    /// Metres from the eye (seen from above) people stand within.
    pub radius: f32,
    /// People at most, the nearest.
    pub most: usize,
    /// Persons (a character in an outfit) assembled at most.
    pub kinds: usize,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget { radius: 60.0, most: 40, kinds: 12 }
    }
}

/// The eye moves this far (metres) before the people about it are
/// chosen again.
const REPLAN: f32 = 20.0;

/// The people of the World view.
#[derive(Default)]
pub(super) struct Crowd {
    /// Whether people stand at the points.
    pub on: bool,
    pub budget: Budget,
    facts: Option<Arc<Facts>>,
    reading: Option<Receiver<Result<Facts, String>>>,
    /// Why the facts did not read, once they did not.
    failed: Option<String>,
    planning: Option<Receiver<Vec<Standing>>>,
    planned_at: Option<[f32; 2]>,
    standing: Vec<Standing>,
    shop: Shop,
    instances: Vec<Instance>,
    /// People laid out last frame.
    drawn: usize,
    pub message: String,
}

impl Crowd {
    /// The instances of the people to draw this frame.
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    /// The models of the people resident: the world keeps them on the
    /// GPU, the people's budget drops them.
    pub fn model_keys(&self) -> Vec<u64> {
        self.shop.model_keys()
    }

    /// Once a frame: reads what is missing, chooses the people about
    /// `eye`, assembles the persons wanted and lays out the instances.
    pub fn update(&mut self, ctx: &egui::Context, data: &Arc<Data>, names: Option<&Arc<Gathered>>, root: &std::path::Path, gpu: &std::sync::Mutex<Gpu>, eye: [f32; 3]) {
        if !self.on {
            self.instances.clear();
            return;
        }
        let Some(names) = names else {
            self.message = "People wait for the names to be gathered.".into();
            return;
        };
        self.read_facts(ctx, data, names, root);
        let Some(facts) = self.facts.clone() else {
            return;
        };
        self.plan(ctx, data, names, &facts, [eye[0], eye[1]]);
        self.shop.check(gpu);
        let came = self.shop.poll(gpu);
        self.lay_out();
        self.shop.start(data, &facts);
        self.shop.drop_stale(gpu, self.budget.kinds);
        if came || self.shop.pending() > 0 || self.planning.is_some() {
            ctx.request_repaint();
        }
    }

    fn read_facts(&mut self, ctx: &egui::Context, data: &Arc<Data>, names: &Arc<Gathered>, root: &std::path::Path) {
        if self.facts.is_some() || self.failed.is_some() {
            return;
        }
        let Some(reading) = &self.reading else {
            self.message = "Reading the people's model sets and profiles...".into();
            let (send, receive) = sync_channel(1);
            let (data, names, root, ctx) = (Arc::clone(data), Arc::clone(names), root.to_path_buf(), ctx.clone());
            std::thread::spawn(move || {
                let _ = send.send(facts::read(&data, &names.names.dictionary, &root));
                ctx.request_repaint();
            });
            self.reading = Some(receive);
            return;
        };
        match reading.try_recv() {
            Ok(Ok(facts)) => {
                let people: usize = facts.people.sets.values().map(Vec::len).sum();
                self.message = format!("{} sets of {people} people, {} profiles, {} characters.", facts.people.sets.len(), facts.people.profiles.len(), facts.peds.len());
                self.facts = Some(Arc::new(facts));
                self.reading = None;
                eprintln!("people: {}", self.message);
            }
            Ok(Err(e)) => {
                self.message = format!("People not read: {e}");
                self.failed = Some(e);
                self.reading = None;
                eprintln!("people: {}", self.message);
            }
            Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
        }
    }

    /// Chooses the people again once the eye has moved [`REPLAN`]
    /// metres, on a thread (each point's model set is read off its map).
    fn plan(&mut self, ctx: &egui::Context, data: &Arc<Data>, names: &Arc<Gathered>, facts: &Arc<Facts>, centre: [f32; 2]) {
        if let Some(planning) = &self.planning
            && let Ok(standing) = planning.try_recv()
        {
            eprintln!("people: {} standing about {:.0},{:.0}", standing.len(), centre[0], centre[1]);
            self.standing = standing;
            self.planning = None;
        }
        let moved = self.planned_at.is_none_or(|at| (at[0] - centre[0]).hypot(at[1] - centre[1]) > REPLAN);
        if self.planning.is_some() || !moved {
            return;
        }
        self.planned_at = Some(centre);
        let (send, receive) = sync_channel(1);
        let (data, names, facts, ctx, radius, most) = (Arc::clone(data), Arc::clone(names), Arc::clone(facts), ctx.clone(), self.budget.radius, self.budget.most);
        std::thread::spawn(move || {
            let _ = send.send(facts::standing(&data, &facts, &names.names.dictionary, centre, radius, most));
            ctx.request_repaint();
        });
        self.planning = Some(receive);
    }

    /// The persons wanted: those of the people standing, nearest first,
    /// at most [`Budget::kinds`].
    fn wanted(&self) -> Vec<&Person> {
        let mut out: Vec<&Person> = Vec::new();
        for s in &self.standing {
            if out.len() >= self.budget.kinds {
                break;
            }
            if !out.contains(&&s.person) && !self.shop.failed(&s.person) {
                out.push(&s.person);
            }
        }
        out
    }

    /// Lays out the instances of the people whose persons are assembled
    /// (and so asks for those wanted).
    fn lay_out(&mut self) {
        self.instances.clear();
        self.drawn = 0;
        let wanted: Vec<Person> = self.wanted().into_iter().cloned().collect();
        for s in &self.standing {
            if !wanted.contains(&s.person) {
                continue;
            }
            if let Some(a) = self.shop.get(&s.person) {
                push_person(&mut self.instances, &a, stand(&a, s.position, s.heading), s.hours);
                self.drawn += 1;
            }
        }
        self.instances.sort_by_key(|i| i.model);
    }

    /// Whether what is asked is read and assembled (the self-test waits).
    pub fn settled(&self) -> bool {
        if !self.on || self.failed.is_some() {
            return true;
        }
        self.facts.is_some() && self.planning.is_none() && self.planned_at.is_some() && self.shop.pending() == 0
    }

    /// People drawn last frame, and standing about the eye.
    pub fn counts(&self) -> (usize, usize) {
        (self.drawn, self.standing.len())
    }

    /// Persons resident, and the bytes their assemblies gave the GPU
    /// (models, textures) since the start.
    pub fn resident(&self) -> (usize, (usize, usize)) {
        (self.shop.resident(), self.shop.bytes)
    }

    /// Where the nearest person to `eye` stands.
    pub fn nearest(&self, eye: [f32; 3]) -> Option<[f32; 3]> {
        self.standing.iter().map(|s| s.position).min_by(|a, b| distance(*a, eye).total_cmp(&distance(*b, eye)))
    }
}

/// The frame of person `a` standing at `ground`, turned by `heading`
/// (radians about the up axis; its own forward is +y), its lowest point
/// on the ground.
fn stand(a: &Assembled, ground: [f32; 3], heading: f32) -> Matrix {
    let (sin, cos) = heading.sin_cos();
    [[cos, -sin, 0.0, ground[0]], [sin, cos, 0.0, ground[1]], [0.0, 0.0, 1.0, ground[2] - a.low[2]]]
}

/// The instances of person `a` in the frame `whole`, at `hours`.
fn push_person(out: &mut Vec<Instance>, a: &Assembled, whole: Matrix, hours: u32) {
    for (matrix, subs) in &a.pieces {
        let m = assembly::mul(&whole, matrix);
        for sub in subs {
            out.push(Instance { category: vg_content::category::Category::Dynamic as u8, hours, ..Instance::plain(sub.key, m, sub.low, sub.high) });
        }
    }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_stands_on_the_ground_facing_the_points_way() {
        let a = Assembled { pieces: Vec::new(), low: [-0.3, -0.2, -1.0] };
        let quarter = std::f32::consts::FRAC_PI_2;
        let m = stand(&a, [10.0, 20.0, 5.0], quarter);
        // Its feet (z -1 in its space) on the ground at 5 m.
        assert!((assembly::apply(&m, [0.0, 0.0, -1.0])[2] - 5.0).abs() < 1e-5);
        // Its forward (+y) turned a quarter left: -x, as a parked
        // vehicle's at the same heading (`[-sin, cos]`).
        let ahead = assembly::apply(&m, [0.0, 1.0, 0.0]);
        assert!((ahead[0] - 9.0).abs() < 1e-5 && (ahead[1] - 20.0).abs() < 1e-5);
    }
}

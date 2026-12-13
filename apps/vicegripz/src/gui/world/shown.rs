//! A region on screen: its instances and what is still loading.

use super::*;

/// A region on screen.
pub(super) struct Shown {
    pub(super) loading: Arc<Loading>,
    pub(super) incoming: Receiver<Loaded>,
    pub(super) instances: Vec<Instance>,
    /// The number in the index of each instance's placement.
    pub(super) placements: Vec<u32>,
    /// The instances picked, the first the one the fields show.
    pub(super) selected: Vec<usize>,
    /// Where the eye was when what is drawn was chosen, and the circle
    /// it was chosen from (its middle and radius, seen from above).
    pub(super) chosen_at: [f32; 3],
    pub(super) circle: ([f32; 2], f32),
    /// The region's models loaded for this plan, and those already on
    /// the GPU when it was made (a plan chosen again about the same place
    /// loads none); models that did not load.
    pub(super) loaded: usize,
    pub(super) already: usize,
    pub(super) failed: usize,
    /// What the plan before drew and this one does not (coarser stand-ins
    /// left behind as the eye came nearer, finer ones as it went away):
    /// drawn on while this plan's models load, as the title draws a
    /// stand-in until the finer models it stands in for are there, so a
    /// flight leaves no holes where they are still loading.
    pub(super) outgoing: Vec<Instance>,
    /// The props of instance lists, a layer of their own (`props.rs`).
    pub(super) props: Vec<Instance>,
    /// The ground's underlay: drawn while the plan's models load.
    pub(super) underlay: Vec<Instance>,
    /// Stands while the models of `instances` and `props` do: renewed
    /// whenever one is changed in place (a prop posed by the physics),
    /// so the view keeps their runs of a model between frames
    /// (`View3d::show_layers_kept`).
    pub(super) models_key: u64,
}

impl Shown {
    /// The instances to draw now: the plan's, and while its models load
    /// what the plan before drew in their place and the ground's
    /// underlay.
    pub(super) fn drawn(&self) -> std::borrow::Cow<'_, [Instance]> {
        let loading = self.loading.running.load(Ordering::Acquire) > 0;
        if !loading || (self.outgoing.is_empty() && self.underlay.is_empty()) {
            return std::borrow::Cow::Borrowed(&self.instances);
        }
        let mut all = self.instances.clone();
        all.extend_from_slice(&self.outgoing);
        all.extend_from_slice(&self.underlay);
        std::borrow::Cow::Owned(all)
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.loading.stop.store(true, Ordering::Relaxed);
    }
}

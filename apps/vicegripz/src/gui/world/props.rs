//! The props of instance lists in the region view (`vg_content::instanced`):
//! drawn as a layer of their own beside the placements, one run per model
//! (one instanced draw per model and part), never picked or edited.

use vg_content::category::Category;
use vg_content::scene::Region;

use super::{Instance, key};

/// The region's props as instances, in the order of their models (the
/// order the view draws runs of one model in).
pub(super) fn instances(region: &Region) -> Vec<Instance> {
    let mut out: Vec<Instance> = region
        .props
        .iter()
        .filter_map(|&(slot, matrix, tint)| {
            let entry = region.models.get(slot as usize)?;
            Some(Instance { category: Category::Scattered as u8, tint, ..Instance::plain(key(entry), matrix, entry.low, entry.high) })
        })
        .collect();
    out.sort_by_key(|i| i.model);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::model::Root;
    use vg_content::world::ModelEntry;

    #[test]
    fn props_become_instances_of_their_models_grouped_by_model() {
        let entry = |item: u32| ModelEntry { name: item, item, root: Root::Drawable, at: 0, sphere: [0.0, 0.0, 0.0, 1.0], low: [-1.0; 3], high: [1.0; 3], archive: 0 };
        let m = |x: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let region = Region { models: vec![entry(2), entry(1)], props: vec![(0, m(1.0), 3), (1, m(2.0), 0), (0, m(3.0), 0)], ..Region::default() };
        let out = instances(&region);
        assert_eq!(out.len(), 3);
        assert!(out.windows(2).all(|w| w[0].model <= w[1].model));
        assert!(out.iter().all(|i| i.category == Category::Scattered as u8));
        assert_eq!(out.iter().find(|i| i.matrix[0][3] == 1.0).map(|i| i.tint), Some(3));
    }
}

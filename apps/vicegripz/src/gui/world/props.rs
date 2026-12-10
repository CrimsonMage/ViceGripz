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
        .filter_map(|prop| {
            let entry = region.models.get(prop.slot as usize)?;
            let plain = Instance::plain(key(entry), prop.matrix, entry.low, entry.high);
            Some(Instance { category: Category::Scattered as u8, tint: prop.tint, tint_colour: prop.colour, range: prop.range, ..plain })
        })
        .collect();
    out.sort_by_key(|i| i.model);
    out
}

/// Gives the props of the model `model` (`props` in the order of their
/// models) the box `tree`: an imposter's cards are culled by its tree's
/// box, not by its own model's (a stack of unit squares).
pub(super) fn give_box(props: &mut [Instance], model: u64, tree: [[f32; 3]; 2]) {
    let first = props.partition_point(|i| i.model < model);
    for instance in props[first..].iter_mut().take_while(|i| i.model == model) {
        [instance.low, instance.high] = tree;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::model::Root;
    use vg_content::world::ModelEntry;

    #[test]
    fn props_become_instances_of_their_models_grouped_by_model() {
        let entry = |item: u32| ModelEntry { name: item, item, root: Root::Drawable, at: 0, sphere: [0.0, 0.0, 0.0, 1.0], low: [-1.0; 3], high: [1.0; 3], archive: 0 };
        let prop = |slot: u32, x: f32, tint: u8, colour: [u8; 4]| {
            vg_content::scene::ListedProp { slot, matrix: [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], tint, colour, range: [0.0, 100.0] }
        };
        let region = Region { models: vec![entry(2), entry(1)], props: vec![prop(0, 1.0, 3, [0; 4]), prop(1, 2.0, 0, [1, 2, 3, 255]), prop(0, 3.0, 0, [0; 4])], ..Region::default() };
        let out = instances(&region);
        assert_eq!(out.len(), 3);
        assert!(out.windows(2).all(|w| w[0].model <= w[1].model));
        assert!(out.iter().all(|i| i.category == Category::Scattered as u8));
        assert_eq!(out.iter().find(|i| i.matrix[0][3] == 1.0).map(|i| i.tint), Some(3));
    }

    #[test]
    fn an_imposters_props_take_its_trees_box_and_no_others_do() {
        let m = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let mut props: Vec<Instance> = [1, 2, 2, 3].iter().map(|&k| Instance::plain(k, m, [-0.5; 3], [0.5; 3])).collect();
        give_box(&mut props, 2, [[-4.0, -4.0, 0.0], [4.0, 4.0, 12.0]]);
        let highs: Vec<f32> = props.iter().map(|i| i.high[2]).collect();
        assert_eq!(highs, [0.5, 12.0, 12.0, 0.5]);
    }
}

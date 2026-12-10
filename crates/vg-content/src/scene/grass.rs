//! The grass of a region (`crate::grass`): the instances of the grass
//! lists about the eye, each as a prop of its list's model drawn out to
//! its own distance, as the title's grass cull keeps them.

use std::collections::HashMap;

use super::{DISTANCE_SCALE, ListedProp, PROPS_MOST, Region};
use crate::grass::FADE_WIDTH;
use crate::world::World;

/// How far from the eye (seen from above) lists are looked for: past any
/// list's fade end scaled (200 m at most stated, 128 m kept) and its fade.
/// The few lists kilometres across reach it with their boxes anyway.
const LOOKED_FOR: f32 = 200.0;

/// Adds to `region` the grass about `eye` (seen from above): every list
/// whose box comes within its own fade end (scaled as the title scales
/// it, [`DISTANCE_SCALE`]) and the fade past it, each of its instances
/// out to its own end ([`crate::grass::Instance::end`]) and the fade,
/// until the region holds [`PROPS_MOST`] props. Their models join the
/// region's. Returns how many were added.
///
/// A list's instances are kept whole or not at all by its box alone
/// before; read here, the title's 222.6 million stored instances are
/// read a map at a time, those about the eye only.
pub fn add_grass(world: &World, region: &mut Region, eye: [f32; 3]) -> usize {
    let flat = [eye[0], eye[1]];
    let mut slots: HashMap<(u8, u32, u32), u32> = region.models.iter().enumerate().map(|(n, m)| ((m.archive, m.item, m.at), n as u32)).collect();
    let before = region.props.len();
    for store in &world.grass {
        let reach = |n: &u32| store.lists()[*n as usize].fade[1] * DISTANCE_SCALE + FADE_WIDTH;
        let wanted: Vec<u32> = store.near(flat, LOOKED_FOR).into_iter().filter(|n| store.lists()[*n as usize].distance_from(flat) <= reach(n)).collect();
        for (n, instances) in store.instances(&wanted) {
            let list = store.lists()[n as usize];
            let Some(entry) = world.model(list.archetype) else {
                continue;
            };
            let slot = *slots.entry((entry.archive, entry.item, entry.at)).or_insert_with(|| {
                region.models.push(*entry);
                region.models.len() as u32 - 1
            });
            region.props.extend(props_about(&list, &instances, slot, flat));
            if region.props.len() >= PROPS_MOST {
                region.props.truncate(PROPS_MOST);
                return region.props.len() - before;
            }
        }
    }
    region.props.len() - before
}

/// The instances of `list` (its model at `slot`) within their own reach of
/// `eye` (seen from above), as props drawn out to it.
fn props_about<'a>(list: &'a crate::grass::List, instances: &'a [crate::grass::Instance], slot: u32, eye: [f32; 2]) -> impl Iterator<Item = ListedProp> + 'a {
    instances.iter().enumerate().filter_map(move |(number, instance)| {
        let end = instance.end(list, number, DISTANCE_SCALE) + FADE_WIDTH;
        let at = instance.position(list);
        if (at[0] - eye[0]).hypot(at[1] - eye[1]) > end {
            return None;
        }
        let placed = instance.placed(list);
        let [red, green, blue] = placed.colour;
        Some(ListedProp { slot, matrix: placed.matrix, tint: 0, colour: [red, green, blue, 255], range: [0.0, end] })
    })
}

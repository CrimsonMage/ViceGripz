//! The rooms the region's indoor placements stand in, for the light that
//! comes into them (`gpu/scene.wgsl`'s portal light): each room's
//! openings onto the world (`vg_content::rooms::Layout::openings`) placed
//! by its interior's instance, and the area of its faces. A placement's
//! `Instance::room` numbers its room among them.

use std::collections::HashMap;

use vg_content::world::{Placement, World};

use crate::gui::gpu::RoomLight;
use crate::gui::view3d::Instance;

/// The share of a neighbouring room's window light that reaches through
/// the portal between the rooms.
const THROUGH: f32 = 0.3;
/// Rooms numbered at most (a placement's room is packed with its palette
/// row into one float for the GPU).
pub const MOST_ROOMS: usize = 60_000;

/// The light of room `room` of the interior placed by instance `inside`
/// (counted from 1), if the world knows its layout.
fn room_light(world: &World, inside: u32, room: u16) -> Option<RoomLight> {
    let instance = (inside as usize).checked_sub(1)?;
    let layout = world.layout(instance)?;
    let placed = world.index.instances.get(instance)?;
    let openings = layout
        .openings(room, THROUGH)
        .into_iter()
        .map(|(corners, weight)| (corners.map(|c| vg_content::rooms::world_of(placed, c)), weight))
        .collect();
    let scale = placed.scale[0].abs().max(placed.scale[1].abs()).max(1e-3);
    Some(RoomLight { openings, surface: layout.surface(room) * scale * scale })
}

/// Numbers the rooms of the indoor placements of `placed` (each with its
/// placement as `effective` gives it) and gives their light.
pub(super) fn assign(world: &World, placed: &mut [(Instance, u32)], effective: impl Fn(u32) -> Placement) -> Vec<RoomLight> {
    let mut numbers: HashMap<(u32, u16), u16> = HashMap::new();
    let mut rooms = Vec::new();
    for (instance, placement) in placed.iter_mut().filter(|(i, _)| i.indoors) {
        let p = effective(*placement);
        let key = (p.inside, p.room);
        let number = match numbers.get(&key) {
            Some(&n) => n,
            None if rooms.len() < MOST_ROOMS => {
                let Some(light) = room_light(world, p.inside, p.room) else {
                    continue;
                };
                rooms.push(light);
                let n = rooms.len() as u16;
                numbers.insert(key, n);
                n
            }
            None => continue,
        };
        instance.room = number;
    }
    rooms
}

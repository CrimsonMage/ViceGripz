//! The rooms the region's indoor placements stand in, for the light that
//! comes into them (`gpu/scene.wgsl`'s portal light): each room's
//! openings onto the world (`vg_content::rooms::Layout::openings`) placed
//! by its interior's instance, the area of its faces, and its gates (the
//! portals out of it and the room each leads to, by which the lights are
//! kept to the rooms they light: `point_lights`). A placement's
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

/// Which room of the view each interior room is (from 1), by its
/// interior instance (as `Placement::inside`) and its room.
pub type RoomNumbers = HashMap<(u32, u16), u16>;

/// The interior placed by instance `inside` (counted from 1) and its
/// layout, if the world knows it.
fn interior(world: &World, inside: u32) -> Option<(&Placement, &vg_content::rooms::Layout)> {
    let instance = (inside as usize).checked_sub(1)?;
    Some((world.index.instances.get(instance)?, world.layout(instance)?))
}

/// The light of room `room` of the interior placed by instance `inside`
/// (counted from 1), if the world knows its layout; its gates are added
/// once every room is numbered ([`add_gates`]).
fn room_light(world: &World, inside: u32, room: u16) -> Option<RoomLight> {
    let (placed, layout) = interior(world, inside)?;
    let openings = layout
        .openings(room, THROUGH)
        .into_iter()
        .map(|(corners, weight)| (corners.map(|c| vg_content::rooms::world_of(placed, c)), weight))
        .collect();
    let scale = placed.scale[0].abs().max(placed.scale[1].abs()).max(1e-3);
    Some(RoomLight { openings, surface: layout.surface(room) * scale * scale, gates: Vec::new(), space: space_of(placed, layout.rooms.get(usize::from(room))?) })
}

/// A room's box in the world: its middle and half axes.
fn space_of(placed: &Placement, room: &vg_content::rooms::Room) -> Option<([f32; 3], [[f32; 3]; 3])> {
    let middle: [f32; 3] = std::array::from_fn(|a| (room.low[a] + room.high[a]) * 0.5);
    let at = vg_content::rooms::world_of(placed, middle);
    let axes = std::array::from_fn(|a| {
        let mut end = middle;
        end[a] = room.high[a];
        let to = vg_content::rooms::world_of(placed, end);
        std::array::from_fn(|k| to[k] - at[k])
    });
    (0..3).all(|a| room.high[a] > room.low[a]).then_some((at, axes))
}

/// Numbers every room (but the outside) of the interior placed by
/// `inside`: a light in any of them is culled by its room, drawn or not.
fn number_interior(world: &World, inside: u32, numbers: &mut RoomNumbers, rooms: &mut Vec<RoomLight>) {
    let Some((_, layout)) = interior(world, inside) else {
        return;
    };
    for room in 1..layout.rooms.len().min(usize::from(u16::MAX)) as u16 {
        if rooms.len() >= MOST_ROOMS {
            return;
        }
        if let Some(light) = room_light(world, inside, room) {
            rooms.push(light);
            numbers.insert((inside, room), rooms.len() as u16);
        }
    }
}

/// Gives each numbered room its gates: the portals out of it, in the
/// world, each with the room on the other side (its number,
/// [`crate::gui::lamps::OUTSIDE`] or [`crate::gui::lamps::UNNUMBERED`]).
fn add_gates(world: &World, numbers: &RoomNumbers, rooms: &mut [RoomLight]) {
    for (&(inside, room), &number) in numbers {
        let Some((placed, layout)) = interior(world, inside) else {
            continue;
        };
        let here = u32::from(room);
        let gates = layout.portals.iter().filter(|p| (p.from == here) != (p.to == here)).filter(|p| vg_content::rooms::quad_area(&p.corners) > 1e-3).map(|p| {
            let other = if p.from == here { p.to } else { p.from };
            let code = match u16::try_from(other) {
                Ok(0) => crate::gui::lamps::OUTSIDE,
                Ok(o) => numbers.get(&(inside, o)).copied().unwrap_or(crate::gui::lamps::UNNUMBERED),
                Err(_) => crate::gui::lamps::UNNUMBERED,
            };
            (p.corners.map(|c| vg_content::rooms::world_of(placed, c)), code)
        });
        rooms[usize::from(number) - 1].gates = gates.collect();
    }
}

/// Numbers the rooms of the interiors the indoor placements of `placed`
/// stand in (each with its placement as `effective` gives it: every room
/// of such an interior, so that its lights are culled by room), gives
/// each placement its room, and gives the rooms' light and numbers.
pub(super) fn assign(world: &World, placed: &mut [(Instance, u32)], effective: impl Fn(u32) -> Placement) -> (Vec<RoomLight>, RoomNumbers) {
    let mut numbers = RoomNumbers::new();
    let mut tried = std::collections::HashSet::new();
    let mut rooms = Vec::new();
    for (instance, placement) in placed.iter_mut().filter(|(i, _)| i.indoors) {
        let p = effective(*placement);
        if tried.insert(p.inside) {
            number_interior(world, p.inside, &mut numbers, &mut rooms);
        }
        if let Some(&number) = numbers.get(&(p.inside, p.room)) {
            instance.room = number;
        }
    }
    add_gates(world, &numbers, &mut rooms);
    (rooms, numbers)
}

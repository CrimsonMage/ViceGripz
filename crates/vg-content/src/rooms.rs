//! The rooms and portals of an interior.
//!
//! An interior's definition (`CMloArchetypeDef`) has an array `rooms` of
//! `CMloRoomDef` and an array `portals` of `CMloPortalDef`, in place. A
//! room has a name, a box in the interior's space, a timecycle modifier
//! (and a second one), flags, a floor number, how many portals it has,
//! and `attachedObjects`: the places in the interior's `entities` array
//! of the entities that stand in it. A portal joins two rooms by their
//! numbers (`roomFrom`, `roomTo`) through a quad (`corners`, in the
//! interior's space), with flags and an opacity. The first room is the
//! outside ("limbo", by the name its predecessors give it): a portal to
//! it opens onto the world. An optional set's entities say their rooms
//! in the set's `locations`, one per entity.
//!
//! The members are found by their names in the directory's description,
//! the names the title's predecessors give them.

use crate::schema::{self, Element, Struct, kind};

/// A 32-bit signed integer member.
const I32: u8 = 0x14;

/// A room of an interior.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Room {
    /// The hash of its name.
    pub name: u32,
    /// Its box, in the interior's space.
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// Its flags as stored.
    pub flags: u32,
    pub floor: i32,
    /// The hashes of the names of its timecycle modifier and of the
    /// second one, blended by `blend`; 0 for none.
    pub timecycle: u32,
    pub timecycle2: u32,
    pub blend: f32,
    /// How many portals it says it has, and how deep the outside is seen
    /// through them (`exteriorVisibiltyDepth`).
    pub portals: u32,
    pub exterior_depth: i32,
}

/// A portal between two rooms.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Portal {
    /// The numbers of the rooms it joins.
    pub from: u32,
    pub to: u32,
    pub flags: u32,
    /// Its opacity and its mirror priority as stored; the share of sound
    /// it lets through (`audioOcclusion`).
    pub opacity: u32,
    pub mirror_priority: u32,
    pub audio: u32,
    /// Its corners in the interior's space, in their order.
    pub corners: [[f32; 3]; 4],
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn vec3_at(bytes: &[u8], at: usize) -> Option<[f32; 3]> {
    Some([f32_at(bytes, at)?, f32_at(bytes, at + 4)?, f32_at(bytes, at + 8)?])
}

/// The 32-bit words of the array at `at` (of numbers).
pub(crate) fn words(system: &[u8], at: usize) -> Vec<u32> {
    let Some((_, start, count)) = schema::array_at(system, at) else {
        return Vec::new();
    };
    (0..count).map_while(|n| u32_at(system, start + 4 * n)).collect()
}

/// The structs in place of the array member `name` of `owner` at `at`,
/// and their type.
fn in_place<'a>(system: &[u8], structs: &'a [Struct], owner: &Struct, at: usize, name: &str) -> Option<(&'a Struct, Vec<usize>)> {
    let (offset, element) = owner.array(name)?;
    let Element::Struct(of) = element else {
        return None;
    };
    let of = structs.iter().find(|s| s.name == of)?;
    let found = schema::elements(system, at + offset, false, element, of.size as usize);
    Some((of, found.into_iter().map(|(_, at)| at).collect()))
}

/// What the definition at `at` (of type `definition`) says of its rooms
/// and portals: the rooms, the portals, and per room the places in the
/// definition's `entities` array of the entities that stand in it.
pub fn read(system: &[u8], structs: &[Struct], definition: &Struct, at: usize) -> (Vec<Room>, Vec<Portal>, Vec<Vec<u32>>) {
    let mut rooms = Vec::new();
    let mut attached = Vec::new();
    if let Some((room, places)) = in_place(system, structs, definition, at, "rooms") {
        let word = |at: usize, name: &str, k: u8| room.offset(name, k).and_then(|o| u32_at(system, at + o)).unwrap_or(0);
        let point = |at: usize, name: &str| room.offset(name, kind::VEC3_PADDED).or(room.offset(name, kind::VEC3)).and_then(|o| vec3_at(system, at + o)).unwrap_or_default();
        let objects = room.offset("attachedObjects", kind::ARRAY);
        for r in places {
            rooms.push(Room {
                name: word(r, "name", kind::NAME),
                low: point(r, "bbMin"),
                high: point(r, "bbMax"),
                flags: word(r, "flags", kind::U32),
                floor: word(r, "floorId", I32) as i32,
                timecycle: word(r, "timecycleName", kind::NAME),
                timecycle2: word(r, "secondaryTimecycleName", kind::NAME),
                blend: room.offset("blend", kind::F32).and_then(|o| f32_at(system, r + o)).unwrap_or(0.0),
                portals: word(r, "portalCount", kind::U32),
                exterior_depth: word(r, "exteriorVisibiltyDepth", I32) as i32,
            });
            attached.push(objects.map_or_else(Vec::new, |o| words(system, r + o)));
        }
    }
    let mut portals = Vec::new();
    if let Some((portal, places)) = in_place(system, structs, definition, at, "portals") {
        let word = |at: usize, name: &str| portal.offset(name, kind::U32).and_then(|o| u32_at(system, at + o)).unwrap_or(0);
        let corners = portal.offset("corners", kind::ARRAY);
        for p in places {
            let mut quad = [[0.0; 3]; 4];
            if let Some((_, start, count)) = corners.and_then(|o| schema::array_at(system, p + o)) {
                for (n, corner) in quad.iter_mut().enumerate().take(count) {
                    *corner = vec3_at(system, start + 16 * n).unwrap_or_default();
                }
            }
            portals.push(Portal {
                from: word(p, "roomFrom"),
                to: word(p, "roomTo"),
                flags: word(p, "flags"),
                opacity: word(p, "opacity"),
                mirror_priority: word(p, "mirrorPriority"),
                audio: word(p, "audioOcclusion"),
                corners: quad,
            });
        }
    }
    (rooms, portals, attached)
}

/// An interior's rooms and portals, and its box.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub rooms: Vec<Room>,
    pub portals: Vec<Portal>,
}

/// The layouts of the interiors placed, by the interiors' names.
pub type Layouts = std::collections::HashMap<u32, std::sync::Arc<Layout>>;

impl Layout {
    pub fn of(interior: &crate::interior::Interior) -> Layout {
        Layout { low: interior.low, high: interior.high, rooms: interior.rooms.clone(), portals: interior.portals.clone() }
    }

    /// The room (other than the outside) whose box holds `local` (a point
    /// in the interior's space); of several, the smallest.
    /// The openings of room `room` onto the world, for the light that
    /// comes in: the corners of its portals to the outside (room 0) and of
    /// those to rooms with their own portals to the outside, the latter
    /// with a share of `through` (the light of a neighbouring room's
    /// window reaches this one through the door between them, weakened).
    /// Each opening is its corners in the interior's space and its weight.
    pub fn openings(&self, room: u16, through: f32) -> Vec<([[f32; 3]; 4], f32)> {
        let room = u32::from(room);
        let other = |p: &Portal| if p.from == room { Some(p.to) } else if p.to == room { Some(p.from) } else { None };
        let to_outside = |r: u32| self.portals.iter().filter(move |p| (p.from == r && p.to == 0) || (p.to == r && p.from == 0));
        let mut out: Vec<([[f32; 3]; 4], f32)> = to_outside(room).map(|p| (p.corners, 1.0)).collect();
        for neighbour in self.portals.iter().filter_map(other).filter(|&r| r != 0) {
            out.extend(to_outside(neighbour).map(|p| (p.corners, through)));
        }
        out.retain(|(corners, _)| quad_area(corners) > 1e-3);
        out
    }

    /// The area of room `room`'s box's faces (square metres): what the light
    /// that comes in is spread over.
    pub fn surface(&self, room: u16) -> f32 {
        let Some(r) = self.rooms.get(usize::from(room)) else {
            return 0.0;
        };
        let [x, y, z] = std::array::from_fn(|a| (r.high[a] - r.low[a]).max(0.0));
        2.0 * (x * y + y * z + z * x)
    }

    pub fn room_at(&self, local: [f32; 3]) -> Option<u16> {
        let inside = |r: &Room| (0..3).all(|a| (r.low[a]..=r.high[a]).contains(&local[a]));
        let volume = |r: &Room| (0..3).map(|a| (r.high[a] - r.low[a]).max(0.0)).product::<f32>();
        self.rooms.iter().enumerate().skip(1).filter(|(_, r)| inside(r)).min_by(|a, b| volume(a.1).total_cmp(&volume(b.1))).map(|(n, _)| n as u16)
    }
}

/// The area of a quad of four corners in order.
pub fn quad_area(c: &[[f32; 3]; 4]) -> f32 {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let (d1, d2) = (sub(c[2], c[0]), sub(c[3], c[1]));
    let cross = [d1[1] * d2[2] - d1[2] * d2[1], d1[2] * d2[0] - d1[0] * d2[2], d1[0] * d2[1] - d1[1] * d2[0]];
    0.5 * (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt()
}

/// Where a point of the world stands in an interior placed by an
/// instance: in its own space (the inverse of `interior::place`).
pub fn local(instance: &crate::world::Placement, point: [f32; 3]) -> [f32; 3] {
    let q = instance.rotation;
    let d: [f32; 3] = std::array::from_fn(|i| point[i] - instance.position[i]);
    // R(conjugate q) d.
    let u = [-q[0], -q[1], -q[2]];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, d);
    let tt = cross(u, t);
    let p: [f32; 3] = std::array::from_fn(|i| d[i] + 2.0 * q[3] * t[i] + 2.0 * tt[i]);
    let s = instance.scale;
    let div = |v: f32, by: f32| if by.abs() > 1e-6 { v / by } else { v };
    [div(p[0], s[0]), div(p[1], s[0]), div(p[2], s[1])]
}

/// Where a point of an interior's own space stands in the world, placed
/// by an instance (as `interior::place` places an entity).
pub fn world_of(instance: &crate::world::Placement, local: [f32; 3]) -> [f32; 3] {
    let q = instance.rotation;
    let s = instance.scale;
    let p = [local[0] * s[0], local[1] * s[0], local[2] * s[1]];
    let u = [q[0], q[1], q[2]];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, p);
    let tt = cross(u, t);
    std::array::from_fn(|i| instance.position[i] + p[i] + 2.0 * q[3] * t[i] + 2.0 * tt[i])
}

/// The room a point of the world stands in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoomAt {
    /// The instance's number in the world's instances (an entity placed
    /// through it has `inside` one more).
    pub instance: usize,
    /// The room's number among its interior's rooms (never the outside).
    pub room: u16,
    pub flags: u32,
    /// The hash of the name of its timecycle modifier; 0 for none.
    pub timecycle: u32,
}

impl crate::world::World {
    /// The room of a placed interior that `point` stands in, if any (of
    /// several, the first instance's).
    pub fn room_at(&self, point: [f32; 3]) -> Option<RoomAt> {
        self.index.instances.iter().enumerate().find_map(|(n, instance)| {
            let layout = self.index.layouts.get(&instance.model)?;
            let reach = (0..3).map(|a| (layout.high[a] - layout.low[a]).powi(2)).sum::<f32>().sqrt() * instance.scale[0].abs().max(instance.scale[1].abs()).max(1.0);
            let near = (0..3).map(|a| (point[a] - instance.position[a]).powi(2)).sum::<f32>().sqrt() <= reach + 1.0;
            let room = near.then(|| layout.room_at(local(instance, point))).flatten()?;
            let r = &layout.rooms[usize::from(room)];
            Some(RoomAt { instance: n, room, flags: r.flags, timecycle: r.timecycle })
        })
    }

    /// The layout of the interior the instance numbered `instance` places.
    pub fn layout(&self, instance: usize) -> Option<&Layout> {
        self.index.layouts.get(&self.index.instances.get(instance)?.model).map(|l| &**l)
    }
}

/// A rectangle of the screen, in its coordinates from -1 to 1 (x from
/// the left, y from the bottom): its lowest x and y, its highest.
pub type Rect = [f32; 4];

/// Rooms seen through portals at most deep, and times a room is entered.
const DEPTH: usize = 12;
const ENTERED: usize = 4;

/// Which rooms of `layout` are seen from the room `start` (the outside
/// for 0): a room is seen through a portal of a room seen whose quad,
/// brought to the screen by `project` (a point of the interior's space
/// to the screen's coordinates; `None` behind the eye), falls in the
/// part of the screen that room is seen through. A quad partly behind
/// the eye is taken as filling that part (the eye stands in it); one
/// wholly behind is not looked through. The outside, room 0, stands for
/// the world about the interior.
pub fn visible(layout: &Layout, start: u16, project: &dyn Fn([f32; 3]) -> Option<[f32; 2]>) -> Vec<bool> {
    seen_from(layout, start, project).rooms
}

/// What the eye sees of an interior from one of its rooms.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Seen {
    /// Per room, whether it is seen ([`visible`]).
    pub rooms: Vec<bool>,
    /// From a room (not the outside): the part of the screen the outside
    /// is seen through, the smallest rectangle about every portal to it
    /// seen (`None` where it is not seen). From the outside: the whole
    /// screen.
    pub outside: Option<Rect>,
}

/// As [`visible`], with the part of the screen the outside is seen
/// through: as the title draws the world about an interior from inside
/// it only through the portals to the outside, so that what the
/// buildings about the rooms hold for being seen from outside (their own
/// copies of the rooms behind their windows) is not drawn over them.
pub fn seen_from(layout: &Layout, start: u16, project: &dyn Fn([f32; 3]) -> Option<[f32; 2]>) -> Seen {
    let whole: Rect = [-1.0, -1.0, 1.0, 1.0];
    let mut seen = vec![false; layout.rooms.len().max(1)];
    let mut entered = vec![0usize; seen.len()];
    let Some(first) = seen.get_mut(usize::from(start)) else {
        return Seen { rooms: seen, outside: None };
    };
    *first = true;
    let mut outside: Option<Rect> = (start == 0).then_some(whole);
    let mut queue: Vec<(u16, Rect, usize)> = vec![(start, whole, 0)];
    while let Some((room, clip, depth)) = queue.pop() {
        if depth >= DEPTH {
            continue;
        }
        for portal in &layout.portals {
            let other = match (portal.from == u32::from(room), portal.to == u32::from(room)) {
                (true, false) => portal.to,
                (false, true) => portal.from,
                _ => continue,
            };
            let Some(slot) = usize::try_from(other).ok().filter(|&o| o < seen.len()) else {
                continue;
            };
            let Some(rect) = portal_rect(portal, clip, project).filter(|_| entered[slot] < ENTERED) else {
                continue;
            };
            seen[slot] = true;
            entered[slot] += 1;
            if slot == 0 && start != 0 {
                outside = Some(outside.map_or(rect, |o| [o[0].min(rect[0]), o[1].min(rect[1]), o[2].max(rect[2]), o[3].max(rect[3])]));
            }
            queue.push((other as u16, rect, depth + 1));
        }
    }
    Seen { rooms: seen, outside }
}

/// The part of `clip` a portal is seen through, if any.
fn portal_rect(portal: &Portal, clip: Rect, project: &dyn Fn([f32; 3]) -> Option<[f32; 2]>) -> Option<Rect> {
    let corners: Vec<Option<[f32; 2]>> = portal.corners.iter().map(|&c| project(c)).collect();
    if corners.iter().all(Option::is_none) {
        return None;
    }
    let rect = if corners.iter().any(Option::is_none) {
        clip
    } else {
        let xs = corners.iter().flatten().map(|c| c[0]);
        let ys = corners.iter().flatten().map(|c| c[1]);
        let (x0, x1) = (xs.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max));
        let (y0, y1) = (ys.clone().fold(f32::MAX, f32::min), ys.fold(f32::MIN, f32::max));
        [x0.max(clip[0]), y0.max(clip[1]), x1.min(clip[2]), y1.min(clip[3])]
    };
    (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_opens_onto_the_world_through_its_portals_and_its_neighbours() {
        let window = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
        let door = [[5.0, 0.0, 0.0], [6.0, 0.0, 0.0], [6.0, 0.0, 2.0], [5.0, 0.0, 2.0]];
        let flat = [[1.0, 1.0, 1.0]; 4];
        let portal = |from: u32, to: u32, corners: [[f32; 3]; 4]| Portal { from, to, corners, ..Portal::default() };
        let room = |high: [f32; 3]| Room { high, ..Room::default() };
        let layout = Layout {
            low: [0.0; 3],
            high: [10.0; 3],
            rooms: vec![Room::default(), room([4.0, 3.0, 2.5]), room([2.0, 2.0, 2.0]), room([1.0; 3])],
            // Room 1 has a window; room 2 a door into room 1; room 3 a
            // portal of no area.
            portals: vec![portal(1, 0, window), portal(2, 1, door), portal(0, 3, flat)],
        };
        assert_eq!(layout.openings(1, 0.3), vec![(window, 1.0)]);
        assert_eq!(layout.openings(2, 0.3), vec![(window, 0.3)]);
        assert!(layout.openings(3, 0.3).is_empty());
        assert!((quad_area(&window) - 2.0).abs() < 1e-5);
        assert!((layout.surface(1) - 2.0 * (12.0 + 7.5 + 10.0)).abs() < 1e-4);
        assert_eq!(layout.surface(9), 0.0);
    }
    use crate::world::Placement;

    fn at(position: [f32; 3], rotation: [f32; 4]) -> Placement {
        Placement {
            position,
            rotation,
            scale: [1.0, 1.0],
            model: 1,
            flags: 0,
            distance: 0.0,
            level: 0,
            item: 0,
            ordinal: 0,
            children: 0,
            child_distance: 0.0,
            parent: -1,
            archive: 0,
            inside: 0,
            marks: 0,
            tint: 0,
            set: 0,
            room: 0,
        }
    }

    #[test]
    fn a_point_placed_through_an_instance_comes_back_to_its_local_place() {
        let q = [0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];
        let instance = at([100.0, 50.0, 10.0], q);
        let entity = at([3.0, -2.0, 1.5], [0.0, 0.0, 0.0, 1.0]);
        let placed = crate::interior::place(&instance, &entity);
        let back = local(&instance, placed.position);
        let there = world_of(&instance, entity.position);
        for a in 0..3 {
            assert!((there[a] - placed.position[a]).abs() < 1e-4, "{there:?}");
        }
        for a in 0..3 {
            assert!((back[a] - entity.position[a]).abs() < 1e-4, "{back:?}");
        }
    }

    #[test]
    fn the_room_of_a_point_is_the_smallest_box_that_holds_it_and_never_the_outside() {
        let room = |low: [f32; 3], high: [f32; 3]| Room { low, high, ..Room::default() };
        let layout = Layout { rooms: vec![room([-99.0; 3], [99.0; 3]), room([0.0; 3], [10.0; 3]), room([2.0; 3], [4.0; 3])], ..Layout::default() };
        assert_eq!(layout.room_at([3.0; 3]), Some(2));
        assert_eq!(layout.room_at([8.0; 3]), Some(1));
        assert_eq!(layout.room_at([50.0; 3]), None);
    }

    /// Three rooms in a row along x (0 to 10, 10 to 20, 20 to 30), the
    /// outside before the first; portals across the walls at x 0, 10, 20.
    fn hall() -> Layout {
        let wall = |x: f32, from: u32, to: u32| Portal { from, to, corners: [[x, -1.0, 0.0], [x, 1.0, 0.0], [x, 1.0, 2.0], [x, -1.0, 2.0]], ..Portal::default() };
        let room = |x: f32| Room { low: [x, -5.0, 0.0], high: [x + 10.0, 5.0, 3.0], ..Room::default() };
        Layout { rooms: vec![Room::default(), room(0.0), room(10.0), room(20.0)], portals: vec![wall(0.0, 0, 1), wall(10.0, 1, 2), wall(20.0, 2, 3)], ..Layout::default() }
    }

    /// The eye at `eye` looking along +x or -x: y right, z up.
    fn looking(eye: [f32; 3], along: f32) -> impl Fn([f32; 3]) -> Option<[f32; 2]> {
        move |p: [f32; 3]| {
            let depth = (p[0] - eye[0]) * along;
            (depth > 0.1).then(|| [(p[1] - eye[1]) * along / depth, (p[2] - eye[2]) / depth])
        }
    }

    #[test]
    fn rooms_are_seen_through_portals_in_view_and_not_behind_the_eye() {
        let layout = hall();
        // In the middle room looking down the hall to +x: the last room,
        // not the first behind the eye nor the outside beyond it.
        assert_eq!(visible(&layout, 2, &looking([15.0, 0.0, 1.0], 1.0)), [false, false, true, true]);
        // Looking back to -x: the first room and the outside through it.
        assert_eq!(visible(&layout, 2, &looking([15.0, 0.0, 1.0], -1.0)), [true, true, true, false]);
        // From the outside looking in, the whole row through the door.
        assert_eq!(visible(&layout, 0, &looking([-5.0, 0.0, 1.0], 1.0)), [true, true, true, true]);
    }

    #[test]
    fn a_portal_out_of_the_part_of_the_screen_looked_through_hides_its_room() {
        let mut layout = hall();
        // The second wall's portal moved far to the side: seen from the
        // first room's door it lies outside the door's part of the screen.
        layout.portals[1].corners = [[10.0, 4.0, 0.0], [10.0, 4.9, 0.0], [10.0, 4.9, 0.5], [10.0, 4.0, 0.5]];
        assert_eq!(visible(&layout, 0, &looking([-20.0, 0.0, 1.0], 1.0)), [true, true, false, false]);
    }

    #[test]
    fn from_a_room_the_outside_is_seen_only_through_its_portals() {
        let layout = hall();
        // In the middle room looking back to -x: the outside through the
        // first wall's portal (x 0, 15 away; y -1..1, z 0..2 about the
        // eye at height 1), cut to the second wall's.
        let seen = seen_from(&layout, 2, &looking([15.0, 0.0, 1.0], -1.0));
        let outside = seen.outside.expect("the outside is seen");
        let expected = [-1.0 / 15.0, -1.0 / 15.0, 1.0 / 15.0, 1.0 / 15.0];
        for (got, want) in outside.iter().zip(expected) {
            assert!((got - want).abs() < 1e-5, "{outside:?}");
        }
        // Looking down the hall the outside is not seen; from the outside
        // it is the whole screen.
        assert_eq!(seen_from(&layout, 2, &looking([15.0, 0.0, 1.0], 1.0)).outside, None);
        assert_eq!(seen_from(&layout, 0, &looking([-5.0, 0.0, 1.0], 1.0)).outside, Some([-1.0, -1.0, 1.0, 1.0]));
    }
}

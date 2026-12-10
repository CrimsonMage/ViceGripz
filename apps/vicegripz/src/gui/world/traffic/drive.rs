//! Cars that follow the title's road paths (`vg_content::roads`): each
//! drives a link from one node to the next at the speed limit, keeps its
//! distance to the car ahead, and at the link's end takes a link on that
//! leads along a lane (not back where it came from, unless the road ends
//! there). Cars drive on the right of a two-way link. Nothing here knows
//! the window: the World view moves the cars by the physics' fixed steps,
//! so a frozen world holds them.
//!
//! The roads, lanes and speed limits are the title's; how the cars gain
//! and lose speed and the gaps they keep are UNTRACED stand-ins (the
//! title's traffic code is not among the data): the constants below.

use vg_content::roads::{Link, Roads, Way};

/// How fast a car gains speed and loses it (metres a second each second;
/// UNTRACED).
const ACCELERATION: f32 = 2.5;
const BRAKING: f32 = 7.0;
/// The gap kept to the car ahead: this much standing, plus this many
/// seconds of the speed (UNTRACED).
const STANDING_GAP: f32 = 3.0;
const HEADWAY: f32 = 1.4;
/// The speed of a node whose limit reads 0 (30 miles an hour; UNTRACED).
const DEFAULT_SPEED: f32 = 13.41;

/// A car on the roads.
#[derive(Debug, Clone, PartialEq)]
pub struct Car {
    /// Which of the traffic's vehicle models it is.
    pub model: usize,
    /// Its length (metres), for the gaps.
    pub length: f32,
    /// The node it left and the link it drives (an index in
    /// [`Roads::links`]).
    pub from: u32,
    pub link: u32,
    /// Metres driven along the link.
    pub along: f32,
    /// Metres a second.
    pub speed: f32,
    /// Picks its turns.
    pub seed: u32,
    /// Its start's number (its turns' first seed), which picks its paint
    /// (`paint::Paints::tint_of`).
    pub spawn: u32,
}

/// Where a car stands: its place on the road and the way it faces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stand {
    pub position: [f32; 3],
    /// A unit vector along its way (with the road's slope).
    pub forward: [f32; 3],
}

/// The node a link leads to.
fn target(roads: &Roads, link: u32) -> Option<u32> {
    roads.links.get(link as usize).map(|l| l.to).filter(|&t| t != Link::NOWHERE)
}

/// A link's ends and their distance.
fn ends(roads: &Roads, from: u32, link: u32) -> Option<([f32; 3], [f32; 3], f32)> {
    let a = roads.nodes.get(from as usize)?.position;
    let b = roads.nodes.get(target(roads, link)? as usize)?.position;
    let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
    Some((a, b, length.max(0.1)))
}

/// Whether a car may drive the link (from node `from`): a lane leads
/// along it to a road node that is read.
fn drivable(roads: &Roads, link: u32) -> bool {
    let Some(l) = roads.links.get(link as usize) else {
        return false;
    };
    l.along > 0 && target(roads, link).and_then(|t| roads.nodes.get(t as usize)).is_some_and(|n| n.way() == Way::Road)
}

/// The links a car may take on from node `node`, having come from
/// `came`: the drivable ones that do not lead back, or back where the
/// road ends.
pub fn onward(roads: &Roads, node: u32, came: u32) -> Vec<u32> {
    let Some(n) = roads.nodes.get(node as usize) else {
        return Vec::new();
    };
    let links: Vec<u32> = (n.first..n.first + u32::from(n.count)).filter(|&l| drivable(roads, l)).collect();
    let ahead: Vec<u32> = links.iter().copied().filter(|&l| target(roads, l) != Some(came)).collect();
    if ahead.is_empty() { links } else { ahead }
}

/// A small mixing of two numbers, for the cars' choices.
pub fn mix(a: u32, b: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9e37_79b9) ^ b.wrapping_add(0x7f4a_7c15).rotate_left(13);
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^ (h >> 13)
}

/// Where `car` stands: on its link, moved right of the middle by half a
/// lane where the link is two-way.
pub fn stand(roads: &Roads, car: &Car) -> Option<Stand> {
    let (a, b, length) = ends(roads, car.from, car.link)?;
    let t = (car.along / length).clamp(0.0, 1.0);
    let forward = [(b[0] - a[0]) / length, (b[1] - a[1]) / length, (b[2] - a[2]) / length];
    let link = &roads.links[car.link as usize];
    let offset = if link.against > 0 { link.width.max(2.5) * 0.5 } else { 0.0 };
    let flat = (forward[0].powi(2) + forward[1].powi(2)).sqrt().max(1e-4);
    let right = [forward[1] / flat, -forward[0] / flat];
    let p = |k: usize| a[k] + (b[k] - a[k]) * t;
    Some(Stand { position: [p(0) + right[0] * offset, p(1) + right[1] * offset, p(2)], forward })
}

/// The speed limit where `car` drives.
fn limit(roads: &Roads, car: &Car) -> f32 {
    let speed = roads.nodes.get(car.from as usize).map_or(0.0, |n| n.speed);
    if speed > 0.5 { speed } else { DEFAULT_SPEED }
}

/// The free road ahead of car `k`: the distance to the back of the
/// nearest car ahead on its link, or on a link leaving its link's end;
/// `None` if none is near.
fn gap_ahead(roads: &Roads, cars: &[Car], k: usize) -> Option<f32> {
    let me = &cars[k];
    let (_, _, length) = ends(roads, me.from, me.link)?;
    let end = target(roads, me.link)?;
    let mut best: Option<f32> = None;
    for (j, other) in cars.iter().enumerate() {
        let gap = if j == k {
            continue;
        } else if other.link == me.link && other.along > me.along {
            other.along - me.along
        } else if other.from == end {
            length - me.along + other.along
        } else {
            continue;
        };
        let gap = gap - (me.length + other.length) * 0.5;
        best = Some(best.map_or(gap, |b: f32| b.min(gap)));
    }
    best
}

/// The speed car `k` wants: the limit, less where the car ahead is near.
fn wanted_speed(roads: &Roads, cars: &[Car], k: usize) -> f32 {
    let free = limit(roads, &cars[k]);
    match gap_ahead(roads, cars, k) {
        Some(gap) => free.min(((gap - STANDING_GAP) / HEADWAY).max(0.0)),
        None => free,
    }
}

/// Moves every car on by `dt` seconds.
pub fn step(roads: &Roads, cars: &mut [Car], dt: f32) {
    let wanted: Vec<f32> = (0..cars.len()).map(|k| wanted_speed(roads, cars, k)).collect();
    for (car, want) in cars.iter_mut().zip(wanted) {
        car.speed = if want > car.speed { (car.speed + ACCELERATION * dt).min(want) } else { (car.speed - BRAKING * dt).max(want) };
        car.along += car.speed * dt;
        advance(roads, car);
    }
}

/// Takes `car` onto the next link while it is past its link's end; it
/// stops at a road's end with no way on.
fn advance(roads: &Roads, car: &mut Car) {
    for _ in 0..8 {
        let Some((_, _, length)) = ends(roads, car.from, car.link) else {
            car.speed = 0.0;
            return;
        };
        if car.along < length {
            return;
        }
        let Some(node) = target(roads, car.link) else {
            return;
        };
        let next = onward(roads, node, car.from);
        if next.is_empty() {
            (car.along, car.speed) = (length, 0.0);
            return;
        }
        car.seed = mix(car.seed, node);
        car.along -= length;
        car.from = node;
        car.link = next[car.seed as usize % next.len()];
    }
}

/// Up to `count` places to start cars within `radius` of `centre`: road
/// nodes with a drivable link, at least `spacing` metres apart, spread by
/// `seed`. Each is (node, link).
pub fn starts(roads: &Roads, centre: [f32; 2], radius: f32, count: usize, spacing: f32, seed: u32) -> Vec<(u32, u32)> {
    let mut candidates: Vec<u32> = roads.within(centre, radius).into_iter().filter(|&n| roads.nodes[n as usize].way() == Way::Road).collect();
    candidates.sort_by_key(|&n| mix(seed, n));
    let mut out: Vec<(u32, u32)> = Vec::new();
    for n in candidates {
        if out.len() >= count {
            break;
        }
        let p = roads.nodes[n as usize].position;
        let near = |m: &(u32, u32)| {
            let q = roads.nodes[m.0 as usize].position;
            (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) < spacing * spacing
        };
        if out.iter().any(near) {
            continue;
        }
        if let Some(&link) = onward(roads, n, Link::NOWHERE).first() {
            out.push((n, link));
        }
    }
    out
}

#[cfg(test)]
mod tests;

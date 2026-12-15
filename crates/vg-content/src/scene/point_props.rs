//! The props scenario points stand with (`crate::scenario_info::PointProp`):
//! the pickups, litter, cards, hoses and things carried that a scenario
//! type lists for each of its points, placed at the points about the eye.
//! Without them such a point showed only its marker.

use std::collections::HashMap;

use super::Region;
use crate::marks::Point;
use crate::names::Names;
use crate::scenario_info::PointProp;
use crate::world::World;

/// A scenario point's prop in a region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedPointProp {
    /// Its model's number in [`Region::models`].
    pub slot: u32,
    pub matrix: [[f32; 4]; 3],
    /// The point's number in the world's points.
    pub point: u32,
}

/// Adds to `region` the props of the scenario points within `range` of
/// `centre` (seen from above) whose types list props (`names`), each
/// posed by [`pose`]. Their models join the region's. A prop whose
/// model no image names is left out. Returns how many were added.
pub fn add_point_props(world: &World, names: &Names, region: &mut Region, centre: [f32; 2], range: f32) -> usize {
    if names.point_props.is_empty() {
        return 0;
    }
    let mut slots: HashMap<(u8, u32, u32), u32> = region.models.iter().enumerate().map(|(n, m)| ((m.archive, m.item, m.at), n as u32)).collect();
    let before = region.point_props.len();
    let near = |p: &Point| (p.position[0] - centre[0]).hypot(p.position[1] - centre[1]) <= range;
    for (number, point) in world.index.points.iter().enumerate().filter(|(_, p)| near(p)) {
        for prop in names.props_of(point.scenario) {
            let Some(entry) = world.model(prop.model) else {
                continue;
            };
            let slot = *slots.entry((entry.archive, entry.item, entry.at)).or_insert_with(|| {
                region.models.push(*entry);
                region.models.len() as u32 - 1
            });
            region.point_props.push(PlacedPointProp { slot, matrix: pose(point, prop), point: number as u32 });
        }
    }
    region.point_props.len() - before
}

/// Where a prop stands at its point: its offset turned by the point's
/// heading from the point, and turned by the heading and then its own
/// rotation (degrees about z, y and x, in that order).
///
/// INFERRED from the records' values (the evaluator's interactables
/// note, 2a), not read in the title's code yet: the collectibles' records
/// have no offset and sit on their points; a grill's food and a coolbox
/// sit about 0.6 m in front at table height.
pub fn pose(point: &Point, prop: &PointProp) -> [[f32; 4]; 3] {
    let heading = rotation_z(point.heading);
    let [x, y, z] = prop.rotation.map(f32::to_radians);
    let own = product(&product(&rotation_z(z), &rotation_y(y)), &rotation_x(x));
    let turn = product(&heading, &own);
    let shift = std::array::from_fn::<f32, 3, _>(|row| (0..3).map(|k| heading[row][k] * prop.offset[k]).sum::<f32>());
    std::array::from_fn(|row| [turn[row][0], turn[row][1], turn[row][2], point.position[row] + shift[row]])
}

type Turn = [[f32; 3]; 3];

fn rotation_z(angle: f32) -> Turn {
    let (s, c) = angle.sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

fn rotation_y(angle: f32) -> Turn {
    let (s, c) = angle.sin_cos();
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn rotation_x(angle: f32) -> Turn {
    let (s, c) = angle.sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

fn product(a: &Turn, b: &Turn) -> Turn {
    std::array::from_fn(|row| std::array::from_fn(|col| (0..3).map(|k| a[row][k] * b[k][col]).sum()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(heading: f32) -> Point {
        Point { position: [10.0, 20.0, 1.0], heading, scenario: 7, hours: 0, item: 0, archive: 0 }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn a_prop_with_no_offset_sits_on_its_point_turned_with_it() {
        let m = pose(&point(0.5), &PointProp { model: 1, ..PointProp::default() });
        assert_eq!([m[0][3], m[1][3], m[2][3]], [10.0, 20.0, 1.0]);
        assert!(close(m[0][0], 0.5f32.cos()) && close(m[1][0], 0.5f32.sin()));
    }

    #[test]
    fn the_offset_turns_with_the_point_heading() {
        // Heading a quarter turn: the prop's 0.6 m ahead (+y) is -x.
        let prop = PointProp { model: 1, offset: [0.0, 0.6, 0.9], rotation: [0.0, 0.0, 90.0], ..PointProp::default() };
        let m = pose(&point(std::f32::consts::FRAC_PI_2), &prop);
        assert!(close(m[0][3], 9.4) && close(m[1][3], 20.0) && close(m[2][3], 1.9));
        // Turned a half turn in all: its x axis points along -x.
        assert!(close(m[0][0], -1.0) && close(m[1][0], 0.0));
    }
}

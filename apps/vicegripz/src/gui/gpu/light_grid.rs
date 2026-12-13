//! Which of a frame's lights reach which part of the view: the view cut
//! into tiles across (`TILES_X` by `TILES_Y`) and slices along its depth
//! (`SLICES`, the first to `NEAR_SLICE` metres, the others growing
//! evenly in the logarithm of the depth to `FAR_SLICE`), each cell
//! listing the lights whose reach meets it, so that a surface is lit by
//! the lights about it however many the view holds (`point_lights` of
//! `scene.wgsl` reads the cell it is in).
//!
//! The grid as the GPU takes it (`light_grid` of the shader): per cell
//! the first of its lights in the list and how many, then the list of
//! the lights' numbers in the frame's lights.

/// Tiles across and down, and slices along the depth: as `scene.wgsl`.
pub const TILES_X: usize = 64;
pub const TILES_Y: usize = 36;
pub const SLICES: usize = 24;
const NEAR_SLICE: f32 = 2.0;
const FAR_SLICE: f32 = 2000.0;
const CELLS: usize = TILES_X * TILES_Y * SLICES;
/// The lights the grid takes at most (the first of the frame's: the
/// brightest to the eye), and the numbers its cells list at most.
pub const MOST_LIGHTS: usize = 8192;
pub const MOST_ENTRIES: usize = 1 << 20;
/// Words the grid's buffer holds at most.
pub const WORDS: usize = 2 * CELLS + MOST_ENTRIES;
/// A distant list's light lights surfaces only from this far from the
/// eye to its category's end (small, medium, large), as `lod_share` of
/// `scene.wgsl` (`LOD_LIGHTS.x`, `LOD_LIGHTS_END`); out of that band it is
/// left out of the grid, where it would cost every surface it reaches.
const LOD_NEAREST: f32 = 100.0;
const LOD_END: [f32; 3] = [500.0, 1500.0, 3500.0];
/// `PointLight.glow.w` of a distant list's light: its category, plus
/// this when it stands in for a light effect (`lamps.rs`).
const STOOD_IN_GLOW: f32 = 4.0;

/// Whether light `light` lights any surface seen from `eye`: all but a
/// distant list's light out of its band.
fn lights_surfaces(light: &crate::gui::lamps::GpuLight, eye: [f32; 3]) -> bool {
    let w = light[15];
    let distant = (0.0..3.0).contains(&w) || (STOOD_IN_GLOW..STOOD_IN_GLOW + 3.0).contains(&w);
    if !distant {
        return true;
    }
    let d = ((light[0] - eye[0]).powi(2) + (light[1] - eye[1]).powi(2) + (light[2] - eye[2]).powi(2)).sqrt();
    let category = ((w % STOOD_IN_GLOW) as usize).min(2);
    d > LOD_NEAREST && d < LOD_END[category]
}

/// The smallest sphere about what light `light` lights: its reach about
/// its place, or for a spot whose cone (outer cosine `light[11]`, way
/// `light[8..11]`) is narrower than a half turn, the sphere about the
/// part of that ball within the cone (`light_shape` of `scene.wgsl` gives
/// nothing beyond it): from 45° out, centred where the cone's axis meets
/// the rim's plane, reaching the rim; nearer, centred on the axis half
/// the reach over the cosine from the light, through the light and the
/// rim.
fn bounds(light: &crate::gui::lamps::GpuLight) -> ([f32; 3], f32) {
    let place = [light[0], light[1], light[2]];
    let (reach, cosine) = (light[3], light[11]);
    let way = [light[8], light[9], light[10]];
    let length = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt();
    if cosine <= 0.0 || cosine >= 1.0 || length < 1e-3 {
        return (place, reach);
    }
    let (along, radius) = if cosine <= std::f32::consts::FRAC_1_SQRT_2 {
        (reach * cosine, reach * (1.0 - cosine * cosine).sqrt())
    } else {
        (reach / (2.0 * cosine), reach / (2.0 * cosine))
    };
    (std::array::from_fn(|i| place[i] + way[i] / length * along), radius)
}

/// The camera a grid is made for: its place, right, up and forward, the
/// tangent of half its vertical angle, width over height, and near plane.
pub struct View {
    pub eye: [f32; 3],
    pub axes: [[f32; 3]; 3],
    pub tan_half: f32,
    pub aspect: f32,
    pub near: f32,
}

/// The slice a depth along the view falls in.
fn slice_of(depth: f32) -> usize {
    if depth < NEAR_SLICE {
        return 0;
    }
    let t = (depth / NEAR_SLICE).ln() / (FAR_SLICE / NEAR_SLICE).ln();
    (1 + (t * (SLICES - 1) as f32) as usize).min(SLICES - 1)
}

/// The tiles from `low` to `high` across one way (in the view's -1 to 1)
/// of `tiles`.
fn tiles_between(low: f32, high: f32, tiles: usize) -> Option<(usize, usize)> {
    if high < -1.0 || low > 1.0 {
        return None;
    }
    let to_tile = |v: f32| (((v.clamp(-1.0, 1.0) + 1.0) * 0.5 * tiles as f32) as usize).min(tiles - 1);
    Some((to_tile(low), to_tile(high)))
}

/// The view's -1 to 1 one way that a sphere spans: its middle `middle`
/// and radius `radius` that way, between depths `near` and `far`, the
/// view's half extent there `scale` times the depth.
fn span(middle: f32, radius: f32, (near, far): (f32, f32), scale: f32) -> (f32, f32) {
    let low = middle - radius;
    let high = middle + radius;
    // The widest the sphere reaches is at the nearest depth where its edge
    // lies outward, the farthest where it lies inward.
    let low = low / (scale * if low < 0.0 { near } else { far });
    let high = high / (scale * if high > 0.0 { near } else { far });
    (low, high)
}

/// The cells the light at `place` reaching `reach` meets, by tile across,
/// tile down and slice: the ranges of each, if it is in view at all.
fn cells_of(view: &View, place: [f32; 3], reach: f32) -> Option<[(usize, usize); 3]> {
    let to = [place[0] - view.eye[0], place[1] - view.eye[1], place[2] - view.eye[2]];
    let along = |axis: [f32; 3]| axis[0] * to[0] + axis[1] * to[1] + axis[2] * to[2];
    let [x, y, depth] = [along(view.axes[0]), along(view.axes[1]), along(view.axes[2])];
    if depth + reach < view.near {
        return None;
    }
    let near = (depth - reach).max(view.near);
    let far = depth + reach;
    let (left, right) = span(x, reach, (near, far), view.tan_half * view.aspect);
    let (bottom, top) = span(y, reach, (near, far), view.tan_half);
    let across = tiles_between(left, right, TILES_X)?;
    // Tiles are counted down from the top.
    let (down_from, down_to) = tiles_between(-top, -bottom, TILES_Y)?;
    Some([across, (down_from, down_to), (slice_of(near), slice_of(far))])
}

/// The cell numbered by tile across, tile down and slice.
fn cell(x: usize, y: usize, slice: usize) -> usize {
    (slice * TILES_Y + y) * TILES_X + x
}

/// Calls `visit` with each cell of `ranges` (tiles across, tiles down,
/// slices).
fn each_cell([(x0, x1), (y0, y1), (s0, s1)]: [(usize, usize); 3], mut visit: impl FnMut(usize)) {
    for slice in s0..=s1 {
        for y in y0..=y1 {
            for x in x0..=x1 {
                visit(cell(x, y, slice));
            }
        }
    }
}

/// The grid of `lights` (the frame's, `PointLight` of the shader: place
/// and reach first) seen by `view`: the cells' first entries and counts,
/// then the entries.
pub fn grid(lights: &[crate::gui::lamps::GpuLight], view: &View) -> Vec<u32> {
    // The lights in view and the cells each meets, in the lights' order.
    let perspective = view.tan_half > 0.0;
    let listed: Vec<(u32, [(usize, usize); 3])> = lights
        .iter()
        .enumerate()
        .take(MOST_LIGHTS)
        .filter(|_| perspective)
        .filter_map(|(n, light)| {
            // A light with a reach and a colour (a lit window has neither).
            let lit = light[3] > 0.0 && (light[4] > 0.0 || light[5] > 0.0 || light[6] > 0.0) && lights_surfaces(light, view.eye);
            let (middle, radius) = bounds(light);
            cells_of(view, middle, radius).filter(|_| lit).map(|ranges| (n as u32, ranges))
        })
        .collect();
    // How many each cell lists, where each cell's list starts (none past
    // the entries' room), then the lists.
    let mut out = vec![0u32; 2 * CELLS];
    for &(_, ranges) in &listed {
        each_cell(ranges, |c| out[2 * c + 1] += 1);
    }
    let mut start = 0u32;
    for c in 0..CELLS {
        let taken = out[2 * c + 1].min(MOST_ENTRIES as u32 - start);
        out[2 * c] = start;
        out[2 * c + 1] = taken;
        start += taken;
    }
    out.resize(2 * CELLS + start as usize, 0);
    let (cells, entries) = out.split_at_mut(2 * CELLS);
    let mut filled = vec![0u32; CELLS];
    for &(n, ranges) in &listed {
        each_cell(ranges, |c| {
            if filled[c] < cells[2 * c + 1] {
                entries[(cells[2 * c] + filled[c]) as usize] = n;
                filled[c] += 1;
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> View {
        // At the origin looking along y, z up.
        View { eye: [0.0; 3], axes: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]], tan_half: 0.5, aspect: 16.0 / 9.0, near: 0.1 }
    }

    fn light(place: [f32; 3], reach: f32) -> crate::gui::lamps::GpuLight {
        let mut out = [0.0; crate::gui::lamps::LIGHT_FLOATS];
        out[..4].copy_from_slice(&[place[0], place[1], place[2], reach]);
        out[4] = 1.0;
        // A light effect without a glow, which lights at any distance.
        out[15] = -1.0;
        out
    }

    fn lights_in(grid: &[u32], c: usize) -> Vec<u32> {
        let (first, count) = (grid[2 * c] as usize, grid[2 * c + 1] as usize);
        grid[2 * CELLS + first..2 * CELLS + first + count].to_vec()
    }

    #[test]
    fn a_light_is_listed_in_the_cells_it_reaches_only() {
        // One straight ahead 50 m off reaching 5 m, one behind the eye.
        let lights = [light([0.0, 50.0, 0.0], 5.0), light([0.0, -50.0, 0.0], 5.0)];
        let grid = grid(&lights, &view());
        let middle = cell(TILES_X / 2, TILES_Y / 2, slice_of(50.0));
        assert_eq!(lights_in(&grid, middle), vec![0]);
        assert!(lights_in(&grid, cell(0, 0, slice_of(50.0))).is_empty());
        assert!(lights_in(&grid, cell(TILES_X / 2, TILES_Y / 2, slice_of(200.0))).is_empty());
        let listed: usize = (0..CELLS).map(|c| grid[2 * c + 1] as usize).sum();
        assert!(listed > 0 && (0..CELLS).all(|c| !lights_in(&grid, c).contains(&1)));
    }

    #[test]
    fn a_distant_light_out_of_its_band_is_left_out() {
        // Small distant lights 50, 200 and 800 m ahead, and a light effect
        // (glow nothing) 50 m ahead: only the 200 m one and the effect.
        let distant = |y: f32| {
            let mut l = light([0.0, y, 0.0], 20.0);
            l[15] = 0.0;
            l
        };
        let effect = light([0.0, 50.0, 0.0], 20.0);
        let grid = grid(&[distant(50.0), distant(200.0), distant(800.0), effect], &view());
        let listed: std::collections::BTreeSet<u32> = (0..CELLS).flat_map(|c| lights_in(&grid, c)).collect();
        assert_eq!(listed.into_iter().collect::<Vec<_>>(), vec![1, 3]);
    }

    #[test]
    fn a_cell_lists_its_lights_in_their_order() {
        // Three alike 50 m ahead: the middle cell lists all three, in order,
        // and every cell's list follows the one before.
        let lights = [light([0.0, 50.0, 0.0], 5.0), light([0.5, 50.0, 0.0], 5.0), light([0.0, 50.0, 0.5], 5.0)];
        let grid = grid(&lights, &view());
        assert_eq!(lights_in(&grid, cell(TILES_X / 2, TILES_Y / 2, slice_of(50.0))), vec![0, 1, 2]);
        let mut next = 0;
        for c in 0..CELLS {
            assert_eq!(grid[2 * c], next);
            next += grid[2 * c + 1];
        }
        assert_eq!(grid.len(), 2 * CELLS + next as usize);
    }

    #[test]
    fn a_spot_is_bounded_by_its_cone() {
        let spot = |cosine: f32| {
            let mut l = light([0.0, 0.0, 0.0], 10.0);
            l[8..12].copy_from_slice(&[0.0, 0.0, -2.0, cosine]);
            l
        };
        // All round, and a half turn or wider: the whole reach.
        assert_eq!(bounds(&light([1.0, 2.0, 3.0], 10.0)), ([1.0, 2.0, 3.0], 10.0));
        assert_eq!(bounds(&spot(-1.0)).1, 10.0);
        assert_eq!(bounds(&spot(0.0)).1, 10.0);
        // 60° out (cosine 0.5): about the rim's plane 5 m down.
        let (middle, radius) = bounds(&spot(0.5));
        assert!((middle[2] + 5.0).abs() < 1e-4 && (radius - 10.0 * 0.75f32.sqrt()).abs() < 1e-4);
        // 30° out: through the light and the rim, the cap within.
        let c = 0.75f32.sqrt();
        let (middle, radius) = bounds(&spot(c));
        let rim = [10.0 * 0.5, 0.0, -10.0 * c];
        let from = |p: [f32; 3]| ((p[0] - middle[0]).powi(2) + (p[1] - middle[1]).powi(2) + (p[2] - middle[2]).powi(2)).sqrt();
        assert!((from([0.0; 3]) - radius).abs() < 1e-4 && (from(rim) - radius).abs() < 1e-3);
        assert!(from([0.0, 0.0, -10.0]) <= radius && radius < 10.0);
    }

    #[test]
    fn slices_grow_with_depth() {
        assert_eq!(slice_of(1.0), 0);
        assert!(slice_of(10.0) < slice_of(100.0));
        assert_eq!(slice_of(1e6), SLICES - 1);
    }
}

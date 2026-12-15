//! The ground tiles about the eye for the GPU (`gpu::ground`): the
//! world's tiles read once, when first wanted (`ground_tiles::find`,
//! about 2 s over `levels.rpf`), and each tile's sub-tiles found from the
//! far terrain placed over it when it is first wanted (about half a
//! second a tile), then kept.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use vg_content::ground_tiles::{self, GroundTile, TILE_SIDE};
use vg_content::world::{Archive, World};

use crate::gui::gpu::ground::NearTile;

/// The world's tiles and the near tiles found so far, by name.
#[derive(Default)]
pub(crate) struct Tiles {
    all: OnceLock<Vec<GroundTile>>,
    near: Mutex<HashMap<String, Arc<NearTile>>>,
}

impl Tiles {
    /// The tiles about `eye` (x, y), with their sub-tiles: the four that
    /// meet at the tile corner nearest it, where the world has them.
    pub(super) fn about(&self, world: &World, archives: &[Archive], eye: [f32; 2]) -> Vec<Arc<NearTile>> {
        let all = self.all.get_or_init(|| ground_tiles::find(archives.iter().map(|a| (a.file.bytes(), a.items.as_slice()))));
        corners_about(eye)
            .iter()
            .filter_map(|&corner| ground_tiles::tile_at(all, [corner[0] + 1.0, corner[1] + 1.0]))
            .map(|tile| self.near(world, archives, tile))
            .collect()
    }

    fn near(&self, world: &World, archives: &[Archive], tile: &GroundTile) -> Arc<NearTile> {
        if let Some(found) = self.near.lock().ok().and_then(|near| near.get(&tile.name).cloned()) {
            return found;
        }
        let found = Arc::new(NearTile { tile: tile.clone(), sub_tiles: ground_tiles::sub_tiles(world, archives, tile) });
        if let Ok(mut near) = self.near.lock() {
            near.insert(tile.name.clone(), Arc::clone(&found));
        }
        found
    }
}

/// The south-west corners of the four tiles that meet at the tile corner
/// nearest `at`.
fn corners_about(at: [f32; 2]) -> [[f32; 2]; 4] {
    let [x, y] = at.map(|v| (v / TILE_SIDE).round() * TILE_SIDE - TILE_SIDE);
    [[x, y], [x + TILE_SIDE, y], [x, y + TILE_SIDE], [x + TILE_SIDE, y + TILE_SIDE]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_tiles_about_a_point_meet_at_the_corner_nearest_it() {
        // Nearest corner (-3072, 512): the tiles west, east, south, north.
        assert_eq!(corners_about([-3000.0, 600.0]), [[-3584.0, 0.0], [-3072.0, 0.0], [-3584.0, 512.0], [-3072.0, 512.0]]);
        // Every corner holds the point's own tile.
        let own = [-3072.0, 512.0];
        for at in [[-3071.0, 513.0], [-2561.0, 1023.0], [-2900.0, 900.0]] {
            assert!(corners_about(at).contains(&own), "{at:?}");
        }
    }
}

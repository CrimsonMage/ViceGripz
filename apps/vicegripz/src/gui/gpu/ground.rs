//! The ground tiles near the eye on the GPU (`vg_content::ground_tiles`,
//! `families/ground.wgsl`): the tiles the world's loader found about the
//! eye, their maps given places in the frame's texture table each frame
//! and laid in one table of words as the title lays its own
//! (`ground_tiles::table`), the buffer the frame binds at 20.
//!
//! The tiles' maps belong to no model, so the models' use counts never
//! drop them; a tile's are dropped when it is no longer kept (where no
//! model uses them), and a model's eviction leaves those a tile reads.

use std::collections::HashSet;
use std::sync::Arc;

use eframe::egui_wgpu::wgpu;
use vg_content::ground_tiles::{GroundTile, SubTiles, table};

/// A ground tile the loader found near the eye, with its sub-tiles' maps.
#[derive(Debug, Clone, PartialEq)]
pub struct NearTile {
    pub tile: GroundTile,
    pub sub_tiles: SubTiles,
}

impl NearTile {
    /// Its own maps the terrain term reads, each with whether it is sRGB.
    pub fn maps(&self) -> Vec<(u64, bool)> {
        table::textures(&self.tile, &self.sub_tiles)
    }

    /// Its kinds' textures (the cliffs'), each with whether it is sRGB.
    pub fn kind_textures(&self) -> Vec<(u64, bool)> {
        table::kind_textures(&self.tile)
    }

    /// Every texture's id it reads.
    fn ids(&self) -> impl Iterator<Item = u64> {
        self.maps().into_iter().chain(self.kind_textures()).map(|(id, _)| id)
    }
}

/// The tiles at most kept: the four about the eye (`ground.wgsl`'s
/// `GROUND_MOST_TILES`).
pub const MOST_TILES: usize = 4;
/// A tile's kinds' rows at most (the most measured is 81).
const MOST_KINDS: usize = 128;
/// Words of the table at most.
const WORDS: usize = table::HEAD_WORDS + MOST_TILES * (table::TILE_WORDS + MOST_KINDS * table::ROW_WORDS);

/// The tiles kept and the table last laid from them.
#[derive(Default)]
pub struct Ground {
    tiles: Vec<Arc<NearTile>>,
    /// Every texture the tiles read.
    read: HashSet<u64>,
    /// The tile count alone (0) until the first frame lays them.
    pub words: Vec<u32>,
}

impl Ground {
    /// Keeps `tiles` (the first [`MOST_TILES`]) in place of those kept;
    /// the ids of the maps only the old ones read.
    pub fn set(&mut self, tiles: Vec<Arc<NearTile>>) -> Vec<u64> {
        let kept: Vec<_> = tiles.into_iter().take(MOST_TILES).collect();
        let still: HashSet<u64> = kept.iter().flat_map(|t| t.ids()).collect();
        let gone = self.read.difference(&still).copied().collect();
        self.tiles = kept;
        self.read = still;
        gone
    }

    /// Whether a tile kept reads the texture `id`.
    pub fn reads(&self, id: u64) -> bool {
        self.read.contains(&id)
    }

    /// Forgets the tiles (their textures went with the rest).
    pub fn clear(&mut self) {
        self.tiles.clear();
        self.read.clear();
        self.words.clear();
    }

    /// Lays the table again, the tiles' maps at the places `place` gives
    /// (0 where a map is not on the GPU).
    pub fn lay(&mut self, mut place: impl FnMut(u64, bool) -> u32) {
        let places: Vec<_> = self.tiles.iter().map(|t| table::places(&t.tile, &t.sub_tiles, &mut place)).collect();
        let pairs: Vec<_> = self.tiles.iter().zip(&places).map(|(t, p)| (&t.tile, p)).collect();
        self.words = table::words(&pairs);
    }
}

/// The table's buffer and the words last written to it.
pub struct Buffer {
    pub buffer: wgpu::Buffer,
    sent: Vec<u32>,
}

impl Buffer {
    pub fn new(device: &wgpu::Device) -> Buffer {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ground tiles"),
            size: 4 * WORDS as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Buffer { buffer, sent: vec![1] }
    }

    /// Writes `words` where they differ from those last written (none
    /// past the buffer: no tile then).
    pub fn write(&mut self, queue: &wgpu::Queue, words: &[u32]) {
        let words = if words.len() <= WORDS && !words.is_empty() { words } else { &[0] };
        if words == self.sent.as_slice() {
            return;
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        queue.write_buffer(&self.buffer, 0, &bytes);
        self.sent = words.to_vec();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::ground_tiles::slot;

    fn near(name: &str, first_map: u64) -> Arc<NearTile> {
        let mut tile = GroundTile { name: name.into(), ..GroundTile::default() };
        tile.maps[slot::KINDS] = first_map;
        let mut sub_tiles = [[0; 4]; 16];
        sub_tiles[0] = [first_map + 1, 7, 0, 0];
        Arc::new(NearTile { tile, sub_tiles })
    }

    #[test]
    fn a_tile_no_longer_kept_gives_up_the_maps_only_it_read() {
        let mut ground = Ground::default();
        assert!(ground.set(vec![near("a", 10), near("b", 20)]).is_empty());
        assert!(ground.reads(11) && ground.reads(7));
        let mut gone = ground.set(vec![near("b", 20), near("c", 30)]);
        gone.sort_unstable();
        // Map 7 is read by every tile: kept.
        assert_eq!(gone, [10, 11]);
        ground.lay(|id, _| id as u32);
        assert_eq!(ground.words[0], 2);
    }

    #[test]
    fn no_more_than_four_tiles_are_kept() {
        let mut ground = Ground::default();
        ground.set((0..6).map(|n| near("t", 100 * n + 100)).collect());
        ground.lay(|_, _| 1);
        assert_eq!(ground.words[0] as usize, MOST_TILES);
    }
}

//! The ground tiles as the GPU reads them: one table of words, laid out
//! as the title lays out its own (the evaluator's ground-kinds note,
//! sections 1 and 2), so the shader's reads are the title's offsets:
//!
//! - a head of [`HEAD_WORDS`]: the number of tiles;
//! - per tile a block of [`TILE_WORDS`], the title's 372-byte tile block
//!   (its unused matrix at +0, the corner at +48, the sub-tiles' maps'
//!   places at +64 in four groups of 16 (colours, normals, surfaces,
//!   masks), the tile maps' at +320 from slot 3 on, the detail atlas at
//!   +356, the largest sub-tile number at +360), then two words of ours:
//!   where its kinds' rows start and how many there are;
//! - the kinds' rows, [`ROW_WORDS`] each: the file's row as it is, its
//!   three textures' places in its last words (+112 colour, +116 normal,
//!   +120 surface), as the title fills them at load.
//!
//! A place is a texture's place in the frame's table (0 none: the shader
//! takes a missing map as not there).

use super::{GroundTile, KIND_VALUES, SUB_TILE_MAPS, SUB_TILES_ACROSS, SubTiles, TILE_MAPS, slot};

/// Words before the first tile: the tile count, three spare.
pub const HEAD_WORDS: usize = 4;
/// Words of a tile's block: the title's 93, our two, one spare.
pub const TILE_WORDS: usize = 96;
/// Words of a kind's row (128 bytes).
pub const ROW_WORDS: usize = 32;

// Word offsets in a tile's block (the title's byte offsets over four).
pub const CORNER: usize = 12;
pub const SUB_TILE_PLACES: usize = 16;
/// The tile maps' places: slot `k` (3 to 11) at `TILE_MAP_PLACES + k - 3`.
pub const TILE_MAP_PLACES: usize = 80;
pub const LAST_SUB_TILE: usize = 90;
pub const FIRST_ROW: usize = 93;
pub const ROW_COUNT: usize = 94;
/// Word offset of a row's texture places (colour, normal, surface).
pub const ROW_TEXTURES: usize = 28;

const SUB_TILES: usize = SUB_TILES_ACROSS * SUB_TILES_ACROSS;
const _: () = assert!(SUB_TILE_PLACES + SUB_TILE_MAPS * SUB_TILES == TILE_MAP_PLACES);
const _: () = assert!(KIND_VALUES <= ROW_TEXTURES && ROW_TEXTURES + 3 <= ROW_WORDS);

/// One tile's places: its sub-tiles' maps (as [`super::SubTiles`]), its
/// tile maps (by slot), and each kind's three textures.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TilePlaces {
    pub sub_tiles: [[u32; SUB_TILE_MAPS]; SUB_TILES],
    pub maps: [u32; TILE_MAPS],
    pub kinds: Vec<[u32; 3]>,
}

/// The tile maps the terrain term reads (`families/ground.wgsl`), each
/// with whether it is sRGB: the kinds' weights and their numbers (read
/// texel by texel), the ground tint and the tint colours (sRGB; the
/// cliffs' tints).
const READ_TILE_MAPS: [(usize, bool); 4] = [(slot::WEIGHTS, false), (slot::KINDS, false), (slot::GROUND_TINT, true), (slot::TINT, true)];

/// A kind's textures' sRGB-ness, in the row's order: colour, normal,
/// surface.
const KIND_SRGB: [bool; 3] = [true, false, false];

/// The tile's own maps the terrain term reads, each with whether it is
/// sRGB: its sub-tiles' maps (the colours sRGB) and its tile maps.
pub fn textures(tile: &GroundTile, sub_tiles: &SubTiles) -> Vec<(u64, bool)> {
    let sub_tile_maps = sub_tiles.iter().flat_map(|maps| maps.iter().enumerate().map(|(g, &id)| (id, g == 0)));
    let tile_maps = READ_TILE_MAPS.iter().map(|&(k, srgb)| (tile.maps[k], srgb));
    sub_tile_maps.chain(tile_maps).filter(|&(id, _)| id != 0).collect()
}

/// The kinds' own textures (projected on the cliffs), each with whether
/// it is sRGB, each once.
pub fn kind_textures(tile: &GroundTile) -> Vec<(u64, bool)> {
    let mut out: Vec<(u64, bool)> = tile.kinds.iter().flat_map(|k| k.textures.iter().zip(KIND_SRGB).map(|(&id, srgb)| (id, srgb))).filter(|&(id, _)| id != 0).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The places `place` gives the textures of [`textures`] and
/// [`kind_textures`] (0 where a texture is not there).
pub fn places(tile: &GroundTile, sub_tiles: &SubTiles, mut place: impl FnMut(u64, bool) -> u32) -> TilePlaces {
    let mut placed = |id: u64, srgb: bool| if id == 0 { 0 } else { place(id, srgb) };
    let mut out = TilePlaces::default();
    for (i, maps) in sub_tiles.iter().enumerate() {
        for (g, &id) in maps.iter().enumerate() {
            out.sub_tiles[i][g] = placed(id, g == 0);
        }
    }
    for (k, srgb) in READ_TILE_MAPS {
        out.maps[k] = placed(tile.maps[k], srgb);
    }
    out.kinds = tile.kinds.iter().map(|kind| std::array::from_fn(|i| placed(kind.textures[i], KIND_SRGB[i]))).collect();
    out
}

/// The table of `tiles` with their places.
pub fn words(tiles: &[(&GroundTile, &TilePlaces)]) -> Vec<u32> {
    let rows_start = HEAD_WORDS + TILE_WORDS * tiles.len();
    let mut out = vec![0u32; rows_start];
    out[0] = tiles.len() as u32;
    for (n, &(tile, places)) in tiles.iter().enumerate() {
        let first_row = out.len();
        let block = &mut out[HEAD_WORDS + TILE_WORDS * n..][..TILE_WORDS];
        block[CORNER..CORNER + 3].copy_from_slice(&tile.min.map(f32::to_bits));
        for (i, maps) in places.sub_tiles.iter().enumerate() {
            for (g, &place) in maps.iter().enumerate() {
                block[SUB_TILE_PLACES + SUB_TILES * g + i] = place;
            }
        }
        for slot in 3..TILE_MAPS {
            block[TILE_MAP_PLACES + slot - 3] = places.maps[slot];
        }
        block[LAST_SUB_TILE] = (SUB_TILES - 1) as u32;
        block[FIRST_ROW] = first_row as u32;
        block[ROW_COUNT] = tile.kinds.len() as u32;
        for (k, kind) in tile.kinds.iter().enumerate() {
            let mut row = [0u32; ROW_WORDS];
            row[..KIND_VALUES].copy_from_slice(&kind.values.map(f32::to_bits));
            row[ROW_TEXTURES..ROW_TEXTURES + 3].copy_from_slice(&places.kinds.get(k).copied().unwrap_or_default());
            out.extend_from_slice(&row);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{GroundKind, slot};
    use super::*;

    #[test]
    fn a_tiles_read_maps_are_its_sub_tiles_its_tile_maps_and_its_kinds_textures_the_colours_srgb() {
        let mut tile = GroundTile::default();
        tile.maps[slot::WEIGHTS] = 30;
        tile.maps[slot::KINDS] = 40;
        tile.maps[slot::TINT] = 70;
        tile.maps[slot::NORMAL] = 80;
        tile.kinds = vec![GroundKind { values: [0.0; KIND_VALUES], textures: [5, 6, 0] }, GroundKind { values: [0.0; KIND_VALUES], textures: [5, 6, 9] }];
        let mut sub_tiles = [[0; SUB_TILE_MAPS]; SUB_TILES];
        sub_tiles[2] = [1, 2, 3, 0];
        assert_eq!(textures(&tile, &sub_tiles), [(1, true), (2, false), (3, false), (30, false), (40, false), (70, true)]);
        assert_eq!(kind_textures(&tile), [(5, true), (6, false), (9, false)]);
        let places = places(&tile, &sub_tiles, |id, srgb| id as u32 * 10 + u32::from(srgb));
        assert_eq!((places.sub_tiles[2], places.maps[slot::KINDS], places.maps[slot::TINT], places.maps[slot::NORMAL]), ([11, 20, 30, 0], 400, 701, 0));
        assert_eq!(places.kinds, [[51, 60, 0], [51, 60, 90]]);
    }

    #[test]
    fn a_tile_lays_its_places_at_the_titles_offsets() {
        let kind = |v: f32| GroundKind { values: [v; KIND_VALUES], textures: [0; 3] };
        let tile = GroundTile { name: "t".into(), min: [-3072.0, 512.0, -3.0], kinds: vec![kind(1.0), kind(2.0)], ..GroundTile::default() };
        let mut places = TilePlaces { kinds: vec![[7, 8, 9]], ..TilePlaces::default() };
        places.sub_tiles[5] = [50, 51, 52, 53];
        places.maps[slot::KINDS] = 44;
        places.maps[slot::WETNESS] = 110;
        let words = words(&[(&tile, &places), (&tile, &places)]);
        assert_eq!(words[0], 2);
        let block = &words[HEAD_WORDS..HEAD_WORDS + TILE_WORDS];
        assert_eq!(f32::from_bits(block[CORNER]), -3072.0);
        // The title's +64 + 4i + 64g, +324, +348, +360.
        assert_eq!([block[64 / 4 + 5], block[(64 + 64) / 4 + 5], block[(64 + 192) / 4 + 5]], [50, 51, 53]);
        assert_eq!((block[324 / 4], block[348 / 4], block[360 / 4]), (44, 110, 15));
        let (first, count) = (block[FIRST_ROW] as usize, block[ROW_COUNT] as usize);
        assert_eq!((first, count), (HEAD_WORDS + 2 * TILE_WORDS, 2));
        let second_row = &words[first + ROW_WORDS..first + 2 * ROW_WORDS];
        assert_eq!(f32::from_bits(second_row[0]), 2.0);
        // The first kind's textures at +112; the second has none placed.
        assert_eq!(words[first + 112 / 4..first + 124 / 4], [7, 8, 9]);
        assert_eq!(second_row[ROW_TEXTURES..ROW_TEXTURES + 3], [0, 0, 0]);
        // The second tile's rows follow the first's.
        assert_eq!(words[HEAD_WORDS + TILE_WORDS + FIRST_ROW] as usize, first + 2 * ROW_WORDS);
        assert_eq!(words.len(), first + 4 * ROW_WORDS);
    }
}

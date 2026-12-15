//! The terrain's ground tiles: the map cut into 512 m tiles, each with
//! its own maps over it and a table of the ground kinds it is painted
//! with, as the four-layer ground programs read them for the tile's
//! "terrain term" (the ground under a layer a material marks as ground).
//! Each tile is two plain `PSIN` payloads in `levels.rpf` (the
//! evaluator's ground-kinds note, sections 2 and 5):
//!
//! - `TileInfo`: the tile's name (`s06_w06`), its corner and bounds;
//! - `TileMaterials`: twelve texture slots (the kind index map, its
//!   weights, two tint maps, a normal map, a one-channel map; their ids
//!   are the textures' asset keys, the index map's that of the tile's
//!   name and `_splatmap`, which pairs the two payloads), and per kind a
//!   row of values (uploaded to the GPU as they are) and its colour,
//!   normal and surface textures.

use vg_game::pso::{Pso, hash};

pub mod table;

/// A tile's side in metres.
pub const TILE_SIDE: f32 = 512.0;
/// Values of a kind's row the programs read (its first 112 bytes; the
/// title fills the last 16 with its textures' places at load).
pub const KIND_VALUES: usize = 28;
/// Texture slots a tile names.
pub const TILE_MAPS: usize = 12;

/// Slots of [`GroundTile::maps`] the four-layer programs read: the
/// kinds' weights (RGB, the fourth one less their sum), their indices
/// (RGBA, a kind per channel), the ground tint and the tint colours, a
/// wide normal map, a one-channel map read by the wetness.
pub mod slot {
    pub const WEIGHTS: usize = 3;
    pub const KINDS: usize = 4;
    pub const GROUND_TINT: usize = 6;
    pub const TINT: usize = 7;
    pub const NORMAL: usize = 8;
    pub const WETNESS: usize = 10;
}

/// One ground kind a tile is painted with.
#[derive(Debug, Clone, PartialEq)]
pub struct GroundKind {
    /// Its row's values: the coordinates' scale and offset, the tints',
    /// the bumpiness, the height blend's contrast, bias and softness, the
    /// detail's slice, strengths and repeat, the terrain term's height
    /// contrast (the note's row layout).
    pub values: [f32; KIND_VALUES],
    /// Its colour, normal and surface textures' ids (0 none).
    pub textures: [u64; 3],
}

/// A ground tile: where it lies, its maps and its kinds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GroundTile {
    pub name: String,
    /// Its lowest corner (x, y the tile's south-west corner, z its lowest
    /// ground) and highest.
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// Its texture slots' ids (0 none).
    pub maps: [u64; TILE_MAPS],
    pub kinds: Vec<GroundKind>,
}

/// What a `TileInfo` payload says: the tile's name and bounds.
#[derive(Debug, Clone, PartialEq)]
pub struct TileInfo {
    pub name: String,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// What a `TileMaterials` payload says: its maps and kinds.
#[derive(Debug, Clone, PartialEq)]
pub struct TileMaterials {
    pub maps: [u64; TILE_MAPS],
    pub kinds: Vec<GroundKind>,
}

// The payloads' layouts (their schemas, read by the evaluator).
const INFO_NAME: usize = 0;
const INFO_NAME_BYTES: usize = 128;
const INFO_BOUNDS: usize = 160;
const MATERIALS_IDS: usize = 48;
const MATERIALS_ROWS: usize = 144;
const MATERIALS_TEXTURES: usize = 160;
const ROW_BYTES: usize = 128;
const KIND_TEXTURES_BYTES: usize = 40;
const KIND_TEXTURE_IDS: usize = 16;

/// The `TileInfo` the payload `bytes` holds, if it holds one.
pub fn tile_info(bytes: &[u8]) -> Option<TileInfo> {
    let pso = Pso::read(bytes)?;
    let root = *pso.instances(pso.find(hash("TileInfo"))?).first()?;
    let name = pso.bytes.get(root + INFO_NAME..root + INFO_NAME + INFO_NAME_BYTES)?;
    let name = String::from_utf8_lossy(name.split(|&b| b == 0).next()?).into_owned();
    let float = |at: usize| pso.u32_at(root + INFO_BOUNDS + at).map(f32::from_bits);
    let corner = |at: usize| -> Option<[f32; 3]> { Some([float(at)?, float(at + 4)?, float(at + 8)?]) };
    Some(TileInfo { name, min: corner(0)?, max: corner(16)? })
}

/// The `TileMaterials` the payload `bytes` holds, if it holds one.
pub fn tile_materials(bytes: &[u8]) -> Option<TileMaterials> {
    let pso = Pso::read(bytes)?;
    let root = *pso.instances(pso.find(hash("TileMaterials"))?).first()?;
    let maps = std::array::from_fn(|k| pso.u64_at(root + MATERIALS_IDS + 8 * k).unwrap_or(0));
    let rows = pso.array(root + MATERIALS_ROWS, ROW_BYTES);
    let textures = pso.array(root + MATERIALS_TEXTURES, KIND_TEXTURES_BYTES);
    let kinds = rows
        .iter()
        .enumerate()
        .map(|(k, &row)| GroundKind {
            values: std::array::from_fn(|i| pso.u32_at(row + 4 * i).map_or(0.0, f32::from_bits)),
            textures: std::array::from_fn(|i| textures.get(k).and_then(|&t| pso.u64_at(t + KIND_TEXTURE_IDS + 8 * i)).unwrap_or(0)),
        })
        .collect();
    Some(TileMaterials { maps, kinds })
}

/// The tiles of the payloads `payloads` (any others are passed over):
/// each `TileMaterials` paired with the `TileInfo` whose name and
/// `_splatmap` give its kind index map's id.
pub fn tiles(payloads: impl IntoIterator<Item = Vec<u8>>) -> Vec<GroundTile> {
    let mut infos = std::collections::HashMap::new();
    let mut materials = Vec::new();
    for bytes in payloads {
        if let Some(info) = tile_info(&bytes) {
            infos.insert(crate::wardrobe::asset_key(&format!("{}_splatmap", info.name)), info);
        } else if let Some(found) = tile_materials(&bytes) {
            materials.push(found);
        }
    }
    let mut out: Vec<GroundTile> = materials
        .into_iter()
        .filter_map(|m| {
            let info = infos.get(&m.maps[slot::KINDS])?;
            Some(GroundTile { name: info.name.clone(), min: info.min, max: info.max, maps: m.maps, kinds: m.kinds })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The tile payloads' largest size: the scan's `PSIN` items larger than
/// this are not read (the largest tile table measured is 21 KB).
const MOST_TILE_BYTES: u64 = 64 * 1024;

/// The ground tiles of the archives' scanned items (`levels.rpf`'s).
pub fn find<'a>(archives: impl IntoIterator<Item = (&'a [u8], &'a [crate::scan::Item])>) -> Vec<GroundTile> {
    let payloads = archives.into_iter().flat_map(|(bytes, items)| {
        items
            .iter()
            .filter(|item| item.kind == crate::scan::Kind::Tagged && &item.head[..4] == b"PSIN" && item.unpacked <= MOST_TILE_BYTES)
            .filter_map(move |item| crate::scan::read(bytes, item, MOST_TILE_BYTES as usize).ok())
    });
    tiles(payloads)
}

/// A tile's side in sub-tiles, and the sub-tiles' side in metres: the
/// tile's own colour, normal and surface maps come in 128 m pieces.
pub const SUB_TILES_ACROSS: usize = 4;
pub const SUB_TILE_SIDE: f32 = TILE_SIDE / SUB_TILES_ACROSS as f32;
/// A sub-tile's maps: its colour (sRGB), its normal in the world's axes
/// (x, y in red and green, the view-ray offset in blue), its surface
/// (height in red where it has a mask, roughness in green, height in
/// blue where it has none) and its mask (the view-ray offset in green).
pub const SUB_TILE_MAPS: usize = 4;
/// A tile's sub-tiles' maps, sub-tile `4 row + column` with row 0 the
/// south row and column 0 the west one (0 where not found).
pub type SubTiles = [[u64; SUB_TILE_MAPS]; SUB_TILES_ACROSS * SUB_TILES_ACROSS];

/// The far terrain's shaders, whose materials carry a sub-tile's maps
/// (the evaluator's ground-kinds note, 5.1), and the parameters that
/// hold them in the order of [`SUB_TILE_MAPS`].
const FAR_TERRAIN: [u32; 2] = [crate::schema::hash_lower("terrain_lod_2lyr_grass_wetness"), crate::schema::hash_lower("terrain_lod_grass_wetness")];
const SUB_TILE_PARAMETERS: [u32; SUB_TILE_MAPS] =
    [crate::schema::hash_lower("diffusetex"), crate::schema::hash_lower("bumptexture"), crate::schema::hash_lower("speculartexture"), crate::schema::hash_lower("materialbtexture")];
/// The far terrain's pieces: 64 m across, four to a sub-tile (an image
/// of four pieces shares one sub-tile's maps).
const FAR_PIECE: std::ops::RangeInclusive<f32> = 60.0..=68.0;

/// The maps of `tile`'s sub-tiles, read from the far terrain placed over
/// it: each sub-tile's from the material of a piece that stands in it.
pub fn sub_tiles(world: &crate::world::World, archives: &[crate::world::Archive], tile: &GroundTile) -> SubTiles {
    let mut by_image: std::collections::HashMap<(u8, u32), Vec<(usize, u32)>> = std::collections::HashMap::new();
    let high = [tile.min[0] + TILE_SIDE, tile.min[1] + TILE_SIDE];
    world.in_box([tile.min[0], tile.min[1]], high, |i| {
        let placement = &world.index.placements[i as usize];
        let Some(model) = world.model(placement.model).filter(|m| is_far_piece(m)) else {
            return;
        };
        let centre = [0, 1].map(|k| placement.position[k] + 0.5 * (model.low[k] + model.high[k]));
        if let Some(sub_tile) = sub_tile_of(tile, centre) {
            by_image.entry((model.archive, model.item)).or_default().push((sub_tile, model.at));
        }
    });
    let mut out = [[0; SUB_TILE_MAPS]; SUB_TILES_ACROSS * SUB_TILES_ACROSS];
    for ((archive, item), pieces) in by_image {
        let Some(archive) = archives.get(usize::from(archive)) else {
            continue;
        };
        let Ok(Some(system)) = crate::image::load_system(archive.file.bytes(), &archive.items, item as usize) else {
            continue;
        };
        for (sub_tile, at) in pieces {
            if let Some(maps) = crate::model::drawable(&system, at as usize).and_then(|d| d.materials.iter().find_map(far_terrain_maps)) {
                out[sub_tile] = maps;
            }
        }
    }
    out
}

/// Whether a model has the far terrain's pieces' footprint.
fn is_far_piece(model: &crate::world::ModelEntry) -> bool {
    FAR_PIECE.contains(&(model.high[0] - model.low[0])) && FAR_PIECE.contains(&(model.high[1] - model.low[1]))
}

/// The sub-tile of `tile` holding the point `at` (x, y).
fn sub_tile_of(tile: &GroundTile, at: [f32; 2]) -> Option<usize> {
    let [column, row] = [0, 1].map(|k| ((at[k] - tile.min[k]) / SUB_TILE_SIDE).floor());
    let inside = |v: f32| (0.0..SUB_TILES_ACROSS as f32).contains(&v);
    (inside(column) && inside(row)).then(|| SUB_TILES_ACROSS * row as usize + column as usize)
}

/// A far terrain material's sub-tile maps, if it is one with a colour.
fn far_terrain_maps(material: &crate::model::Material) -> Option<[u64; SUB_TILE_MAPS]> {
    if !FAR_TERRAIN.contains(&material.shader) {
        return None;
    }
    let maps = SUB_TILE_PARAMETERS.map(|p| material.textures.iter().find(|t| t.parameter == p).map_or(0, |t| t.id));
    (maps[0] != 0).then_some(maps)
}

/// The tile holding the point `at` (x, y), if any.
pub fn tile_at(tiles: &[GroundTile], at: [f32; 2]) -> Option<&GroundTile> {
    tiles.iter().find(|t| (t.min[0]..t.min[0] + TILE_SIDE).contains(&at[0]) && (t.min[1]..t.min[1] + TILE_SIDE).contains(&at[1]))
}

#[cfg(test)]
mod tests;

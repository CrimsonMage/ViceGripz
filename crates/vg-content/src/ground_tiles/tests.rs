use super::*;
use crate::pso::synthetic_of;

/// A reference to `offset` bytes into block `block` (counted from 1).
fn reference(block: u64, offset: u64) -> [u8; 8] {
    (offset << 20 | block).to_le_bytes()
}

fn info_payload(name: &str, min: [f32; 3], max: [f32; 3]) -> Vec<u8> {
    let mut block = vec![0u8; 192];
    block[..name.len()].copy_from_slice(name.as_bytes());
    for (k, v) in min.iter().chain(&max).enumerate() {
        let at = INFO_BOUNDS + if k < 3 { 4 * k } else { 16 + 4 * (k - 3) };
        block[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    synthetic_of(&[(hash("TileInfo"), 192, Vec::new())], &[(hash("TileInfo"), block)])
}

/// A tile table of two kinds, its index map's id `kinds_map`.
fn materials_payload(kinds_map: u64) -> Vec<u8> {
    let mut root = vec![0u8; 192];
    root[MATERIALS_IDS + 8 * slot::KINDS..][..8].copy_from_slice(&kinds_map.to_le_bytes());
    root[MATERIALS_IDS + 8 * slot::NORMAL..][..8].copy_from_slice(&7u64.to_le_bytes());
    for (at, block) in [(MATERIALS_ROWS, 2), (MATERIALS_TEXTURES, 3)] {
        root[at..at + 4].copy_from_slice(&2u32.to_le_bytes());
        root[at + 8..at + 16].copy_from_slice(&reference(block, 0));
    }
    let mut rows = vec![0u8; 2 * ROW_BYTES];
    rows[ROW_BYTES + 60..ROW_BYTES + 64].copy_from_slice(&19.0f32.to_le_bytes());
    let mut textures = vec![0u8; 2 * KIND_TEXTURES_BYTES];
    for (k, id) in [11u64, 12, 13].into_iter().enumerate() {
        textures[KIND_TEXTURES_BYTES + KIND_TEXTURE_IDS + 8 * k..][..8].copy_from_slice(&id.to_le_bytes());
    }
    let structs = [(hash("TileMaterials"), 192, Vec::new()), (hash("Row"), ROW_BYTES as u32, Vec::new()), (hash("Textures"), KIND_TEXTURES_BYTES as u32, Vec::new())];
    synthetic_of(&structs, &[(hash("TileMaterials"), root), (hash("Row"), rows), (hash("Textures"), textures)])
}

#[test]
fn the_tile_payloads_root_types_are_named_as_the_title_names_them() {
    assert_eq!(hash("TileInfo"), 0x40fe_4e4c);
    assert_eq!(hash("TileMaterials"), 0xb518_20ff);
}

#[test]
fn a_tiles_table_is_paired_with_its_info_by_its_index_maps_name() {
    let key = crate::wardrobe::asset_key("s06_w06_splatmap");
    let info = info_payload("s06_w06", [-3072.0, -3072.0, -3.1], [-2560.0, -2560.0, 13.3]);
    let lone = info_payload("s07_w06", [-3584.0, -3072.0, 0.0], [-3072.0, -2560.0, 1.0]);
    let tiles = tiles([materials_payload(key), lone, info, vec![1, 2, 3]]);
    assert_eq!(tiles.len(), 1);
    let tile = &tiles[0];
    assert_eq!((tile.name.as_str(), tile.min, tile.maps[slot::NORMAL]), ("s06_w06", [-3072.0, -3072.0, -3.1], 7));
    assert_eq!(tile.kinds.len(), 2);
    // The second kind's detail slice (+60) and its three textures.
    assert_eq!((tile.kinds[1].values[15], tile.kinds[1].textures), (19.0, [11, 12, 13]));
    assert_eq!(tile.kinds[0].textures, [0; 3]);
    assert_eq!(tile_at(&tiles, [-3000.0, -2600.0]).map(|t| t.name.as_str()), Some("s06_w06"));
    assert!(tile_at(&tiles, [-2560.0, -2600.0]).is_none());
}

#[test]
fn a_table_without_its_info_makes_no_tile() {
    assert!(tiles([materials_payload(5)]).is_empty());
}

/// On a dump (`VG_DUMP`): every tile of the map is found, each with
/// kinds and an index map, the tiles on the 512 m grid.
#[test]
#[ignore]
fn the_dumps_ground_tiles_are_found() {
    let dump = std::path::PathBuf::from(std::env::var_os("VG_DUMP").expect("VG_DUMP"));
    let cache = crate::scan::default_cache().unwrap();
    let opened = crate::world::open(&cache, &dump.join("levels.rpf"), |_, _, _| true).expect("the world");
    assert!(opened.unscanned.is_empty(), "levels.rpf is scanned");
    let started = std::time::Instant::now();
    let tiles = find(opened.archives.iter().map(|a| (a.file.bytes(), a.items.as_slice())));
    eprintln!("{} tiles in {:?}", tiles.len(), started.elapsed());
    assert!(tiles.len() > 600);
    for tile in &tiles {
        assert!(!tile.kinds.is_empty() && tile.maps[slot::KINDS] != 0, "{}", tile.name);
        assert_eq!(tile.min[0].rem_euclid(TILE_SIDE), 0.0, "{}", tile.name);
        assert!(tile.kinds.iter().all(|k| k.values[0] > 0.0), "{}", tile.name);
    }
    // A tile's sub-tiles: found from the far terrain over it, each with
    // its colour, normal and surface, no two sharing a colour.
    let named = std::env::var("VG_GROUND_TILE").unwrap_or_else(|_| tiles[tiles.len() / 2].name.clone());
    let tile = tiles.iter().find(|t| t.name == named).expect("the tile");
    let started = std::time::Instant::now();
    let sub_tiles = sub_tiles(&opened.world, &opened.archives, tile);
    eprintln!("{}'s sub-tiles in {:?}", tile.name, started.elapsed());
    for (i, maps) in sub_tiles.iter().enumerate() {
        eprintln!("{i:2} {}", maps.map(|id| format!("{id:016x}")).join(" "));
    }
    eprintln!("{}: {} maps, {} kind textures", tile.name, table::textures(tile, &sub_tiles).len(), table::kind_textures(tile).len());
    let found: Vec<_> = sub_tiles.iter().filter(|maps| maps[..3].iter().all(|&id| id != 0)).collect();
    assert!(found.len() >= 12, "{} of 16 sub-tiles", found.len());
    let mut colours: Vec<_> = found.iter().map(|maps| maps[0]).collect();
    colours.sort_unstable();
    colours.dedup();
    assert_eq!(colours.len(), found.len());
}

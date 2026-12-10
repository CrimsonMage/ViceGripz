//! The library on a real dump (`VG_DUMP`; the databases read once through
//! the native table, `VG_RPF9_WORKSPACE`, then from the cache), the live
//! objects to compare with from the evaluator's local file
//! (`VG_HAIR_MAPS`) where given.

use std::collections::HashMap;

use super::*;
use crate::scan;

/// The live objects of one kind in the evaluator's file: a JSON object
/// of kinds, each an object of a hash (8 hex digits) to the object's
/// bytes in hex. Read here only, by a plain scan of its quoted strings.
fn live(json: &str, kind: &str) -> HashMap<u32, Vec<u8>> {
    let Some(start) = json.find(&format!("\"{kind}\"")) else {
        return HashMap::new();
    };
    let body = &json[start..];
    let body = &body[body.find('{').map_or(0, |b| b + 1)..];
    let body = &body[..body.find('}').unwrap_or(body.len())];
    let strings: Vec<&str> = body.split('"').skip(1).step_by(2).collect();
    strings
        .chunks_exact(2)
        .filter_map(|pair| {
            let bytes = (0..pair[1].len() / 2).map(|k| u8::from_str_radix(&pair[1][2 * k..2 * k + 2], 16)).collect::<Result<Vec<u8>, _>>().ok()?;
            Some((u32::from_str_radix(pair[0], 16).ok()?, bytes))
        })
        .collect()
}

/// The largest difference between two runs of texels' first `channels`.
fn largest_error(baked: &Band, live: &[u8], channels: usize) -> u32 {
    (0..SAMPLES).flat_map(|k| (0..channels).map(move |c| (k, c))).map(|(k, c)| u32::from(baked[k][c].abs_diff(live.get(4 * k + c).copied().unwrap_or(0)))).max().unwrap_or(0)
}

/// Where the live objects keep their texels.
const LIVE_COLOUR_TEXELS: usize = crate::groom::bands::COLOUR_BAND_TEXELS;
const LIVE_PROPERTY_TEXELS: usize = crate::groom::bands::PROPERTY_BAND_TEXELS;

/// Bands of `bands` rebuilt within 1 of their live texels, of those live.
fn within_one<T>(bands: &HashMap<u32, T>, live: &HashMap<u32, Vec<u8>>, bake: impl Fn(&T) -> Band, at: usize, channels: usize) -> (usize, usize) {
    let close = live.iter().filter(|(h, bytes)| bands.get(h).is_some_and(|b| bytes.len() >= at + 64 && largest_error(&bake(b), &bytes[at..], channels) <= 1)).count();
    (close, live.len())
}

pub(super) fn check() {
    let dump = std::path::PathBuf::from(std::env::var("VG_DUMP").expect("VG_DUMP"));
    let cache = scan::default_cache().unwrap();
    let path = dump.join("packs.rpf");
    let index = scan::load(&cache, &path).unwrap().expect("packs.rpf scanned");
    let file = crate::map::Mapped::open(&path).unwrap();
    let started = std::time::Instant::now();
    let library = Library::load(&cache, &path);
    let read_library = started.elapsed();
    let sets = StyleSets::read(file.bytes(), &index.items);
    println!(
        "library: {} colour bands, {} materials, {} colour sets, {} property sets ({:.2} s); {} styles' sets ({:.2} s)",
        library.colour_bands.len(),
        library.materials.len(),
        library.colour_sets.len(),
        library.property_sets.len(),
        read_library.as_secs_f64(),
        sets.by_drawable.len(),
        (started.elapsed() - read_library).as_secs_f64()
    );
    assert!(!library.is_empty() && !sets.by_drawable.is_empty());
    let whole = |row: Option<&[u32; BANDS]>, has: &dyn Fn(u32) -> bool| row.is_some_and(|r| r.iter().all(|&h| has(h)));
    let colour_sets = library.colour_sets.values().filter(|r| whole(Some(r), &|h| library.colour_bands.contains_key(&h))).count();
    let property_sets = library.property_sets.values().filter(|r| whole(Some(r), &|h| library.materials.contains_key(&h))).count();
    println!("sets whose four bands are all found: colour {colour_sets} of {}, property {property_sets} of {}", library.colour_sets.len(), library.property_sets.len());
    // A few fur sets name a band the databases lack (as the files hold them).
    assert!(colour_sets * 100 >= library.colour_sets.len() * 99 && property_sets * 100 >= library.property_sets.len() * 99);
    // The packs' metadata maps other assets too: of the records that name
    // a property set, nearly every one resolves to both rows.
    let named: Vec<&StyleSet> = sets.by_drawable.values().filter(|s| s.property.is_some()).collect();
    let resolved = named.iter().filter(|s| {
        let rows = StyleRows::of(&library, ***s, None);
        rows.property.is_some() && rows.colour.is_some()
    });
    let resolved = resolved.count();
    println!("records naming a property set: {} of {}; both rows resolve for {resolved}", named.len(), sets.by_drawable.len());
    assert!(!named.is_empty() && resolved * 100 >= named.len() * 95);
    if let Ok(name) = std::env::var("VG_HAIR_DRAWABLE") {
        let style = sets.of(&name);
        println!("{name}: {style:x?}");
        assert!(style.property.is_some() && style.colour.is_some(), "the hair drawable's sets");
    }
    let Ok(maps) = std::env::var("VG_HAIR_MAPS") else {
        return;
    };
    let json = std::fs::read_to_string(maps).unwrap();
    let (colour_live, property_live) = (live(&json, "colour_band"), live(&json, "prop_band"));
    let colour = within_one(&library.colour_bands, &colour_live, ColourBand::bake, LIVE_COLOUR_TEXELS, 3);
    let property = within_one(&library.materials, &property_live, Material::bake, LIVE_PROPERTY_TEXELS, 4);
    println!("rebuilt within 1: colour {} of {}, property {} of {}", colour.0, colour.1, property.0, property.1);
    assert!(colour.0 * 100 >= colour.1 * 98 && property.0 * 100 >= property.1 * 98);
    // The protagonist's sets (`VG_HAIR_SETS`: its colour set and its
    // property set, as hex), row against the live bands.
    let Some((colour_set, property_set)) = std::env::var("VG_HAIR_SETS").ok().and_then(|v| {
        let (c, p) = v.split_once(':')?;
        Some((u32::from_str_radix(c, 16).ok()?, u32::from_str_radix(p, 16).ok()?))
    }) else {
        return;
    };
    let colour_row = library.colour_row(colour_set).expect("the colour row");
    for (band, hash) in colour_row.iter().zip(library.colour_sets[&colour_set]) {
        assert_eq!(largest_error(band, &colour_live[&hash][LIVE_COLOUR_TEXELS..], 3), 0, "colour band {hash:08x} exactly");
    }
    let property_row = library.property_row(property_set).expect("the property row");
    for band in property_row {
        assert!(largest_error(&band.texels, &property_live[&band.hash][LIVE_PROPERTY_TEXELS..], 4) <= 1, "property band {:08x} within 1", band.hash);
    }
}

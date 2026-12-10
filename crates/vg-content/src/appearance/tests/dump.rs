//! The appearance on a real dump (`VG_DUMP`, its archives scanned in the
//! cache folder): the catalogue of the packs' archive, the library of
//! the data archive, and how far the join reaches. Prints counts and
//! asserts on properties.

use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

use super::super::catalogue::Catalogue;
use super::super::library::Library;
use crate::scan;
use crate::schema::hash_lower;

pub(super) fn check() {
    let dump = std::path::PathBuf::from(std::env::var("VG_DUMP").expect("VG_DUMP"));
    let cache = scan::default_cache().unwrap();
    let open = |name: &str| {
        let path = dump.join(name);
        let index = scan::load(&cache, &path).unwrap().expect("scanned");
        (crate::map::Mapped::open(&path).unwrap(), index.items)
    };
    let (packs, packs_items) = open("packs.rpf");
    let started = Instant::now();
    let wardrobe = crate::wardrobe::Wardrobe::read(packs.bytes(), &packs_items);
    let catalogue = &wardrobe.outfits;
    println!("wardrobe with the catalogue: {:?} (models, choices, outfits, items) in {:.2} s", catalogue.counts(), started.elapsed().as_secs_f64());
    let (data, data_items) = open("data.rpf");
    let started = Instant::now();
    let library = Library::find(data.bytes(), &data_items);
    println!(
        "library: {} skin tones, {} base tones, {} layer presets, {} mask layers, {} colour layers, {} beddings, {} bedding layers, {} hair colours, {} colour sets, {} eye presets in {:.2} s",
        library.skin_tones.len(),
        library.base_tones.len(),
        library.layer_presets.len(),
        library.mask_layers.len(),
        library.colour_layers.len(),
        library.beddings.len(),
        library.bedding_layers.len(),
        library.hair_colours.len(),
        library.colour_sets.len(),
        library.eye_presets.len(),
        started.elapsed().as_secs_f64()
    );
    assert!(library.skin_tones.len() > 100 && library.eye_presets.len() > 100);
    // Every (model, choice) pair: the outfit known, and the hops.
    let (mut pairs, mut known) = (0usize, 0usize);
    let mut hops = [0usize; 5];
    let mut whole = 0usize;
    let mut flags: BTreeMap<u8, usize> = BTreeMap::new();
    let mut models_offering = 0usize;
    for (model, choices) in &catalogue.choices {
        pairs += choices.len();
        for c in choices {
            *flags.entry(c.flag).or_default() += 1;
        }
        let offered = catalogue.offered(*model);
        known += offered.len();
        models_offering += usize::from(!offered.is_empty());
        for o in &offered {
            let worn = catalogue.appearance(o.outfit, &library);
            let h = worn.hops();
            for k in 0..5 {
                hops[k] += usize::from(h[k]);
            }
            whole += usize::from(h.iter().all(|&b| b));
        }
    }
    println!("pairs: {pairs}, outfit known {known}; models offering one {models_offering} of {}", catalogue.choices.len());
    println!("of the known: tone {}, layer presets all found {}, both eyes {}, bedding {}, hair colour set {}; every hop {whole}", hops[0], hops[1], hops[2], hops[3], hops[4]);
    println!("choice flags: {flags:?}");
    assert!(known * 10 >= pairs * 9, "most outfits are in the catalogue");
    for name in ["player_story000_00", "player_story000_01"] {
        let model = hash_lower(name);
        let offered = catalogue.offered(model);
        let first_whole = offered.iter().find(|o| catalogue.appearance(o.outfit, &library).hops().iter().all(|&b| b));
        println!("{name}: {} choices, {} offered; first with every hop: {:?}", catalogue.choices.get(&model).map_or(0, Vec::len), offered.len(), first_whole);
        if let Some(o) = offered.first() {
            let worn = catalogue.appearance(o.outfit, &library);
            println!("  first: outfit {:08x}: {} outfits, {} items, {} unknown; tone {:?} base {:?}; {} layers; eyes {:?}; bedding {:?} ({} layers); hair colour set {:08x?} ({:?}); {} drawables", o.outfit, worn.outfits, worn.items, worn.unknown, worn.skin_tone.as_ref().map(|t| t.colour), worn.base_tone.as_ref().map(|t| t.colour), worn.layers.len(), worn.eyes.iter().map(|e| e.as_ref().map(|e| e.name)).collect::<Vec<_>>(), worn.bedding.as_ref().map(|b| b.name), worn.bedding_layers.len(), worn.hair_colour_set, worn.hair_colour.as_ref().map(|c| c.colours), worn.drawables.len());
        }
    }
    for (name, choice) in [("player_story000_00", 166), ("player_story000_01", 0)] {
        let outfit = catalogue.choices[&hash_lower(name)][choice].outfit;
        println!("{name} choice {choice}: hair colour set");
        provenance(catalogue, outfit, super::super::worn::property::HAIR_COLOUR_SET);
        println!("{name} choice {choice}: skin tone");
        provenance(catalogue, outfit, super::super::worn::property::SKIN_TONE_PRESET);
    }
    // The worn states' drawables against the drawables the wardrobe knows.
    let mut drawables = HashSet::new();
    for o in catalogue.choices.keys().flat_map(|m| catalogue.offered(*m)).take(5000) {
        drawables.extend(catalogue.bag(o.outfit).drawables());
    }
    let in_wardrobe = drawables.iter().filter(|d| wardrobe.variants.contains_key(d)).count();
    println!("worn drawables (first 5000 offered outfits): {}, of them variants of the wardrobe {in_wardrobe}", drawables.len());
}

/// Where a property's values come from in an outfit's walk (`VG_OUTFIT`
/// and `VG_PROPERTY`, hex).
pub(super) fn provenance(catalogue: &Catalogue, outfit: u32, property: u32) {
    let bag = catalogue.bag(outfit);
    for o in &bag.outfits {
        let own = catalogue.outfits[o].properties.iter().find(|(n, _)| *n == property);
        if let Some((_, v)) = own {
            println!("  outfit {o:08x}: {v:08x?}");
        }
    }
    for w in &bag.worn {
        let mut key = w.item;
        while let Some(item) = catalogue.items.get(&key) {
            if let Some((_, v)) = item.properties.iter().find(|(n, _)| *n == property) {
                println!("  item {:08x} (worn {:08x}, category {:08x}): {v:08x?}", item.key, w.item, item.category);
            }
            if let Some((_, v)) = w.state.as_ref().and_then(|s| s.properties.iter().find(|(n, _)| *n == property)) {
                println!("  state of {:08x}: {v:08x?}", w.item);
            }
            key = item.parent;
            if key == 0 {
                break;
            }
        }
    }
}

/// Texture slots of the characters' skin materials counted (`VG_DUMP`):
/// per shader and parameter, the references a texture database (or the
/// archives' dictionaries) holds; and the story players' bodies' mean
/// colour.
/// The skin slots' tally: per (shader, parameter) the references and
/// those found, and the distinct ids and those found.
#[derive(Default)]
struct SkinTally {
    counts: BTreeMap<(String, &'static str), (usize, usize)>,
    ids: BTreeMap<(String, &'static str), (HashSet<u64>, HashSet<u64>)>,
}

/// The skin materials' parameters counted.
const SKIN_PARAMETERS: [&str; 4] = ["diffusetex", "speculartex", "bumptex", "speculartex2"];

impl SkinTally {
    fn add(&mut self, shader: &str, parameter: &'static str, id: u64, found: bool) {
        let count = self.counts.entry((shader.to_owned(), parameter)).or_default();
        count.0 += 1;
        count.1 += usize::from(found);
        let set = self.ids.entry((shader.to_owned(), parameter)).or_default();
        set.0.insert(id);
        if found {
            set.1.insert(id);
        }
    }

    fn print(&self) {
        for (key, (all, found)) in &self.counts {
            let (distinct, distinct_found) = &self.ids[key];
            println!("  {:<28} {:<13} {found:>6} of {all:<6} ({:.0}%)  distinct {} of {}", key.0, key.1, 100.0 * *found as f64 / (*all).max(1) as f64, distinct_found.len(), distinct.len());
        }
    }
}

/// A watched body's colour map's mean colour (`VG_SKIN_NAMES`).
fn print_mean(library: &crate::textures::Library, name: &str, id: u64, found: Option<u64>) {
    println!("  {name}: diffuse {id:016x} found {}", found.is_some());
    let Some(image) = found.and_then(|k| library.decode(k, 64).ok()) else {
        return;
    };
    let n = (image.rgba.len() / 4).max(1) as f64;
    let mean: Vec<f64> = (0..3).map(|c| image.rgba.chunks_exact(4).map(|t| f64::from(t[c])).sum::<f64>() / n / 255.0).collect();
    println!("  {name}: diffuse {id:016x} mean sRGB {mean:.3?}");
}

/// One drawable's skin materials into the tally.
fn tally_drawable(library: &crate::textures::Library, families: &crate::look::ShaderFamilies, archive: &std::path::Path, name: &str, drawable: &crate::model::Drawable, tally: &mut SkinTally) {
    let watched = std::env::var("VG_SKIN_NAMES").is_ok_and(|w| w.split(',').any(|n| name.contains(n)));
    for material in &drawable.materials {
        let Some(shader) = families.name(material.shader).filter(|s| s.starts_with("ped_standard") && (s.contains("skin") || s.contains("head"))) else {
            continue;
        };
        for parameter in SKIN_PARAMETERS {
            for t in material.textures.iter().filter(|t| t.parameter == crate::schema::hash(parameter)) {
                let found = library.key(t, Some(archive));
                tally.add(shader, parameter, t.id, found.is_some());
                if watched && parameter == "diffusetex" && shader == "ped_standard_skin" {
                    print_mean(library, name, t.id, found);
                }
            }
        }
    }
}

pub(super) fn skin_check() {
    let dump = std::path::PathBuf::from(std::env::var("VG_DUMP").expect("VG_DUMP"));
    let cache = scan::default_cache().unwrap();
    let (library, _) = crate::textures::Library::open(&dump).unwrap();
    let library = library.with_cache(&cache);
    let opened = crate::world::open(&cache, &dump.join("packs.rpf"), |_, _, _| true).unwrap();
    let archive = &opened.archives[0];
    let families = crate::look::shader_families(&library);
    let mut by_item: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for m in &opened.world.index.models {
        by_item.entry(m.item).or_default().push(m.at);
    }
    let started = Instant::now();
    let mut tally = SkinTally::default();
    for (item, ats) in &by_item {
        let Ok(Some(system)) = crate::image::load_system(archive.file.bytes(), &archive.items, *item as usize) else {
            continue;
        };
        for &at in ats {
            if let Some(drawable) = crate::model::drawable(&system, at as usize) {
                let name = crate::model::drawable_name(&system, at as usize).unwrap_or_default();
                tally_drawable(&library, families, &archive.path, &name, &drawable, &mut tally);
            }
        }
    }
    println!("skin materials' slots ({:.1} s): (references, found) and (distinct ids, found)", started.elapsed().as_secs_f64());
    tally.print();
}

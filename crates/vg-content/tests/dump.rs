//! Checks against the user's dump, run by hand: they are ignored, print
//! counts and assert on properties; nothing of the dump is kept.
//!
//! ```text
//! VG_DUMP=<dump folder> cargo test --release -p vg-content --test dump -- --ignored --nocapture
//! ```
//!
//! - `VG_DUMP`: the dump's folder (required).
//! - `VG_CACHE`: the cache folder holding the archives' scan indexes
//!   (default the user's, `scan::default_cache`).
//! - `VG_CENTER` (`x,y`) and `VG_RADIUS`: the region whose models'
//!   texture references are counted (default -988,342 and 150).
//! - `VG_PIECES`: a list the window's assembled view wrote with its own
//!   `VG_PIECES` (an archive's path or file name, an item, a drawable, a
//!   line each): those models' references are counted.
//!
//! "Before" counts are those of the texture databases alone (a library
//! whose cache folder holds no scan index, so no archive's dictionaries
//! are opened), "after" those of the full lookup (`sources.rs`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use vg_content::map::Mapped;
use vg_content::model::{self, Material, TextureRef};
use vg_content::scene;
use vg_content::textures::Library;
use vg_content::{image, scan, world};

fn dump() -> PathBuf {
    PathBuf::from(std::env::var_os("VG_DUMP").expect("VG_DUMP names the dump's folder"))
}

fn cache() -> PathBuf {
    std::env::var_os("VG_CACHE").map(PathBuf::from).or_else(scan::default_cache).expect("a cache folder")
}

/// The full library, and one of the databases alone.
fn libraries(dump: &Path, empty: &Path) -> (Library, Library) {
    let (after, failed) = Library::open(dump).expect("the databases open");
    println!("texture databases: {} files ({failed} did not open), {} textures", after.files().len(), after.len());
    let (before, _) = Library::open(dump).expect("the databases open");
    (after.with_cache(&cache()), before.with_cache(empty))
}

/// How the references of some models resolve.
#[derive(Debug, Default)]
struct Census {
    references: usize,
    /// Those whose record states the hash of the texture's name.
    named: usize,
    /// Found by the databases alone.
    before: usize,
    /// Found, by where.
    found: BTreeMap<String, usize>,
}

impl Census {
    fn add(&mut self, references: &[TextureRef], own: Option<&Path>, (after, before): (&Library, &Library)) {
        for reference in references {
            self.references += 1;
            self.named += usize::from(reference.name_hash.is_some());
            self.before += usize::from(before.key(reference, None).is_some());
            let place = after.found(reference, own).map_or("nowhere".to_owned(), |found| format!("{found:?}"));
            *self.found.entry(place).or_default() += 1;
        }
    }

    fn after(&self) -> usize {
        self.references - self.found.get("nowhere").copied().unwrap_or(0)
    }

    fn print(&self, what: &str) {
        let (references, named) = (self.references, self.named);
        println!("{what}: {references} texture references ({named} named by hash); found before {}, after {} {:?}", self.before, self.after(), self.found);
    }
}

fn references(materials: &[Material]) -> Vec<TextureRef> {
    materials.iter().flat_map(|material| material.textures.iter().copied()).collect()
}

#[test]
#[ignore = "reads the user's dump"]
fn every_database_entry_is_planned_and_every_cube_reads_from_mip_0() {
    let dump = dump();
    let empty = tempfile::tempdir().unwrap();
    let (library, _) = libraries(&dump, empty.path());
    let (mut entries, mut complete, mut readable, mut cubes, mut cubes_read) = (0, 0, 0, 0, 0);
    let mut failures: BTreeMap<String, usize> = BTreeMap::new();
    for file in library.files() {
        for entry in file.entries() {
            entries += 1;
            let Ok(plan) = file.plan(entry) else {
                *failures.entry("no plan".into()).or_default() += 1;
                continue;
            };
            complete += usize::from(plan.complete);
            let smallest = plan.mips().end.saturating_sub(1);
            match file.decode(entry, smallest, 0) {
                Ok(_) => readable += 1,
                Err(error) => *failures.entry(error.to_string().chars().take(60).collect()).or_default() += 1,
            }
            if entry.shape == vg_game::ttpf::Shape::Cube {
                cubes += 1;
                cubes_read += usize::from(plan.complete && file.decode(entry, 0, 0).is_ok());
            }
        }
    }
    println!("{entries} entries in {} files: {complete} planned whole, {readable} read (their smallest mip)", library.files().len());
    println!("{cubes} cubes, {cubes_read} read from mip 0; failures {failures:?}");
    assert_eq!(cubes_read, cubes, "every cube reads from mip 0");
    assert!(complete * 100 >= entries * 99, "{complete} of {entries} planned whole");
}

#[test]
#[ignore = "reads the user's dump"]
fn the_shared_archives_hold_texture_dictionaries() {
    let dump = dump();
    let cache = cache();
    for name in vg_content::sources::SHARED_ARCHIVES {
        let path = dump.join(name);
        let index = scan::load(&cache, &path).unwrap().expect("the archive is scanned");
        let file = Mapped::open(&path).unwrap();
        let started = std::time::Instant::now();
        let found = vg_content::dictionary::kept(&cache, &path, file.bytes(), &index.items);
        println!("{name}: {} dictionaries, {} textures ({:.1} s)", found.images(), found.len(), started.elapsed().as_secs_f32());
        assert!(!found.is_empty());
    }
}

/// Where each archive of the dump lies, by its file name.
fn archives_by_name(dump: &Path) -> BTreeMap<String, PathBuf> {
    let files = vg_content::stats::files(dump).unwrap();
    let archives = files.into_iter().filter(|path| path.extension().is_some_and(|e| e == "rpf"));
    archives.map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), path)).collect()
}

#[test]
#[ignore = "reads the user's dump and a list of pieces"]
fn the_references_of_listed_pieces_resolve() {
    let dump = dump();
    let empty = tempfile::tempdir().unwrap();
    let (after, before) = libraries(&dump, empty.path());
    let list = std::env::var_os("VG_PIECES").expect("VG_PIECES names a list of pieces");
    let archives = archives_by_name(&dump);
    let mut opened: BTreeMap<String, (Mapped, Vec<scan::Item>)> = BTreeMap::new();
    let mut census = Census::default();
    let text = std::fs::read_to_string(list).unwrap();
    let mut pieces: Vec<&str> = text.lines().collect();
    pieces.sort_unstable();
    pieces.dedup();
    for line in pieces {
        let [name, item, at] = line.split_whitespace().collect::<Vec<_>>()[..] else {
            continue;
        };
        let path = if Path::new(name).is_file() { PathBuf::from(name) } else { archives[name].clone() };
        let (file, items) = opened.entry(name.to_owned()).or_insert_with(|| {
            (Mapped::open(&path).unwrap(), scan::load(&cache(), &path).unwrap().expect("scanned").items)
        });
        let image = image::load(file.bytes(), items, item.parse().unwrap()).unwrap();
        let drawable = model::drawable(&image.system, usize::from_str_radix(at.trim_start_matches("0x"), 16).unwrap());
        let materials = drawable.map(|d| d.materials).unwrap_or_default();
        let mut own = Census::default();
        own.add(&references(&materials), Some(&path), (&after, &before));
        own.print(&format!("  {line}"));
        census.add(&references(&materials), Some(&path), (&after, &before));
    }
    census.print("all pieces");
    assert!(census.after() >= census.before);
}

#[test]
#[ignore = "reads the user's dump and its world"]
fn the_references_of_a_region_resolve() {
    let dump = dump();
    let empty = tempfile::tempdir().unwrap();
    let (after, before) = libraries(&dump, empty.path());
    let numbers = |name: &str, default: &str| -> Vec<f32> {
        let text = std::env::var(name).unwrap_or_else(|_| default.to_owned());
        text.split(',').map(|n| n.trim().parse().unwrap()).collect()
    };
    let (centre, radius) = (numbers("VG_CENTER", "-988,342"), numbers("VG_RADIUS", "150")[0]);
    let opened = world::open(&cache(), &dump, |_, _, _| true).unwrap();
    let region = scene::region(&opened.world, [centre[0], centre[1], 0.0], radius, scene::Rule::Levels(&world::FINEST));
    let mut census = Census::default();
    let (mut parts, mut textured_before, mut textured_after) = (0, 0, 0);
    for entry in &region.models {
        let Ok(model) = scene::load(&opened.archives, entry) else {
            continue;
        };
        census.add(&references(&model.materials), model.own(), (&after, &before));
        for part in &model.parts {
            let Some(material) = model.materials.get(part.material) else {
                continue;
            };
            parts += 1;
            textured_before += usize::from(scene::part_texture(material, &part.mesh, &before, None).is_some());
            textured_after += usize::from(scene::part_texture(material, &part.mesh, &after, model.own()).is_some());
        }
    }
    println!("region about ({}, {}), radius {radius}: {} models, {} placements", centre[0], centre[1], region.models.len(), region.instances.len());
    census.print("region");
    println!("parts with a colour texture: before {textured_before}, after {textured_after} of {parts}");
    assert!(census.after() >= census.before && textured_after >= textured_before);
}

/// What became of each material texture slot of a region's models
/// (`VG_CENTER`, `VG_RADIUS`), the models' own images adopted as the
/// views adopt them: resolved, resolved to a placeholder (at most 8 texels
/// a side: mostly the title's constants for an absent map, a flat normal,
/// a neutral packed map), or unresolved (with or without the hash of the
/// texture's name), by where it was found, by the model's archive and by
/// the parameter; the ids most often unresolved or placeholders.
#[test]
#[ignore = "reads the user's dump"]
fn the_texture_slots_of_a_region_are_audited() {
    let dump = dump();
    let empty = tempfile::tempdir().unwrap();
    let (library, _) = libraries(&dump, empty.path());
    let numbers = |name: &str, default: &str| -> Vec<f32> {
        let text = std::env::var(name).unwrap_or_else(|_| default.to_owned());
        text.split(',').map(|n| n.trim().parse().unwrap()).collect()
    };
    let (centre, radius) = (numbers("VG_CENTER", "-988,342"), numbers("VG_RADIUS", "150")[0]);
    let opened = world::open(&cache(), &dump, |_, _, _| true).unwrap();
    let region = scene::region(&opened.world, [centre[0], centre[1], 0.0], radius, scene::Rule::Levels(&world::FINEST));
    // `VG_TWO_PASSES`: load every model once first, so that textures held
    // in other models' images are known before any slot is looked up.
    if std::env::var("VG_TWO_PASSES").is_ok() {
        for model in region.models.iter().filter_map(|entry| scene::load(&opened.archives, entry).ok()) {
            library.adopt(&model.in_image);
        }
    }
    let mut audit = Audit::default();
    for model in region.models.iter().filter_map(|entry| scene::load(&opened.archives, entry).ok()) {
        library.adopt(&model.in_image);
        audit.add(&model, &library);
    }
    println!("region about ({}, {}), radius {radius}: {} models", centre[0], centre[1], region.models.len());
    audit.print();
}

/// The texture slots counted by what became of them (the region audit).
#[derive(Default)]
struct Audit {
    by_outcome: BTreeMap<String, usize>,
    by_archive: BTreeMap<(String, &'static str), usize>,
    by_parameter: BTreeMap<(String, &'static str), usize>,
    missing: BTreeMap<(u64, Option<u32>, &'static str), usize>,
}

impl Audit {
    fn add(&mut self, model: &scene::Loaded, library: &Library) {
        let archive = model.own().and_then(Path::file_name).map_or("-".to_owned(), |n| n.to_string_lossy().into_owned());
        for reference in references(&model.materials) {
            let outcome = outcome_of(library, &reference, model.own());
            let place = library.found(&reference, model.own()).map_or("nowhere".to_owned(), |f| format!("{f:?}"));
            *self.by_outcome.entry(format!("{outcome} ({place})")).or_default() += 1;
            *self.by_archive.entry((archive.clone(), outcome)).or_default() += 1;
            *self.by_parameter.entry((parameter_name(reference.parameter), outcome)).or_default() += 1;
            if outcome != "resolved" {
                *self.missing.entry((reference.id, reference.name_hash, outcome)).or_default() += 1;
            }
        }
    }

    fn print(self) {
        println!("by outcome and place: {:#?}", self.by_outcome);
        let top = |map: BTreeMap<(String, &'static str), usize>, n: usize| {
            let mut rows: Vec<_> = map.into_iter().collect();
            rows.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
            rows.truncate(n);
            rows
        };
        println!("by archive (top 20): {:#?}", top(self.by_archive, 20));
        println!("by parameter (top 30): {:#?}", top(self.by_parameter, 30));
        // `VG_WANTED_OUT`: the names (hashes) of the slots not resolved or
        // resolved to a placeholder, one a line, to look for elsewhere.
        if let Ok(out) = std::env::var("VG_WANTED_OUT") {
            let names: std::collections::BTreeSet<u32> = self.missing.keys().filter_map(|(_, name, _)| *name).collect();
            std::fs::write(out, names.iter().map(|h| format!("{h:08x}\n")).collect::<String>()).unwrap();
        }
        let mut ids: Vec<_> = self.missing.into_iter().collect();
        ids.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        for ((id, name, outcome), n) in ids.iter().take(25) {
            println!("  {n:>5} x {id:016x} name {} {outcome}", name.map_or("-".to_owned(), |h| format!("{h:08x}")));
        }
    }
}

/// What became of the slot of `reference`: resolved, a placeholder (at
/// most 8 texels a side), or unresolved (with or without a name's hash).
fn outcome_of(library: &Library, reference: &TextureRef, own: Option<&Path>) -> &'static str {
    match library.key(reference, own) {
        None if reference.name_hash.is_some() => "unresolved, named",
        None => "unresolved, by id alone",
        Some(key) => match library.info(key) {
            Some(info) if info.width.max(info.height) <= 8 => "placeholder",
            Some(_) => "resolved",
            None => "resolved, no info",
        },
    }
}

/// A texture parameter's name where it is a common one, else its hash.
fn parameter_name(parameter: u32) -> String {
    let known = ["diffusetex", "bumptex", "speculartex", "speculartex2", "tintpalettetex", "emissivetex", "diffusetex2", "dirtdiffusetex", "lyr0diffusetex", "lyr1diffusetex"];
    known.iter().find(|n| vg_content::schema::hash(n) == parameter).map_or(format!("{parameter:08x}"), |n| (*n).to_owned())
}

// SCRATCH (render-r2, never committed): every dictionary texture of the
// shared archives and common.rpf with its name and shape.
#[test]
#[ignore = "scratch"]
fn scratch_list_dictionary_textures() {
    let dump = dump();
    let cache = cache();
    for name in ["textures.rpf", "data.rpf", "common.rpf"] {
        let path = dump.join(name);
        let Some(index) = scan::load(&cache, &path).unwrap() else {
            println!("{name}: not scanned");
            continue;
        };
        let file = Mapped::open(&path).unwrap();
        let found = vg_content::dictionary::kept(&cache, &path, file.bytes(), &index.items);
        let mut images: Vec<u32> = found.iter().map(|(_, p)| p.image).collect();
        images.sort();
        images.dedup();
        for at in images {
            let Ok(img) = image::load(file.bytes(), &index.items, at as usize) else { continue };
            let Some(textures) = vg_content::dictionary::read(&img.system) else { continue };
            for t in textures {
                println!(
                    "TEX {name} img{at} {:08x} {:?} {}x{}x{} mips{} fmt{}",
                    t.name_hash, t.name, t.width, t.height, t.depth, t.mips, t.format
                );
            }
        }
    }
}

// SCRATCH (render-r2, never committed): the alpha dirt shader's values
// in a region.
#[test]
#[ignore = "scratch"]
fn scratch_dirt_alpha_values() {
    let dump = dump();
    let numbers = |name: &str, default: &str| -> Vec<f32> {
        let text = std::env::var(name).unwrap_or_else(|_| default.to_owned());
        text.split(',').map(|n| n.trim().parse().unwrap()).collect()
    };
    let (centre, radius) = (numbers("VG_CENTER", "-2759,-2917"), numbers("VG_RADIUS", "60")[0]);
    let opened = world::open(&cache(), &dump, |_, _, _| true).unwrap();
    let region = scene::region(&opened.world, [centre[0], centre[1], 0.0], radius, scene::Rule::Levels(&world::FINEST));
    let wanted = vg_content::schema::hash("standard_dirt_alpha");
    let names = ["dirtfactor", "dirtdiffuseintensity", "usealphathresholddirt", "hardalphablend"];
    let mut seen = std::collections::BTreeSet::new();
    for entry in &region.models {
        let Ok(model) = scene::load(&opened.archives, entry) else { continue };
        for m in model.materials.iter().filter(|m| m.shader == wanted) {
            let mut row: Vec<String> = names.iter().map(|n| format!("{n}={:?}", m.value(vg_content::schema::hash(n)).map(|v| v.value[0]))).collect();
            for h in [0x368c_c2a5u32, 0x6be5_1f18, 0x5775_351a, 0x4c84_4830, 0x2a81_4c6c] {
                row.push(format!("{h:08x}={:?}", m.value(h).map(|v| v.value[0])));
            }
            let line = format!("bucket {} {}", m.bucket, row.join(" "));
            if seen.insert(line.clone()) {
                println!("DA {line}");
            }
        }
    }
    println!("{} models", region.models.len());
}

// SCRATCH (render-r2, never committed): layered grime whose layer is read
// by the first set while the mesh has a second.
#[test]
#[ignore = "scratch"]
fn scratch_layered_grime_sets() {
    let dump = dump();
    let empty = tempfile::tempdir().unwrap();
    let (library, _) = libraries(&dump, empty.path());
    let numbers = |name: &str, default: &str| -> Vec<f32> {
        let text = std::env::var(name).unwrap_or_else(|_| default.to_owned());
        text.split(',').map(|n| n.trim().parse().unwrap()).collect()
    };
    let (centre, radius) = (numbers("VG_CENTER", "-2759,-2917"), numbers("VG_RADIUS", "150")[0]);
    let opened = world::open(&cache(), &dump, |_, _, _| true).unwrap();
    let region = scene::region(&opened.world, [centre[0], centre[1], 0.0], radius, scene::Rule::Levels(&world::FINEST));
    let (mut layered, mut first_set, mut no_second) = (0, 0, 0);
    let mut shaders: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    for entry in &region.models {
        let Ok(model) = scene::load(&opened.archives, entry) else { continue };
        library.adopt(&model.in_image);
        for part in &model.parts {
            let Some(material) = model.materials.get(part.material) else { continue };
            let look = vg_content::look::look(material, &part.mesh, &library, model.own(), None);
            let Some(rows) = look.dirt_values else { continue };
            if look.layer.is_none() || rows[vg_content::look::LAYERED_DIRT_SCALE_ROW][2] != 1.0f32.to_bits() {
                continue;
            }
            layered += 1;
            let e = shaders.entry(material.shader).or_default();
            e.0 += 1;
            if part.mesh.uvs2.is_empty() {
                no_second += 1;
            } else if look.layer_set == 0 {
                first_set += 1;
                e.1 += 1;
            }
        }
    }
    println!("LG layered grime parts {layered}: layer by the first set with a second there {first_set}, no second set {no_second}");
    for (s, (n, f)) in shaders {
        println!("LG shader {s:08x}: {n} parts, {f} by the first set");
    }
}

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

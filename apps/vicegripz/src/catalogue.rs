//! `vicegripz catalogue <dump dir>`: every model of the scanned
//! archives by category and archive, as the Models view tells them
//! (`vg_content::catalogue`), and what the unknown ones are. Prints
//! counts only; no name is printed or kept.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use anyhow::Result;
use vg_content::catalogue::{self, Category, Facts, Placed};
use vg_content::textures::Library;

/// Threads that read the models' system segments.
const READERS: usize = 3;

/// Why an unknown model is unknown, in a few words.
fn why(facts: Option<&Facts>, library: &Library) -> &'static str {
    match facts {
        None => "image or drawable did not read",
        Some(f) if f.textures.is_empty() => "no textures",
        Some(f) if f.textures.iter().all(|&id| library.find(id).is_none()) => "textures in no database",
        Some(_) => "textures vote for no folder or tie",
    }
}

pub fn run(dir: &Path, cache: &Path) -> Result<()> {
    let opened = vg_content::world::open(cache, dir, |_, _, _| true)?;
    let models = &opened.world.index.models;
    let library = Library::open(dir)?.0;
    let shaders = vg_content::shaders::names(dir);
    let animal: HashSet<u32> = shaders.iter().filter(|(_, n)| n.to_ascii_lowercase().contains("animal")).map(|(h, _)| *h).collect();
    let facts = catalogue::read_all(&opened.archives, models, &animal, READERS);
    let placed = catalogue::placed(&opened.world);
    let folders = catalogue::folders(&library);
    let categories = catalogue::categorize(
        models,
        &facts,
        |n| placed.get(&models[n].name).map_or(Placed::No, |&c| Placed::As(c)),
        catalogue::folder_of(&library, &folders),
    );
    let archive = |n: usize| {
        let a = &opened.archives[usize::from(models[n].archive)];
        a.path.file_name().map_or_else(String::new, |f| f.to_string_lossy().into_owned())
    };
    let mut table: BTreeMap<(Category, String), usize> = BTreeMap::new();
    let mut unknown: BTreeMap<(String, String, &str), usize> = BTreeMap::new();
    for (n, c) in categories.iter().enumerate() {
        *table.entry((*c, archive(n))).or_default() += 1;
        if *c == Category::Unknown {
            *unknown.entry((archive(n), format!("{:?}", models[n].root), why(facts[n].as_ref(), &library))).or_default() += 1;
        }
    }
    println!("{} models in {} archives", models.len(), opened.archives.len());
    print_table(&table);
    println!("unknown, by archive, root and why:");
    for ((a, r, what), n) in &unknown {
        println!("    {a:<30} {r:<11} {what:<36} {n:>8}");
    }
    let skeletons = facts.iter().flatten().filter(|f| f.bones > 0).count();
    let shader = facts.iter().flatten().filter(|f| f.animal_shader).count();
    println!("models with a skeleton: {skeletons}; with an animal shader: {shader} (shader names read: {})", shaders.len());
    Ok(())
}

fn print_table(table: &BTreeMap<(Category, String), usize>) {
    let mut last = None;
    for ((c, a), n) in table {
        if last != Some(*c) {
            let total: usize = table.iter().filter(|((k, _), _)| k == c).map(|(_, n)| n).sum();
            println!("{:<26} {total:>8}", c.name());
            last = Some(*c);
        }
        println!("    {a:<30} {n:>8}");
    }
}

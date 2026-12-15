//! `vicegripz names <dump dir>`: gathers the dictionary of names
//! (`vg_content::names`, kept in the cache folder) and says how
//! much of the world it names: scenario types and their activity
//! groups, archetypes, and the player interactables by category and
//! firmness. Prints counts; no name is printed but the root elements of
//! the XML payloads that name things (and, with `VG_NAMES_TOP=<n>`, the
//! most placed archetypes of each interactable category).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::Ordering;

use anyhow::{Result, anyhow};
use vg_content::activity::{self, Group};
use vg_content::category::{self, Category, Uses};
use vg_content::gather::{self, Progress};
use vg_content::names::Names;
use vg_content::usable::{self, Firmness};
use vg_content::world::{Opened, World};

/// Threads that read the payloads.
const READERS: usize = 3;

/// Gathers (or reads) the names, telling how far every few seconds.
fn gathered(path: &Path, cache: &Path, opened: &Opened) -> Result<Names> {
    let progress = Progress::default();
    let names = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !progress.stop.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_secs(5));
                let (done, total) = (progress.done.load(Ordering::Relaxed), progress.total.load(Ordering::Relaxed));
                if total > 0 && done < total {
                    eprintln!("  {done} of {total} payloads read");
                }
            }
        });
        let found = gather::open(path, cache, &opened.archives, &opened.world, READERS, &progress);
        progress.stop.store(true, Ordering::Relaxed);
        found
    })?;
    names.ok_or_else(|| anyhow!("stopped"))
}

fn share(part: usize, whole: usize) -> f64 {
    100.0 * part as f64 / whole.max(1) as f64
}

pub fn run(path: &Path, cache: &Path) -> Result<()> {
    let opened = vg_content::world::open(cache, path, |_, _, _| true)?;
    let started = std::time::Instant::now();
    let names = gathered(path, cache, &opened)?;
    println!("Names in {:.1} s: {} entries (each name once per way it is hashed)", started.elapsed().as_secs_f32(), names.dictionary.len());
    println!("  read: {} XML, {} text, {} model images, {} directories with extensions", names.read[0], names.read[1], names.read[2], names.read[3]);
    let index = &opened.world.index;
    let mut archetypes: HashMap<u32, usize> = HashMap::new();
    for p in &index.placements {
        *archetypes.entry(p.model).or_default() += 1;
    }
    let named_archetypes = archetypes.keys().filter(|h| names.dictionary.lower(**h).is_some()).count();
    println!("Archetypes placed: {} of {} named", named_archetypes, archetypes.len());
    let [model, xml, text, composed, member] = names.dictionary.by_source();
    println!("  names by source (lower case): models {model}, XML {xml}, text {text}, composed {composed}, native table members {member}");
    let types: std::collections::HashSet<u32> = names.carried.iter().flat_map(|c| c.extensions.iter().copied()).collect();
    println!("  extension types carried: {}, named {}", types.len(), types.iter().filter(|h| names.dictionary.exact(**h).is_some()).count());
    print_points(&opened.world, &names);
    print_people(path, &opened, &names);
    print_references(&names);
    let uses = usable::usables(&names, archetypes.keys().copied());
    print_uses(&opened.world, &names, &uses);
    if let Some(top) = std::env::var("VG_NAMES_TOP").ok().and_then(|v| v.parse::<usize>().ok()) {
        print_top(&names, &uses, &archetypes, top);
    }
    print_extensions(&names, &archetypes);
    let with_points = names.carried.iter().filter(|c| !c.scenarios.is_empty()).count();
    println!("Archetypes whose records carry extensions: {} ({} with scenario points)", names.carried.len(), with_points);
    Ok(())
}

/// How many props the scenario types list, how many of the world's
/// points place one, and how many of those props' models are found.
fn print_point_props(world: &World, names: &Names) {
    let types: std::collections::HashSet<u32> = names.point_props.iter().map(|p| p.scenario).collect();
    let placing = world.index.points.iter().filter(|p| types.contains(&p.scenario));
    let (mut points, mut props, mut found) = (0, 0, 0);
    for point in placing {
        points += 1;
        for prop in names.props_of(point.scenario) {
            props += 1;
            found += usize::from(world.model(prop.model).is_some());
        }
    }
    println!("Scenario props: {} records of {} types; {points} points place {props}, {found} of whose models are found", names.point_props.len(), types.len());
}

/// The people the model sets place at points (`vg_content::people`):
/// the sets' and profiles' counts, how many set people dress as a
/// character the assembly knows, and how many points name a set of
/// people (read through the native tables: needs the workspace).
fn print_people(path: &Path, opened: &Opened, names: &Names) {
    let Some(workspace) = vg_content::sealed::workspace() else {
        println!("People: no workspace (VG_RPF9_WORKSPACE) to read the model sets through");
        return;
    };
    let people = vg_content::people::People::read_native(&workspace, &path.join("data.rpf"));
    let persons: usize = people.sets.values().map(Vec::len).sum();
    println!("People: {} sets of {persons} people, {} profiles", people.sets.len(), people.profiles.len());
    let Some(archive) = characters_archive(opened, names) else {
        println!("  no archive of character parts");
        return;
    };
    let catalogue = vg_content::wardrobe::Wardrobe::read(archive.file.bytes(), &archive.items).outfits;
    let models = vg_content::people::ModelsByAsset::of(&catalogue);
    let mut characters: HashMap<String, usize> = HashMap::new();
    let mut dressed = 0;
    for person in people.sets.values().flatten() {
        if let Some(p) = people.dress(person.profile, 0, &catalogue, &models, &names.dictionary) {
            dressed += 1;
            *characters.entry(p.character()).or_default() += 1;
        }
    }
    println!("  {dressed} of {persons} set people dress, as {} characters", characters.len());
    print_people_points(opened, &people);
}

/// How many of the world's points name a model set, and a set of people.
fn print_people_points(opened: &Opened, people: &vg_content::people::People) {
    let mut by_directory: BTreeMap<(u8, u32), Vec<[f32; 3]>> = BTreeMap::new();
    for p in &opened.world.index.points {
        by_directory.entry((p.archive, p.item)).or_default().push(p.position);
    }
    let (mut with_set, mut of_people) = (0, 0);
    for ((archive, item), positions) in by_directory {
        let Some(archive) = opened.archives.get(usize::from(archive)) else {
            continue;
        };
        let Ok(Some(system)) = vg_content::image::load_system(archive.file.bytes(), &archive.items, item as usize) else {
            continue;
        };
        for position in positions {
            let set = vg_content::marks::point_details(&system, position).map_or(0, |d| d.model_set);
            with_set += usize::from(set != 0);
            of_people += usize::from(people.sets.contains_key(&set));
        }
    }
    println!("  points: {} in all, {with_set} name a model set, {of_people} a set of people", opened.world.index.points.len());
}

/// The archive that holds the most character parts (by their names).
fn characters_archive<'a>(opened: &'a Opened, names: &Names) -> Option<&'a vg_content::world::Archive> {
    let mut counts: HashMap<u8, usize> = HashMap::new();
    for m in &opened.world.index.models {
        if names.dictionary.lower(m.name).is_some_and(|n| vg_content::assembly::split_part(n).is_some()) {
            *counts.entry(m.archive).or_default() += 1;
        }
    }
    let (archive, _) = counts.into_iter().max_by_key(|(_, n)| *n)?;
    opened.archives.get(usize::from(archive))
}

/// How many scenario types and points are named, and the points by
/// activity group.
fn print_points(world: &World, names: &Names) {
    let defined: std::collections::HashSet<u32> = world.index.points.iter().map(|p| p.scenario).filter(|&t| names.scenario_file(t).is_some()).collect();
    let defined_points = world.index.points.iter().filter(|p| defined.contains(&p.scenario)).count();
    println!("Scenario types defined in the scenario info files: {} ({} points, {:.1}%)", defined.len(), defined_points, share(defined_points, world.index.points.len()));
    print_point_props(world, names);
    let points = &world.index.points;
    let mut types: HashMap<u32, usize> = HashMap::new();
    for p in points {
        *types.entry(p.scenario).or_default() += 1;
    }
    let named: Vec<usize> = types.iter().filter(|(h, _)| names.dictionary.lower(**h).is_some()).map(|(_, n)| *n).collect();
    let named_points: usize = named.iter().sum();
    println!(
        "Scenario types: {} of {} named ({:.1}%); points of a named type: {named_points} of {} ({:.1}%)",
        named.len(),
        types.len(),
        share(named.len(), types.len()),
        points.len(),
        share(named_points, points.len())
    );
    let mut groups: BTreeMap<Group, (usize, usize)> = BTreeMap::new();
    for (&t, &n) in &types {
        let g = groups.entry(activity::of(t, names).group).or_default();
        g.0 += 1;
        g.1 += n;
    }
    println!("Scenario points by activity group (types, points):");
    for (g, (t, n)) in &groups {
        println!("  {:<24} {t:>6} {n:>8} ({:.1}%)", g.name(), share(*n, points.len()));
    }
}

/// The XML payloads that name archetypes or scenario types, by root.
fn print_references(names: &Names) {
    let mut roots: BTreeMap<String, usize> = BTreeMap::new();
    for r in &names.references {
        let root = names.dictionary.exact(r.root).map_or_else(|| format!("{:08x}", r.root), str::to_owned);
        *roots.entry(root).or_default() += 1;
    }
    println!("XML payloads that name archetypes or scenario types ({} references):", names.references.len());
    for (root, n) in &roots {
        println!("  {root:<48} {n:>6}");
    }
}

/// Placements of each interactable category by firmness, and the marks
/// (extension types, scenario points) behind the marked ones.
fn print_uses(world: &World, names: &Names, uses: &Uses) {
    let mut marks: BTreeMap<(Category, String), usize> = BTreeMap::new();
    let mut kinds: BTreeMap<(Category, Firmness), usize> = BTreeMap::new();
    for p in &world.index.placements {
        let what = category::of(world, p, false, Some(uses));
        let firmness = match what {
            Category::Door | Category::Ladder => Some(Firmness::Firm),
            _ => category::usable(world, p, Some(uses)).filter(|u| category::of_use(u) == what).map(usable::Usable::firmness),
        };
        if let Some(f) = firmness {
            *kinds.entry((what, f)).or_default() += 1;
        }
        let why = category::usable(world, p, Some(uses)).filter(|u| category::of_use(u) == what).map(|u| &u.why);
        let mark = match why {
            Some(usable::Why::Extension(e, n, share)) => {
                let name = names.dictionary.exact(*e).map_or_else(|| format!("{e:08x}"), str::to_owned);
                Some(format!("{name} ({n} carriers, {:.0}% named so)", share * 100.0))
            }
            Some(usable::Why::Points(..)) => Some("scenario points".to_owned()),
            _ => None,
        };
        if let Some(m) = mark {
            *marks.entry((what, m)).or_default() += 1;
        }
    }
    println!("Player interactables by category and firmness (placements):");
    for ((c, f), n) in &kinds {
        println!("  {:<42} {:<40} {n:>8}", c.name(), f.text());
    }
    println!("The marks behind them (placements):");
    for ((c, m), n) in &marks {
        println!("  {:<42} {m:<60} {n:>8}", c.name());
    }
}

/// Each extension type the archetypes carry: by name where the dictionary
/// has one, the archetypes that carry it and their placements.
fn print_extensions(names: &Names, archetypes: &HashMap<u32, usize>) {
    let mut by: HashMap<u32, (usize, usize)> = HashMap::new();
    for c in &names.carried {
        for e in &c.extensions {
            let n = by.entry(*e).or_default();
            n.0 += 1;
            n.1 += archetypes.get(&c.archetype).copied().unwrap_or(0);
        }
    }
    let mut rows: Vec<(u32, (usize, usize))> = by.into_iter().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1.1));
    println!("Extension types carried (archetypes, placements):");
    for (e, (n, placed)) in rows {
        let name = names.dictionary.exact(e).map_or_else(|| format!("{e:08x}"), str::to_owned);
        println!("  {name:<44} {n:>7} {placed:>9}");
    }
}

/// The `top` most placed archetypes of each interactable category.
fn print_top(names: &Names, uses: &Uses, archetypes: &HashMap<u32, usize>, top: usize) {
    let mut by: BTreeMap<(Category, Firmness), Vec<(usize, u32)>> = BTreeMap::new();
    for (a, u) in uses {
        by.entry((category::of_use(u), u.firmness())).or_default().push((archetypes.get(a).copied().unwrap_or(0), *a));
    }
    for ((c, f), mut list) in by {
        list.sort_unstable_by(|x, y| y.cmp(x));
        let shown: Vec<String> = list.iter().take(top).map(|(n, a)| format!("{} {n}", names.dictionary.lower(*a).unwrap_or("?"))).collect();
        println!("  {} / {}: {}", c.name(), f.text(), shown.join(", "));
    }
}

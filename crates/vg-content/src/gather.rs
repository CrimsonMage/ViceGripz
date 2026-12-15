//! The pass that gathers the names of a world (`names.rs`): every plain
//! XML and text payload of every scanned archive under a folder, every
//! model's image (its stated name), and the directories that define
//! archetypes or entities with extensions (what they carry). Read on a
//! few threads; the result is kept in the cache folder, keyed by the
//! archives' sizes and times, and read from there the next time.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::Error;
use crate::map::Mapped;
use crate::names::{self, Carried, Collector, Names, Reference, Source};
use crate::scan::{self, Item, Kind};
use crate::world::{Archive, World};

/// The archives of `root` (one archive, or every one under a folder)
/// whose scan is complete, in order.
pub fn scanned(cache: &Path, root: &Path) -> Result<Vec<PathBuf>, Error> {
    let files = if root.is_dir() { crate::stats::files(root)? } else { vec![root.to_path_buf()] };
    let mut out = Vec::new();
    for f in files {
        if crate::Kind::of_file(&f)? == crate::Kind::Archive && scan::load(cache, &f)?.is_some_and(|i| i.complete()) {
            out.push(f);
        }
    }
    Ok(out)
}

/// One piece of the pass.
#[derive(Clone, Copy)]
enum Job {
    /// A payload of the archive with this number in the pass's list.
    Payload(usize, usize),
    /// The images of models, a group of the world's model list.
    Models(usize),
}

/// What one thread found.
#[derive(Default)]
struct Found {
    collector: Collector,
    references: Vec<Reference>,
    carried: Vec<Carried>,
    read: [u64; 4],
}

/// Bytes of an XML or text payload read at most.
const TEXT_LIMIT: usize = 64 << 20;

/// Whether a directory's first page describes archetype or entity
/// records and an extension type: worth loading for what they carry.
fn carries(first: &[u8]) -> bool {
    let Some(structs) = crate::schema::structs_in(first) else {
        return false;
    };
    let records = ["CBaseArchetypeDef", "CTimeArchetypeDef", "CMloArchetypeDef", "CEntityDef"].map(crate::schema::hash);
    structs.iter().any(|s| records.contains(&s.name)) && structs.iter().any(|s| s.has("offsetPosition"))
}

fn payload(file: &Mapped, items: &[Item], at: usize, wanted: &dyn Fn(u32) -> bool, found: &mut Found) {
    let item = &items[at];
    match item.kind {
        Kind::Xml | Kind::Text => {
            let read = scan::read(file.bytes(), item, TEXT_LIMIT);
            file.release(item.offset, item.size);
            let Ok(bytes) = read else {
                return;
            };
            if item.kind == Kind::Text && !names::is_text(&bytes) {
                return;
            }
            let xml = item.kind == Kind::Xml || bytes.contains(&b'<');
            let source = if xml { Source::Xml } else { Source::Text };
            found.collector.add_text(&bytes, source);
            if xml {
                found.references.extend(names::references(&bytes, wanted));
            }
            found.read[usize::from(!xml)] += 1;
        }
        Kind::Directory if item.packed => {
            let first = scan::streams(file.bytes(), &Item { count: 1, ..*item });
            if !first.ok().and_then(|f| f.into_iter().next()).is_some_and(|f| carries(&f)) {
                // Its first page only was read: let it go.
                file.release(item.offset, item.size);
                return;
            }
            if let Ok(Some(system)) = crate::image::load_system(file.bytes(), items, at) {
                found.carried.extend(crate::marks::carried(&system));
                found.read[3] += 1;
            }
            release(file, items, at);
        }
        _ => {}
    }
}

/// Lets the mapped pages of the image at `at` go.
fn release(file: &Mapped, items: &[Item], at: usize) {
    if let Some(range) = crate::image::group(items, at) {
        let (first, last) = (items[range.start], items[range.end - 1]);
        file.release(first.offset, last.offset + last.size - first.offset);
    }
}

/// The stated names of the models of one image.
fn models(archives: &[Archive], world: &World, group: &[u32], found: &mut Found) {
    let models = &world.index.models;
    let Some(first) = group.first().map(|&n| models[n as usize]) else {
        return;
    };
    let Some(archive) = archives.get(usize::from(first.archive)) else {
        return;
    };
    let system = crate::image::load_system(archive.file.bytes(), &archive.items, first.item as usize);
    release(&archive.file, &archive.items, first.item as usize);
    let Ok(Some(system)) = system else {
        return;
    };
    found.read[2] += 1;
    for &n in group {
        let entry = &models[n as usize];
        let name = crate::model::drawable_name(&system, entry.at as usize)
            .or_else(|| (entry.root == crate::model::Root::Fragment).then(|| crate::model::drawable_name(&system, 0)).flatten());
        if let Some(name) = name {
            let stem = name.rfind(".#").filter(|d| d + 4 == name.len()).map_or(name.as_str(), |d| &name[..d]);
            found.collector.add(stem, Source::Model);
        }
    }
}

/// How far a pass is, and a way to stop it.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub stop: AtomicBool,
}

/// Gathers the names of the world `world` (its model images in
/// `archives`) from the scanned archives `files`, on `threads` threads.
/// `None` if stopped.
pub fn build(files: &[PathBuf], cache: &Path, archives: &[Archive], world: &World, threads: usize, progress: &Progress) -> Result<Option<Names>, Error> {
    let mut opened = Vec::new();
    for f in files {
        if let Some(index) = scan::load(cache, f)? {
            opened.push((Mapped::open(f)?, index.items));
        }
    }
    let groups = crate::catalogue::images(&world.index.models);
    let mut jobs: Vec<Job> = (0..groups.len()).map(Job::Models).collect();
    for (a, (_, items)) in opened.iter().enumerate() {
        let worth = |i: &Item| matches!(i.kind, Kind::Xml | Kind::Text) || (i.kind == Kind::Directory && i.packed);
        jobs.extend(items.iter().enumerate().filter(|(_, i)| worth(i)).map(|(n, _)| Job::Payload(a, n)));
    }
    progress.total.store(jobs.len(), Ordering::Relaxed);
    // What an XML payload may name: archetypes and scenario types.
    let index = &world.index;
    let wanted: HashSet<u32> = index
        .placements
        .iter()
        .map(|p| p.model)
        .chain(index.archetypes.iter().map(|a| a.name))
        .chain(index.points.iter().map(|p| p.scenario))
        .collect();
    let wanted = |h: u32| wanted.contains(&h);
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                let mut found = Found::default();
                while let Some(&job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)).filter(|_| !progress.stop.load(Ordering::Relaxed)) {
                    match job {
                        Job::Payload(a, n) => payload(&opened[a].0, &opened[a].1, n, &wanted, &mut found),
                        Job::Models(g) => models(archives, world, &groups[g], &mut found),
                    }
                    progress.done.fetch_add(1, Ordering::Relaxed);
                }
                if let Ok(mut r) = results.lock() {
                    r.push(found);
                }
            });
        }
    });
    if progress.stop.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let mut all = Found::default();
    for f in results.into_inner().unwrap_or_default() {
        all.collector.merge(f.collector);
        all.references.extend(f.references);
        all.carried.extend(f.carried);
        for (a, b) in all.read.iter_mut().zip(f.read) {
            *a += b;
        }
    }
    let mut names = Names {
        dictionary: all.collector.finish(),
        references: all.references,
        carried: names::merge_carried(all.carried),
        read: all.read,
        scenario_files: Vec::new(),
        point_props: Vec::new(),
    };
    names.settle();
    Ok(Some(names))
}

/// The names of the world under `root`: read from the cache folder, or
/// gathered there.
pub fn open(root: &Path, cache: &Path, archives: &[Archive], world: &World, threads: usize, progress: &Progress) -> Result<Option<Names>, Error> {
    let files = scanned(cache, root)?;
    let path = names::locate(cache, &files);
    let mut names = match names::load(&path) {
        Some(names) => names,
        None => {
            let Some(names) = build(&files, cache, archives, world, threads, progress)? else {
                return Ok(None);
            };
            names
        }
    };
    // Kept dictionaries from before the composed names get them once
    // (an older reader takes them as words of a text payload); with the
    // native table reader's workspace set, the members it gives are
    // harvested once (a mark beside the dictionary says so).
    let harvested = path.with_extension("harvested");
    let harvest = crate::sealed::workspace().is_some() && !harvested.is_file();
    let scenarios = path.with_extension("scenarios");
    // The types' props came after the files: a dictionary kept before
    // them reads the definitions again once.
    let scenario_props = path.with_extension("scenario-props");
    let defining = crate::sealed::workspace().filter(|_| !scenarios.is_file() || !scenario_props.is_file());
    if !names.dictionary.has_composed() || !path.is_file() || harvest || defining.is_some() {
        if harvest {
            harvest_members(&mut names, cache, &files, archives);
        }
        if let Some(workspace) = &defining {
            let wanted: HashSet<u32> = world.index.points.iter().map(|p| p.scenario).collect();
            let mut props = Vec::new();
            names.scenario_files = crate::scenario_info::read(workspace, &files, &wanted, &mut names, &mut props);
            names.point_props = props;
        }
        compose_names(&mut names, world);
        std::fs::create_dir_all(cache)?;
        names::save(&path, &names)?;
        if harvest {
            std::fs::write(&harvested, b"")?;
        }
        if defining.is_some() {
            std::fs::write(&scenarios, b"")?;
            std::fs::write(&scenario_props, b"")?;
        }
    }
    Ok(Some(names))
}

/// Largest member read for its names.
const MEMBER_LIMIT: u64 = 256 << 20;

/// What the native table reader gives that the scan does not: the names
/// in every member no payload of the scan starts in (scripts, data in the
/// title's binary form, XML; each a text payload's tokens), and what the
/// sealed directories' archetypes carry (`sealed.rs`).
fn harvest_members(names: &mut Names, cache: &Path, files: &[PathBuf], archives: &[Archive]) {
    let Some(workspace) = crate::sealed::workspace() else {
        return;
    };
    let mut collector = Collector::default();
    for file in files {
        let Ok(Some(index)) = scan::load(cache, file) else {
            continue;
        };
        let Some((reader, archive)) = crate::sealed::open(&workspace, file) else {
            continue;
        };
        let mut members = Vec::new();
        crate::sealed::members(&archive, "", &mut members);
        let starts: Vec<u64> = index.items.iter().map(|i| i.offset).collect();
        for m in members.iter().filter(|m| !crate::sealed::scanned(&starts, m) && m.stored <= MEMBER_LIMIT) {
            let mut bytes = Vec::new();
            if crate::sealed::read(&reader, file, &m.id, &mut bytes) {
                collector.add_text(&bytes, Source::Member);
            }
        }
    }
    names.dictionary.absorb(&collector.finish());
    let mut carried = std::mem::take(&mut names.carried);
    for a in archives {
        if let Ok(systems) = crate::sealed::systems(cache, &a.path, a.file.bytes(), &a.items, &mut |_| true) {
            carried.extend(systems.iter().flat_map(|(_, s)| crate::marks::carried(s)));
        }
    }
    names.carried = names::merge_carried(carried);
    names.settle();
}

/// Names composed of the words of the plain payloads (`compose.rs`): for
/// the world's scenario types they do not name, and for the extension
/// types the archetypes carry.
fn compose_names(names: &mut Names, world: &World) {
    let written: Vec<String> = names.dictionary.lower_names().map(str::to_owned).collect();
    let lowered: Vec<String> = written.iter().map(|n| n.to_ascii_lowercase()).collect();
    let identifiers: Vec<&str> = lowered.iter().map(String::as_str).collect();
    let wanted: HashSet<u32> = world.index.points.iter().map(|p| p.scenario).filter(|&h| names.dictionary.lower(h).is_none()).collect();
    // The heads: the activity keywords, and the first words of the types
    // the plain payloads name.
    let named: HashSet<String> = world
        .index
        .points
        .iter()
        .filter_map(|p| names.dictionary.lower(p.scenario))
        .filter_map(|n| n.split('_').next().map(str::to_ascii_lowercase))
        .collect();
    let mut heads = crate::activity::keywords();
    let mut extra: Vec<&str> = named.iter().map(String::as_str).filter(|h| !heads.contains(h)).collect();
    extra.sort_unstable();
    heads.extend(extra);
    if !wanted.is_empty() {
        let composed = crate::compose::names(&identifiers, &heads, &wanted);
        names.dictionary.add_composed(&composed);
    }
    let types: HashSet<u32> = names.carried.iter().flat_map(|c| c.extensions.iter().copied()).filter(|&h| names.dictionary.exact(h).is_none()).collect();
    let written: Vec<&str> = written.iter().map(String::as_str).collect();
    let composed = crate::compose::type_names(&written, "CExtensionDef", &types);
    names.dictionary.add_composed_types(&composed);
}

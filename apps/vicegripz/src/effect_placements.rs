//! `vicegripz effect-placements <levels.rpf> --world=x,y,r [--data
//! <data.rpf>]`: the ambient particle effects a region of the world
//! places (`vg_content::effects::placed`): how many, how long the placing
//! took, the distinct effects with their counts (named by the effect
//! library), and a few with their places. Prints to the terminal only.

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use anyhow::{Result, anyhow};
use vg_content::effects::{self, EntityInfo, Library, ParticleExtensions, PlacedEffect, Source, entity_info, extension::fx_type};
use vg_content::map::Mapped;

/// Examples printed.
const EXAMPLES: usize = 8;

/// Places the ambient effects of the region `[x, y, radius]` of the
/// world of `file`, the entity effect info and library read from `data`
/// (default: `data.rpf` beside `file`).
pub fn run(file: &Path, cache: &Path, [x, y, radius]: [f32; 3], data: Option<&Path>) -> Result<()> {
    let started = Instant::now();
    let opened = vg_content::world::open(cache, file, |_, _, _| true)?;
    println!("world: {} placements, {} interior instances ({:.1} s)", opened.world.index.placements.len(), opened.world.index.instances.len(), started.elapsed().as_secs_f32());
    let started = Instant::now();
    let extensions = ParticleExtensions::of_world(cache, &opened.archives)?;
    let [archetypes, entities, interior] = extensions.counts();
    println!("particle effect extensions: {archetypes} of archetypes, {entities} of map entities, {interior} of interiors' entities ({:.1} s)", started.elapsed().as_secs_f32());
    print_fx_types(&extensions);
    let data = data.map_or_else(|| file.with_file_name("data.rpf"), Path::to_path_buf);
    let (info, library) = read_data(cache, &data)?;
    let started = Instant::now();
    let placed = effects::ambient_in_region(&opened.world, &extensions, &info, [x, y], radius);
    let took = started.elapsed();
    println!("\nambient effects within {radius} m of ({x}, {y}): {} (placed in {:.2} ms)", placed.len(), took.as_secs_f64() * 1000.0);
    print_sources(&placed);
    print_distinct(&placed, &library);
    print_examples(&placed, &library);
    Ok(())
}

/// The entity effect info and the effect library of `data`.
fn read_data(cache: &Path, data: &Path) -> Result<(EntityInfo, Library)> {
    let index = crate::items::index_of(cache, data)?;
    let mapped = Mapped::open(data)?;
    let info = entity_info::find(cache, data, mapped.bytes(), &index.items).ok_or_else(|| anyhow!("{}: no entity effect info found", data.display()))?;
    let others: Vec<String> = info.maps.iter().map(|m| m.len().to_string()).collect();
    println!("entity effect info: {} ambient entries; entries per map: {}", info.ambient.len(), others.join(", "));
    let library = effects::read_archive(mapped.bytes(), &index.items);
    println!("effect library: {} lists", library.lists.len());
    Ok((info, library))
}

/// The records per `fxType`, over every owner.
fn print_fx_types(extensions: &ParticleExtensions) {
    let all = extensions.archetypes.values().flatten().chain(extensions.entities.iter().map(|(_, r)| r)).chain(extensions.interior.values().flatten());
    let mut counts: HashMap<i32, usize> = HashMap::new();
    for record in all {
        *counts.entry(record.fx_type).or_default() += 1;
    }
    let mut counts: Vec<(i32, usize)> = counts.into_iter().collect();
    counts.sort_unstable();
    let named = |t: i32| match t {
        fx_type::AMBIENT => "ambient",
        fx_type::COLLISION => "collision",
        fx_type::SHOT => "shot",
        fx_type::BREAK => "break",
        fx_type::DESTROY => "destroy",
        fx_type::IN_WATER => "in water",
        _ => "other",
    };
    let line: Vec<String> = counts.iter().map(|(t, n)| format!("{t} {} {n}", named(*t))).collect();
    println!("records by fxType: {}", line.join(", "));
}

/// How many effects each kind of owner placed.
fn print_sources(placed: &[PlacedEffect]) {
    let mut counts = [0usize; 4];
    for effect in placed {
        counts[match effect.source {
            Source::Archetype { .. } => 0,
            Source::Interior { .. } => 1,
            Source::Entity { .. } => 2,
            Source::InteriorEntity { .. } => 3,
        }] += 1;
    }
    println!("  by owner: archetypes {}, interiors {}, map entities {}, interiors' entities {}", counts[0], counts[1], counts[2], counts[3]);
    let unjoined = placed.iter().filter(|e| e.effect == 0).count();
    println!("  without an entity effect info entry: {unjoined}");
}

/// An effect's name from the library, else its hash.
fn effect_name(library: &Library, effect: u32) -> String {
    match library.effect(effect) {
        Some((_, rule)) => rule.name.clone(),
        None if effect == 0 => "(no entry)".to_owned(),
        None => format!("{effect:08x} (in no list)"),
    }
}

/// The distinct effects, most placed first.
fn print_distinct(placed: &[PlacedEffect], library: &Library) {
    let mut counts: HashMap<u32, (usize, f32)> = HashMap::new();
    for effect in placed {
        let entry = counts.entry(effect.effect).or_insert((0, effect.culling_distance));
        entry.0 += 1;
    }
    let mut counts: Vec<(u32, (usize, f32))> = counts.into_iter().collect();
    counts.sort_by_key(|(effect, (n, _))| (std::cmp::Reverse(*n), *effect));
    println!("\n{} distinct effects:", counts.len());
    println!("{:>8}  {:>6}  effect", "placed", "cull m");
    for (effect, (n, cull)) in counts {
        println!("{n:>8}  {cull:>6.0}  {}", effect_name(library, effect));
    }
}

/// A few effects with their places.
fn print_examples(placed: &[PlacedEffect], library: &Library) {
    println!("\nexamples:");
    for effect in placed.iter().step_by((placed.len() / EXAMPLES).max(1)).take(EXAMPLES) {
        let [x, y, z] = effect.position();
        let hours = effect.fade_hours;
        println!(
            "  ({x:.2}, {y:.2}, {z:.2})  {}  scale {:.2}  probability {}  colour {:08x}  hours {}-{}/{}-{}  {:?}",
            effect_name(library, effect.effect),
            effect.scale,
            effect.probability,
            effect.color,
            hours[0],
            hours[1],
            hours[2],
            hours[3],
            effect.source
        );
    }
}

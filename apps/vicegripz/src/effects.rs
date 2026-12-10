//! `vicegripz effects <data.rpf>`: what the reader of the particle effect
//! library (`vg_content::effects`) finds in a scanned `data.rpf`: per
//! effect list its rule counts and the totals, or with `--effect` one
//! effect's tree (event emitters, emitter rules and their domains,
//! particle rules with their behaviours, curves, textures and shader
//! options), and with `--simulate` the effect played on the CPU
//! (`crate::ptx`). Prints to the terminal only.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Result, anyhow};
use vg_content::effects::{self, Behaviour, Domain, EffectRule, EmitterRule, FxList, KeyframeProperty, Library, ParticleRule, properties};
use vg_content::map::Mapped;
use vg_content::textures::{self, TextureFile};

/// Where the emitter rule's bytes past its curves start (+0x2f0: its
/// flags, printed raw).
const EMITTER_TAIL: usize = 0x2f0;

/// Where the particle rule's bytes past its draw-variable pointers start
/// (+0x3e0: its flags, printed raw; +0x410 is the sort mode).
const PARTICLE_TAIL: usize = 0x3e0;

/// Where the particle texture database lies below the dump's folder.
const VFX_TEXTURES: &str = "data/ttdb/vfx/ttdb_vfx.ttpf";

/// Lists the library, or prints the effect `effect` (a name or a hash),
/// and plays it `simulate` seconds.
pub fn run(file: &Path, cache: &Path, effect: Option<&str>, textures: Option<&Path>, simulate: Option<f32>) -> Result<()> {
    let index = crate::items::index_of(cache, file)?;
    let mapped = Mapped::open(file)?;
    let library = effects::read_archive(mapped.bytes(), &index.items);
    if library.lists.is_empty() {
        return Err(anyhow!("{}: no effect lists found", file.display()));
    }
    let Some(effect) = effect else {
        summary(&library);
        return Ok(());
    };
    let (list, rule) = library.effect(effects::effect_key(effect)).ok_or_else(|| anyhow!("no effect {effect} in any list"))?;
    let default = file.parent().map(|dump| dump.join(VFX_TEXTURES));
    let database = textures.map(Path::to_path_buf).or(default).filter(|p| p.is_file()).and_then(|p| TextureFile::open(&p).ok());
    let texture_library = database.map(|file| textures::Library::of(vec![file]));
    print!("{}", tree(list, rule, texture_library.as_ref()));
    if let Some(seconds) = simulate {
        play(list, rule, seconds);
    }
    Ok(())
}

/// Per list its counts, then the totals and what the rules are made of.
fn summary(library: &Library) {
    println!("{:>8}  {:<28} {:>8} {:>9} {:>10}", "item", "list", "effects", "emitters", "particles");
    for found in &library.lists {
        let list = &found.list;
        println!("{:>8}  {:<28} {:>8} {:>9} {:>10}", found.item, list.name, list.effects.len(), list.emitters.len(), list.particles.len());
    }
    let [effects, emitters, particles] = library.totals();
    println!("{} lists: {effects} effect rules, {emitters} emitter rules, {particles} particle rules", library.lists.len());
    let unread: usize = library.lists.iter().map(|f| f.list.unread).sum();
    println!("rules that did not read: {unread}; images in the library's archive that are no list: {}", library.unread_images);
    let all = || library.lists.iter().map(|f| &f.list);
    let events: usize = all().flat_map(|l| &l.effects).map(|e| e.event_emitters.len()).sum();
    println!("event emitters: {events}");
    let mut draws: BTreeMap<String, usize> = BTreeMap::new();
    let mut behaviours: BTreeMap<String, usize> = BTreeMap::new();
    for particle in all().flat_map(|l| &l.particles) {
        *draws.entry(format!("{:?}", particle.draw)).or_default() += 1;
        for behaviour in &particle.behaviours {
            *behaviours.entry(format!("{:?}", behaviour.kind)).or_default() += 1;
        }
    }
    println!("particle rules by draw kind: {draws:?}");
    sort_modes(all().flat_map(|l| &l.particles));
    println!("behaviours by kind: {behaviours:?}");
}

/// Per sort mode of the particle rules (+0x410) its count and the first
/// few rules' names: smoke and flames have every value, so it is not a
/// blend.
fn sort_modes<'a>(particles: impl Iterator<Item = &'a ParticleRule>) {
    const EXAMPLES: usize = 12;
    let mut by_mode: BTreeMap<u8, (usize, Vec<&str>)> = BTreeMap::new();
    for particle in particles {
        let (count, names) = by_mode.entry(particle.sort_mode).or_default();
        *count += 1;
        if names.len() < EXAMPLES {
            names.push(&particle.name);
        }
    }
    for (mode, (count, names)) in by_mode {
        println!("particle rules of sort mode {mode}: {count}, among them {}", names.join(", "));
    }
}

fn decimals(value: f32) -> String {
    let rounded = (value * 1000.0).round() / 1000.0;
    format!("{rounded}")
}

/// A curve's entries: `[(time, (x, y, z, w)), …]`.
fn entries(property: &KeyframeProperty) -> String {
    let entry = |e: &effects::Keyframe| format!("({}, ({}))", decimals(e.time), e.value.map(decimals).join(", "));
    format!("[{}]", property.entries.iter().map(entry).collect::<Vec<_>>().join(", "))
}

fn property_name(hash: u32) -> String {
    properties::property(hash).map_or_else(|| format!("{hash:08x}"), |p| p.name.to_owned())
}

/// The curves of `keyframes` that have entries, one a line.
fn curves(out: &mut String, keyframes: &[KeyframeProperty], indent: &str) {
    for property in keyframes.iter().filter(|k| !k.is_empty()) {
        let _ = writeln!(out, "{indent}{:<40} {}", property_name(property.hash), entries(property));
    }
}

fn domain(out: &mut String, label: &str, domain: Option<&Domain>, indent: &str) {
    let Some(domain) = domain else {
        let _ = writeln!(out, "{indent}{label}: none");
        return;
    };
    let _ = writeln!(out, "{indent}{label}: {:?} (type {}), version {}", domain.shape, domain.shape_value, decimals(domain.version));
    for (name, property) in properties::DOMAIN_PROPERTIES.iter().zip(&domain.keyframes).filter(|(_, k)| !k.is_empty()) {
        let _ = writeln!(out, "{indent}  {name:<12} {}", entries(property));
    }
}

fn emitter(out: &mut String, rule: &EmitterRule, indent: &str) {
    let tail = rule.raw.get(EMITTER_TAIL..).map(|b| b.iter().map(|x| format!("{x:02x}")).collect::<String>()).unwrap_or_default();
    let _ = writeln!(out, "{indent}emitter rule \"{}\" ({:08x}), version {}, bytes from +0x2f0: {tail}", rule.name, rule.name_hash, decimals(rule.version));
    let inner = format!("{indent}  ");
    domain(out, "creation domain", rule.creation.as_ref(), &inner);
    domain(out, "target domain", rule.target.as_ref(), &inner);
    curves(out, &rule.keyframes, &inner);
}

/// A texture slot's id, and what the texture database says of it.
fn texture(slot: usize, id: u64, library: Option<&textures::Library>) -> String {
    let role = effects::particle::TEXTURE_SLOT_ROLES[slot];
    let held = library.map(|l| match l.find(id) {
        Some((_, e)) => format!(" {}x{} {}", e.width, e.height, vg_content::pixels::format_name(e.format)),
        None => " (not in the particle texture database)".to_owned(),
    });
    format!("slot {slot} {role}: {id:016x}{}", held.unwrap_or_default())
}

fn behaviour(out: &mut String, behaviour: &Behaviour, indent: &str) {
    let last_frame = behaviour.last_frame_id().map(|id| format!(", last frame {id}")).unwrap_or_default();
    let _ = writeln!(out, "{indent}behaviour {:?}{last_frame}", behaviour.kind);
    curves(out, &behaviour.keyframes, &format!("{indent}    "));
}

fn particle(out: &mut String, rule: &ParticleRule, library: Option<&textures::Library>, indent: &str) {
    let frames = rule.frame_count().map(|n| format!(", {n} frames")).unwrap_or_default();
    let _ = writeln!(
        out,
        "{indent}particle rule \"{}\" ({:08x}): {:?} (sort mode {}), start frame {}..{}{frames}",
        rule.name, rule.name_hash, rule.draw, rule.sort_mode, rule.tex_frame_id[0], rule.tex_frame_id[1]
    );
    for (slot, id) in rule.textures.iter().enumerate().filter(|(_, id)| **id != 0) {
        let _ = writeln!(out, "{indent}  {}", texture(slot, *id, library));
    }
    let name = |hash: u32, known: Option<&str>| known.map_or_else(|| format!("{hash:08x}"), str::to_owned);
    let options: Vec<String> = rule.shader_options.iter().map(|o| format!("{}={}", name(o.option, o.option_name()), name(o.value, o.value_name()))).collect();
    let _ = writeln!(out, "{indent}  shader options: {}", options.join(", "));
    if let Some(tail) = rule.raw.get(PARTICLE_TAIL..) {
        let _ = writeln!(out, "{indent}  bytes from +0x3e0: {}", tail.iter().map(|b| format!("{b:02x}")).collect::<String>());
    }
    for b in &rule.behaviours {
        behaviour(out, b, &format!("{indent}  "));
    }
}

/// The curves an evolution list moves: per property its blend mode and
/// each evolution's curve, named, with what drives it.
fn evolutions(out: &mut String, list: Option<&effects::EvolutionList>, indent: &str) {
    let Some(list) = list.filter(|l| l.moves_anything()) else {
        return;
    };
    let names: Vec<&str> = list.evolutions.iter().map(|e| e.name.as_str()).collect();
    let _ = writeln!(out, "{indent}evolutions: {}", names.join(", "));
    for property in &list.properties {
        for curve in property.curves.iter().filter(|c| !c.curve.is_empty()) {
            let name = names.get(curve.evolution).copied().unwrap_or("?");
            let _ = writeln!(out, "{indent}  {:<40} by {name} ({:?}, blend {}): {}", property_name(property.hash), curve.source, property.blend_mode, entries(&curve.curve));
        }
    }
}

/// The tree of effect `rule` of `list`.
fn tree(list: &FxList, rule: &EffectRule, library: Option<&textures::Library>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "effect rule \"{}\" ({:08x}) in list {}, version {}", rule.name, rule.name_hash, list.name, decimals(rule.version));
    let _ = writeln!(
        out,
        "  loops {}, pre-update {} s every {} s, duration {}..{}, playback rate {}..{}, flags {:08x}, culling modes {:08x} {:08x}",
        rule.num_loops,
        decimals(rule.pre_update_time),
        decimals(rule.pre_update_interval),
        decimals(rule.duration[0]),
        decimals(rule.duration[1]),
        decimals(rule.playback_rate[0]),
        decimals(rule.playback_rate[1]),
        rule.flags,
        rule.culling_modes[0],
        rule.culling_modes[1]
    );
    let offset = rule.cull_sphere_offset.map(decimals).join(", ");
    let _ = writeln!(
        out,
        "  cull sphere at ({offset}) radius {}; fade from {} m, culled beyond {} m; LOD evolution {}..{}; evolutions: {}",
        decimals(rule.cull_sphere_radius),
        decimals(rule.fade_distance),
        decimals(rule.cull_distance),
        decimals(rule.lod_evolution[0]),
        decimals(rule.lod_evolution[1]),
        if rule.has_evolutions { "yes" } else { "no" }
    );
    curves(&mut out, &rule.keyframes, "  ");
    evolutions(&mut out, rule.evolutions.as_ref(), "  ");
    for event in &rule.event_emitters {
        let tint = format!("{:08x}..{:08x}", event.colour_tint[0], event.colour_tint[1]);
        let _ = writeln!(
            out,
            "  event emitter: time {}..{}, playback rate {}..{}, zoom {}..{}, tint {tint}",
            decimals(event.ratio[0]),
            decimals(event.ratio[1]),
            decimals(event.playback_rate[0]),
            decimals(event.playback_rate[1]),
            decimals(event.zoom[0]),
            decimals(event.zoom[1])
        );
        evolutions(&mut out, event.evolutions.as_ref(), "    ");
        match list.emitter(event.emitter_rule) {
            Some(rule) => emitter(&mut out, rule, "    "),
            None => {
                let _ = writeln!(out, "    emitter rule \"{}\": not in the list", event.emitter_rule_name);
            }
        }
        match list.particle(event.particle_rule) {
            Some(rule) => particle(&mut out, rule, library, "    "),
            None => {
                let _ = writeln!(out, "    particle rule \"{}\": not in the list", event.particle_rule_name);
            }
        }
    }
    out
}

/// Plays effect `rule` of `list` at the origin for `seconds` at 60
/// steps a second: each step over its first fifth of a second (a
/// one-shot burst lives about that long), each tenth of a second to half
/// a second, then each second (and at the end), its particles, points
/// and batches, and
/// at the end the mean time of a step and of writing the points.
fn play(list: &FxList, rule: &EffectRule, seconds: f32) {
    use crate::ptx::{DrawList, EffectInstance, EffectRules, Environment, System, Transform};
    let started = std::time::Instant::now();
    let mut system = System::default();
    system.place(EffectInstance::new(std::sync::Arc::new(EffectRules::resolve(list, rule)), Transform::at([0.0; 3]), 1));
    println!("played: started (run ahead {} s) in {:.3} ms", decimals(rule.pre_update_time), started.elapsed().as_secs_f64() * 1e3);
    let environment = Environment { wind: crate::wind_table::WindTable::steady([1.0, 0.0, 0.0]), camera: [0.0, -5.0, 1.5] };
    let mut out = DrawList::default();
    let (mut stepping, mut writing) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    let steps = (seconds.max(0.0) * 60.0).round() as u32;
    for step in 1..=steps {
        let started = std::time::Instant::now();
        system.update(1.0 / 60.0, &environment);
        stepping += started.elapsed();
        let started = std::time::Instant::now();
        system.draw_list(&environment, &mut out);
        writing += started.elapsed();
        let early = step <= 12 || (step <= 30 && step % 6 == 0);
        if early || step % 60 == 0 || step == steps {
            let (effects, particles) = system.counts();
            println!("played: {:>5.2} s: {effects} effects, {particles} particles, {} points in {} batches{}", step as f32 / 60.0, out.points.len(), out.batches.len(), reach(&out));
        }
    }
    let per = |d: std::time::Duration| d.as_secs_f64() * 1e6 / f64::from(steps.max(1));
    println!("played: {steps} steps, {:.1} us a step, {:.1} us writing the points", per(stepping), per(writing));
}

/// Where a frame's points lie and how large they are: the box about
/// their pivots and the least and greatest width.
fn reach(out: &crate::ptx::DrawList) -> String {
    let Some(first) = out.points.first() else {
        return String::new();
    };
    let (mut low, mut high) = (first.position, first.position);
    let (mut narrowest, mut widest) = (f32::MAX, 0.0f32);
    for point in &out.points {
        for k in 0..3 {
            low[k] = low[k].min(point.position[k]);
            high[k] = high[k].max(point.position[k]);
        }
        let width = point.extents[0] + point.extents[1];
        (narrowest, widest) = (narrowest.min(width), widest.max(width));
    }
    format!("; pivots from ({:.2}, {:.2}, {:.2}) to ({:.2}, {:.2}, {:.2}), {narrowest:.2} to {widest:.2} m wide", low[0], low[1], low[2], high[0], high[1], high[2])
}

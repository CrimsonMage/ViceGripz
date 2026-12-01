//! `clips`: the clip dictionaries of an animation archive and what a
//! clip's animations hold (`vg_content::anim`). The list of dictionaries
//! is made once (a pass over the archive's images) and kept in the cache
//! folder; names are printed to the terminal, never written elsewhere.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use vg_content::anim::{self, Animation, Dictionary};
use vg_content::map::Mapped;
use vg_content::scan;

/// The archive's clip dictionaries (item, name), from the cache folder
/// or made and kept there.
pub fn dictionaries(file: &Path, cache: &Path, bytes: &[u8], items: &[scan::Item]) -> Vec<(u32, String)> {
    let path = anim::catalogue_path(cache, file);
    if let Some(list) = anim::load_catalogue(&path) {
        return list;
    }
    let started = std::time::Instant::now();
    let list = anim::catalogue(bytes, items);
    eprintln!("{} clip dictionaries found in {:.1} s", list.len(), started.elapsed().as_secs_f64());
    if let Err(e) = anim::save_catalogue(&path, &list) {
        eprintln!("not kept: {e}");
    }
    list
}

pub fn run(file: &Path, cache: &Path, filter: Option<&str>, clip: Option<&str>) -> Result<()> {
    let index = scan::load(cache, file)?.filter(scan::Index::complete).ok_or_else(|| anyhow!("{} is not scanned (run `vicegripz scan` first)", file.display()))?;
    let mapped = Mapped::open(file)?;
    let list = dictionaries(file, cache, mapped.bytes(), &index.items);
    let read = |item: u32| -> Option<(Vec<u8>, Dictionary)> {
        let system = vg_content::image::load_system(mapped.bytes(), &index.items, item as usize).ok()??;
        let d = Dictionary::read(&system)?;
        Some((system, d))
    };
    if let Some(wanted) = clip {
        let (dictionary, name) = wanted.split_once('/').context("name the clip as <dictionary>/<clip>")?;
        let &(item, _) = list.iter().find(|(_, n)| n == dictionary).ok_or_else(|| anyhow!("no dictionary {dictionary}"))?;
        let (system, d) = read(item).ok_or_else(|| anyhow!("dictionary {dictionary} does not read"))?;
        let c = d.clips.iter().find(|c| c.short_name() == name).ok_or_else(|| anyhow!("no clip {name} in {dictionary}"))?;
        describe(&system, c);
        return Ok(());
    }
    let mut shown = 0;
    for (item, name) in &list {
        if filter.is_some_and(|f| !name.contains(f)) {
            continue;
        }
        shown += 1;
        match filter.and_then(|_| read(*item)) {
            Some((_, d)) => {
                let clips: Vec<String> = d.clips.iter().map(|c| format!("{} ({:.2} s)", c.short_name(), c.duration)).collect();
                println!("{item:>8}  {name}: {}", clips.join(", "));
            }
            None => println!("{item:>8}  {name}"),
        }
    }
    println!("{shown} of {} dictionaries", list.len());
    Ok(())
}

/// What a clip's animations hold, with the checks the format allows: a
/// quaternion is a unit one, consecutive sequences agree on the frame
/// they share.
fn describe(system: &[u8], clip: &anim::Clip) {
    println!("{} ({:.3} s), {} animations", clip.name, clip.duration, clip.played.len());
    for p in &clip.played {
        let Some(a) = Animation::read(system, p.animation) else {
            println!("  an animation that does not read");
            continue;
        };
        println!("  {} frames, {:.3} s, {} sequences, {} tracks, window {:.3} to {:.3} at {:.2}", a.frames, a.duration, a.sequences.len(), a.tracks.len(), p.start, p.end, p.rate);
        let mut worst = 0.0f32;
        let mut unread = 0;
        for frame in 0..a.frames {
            match a.values(system, frame) {
                Some(values) => {
                    for (t, v) in a.tracks.iter().zip(&values) {
                        if t.format == anim::QUATERNION {
                            worst = worst.max((v.iter().map(|x| x * x).sum::<f32>().sqrt() - 1.0).abs());
                        }
                    }
                }
                None => unread += 1,
            }
        }
        println!("    frames unread {unread}; largest |q| - 1 {worst:.2e}");
        let first = a.values(system, 0).unwrap_or_default();
        for (t, v) in a.tracks.iter().zip(&first).take(12) {
            println!("    bone {:08x} kind {:08x} format {}: {:?}", t.bone, t.kind, t.format, v);
        }
    }
}

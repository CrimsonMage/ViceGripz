//! The Models view's work off the window's thread: the pass over every
//! model's system segment that gives names, facts and categories
//! (`vg_content::catalogue`), and the reading of a row's triangles
//! once it comes into view.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui;
use vg_content::catalogue::{self, Category, Facts, Placed};
use vg_content::world::ModelEntry;

use super::super::world::Data;

/// What the pass sends as it goes.
pub enum Batch {
    /// The names of the materials' shaders, by hash.
    Shaders(HashMap<u32, String>),
    /// Facts of models, by their number in the world's list.
    Facts(Vec<(u32, Option<Facts>)>),
    /// Every model's category, once all are read.
    Categories(Vec<Category>),
}

/// The pass, running.
pub struct Pass {
    pub done: Arc<AtomicUsize>,
    pub total: usize,
    stop: Arc<AtomicBool>,
    pub batches: Receiver<Batch>,
}

impl Drop for Pass {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Threads that read models' system segments.
const READERS: usize = 3;

/// Starts the pass over the models of `data`; `root` is the dump's
/// folder, whose shader archives name the shaders.
pub fn start(data: Arc<Data>, root: PathBuf, ctx: &egui::Context) -> Pass {
    let groups = catalogue::images(&data.world.index.models);
    let (done, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
    let (send, batches) = channel();
    let pass = Pass {
        done: Arc::clone(&done),
        total: groups.len(),
        stop: Arc::clone(&stop),
        batches,
    };
    let ctx = ctx.clone();
    std::thread::spawn(move || run(&data, &root, groups, &done, &stop, &send, &ctx));
    pass
}

/// The readers' loop: images in turn until all are read or the pass is
/// stopped; the facts kept (names left out) and sent (textures left out).
fn read_groups(data: &Data, groups: &[Vec<u32>], next: &AtomicUsize, animal: &HashSet<u32>, kept: &Mutex<Vec<Option<Facts>>>, progress: (&AtomicUsize, &AtomicBool, &Sender<Batch>, &egui::Context)) {
    let (done, stop, send, ctx) = progress;
    let models = &data.world.index.models;
    loop {
        let n = next.fetch_add(1, Ordering::Relaxed);
        let Some(group) = groups.get(n).filter(|_| !stop.load(Ordering::Relaxed)) else {
            break;
        };
        let archive = &data.archives[usize::from(models[group[0] as usize].archive)];
        let facts = catalogue::image_facts(archive, models, group, animal);
        if let Ok(mut kept) = kept.lock() {
            for (&m, f) in group.iter().zip(&facts) {
                kept[m as usize] = f.clone().map(|f| Facts { name: None, ..f });
            }
        }
        let shown = group.iter().copied().zip(facts.into_iter().map(|f| f.map(|f| Facts { textures: Vec::new(), ..f })));
        if send.send(Batch::Facts(shown.collect())).is_err() {
            break;
        }
        if done.fetch_add(1, Ordering::Relaxed) % 64 == 0 {
            ctx.request_repaint();
        }
    }
}

/// Every model's category from the facts read.
pub fn categories(data: &Data, facts: &[Option<Facts>]) -> Vec<Category> {
    let models = &data.world.index.models;
    let placed = catalogue::placed(&data.world);
    let placed = |n: usize| placed.get(&models[n].name).map_or(Placed::No, |&c| Placed::As(c));
    match &data.library {
        Some(library) => {
            let folders = catalogue::folders(library);
            catalogue::categorize(models, facts, placed, catalogue::folder_of(library, &folders))
        }
        None => catalogue::categorize(models, facts, placed, |_| None),
    }
}

fn run(data: &Data, root: &std::path::Path, groups: Vec<Vec<u32>>, done: &AtomicUsize, stop: &AtomicBool, send: &Sender<Batch>, ctx: &egui::Context) {
    let shaders = vg_content::shaders::names(root);
    let animal: HashSet<u32> = shaders.iter().filter(|(_, n)| n.to_ascii_lowercase().contains("animal")).map(|(h, _)| *h).collect();
    let _ = send.send(Batch::Shaders(shaders));
    let kept: Mutex<Vec<Option<Facts>>> = Mutex::new(vec![None; data.world.index.models.len()]);
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..READERS {
            scope.spawn(|| read_groups(data, &groups, &next, &animal, &kept, (done, stop, send, ctx)));
        }
    });
    if stop.load(Ordering::Relaxed) {
        return;
    }
    let facts = kept.into_inner().unwrap_or_default();
    let _ = send.send(Batch::Categories(categories(data, &facts)));
    ctx.request_repaint();
}

/// Triangles per level of detail of a model, read once its row is seen.
pub struct Details {
    asks: Sender<u32>,
    pub replies: Receiver<(u32, Option<[u32; 4]>)>,
}

/// Threads that read rows' triangles.
const DETAILERS: usize = 2;

fn triangles(data: &Data, entry: &ModelEntry, cache: &mut Option<((u8, u32), vg_content::image::Image)>) -> Option<[u32; 4]> {
    let key = (entry.archive, entry.item);
    if cache.as_ref().is_none_or(|(k, _)| *k != key) {
        let archive = data.archives.get(usize::from(entry.archive))?;
        let image = vg_content::image::load(archive.file.bytes(), &archive.items, entry.item as usize).ok()?;
        *cache = Some((key, image));
    }
    let (_, image) = cache.as_ref()?;
    let drawable = vg_content::model::drawable(&image.system, entry.at as usize)?;
    Some(drawable.levels.each_ref().map(|level| {
        level.iter().filter_map(|g| vg_content::model::triangle_count(image, g)).sum::<usize>() as u32
    }))
}

impl Details {
    pub fn start(data: Arc<Data>, ctx: &egui::Context) -> Details {
        let (asks, wanted) = channel::<u32>();
        let (answer, replies) = channel();
        let wanted = Arc::new(Mutex::new(wanted));
        for _ in 0..DETAILERS {
            let (data, wanted, answer, ctx) = (Arc::clone(&data), Arc::clone(&wanted), answer.clone(), ctx.clone());
            std::thread::spawn(move || {
                let mut cache = None;
                while let Some(n) = wanted.lock().ok().and_then(|w| w.recv().ok()) {
                    let found = data.world.index.models.get(n as usize).and_then(|e| triangles(&data, e, &mut cache));
                    if answer.send((n, found)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Details { asks, replies }
    }

    pub fn ask(&self, model: u32) {
        let _ = self.asks.send(model);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::model::Root;

    #[test]
    fn models_are_grouped_by_their_image() {
        let entry = |archive: u8, item: u32, at: u32| ModelEntry {
            name: 0,
            item,
            root: Root::Dictionary,
            at,
            sphere: [0.0; 4],
            low: [0.0; 3],
            high: [1.0; 3],
            archive,
        };
        let models = [entry(1, 5, 0), entry(0, 9, 0x40), entry(0, 9, 0x10), entry(0, 3, 0)];
        assert_eq!(catalogue::images(&models), [vec![3], vec![2, 1], vec![0]]);
    }
}

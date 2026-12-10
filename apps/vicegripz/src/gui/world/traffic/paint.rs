//! The traffic's paint: each vehicle shown takes one of its model's
//! presets, and the paint records that preset builds (its slot table's
//! paints, `models::assembled::paint`) are made once per model and
//! preset and shared by every vehicle painted so. The blocks lie end to
//! end after the view's own records in the records buffer
//! (`gpu::vehicle_records`); an instance names its block's first word in
//! its tint bytes, which `families/vehicle_paint.wgsl` reads back (a
//! vehicle takes no leaf tint). Nothing is kept per instance.
//!
//! Which preset a vehicle takes is ours (INFERRED): a hash of its spawn
//! (the car's start, the parked point) among its model's presets. The
//! title's spawner expands a variation record per spawn (feed 79 §13;
//! the merge with the base preset and the colour picks are open).
//!
//! Blocks are only ever added (a block keeps its first word while laid,
//! so the instances laid out this frame stay right), until the region
//! is full: then it is laid anew with the blocks wanted lately.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use vg_content::vehicle_colours::{self, Database};

use crate::gui::gpu::vehicle_records::{self, PaintInputs, FLEET_FIRST_WORD, FLEET_WORDS};
use crate::gui::models::assembled::paint;

/// The packs archive, whose nested vehicle metadata holds the presets.
const PACKS_ARCHIVE: &str = "packs.rpf";
/// Blocks made a frame at most (each about a millisecond: the slot
/// table and the writer's words).
const BUILDS_PER_FRAME: usize = 2;
/// The body colours where a preset names none (the view's defaults).
const NO_COLOUR: [f32; 3] = [0.5, 0.5, 0.5];

/// A model and one of its presets (by its number among the model's).
type Key = (String, usize);

/// The traffic's paint records.
#[derive(Default)]
pub struct Paints {
    loading: Option<Receiver<Option<Database>>>,
    database: Option<Arc<Database>>,
    failed: bool,
    /// The blocks made, by model and preset.
    made: HashMap<Key, Arc<Vec<u32>>>,
    /// The blocks laid in the fleet region and their first words.
    laid: HashMap<Key, u32>,
    /// The blocks laid end to end (shared with the GPU's writer).
    fleet: Arc<Vec<u32>>,
    /// The blocks asked for this frame (laid or not).
    wanted: Vec<Key>,
}

impl Paints {
    /// Reads the vehicle metadata once, on a thread of its own.
    fn poll(&mut self, root: &Path, cache: &Path, ctx: &egui::Context) {
        if self.database.is_some() || self.failed {
            return;
        }
        let Some(workspace) = vg_content::sealed::workspace() else {
            self.failed = true;
            return;
        };
        let loading = self.loading.get_or_insert_with(|| {
            let (send, receive) = channel();
            let (cache, packs, ctx): (PathBuf, PathBuf, egui::Context) = (cache.to_path_buf(), root.join(PACKS_ARCHIVE), ctx.clone());
            std::thread::spawn(move || {
                let started = Instant::now();
                let database = vehicle_colours::find_native(&cache, &workspace, &packs);
                eprintln!("traffic: paint presets {} in {:.2} s", if database.is_some() { "read" } else { "not found" }, started.elapsed().as_secs_f64());
                let _ = send.send(database);
                ctx.request_repaint();
            });
            receive
        });
        if let Ok(read) = loading.try_recv() {
            self.loading = None;
            match read {
                Some(database) => self.database = Some(Arc::new(database)),
                None => self.failed = true,
            }
        }
    }

    /// The first word of the records of vehicle `name` spawned as
    /// `spawn`, as the instances' tint bytes (0, the view's own records,
    /// until its block is laid); asks for the block.
    pub fn tint_of(&mut self, name: &str, spawn: u32) -> [u8; 4] {
        let Some(database) = &self.database else {
            return [0; 4];
        };
        let count = database.presets_for(vehicle_colours::key(name)).len();
        if count == 0 {
            return [0; 4];
        }
        let key = (name.to_owned(), preset_of(spawn, count));
        let first = self.laid.get(&key).copied().unwrap_or(0);
        self.wanted.push(key);
        first.to_le_bytes()
    }

    /// Once a frame after the instances are laid out: reads the
    /// metadata, makes a few of the blocks asked for and lays them, and
    /// gives the GPU the region where it changed. `dirt` is the view's.
    pub fn settle(&mut self, (root, cache): (&Path, &Path), ctx: &egui::Context, inputs: &mut PaintInputs, dirt: f32) {
        self.poll(root, cache, ctx);
        let wanted = std::mem::take(&mut self.wanted);
        let Some(database) = self.database.clone() else {
            return;
        };
        let mut built = 0;
        for key in &wanted {
            if self.laid.contains_key(key) {
                continue;
            }
            if !self.made.contains_key(key) {
                if built == BUILDS_PER_FRAME {
                    ctx.request_repaint();
                    continue;
                }
                built += 1;
                let block = block_of(&database, key, dirt);
                self.made.insert(key.clone(), Arc::new(block));
            }
            self.lay(key, &wanted);
        }
        if inputs.fleet.as_ref().is_none_or(|f| !Arc::ptr_eq(f, &self.fleet)) {
            inputs.fleet = Some(Arc::clone(&self.fleet));
        }
    }

    /// Lays block `key` after the others; where the region is full, lays
    /// it anew with the blocks of `wanted` alone, `key`'s among them.
    fn lay(&mut self, key: &Key, wanted: &[Key]) {
        let Some(block) = self.made.get(key) else {
            return;
        };
        if self.fleet.len() + block.len() > FLEET_WORDS {
            self.laid.clear();
            self.fleet = Arc::default();
            self.made.retain(|k, _| wanted.contains(k));
            for k in wanted.iter().filter(|k| *k != key) {
                self.append(k);
            }
        }
        self.append(key);
    }

    /// Adds block `key` at the region's end, where it fits.
    fn append(&mut self, key: &Key) {
        let Some(block) = self.made.get(key) else {
            return;
        };
        if self.laid.contains_key(key) || self.fleet.len() + block.len() > FLEET_WORDS {
            return;
        }
        let first = FLEET_FIRST_WORD + self.fleet.len() as u32;
        let mut fleet = Vec::with_capacity(self.fleet.len() + block.len());
        fleet.extend_from_slice(&self.fleet);
        fleet.extend_from_slice(block);
        self.fleet = Arc::new(fleet);
        self.laid.insert(key.clone(), first);
    }

    /// Blocks made and laid, and the words laid.
    pub fn held(&self) -> (usize, usize, usize) {
        (self.made.len(), self.laid.len(), self.fleet.len())
    }
}

/// Which of a model's `count` presets a vehicle spawned as `spawn`
/// takes (ours: a hash, INFERRED).
fn preset_of(spawn: u32, count: usize) -> usize {
    let mut h = spawn.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h as usize % count
}

/// The records of model and preset `key`, as the Assembled view makes
/// them for that preset.
fn block_of(database: &Database, (name, number): &Key, dirt: f32) -> Vec<u32> {
    let presets = database.presets_for(vehicle_colours::key(name));
    let Some(preset) = presets.get(*number) else {
        return Vec::new();
    };
    let colours = database.resolve(preset);
    let built = Arc::new(paint::built(database, preset, &colours));
    let inputs = paint::inputs(Some(database), Some(&colours), Some(&built), PaintInputs::default());
    let picked = |slot: usize| colours.body[slot].as_ref().map(|p| vehicle_colours::linear_rgb(p.colour));
    let primary = picked(0).unwrap_or(NO_COLOUR);
    let secondary = picked(1).unwrap_or(primary);
    vehicle_records::words_of((primary, secondary), &inputs, dirt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spawn_always_takes_the_same_preset() {
        assert_eq!(preset_of(1234, 7), preset_of(1234, 7));
        assert!((0..1000).all(|s| preset_of(s, 5) < 5));
        let taken: std::collections::HashSet<usize> = (0..200).map(|s| preset_of(s, 5)).collect();
        assert_eq!(taken.len(), 5, "spawns spread over every preset");
    }

    #[test]
    fn a_laid_block_keeps_its_first_word() {
        let mut paints = Paints::default();
        let (a, b) = (("a".to_owned(), 0), ("b".to_owned(), 1));
        paints.made.insert(a.clone(), Arc::new(vec![1; 10]));
        paints.made.insert(b.clone(), Arc::new(vec![2; 20]));
        paints.lay(&a, std::slice::from_ref(&a));
        paints.lay(&b, &[a.clone(), b.clone()]);
        assert_eq!(paints.laid[&a], FLEET_FIRST_WORD);
        assert_eq!(paints.laid[&b], FLEET_FIRST_WORD + 10);
        assert_eq!(paints.fleet.len(), 30);
        assert_eq!(paints.fleet[10], 2);
    }

    #[test]
    fn a_full_region_is_laid_anew_with_the_wanted() {
        let mut paints = Paints::default();
        let (a, b, c) = (("a".to_owned(), 0), ("b".to_owned(), 0), ("c".to_owned(), 0));
        let half = FLEET_WORDS / 2;
        paints.made.insert(a.clone(), Arc::new(vec![1; half]));
        paints.made.insert(b.clone(), Arc::new(vec![2; half]));
        paints.made.insert(c.clone(), Arc::new(vec![3; 10]));
        paints.lay(&a, std::slice::from_ref(&a));
        paints.lay(&b, &[a.clone(), b.clone()]);
        paints.lay(&c, &[b.clone(), c.clone()]);
        assert!(!paints.laid.contains_key(&a), "no longer wanted: dropped");
        assert_eq!(paints.laid[&b], FLEET_FIRST_WORD);
        assert_eq!(paints.laid[&c], FLEET_FIRST_WORD + half as u32);
    }
}

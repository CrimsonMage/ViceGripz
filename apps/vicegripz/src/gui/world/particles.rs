//! The particle effects of the World view: the ambient effects the
//! region's placements carry (`particles/ambient.rs`) and those the
//! self-test places (`fx:<effect>:x:y:z`), played by the CPU simulation
//! (`crate::ptx`) every frame and handed to the view as points, drawn by
//! the sprite renderer (`gpu/particles.rs`).
//!
//! The effect library, the particle textures and the vehicles' effect
//! info (`gui/effect_assets.rs`) and the entity effect info (`data.rpf`)
//! are read once, on a thread, when a region is first shown; the
//! textures a playing effect's batches read are decoded on threads of
//! their own and given to the GPU as they come. The traffic's exhausts
//! (`particles/exhausts.rs`) play here too.

mod ambient;
mod exhausts;

pub(super) use exhausts::Source as ExhaustSource;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use vg_content::effects::{self, EntityInfo};

use crate::gui::effect_assets::{self, EffectAssets, SpriteTextures};
use crate::gui::view3d::View3d;
use crate::gui::world::Data;
use crate::ptx::{DrawList, EffectInstance, EffectRules, Environment, System, Transform};

/// How often the simulation's cost is written to standard error.
const REPORT_EVERY: Duration = Duration::from_secs(5);

/// What is read once: the effect library, the particle textures and the
/// vehicles' effect info, and the entity effect info (which effect each
/// ambient record plays).
struct Loaded {
    assets: EffectAssets,
    info: EntityInfo,
}

/// An effect asked for: its name (or hash) and where.
struct Wanted {
    effect: String,
    at: [f32; 3],
}

#[derive(Default)]
pub(super) struct WorldParticles {
    wanted: Vec<Wanted>,
    loading: Option<Receiver<Option<Loaded>>>,
    loaded: Option<Arc<Loaded>>,
    /// The library could not be read: effects are not played.
    failed: bool,
    system: System,
    placed: u32,
    ambient: ambient::Ambient,
    /// The effects resolved so far by key (`None`: none drawn as sprites).
    resolved: HashMap<u32, Option<Arc<EffectRules>>>,
    /// The sprite textures asked for and come back.
    sprites: SpriteTextures,
    /// The traffic's exhausts, and its vehicles this frame.
    exhausts: exhausts::Exhausts,
    sources: Vec<ExhaustSource>,
    last_step: Option<Instant>,
    /// The simulation's time and frames since the last report.
    spent: Duration,
    frames: u32,
    since: Option<Instant>,
}

impl WorldParticles {
    /// The self-test's step `fx:<effect>:x:y:z`, which places the effect
    /// (its name or hash) at that point; whether `step` was one.
    pub(super) fn smoke_step(&mut self, step: &str) -> bool {
        let parts: Vec<&str> = step.split(':').collect();
        let ["fx", effect, x, y, z] = parts[..] else {
            return false;
        };
        let at = [x, y, z].map(|v| v.parse::<f32>().unwrap_or(0.0));
        println!("{step}: effect {effect} placed at {at:?}");
        self.wanted.push(Wanted { effect: effect.to_owned(), at });
        true
    }

    /// The traffic's vehicles this frame, whose exhausts play.
    pub(super) fn set_exhaust_sources(&mut self, sources: Vec<ExhaustSource>) {
        self.sources = sources;
    }

    /// Whether nothing is being read: a picture can be taken.
    pub(super) fn settled(&self) -> bool {
        self.failed || (self.wanted.is_empty() && self.loaded.is_some() && self.ambient.settled() && self.sprites.settled())
    }

    /// Reads what is wanted, places the region's effects (the region
    /// `circle` of `data`) and those asked for, plays them a frame on and
    /// hands their points to `view`.
    pub(super) fn feed(&mut self, view: &mut View3d, data: &Arc<Data>, (root, cache): (&Path, &Path), circle: ([f32; 2], f32), ctx: &egui::Context) {
        if self.failed {
            view.particles = None;
            return;
        }
        self.poll_library(root, cache, ctx);
        let Some(loaded) = self.loaded.clone() else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        self.ambient.feed(data, cache, &loaded.info, circle, ctx);
        if !self.ambient.settled() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        self.place_wanted(&loaded);
        self.choose_ambient(&loaded, view);
        self.exhausts.feed(&self.sources, &loaded.assets, (&mut self.resolved, &mut self.sprites), (view.camera().eye, view.indoors));
        self.sprites.poll(view);
        self.step(view);
    }

    /// Starts and stops the region's ambient effects by the camera and
    /// the hour, and asks for the textures of those started.
    fn choose_ambient(&mut self, loaded: &Arc<Loaded>, view: &View3d) {
        let resolved = &mut self.resolved;
        let library = &loaded.assets.library;
        let started = self.ambient.choose(view.camera().eye, view.daylight.hour, |key| effect_assets::rules_of(resolved, library, key));
        for rules in started {
            self.sprites.request_rules(&loaded.assets.textures, &rules);
        }
    }

    fn poll_library(&mut self, root: &Path, cache: &Path, ctx: &egui::Context) {
        if self.loaded.is_some() {
            return;
        }
        let loading = self.loading.get_or_insert_with(|| read(root.to_path_buf(), cache.to_path_buf(), ctx.clone()));
        let Ok(read) = loading.try_recv() else {
            return;
        };
        self.loading = None;
        match read {
            Some(loaded) => self.loaded = Some(Arc::new(loaded)),
            None => self.failed = true,
        }
    }

    /// Starts the effects asked for, and asks for their textures.
    fn place_wanted(&mut self, loaded: &Arc<Loaded>) {
        for wanted in std::mem::take(&mut self.wanted) {
            let Some((list, rule)) = loaded.assets.library.effect(effects::effect_key(&wanted.effect)) else {
                eprintln!("particles: no effect {} in the library", wanted.effect);
                continue;
            };
            let rules = Arc::new(EffectRules::resolve(list, rule));
            self.sprites.request_rules(&loaded.assets.textures, &rules);
            let seed = self.placed ^ wanted.at.iter().fold(0u32, |h, v| h.rotate_left(7) ^ v.to_bits());
            self.placed += 1;
            self.system.place(EffectInstance::new(rules, Transform::at(wanted.at), seed));
        }
    }

    /// Plays the effects on by the time since the last frame (at most a
    /// tenth of a second) and hands the view their points.
    fn step(&mut self, view: &mut View3d) {
        let now = Instant::now();
        let dt = self.last_step.map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.1));
        self.last_step = Some(now);
        let environment = Environment { wind: view.wind_table(), camera: view.camera().eye };
        self.system.update(dt, &environment);
        self.ambient.update(dt, &environment);
        self.exhausts.update(dt, &environment);
        let mut list = DrawList::default();
        self.system.draw_list(&environment, &mut list);
        self.ambient.points(&environment, &mut list);
        self.exhausts.points(&environment, &mut list);
        self.note(now.elapsed(), list.points.len());
        view.particles = (!list.points.is_empty()).then(|| Arc::new(list));
    }

    /// Adds a frame's simulation time; writes the mean when it is time.
    fn note(&mut self, spent: Duration, points: usize) {
        self.spent += spent;
        self.frames += 1;
        let since = *self.since.get_or_insert_with(Instant::now);
        if since.elapsed() < REPORT_EVERY {
            return;
        }
        let (effects, particles) = self.system.counts();
        let (ambient, ambient_particles) = self.ambient.counts();
        let (exhausts, exhaust_particles) = self.exhausts.counts();
        eprintln!(
            "particles: {effects} effects placed, {ambient} ambient and {exhausts} vehicle exhausts playing, {} particles, {points} points; CPU simulation and points {:.3} ms a frame over {} frames",
            particles + ambient_particles + exhaust_particles,
            self.spent.as_secs_f64() * 1e3 / f64::from(self.frames.max(1)),
            self.frames
        );
        (self.spent, self.frames, self.since) = (Duration::ZERO, 0, Some(Instant::now()));
    }
}

/// Reads the effect library and the particle textures on a thread.
fn read(root: PathBuf, cache: PathBuf, ctx: egui::Context) -> Receiver<Option<Loaded>> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let loaded = load(&root, &cache).map_err(|e| eprintln!("particles: {e}")).ok();
        let _ = send.send(loaded);
        ctx.request_repaint();
    });
    receive
}

fn load(root: &Path, cache: &Path) -> anyhow::Result<Loaded> {
    let assets = effect_assets::load(root, cache)?;
    let archive = root.join("data.rpf");
    let index = crate::items::index_of(cache, &archive)?;
    let mapped = vg_content::map::Mapped::open(&archive)?;
    let info = effects::entity_info::find(cache, &archive, mapped.bytes(), &index.items).unwrap_or_else(|| {
        eprintln!("particles: {}: no entity effect info; no ambient effects", archive.display());
        EntityInfo::default()
    });
    Ok(Loaded { assets, info })
}

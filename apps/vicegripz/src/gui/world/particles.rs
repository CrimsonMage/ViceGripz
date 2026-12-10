//! The particle effects of the World view: the ambient effects the
//! region's placements carry (`particles/ambient.rs`) and those the
//! self-test places (`fx:<effect>:x:y:z`), played by the CPU simulation
//! (`crate::ptx`) every frame and handed to the view as points, drawn by
//! the sprite renderer (`gpu/particles.rs`).
//!
//! The effect library and the entity effect info (`data.rpf`) and the
//! particle texture database (`data/ttdb/vfx/ttdb_vfx.ttpf`) are read
//! once, on a thread, when a region is first shown; the textures a
//! playing effect's batches read are decoded on threads of their own and
//! given to the GPU as they come.

mod ambient;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use vg_content::effects::{self, EntityInfo};
use vg_content::textures::{Library as TextureLibrary, TextureFile};

use crate::gui::gpu::particles::{SPRITE_SLOTS, SpriteImage};
use crate::gui::view3d::View3d;
use crate::gui::view_textures::{self, Decoded};
use crate::gui::world::Data;
use crate::ptx::{DrawList, EffectInstance, EffectRules, Environment, System, Transform};

/// Where the particle texture database lies below the dump's folder.
const VFX_TEXTURES: &str = "data/ttdb/vfx/ttdb_vfx.ttpf";
/// The largest side a particle texture is read at (texels).
const SPRITE_SIDE: u32 = 1024;
/// How often the simulation's cost is written to standard error.
const REPORT_EVERY: Duration = Duration::from_secs(5);

/// What is read once: the effect library, the entity effect info (which
/// effect each ambient record plays) and the particle textures.
struct Loaded {
    library: effects::Library,
    info: EntityInfo,
    textures: Arc<TextureLibrary>,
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
    /// Textures asked for, and those come back on `decoded`.
    requested: HashSet<u64>,
    decoded: Option<(Sender<(u64, Option<SpriteImage>)>, Receiver<(u64, Option<SpriteImage>)>)>,
    arrived: usize,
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

    /// Whether nothing is being read: a picture can be taken.
    pub(super) fn settled(&self) -> bool {
        self.failed || (self.wanted.is_empty() && self.loaded.is_some() && self.ambient.settled() && self.arrived >= self.requested.len())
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
        self.poll_textures(view);
        self.step(view);
    }

    /// Starts and stops the region's ambient effects by the camera and
    /// the hour, and asks for the textures of those started.
    fn choose_ambient(&mut self, loaded: &Arc<Loaded>, view: &View3d) {
        let resolved = &mut self.resolved;
        let started = self.ambient.choose(view.camera().eye, view.daylight.hour, |key| rules_of(resolved, loaded, key));
        for rules in started {
            self.request(loaded, texture_ids(&rules));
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
            let Some((list, rule)) = loaded.library.effect(effects::effect_key(&wanted.effect)) else {
                eprintln!("particles: no effect {} in the library", wanted.effect);
                continue;
            };
            let rules = Arc::new(EffectRules::resolve(list, rule));
            self.request(loaded, texture_ids(&rules));
            let seed = self.placed ^ wanted.at.iter().fold(0u32, |h, v| h.rotate_left(7) ^ v.to_bits());
            self.placed += 1;
            self.system.place(EffectInstance::new(rules, Transform::at(wanted.at), seed));
        }
    }

    /// Decodes the textures of `ids` not asked for yet, on a thread.
    fn request(&mut self, loaded: &Arc<Loaded>, ids: Vec<u64>) {
        let fresh: Vec<u64> = ids.into_iter().filter(|id| self.requested.insert(*id)).collect();
        if fresh.is_empty() {
            return;
        }
        let (send, _) = self.decoded.get_or_insert_with(channel);
        let (send, textures) = (send.clone(), Arc::clone(&loaded.textures));
        std::thread::spawn(move || {
            for id in fresh {
                let image = view_textures::decode_sprite(&textures, id, SPRITE_SIDE).and_then(|decoded| match decoded {
                    Decoded::Plain { texture, .. } => Some(SpriteImage::Plain(texture)),
                    Decoded::Rgba(image) => Some(SpriteImage::Rgba(image)),
                    Decoded::Cube(_) => None,
                });
                if send.send((id, image)).is_err() {
                    return;
                }
            }
        });
    }

    /// Gives the GPU the textures decoded since the last frame.
    fn poll_textures(&mut self, view: &View3d) {
        let Some((_, receive)) = &self.decoded else {
            return;
        };
        let Ok(mut gpu) = view.gpu.lock() else {
            return;
        };
        while let Ok((id, image)) = receive.try_recv() {
            self.arrived += 1;
            gpu.add_sprite_texture(id, image);
        }
    }

    /// Plays the effects on by the time since the last frame (at most a
    /// tenth of a second) and hands the view their points.
    fn step(&mut self, view: &mut View3d) {
        let now = Instant::now();
        let dt = self.last_step.map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.1));
        self.last_step = Some(now);
        let wind = view.wind.uniform();
        let environment = Environment { wind: [wind[0], wind[1], 0.0], camera: view.camera().eye };
        self.system.update(dt, &environment);
        self.ambient.update(dt, &environment);
        let mut list = DrawList::default();
        self.system.draw_list(&environment, &mut list);
        self.ambient.points(&environment, &mut list);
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
        eprintln!(
            "particles: {effects} effects placed and {ambient} ambient playing, {} particles, {points} points; CPU simulation and points {:.3} ms a frame over {} frames",
            particles + ambient_particles,
            self.spent.as_secs_f64() * 1e3 / f64::from(self.frames.max(1)),
            self.frames
        );
        (self.spent, self.frames, self.since) = (Duration::ZERO, 0, Some(Instant::now()));
    }
}

/// The rules of effect `key`, resolved once into `resolved`; `None`
/// where it has no sprites to draw.
fn rules_of(resolved: &mut HashMap<u32, Option<Arc<EffectRules>>>, loaded: &Loaded, key: u32) -> Option<Arc<EffectRules>> {
    let rules = resolved.entry(key).or_insert_with(|| {
        let (list, rule) = loaded.library.effect(key)?;
        let rules = EffectRules::resolve(list, rule);
        (!rules.events.is_empty()).then(|| Arc::new(rules))
    });
    rules.clone()
}

/// The texture ids `rules`' batches may read.
fn texture_ids(rules: &EffectRules) -> Vec<u64> {
    rules.events.iter().flat_map(|e| SPRITE_SLOTS.map(|slot| e.batch.textures[slot])).filter(|&id| id != 0).collect()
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
    let started = Instant::now();
    let archive = root.join("data.rpf");
    let index = crate::items::index_of(cache, &archive)?;
    let mapped = vg_content::map::Mapped::open(&archive)?;
    let library = effects::read_archive(mapped.bytes(), &index.items);
    if library.lists.is_empty() {
        anyhow::bail!("{}: no effect lists found", archive.display());
    }
    let info = effects::entity_info::find(cache, &archive, mapped.bytes(), &index.items).unwrap_or_else(|| {
        eprintln!("particles: {}: no entity effect info; no ambient effects", archive.display());
        EntityInfo::default()
    });
    let textures = TextureLibrary::of(vec![TextureFile::open(&root.join(VFX_TEXTURES))?]);
    eprintln!("particles: {} effect lists, the entity effect info and the particle textures read in {:.2} s", library.lists.len(), started.elapsed().as_secs_f64());
    Ok(Loaded { library, info, textures: Arc::new(textures) })
}

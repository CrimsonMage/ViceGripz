//! What the views that play particle effects share: the effect library
//! (`data.rpf`) and the particle texture database
//! (`data/ttdb/vfx/ttdb_vfx.ttpf`), read once on a thread; the vehicles'
//! effect info (`packs.rpf`, ciphered: read where the native reader's
//! workspace is set, `VG_RPF9_WORKSPACE`); the effects' rules resolved
//! once by key; and the sprite textures the playing effects read,
//! decoded on threads of their own and given to the GPU as they come.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use eframe::egui;
use vg_content::effects::vehicle_info::{self, VehicleEffectInfo};
use vg_content::effects::{self, Library};
use vg_content::textures::Library as TextureLibrary;

use crate::gui::gpu::particles::{SPRITE_SLOTS, SpriteImage};
use crate::gui::view3d::View3d;
use crate::gui::view_textures::{self, Decoded};
use crate::ptx::EffectRules;

/// Where the particle texture database lies below the dump's folder.
const VFX_TEXTURES: &str = "data/ttdb/vfx/ttdb_vfx.ttpf";
/// The archives of the effect library and of the vehicles' effect info.
const DATA_ARCHIVE: &str = "data.rpf";
const PACKS_ARCHIVE: &str = "packs.rpf";
/// The largest side a particle texture is read at (texels).
const SPRITE_SIDE: u32 = 1024;

/// The effect library, the particle textures and, where it could be
/// read, the vehicles' effect info.
pub struct EffectAssets {
    pub library: Library,
    pub textures: Arc<TextureLibrary>,
    pub vehicles: Option<VehicleEffectInfo>,
}

/// Reads the assets (about a second; the vehicles' effect info is found
/// among the packs archive's members once, then from the cache).
pub fn load(root: &Path, cache: &Path) -> anyhow::Result<EffectAssets> {
    let started = Instant::now();
    let archive = root.join(DATA_ARCHIVE);
    let index = crate::items::index_of(cache, &archive)?;
    let mapped = vg_content::map::Mapped::open(&archive)?;
    let library = effects::read_archive(mapped.bytes(), &index.items);
    if library.lists.is_empty() {
        anyhow::bail!("{}: no effect lists found", archive.display());
    }
    let textures = sprite_textures(root, cache)?;
    let vehicles = vg_content::sealed::workspace().and_then(|workspace| vehicle_info::find_native(cache, &workspace, &root.join(PACKS_ARCHIVE)));
    match &vehicles {
        Some(info) => eprintln!("particles: {}", vehicle_report(info, &library)),
        None => eprintln!("particles: no vehicle effect info (it is read through the native tables: set VG_RPF9_WORKSPACE)"),
    }
    eprintln!("particles: {} effect lists and the particle textures read in {:.2} s", library.lists.len(), started.elapsed().as_secs_f64());
    Ok(EffectAssets { library, textures: Arc::new(textures), vehicles })
}

/// The textures the particle rules name: every texture database under
/// the dump's folder (the particle one, `data/ttdb/vfx`, among them) with
/// the title's alias table, so a rule's id that names a texture kept once
/// under another id (the nitrous flames' colour: a 4 by 4 white default in
/// the peds' database) is found as the title finds it.
fn sprite_textures(root: &Path, cache: &Path) -> anyhow::Result<TextureLibrary> {
    let (library, failed) = TextureLibrary::open(root)?;
    if !library.files().iter().any(|f| f.path().ends_with(VFX_TEXTURES)) {
        anyhow::bail!("{}: no particle texture database", root.join(VFX_TEXTURES).display());
    }
    if failed > 0 {
        eprintln!("particles: {failed} texture databases did not read");
    }
    Ok(library.with_cache(cache))
}

/// The vehicles' effect info counted: its records, and how many of the
/// effects its exhaust records name are in the library.
fn vehicle_report(info: &VehicleEffectInfo, library: &Library) -> String {
    let records: usize = info.maps.iter().map(|m| m.records.len()).sum();
    let exhausts: Vec<_> = info.vehicle_keys().into_iter().filter_map(|k| info.exhaust(k)).collect();
    let mut named: Vec<u32> = exhausts.iter().flat_map(|e| e.effects()).map(|e| e.pt_fx_hash_name).collect();
    named.sort_unstable();
    named.dedup();
    let found = named.iter().filter(|&&h| library.effect(h).is_some()).count();
    format!(
        "vehicle effect info: {} maps, {records} records, {} vehicle records ({} with an exhaust); the exhausts name {} effects, {found} in the library",
        info.maps.len(),
        info.vehicle_keys().len(),
        exhausts.len(),
        named.len()
    )
}

/// Reads the assets on a thread; `None` comes back where they could not
/// be read (the reason on standard error).
pub fn read(root: PathBuf, cache: PathBuf, ctx: egui::Context) -> Receiver<Option<EffectAssets>> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let loaded = load(&root, &cache).map_err(|e| eprintln!("particles: {e}")).ok();
        let _ = send.send(loaded);
        ctx.request_repaint();
    });
    receive
}

/// The rules of effect `key` of `library`, resolved once into
/// `resolved`; `None` where it has no sprites to draw.
pub fn rules_of(resolved: &mut HashMap<u32, Option<Arc<EffectRules>>>, library: &Library, key: u32) -> Option<Arc<EffectRules>> {
    let rules = resolved.entry(key).or_insert_with(|| {
        let (list, rule) = library.effect(key)?;
        let rules = EffectRules::resolve(list, rule);
        (!rules.events.is_empty()).then(|| Arc::new(rules))
    });
    rules.clone()
}

/// The texture ids `rules`' batches may read.
pub fn texture_ids(rules: &EffectRules) -> Vec<u64> {
    rules.events.iter().flat_map(|e| SPRITE_SLOTS.map(|slot| e.batch.textures[slot])).filter(|&id| id != 0).collect()
}

type Arrival = (u64, Option<SpriteImage>);

/// The sprite textures asked for and those come back.
#[derive(Default)]
pub struct SpriteTextures {
    requested: HashSet<u64>,
    decoded: Option<(Sender<Arrival>, Receiver<Arrival>)>,
    arrived: usize,
}

impl SpriteTextures {
    /// Decodes the textures of `ids` not asked for yet, on a thread.
    pub fn request(&mut self, textures: &Arc<TextureLibrary>, ids: Vec<u64>) {
        let fresh: Vec<u64> = ids.into_iter().filter(|id| self.requested.insert(*id)).collect();
        if fresh.is_empty() {
            return;
        }
        let (send, _) = self.decoded.get_or_insert_with(channel);
        let (send, textures) = (send.clone(), Arc::clone(textures));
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

    /// Asks for the textures of `rules`.
    pub fn request_rules(&mut self, textures: &Arc<TextureLibrary>, rules: &EffectRules) {
        self.request(textures, texture_ids(rules));
    }

    /// Gives `view`'s GPU the textures decoded since the last frame.
    pub fn poll(&mut self, view: &View3d) {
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

    /// Whether every texture asked for has come back.
    pub fn settled(&self) -> bool {
        self.arrived >= self.requested.len()
    }
}

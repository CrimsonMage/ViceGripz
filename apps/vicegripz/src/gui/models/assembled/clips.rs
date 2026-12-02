//! Idle clips for the Characters panel: the animation archive's clip
//! dictionaries (`vg_content::anim`, listed once into the cache folder),
//! the standing idles a character may stand in, and the pose one gives.
//!
//! Which clips a character plays is in data the title's move network
//! chooses at run time; the clips offered are found by the words of
//! their dictionaries' names: a standing idle (`...@standing@idle...`)
//! of the character's sex (`female_...` or `male_...`), the character's
//! own (its name a word of the dictionary's) first, then the generic
//! ones; transitions, turns, glances, slopes and walls are left out.
//! An animal's are those of the creature whose plain idle
//! (`gameplay@creatures@...@<species>[@<size>...]@normal@idle`) fits its
//! skeleton best (`Rig::misfit`: the bones' lengths), not found by its
//! name (a `cattle` model plays the `cow`'s clips).

use std::path::Path;

use vg_content::anim::{self, Dictionary, Pose};
use vg_content::map::Mapped;
use vg_content::scan;

/// Clips offered at most.
const OFFERED: usize = 10;
/// Dictionaries read at most to find them.
const READ: usize = 16;

/// The animation archive: its file, items, clip dictionaries and rig
/// dictionaries (`super::face`).
pub struct Clips {
    file: Mapped,
    items: Vec<scan::Item>,
    dictionaries: Vec<(u32, String)>,
    /// The rig dictionaries' items, listed when first asked for (a pass
    /// over the archive's images, kept in the cache folder at `rigs_kept`).
    rigs: std::sync::OnceLock<Vec<u32>>,
    rigs_kept: std::path::PathBuf,
    /// The facial layering (`anim::facial`), read when first asked for.
    facial: std::sync::OnceLock<Option<anim::facial::Facial>>,
    path: std::path::PathBuf,
}

/// A clip offered: what the panel shows, and where it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Offered {
    pub label: String,
    pub item: u32,
    /// The clip's name as stored.
    pub clip: String,
    pub duration: f32,
}

impl Clips {
    /// The dump's animation archive (`anim.rpf` in `root`), scanned, with
    /// its dictionaries from the cache folder or listed now and kept
    /// there (a pass over its images: about a minute and a half).
    pub fn open(cache: &Path, root: &Path) -> Option<Clips> {
        let path = root.join("anim.rpf");
        let index = scan::load(cache, &path).ok()??;
        if !index.complete() {
            return None;
        }
        let file = Mapped::open(&path).ok()?;
        let kept = anim::catalogue_path(cache, &path);
        let dictionaries = match anim::load_catalogue(&kept) {
            Some(list) => list,
            None => {
                let list = anim::catalogue(file.bytes(), &index.items);
                if let Err(e) = anim::save_catalogue(&kept, &list) {
                    eprintln!("clip dictionaries not kept: {e}");
                }
                list
            }
        };
        let rigs_kept = anim::rig::catalogue_path(cache, &path);
        Some(Clips { file, items: index.items, dictionaries, rigs: std::sync::OnceLock::new(), rigs_kept, facial: std::sync::OnceLock::new(), path })
    }

    pub(super) fn read(&self, item: u32) -> Option<(Vec<u8>, Dictionary)> {
        let system = self.system(item)?;
        let d = Dictionary::read(&system)?;
        Some((system, d))
    }

    /// The system segment of the image at `item`.
    pub(super) fn system(&self, item: u32) -> Option<Vec<u8>> {
        vg_content::image::load_system(self.file.bytes(), &self.items, item as usize).ok()?
    }

    /// The clip dictionaries: their items and names.
    pub(super) fn dictionaries(&self) -> &[(u32, String)] {
        &self.dictionaries
    }

    /// The facial layering: from the archive's plain payloads, else (its
    /// payload ciphered) through the native tables' reader where its
    /// workspace is set (`VG_RPF9_WORKSPACE`).
    pub(super) fn facial(&self) -> Option<&anim::facial::Facial> {
        self.facial
            .get_or_init(|| anim::facial::find(self.file.bytes(), &self.items).or_else(|| anim::facial::find_sealed(&vg_content::sealed::workspace()?, &self.path)))
            .as_ref()
    }

    /// The rig dictionaries' items: from the cache folder, or listed now
    /// and kept there (a pass of a minute or two; off the window's thread).
    pub(super) fn rigs(&self) -> &[u32] {
        self.rigs.get_or_init(|| {
            if let Some(list) = anim::rig::load_catalogue(&self.rigs_kept) {
                return list;
            }
            let list = anim::rig::catalogue(self.file.bytes(), &self.items);
            if let Err(e) = anim::rig::save_catalogue(&self.rigs_kept, &list) {
                eprintln!("rig dictionaries not kept: {e}");
            }
            list
        })
    }

    /// The idle clips offered to the character `person` (`fr1`, or a
    /// named one's `cs_<name> fr1`), the character's own first.
    pub fn offer(&self, person: &str) -> Vec<Offered> {
        let mut ranked: Vec<(u8, &str, u32)> = self.dictionaries.iter().filter_map(|(item, name)| Some((rank(name, person)?, name.as_str(), *item))).collect();
        ranked.sort_by_key(|&(r, name, _)| (r, !name.ends_with("@standing@idle"), name.len(), name));
        self.read_offers(&ranked)
    }

    /// The idle clips offered to an animal of skeleton `rig`: those of
    /// the creature whose plain idle fits it best, the plain one first.
    pub fn offer_animal(&self, rig: &vg_content::pose::Rig) -> Vec<Offered> {
        let misfit = |item: u32| {
            let (system, d) = self.read(item)?;
            let clip = d.clips.iter().find(|c| c.duration >= 1.0)?;
            rig.misfit(&anim::pose(&system, clip, 0.0))
        };
        let best = self
            .dictionaries
            .iter()
            .filter_map(|(item, name)| Some((name.strip_prefix(CREATURES)?.strip_suffix(PLAIN_IDLE)?, *item)))
            .filter(|(creature, _)| !creature.split('@').any(|w| w == "sit"))
            .filter_map(|(creature, item)| Some((misfit(item)?, creature)))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, creature)) = best else {
            return Vec::new();
        };
        let mut ranked: Vec<(u8, &str, u32)> = self.dictionaries.iter().filter_map(|(item, name)| Some((animal_rank(name, creature)?, name.as_str(), *item))).collect();
        ranked.sort_by_key(|&(r, name, _)| (r, name.len(), name));
        self.read_offers(&ranked)
    }

    /// The clips of the dictionaries `ranked` (by rank), up to
    /// [`OFFERED`] of them from the first [`READ`].
    fn read_offers(&self, ranked: &[(u8, &str, u32)]) -> Vec<Offered> {
        let mut out = Vec::new();
        for &(_, name, item) in ranked.iter().take(READ) {
            let Some((_, d)) = self.read(item) else {
                continue;
            };
            for c in d.clips.iter().filter(|c| c.duration >= 1.0 && !c.short_name().ends_with("_ref")) {
                let tail = name.rsplit('@').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("@");
                let clip = c.short_name().rsplit('/').next().unwrap_or_default();
                out.push(Offered { label: format!("{tail} / {clip}"), item, clip: c.name.clone(), duration: c.duration });
                if out.len() == OFFERED {
                    return out;
                }
            }
        }
        out
    }

    /// The pose `offered` gives `time` seconds in.
    pub fn pose(&self, offered: &Offered, time: f32) -> Option<Pose> {
        let (system, d) = self.read(offered.item)?;
        let clip = d.clips.iter().find(|c| c.name == offered.clip)?;
        Some(anim::pose(&system, clip, time))
    }
}

/// The creatures' dictionaries begin so, and their plain idles end so.
const CREATURES: &str = "gameplay@creatures@";
const PLAIN_IDLE: &str = "@normal@idle";

/// How a dictionary ranks for `person`: 0 its own standing idle, 1 a
/// generic one of its sex; `None` if it is none of those.
fn rank(dictionary: &str, person: &str) -> Option<u8> {
    let words: Vec<&str> = dictionary.split('@').collect();
    let standing_idle = words.windows(2).any(|w| w[0] == "standing" && w[1].starts_with("idle"));
    const LEFT_OUT: [&str; 12] = ["trans", "turn", "glance", "meander", "intro", "outro", "react", "to_", "scanning", "slope", "wall", "facing"];
    if !standing_idle || words.iter().any(|w| LEFT_OUT.iter().any(|l| w.contains(l))) {
        return None;
    }
    let (owner, body) = person.rsplit_once(' ').unwrap_or(("", person));
    let female = body.starts_with('f');
    // `female_generic`, `mega_female_character`; `male_...` but not those.
    let of_sex = |w: &&str| if female { w.contains("female_") } else { w.contains("male_") && !w.contains("female") };
    if !words.iter().any(of_sex) {
        return None;
    }
    let own = owner.strip_prefix("cs_").or_else(|| owner.strip_prefix("hc_")).filter(|o| !o.is_empty());
    if own.is_some_and(|o| words.contains(&o)) {
        return Some(0);
    }
    words.iter().any(|w| w.ends_with("_generic")).then_some(1)
}

impl super::Assembled {
    /// Once a frame while characters are shown: opens the animation
    /// archive on a thread of its own, and when a character is picked
    /// finds the idles offered to it; a character not yet posed by hand
    /// stands in the first.
    pub(super) fn clips_tick(&mut self, cx: &super::Context, ctx: &eframe::egui::Context) {
        if self.kind != super::Kind::Ped {
            return;
        }
        if let Some(opened) = self.clips_reading.as_ref().and_then(|r| r.try_recv().ok()) {
            self.clips = opened.map(std::sync::Arc::new);
            self.clips_reading = None;
            self.clips_tried = true;
        }
        if self.clips.is_none() && self.clips_reading.is_none() && !self.clips_tried {
            let (cache, root, ctx) = (cx.cache.to_path_buf(), cx.root.to_path_buf(), ctx.clone());
            let (send, receive) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = send.send(Clips::open(&cache, &root));
                ctx.request_repaint();
            });
            self.clips_reading = Some(receive);
        }
        let (Some(clips), Some(ped)) = (self.clips.clone(), self.ped) else {
            return;
        };
        if self.offered_for == Some(ped) {
            return;
        }
        let Some((person, animal, skeleton)) = self.catalog.as_ref().and_then(|c| c.peds.get(ped)).map(|p| (p.name.clone(), p.animal, p.skeleton)) else {
            return;
        };
        self.offered = if animal {
            let rig = skeleton.and_then(|m| super::build::skeleton_of(cx.data, m)).map(|s| vg_content::pose::Rig::of(&s, 0.0));
            rig.map(|r| clips.offer_animal(&r)).unwrap_or_default()
        } else {
            clips.offer(&person)
        };
        self.offered_for = Some(ped);
        if !self.stance_by_hand {
            let rest = if animal { vg_content::pose::Stance::Bind } else { vg_content::pose::Stance::Relaxed };
            let first = if self.offered.is_empty() { rest } else { vg_content::pose::Stance::Clip(0) };
            if first != self.stance {
                self.stance = first;
                self.stale = true;
            }
        }
    }

    /// The clip a clip stance stands in, for the reading thread.
    pub(super) fn clip_asked(&self) -> Option<(std::sync::Arc<Clips>, Offered)> {
        let vg_content::pose::Stance::Clip(n) = self.stance else {
            return None;
        };
        Some((self.clips.clone()?, self.offered.get(usize::from(n))?.clone()))
    }

    /// The idles offered, as a list to pick from.
    pub(super) fn clip_picker(&mut self, ui: &mut eframe::egui::Ui) {
        if self.offered.is_empty() {
            let why = if self.clips_reading.is_some() { "reading the animation archive's clips..." } else { "no idle clip found" };
            ui.weak(why);
            return;
        }
        let current = match self.stance {
            vg_content::pose::Stance::Clip(n) => self.offered.get(usize::from(n)).map_or("a clip", |o| o.label.as_str()).to_owned(),
            _ => "an idle clip...".to_owned(),
        };
        eframe::egui::ComboBox::from_id_salt("assembled-clip").selected_text(current).width(ui.available_width() - 8.0).show_ui(ui, |ui| {
            for (n, o) in self.offered.iter().enumerate() {
                let chosen = self.stance == vg_content::pose::Stance::Clip(n as u16);
                if ui.selectable_label(chosen, &o.label).on_hover_text(format!("{} ({:.1} s), its first frame", o.clip, o.duration)).clicked() {
                    self.stance = vg_content::pose::Stance::Clip(n as u16);
                    self.stance_by_hand = true;
                    self.stale = true;
                }
            }
        });
    }
}

/// How a dictionary ranks for the creature `creature` (its plain idle's
/// name between [`CREATURES`] and [`PLAIN_IDLE`],
/// `land@mammal@dog@medium@generic`): 0 its plain idle, 1 its idles'
/// variations (`...@normal@idle@variation@idle_a`); no transition, turn,
/// alert or sitting, nor another creature's.
fn animal_rank(dictionary: &str, creature: &str) -> Option<u8> {
    let rest = dictionary.strip_prefix(CREATURES)?.strip_prefix(creature)?.strip_prefix(PLAIN_IDLE)?;
    const LEFT_OUT: [&str; 8] = ["trans", "turn", "alerted", "getup", "interaction", "intro", "outro", "to_"];
    if rest.split('@').any(|w| w == "sit" || LEFT_OUT.iter().any(|l| w.contains(l))) {
        return None;
    }
    Some(if rest.is_empty() { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_animal_takes_its_creatures_idles() {
        let cat = "land@mammal@cat";
        assert_eq!(animal_rank("gameplay@creatures@land@mammal@cat@normal@idle", cat), Some(0));
        assert_eq!(animal_rank("gameplay@creatures@land@mammal@cat@normal@idle@variation@idle_a", cat), Some(1));
        assert_eq!(animal_rank("gameplay@creatures@land@mammal@dog@normal@idle", cat), None);
        assert_eq!(animal_rank("gameplay@creatures@land@mammal@cat@normal@idle@turn", cat), None);
        assert_eq!(animal_rank("gameplay@creatures@land@mammal@cat@alerted@idle", cat), None);
        assert_eq!(animal_rank("gameplay@creatures@land@mammal@cat@sit@normal@idle", cat), None);
    }

    #[test]
    fn idles_rank_the_characters_own_first_then_the_generic() {
        let own = "mega_female_character@someone@normal@standing@idle";
        let generic = "gameplay@locomotion@female_generic@normal@standing@idle_var01@stance_left";
        assert_eq!(rank(own, "cs_someone fr1"), Some(0));
        assert_eq!(rank(generic, "cs_someone fr1"), Some(1));
        assert_eq!(rank(generic, "fr1"), Some(1));
        // Another character's, the other sex's, a turn, a walk: none.
        assert_eq!(rank(own, "fr1"), None);
        assert_eq!(rank("gameplay@locomotion@male_generic@normal@standing@idle", "fr1"), None);
        assert_eq!(rank("gameplay@locomotion@male_generic@normal@standing@idle", "mr1"), Some(1));
        assert_eq!(rank("gameplay@locomotion@female_generic@normal@standing@idle_turn@stance_left", "fr1"), None);
        assert_eq!(rank("gameplay@locomotion@female_generic@normal@walk", "fr1"), None);
    }
}

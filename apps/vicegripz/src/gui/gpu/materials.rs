//! The materials' bind groups, each kept in a numbered slot: a frame's
//! draws name their material by its slot, so recording a pass compares
//! and looks up numbers, not keys of several hundred bytes (a frame of
//! the world draws tens of thousands of parts, each in several passes).
//!
//! Each material also has a cut group: what the depth and shadow passes
//! read of it (the colour texture, for its alpha, and the layer values),
//! shared by every material with the same two. Those passes switch it far
//! less often than the whole group, and each switch tracks two resources
//! where the whole group's tracks 27 (wgpu tracks every resource of a
//! bind group each time one is set: at thousands of draws a frame, that
//! tracking was most of the frame's time on the CPU).
//!
//! The drawn parts' slots and flags are kept too, while what they were
//! worked out from stands ([`Under`]): working them out (each of a
//! part's 23 textures looked up, its key of some 450 bytes hashed) for
//! every part in every pass, every frame, took milliseconds.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use eframe::egui_wgpu::wgpu;

use super::draw::MaterialKey;

/// More keys than this and the slots start again at a frame's beginning
/// (the keys of what is no longer drawn are not kept for ever).
const MOST_SLOTS: usize = 8192;

/// The bind groups by slot, the slots by key.
#[derive(Default)]
pub struct Materials {
    slots: HashMap<MaterialKey, u32, BuildHasherDefault<WordHasher>>,
    keys: Vec<MaterialKey>,
    binds: Vec<Option<wgpu::BindGroup>>,
    /// Each slot's cut group's slot.
    cut_of: Vec<u32>,
    cuts: Groups,
    /// Each drawn part's (model, part number) slot and flags.
    parts: HashMap<(u64, usize), (u32, u32), BuildHasherDefault<WordHasher>>,
    /// What `parts` were worked out under.
    parts_under: Option<Under>,
}

/// What decides a part's material besides its look: how many times the
/// models, the textures and the imposter atlases on the GPU have changed
/// (`counted.rs`), and the frame's switches (textured, wires, studio
/// shading, the detail atlas there).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Under {
    pub changes: [u64; 3],
    pub switches: [bool; 4],
}

/// The cut groups: by slot, the slots by key ([`MaterialKey::cut`]).
#[derive(Default)]
struct Groups {
    slots: HashMap<MaterialKey, u32, BuildHasherDefault<WordHasher>>,
    keys: Vec<MaterialKey>,
    binds: Vec<Option<wgpu::BindGroup>>,
}

impl Groups {
    fn slot(&mut self, key: MaterialKey) -> u32 {
        *self.slots.entry(key).or_insert_with(|| {
            self.keys.push(key);
            self.binds.push(None);
            (self.keys.len() - 1) as u32
        })
    }

    fn clear(&mut self) {
        self.slots.clear();
        self.keys.clear();
        self.binds.clear();
    }
}

impl Materials {
    /// At a frame's beginning, before any draw is given a slot: starts
    /// the slots again once there are too many.
    pub fn begin_frame(&mut self) {
        if self.keys.len() > MOST_SLOTS {
            self.slots.clear();
            self.keys.clear();
            self.binds.clear();
            self.cut_of.clear();
            self.cuts.clear();
            self.parts.clear();
        }
    }

    /// The slot and flags of part `part` of model `model`, kept from an
    /// earlier frame where it was worked out under `under`, else worked
    /// out by `find` (its key and flags).
    pub fn part(&mut self, under: Under, (model, part): (u64, usize), find: impl FnOnce() -> (MaterialKey, u32)) -> (u32, u32) {
        if self.parts_under != Some(under) {
            self.parts.clear();
            self.parts_under = Some(under);
        }
        if let Some(&kept) = self.parts.get(&(model, part)) {
            return kept;
        }
        let (key, flags) = find();
        let found = (self.slot(key), flags);
        self.parts.insert((model, part), found);
        found
    }

    /// The slot of `key`, given one if it has none.
    pub fn slot(&mut self, key: MaterialKey) -> u32 {
        if let Some(&slot) = self.slots.get(&key) {
            return slot;
        }
        let slot = self.keys.len() as u32;
        self.slots.insert(key, slot);
        self.keys.push(key);
        self.binds.push(None);
        self.cut_of.push(self.cuts.slot(key.cut()));
        slot
    }

    /// The slot of the cut group of the material in slot `slot`.
    pub fn cut(&self, slot: u32) -> u32 {
        self.cut_of.get(slot as usize).copied().unwrap_or(u32::MAX)
    }

    /// The cut group of the material in slot `slot`, if made.
    pub fn cut_bind(&self, slot: u32) -> Option<&wgpu::BindGroup> {
        self.cuts.binds.get(self.cut(slot) as usize).and_then(Option::as_ref)
    }

    /// The cut slot and key of the material in slot `slot`, if its cut
    /// group is still to be made.
    pub fn unmade_cut(&self, slot: u32) -> Option<(u32, MaterialKey)> {
        let cut = self.cut(slot);
        self.cuts.binds.get(cut as usize).is_some_and(Option::is_none).then(|| (cut, self.cuts.keys[cut as usize]))
    }

    pub fn set_cut(&mut self, cut: u32, bind: wgpu::BindGroup) {
        if let Some(place) = self.cuts.binds.get_mut(cut as usize) {
            *place = Some(bind);
        }
    }

    /// The key of slot `slot`, if its bind group is still to be made.
    pub fn unmade(&self, slot: u32) -> Option<MaterialKey> {
        let at = slot as usize;
        self.binds.get(at).is_some_and(Option::is_none).then(|| self.keys[at])
    }

    pub fn set(&mut self, slot: u32, bind: wgpu::BindGroup) {
        if let Some(place) = self.binds.get_mut(slot as usize) {
            *place = Some(bind);
        }
    }

    /// The bind group of slot `slot`, if made.
    pub fn bind(&self, slot: u32) -> Option<&wgpu::BindGroup> {
        self.binds.get(slot as usize).and_then(Option::as_ref)
    }

    /// Drops every bind group (to be made again as drawn); the slots stay,
    /// so the draws of a frame keep theirs.
    pub fn clear(&mut self) {
        self.binds.iter_mut().for_each(|b| *b = None);
        self.cuts.binds.iter_mut().for_each(|b| *b = None);
    }

    /// Drops the bind groups whose keys `keep` does not keep.
    pub fn retain(&mut self, mut keep: impl FnMut(&MaterialKey) -> bool) {
        let groups = self.keys.iter().zip(&mut self.binds).chain(self.cuts.keys.iter().zip(&mut self.cuts.binds));
        for (key, bind) in groups {
            if bind.is_some() && !keep(key) {
                *bind = None;
            }
        }
    }
}

/// A hasher for keys of whole words (a material key is ids and values):
/// each word folded in by a multiply and a rotation, as rustc's own does.
/// The default hasher's strength is not needed for keys the viewer makes.
#[derive(Default)]
pub struct WordHasher(u64);

impl WordHasher {
    const K: u64 = 0xf135_7aea_2e62_a9c5;

    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(26) ^ word).wrapping_mul(Self::K);
    }
}

impl Hasher for WordHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.add(u64::from_le_bytes(chunk.try_into().unwrap_or_default()));
        }
        for &b in chunks.remainder() {
            self.add(u64::from(b));
        }
    }

    fn write_u32(&mut self, n: u32) {
        self.add(u64::from(n));
    }

    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }

    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_kept_through_a_clear_and_given_again_once_there_are_too_many() {
        let mut materials = Materials::default();
        let a = materials.slot(MaterialKey::default());
        assert_eq!(materials.slot(MaterialKey::default()), a);
        assert!(materials.unmade(a).is_some());
        materials.clear();
        assert_eq!(materials.slot(MaterialKey::default()), a);
        assert!(materials.bind(a).is_none());
        materials.begin_frame();
        assert_eq!(materials.slot(MaterialKey::default()), a);
    }

    #[test]
    fn materials_with_the_same_cut_share_its_group() {
        let mut materials = Materials::default();
        let plain = MaterialKey::default();
        let other = MaterialKey::with_ids(std::array::from_fn(|slot| if slot == 3 { 7 } else { 0 }));
        let coloured = MaterialKey::with_ids(std::array::from_fn(|slot| if slot == 0 { 9 } else { 0 }));
        let (a, b, c) = (materials.slot(plain), materials.slot(other), materials.slot(coloured));
        assert_ne!(a, b);
        assert_eq!(materials.cut(a), materials.cut(b));
        assert_ne!(materials.cut(a), materials.cut(c));
        assert!(materials.unmade_cut(a).is_some());
        materials.begin_frame();
        let again = materials.slot(other);
        assert_eq!(materials.cut(again), materials.cut(a));
    }

    #[test]
    fn a_part_is_worked_out_again_only_once_what_it_stands_under_changes() {
        let mut materials = Materials::default();
        let under = Under { changes: [1, 2, 3], switches: [true, false, true, false] };
        let mut found = 0;
        let mut find = || {
            found += 1;
            (MaterialKey::default(), 5)
        };
        let first = materials.part(under, (7, 0), &mut find);
        assert_eq!(materials.part(under, (7, 0), &mut find), first);
        assert_eq!(first.1, 5);
        materials.part(Under { changes: [1, 3, 3], ..under }, (7, 0), &mut find);
        assert_eq!(found, 2);
    }

    #[test]
    fn the_word_hasher_tells_words_apart() {
        let hash = |words: &[u64]| {
            let mut h = WordHasher::default();
            words.iter().for_each(|&w| h.write_u64(w));
            h.finish()
        };
        assert_ne!(hash(&[1, 2]), hash(&[2, 1]));
        assert_ne!(hash(&[1, 0]), hash(&[1]));
    }
}

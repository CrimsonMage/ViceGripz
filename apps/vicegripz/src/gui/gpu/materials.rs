//! The materials' bind groups, each kept in a numbered slot: a frame's
//! draws name their material by its slot, so recording a pass compares
//! and looks up numbers, not keys of several hundred bytes (a frame of
//! the world draws tens of thousands of parts, each in several passes).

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
}

impl Materials {
    /// At a frame's beginning, before any draw is given a slot: starts
    /// the slots again once there are too many.
    pub fn begin_frame(&mut self) {
        if self.keys.len() > MOST_SLOTS {
            self.slots.clear();
            self.keys.clear();
            self.binds.clear();
        }
    }

    /// The slot of `key`, given one if it has none.
    pub fn slot(&mut self, key: MaterialKey) -> u32 {
        *self.slots.entry(key).or_insert_with(|| {
            self.keys.push(key);
            self.binds.push(None);
            (self.keys.len() - 1) as u32
        })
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
    }

    /// Drops the bind groups whose keys `keep` does not keep.
    pub fn retain(&mut self, mut keep: impl FnMut(&MaterialKey) -> bool) {
        for (key, bind) in self.keys.iter().zip(&mut self.binds) {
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

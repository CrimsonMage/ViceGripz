//! A map by id that counts its changes: what is on the GPU (models,
//! textures, imposter atlases), so that what was worked out from it (the
//! parts' materials, `materials.rs`) is kept until it changes and not
//! worked out again every frame. Every change goes through its own
//! methods; reading goes through the map it derefs to.

use std::ops::Deref;

use super::IdMap;

/// A map by id and how many times it has changed.
pub struct Counted<V> {
    map: IdMap<V>,
    changes: u64,
}

impl<V> Default for Counted<V> {
    fn default() -> Self {
        Counted { map: IdMap::default(), changes: 0 }
    }
}

impl<V> Counted<V> {
    pub fn insert(&mut self, id: u64, value: V) -> Option<V> {
        self.changes += 1;
        self.map.insert(id, value)
    }

    pub fn remove(&mut self, id: &u64) -> Option<V> {
        let removed = self.map.remove(id);
        if removed.is_some() {
            self.changes += 1;
        }
        removed
    }

    pub fn clear(&mut self) {
        self.changes += 1;
        self.map.clear();
    }

    /// A value to change in place, not counted: for what no material
    /// reads (a texture's streaming state; its presence and kind stay).
    pub fn get_mut(&mut self, id: &u64) -> Option<&mut V> {
        self.map.get_mut(id)
    }

    /// How many times it has changed.
    pub fn changes(&self) -> u64 {
        self.changes
    }
}

impl<V> Deref for Counted<V> {
    type Target = IdMap<V>;

    fn deref(&self) -> &IdMap<V> {
        &self.map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_counted_and_reads_and_misses_are_not() {
        let mut map = Counted::default();
        map.insert(1, "a");
        map.insert(2, "b");
        assert_eq!(map.changes(), 2);
        assert_eq!(map.get(&1), Some(&"a"));
        assert!(map.remove(&3).is_none());
        if let Some(value) = map.get_mut(&1) {
            *value = "c";
        }
        assert_eq!(map.changes(), 2);
        map.remove(&1);
        map.clear();
        assert_eq!(map.changes(), 4);
        assert!(map.is_empty());
    }
}

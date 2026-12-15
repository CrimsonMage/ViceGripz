//! How many models use each texture, kept as models come and go, so
//! that evicting models finds the textures no model uses any more
//! without going through every model on the GPU. That walk, and the
//! bind groups all made again after it, cost 3 to 6 ms of a frame each
//! time a flight dropped models.

use std::collections::{HashMap, HashSet};

use super::Part;
use vg_content::look::Look;

/// Per texture id, the models (on the GPU or waiting) that use it.
#[derive(Default)]
pub struct Uses {
    counts: HashMap<u64, u32>,
}

/// The texture ids a model's parts use, each once.
fn ids<'a>(looks: impl Iterator<Item = &'a Look>) -> Vec<u64> {
    let mut ids: Vec<u64> = looks.flat_map(Look::ids).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

impl Uses {
    /// A model `looks` that is now used (given to the GPU).
    pub fn add<'a>(&mut self, looks: impl Iterator<Item = &'a Look>) {
        for id in ids(looks) {
            *self.counts.entry(id).or_default() += 1;
        }
    }

    /// A model `looks` that is gone; the textures no model uses now.
    pub fn remove<'a>(&mut self, looks: impl Iterator<Item = &'a Look>) -> Vec<u64> {
        let mut unused = Vec::new();
        for id in ids(looks) {
            if let Some(n) = self.counts.get_mut(&id) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    self.counts.remove(&id);
                    unused.push(id);
                }
            }
        }
        unused
    }

    /// Whether a model on the GPU or waiting uses the texture `id`.
    pub fn used(&self, id: u64) -> bool {
        self.counts.contains_key(&id)
    }

    /// The textures that `models` alone use (each model given once): those
    /// that removing them all would leave unused. Nothing is changed.
    pub fn used_only_by<'a, L>(&self, models: impl Iterator<Item = L>) -> HashSet<u64>
    where
        L: Iterator<Item = &'a Look>,
    {
        let mut among: HashMap<u64, u32> = HashMap::new();
        for looks in models {
            for id in ids(looks) {
                *among.entry(id).or_default() += 1;
            }
        }
        among.into_iter().filter(|(id, n)| self.counts.get(id).is_some_and(|all| all <= n)).map(|(id, _)| id).collect()
    }

    /// Every model gone.
    pub fn clear(&mut self) {
        self.counts.clear();
    }
}

/// The looks of a model's parts.
pub fn looks(parts: &[Part]) -> impl Iterator<Item = &Look> {
    parts.iter().map(|p| &p.look)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_texture_another_model_uses_is_not_only_the_evicted_ones() {
        let look = |id: u64| Look { colour: Some(id), ..Look::default() };
        let (a, b, c) = ([look(1), look(2)], [look(2), look(3)], [look(3)]);
        let mut uses = Uses::default();
        for model in [&a[..], &b[..], &c[..]] {
            uses.add(model.iter());
        }
        let only = uses.used_only_by([a.iter(), b.iter()].into_iter());
        assert_eq!(only, HashSet::from([1, 2]));
        // Nothing was removed: a, b and c still count.
        assert_eq!(uses.remove(c.iter()), Vec::<u64>::new());
    }

    #[test]
    fn a_texture_is_unused_once_its_last_model_goes() {
        let look = |id: u64| Look { colour: Some(id), ..Look::default() };
        let (a, b) = ([look(1), look(2)], [look(2)]);
        let mut uses = Uses::default();
        uses.add(a.iter());
        uses.add(b.iter());
        assert_eq!(uses.remove(a.iter()), vec![1]);
        assert_eq!(uses.remove(b.iter()), vec![2]);
        assert!(uses.remove(b.iter()).is_empty());
    }
}

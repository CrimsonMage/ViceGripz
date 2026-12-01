//! Hairstyles: the grooms that are drawn together on one head.
//!
//! A style is several grooms (a top, a hairline, pieces at the nape, a
//! fringe). The title's lists of which go together are in variation data
//! that is not plain; what the grooms themselves show is that the layers
//! of one style lie near one another in the archive and share the word
//! at +0xc8 of their root (one word per style: a run of grooms with one
//! word covers a head between them, a top and a nape, while the word
//! changes from one style to the next; a word shared by a thousand
//! grooms of every kind is the exception, and its grooms are taken
//! alone). So a style here is the grooms of one word within a short
//! stretch of the archive.

use super::{Entry, box_fits_head};

/// How far apart (in items) two grooms of one style may lie.
const STRETCH: u32 = 96;
/// A word shared by more grooms than this is no style's own.
const SHARED: usize = 64;

/// A hairstyle: its grooms (in archive order) and the box about them.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub grooms: Vec<Entry>,
    pub low: [f32; 3],
    pub high: [f32; 3],
}

impl Style {
    fn of(grooms: Vec<Entry>) -> Style {
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        for g in &grooms {
            for a in 0..3 {
                low[a] = low[a].min(g.low[a]);
                high[a] = high[a].max(g.high[a]);
            }
        }
        Style { grooms, low, high }
    }

    /// Bytes of its grooms' buffers: the denser styles are the larger.
    pub fn bytes(&self) -> u64 {
        self.grooms.iter().map(|g| g.bytes).sum()
    }

    /// Whether the style covers a scalp on a head whose bone stands at
    /// height `head` ([`super::fits_head`] for the box of all its grooms).
    pub fn fits_head(&self, head: f32) -> bool {
        box_fits_head(self.low, self.high, head)
    }

    /// How far below the head bone it hangs (long hair hangs lower).
    pub fn hang(&self, head: f32) -> f32 {
        head - self.low[2]
    }
}

/// The styles of a catalogue's grooms (in archive order): each word's
/// grooms within [`STRETCH`] items of the one before, a word shared by
/// more than [`SHARED`] grooms taken a groom at a time.
pub fn styles(entries: &[Entry]) -> Vec<Style> {
    let mut uses: std::collections::HashMap<(u8, u32), usize> = std::collections::HashMap::new();
    for e in entries {
        *uses.entry((e.archive, e.family)).or_default() += 1;
    }
    let mut open: std::collections::HashMap<(u8, u32), usize> = std::collections::HashMap::new();
    let mut groups: Vec<Vec<Entry>> = Vec::new();
    for e in entries {
        let key = (e.archive, e.family);
        let own = e.family != 0 && uses[&key] <= SHARED;
        let near = open.get(&key).copied().filter(|&g| own && groups[g].last().is_some_and(|last| e.item.saturating_sub(last.item) <= STRETCH));
        match near {
            Some(g) => groups[g].push(*e),
            None => {
                open.insert(key, groups.len());
                groups.push(vec![*e]);
            }
        }
    }
    groups.into_iter().map(Style::of).collect()
}

/// The length class a hair drawable's name states (`..._l02_...`: 2),
/// if any: the names count lengths from 1 (cropped) upwards.
pub fn length_class(name: &str) -> Option<u32> {
    name.split(['_', '.']).find_map(|w| w.strip_prefix('l').filter(|n| n.len() == 2).and_then(|n| n.parse().ok()))
}

/// The style to show by default among `fitting` (styles that fit the
/// head at height `head`): for a hair drawable whose name states a
/// length class, the style whose hang ranks as that class does among
/// them (a guess: which groom a drawable stands for is not plain);
/// otherwise the densest. `None` when none fits.
pub fn default_style(fitting: &[Style], head: f32, length: Option<u32>) -> Option<usize> {
    if fitting.is_empty() {
        return None;
    }
    let densest = (0..fitting.len()).max_by_key(|&i| fitting[i].bytes());
    let Some(class) = length else {
        return densest;
    };
    let mut by_hang: Vec<usize> = (0..fitting.len()).collect();
    by_hang.sort_by(|&a, &b| fitting[a].hang(head).total_cmp(&fitting[b].hang(head)));
    // Classes 1 to 8 spread over the styles from the shortest.
    let share = (class.clamp(1, 8) - 1) as f32 / 7.0;
    let at = (share * (by_hang.len() - 1) as f32).round() as usize;
    // Among a few neighbours of that rank, the densest.
    let lo = at.saturating_sub(2);
    let hi = (at + 3).min(by_hang.len());
    by_hang[lo..hi].iter().copied().max_by_key(|&i| fitting[i].bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groom(item: u32, family: u32, low: [f32; 3], high: [f32; 3], bytes: u64) -> Entry {
        Entry { archive: 0, item, low, high, family, kind: 0, coarser: 0, bytes }
    }

    #[test]
    fn a_style_is_one_words_grooms_close_together() {
        let top = groom(10, 7, [-0.08, -0.1, 0.62], [0.08, 0.02, 0.71], 100);
        let nape = groom(18, 7, [-0.07, 0.0, 0.5], [0.07, 0.09, 0.66], 50);
        let fringe = groom(14, 9, [-0.04, -0.1, 0.66], [0.04, -0.05, 0.71], 10);
        let far = groom(900, 7, [-0.08, -0.1, 0.62], [0.08, 0.1, 0.71], 10);
        let found = styles(&[top, fringe, nape, far]);
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].grooms.iter().map(|g| g.item).collect::<Vec<_>>(), vec![10, 18]);
        // The top and the nape cover the head between them; each alone does not.
        assert!(found[0].fits_head(0.555));
        assert!(!super::super::fits_head(&top, 0.555) && !super::super::fits_head(&nape, 0.555));
        assert_eq!(found[0].bytes(), 150);
    }

    #[test]
    fn a_word_of_every_kind_is_no_style() {
        let many: Vec<Entry> = (0..80).map(|i| groom(i * 2, 5, [0.0; 3], [1.0; 3], 1)).collect();
        assert_eq!(styles(&many).len(), 80);
    }

    #[test]
    fn the_default_follows_the_length_class_or_the_density() {
        assert_eq!(length_class("hairafro_fr1_000_curly_l02_non_non_n_full.#dr"), Some(2));
        assert_eq!(length_class("hairbob_fr1_000_straight_full"), None);
        let style = |low_z: f32, bytes: u64| Style { grooms: vec![groom(0, 1, [0.0, 0.0, low_z], [0.0; 3], bytes)], low: [0.0, 0.0, low_z], high: [0.0; 3] };
        let fitting = [style(0.6, 10), style(0.3, 20), style(0.5, 90), style(0.1, 30)];
        assert_eq!(default_style(&fitting, 0.55, None), Some(2));
        // The longest class: among the lowest hanging, the densest.
        assert_eq!(default_style(&fitting, 0.55, Some(8)), Some(2));
        assert_eq!(default_style(&[], 0.55, Some(2)), None);
    }
}

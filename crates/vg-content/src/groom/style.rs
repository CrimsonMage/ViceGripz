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

    /// The style of these grooms (a drawable's own, by the archive's
    /// names: `named.rs`).
    pub fn from_grooms(grooms: Vec<Entry>) -> Style {
        Style::of(grooms)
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

    /// Whether any of its grooms carries curls.
    pub fn curled(&self) -> bool {
        self.grooms.iter().any(|g| g.curled)
    }

    /// How far below the head bone its guides hang (long hair hangs
    /// lower).
    pub fn hang(&self, head: f32) -> f32 {
        let lowest = self.grooms.iter().map(|g| g.reach_low[2]).fold(self.low[2], f32::min);
        head - lowest
    }

    /// Whether it is a ponytail's: one of its grooms is a tail of hair
    /// gathered behind the head ([`is_tail`]) and the others are the hair
    /// on the head: together they cover it ([`Style::fits_head`]) and all
    /// are held up (none hangs more than 15 cm below the head bone: no
    /// loose long hair about the tail). A tail alone, or with a tuft,
    /// leaves the head bald.
    pub fn has_tail(&self, head: f32) -> bool {
        let (tails, rest): (Vec<&Entry>, Vec<&Entry>) = self.grooms.iter().partition(|g| is_tail(g, head));
        let top = Style::of(rest.iter().map(|g| **g).collect());
        !tails.is_empty() && !rest.is_empty() && top.fits_head(head) && rest.iter().all(|g| head - g.reach_low[2] <= 0.15)
    }
}

/// Whether a groom is a tail of hair gathered behind the head (a
/// ponytail, a plait), by its guides' box: narrow across (under 26 cm),
/// behind the head bone (the front is -y; its middle at least 5 cm
/// back) and hanging more than 20 cm below it. Of the 514 styles that
/// fit `fr1`'s head two are a held-up top with such a tail. The
/// title's own word for which grooms make a ponytail is in variation
/// data that is not plain.
pub fn is_tail(g: &Entry, head: f32) -> bool {
    let width = g.reach_high[0] - g.reach_low[0];
    let middle_back = (g.reach_low[1] + g.reach_high[1]) * 0.5;
    width < 0.26 && middle_back > 0.05 && head - g.reach_low[2] > 0.2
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

/// The grooms that make a face's brows and lashes, for a head whose
/// bone stands at height `head`: of the grooms whose kind word is the
/// hash of `brows` (or `lashes`), centred left to right, in front of the
/// head bone and whose box starts at the height a brow (some 4.5 cm over
/// the head bone) or a lash line (some 2.5 cm) has on that head, the
/// densest. Their roots lie on a head's skin (2 to 3 mm from its
/// nearest point on the heads measured).
pub fn face_grooms(entries: &[Entry], head: f32) -> [Option<Entry>; 2] {
    let pick = |kind: &str, above: f32| {
        let kind = crate::schema::hash_lower(kind);
        entries
            .iter()
            .filter(|g| g.kind == kind && ((g.low[0] + g.high[0]) * 0.5).abs() < 0.02 && g.high[1] < 0.0 && (g.low[2] - (head + above)).abs() < 0.015)
            .max_by_key(|g| g.bytes)
            .copied()
    };
    [pick("brows", 0.045), pick("lashes", 0.025)]
}

/// The length class a hair drawable's name states (`..._l02_...`: 2),
/// if any: the names count lengths from 1 (cropped) upwards.
pub fn length_class(name: &str) -> Option<u32> {
    name.split(['_', '.']).find_map(|w| w.strip_prefix('l').filter(|n| n.len() == 2).and_then(|n| n.parse().ok()))
}

/// Whether a hair drawable's name says its hair curls (`curly`, `coily`,
/// `wavy`, `kinky`, an `afro`) or hangs straight (`straight`); `None`
/// if it says neither.
pub fn curly(name: &str) -> Option<bool> {
    let words: Vec<&str> = name.split(['_', '.']).collect();
    let curls = words.iter().any(|w| matches!(*w, "curly" | "coily" | "wavy" | "kinky") || w.starts_with("hairafro"));
    let straight = words.contains(&"straight");
    (curls || straight).then_some(curls)
}

/// What a hair drawable's name says about its hair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Wanted {
    /// Its length class (1-8).
    pub length: Option<u32>,
    /// Whether it curls.
    pub curly: Option<bool>,
    /// Whether it is gathered in a tail behind (`hairponytail...`).
    pub tail: bool,
}

impl Wanted {
    pub fn of(name: &str) -> Wanted {
        let garment = name.split('_').find(|w| w.starts_with("hair")).unwrap_or_default();
        Wanted { length: length_class(name), curly: curly(name), tail: garment.contains("ponytail") }
    }
}

/// The style to show by default among `fitting` (styles that fit the
/// head at height `head`), for a hair drawable whose name says `wanted`
/// (a guess: which grooms a drawable stands for is not plain): for a
/// ponytail the styles with a tail ([`Style::has_tail`]); among those
/// the styles that curl as it does (if any do), the densest of the
/// eighth whose hang ranks as its length class does; without a class,
/// the densest of them. `None` when none fits.
pub fn default_style(fitting: &[Style], head: f32, wanted: Wanted) -> Option<usize> {
    preferred_styles(fitting, head, wanted).first().copied()
}

/// The styles of `fitting` in the order [`default_style`] prefers them:
/// those of its pool (tailed, curling as wanted) whose hang ranks in the
/// length class's eighth first, then the others of the pool by how many
/// eighths away they rank, each eighth densest first.
pub fn preferred_styles(fitting: &[Style], head: f32, wanted: Wanted) -> Vec<usize> {
    // A ponytail's hair takes a style with a tail where there is one.
    let tailed: Vec<usize> = (0..fitting.len()).filter(|&i| !wanted.tail || fitting[i].has_tail(head)).collect();
    let shaped = if tailed.is_empty() { (0..fitting.len()).collect() } else { tailed };
    let alike: Vec<usize> = shaped.iter().copied().filter(|&i| wanted.curly.is_none_or(|c| fitting[i].curled() == c)).collect();
    let mut pool = if alike.is_empty() { shaped } else { alike };
    let Some(class) = wanted.length else {
        pool.sort_by_key(|&i| std::cmp::Reverse(fitting[i].bytes()));
        return pool;
    };
    pool.sort_by(|&a, &b| fitting[a].hang(head).total_cmp(&fitting[b].hang(head)));
    // Classes 1 to 8 take an eighth each of the styles from the shortest.
    let class = class.clamp(1, 8) as usize;
    let n = pool.len();
    let eighth = |rank: usize| (rank * 8 / n.max(1) + 1).min(8);
    let mut ranked: Vec<(usize, usize)> = pool.iter().enumerate().map(|(rank, &i)| (eighth(rank).abs_diff(class), i)).collect();
    ranked.sort_by_key(|&(away, i)| (away, std::cmp::Reverse(fitting[i].bytes())));
    ranked.into_iter().map(|(_, i)| i).collect()
}

/// The share of a head's scalp points (`scalp`) that have a strand root
/// within `reach` of them: how much of the scalp a style's grooms cover
/// (a style whose top layer leaves strips of the crown bare scores low).
pub fn scalp_coverage(roots: &[[f32; 3]], scalp: &[[f32; 3]], reach: f32) -> f32 {
    if scalp.is_empty() {
        return 0.0;
    }
    let cell = |p: [f32; 3]| p.map(|c| (c / reach).floor() as i32);
    let mut grid: std::collections::HashMap<[i32; 3], Vec<[f32; 3]>> = std::collections::HashMap::new();
    for &r in roots {
        grid.entry(cell(r)).or_default().push(r);
    }
    let near = |p: [f32; 3]| {
        let c = cell(p);
        (-1..=1).any(|dx| (-1..=1).any(|dy| (-1..=1).any(|dz| grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]).is_some_and(|list| list.iter().any(|r| (0..3).map(|k| (r[k] - p[k]).powi(2)).sum::<f32>() <= reach * reach)))))
    };
    scalp.iter().filter(|&&p| near(p)).count() as f32 / scalp.len() as f32
}
#[cfg(test)]
mod tests {
    use super::*;

    fn groom(item: u32, family: u32, low: [f32; 3], high: [f32; 3], bytes: u64) -> Entry {
        Entry { archive: 0, item, low, high, family, kind: 0, coarser: 0, coarser_items: [0; crate::groom::MOST_COARSER], bytes, curled: false, reach_low: low, reach_high: high }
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
        assert_eq!(curly("hairbob_fr1_000_full"), None);
        let style = |low_z: f32, bytes: u64| Style { grooms: vec![groom(0, 1, [0.0, 0.0, low_z], [0.0; 3], bytes)], low: [0.0, 0.0, low_z], high: [0.0; 3] };
        let fitting = [style(0.6, 10), style(0.3, 20), style(0.5, 90), style(0.1, 30)];
        let wanted = |length| Wanted { length, curly: None, tail: false };
        assert_eq!(default_style(&fitting, 0.55, wanted(None)), Some(2));
        // The longest class: the lowest hanging eighth (here one style);
        // the shortest: the highest.
        assert_eq!(default_style(&fitting, 0.55, wanted(Some(8))), Some(3));
        assert_eq!(default_style(&fitting, 0.55, wanted(Some(1))), Some(0));
        assert_eq!(default_style(&[], 0.55, wanted(Some(2))), None);
        // Curly hair takes a curled style where there is one.
        let mut curled = fitting.clone();
        curled[1].grooms[0].curled = true;
        assert_eq!(default_style(&curled, 0.55, Wanted { length: None, curly: Some(true), tail: false }), Some(1));
        assert_eq!(default_style(&curled, 0.55, Wanted { length: None, curly: Some(false), tail: false }), Some(2));
        assert_eq!(Wanted::of("hairafro_fr1_000_curly_l02_non_non_n_full.#dr"), Wanted { length: Some(2), curly: Some(true), tail: false });
        assert_eq!(curly("hairbob_fr1_000_straight_l03"), Some(false));
    }

    #[test]
    fn coverage_counts_the_scalp_points_near_a_root() {
        let scalp = [[0.0, 0.0, 0.7], [0.05, 0.0, 0.7], [0.1, 0.0, 0.7], [0.15, 0.0, 0.7]];
        let roots = [[0.0, 0.0, 0.705], [0.052, 0.0, 0.7]];
        assert_eq!(scalp_coverage(&roots, &scalp, 0.015), 0.5);
        assert_eq!(scalp_coverage(&[], &scalp, 0.015), 0.0);
        assert_eq!(scalp_coverage(&roots, &[], 0.015), 0.0);
    }

    #[test]
    fn brows_and_lashes_are_the_densest_at_their_heights() {
        let head = 0.556;
        let mut brows = groom(1, 0, [-0.07, -0.13, 0.60], [0.07, -0.07, 0.64], 30);
        brows.kind = crate::schema::hash_lower("brows");
        let mut denser = Entry { item: 2, bytes: 50, ..brows };
        let tall = Entry { item: 3, low: [-0.07, -0.13, 0.70], high: [0.07, -0.07, 0.74], bytes: 90, ..brows };
        let mut lashes = groom(4, 0, [-0.06, -0.12, 0.58], [0.06, -0.08, 0.62], 10);
        lashes.kind = crate::schema::hash_lower("lashes");
        let [b, l] = face_grooms(&[brows, denser, tall, lashes], head);
        assert_eq!(b.map(|g| g.item), Some(2));
        assert_eq!(l.map(|g| g.item), Some(4));
        denser.kind = 0;
        assert_eq!(face_grooms(&[denser], head), [None, None]);
    }

    #[test]
    fn a_ponytail_takes_a_style_with_a_tail() {
        let head = 0.55;
        let top = groom(10, 7, [-0.08, -0.1, 0.5], [0.08, 0.1, 0.71], 500);
        let tail = groom(12, 7, [-0.05, 0.06, 0.2], [0.05, 0.14, 0.55], 50);
        let long = Style::of(vec![groom(20, 8, [-0.12, -0.1, 0.1], [0.12, 0.12, 0.71], 900)]);
        let ponytail = Style::of(vec![top, tail]);
        assert!(is_tail(&tail, head) && !is_tail(&top, head));
        assert!(ponytail.has_tail(head) && !long.has_tail(head));
        assert!(!Style::of(vec![tail]).has_tail(head), "a tail alone is no ponytail");
        let fitting = [long, ponytail];
        let wanted = Wanted::of("hairponytail_fr1_000_wavy_l08_non_sb_n_full");
        assert!(wanted.tail);
        assert_eq!(default_style(&fitting, head, wanted), Some(1));
        assert_eq!(default_style(&fitting, head, Wanted { tail: false, ..wanted }), Some(0));
    }
}

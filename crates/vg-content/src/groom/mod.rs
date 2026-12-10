//! Strand grooms: the title's hair, beards, brows, body hair and fur,
//! read from their own memory images, and grown into strands.
//!
//! A character's `hair*` drawable is a placeholder (one triangle); the
//! title grows hair from a **groom** at run time: guide curves on a scalp
//! mesh, skinned (`CS_PreSkinSimGuides`), simulated, and interpolated
//! into strands by compute (`CS_InterpolateStrands`), which a vertex
//! program draws as ribbons facing the camera (`VS_HairStrandGeometry`).
//! The grooms are plain payloads: images of two items (a small system
//! page and one graphics page), found by the root's type word.
//!
//! The root (system segment): at +0x1c the type word [`ROOT_TYPE`],
//! +0x30 and +0x40 the corners of its box (in the body's space, as the
//! parts are: the pelvis at the origin), +0x98 the number of bones of
//! its palette and at +0xa0 a pointer to their name hashes, +0xb8 four
//! hashes of its main bones, +0xc8 and +0xcc two words that class it
//! (+0xcc is the hash of `beard`, `brows`, ... for some; the others'
//! words are not names in the dictionary).
//!
//! The groom buffer (the whole graphics segment), as the compute
//! programs read it: at +0x00 the offset of a word per guide (byte 0
//! its weight in the second set, byte 1 that set's lift in millimetres,
//! `lift.rs`; byte 2 how densely strands
//! grow about it, which only the dense counts use), +0x10 and +0x14 the offsets of
//! eight bones and eight weights per guide (the bones numbers into the
//! root's palette of body bones), +0x40 of the scalp's
//! triangles (three 16-bit guide numbers each), +0x44 of the guides'
//! points (four half floats each: the place, then a number that falls
//! from root to tip, kept and not read: the strand's width comes from
//! the title's width atlas, `atlas.rs`), +0x48 of a word per triangle (byte 0 its share of the
//! first set's strands: [`Groom::root_weight`]; byte 2 a scale of the
//! second set's: [`Groom::second_weight`]), +0x58 the number of guides
//! (16 bits) and of triangles (16 bits), +0x5c the points per guide (a
//! byte). A styled groom also has (as the styling program reads them)
//! at +0x20 the offset of its curls ([`Curl`]; their number in the byte
//! at +0x54, the table's end at +0xac) and at +0x24 of four turns per
//! guide. How strands are grown from all this is in `grow.rs`, how
//! grooms make up hairstyles in `style.rs`.
//!
//! The root also holds what the title sizes a groom's draws by (read
//! against the instance records of a captured frame, every groom on
//! screen agreeing): +0xd0 and +0xd4 the whole counts of its two sets
//! of strands ([`Groom::strand_counts`]; the strands drawn are these
//! times the drawn share), +0xe8 a half float, the length along a
//! strand over which its atlas rows run from root to tip, used where
//! bit 2 of the byte at +0x24 is clear ([`Groom::ramp_length`]).
//!
//! Which groom goes with which `hair*` drawable is in the title's
//! character variation data, which is not among the plain payloads;
//! [`fits_head`] tells the grooms that sit on a head of a given height.

use crate::image::Image;
use crate::scan::Item;

pub mod atlas;
pub mod bands;
mod grow;
mod lift;
pub mod library;
pub mod named;
mod style;

pub use grow::{Growth, Roots, Strand, strand_points, strand_skins, strands};
pub use lift::LIFT_PROFILE;
pub use style::{
    Style, Wanted, curly, default_style, face_grooms, is_tail, length_class, preferred_styles,
    scalp_coverage, styles,
};

/// The word at +0x1c of a groom's root.
pub const ROOT_TYPE: u32 = 0x7d8f_3db3;

/// The root's whole count of the groom's first set of strands (`u32`):
/// the sum of its triangles' first bytes ([`Groom::root_weight`]).
pub const ROOT_FIRST_COUNT: usize = 0xd0;
/// The root's whole count of the second set (`u32`).
pub const ROOT_SECOND_COUNT: usize = 0xd4;
/// The root's flags byte whose bit [`ROOT_ROWS_ALONG_T`] makes the atlas
/// rows run along the strand's share `t` instead of its length.
pub const ROOT_FLAGS: usize = 0x24;
/// The bit of [`ROOT_FLAGS`]: the rows along `t` (the instance record's
/// bit 0 at +0x80 copies it).
pub const ROOT_ROWS_ALONG_T: u8 = 1 << 2;
/// The root's ramp length (a half float, metres; the instance record's
/// +0x5e holds its reciprocal).
pub const ROOT_RAMP_LENGTH: usize = 0xe8;
/// The groom buffer's word whose low three bits are the frame mode
/// ([`Groom::frame_mode`]; the interpolation program's `& 7` of +0x50).
pub const FRAME_MODE: usize = 0x50;

/// The system page of a groom is small; larger first pages are not read.
const SMALL_PAGE: u64 = 16 << 10;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    u32_at(b, at).map(f32::from_bits)
}

fn floats3(b: &[u8], at: usize) -> Option<[f32; 3]> {
    Some([f32_at(b, at)?, f32_at(b, at + 4)?, f32_at(b, at + 8)?])
}

/// A half float (IEEE 754 binary16) as a float.
pub fn half(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let exponent = i32::from(bits >> 10 & 0x1f);
    let fraction = f32::from(bits & 0x3ff);
    match exponent {
        0 => sign * fraction * 2f32.powi(-24),
        31 => sign * f32::INFINITY,
        _ => sign * (1.0 + fraction / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// A groom found in an archive: where its image starts, its box and the
/// two words that class it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entry {
    /// Which archive (the caller's numbering).
    pub archive: u8,
    /// The item its image starts at.
    pub item: u32,
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// The words at +0xc8 and +0xcc of the root.
    pub family: u32,
    pub kind: u32,
    /// Coarser levels of detail found behind it.
    pub coarser: u8,
    /// The items those coarser levels' images start at, the finest first
    /// (0 past [`Entry::coarser`]): the title keeps four images a groom,
    /// of 1, 0.61, 0.39 and 0.23 times the guides (the evaluator's feed
    /// 56, section 4).
    pub coarser_items: [u32; MOST_COARSER],
    /// Bytes of its buffer: the denser grooms are the larger.
    pub bytes: u64,
    /// Whether it carries curls (looked at only for grooms whose box
    /// could sit on a head: [`could_be_hair`]).
    pub curled: bool,
    /// The box about its guides' points, where they were read (grooms
    /// that could sit on a head), else its box. The box the root states
    /// is smaller: on the grooms looked at it is the scalp's part about
    /// the roots, the guides hanging 20 to 30 cm lower.
    pub reach_low: [f32; 3],
    pub reach_high: [f32; 3],
}

/// The box about a groom's guides' points.
fn guides_box(groom: &Groom) -> Option<([f32; 3], [f32; 3])> {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in groom.points.iter().filter(|p| p[..3].iter().all(|v| v.is_finite())) {
        for a in 0..3 {
            low[a] = low[a].min(p[a]);
            high[a] = high[a].max(p[a]);
        }
    }
    (low[0] <= high[0]).then_some((low, high))
}

/// The root of a groom, if `system` is one: its box and class words.
pub fn root(system: &[u8]) -> Option<([f32; 3], [f32; 3], u32, u32)> {
    if u32_at(system, 0x1c)? != ROOT_TYPE {
        return None;
    }
    let (low, high) = (floats3(system, 0x30)?, floats3(system, 0x40)?);
    let sane = low.iter().chain(&high).all(|v| v.is_finite() && v.abs() < 100.0) && (0..3).all(|a| low[a] <= high[a]);
    sane.then_some((low, high, u32_at(system, 0xc8)?, u32_at(system, 0xcc)?))
}

/// Every groom among an archive's images (`items`, `bytes` its file):
/// images of a small system page and one graphics page whose root has
/// the groom's type word. Only those system pages are unpacked.
pub fn catalogue(bytes: &[u8], items: &[Item], archive: u8) -> Vec<Entry> {
    let mut out = Vec::new();
    for at in 0..items.len() {
        let Some(range) = crate::image::group(items, at) else {
            continue;
        };
        if range.len() != 2 || items[at].unpacked > SMALL_PAGE {
            continue;
        }
        let Ok(Some(system)) = crate::image::load_system(bytes, items, at) else {
            continue;
        };
        if let Some((low, high, family, kind)) = root(&system) {
            let mut entry = Entry { archive, item: at as u32, low, high, family, kind, coarser: 0, coarser_items: [0; MOST_COARSER], bytes: items[at + 1].unpacked, curled: false, reach_low: low, reach_high: high };
            if could_be_hair(&entry)
                && let Ok(image) = crate::image::load(bytes, items, at)
            {
                entry.curled = !curls(&image.graphics).is_empty();
                if let Some((low, high)) = Groom::read(&image).as_ref().and_then(guides_box) {
                    (entry.reach_low, entry.reach_high) = (low, high);
                }
            }
            out.push(entry);
        }
    }
    finest(out)
}

/// The most coarser levels of detail a groom keeps (the title's four
/// images, the finest first).
pub const MOST_COARSER: usize = 3;

/// A groom's levels of detail lie one after the other with one box, the
/// finest first: only the first of each such run is kept, the others'
/// items noted on it.
fn finest(found: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::with_capacity(found.len() / 3);
    for entry in found {
        let coarser = out.last().is_some_and(|last| last.archive == entry.archive && last.low == entry.low && last.high == entry.high && entry.item.saturating_sub(last.item) <= 8);
        if coarser {
            if let Some(last) = out.last_mut() {
                if let Some(slot) = last.coarser_items.get_mut(usize::from(last.coarser)) {
                    *slot = entry.item;
                }
                last.coarser += 1;
            }
            continue;
        }
        out.push(entry);
    }
    out
}

/// Whether a groom's box could be (a layer of) a head's hair: its top
/// between the height of a child's head and a tall man's, centred left
/// to right, no wider than shoulders. Only such grooms' buffers are
/// unpacked by [`catalogue`] (to see whether they curl).
pub fn could_be_hair(entry: &Entry) -> bool {
    (0.55..0.95).contains(&entry.high[2]) && ((entry.low[0] + entry.high[0]) * 0.5).abs() < 0.06 && entry.high[0] - entry.low[0] < 0.5
}

/// Whether a groom's box covers a scalp on a head whose bone stands at
/// height `head` (in the body's space, the face toward -y): its top 12
/// to 22 cm above the bone (the crown), centred left to right, as wide
/// as a head at least and no wider than shoulders, reaching from the
/// forehead to the back of the head, not far below the neck. A beard's,
/// brows' or a face's fine hair does not reach the back; a fringe or a
/// bun alone is narrower; body hair and animals' fur are wider or
/// longer.
pub fn fits_head(entry: &Entry, head: f32) -> bool {
    box_fits_head(entry.low, entry.high, head)
}

/// [`fits_head`] for a box: a groom's, or the union of a style's.
pub fn box_fits_head(low: [f32; 3], high: [f32; 3], head: f32) -> bool {
    let top = high[2] - head;
    let middle = (low[0] + high[0]) * 0.5;
    let width = high[0] - low[0];
    (0.12..0.22).contains(&top) && middle.abs() < 0.05 && (0.12..0.5).contains(&width) && low[1] < -0.06 && high[1] > 0.06 && low[2] > head - 0.7
}

/// A curl: a 2D path a strand's points are moved along, across the
/// strand, as the styling program (`CS_InterpolateStrandStyle`) reads
/// it from the groom's buffer. Each sample is three numbers: the place
/// across (10 bits each, within the box from `start` to `end`, metres)
/// and how far along the strand the point lands (12 bits, a share of
/// its length out of 4,095), so a curl also shortens the strand.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curl {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub samples: Vec<[u16; 3]>,
}

impl Curl {
    /// The sample at `t` (0 at the root, 1 at the tip), between the two
    /// samples about it: the offset across (metres) and the share of the
    /// strand's length the point lands at.
    pub fn at(&self, t: f32) -> ([f32; 2], f32) {
        let n = self.samples.len();
        if n == 0 {
            return ([0.0; 2], t);
        }
        let place = t.clamp(0.0, 1.0) * (n - 1).max(1) as f32;
        let segment = (place as usize).min(n.saturating_sub(2));
        let frac = (place - segment as f32).clamp(0.0, 1.0);
        let (a, b) = (self.samples[segment], self.samples[(segment + 1).min(n - 1)]);
        let lerp = |c: usize| f32::from(a[c]) + (f32::from(b[c]) - f32::from(a[c])) * frac;
        let across = |c: usize| self.start[c] + (self.end[c] - self.start[c]) / 1023.0 * lerp(c);
        ([across(0), across(1)], lerp(2) / 4095.0)
    }
}

/// A groom's guides and scalp, read from its image.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Groom {
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub points_per_guide: usize,
    /// The guides' points, guide by guide from the root: the place and
    /// the number that falls from root to tip (as stored, not read).
    pub points: Vec<[f32; 4]>,
    /// The scalp's triangles, as guide numbers.
    pub triangles: Vec<[u32; 3]>,
    /// The word per triangle at the offset in +0x48, as stored (empty if
    /// the table does not read).
    pub triangle_words: Vec<u32>,
    /// How densely strands grow about each guide (0-255; byte 2 of its
    /// word): the dense counts' spread, not read by the title's rooting.
    pub density: Vec<u8>,
    /// Byte 0 of each guide's word: the weight of the second set's roots
    /// about it ([`Groom::second_weight`]).
    pub guide_weights: Vec<u8>,
    /// Byte 1 of each guide's word: how far the second set's strands
    /// about it are lifted off their guides' blend, millimetres
    /// (`lift.rs`).
    pub lifts: Vec<u8>,
    /// Sixteen bytes from root to tip ([`LIFT_PROFILE`]): a second-set
    /// strand's lift at a point is `1 - byte / 255` of its root's;
    /// zeros (the lift whole) where the head is too short.
    pub lift_profile: [u8; 16],
    /// The groom's curls, if it is styled; each strand takes one.
    pub curls: Vec<Curl>,
    /// Per guide four turns of the strand's frame about the strand, from
    /// root to tip (a byte each: -pi to pi), which turn a curl's plane
    /// along the strand; empty if the groom has none.
    pub twists: Vec<[u8; 4]>,
    /// Per guide its skin: eight bones (numbers into [`Groom::palette`])
    /// and their weights out of 255; empty if the tables do not read.
    pub skin: Vec<([u8; 8], [u8; 8])>,
    /// The hashes of the palette's bones' names in lower case (the body
    /// skeleton's: `BM_Neck1`, `BM_Head`, ...).
    pub palette: Vec<u32>,
    /// Per guide the strand types' cumulative weights (the offset in
    /// +0x0c, four bytes, the first three rising, the fourth 255): a
    /// strand's type is how many of its root's blended thresholds fall
    /// under a random number (`CS_InterpolateStrands`, the evaluator's
    /// feed 68, A3); empty if the table does not read.
    pub type_weights: Vec<[u8; 4]>,
    /// Per guide the curls' cumulative weights (the offset in +0x28, four
    /// bytes, as [`Groom::type_weights`]): a strand's curl is how many of
    /// its root's blended thresholds fall under a random number of its
    /// own, modulo the number of curls (`CS_InterpolateStrands`, bits 2-3
    /// of the root point's last word, which the style program adds to the
    /// curl it reads); empty if the table does not read.
    pub curl_weights: Vec<[u8; 4]>,
    /// How a strand's frame across it starts ([`FRAME_MODE`], three
    /// bits): 0 along the scalp triangle's first edge, 1 a direction the
    /// program works out from the strand (not ported), 2 and 3 a random
    /// one in the triangle's plane; all but 1 mirror half the curls.
    pub frame_mode: u8,
    /// The two random cuts of a strand's length (+0x64, +0x68).
    pub length_cuts: [LengthCut; 2],
    /// The groom's seed (+0x80): times 658,489 it is mixed into every
    /// strand's random numbers.
    pub seed: u32,
    /// The width row the groom's page fills, where its flag says so
    /// ([`bands::page_width`]); else the instance's row (not found).
    pub page_width: Option<atlas::WidthRow>,
    /// The whole counts of the first and second set of strands
    /// ([`ROOT_FIRST_COUNT`], [`ROOT_SECOND_COUNT`]); zero where the root
    /// is too short.
    pub strand_counts: [u32; 2],
    /// The length along a strand (metres) its atlas rows run over from
    /// root to tip, past which the tip's sample holds
    /// ([`ROOT_RAMP_LENGTH`]); `None` where the rows run along the
    /// strand's share `t` ([`ROOT_ROWS_ALONG_T`]).
    pub ramp_length: Option<f32>,
}

/// A random cut of a strand's length (a pair of half floats): the strand
/// keeps `1 - amount (1 - lerp(floor, 1, u))` of its length, `u` a random
/// number of the strand; no cut where the amount is 0 (most grooms).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LengthCut {
    pub amount: f32,
    pub floor: f32,
}

impl LengthCut {
    /// The cut at +`at`: the amount the low half, the floor the high.
    fn read(buffer: &[u8], at: usize) -> LengthCut {
        let word = |k: usize| u16_at(buffer, at + 2 * k).map_or(0.0, half);
        LengthCut { amount: word(0), floor: word(1) }
    }

    /// The share of its length a strand keeps for the random number `u`.
    pub fn share(&self, u: f32) -> f32 {
        let kept = self.floor + (1.0 - self.floor) * u;
        (1.0 - self.amount * (1.0 - kept)).clamp(0.0, 1.0)
    }
}

/// The strand types' cumulative weights: four bytes per guide at the
/// offset in +0x0c.
fn type_weights(buffer: &[u8], guides: usize) -> Vec<[u8; 4]> {
    let Some(start) = table(buffer, 0x0c, 4 * guides) else {
        return Vec::new();
    };
    (0..guides).map(|g| std::array::from_fn(|k| buffer[start + 4 * g + k])).collect()
}

/// The curls' cumulative weights: four bytes per guide at the offset in
/// +0x28.
fn curl_weights(buffer: &[u8], guides: usize) -> Vec<[u8; 4]> {
    let Some(start) = table(buffer, 0x28, 4 * guides) else {
        return Vec::new();
    };
    (0..guides).map(|g| std::array::from_fn(|k| buffer[start + 4 * g + k])).collect()
}

/// The guides' skin: at the offset in +0x10 eight bone numbers per guide,
/// at the offset in +0x14 eight weights adding up to 255 (as the
/// skinning program `CS_PreSkinSimGuides` reads them; which table is
/// which was settled by the weights' sums on the data).
fn guide_skin(buffer: &[u8], guides: usize) -> Vec<([u8; 8], [u8; 8])> {
    let (Some(bones), Some(weights)) = (table(buffer, 0x10, 8 * guides), table(buffer, 0x14, 8 * guides)) else {
        return Vec::new();
    };
    (0..guides).map(|g| (std::array::from_fn(|k| buffer[bones + 8 * g + k]), std::array::from_fn(|k| buffer[weights + 8 * g + k]))).collect()
}

/// The palette of a groom's root: at +0x98 the number of bones, at +0xa0
/// a pointer to their 32-bit name hashes.
fn palette(system: &[u8]) -> Vec<u32> {
    let count = u16_at(system, 0x98).map_or(0, usize::from);
    let Some(at) = crate::model::pointer(system, 0xa0) else {
        return Vec::new();
    };
    (0..count).map_while(|k| u32_at(system, at + 4 * k)).collect()
}

/// The parts of a groom buffer's head this reader takes.
struct Head {
    attributes: usize,
    triangles: usize,
    points: usize,
    guides: usize,
    triangle_count: usize,
    points_per_guide: usize,
}

impl Head {
    fn read(buffer: &[u8]) -> Option<Head> {
        let offset = |at: usize| u32_at(buffer, at).map(|v| v as usize);
        let head = Head {
            attributes: offset(0x00)?,
            triangles: offset(0x40)?,
            points: offset(0x44)?,
            guides: usize::from(u16_at(buffer, 0x58)?),
            triangle_count: usize::from(u16_at(buffer, 0x5a)?),
            points_per_guide: usize::from(*buffer.get(0x5c)?),
        };
        let fits = |start: usize, len: usize| start.checked_add(len).is_some_and(|end| start >= 0x60 && end <= buffer.len());
        let sound = head.guides > 0
            && head.triangle_count > 0
            && (2..=64).contains(&head.points_per_guide)
            && fits(head.attributes, 4 * head.guides)
            && fits(head.triangles, 6 * head.triangle_count)
            && fits(head.points, 8 * head.guides * head.points_per_guide);
        sound.then_some(head)
    }
}

/// An offset in a groom buffer's head that leads to `len` bytes inside it.
fn table(buffer: &[u8], at: usize, len: usize) -> Option<usize> {
    let start = u32_at(buffer, at)? as usize;
    (start >= 0x60 && start != u32::MAX as usize && start.checked_add(len)? <= buffer.len()).then_some(start)
}

/// The root's two whole strand counts ([`ROOT_FIRST_COUNT`],
/// [`ROOT_SECOND_COUNT`]).
fn strand_counts(system: &[u8]) -> [u32; 2] {
    [ROOT_FIRST_COUNT, ROOT_SECOND_COUNT].map(|at| u32_at(system, at).unwrap_or(0))
}

/// The root's ramp length where its rows run along the strand's length
/// ([`ROOT_RAMP_LENGTH`], [`ROOT_ROWS_ALONG_T`]).
fn ramp_length(system: &[u8]) -> Option<f32> {
    if system.get(ROOT_FLAGS)? & ROOT_ROWS_ALONG_T != 0 {
        return None;
    }
    let length = half(u16_at(system, ROOT_RAMP_LENGTH)?);
    (length.is_finite() && length > 0.0).then_some(length)
}

/// The word per triangle at the offset in +0x48.
fn triangle_words(buffer: &[u8], triangles: usize) -> Vec<u32> {
    let Some(start) = table(buffer, 0x48, 4 * triangles) else {
        return Vec::new();
    };
    (0..triangles)
        .filter_map(|t| u32_at(buffer, start + 4 * t))
        .collect()
}

/// The guides' turns: four bytes per guide at the offset in +0x24.
fn twists(buffer: &[u8], guides: usize) -> Vec<[u8; 4]> {
    let Some(start) = table(buffer, 0x24, 4 * guides) else {
        return Vec::new();
    };
    (0..guides).map(|g| std::array::from_fn(|k| buffer[start + 4 * g + k])).collect()
}

/// The curls: their number in the byte at +0x54, the table at the offset
/// in +0x20 (each: four half floats, the box's corners, then the
/// samples, a word each), its end at the offset in +0xac.
fn curls(buffer: &[u8]) -> Vec<Curl> {
    let count = usize::from(buffer.get(0x54).copied().unwrap_or(0));
    let (Some(start), Some(end)) = (u32_at(buffer, 0x20).map(|v| v as usize), u32_at(buffer, 0xac).map(|v| v as usize)) else {
        return Vec::new();
    };
    if count == 0 || end <= start || (end - start) % count != 0 {
        return Vec::new();
    }
    let size = (end - start) / count;
    if size < 16 || (size - 8) % 4 != 0 || table(buffer, 0x20, count * size).is_none() {
        return Vec::new();
    }
    (0..count)
        .map(|k| {
            let at = start + k * size;
            let h = |i: usize| u16_at(buffer, at + 2 * i).map_or(0.0, half);
            let samples = (0..(size - 8) / 4)
                .filter_map(|i| u32_at(buffer, at + 8 + 4 * i))
                .map(|w| [(w & 0x3ff) as u16, (w >> 10 & 0x3ff) as u16, (w >> 20) as u16])
                .collect();
            Curl { start: [h(0), h(1)], end: [h(2), h(3)], samples }
        })
        .collect()
}

impl Groom {
    /// The groom of an image, if it is one whose buffer reads.
    pub fn read(image: &Image) -> Option<Groom> {
        let (low, high, _, _) = root(&image.system)?;
        let buffer = image.graphics.as_slice();
        let head = Head::read(buffer)?;
        let points = (0..head.guides * head.points_per_guide)
            .map(|k| {
                let at = head.points + 8 * k;
                std::array::from_fn(|c| u16_at(buffer, at + 2 * c).map_or(0.0, half))
            })
            .collect();
        let mut triangles = Vec::with_capacity(head.triangle_count);
        for t in 0..head.triangle_count {
            let corner = |c: usize| u16_at(buffer, head.triangles + 6 * t + 2 * c).map(u32::from);
            let tri = [corner(0)?, corner(1)?, corner(2)?];
            if tri.iter().any(|&g| g as usize >= head.guides) {
                return None;
            }
            triangles.push(tri);
        }
        let guide_byte = |k: usize| (0..head.guides).map(|g| buffer[head.attributes + 4 * g + k]).collect();
        let density = guide_byte(2);
        let guide_weights = guide_byte(0);
        let lifts = guide_byte(1);
        let triangle_words = triangle_words(buffer, head.triangle_count);
        let twists = twists(buffer, head.guides);
        let curls = curls(buffer);
        let skin = guide_skin(buffer, head.guides);
        let palette = palette(&image.system);
        let type_weights = type_weights(buffer, head.guides);
        let curl_weights = curl_weights(buffer, head.guides);
        // The head's later fields, where the head reaches them (its
        // tables start after it).
        let head_end = head.attributes.min(head.triangles).min(head.points);
        let in_head = |at: usize| at + 4 <= head_end;
        let length_cuts = [0x64, 0x68].map(|at| if in_head(at) { LengthCut::read(buffer, at) } else { LengthCut::default() });
        let frame_mode = if in_head(FRAME_MODE) { buffer[FRAME_MODE] & 7 } else { 0 };
        let lift_profile = if in_head(LIFT_PROFILE + 12) { std::array::from_fn(|k| buffer[LIFT_PROFILE + k]) } else { [0; 16] };
        let seed = if in_head(0x80) { u32_at(buffer, 0x80).unwrap_or(0) } else { 0 };
        Some(Groom {
            low,
            high,
            points_per_guide: head.points_per_guide,
            points,
            triangles,
            triangle_words,
            density,
            guide_weights,
            lifts,
            lift_profile,
            curls,
            twists,
            skin,
            palette,
            type_weights,
            curl_weights,
            frame_mode,
            length_cuts,
            seed,
            page_width: bands::page_width(&image.system),
            strand_counts: strand_counts(&image.system),
            ramp_length: ramp_length(&image.system),
        })
    }

    /// The area of its scalp, the triangles between its guides' roots
    /// (square metres): where its strands grow.
    pub fn scalp_area(&self) -> f32 {
        let root = |g: u32| self.guide(g as usize).first().map_or([0.0; 3], |p| [p[0], p[1], p[2]]);
        self.triangles
            .iter()
            .map(|t| {
                let (a, b, c) = (root(t[0]), root(t[1]), root(t[2]));
                let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
            })
            .sum()
    }

    /// The weight of triangle `triangle` in the first set: byte 0 of its
    /// word, the strands it roots of the whole count (the bytes sum to
    /// [`ROOT_FIRST_COUNT`] in every groom checked). The interpolation
    /// program (`CS_InterpolateStrands`, first set) picks a triangle by a
    /// hash and keeps the root where a random number falls under this
    /// over the groom's mean ([`Groom::root_weights`]); 1 where the
    /// table does not read.
    pub fn root_weight(&self, triangle: usize) -> f32 {
        self.triangle_words.get(triangle).map_or(1.0, |w| f32::from(*w as u8))
    }

    /// The weight of a root on triangle `triangle` in the second set, its
    /// place blended by `blend`: byte 2 of the triangle's word, at least
    /// one, times the blend of its guides' first bytes, as the second
    /// set's program weighs it (byte 1 of the word holds the product).
    pub fn second_weight(&self, triangle: usize, blend: [f32; 3]) -> f32 {
        let scale = self.triangle_words.get(triangle).map_or(1, |w| (w >> 16) as u8).max(1);
        let Some(tri) = self.triangles.get(triangle) else {
            return 0.0;
        };
        let guide = |g: u32| f32::from(self.guide_weights.get(g as usize).copied().unwrap_or(1));
        f32::from(scale) * tri.iter().zip(blend).map(|(&g, b)| guide(g) * b).sum::<f32>()
    }

    /// The mean weight over the triangles of the first set and of the
    /// second (a root at a triangle's centre), the divisors the programs
    /// keep their roots by: the title passes the drawn share times this
    /// as a constant (checked: 5.649 against 5.646 and 2.4069 against
    /// 2.4064 for the protagonist's main groom's two sets).
    pub fn root_weights(&self) -> [f32; 2] {
        let count = self.triangles.len().max(1) as f32;
        let first: f32 = (0..self.triangles.len()).map(|t| self.root_weight(t)).sum();
        let second: f32 = (0..self.triangles.len()).map(|t| self.second_weight(t, [1.0 / 3.0; 3])).sum();
        [first / count, second / count]
    }

    /// The points of guide `guide`, root first.
    pub fn guide(&self, guide: usize) -> &[[f32; 4]] {
        let n = self.points_per_guide;
        self.points.get(guide * n..guide * n + n).unwrap_or(&[])
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn half_bits(v: f32) -> u16 {
        // Enough for the test's numbers: normal halves only.
        if v == 0.0 {
            return 0;
        }
        let sign = if v < 0.0 { 0x8000 } else { 0 };
        let a = v.abs();
        let exponent = a.log2().floor() as i32;
        let fraction = ((a / 2f32.powi(exponent) - 1.0) * 1024.0).round() as u16;
        sign | ((exponent + 15) as u16) << 10 | fraction
    }

    /// A made-up groom: four guides on a square scalp, two triangles,
    /// each guide hanging straight down `points` points.
    pub(crate) fn image(points: usize) -> Image {
        let mut system = vec![0u8; 0xe0];
        system[0x1c..0x20].copy_from_slice(&ROOT_TYPE.to_le_bytes());
        for (i, v) in [-0.1f32, -0.1, 0.5, 0.1, 0.1, 0.7].iter().enumerate() {
            let at = if i < 3 { 0x30 + 4 * i } else { 0x40 + 4 * (i - 3) };
            system[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        let guides = 4;
        let mut buffer = vec![0u8; 0x60];
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let attributes = buffer.len();
        put(&mut buffer, 0x00, attributes as u32);
        for _ in 0..guides {
            buffer.extend_from_slice(&[0, 0, 200, 255]);
        }
        let triangles = buffer.len();
        put(&mut buffer, 0x40, triangles as u32);
        for g in [0u16, 1, 2, 2, 1, 3] {
            buffer.extend_from_slice(&g.to_le_bytes());
        }
        buffer.resize(buffer.len().next_multiple_of(8), 0);
        let start = buffer.len();
        put(&mut buffer, 0x44, start as u32);
        let roots = [[-0.1f32, -0.1], [0.1, -0.1], [-0.1, 0.1], [0.1, 0.1]];
        for r in roots {
            for k in 0..points {
                let p = [r[0], r[1], 0.7 - 0.05 * k as f32, 0.01 * (points - k) as f32];
                for c in p {
                    buffer.extend_from_slice(&half_bits(c).to_le_bytes());
                }
            }
        }
        buffer[0x58..0x5a].copy_from_slice(&(guides as u16).to_le_bytes());
        buffer[0x5a..0x5c].copy_from_slice(&2u16.to_le_bytes());
        buffer[0x5c] = points as u8;
        Image { system, graphics: buffer }
    }

    #[test]
    fn halves_read() {
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0xc000), -2.0);
        assert_eq!(half(0x3800), 0.5);
        assert!((half(half_bits(0.123)) - 0.123).abs() < 1e-3);
    }

    #[test]
    fn a_grooms_scalp_area_is_its_root_triangles() {
        // Four roots on a 0.2 m square: two triangles, 0.04 square metres.
        let groom = Groom::read(&image(3)).unwrap();
        assert!((groom.scalp_area() - 0.04).abs() < 1e-3, "{}", groom.scalp_area());
    }

    #[test]
    fn a_groom_reads_its_guides_skin_and_its_palette() {
        let mut image = image(3);
        // The palette: two bone hashes behind the pointer at +0xa0.
        image.system[0x98..0x9a].copy_from_slice(&2u16.to_le_bytes());
        image.system[0xa0..0xa8].copy_from_slice(&(crate::image::SYSTEM_BASE + 0xd0).to_le_bytes());
        image.system[0xd0..0xd4].copy_from_slice(&0xaaaa_0001u32.to_le_bytes());
        image.system[0xd4..0xd8].copy_from_slice(&0xbbbb_0002u32.to_le_bytes());
        // Eight bones and eight weights per guide (four guides).
        let bones = image.graphics.len();
        image.graphics.extend((0..4).flat_map(|g: u8| [g % 2, 1 - g % 2, 0, 0, 0, 0, 0, 0]));
        let weights = image.graphics.len();
        image.graphics.extend((0..4).flat_map(|_| [200u8, 55, 0, 0, 0, 0, 0, 0]));
        image.graphics[0x10..0x14].copy_from_slice(&(bones as u32).to_le_bytes());
        image.graphics[0x14..0x18].copy_from_slice(&(weights as u32).to_le_bytes());
        let groom = Groom::read(&image).unwrap();
        assert_eq!(groom.palette, vec![0xaaaa_0001, 0xbbbb_0002]);
        assert_eq!(groom.skin.len(), 4);
        assert_eq!(groom.skin[1].0[..2], [1, 0]);
        assert_eq!(groom.skin[1].1[..2], [200, 55]);
    }

    #[test]
    fn a_groom_reads_its_guides_and_scalp() {
        let groom = Groom::read(&image(5)).unwrap();
        assert_eq!((groom.points_per_guide, groom.points.len(), groom.triangles.len()), (5, 20, 2));
        assert_eq!(groom.triangles[1], [2, 1, 3]);
        let tip = groom.guide(3)[4];
        assert!((tip[0] - 0.1).abs() < 1e-3 && (tip[2] - 0.5).abs() < 1e-3, "{tip:?}");
        assert_eq!(groom.density, vec![200; 4]);
        // Not a groom: another type word, or a triangle past the guides.
        let mut other = image(5);
        other.system[0x1c] ^= 1;
        assert_eq!(Groom::read(&other), None);
        let mut past = image(5);
        let at = u32_at(&past.graphics, 0x40).unwrap() as usize;
        past.graphics[at..at + 2].copy_from_slice(&9u16.to_le_bytes());
        assert_eq!(Groom::read(&past), None);
    }

    #[test]
    fn a_styled_groom_reads_its_curls_and_turns() {
        let mut image = image(5);
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let b = &mut image.graphics;
        let turns = b.len();
        put(b, 0x24, turns as u32);
        for g in 0..4u8 {
            b.extend_from_slice(&[g, 64, 128, 255]);
        }
        let curls = b.len();
        put(b, 0x20, curls as u32);
        b[0x54] = 2;
        for k in 0..2u32 {
            for v in [-0.01f32, -0.02, 0.01, 0.02] {
                b.extend_from_slice(&half_bits(v).to_le_bytes());
            }
            for sample in [0u32, 1023 | 1023 << 10 | 4095 << 20, k] {
                b.extend_from_slice(&sample.to_le_bytes());
            }
        }
        let end = b.len() as u32;
        put(b, 0xac, end);
        let groom = Groom::read(&image).unwrap();
        assert_eq!(groom.twists, vec![[0, 64, 128, 255], [1, 64, 128, 255], [2, 64, 128, 255], [3, 64, 128, 255]]);
        assert_eq!(groom.curls.len(), 2);
        assert_eq!(groom.curls[1].samples, vec![[0, 0, 0], [1023, 1023, 4095], [1, 0, 0]]);
        let (offset, share) = groom.curls[0].at(0.5);
        assert!((offset[0] - 0.01).abs() < 1e-4 && (offset[1] - 0.02).abs() < 1e-4 && share == 1.0, "{offset:?} {share}");
        // No table: an unstyled groom.
        assert!(Groom::read(&super::tests::image(5)).unwrap().curls.is_empty());
    }

    #[test]
    fn a_head_groom_is_told_by_its_box() {
        let entry = |low: [f32; 3], high: [f32; 3]| Entry { archive: 0, item: 0, low, high, family: 0, kind: 0, coarser: 0, coarser_items: [0; MOST_COARSER], bytes: 0, curled: false, reach_low: low, reach_high: high };
        // A scalp over a head bone at 0.555, a beard, a dog's fur.
        assert!(fits_head(&entry([-0.08, -0.1, 0.56], [0.08, 0.1, 0.71]), 0.555));
        assert!(!fits_head(&entry([-0.09, -0.16, 0.53], [0.09, -0.03, 0.68]), 0.649));
        assert!(!fits_head(&entry([-0.27, -0.35, -0.2], [0.27, 0.65, 0.29]), 0.555));
        // A face's fine hair: no reach to the back of the head.
        assert!(!fits_head(&entry([-0.08, -0.12, 0.6], [0.08, 0.0, 0.71]), 0.555));
        // Levels of detail of one groom: the finest kept.
        let a = Entry { item: 10, ..entry([0.0; 3], [1.0; 3]) };
        let kept = finest(vec![a, Entry { item: 12, ..a }, Entry { item: 14, ..a }, Entry { item: 16, ..entry([0.0; 3], [2.0; 3]) }]);
        assert_eq!(kept.iter().map(|e| (e.item, e.coarser)).collect::<Vec<_>>(), vec![(10, 2), (16, 0)]);
        assert_eq!(kept[0].coarser_items, [12, 14, 0]);
    }
}

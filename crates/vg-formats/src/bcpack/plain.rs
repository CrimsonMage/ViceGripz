//! BC1, BC3, BC4 and BC5 blocks from their records. A block is one or two
//! of two parts: colour (two RGB565 endpoints and 16 two-bit indices: BC1,
//! the second half of BC3) and alpha (two 8-bit endpoints and 16 three-bit
//! indices: BC4, both halves of BC5, the first of BC3). A record gives each
//! endpoint and index as a residual against a reference block's, summed
//! modulo the field's width. The fields of a block lie in one or two
//! machine words here, and every field is summed and recoded at once.

use super::{DICTIONARY, Error, HISTORY, Lanes, Reader, interleave};

/// A block's endpoints (one to a byte) and its indices (16 to a word, pixel
/// 0 lowest, in the order of the endpoint line: not yet the format's codes).
#[derive(Clone, Copy, Default)]
pub(super) struct Plain {
    ep: u64,
    ix: [u64; 2],
}

/// One of the four formats: which fields its blocks have.
pub(super) struct Format {
    /// Endpoint bytes, and index values in the table file's entries.
    ep: usize,
    ix: usize,
    /// The endpoints' bits.
    mask: u64,
    /// Bits of an index in each word.
    bits: [u32; 2],
}

/// The bits of a colour part's endpoints: R G B of 5, 6 and 5 bits, twice.
const COLOR: u64 = 0x1f3f_1f1f_3f1f;

pub(super) const BC1: Format = Format {
    ep: 6,
    ix: 16,
    mask: COLOR,
    bits: [2, 0],
};
pub(super) const BC3: Format = Format {
    ep: 8,
    ix: 32,
    mask: COLOR | 0xffff << 48,
    bits: [3, 2],
};
pub(super) const BC4: Format = Format {
    ep: 2,
    ix: 16,
    mask: 0xffff,
    bits: [3, 0],
};
pub(super) const BC5: Format = Format {
    ep: 4,
    ix: 32,
    mask: 0xffff_ffff,
    bits: [3, 3],
};

impl Format {
    /// The table file's dictionary for the format: per entry the endpoints,
    /// then the indices, a byte each.
    pub(super) fn dictionary(&self, r: &mut Reader) -> Vec<Plain> {
        (0..DICTIONARY)
            .map(|_| {
                let mut ep = [0; 8];
                ep[..self.ep].fill_with(|| r.u8());
                let mut ix = [0; 2];
                for p in 0..self.ix {
                    let bits = self.bits[p / 16];
                    ix[p / 16] |=
                        (u64::from(r.u8()) & ((1 << bits) - 1)) << (bits * (p % 16) as u32);
                }
                Plain {
                    ep: u64::from_le_bytes(ep) & self.mask,
                    ix,
                }
            })
            .collect()
    }
}

/// The residual index tables as words to or together: per symbol, the
/// indices it stands for at their place in the block (colour: the four of
/// a 2x2 quad, placed for the top left quad) or side by side (alpha: two
/// pixels in raster order).
pub(super) fn quads(rank: [u8; 256]) -> [u32; 256] {
    rank.map(|v| u32::from(v & 0xf) | u32::from(v >> 4) << 8)
}

pub(super) fn pairs(rank: [u8; 64]) -> [u8; 64] {
    rank.map(|v| v & 7 | (v >> 4 & 7) << 3)
}

/// Up to eight bytes of a record as a word.
fn word(bytes: &[u8]) -> u64 {
    let mut word = [0; 8];
    word[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(word)
}

/// In every byte: the zigzag residual (0, -1, 1, -2, ...) modulo 256.
fn zigzag(v: u64) -> u64 {
    (v >> 1 & 0x7f7f_7f7f_7f7f_7f7f) ^ ((v & 0x0101_0101_0101_0101) * 0xff)
}

/// The sum of each field of `a` and `b` modulo the field's width, where
/// `top` has the top bit of every field: the bits below are added (no
/// carry leaves a field), the top bits without carry.
fn sum(a: u64, b: u64, top: u64) -> u64 {
    ((a & !top) + (b & !top)) ^ (a ^ b) & top
}

const BYTES: u64 = 0x8080_8080_8080_8080;
const TWOS: u64 = 0xaaaa_aaaa;
const THREES: u64 = 0x9249_2492_4924;

/// A colour part's index residuals: four symbols, a 2x2 quad each.
fn color_indices(quad: &[u32; 256], s: &[u8]) -> u64 {
    let q = |k: usize| u64::from(quad[usize::from(s[k])]);
    q(0) | q(1) << 4 | q(2) << 16 | q(3) << 20
}

/// An alpha part's index residuals: eight symbols, two pixels each.
fn alpha_indices(pair: &[u8; 64], s: &[u8]) -> u64 {
    (0..8).fold(0, |ix, k| {
        ix | u64::from(pair[usize::from(s[k] & 63)]) << (6 * k)
    })
}

/// A BC1 block of six endpoint fields and 16 indices along the endpoint
/// line, whose codes are 0, 2, 3, 1.
fn color(ep: u64, ix: u64) -> u64 {
    let e = |k: u32| ep >> (8 * k) & 0xff;
    let c0 = e(0) << 11 | e(1) << 5 | e(2);
    let c1 = e(3) << 11 | e(4) << 5 | e(5);
    let (low, high) = (ix & 0x5555_5555, ix >> 1 & 0x5555_5555);
    c0 | c1 << 16 | ((low ^ high) << 1 | high) << 32
}

/// A BC4 block of two endpoints (kept 128 below their stored value) and 16
/// indices along the endpoint line, whose codes are 0, 2, 3, 4, 5, 6, 7, 1.
fn alpha(ep: u64, ix: u64) -> u64 {
    const LOW: u64 = THREES >> 2;
    let any = (ix | ix >> 1 | ix >> 2) & LOW;
    let last = ix & ix >> 1 & ix >> 2 & LOW;
    (ep ^ 0x8080) & 0xffff | ((ix & !(last * 7)) + any) << 16
}

/// The record's endpoint and index references, and the blocks they name
/// for block `i`: 0 none, else that many blocks back, before the first
/// block into the dictionary.
fn references<'a>(
    s: &[u8; 32],
    paired: bool,
    i: usize,
    history: &'a [Plain; HISTORY],
    dictionary: &'a [Plain],
) -> (&'a Plain, &'a Plain) {
    const ZERO: Plain = Plain { ep: 0, ix: [0; 2] };
    let (d, ix) = if paired {
        (interleave(s[0], s[1]), interleave(s[2], s[3]))
    } else {
        (s[0], s[1])
    };
    let delta = (d >> 1) ^ (d & 1).wrapping_neg();
    let pick = |r: usize| match r {
        0 => &ZERO,
        r if r <= i => &history[(i - r) % HISTORY],
        r => &dictionary[(r - i - 1) % DICTIONARY],
    };
    (
        pick(usize::from(ix.wrapping_add(delta))),
        pick(usize::from(ix)),
    )
}

/// What the block functions need of the tables.
pub(super) struct Tables {
    pub(super) quad1: [u32; 256],
    pub(super) pair3: [u8; 64],
    pub(super) quad3: [u32; 256],
    pub(super) pair4: [u8; 64],
    pub(super) pair5: [u8; 64],
    pub(super) bc1: Vec<Plain>,
    pub(super) bc3: Vec<Plain>,
    pub(super) bc4: Vec<Plain>,
    pub(super) bc5: Vec<Plain>,
}

pub(super) fn bc1(lanes: &mut Lanes, dst: &mut [u8], t: &Tables) -> Result<(), Error> {
    let mut history = [Plain::default(); HISTORY];
    lanes.blocks(dst, 8, |i, s, block| {
        let (e, x) = references(s, false, i, &history, &t.bc1);
        let ep = sum(zigzag(word(&s[2..8])), e.ep, BYTES) & BC1.mask;
        let ix = sum(color_indices(&t.quad1, &s[8..12]), x.ix[0], TWOS);
        history[i % HISTORY] = Plain { ep, ix: [ix, 0] };
        block.copy_from_slice(&color(ep, ix).to_le_bytes());
        Ok(())
    })
}

pub(super) fn bc4(lanes: &mut Lanes, dst: &mut [u8], t: &Tables) -> Result<(), Error> {
    let mut history = [Plain::default(); HISTORY];
    lanes.blocks(dst, 8, |i, s, block| {
        let (e, x) = references(s, false, i, &history, &t.bc4);
        let ep = sum(zigzag(word(&s[2..4])), e.ep, BYTES) & BC4.mask;
        let ix = sum(alpha_indices(&t.pair4, &s[4..12]), x.ix[0], THREES);
        history[i % HISTORY] = Plain { ep, ix: [ix, 0] };
        block.copy_from_slice(&alpha(ep, ix).to_le_bytes());
        Ok(())
    })
}

/// Alpha, then colour; the colour lanes carry each channel's two endpoints
/// together.
pub(super) fn bc3(lanes: &mut Lanes, dst: &mut [u8], t: &Tables) -> Result<(), Error> {
    let mut history = [Plain::default(); HISTORY];
    lanes.blocks(dst, 16, |i, s, block| {
        let (e, x) = references(s, true, i, &history, &t.bc3);
        let residual = word(&[s[14], s[16], s[18], s[15], s[17], s[19], s[4], s[5]]);
        let ep = sum(zigzag(residual), e.ep, BYTES) & BC3.mask;
        let ix = [
            sum(alpha_indices(&t.pair3, &s[6..14]), x.ix[0], THREES),
            sum(color_indices(&t.quad3, &s[20..24]), x.ix[1], TWOS),
        ];
        history[i % HISTORY] = Plain { ep, ix };
        block[..8].copy_from_slice(&alpha(ep >> 48, ix[0]).to_le_bytes());
        block[8..].copy_from_slice(&color(ep, ix[1]).to_le_bytes());
        Ok(())
    })
}

/// Two alpha parts.
pub(super) fn bc5(lanes: &mut Lanes, dst: &mut [u8], t: &Tables) -> Result<(), Error> {
    let mut history = [Plain::default(); HISTORY];
    lanes.blocks(dst, 16, |i, s, block| {
        let (e, x) = references(s, true, i, &history, &t.bc5);
        let ep = sum(zigzag(word(&s[4..8])), e.ep, BYTES) & BC5.mask;
        let ix = [
            sum(alpha_indices(&t.pair5, &s[8..16]), x.ix[0], THREES),
            sum(alpha_indices(&t.pair5, &s[16..24]), x.ix[1], THREES),
        ];
        history[i % HISTORY] = Plain { ep, ix };
        block[..8].copy_from_slice(&alpha(ep, ix[0]).to_le_bytes());
        block[8..].copy_from_slice(&alpha(ep >> 16, ix[1]).to_le_bytes());
        Ok(())
    })
}

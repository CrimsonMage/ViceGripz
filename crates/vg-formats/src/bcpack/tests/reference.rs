//! The lanes as first written: one lane step at a time, input through a
//! callback, the bucket by a scan and the symbol by a division. Slow and
//! plain; what the decoder's lanes are checked against, and what builds the
//! tests' streams.

use super::super::{BUCKETS, Error, LOW, MODELS, ROUND_BYTES};

/// The models' frequencies as the table file has them: per model, the
/// frequency of each symbol of each bucket (0 for the buckets it lacks).
pub struct Models {
    pub freq: Vec<[u32; BUCKETS]>,
}

impl Models {
    /// Read from the head of a table file.
    pub fn parse(tables: &[u8]) -> Models {
        let word = |i: usize| u32::from(u16::from_le_bytes([tables[2 * i], tables[2 * i + 1]]));
        let model = |m: usize| {
            std::array::from_fn(|b| {
                if b < m / 16 + 2 {
                    word(m * BUCKETS + b)
                } else {
                    0
                }
            })
        };
        Models {
            freq: (0..MODELS).map(model).collect(),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Lane {
    /// Symbol bits - 1 at the full alphabet.
    pub width: u8,
    /// 0 header, 1 length (low byte), 2 length high byte, 3 payload.
    pub phase: u8,
    pub long: bool,
    pub reset: bool,
    pub model: u8,
    pub need: bool,
    pub latch: Option<u8>,
    pub out: Option<u8>,
    pub stalled: bool,
    pub x: u32,
    pub left: u32,
}

/// One rANS decode: scan for the bucket, divide for the symbol. Bucket 0
/// holds symbol 0, which owns slots 1 .. f[0] - 1; bucket b > 0 holds
/// 2^(b-1) symbols of frequency f[b] from start[b] on.
pub fn decode(freq: &[u32; BUCKETS], x: u32) -> (u8, u32) {
    // Each bucket's first slot; 65536 past the model's last.
    let mut start = [1 << 16; BUCKETS + 1];
    let mut at = 0;
    for (b, f) in freq.iter().enumerate().take_while(|(_, f)| **f != 0) {
        start[b] = at;
        at += f << b.saturating_sub(1);
    }
    let slot = x & 0xffff;
    let b = start[1..].iter().filter(|&&s| s <= slot).count();
    let (sym, f, rem) = if b == 0 {
        (0, freq[0] - 1, slot.wrapping_sub(1))
    } else {
        let offset = slot - start[b];
        let q = offset / freq[b];
        ((1u32 << (b - 1)) + q, freq[b], offset - q * freq[b])
    };
    (sym as u8, (x >> 16).wrapping_mul(f).wrapping_add(rem))
}

impl Lane {
    /// One step: take the latched byte (header, length or payload) and
    /// decode at most one symbol.
    pub fn step(&mut self, t: &Models) {
        if self.phase != 3 {
            let Some(b) = self.latch.take() else {
                return;
            };
            self.need = true;
            match self.phase {
                0 => {
                    let group = self.width - (b >> 6);
                    self.model = group * 16 + (b & 15);
                    self.reset = b & 0x10 != 0;
                    self.long = b & 0x20 != 0;
                    self.left = 0;
                    self.phase = 1;
                }
                1 if self.long => {
                    self.left = b.into();
                    self.phase = 2;
                }
                1 => {
                    self.left = u32::from(b) + 1;
                    self.phase = 3;
                }
                _ => {
                    self.left = (u32::from(b) << 8 | self.left) + 257;
                    self.phase = 3;
                }
            }
            return;
        }
        let mut x = self.x;
        if x < LOW
            && let Some(b) = self.latch.take()
        {
            self.left = self.left.wrapping_sub(1);
            x = x << 8 | u32::from(b);
        }
        self.need = self.left != 0 && self.latch.is_none();
        if x > LOW {
            let (sym, next) = decode(&t.freq[usize::from(self.model)], x);
            self.x = next;
            self.out = Some(sym);
        } else if self.left != 0 {
            self.x = x;
        } else {
            self.phase = 0;
            self.need = self.latch.is_none();
            if self.reset {
                self.x = 0;
            }
        }
    }
}

/// Decodes `per` symbols per block on every lane into `records` (one record
/// of `widths.len() * per` symbols per block), taking input from `fetch`
/// (given the lane that takes the byte) in the order of the schedule.
pub fn lanes(
    t: &Models,
    widths: &[u8],
    per: usize,
    blocks: usize,
    mut fetch: impl FnMut(usize) -> Option<u8>,
    records: &mut [u8],
) -> Result<(), Error> {
    let mut lanes = [Lane::default(); 16];
    let lanes = &mut lanes[..widths.len()];
    for (lane, &width) in lanes.iter_mut().zip(widths) {
        lane.width = width;
        lane.need = true;
    }
    let stride = widths.len() * per;
    let full = (1u32 << widths.len()) - 1;
    let (mut pos, mut done, mut idle) = (0, 0u32, 0);
    let mut at = 0;
    while pos < blocks * per {
        let (mut taken, mut moved) = (0, false);
        for (j, lane) in lanes.iter_mut().enumerate() {
            let bit = 1 << j;
            let before = taken;
            if !lane.stalled {
                lane.step(t);
            }
            let waiting = lane.out.is_some() && done & bit != 0;
            if lane.need
                && !waiting
                && taken < ROUND_BYTES
                && let Some(b) = fetch(j)
            {
                lane.latch = Some(b);
                taken += 1;
            }
            lane.stalled = (lane.need && before >= ROUND_BYTES) || waiting;
            if !lane.stalled
                && let Some(sym) = lane.out.take()
            {
                records[at + j * per] = sym;
                done |= bit;
                moved = true;
            }
        }
        if done == full {
            pos += 1;
            at += if pos.is_multiple_of(per) {
                stride - per + 1
            } else {
                1
            };
            done = 0;
            moved = true;
        }
        idle = if taken > 0 || moved { 0 } else { idle + 1 };
        if idle > 3 {
            return Err(Error("the stream ends early or is corrupt"));
        }
    }
    Ok(())
}

// BC1, BC3, BC4 and BC5 blocks as first written: every endpoint and index a
// byte of its own.

/// Endpoints and indices of BC1, BC3, BC4 and BC5: small unsigned values,
/// summed per element modulo the element's width.
#[derive(Clone, Copy, Default)]
struct Plain {
    ep: [u8; 8],
    ix: [u8; 32],
}

/// Element widths of the plain formats' endpoints and indices.
struct Widths {
    ep: [u8; 8],
    ix: [u8; 32],
    paired: bool,
}

const fn widths(ep: [u8; 8], ix3: usize, ix2: usize, paired: bool) -> Widths {
    let mut ix = [0; 32];
    let mut k = 0;
    while k < ix3 + ix2 {
        ix[k] = if k < ix3 { 3 } else { 2 };
        k += 1;
    }
    Widths { ep, ix, paired }
}

const BC1: Widths = widths([5, 6, 5, 5, 6, 5, 0, 0], 0, 16, false);
const BC3: Widths = widths([5, 6, 5, 5, 6, 5, 8, 8], 16, 16, true);
const BC4: Widths = widths([8, 8, 0, 0, 0, 0, 0, 0], 16, 0, false);
const BC5: Widths = widths([8, 8, 8, 8, 0, 0, 0, 0], 32, 0, true);

/// The rank tables and the four dictionaries, from a table file.
struct Ranks<'a> {
    rank1: &'a [u8],
    rank3a: &'a [u8],
    rank3c: &'a [u8],
    rank4: &'a [u8],
    rank5: &'a [u8],
    dictionaries: &'a [u8],
}

impl Ranks<'_> {
    fn parse(tables: &[u8]) -> Ranks<'_> {
        let t = &tables[MODELS * BUCKETS * 2..];
        Ranks {
            rank1: &t[..256],
            rank3a: &t[256..320],
            rank3c: &t[320..576],
            rank4: &t[576..640],
            rank5: &t[640..704],
            dictionaries: &t[704 + 1024..],
        }
    }

    /// The dictionary of the format whose entries start `skip` bytes into
    /// the dictionaries and hold `ep` endpoint and `ix` index bytes.
    fn dictionary(&self, skip: usize, ep: usize, ix: usize) -> Vec<Plain> {
        self.dictionaries[skip..]
            .chunks(ep + ix)
            .take(255)
            .map(|entry| {
                let mut p = Plain::default();
                p.ep[..ep].copy_from_slice(&entry[..ep]);
                p.ix[..ix].copy_from_slice(&entry[ep..]);
                p
            })
            .collect()
    }
}

/// Two 4-bit symbols, the first on the even bits.
fn interleave(a: u8, b: u8) -> u8 {
    let spread = |v: u8| (0..4).fold(0, |acc, k| acc | (v >> k & 1) << (2 * k));
    spread(a) | spread(b) << 1
}

/// Zigzag residual (0, -1, 1, -2, ...) modulo 2^bits.
fn zz(v: u8, bits: u32) -> u8 {
    let mask = ((1u32 << bits) - 1) as u8;
    ((v >> 1) ^ if v & 1 != 0 { mask } else { 0 }) & mask
}

/// 2-bit index residuals: one symbol per 2x2 quad.
fn quads(rank: &[u8], s: &[u8], ix: &mut [u8]) {
    for (q, &sym) in s.iter().enumerate() {
        let v = rank[usize::from(sym)];
        let base = (q >> 1) * 8 + (q & 1) * 2;
        for (k, p) in [0, 1, 4, 5].into_iter().enumerate() {
            ix[base + p] = v >> (2 * k) & 3;
        }
    }
}

/// 3-bit index residuals: one symbol per two pixels in raster order.
fn pairs(rank: &[u8], s: &[u8], ix: &mut [u8]) {
    for (k, &sym) in s.iter().enumerate() {
        let v = rank[usize::from(sym & 63)];
        ix[2 * k] = v & 7;
        ix[2 * k + 1] = v >> 4 & 7;
    }
}

/// Indices along the endpoint line -> BC1 and BC4 codes.
const BC1_CODE: [u32; 4] = [0, 2, 3, 1];
pub const BC4_CODE: [u64; 8] = [0, 2, 3, 4, 5, 6, 7, 1];

fn bc1_color(ep: &[u8], ix: &[u8], out: &mut [u8]) {
    let c0 = u16::from(ep[0]) << 11 | u16::from(ep[1]) << 5 | u16::from(ep[2]);
    let c1 = u16::from(ep[3]) << 11 | u16::from(ep[4]) << 5 | u16::from(ep[5]);
    let bits = (0..16).fold(0, |acc, p| {
        acc | BC1_CODE[usize::from(ix[p] & 3)] << (2 * p)
    });
    out[..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..8].copy_from_slice(&bits.to_le_bytes());
}

/// BC4 half: endpoints are kept 128 below their stored value.
fn bc4_alpha(e0: u8, e1: u8, ix: &[u8], out: &mut [u8]) {
    let bits = (0..16).fold(0u64, |acc, p| {
        acc | BC4_CODE[usize::from(ix[p] & 7)] << (16 + 3 * p)
    });
    let v = u64::from(e0 ^ 0x80) | u64::from(e1 ^ 0x80) << 8 | bits;
    out[..8].copy_from_slice(&v.to_le_bytes());
}

/// The blocks of BC format `bc` (1, 3, 4 or 5) that `records` stand for
/// (symbol k of lane j at `per * j + k`), with the tables of a table file.
pub fn plain(bc: u8, tables: &[u8], records: &[Vec<u8>]) -> Vec<u8> {
    let t = Ranks::parse(tables);
    let (w, size, dictionary) = match bc {
        1 => (&BC1, 8, t.dictionary(0, 6, 16)),
        3 => (&BC3, 16, t.dictionary(255 * 22, 8, 32)),
        4 => (&BC4, 8, t.dictionary(255 * 62, 2, 16)),
        _ => (&BC5, 16, t.dictionary(255 * 80, 4, 32)),
    };
    let mut history = vec![Plain::default(); 256];
    let zero = Plain::default();
    let mut out = vec![0; records.len() * size];
    for (i, (s, block)) in records.iter().zip(out.chunks_mut(size)).enumerate() {
        let (d, ix) = if w.paired {
            (interleave(s[0], s[1]), interleave(s[2], s[3]))
        } else {
            (s[0], s[1])
        };
        let delta = (d >> 1) ^ (d & 1).wrapping_neg();
        // Block `i`'s reference `r`: 0 none, else `r` blocks back, before
        // the first block into the dictionary.
        let pick = |r: usize| match r {
            0 => &zero,
            r if r <= i => &history[(i - r) % 256],
            r => &dictionary[r - i - 1],
        };
        let ep_ref = pick(usize::from(ix.wrapping_add(delta))).ep;
        let ix_ref = pick(usize::from(ix)).ix;
        let mut v = Plain::default();
        match bc {
            1 => {
                for (k, bits) in [5, 6, 5, 5, 6, 5].into_iter().enumerate() {
                    v.ep[k] = zz(s[2 + k], bits);
                }
                quads(t.rank1, &s[8..12], &mut v.ix);
            }
            3 => {
                // Colour lanes carry each channel's two endpoints together.
                v.ep = [
                    zz(s[14], 5),
                    zz(s[16], 6),
                    zz(s[18], 5),
                    zz(s[15], 5),
                    zz(s[17], 6),
                    zz(s[19], 5),
                    zz(s[4], 8),
                    zz(s[5], 8),
                ];
                pairs(t.rank3a, &s[6..14], &mut v.ix[..16]);
                quads(t.rank3c, &s[20..24], &mut v.ix[16..]);
            }
            4 => {
                v.ep[..2].copy_from_slice(&[zz(s[2], 8), zz(s[3], 8)]);
                pairs(t.rank4, &s[4..12], &mut v.ix[..16]);
            }
            _ => {
                for k in 0..4 {
                    v.ep[k] = zz(s[4 + k], 8);
                }
                pairs(t.rank5, &s[8..24], &mut v.ix);
            }
        }
        for ((v, r), bits) in v.ep.iter_mut().zip(ep_ref).zip(w.ep) {
            *v = v.wrapping_add(r) & ((1u16 << bits) - 1) as u8;
        }
        for ((v, r), bits) in v.ix.iter_mut().zip(ix_ref).zip(w.ix) {
            *v = v.wrapping_add(r) & ((1u8 << bits) - 1);
        }
        history[i % 256] = v;
        match bc {
            1 => bc1_color(&v.ep, &v.ix, block),
            3 => {
                bc4_alpha(v.ep[6], v.ep[7], &v.ix[..16], &mut block[..8]);
                bc1_color(&v.ep, &v.ix[16..], &mut block[8..]);
            }
            4 => bc4_alpha(v.ep[0], v.ep[1], &v.ix, block),
            _ => {
                bc4_alpha(v.ep[0], v.ep[1], &v.ix[..16], &mut block[..8]);
                bc4_alpha(v.ep[2], v.ep[3], &v.ix[16..], &mut block[8..]);
            }
        }
    }
    out
}

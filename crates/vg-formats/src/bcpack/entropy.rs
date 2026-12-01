//! BCPack's entropy layer: a chunk's byte stream to rows of lane symbols.
//!
//! The block fields of a format are split into 12 or 16 lanes, each one
//! symbol per 8 output bytes (a *row*: one symbol of every lane). A lane
//! is a chain of fragments, each a header (model and flags, a one- or
//! two-byte length) and a byte-wise rANS payload; the lanes share one
//! stream. The console's hardware runs them as a clocked pipeline, and the
//! stream's byte order is that pipeline's: each *round* every lane steps
//! once (takes a byte it was handed, decodes at most one symbol), then the
//! lanes that ask are handed the next input bytes in lane order, at most 8
//! a round. A lane that gets no byte stalls; a lane a symbol ahead of the
//! others waits. So the lanes cannot be decoded apart.
//!
//! What is yes or no about a lane is a bit in a word, so a round's
//! bookkeeping (who steps, who is handed a byte, who stalls, who delivers)
//! is a few operations on all lanes at once. The payload step, where the
//! time goes, is the same arithmetic on every lane and is done eight lanes
//! to the instruction where the CPU has AVX2 (`wide`); [`Lanes::step`]
//! says what it computes. (The format as Tim0219800's `bcpack-decoder`
//! specification describes it; the record header and model tables agree
//! with Microsoft's MIT-licensed `silicon-rans` sample decoder.)

#[cfg(target_arch = "x86_64")]
mod wide;

use super::Error;
use super::model::{MAX_WIDTH, MODEL_COUNT, Models};

/// The rANS state's lower bound: a state below it takes another byte.
pub const STATE_LOW: u32 = 1 << 24;
/// Lanes there is room for (formats have 12 or 16).
pub const LANES: usize = 16;
/// Input bytes handed out per round, at most.
const ROUND_BYTES: usize = 8;
/// Buckets of a model: symbol 0, then 1, 2-3, 4-7, … up to 8-bit symbols.
const BUCKETS: usize = MAX_WIDTH as usize + 1;
/// Models: 16 per symbol width.
const MODELS: usize = MODEL_COUNT * MAX_WIDTH as usize;
/// Rounds in a row with nothing read or delivered after which no lane can
/// go on.
const IDLE_ROUNDS: u32 = 3;

/// A row: one symbol of every lane.
pub type Row = [u8; LANES];

/// One of the entropy models, laid out for decoding: 65536 slots in 2 to 9
/// buckets, bucket b > 0 of 2^(b-1) symbols of one frequency. Bucket 0
/// holds symbol 0 alone, which owns slots 1 .. f - 1 (slot 0 is never
/// used). Kept as what each further bucket changes, so that a slot's
/// bucket is had by adding up the buckets that start at or below it: no
/// branch, and no table looked up by the slot.
#[derive(Debug, Clone, Copy)]
pub struct LaneModel {
    /// Bucket 0: its first slot, and 16 bits up its frequency.
    zero: u32,
    /// Buckets 1 to 8: the slot before each one's first (65535 for the
    /// buckets the model lacks: no slot is past it).
    before: [u32; BUCKETS - 1],
    /// What each adds to the first slot and the frequency of the bucket
    /// before it, each modulo 2^16, packed as in `zero`.
    change: [u32; BUCKETS - 1],
    /// For the step a lane at a time: every bucket's first slot and
    /// frequency, packed as in `zero`, and the bucket of the first slot of
    /// each 256-slot window (the search for a slot's bucket starts there
    /// and seldom moves on).
    buckets: [u32; BUCKETS],
    window: [u8; 256],
}

impl LaneModel {
    /// From a model's per-bucket frequencies as the table file stores them
    /// (bucket 0 counting the end-of-record slot), of which it has `used`.
    fn new(freq: &[u32], used: usize) -> Option<LaneModel> {
        if freq[..used].contains(&0) {
            return None;
        }
        let pack = |first: u32, freq: u32| first & 0xffff | freq << 16;
        let mut model = LaneModel {
            zero: pack(1, freq[0] - 1),
            before: [0xffff; BUCKETS - 1],
            change: [0; BUCKETS - 1],
            buckets: [pack(1, freq[0] - 1); BUCKETS],
            window: [0; 256],
        };
        // The bucket before: its first slot and frequency; and where it ends.
        let (mut first, mut f, mut at) = (1, freq[0] - 1, freq[0]);
        for b in 1..used {
            model.before[b - 1] = at - 1;
            model.change[b - 1] = pack(at.wrapping_sub(first), freq[b].wrapping_sub(f));
            model.buckets[b] = pack(at, freq[b]);
            (first, f) = (at, freq[b]);
            at += freq[b] << (b - 1);
        }
        if at != 1 << 16 {
            return None;
        }
        for (window, bucket) in model.window.iter_mut().enumerate() {
            *bucket = model
                .before
                .iter()
                .filter(|&&before| (window << 8) as u32 > before)
                .count() as u8;
        }
        Some(model)
    }

    /// One rANS decode at state `x` (above 2^24): the state's low 16 bits
    /// are a slot; the symbol is the first of the slot's bucket plus the
    /// slot's offset in the bucket divided by the bucket's frequency.
    /// Returns the symbol and the state after it.
    #[inline(always)]
    fn symbol(&self, x: u32) -> (u8, u32) {
        let slot = x & 0xffff;
        let mut bucket = usize::from(self.window[(slot >> 8) as usize]);
        while bucket < BUCKETS - 1 && slot > self.before[bucket] {
            bucket += 1;
        }
        let (first, freq) = (self.buckets[bucket] & 0xffff, self.buckets[bucket] >> 16);
        let offset = slot.wrapping_sub(first);
        let q = if bucket == 0 { 0 } else { offset / freq };
        let symbol = ((1u32 << bucket) >> 1) + q;
        (
            symbol as u8,
            (x >> 16)
                .wrapping_sub(q)
                .wrapping_mul(freq)
                .wrapping_add(offset),
        )
    }
}

/// Every model laid out for decoding, indexed `(width - 1) * 16 + q`.
#[derive(Debug, Clone)]
pub struct LaneModels {
    models: Vec<LaneModel>,
}

impl LaneModels {
    /// From the generated models.
    pub fn new(models: &Models) -> LaneModels {
        let models = (0..MODELS)
            .map(|index| {
                let (width, q) = (index / MODEL_COUNT + 1, index % MODEL_COUNT);
                let freq: Vec<u32> = models.get(q, width as u32).bucket_frequencies().collect();
                LaneModel::new(&freq, width + 1).expect("the generated models tile the slots")
            })
            .collect();
        LaneModels { models }
    }

    fn get(&self, index: usize) -> &LaneModel {
        &self.models[index % MODELS]
    }
}

/// Each lane's bit.
const BIT: [u32; LANES] = {
    let mut bit = [0; LANES];
    let mut j = 0;
    while j < LANES {
        bit[j] = 1 << j;
        j += 1;
    }
    bit
};

/// The lanes in `set`, lowest first.
fn each(mut set: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (set != 0).then(|| {
            let j = set.trailing_zeros() as usize % LANES;
            set &= set - 1;
            j
        })
    })
}

/// The lanes of one stream on their way through it: an array per number, a
/// bit per lane for what is yes or no.
pub struct Lanes<'a> {
    models: &'a LaneModels,
    /// All the stream's lanes.
    all: u32,
    /// Rounds in a row in which nothing was read or delivered.
    idle: u32,
    /// The payload step eight lanes at a time (`wide`).
    wide: bool,
    /// rANS states.
    x: [u32; LANES],
    /// Payload bytes of the fragment not yet taken.
    left: [u32; LANES],
    /// The input byte handed to the lane and not yet taken (lanes in
    /// `latched`).
    latch: [u8; LANES],
    /// The symbol decoded and not yet delivered (lanes in `out`).
    symbol: Row,
    latched: u32,
    out: u32,
    /// Lanes that ask for an input byte.
    need: u32,
    /// Lanes that sit this round out: no input came for them, or they are
    /// ahead of the others.
    stalled: u32,
    /// Lanes in a fragment's payload; the others are at its header.
    payload: u32,
    /// Header bytes taken: 0 none, 1 the header, 2 the length's low byte.
    phase: [u8; LANES],
    /// Symbol bits - 1 at the full alphabet.
    width: [u8; LANES],
    /// The fragment's header said: a two-byte length; start from 0 after it.
    long: u32,
    reset: u32,
    /// The model each lane's fragment is coded with, and that model's
    /// numbers lane beside lane ([`LaneModel`]).
    model: [u8; LANES],
    zero: [u32; LANES],
    before: [[u32; LANES]; BUCKETS - 1],
    change: [[u32; LANES]; BUCKETS - 1],
}

/// What a payload step did, as lanes.
#[derive(Default)]
struct Stepped {
    /// Took their latched byte.
    took: u32,
    /// Decoded a symbol.
    decoded: u32,
    /// Have no payload byte left to take.
    dry: u32,
}

/// How the lanes' payload step and the handing out of input are done: a
/// lane at a time, or with AVX2.
trait Pace {
    fn step(lanes: &mut Lanes, active: u32) -> Stepped;
    fn hand_out(lanes: &mut Lanes, fetch: u32, round: [u8; ROUND_BYTES]);
}

struct Plain;

impl Pace for Plain {
    #[inline(always)]
    fn step(lanes: &mut Lanes, active: u32) -> Stepped {
        lanes.step(active)
    }

    #[inline(always)]
    fn hand_out(lanes: &mut Lanes, fetch: u32, round: [u8; ROUND_BYTES]) {
        for (j, byte) in each(fetch).zip(round) {
            lanes.latch[j] = byte;
        }
    }
}

impl<'a> Lanes<'a> {
    /// Lanes of symbol widths `widths` (bits).
    pub fn new(models: &'a LaneModels, widths: &[u32]) -> Lanes<'a> {
        let all = (1 << widths.len()) - 1;
        let mut width = [0; LANES];
        for (lane, &bits) in widths.iter().enumerate() {
            width[lane] = bits.saturating_sub(1) as u8;
        }
        Lanes {
            models,
            all,
            idle: 0,
            wide: wide_there(),
            x: [0; LANES],
            left: [0; LANES],
            latch: [0; LANES],
            symbol: [0; LANES],
            latched: 0,
            out: 0,
            need: all,
            stalled: 0,
            payload: 0,
            phase: [0; LANES],
            width,
            long: 0,
            reset: 0,
            model: [0; LANES],
            zero: [0; LANES],
            before: [[0xffff; LANES]; BUCKETS - 1],
            change: [[0; LANES]; BUCKETS - 1],
        }
    }

    /// The same lanes, a lane at a time whatever the CPU has.
    #[cfg(test)]
    pub fn plain(mut self) -> Lanes<'a> {
        self.wide = false;
        self
    }

    /// One payload step of the lanes in `active`: take the latched byte if
    /// the state is below 2^24, and above 2^24 decode one symbol.
    fn step(&mut self, active: u32) -> Stepped {
        let mut stepped = Stepped::default();
        for j in each(active) {
            let x = self.x[j];
            let take = u32::from(x < STATE_LOW) & (self.latched >> j & 1);
            let x = x << (8 * take) | u32::from(self.latch[j]) & take.wrapping_neg();
            let left = self.left[j].wrapping_sub(take);
            self.left[j] = left;
            stepped.took |= take << j;
            stepped.dry |= u32::from(left == 0) << j;
            if x > STATE_LOW {
                let (symbol, next) = self.models.get(usize::from(self.model[j])).symbol(x);
                self.x[j] = next;
                self.symbol[j] = symbol;
                stepped.decoded |= BIT[j];
            } else if left != 0 {
                // At exactly 2^24 the lane neither reads nor decodes again;
                // only a lane that has delivered its symbols may end up there.
                self.x[j] = x;
            }
            // Else the fragment ends, and a byte taken in this step does not
            // reach the state it leaves.
        }
        stepped
    }

    /// Lane `j` is coded with model `index` from here on.
    fn code(&mut self, j: usize, index: u8) {
        self.model[j] = index;
        let model = self.models.get(usize::from(index));
        self.zero[j] = model.zero;
        for k in 0..BUCKETS - 1 {
            self.before[k][j] = model.before[k];
            self.change[k][j] = model.change[k];
        }
    }

    /// Lane `j` takes its latched byte as the next byte of a fragment's
    /// header: the model and two flags, then the payload's length in one or
    /// two bytes.
    #[cold]
    fn header(&mut self, j: usize) {
        let b = self.latch[j];
        self.latched &= !BIT[j];
        self.need |= BIT[j];
        match self.phase[j] {
            0 => {
                // The top two bits shrink the alphabet.
                let group = self.width[j].wrapping_sub(b >> 6);
                self.code(j, group.wrapping_mul(16).wrapping_add(b & 15));
                self.reset = self.reset & !BIT[j] | if b & 0x10 != 0 { BIT[j] } else { 0 };
                self.long = self.long & !BIT[j] | if b & 0x20 != 0 { BIT[j] } else { 0 };
                self.left[j] = 0;
                self.phase[j] = 1;
            }
            1 if self.long & BIT[j] != 0 => {
                self.left[j] = b.into();
                self.phase[j] = 2;
            }
            1 => {
                self.left[j] = u32::from(b) + 1;
                self.payload |= BIT[j];
            }
            _ => {
                self.left[j] = (u32::from(b) << 8 | self.left[j]) + 257;
                self.payload |= BIT[j];
            }
        }
    }

    /// The lanes in `ended` are at their fragment's end.
    #[cold]
    fn end(&mut self, ended: u32) {
        self.payload &= !ended;
        for j in each(ended) {
            self.phase[j] = 0;
            if self.reset & BIT[j] != 0 {
                self.x[j] = 0;
            }
        }
    }

    /// More lanes want a byte than the round has (`rest`): the first take
    /// them, and once 8 are taken the others that need one stall. Returns
    /// the lanes that fetch and those that stall.
    #[cold]
    fn ration(&self, want: u32, rest: usize) -> (u32, u32) {
        let fetch = each(want).take(rest).fold(0, |fetch, j| fetch | BIT[j]);
        if rest < ROUND_BYTES {
            return (fetch, 0);
        }
        (fetch, self.need & !(u32::MAX >> fetch.leading_zeros()))
    }

    /// Decodes the next row of every lane into each of `rows`, taking the
    /// stream `src` in the order of the schedule; a row is complete once
    /// every lane has delivered its symbol of it.
    pub fn run(&mut self, src: &mut Stream, rows: &mut [Row]) -> Result<(), Error> {
        if self.wide {
            run_wide(self, src, rows)
        } else {
            self.rounds::<Plain, _>(src, rows)
        }
    }

    /// The rounds with input from any [`Source`], a lane at a time.
    #[cfg(test)]
    pub fn run_plain<S: Source>(&mut self, src: &mut S, rows: &mut [Row]) -> Result<(), Error> {
        self.rounds::<Plain, S>(src, rows)
    }

    #[inline(always)]
    fn rounds<P: Pace, S: Source>(&mut self, src: &mut S, rows: &mut [Row]) -> Result<(), Error> {
        let mut done = 0u32;
        let mut pos = 0;
        let mut row = [0u8; LANES];
        while pos < rows.len() {
            // Every lane that does not stall steps: in its payload, or at its header.
            let active = self.payload & !self.stalled;
            let headers = self.all & !self.payload & !self.stalled & self.latched;
            let stepped = P::step(self, active);
            self.latched &= !stepped.took;
            self.out |= stepped.decoded;
            let ended = active & !stepped.decoded & stepped.dry;
            // In the payload a lane asks while it has bytes to take and none
            // latched; at the fragment's end, for the next header.
            self.need = self.need & !active | active & !self.latched & (!stepped.dry | ended);
            if ended != 0 {
                self.end(ended);
            }
            for j in each(headers) {
                self.header(j);
            }
            // Input, in lane order: a lane that is ahead (a symbol out, the
            // row's one delivered) takes none. Past the end nothing arrives
            // (in a valid stream only finished lanes ask there).
            let waiting = self.out & done;
            let want = self.need & !waiting;
            let rest = src.available();
            let (fetch, starved) = if want.count_ones() as usize <= rest {
                (want, 0)
            } else {
                self.ration(want, rest)
            };
            P::hand_out(self, fetch, src.round(fetch));
            let taken = fetch.count_ones() as usize;
            src.advance(fetch);
            self.latched |= fetch;
            self.stalled = starved | waiting;
            // Symbols: every lane that did not stall delivers its own.
            let deliver = self.out & !self.stalled;
            if deliver == self.all {
                row = self.symbol;
            } else {
                for j in each(deliver) {
                    row[j] = self.symbol[j];
                }
            }
            self.out &= !deliver;
            done |= deliver;
            let complete = done == self.all;
            if complete {
                rows[pos] = row;
                pos += 1;
                done = 0;
            }
            // Nothing read and nothing delivered for a few rounds: no lane can go on.
            self.idle = if taken > 0 || deliver != 0 || complete {
                0
            } else {
                self.idle + 1
            };
            if self.idle > IDLE_ROUNDS {
                return Err(Error::Corrupt(
                    "the stream ends early or the lanes do not finish",
                ));
            }
        }
        Ok(())
    }
}

/// Where the lanes' input comes from, a round at a time.
pub trait Source {
    /// Bytes a round can hand out (at most [`ROUND_BYTES`]).
    fn available(&self) -> usize;
    /// The bytes for the lanes in `fetch`, in lane order.
    fn round(&mut self, fetch: u32) -> [u8; ROUND_BYTES];
    /// The lanes in `fetch` took their bytes.
    fn advance(&mut self, fetch: u32);
}

/// A chunk's stream, read in order.
pub struct Stream<'a> {
    bytes: &'a [u8],
}

impl<'a> Stream<'a> {
    pub fn new(bytes: &'a [u8]) -> Stream<'a> {
        Stream { bytes }
    }

    /// Bytes not taken yet.
    pub fn unread(&self) -> usize {
        self.bytes.len()
    }
}

impl Source for Stream<'_> {
    #[inline(always)]
    fn available(&self) -> usize {
        self.bytes.len().min(ROUND_BYTES)
    }

    #[inline(always)]
    fn round(&mut self, _fetch: u32) -> [u8; ROUND_BYTES] {
        match self.bytes.first_chunk::<ROUND_BYTES>() {
            Some(round) => *round,
            None => {
                let mut round = [0; ROUND_BYTES];
                round[..self.bytes.len()].copy_from_slice(self.bytes);
                round
            }
        }
    }

    #[inline(always)]
    fn advance(&mut self, fetch: u32) {
        self.bytes = &self.bytes[fetch.count_ones() as usize..];
    }
}

#[cfg(target_arch = "x86_64")]
fn wide_there() -> bool {
    wide::there()
}

#[cfg(not(target_arch = "x86_64"))]
fn wide_there() -> bool {
    false
}

#[cfg(target_arch = "x86_64")]
fn run_wide(lanes: &mut Lanes, src: &mut Stream, rows: &mut [Row]) -> Result<(), Error> {
    // SAFETY: `wide` is set only where the CPU has what `wide::run` is
    // compiled for (`wide::there`).
    unsafe { wide::run(lanes, src, rows) }
}

#[cfg(not(target_arch = "x86_64"))]
fn run_wide(lanes: &mut Lanes, src: &mut Stream, rows: &mut [Row]) -> Result<(), Error> {
    lanes.rounds::<Plain, _>(src, rows)
}

/// Decodes a chunk's `units` rows of lanes of widths `widths` (bits). The
/// whole stream must be used.
pub fn decode_rows(
    stream: &[u8],
    widths: &[u32],
    units: usize,
    models: &LaneModels,
) -> Result<Vec<Row>, Error> {
    if widths.is_empty() || widths.len() > LANES {
        return Err(Error::Unsupported(
            "a lane count the decoder does not handle",
        ));
    }
    let mut lanes = Lanes::new(models, widths);
    let mut src = Stream::new(stream);
    let mut rows = vec![[0u8; LANES]; units];
    lanes.run(&mut src, &mut rows)?;
    if src.unread() != 0 {
        return Err(Error::Corrupt("bytes left after the last row"));
    }
    Ok(rows)
}

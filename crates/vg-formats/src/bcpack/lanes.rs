//! The lanes of a BCPack stream: 12 or 16 interleaved rANS decoders and the
//! schedule that feeds them. The console's hardware runs them as a clocked
//! pipeline, and the stream's byte order is that pipeline's: each *round*
//! every lane steps once (takes a byte it was handed, decodes at most one
//! symbol), then the lanes that ask are handed the next input bytes in lane
//! order, at most 8 a round. A lane that gets no byte stalls; a lane that is
//! a symbol ahead of the others waits. So the lanes cannot be decoded apart:
//! which lane takes which byte depends on every lane's state.
//!
//! What is yes or no about a lane is a bit in a word, so a round's
//! bookkeeping (who steps, who is handed a byte, who stalls, who delivers) is
//! a few operations on all lanes at once. The payload step, where the time
//! goes, is the same arithmetic on every lane and is done eight lanes to the
//! instruction where the CPU has AVX2 ([`wide`]); the step a lane at a time
//! ([`Lanes::step`]) says what it computes.

use super::{BUCKETS, Error, LOW, MODELS, ROUND_BYTES, Tables};

/// Lanes there is room for (formats have 12 or 16).
pub(super) const LANES: usize = 16;
/// A row: one symbol of every lane.
pub(super) type Row = [u8; LANES];
/// Blocks the lanes decode ahead of the blocks being rebuilt from them.
const AHEAD: usize = 64;

/// One of the entropy models: 65536 slots in 2 to 9 buckets, bucket b > 0
/// of 2^(b-1) symbols (2^(b-1) on) of one frequency. Bucket 0 holds symbol
/// 0 alone, which owns slots 1 .. f - 1 (slot 0 is never used): its first
/// slot is 1 and its frequency one less than the file's. Kept as what each
/// further bucket changes, so that a slot's bucket is had by adding up the
/// buckets that start at or below it: no branch, and no table looked up by
/// the slot.
#[derive(Clone, Copy)]
pub(super) struct Model {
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

impl Model {
    /// From the table file's frequencies, of which the model has `used`.
    pub(super) fn new(freq: &[u32; BUCKETS], used: usize) -> Result<Model, Error> {
        if freq[..used].contains(&0) {
            return Err(Error("a model has an empty bucket"));
        }
        let pack = |first: u32, freq: u32| first & 0xffff | freq << 16;
        let mut model = Model {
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
            return Err(Error("a model does not tile 65536"));
        }
        for (window, bucket) in model.window.iter_mut().enumerate() {
            *bucket = model
                .before
                .iter()
                .filter(|&&before| (window << 8) as u32 > before)
                .count() as u8;
        }
        Ok(model)
    }

    /// One rANS decode at state `x` (above 2^24): the state's low 16 bits
    /// are a slot; the symbol is the first of the slot's bucket plus the
    /// slot's offset in the bucket divided by the bucket's frequency.
    /// Returns the symbol and the state after it.
    #[inline(always)]
    pub(super) fn symbol(&self, x: u32) -> (u8, u32) {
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
pub(super) struct Lanes<'a> {
    tables: &'a Tables,
    /// The input not yet taken.
    src: &'a [u8],
    /// Symbols per block on every lane.
    per: usize,
    /// All the stream's lanes.
    all: u32,
    /// Rounds in a row in which nothing was read or delivered.
    idle: u32,
    /// The payload step eight lanes at a time ([`wide`]).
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
    /// numbers lane beside lane ([`Model`]).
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
    pub(super) fn new(tables: &'a Tables, widths: &[u8], per: usize, src: &'a [u8]) -> Lanes<'a> {
        let all = (1 << widths.len()) - 1;
        let mut width = [0; LANES];
        width[..widths.len()].copy_from_slice(widths);
        Lanes {
            tables,
            src,
            per,
            all,
            idle: 0,
            wide: wide::there(),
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

    /// One payload step of the lanes in `active`: take the latched byte if
    /// the state is below 2^24, and above 2^24 decode one symbol.
    fn step(&mut self, active: u32) -> Stepped {
        let models = &self.tables.models;
        let mut stepped = Stepped::default();
        for j in each(active) {
            let x = self.x[j];
            let take = u32::from(x < LOW) & (self.latched >> j & 1);
            let x = x << (8 * take) | u32::from(self.latch[j]) & take.wrapping_neg();
            let left = self.left[j].wrapping_sub(take);
            self.left[j] = left;
            stepped.took |= take << j;
            stepped.dry |= u32::from(left == 0) << j;
            if x > LOW {
                let (symbol, next) = models[usize::from(self.model[j]) % MODELS].symbol(x);
                self.x[j] = next;
                self.symbol[j] = symbol;
                stepped.decoded |= BIT[j];
            } else if left != 0 {
                // At exactly 2^24 the lane neither reads nor decodes again;
                // only a lane that has delivered its symbols may end up
                // there.
                self.x[j] = x;
            }
            // Else the fragment ends, and a byte taken in this step does not
            // reach the state it leaves.
        }
        stepped
    }

    /// Lane `j` is coded with `model` from here on.
    fn code(&mut self, j: usize, model: u8) {
        self.model[j] = model;
        let model = &self.tables.models[usize::from(model) % MODELS];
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
                // The top two bits shrink the alphabet; width >= 3.
                let group = self.width[j] - (b >> 6);
                self.code(j, group * 16 + (b & 15));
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

    /// Decodes the next symbol of every lane into each of `rows`, taking
    /// input in the order of the schedule; a row is complete once every
    /// lane has delivered its symbol of it.
    pub(super) fn run(&mut self, rows: &mut [Row]) -> Result<(), Error> {
        if self.wide {
            // SAFETY: `wide` is set only where the CPU has what `wide::run`
            // is compiled for (`wide::there`).
            unsafe { wide::run(self, rows) }
        } else {
            self.rounds::<Plain>(rows)
        }
    }

    #[inline(always)]
    fn rounds<P: Pace>(&mut self, rows: &mut [Row]) -> Result<(), Error> {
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
            let rest = self.src.len().min(ROUND_BYTES);
            let (fetch, starved) = if want.count_ones() as usize <= rest {
                (want, 0)
            } else {
                self.ration(want, rest)
            };
            let round = match self.src.first_chunk::<ROUND_BYTES>() {
                Some(round) => *round,
                None => {
                    let mut round = [0; ROUND_BYTES];
                    round[..rest].copy_from_slice(self.src);
                    round
                }
            };
            P::hand_out(self, fetch, round);
            let taken = fetch.count_ones() as usize;
            self.src = &self.src[taken..];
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
            if self.idle > 3 {
                return Err(Error("the stream ends early or is corrupt"));
            }
        }
        Ok(())
    }

    /// Decodes the stream's blocks in order, `AHEAD` at a time: for each,
    /// `block` gets its number, its record (symbol k of lane j at
    /// `per * j + k`) and its `size` bytes of `dst`.
    pub(super) fn blocks(
        &mut self,
        dst: &mut [u8],
        size: usize,
        mut block: impl FnMut(usize, &[u8; 32], &mut [u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut rows = [[0u8; LANES]; 2 * AHEAD];
        let per = self.per;
        let mut i = 0;
        for out in dst.chunks_mut(AHEAD * size) {
            let rows = &mut rows[..out.len() / size * per];
            self.run(rows)?;
            for (rows, out) in rows.chunks_exact(per).zip(out.chunks_exact_mut(size)) {
                let mut record = [0u8; 32];
                if let [a, b] = rows {
                    for j in 0..LANES {
                        record[2 * j] = a[j];
                        record[2 * j + 1] = b[j];
                    }
                } else {
                    record[..LANES].copy_from_slice(&rows[0]);
                }
                block(i, &record, out)?;
                i += 1;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
impl<'a> Lanes<'a> {
    /// The same lanes, a lane at a time whatever the CPU has.
    pub(super) fn plain(mut self) -> Lanes<'a> {
        self.wide = false;
        self
    }

    /// One payload step of 16 lanes coded with `model` at the states `x`,
    /// each with bytes left and none latched, done `wide` or a lane at a
    /// time: the lanes that decoded, their symbols and the states after.
    pub(super) fn stepped(
        tables: &'a Tables,
        model: u8,
        x: [u32; LANES],
        wide: bool,
    ) -> (u32, Row, [u32; LANES]) {
        let mut lanes = Lanes::new(tables, &[7; LANES], 1, &[]);
        (0..LANES).for_each(|j| lanes.code(j, model));
        (lanes.x, lanes.left, lanes.payload) = (x, [1; LANES], lanes.all);
        let stepped = if wide {
            assert!(wide::there());
            // SAFETY: the CPU has what it is compiled for.
            unsafe { wide::step_alone(&mut lanes) }
        } else {
            lanes.step(lanes.all)
        };
        (stepped.decoded, lanes.symbol, lanes.x)
    }

    /// Whether the CPU has what the wide step needs.
    pub(super) fn wide_there() -> bool {
        wide::there()
    }
}

/// The payload step and the handing out of input with AVX2: what
/// [`Lanes::step`] and [`Plain`] do, eight lanes to the instruction and
/// with nothing decided by a branch.
#[cfg(target_arch = "x86_64")]
mod wide {
    use std::arch::x86_64::*;

    use super::{BUCKETS, Error, LANES, LOW, Lanes, Pace, ROUND_BYTES, Row, Stepped};

    /// Whether the CPU has what this module is compiled for.
    pub(super) fn there() -> bool {
        is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("bmi1")
            && is_x86_feature_detected!("bmi2")
            && is_x86_feature_detected!("lzcnt")
            && is_x86_feature_detected!("popcnt")
    }

    /// The rounds, compiled for such a CPU.
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    pub(super) fn run(lanes: &mut Lanes, rows: &mut [Row]) -> Result<(), Error> {
        lanes.rounds::<Wide>(rows)
    }

    #[cfg(test)]
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    pub(super) fn step_alone(lanes: &mut Lanes) -> Stepped {
        step(lanes, lanes.all)
    }

    struct Wide;

    impl Pace for Wide {
        #[inline(always)]
        fn step(lanes: &mut Lanes, active: u32) -> Stepped {
            // SAFETY: only `run` uses `Wide`, and it is compiled for, and
            // called on, a CPU with AVX2.
            unsafe { step(lanes, active) }
        }

        #[inline(always)]
        fn hand_out(lanes: &mut Lanes, fetch: u32, round: [u8; ROUND_BYTES]) {
            // SAFETY: as above.
            unsafe { hand_out(lanes, fetch, round) }
        }
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn load(from: &[u32; 8]) -> __m256i {
        // SAFETY: 32 readable bytes.
        unsafe { _mm256_loadu_si256(from.as_ptr().cast()) }
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn store(to: &mut [u32; 8], v: __m256i) {
        // SAFETY: 32 writable bytes.
        unsafe { _mm256_storeu_si256(to.as_mut_ptr().cast(), v) }
    }

    /// Eight bytes in the low half of a register.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn bytes(of: [u8; 8]) -> __m128i {
        _mm_cvtsi64_si128(i64::from_le_bytes(of))
    }

    /// The low byte of each of eight 32-bit lanes, as eight bytes.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn narrow(v: __m256i) -> __m128i {
        let low = _mm256_shuffle_epi8(v, _mm256_set1_epi32(0x0c08_0400));
        _mm256_castsi256_si128(_mm256_permutevar8x32_epi32(
            low,
            _mm256_setr_epi32(0, 4, 0, 0, 0, 0, 0, 0),
        ))
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn step(l: &mut Lanes, active: u32) -> Stepped {
        let zero = _mm256_setzero_si256();
        let low16 = _mm256_set1_epi32(0xffff);
        let bit = _mm256_setr_epi32(1, 2, 4, 8, 16, 32, 64, 128);
        let mut stepped = Stepped::default();
        let mut symbols = [_mm_setzero_si128(); 2];
        let mut decoders = [_mm_setzero_si128(); 2];
        for half in 0..2 {
            let at = 8 * half;
            // A yes is a lane of ones.
            let lanes = |set: u32| {
                _mm256_cmpeq_epi32(
                    _mm256_and_si256(_mm256_set1_epi32((set >> at) as i32), bit),
                    bit,
                )
            };
            let field = |of: &[u32; LANES]| load(of[at..at + 8].try_into().unwrap_or(&[0; 8]));
            let on = lanes(active);
            let x = field(&l.x);
            // Below 2^24 with a byte latched: the byte is taken.
            let take = _mm256_and_si256(
                _mm256_and_si256(on, lanes(l.latched)),
                _mm256_cmpeq_epi32(_mm256_srli_epi32::<24>(x), zero),
            );
            let latch =
                _mm256_cvtepu8_epi32(bytes(l.latch[at..at + 8].try_into().unwrap_or([0; 8])));
            let x1 = _mm256_blendv_epi8(x, _mm256_or_si256(_mm256_slli_epi32::<8>(x), latch), take);
            let left = _mm256_add_epi32(field(&l.left), take);
            // The slot's bucket: first slot and frequency (16 bits each,
            // each summed modulo 2^16) and the bucket's number.
            let slot = _mm256_and_si256(x1, low16);
            let (mut sum, mut bucket) = (field(&l.zero), zero);
            for k in 0..BUCKETS - 1 {
                let under = _mm256_cmpgt_epi32(slot, field(&l.before[k]));
                sum = _mm256_add_epi16(sum, _mm256_and_si256(under, field(&l.change[k])));
                bucket = _mm256_sub_epi32(bucket, under);
            }
            let (first, freq) = (_mm256_and_si256(sum, low16), _mm256_srli_epi32::<16>(sum));
            // Offset and frequency are below 2^16, and the quotient times
            // the frequency below 2^17: single precision divides them
            // exactly. Bucket 0 is one symbol.
            let offset = _mm256_sub_epi32(slot, first);
            let q = _mm256_cvttps_epi32(_mm256_div_ps(
                _mm256_cvtepi32_ps(offset),
                _mm256_cvtepi32_ps(freq),
            ));
            let q = _mm256_andnot_si256(_mm256_cmpeq_epi32(bucket, zero), q);
            let symbol = _mm256_add_epi32(
                _mm256_srli_epi32::<1>(_mm256_sllv_epi32(_mm256_set1_epi32(1), bucket)),
                q,
            );
            let next = _mm256_add_epi32(
                _mm256_mullo_epi32(_mm256_sub_epi32(_mm256_srli_epi32::<16>(x1), q), freq),
                offset,
            );
            // Above 2^24 (as unsigned numbers): a symbol is decoded.
            let top = _mm256_set1_epi32(i32::MIN);
            let above = _mm256_cmpgt_epi32(
                _mm256_xor_si256(x1, top),
                _mm256_set1_epi32(LOW as i32 ^ i32::MIN),
            );
            let decode = _mm256_and_si256(on, above);
            // Else with bytes left the state keeps the byte taken, and at
            // the fragment's end it does not.
            let dry = _mm256_cmpeq_epi32(left, zero);
            let kept = _mm256_blendv_epi8(x1, x, dry);
            store(
                (&mut l.x[at..at + 8]).try_into().unwrap_or(&mut [0; 8]),
                _mm256_blendv_epi8(kept, next, decode),
            );
            store(
                (&mut l.left[at..at + 8]).try_into().unwrap_or(&mut [0; 8]),
                left,
            );
            let set =
                |lanes: __m256i| (_mm256_movemask_ps(_mm256_castsi256_ps(lanes)) as u32) << at;
            stepped.took |= set(take);
            stepped.decoded |= set(decode);
            stepped.dry |= set(dry);
            symbols[half] = narrow(symbol);
            decoders[half] = narrow(decode);
        }
        // The symbols of the lanes that decoded one.
        let old = _mm_set_epi64x(
            i64::from_le_bytes(l.symbol[8..].try_into().unwrap_or([0; 8])),
            i64::from_le_bytes(l.symbol[..8].try_into().unwrap_or([0; 8])),
        );
        let new = _mm_blendv_epi8(
            old,
            _mm_unpacklo_epi64(symbols[0], symbols[1]),
            _mm_unpacklo_epi64(decoders[0], decoders[1]),
        );
        // SAFETY: 16 writable bytes.
        unsafe { _mm_storeu_si128(l.symbol.as_mut_ptr().cast(), new) };
        stepped
    }

    /// For each set of eight lanes: where in the input each lane's byte
    /// is, as a byte shuffle (a lane out of the set: none).
    const SPREAD: [[u8; 8]; 256] = {
        let mut spread = [[0x80; 8]; 256];
        let mut set = 0;
        while set < 256 {
            let (mut j, mut n) = (0, 0);
            while j < 8 {
                if set >> j & 1 != 0 {
                    spread[set][j] = n;
                    n += 1;
                }
                j += 1;
            }
            set += 1;
        }
        spread
    };

    /// The lanes in `fetch` are latched the round's bytes, in lane order:
    /// one shuffle of the eight bytes, and one store of all the latches.
    #[inline]
    #[target_feature(enable = "avx2,popcnt")]
    fn hand_out(l: &mut Lanes, fetch: u32, round: [u8; ROUND_BYTES]) {
        let (low, high) = (fetch as usize & 0xff, fetch as usize >> 8 & 0xff);
        // The upper eight lanes' bytes come after the lower lanes'.
        let after = _mm_set1_epi8(low.count_ones() as i8);
        let to = _mm_unpacklo_epi64(bytes(SPREAD[low]), _mm_add_epi8(bytes(SPREAD[high]), after));
        // SAFETY: 16 readable bytes.
        let old = unsafe { _mm_loadu_si128(l.latch.as_ptr().cast()) };
        let new = _mm_blendv_epi8(_mm_shuffle_epi8(bytes(round), to), old, to);
        // SAFETY: 16 writable bytes.
        unsafe { _mm_storeu_si128(l.latch.as_mut_ptr().cast(), new) };
    }
}

/// No AVX2 but on x86-64.
#[cfg(not(target_arch = "x86_64"))]
mod wide {
    use super::{Error, Lanes, Row};

    pub(super) fn there() -> bool {
        false
    }

    pub(super) unsafe fn run(lanes: &mut Lanes, rows: &mut [Row]) -> Result<(), Error> {
        lanes.rounds::<super::Plain>(rows)
    }

    #[cfg(test)]
    pub(super) unsafe fn step_alone(lanes: &mut Lanes) -> super::Stepped {
        lanes.step(lanes.all)
    }
}

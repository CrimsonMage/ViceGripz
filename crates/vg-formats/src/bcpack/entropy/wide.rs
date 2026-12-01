//! The payload step and the handing out of input with AVX2: what
//! [`Lanes::step`](super::Lanes) and the plain pace do, eight lanes to the
//! instruction and with nothing decided by a branch. Used only where the
//! CPU has the features it is compiled for ([`there`]).

use std::arch::x86_64::*;

use super::{BUCKETS, Error, LANES, Lanes, Pace, ROUND_BYTES, Row, STATE_LOW, Stepped, Stream};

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
pub(super) fn run(lanes: &mut Lanes, src: &mut Stream, rows: &mut [Row]) -> Result<(), Error> {
    lanes.rounds::<Wide, Stream>(src, rows)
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

/// Eight lanes of a per-lane array, from lane `at`.
fn eight(of: &[u32; LANES], at: usize) -> &[u32; 8] {
    of[at..at + 8].try_into().unwrap_or(&[0; 8])
}

fn eight_mut(of: &mut [u32; LANES], at: usize) -> &mut [u32; 8] {
    (&mut of[at..at + 8]).try_into().expect("eight lanes")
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
        let field = |of: &[u32; LANES]| load(eight(of, at));
        let on = lanes(active);
        let x = field(&l.x);
        // Below 2^24 with a byte latched: the byte is taken.
        let take = _mm256_and_si256(
            _mm256_and_si256(on, lanes(l.latched)),
            _mm256_cmpeq_epi32(_mm256_srli_epi32::<24>(x), zero),
        );
        let latch = _mm256_cvtepu8_epi32(bytes(l.latch[at..at + 8].try_into().unwrap_or([0; 8])));
        let x1 = _mm256_blendv_epi8(x, _mm256_or_si256(_mm256_slli_epi32::<8>(x), latch), take);
        let left = _mm256_add_epi32(field(&l.left), take);
        // The slot's bucket: first slot and frequency (16 bits each, each
        // summed modulo 2^16) and the bucket's number.
        let slot = _mm256_and_si256(x1, low16);
        let (mut sum, mut bucket) = (field(&l.zero), zero);
        for k in 0..BUCKETS - 1 {
            let under = _mm256_cmpgt_epi32(slot, field(&l.before[k]));
            sum = _mm256_add_epi16(sum, _mm256_and_si256(under, field(&l.change[k])));
            bucket = _mm256_sub_epi32(bucket, under);
        }
        let (first, freq) = (_mm256_and_si256(sum, low16), _mm256_srli_epi32::<16>(sum));
        // Offset and frequency are below 2^16, and the quotient times the
        // frequency below 2^17: single precision divides them exactly.
        // Bucket 0 is one symbol.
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
            _mm256_set1_epi32(STATE_LOW as i32 ^ i32::MIN),
        );
        let decode = _mm256_and_si256(on, above);
        // Else with bytes left the state keeps the byte taken, and at the
        // fragment's end it does not.
        let dry = _mm256_cmpeq_epi32(left, zero);
        let kept = _mm256_blendv_epi8(x1, x, dry);
        store(
            eight_mut(&mut l.x, at),
            _mm256_blendv_epi8(kept, next, decode),
        );
        store(eight_mut(&mut l.left, at), left);
        let set = |lanes: __m256i| (_mm256_movemask_ps(_mm256_castsi256_ps(lanes)) as u32) << at;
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

/// For each set of eight lanes: where in the input each lane's byte is, as
/// a byte shuffle (a lane out of the set: none).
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

/// The lanes in `fetch` are latched the round's bytes, in lane order: one
/// shuffle of the eight bytes, and one store of all the latches.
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

//! A test-only BCPack encoder: builds chunks from lanes of symbols, so the
//! decoder's tests run on streams made here, not taken from any game.
//!
//! Each lane is cut into records and every record is rANS-coded on its
//! own (symbols in reverse, state starting at the end-of-record value);
//! the lanes' bytes are then interleaved in the order the decoder's own
//! schedule asks for them.
//!
//! Every lane is coded with a few symbols more than the chunk has, which
//! the stream leaves out: a lane that finished its last record before the
//! last row would go on asking for bytes, and a real encoder's lanes all
//! still read when the last row is out.

use std::collections::VecDeque;

use super::super::entropy::{LANES, LaneModels, Lanes, STATE_LOW, Source};
use super::super::model::{Model, Models};

/// How to cut and code one lane.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    /// Symbols per record.
    pub record_symbols: usize,
    /// The model index of every record.
    pub model: usize,
    /// Drop the zero bytes at the end of each record, as real encoders do.
    pub trim: bool,
}

/// A deterministic pseudo-random generator (xorshift64*).
pub struct Random(u64);

impl Random {
    /// A generator from a non-zero seed.
    pub fn new(seed: u64) -> Random {
        Random(seed | 1)
    }

    /// The next value below `bound`.
    pub fn below(&mut self, bound: u32) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) % u64::from(bound)) as u32
    }

    /// A symbol of `width` bits, small values more likely, like real lanes.
    pub fn symbol(&mut self, width: u32) -> u8 {
        let magnitude = self.below(width + 1);
        (self.below(1 << magnitude) & ((1 << width) - 1)) as u8
    }
}

/// The bytes of one record: header, state and payload.
pub fn record(
    symbols: &[u8],
    width: u32,
    model_index: usize,
    models: &Models,
    trim: bool,
) -> Vec<u8> {
    let largest = symbols.iter().copied().max().unwrap_or(0);
    let needed = (8 - largest.leading_zeros()).max(1);
    // The header has two bits for the width reduction.
    let reduction = (width - needed.min(width)).min(3);
    let model: &Model = models.get(model_index, width - reduction);
    let mut state = STATE_LOW;
    let mut emitted = Vec::new();
    // The bytes the first symbol coded (the last decoded) pushes out of the
    // starting state: what takes the decoder back to 2^24 after the
    // record's last symbol, the only bytes an encoder may leave out.
    let mut closing = 0;
    for (k, &symbol) in symbols.iter().rev().enumerate() {
        let (start, frequency) = model.locate(u32::from(symbol));
        while state >= frequency << 16 {
            emitted.push(state as u8);
            state >>= 8;
            closing += usize::from(k == 0);
        }
        state = ((state / frequency) << 16) + state % frequency + start;
    }
    let mut body = state.to_be_bytes().to_vec();
    body.extend(emitted.iter().rev());
    if trim {
        let keep = body.len() - closing.min(body.len() - 1);
        body.truncate(keep);
    }
    let mode = model_index as u8 | 0x10 | (reduction as u8) << 6;
    let mut bytes = match body.len() {
        short @ 1..=256 => vec![mode, (short - 1) as u8],
        long => {
            let [low, high] = ((long - 257) as u16).to_le_bytes();
            vec![mode | 0x20, low, high]
        }
    };
    bytes.extend(body);
    bytes
}

/// One lane's bytes: its symbols cut into records.
pub fn lane(symbols: &[u8], width: u32, style: Style, models: &Models) -> Vec<u8> {
    symbols
        .chunks(style.record_symbols.max(1))
        .flat_map(|chunk| record(chunk, width, style.model, models, style.trim))
        .collect()
}

/// Each lane's bytes, handed out as the schedule asks for them; what is
/// handed out is the stream, in order.
struct Queues {
    queues: Vec<VecDeque<u8>>,
    stream: Vec<u8>,
    /// The longest stream the replay may write: the lanes' bytes and some
    /// padding. A schedule that has not completed by then never will.
    limit: usize,
}

impl Source for Queues {
    /// Eight bytes a round while any lane has bytes left; none after, so a
    /// schedule that never completes ends instead of handing out padding
    /// for ever.
    fn available(&self) -> usize {
        let more = self.queues.iter().any(|queue| !queue.is_empty());
        if more && self.stream.len() < self.limit {
            8
        } else {
            0
        }
    }

    fn round(&mut self, fetch: u32) -> [u8; 8] {
        let mut round = [0u8; 8];
        let lanes = (0..self.queues.len()).filter(|&lane| fetch >> lane & 1 != 0);
        for (slot, lane) in round.iter_mut().zip(lanes) {
            *slot = self.queues[lane].front().copied().unwrap_or(0);
        }
        round
    }

    fn advance(&mut self, fetch: u32) {
        for lane in (0..self.queues.len()).filter(|&lane| fetch >> lane & 1 != 0) {
            let byte = self.queues[lane]
                .pop_front()
                .expect("a lane asks only for bytes it has");
            self.stream.push(byte);
        }
    }
}

/// Symbols each lane is coded with past the chunk's (left out of the stream).
const EXTRA_SYMBOLS: usize = 4;

/// A whole chunk from lane-major symbols (`units` per lane).
pub fn chunk(
    symbols: &[u8],
    widths: &[u32],
    units: usize,
    styles: &[Style],
    models: &Models,
) -> Vec<u8> {
    let queues: Vec<VecDeque<u8>> = widths
        .iter()
        .enumerate()
        .map(|(index, &width)| {
            let mut lane_symbols = symbols[index * units..(index + 1) * units].to_vec();
            lane_symbols.extend([0; EXTRA_SYMBOLS]);
            lane(&lane_symbols, width, styles[index % styles.len()], models).into()
        })
        .collect();
    let lane_models = LaneModels::new(models);
    let total: usize = queues.iter().map(VecDeque::len).sum();
    let mut source = Queues {
        queues,
        stream: Vec::new(),
        limit: total + 64 * widths.len() + 1024,
    };
    let mut rows = vec![[0u8; LANES]; units];
    Lanes::new(&lane_models, widths)
        .run_plain(&mut source, &mut rows)
        .unwrap_or_else(|e| {
            panic!(
                "the encoder's own lanes decode: {e:?}; stream {} of limit {}",
                source.stream.len(),
                source.limit
            )
        });
    let decoded: Vec<u8> = (0..widths.len())
        .flat_map(|lane| rows.iter().map(move |row| row[lane]))
        .collect();
    assert_eq!(decoded, symbols, "the schedule replays the lanes");
    source.stream
}

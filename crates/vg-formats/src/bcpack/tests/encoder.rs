//! A test-only BCPack encoder: builds chunks from lanes of symbols, so the
//! decoder's tests run on streams made here, not taken from any game.
//!
//! Each lane is cut into records and every record is rANS-coded on its
//! own (symbols in reverse, state starting at the end-of-record value);
//! the lanes' bytes are then interleaved in the order the decoder's own
//! scheduler asks for them.

use std::collections::VecDeque;

use super::super::Error;
use super::super::entropy::{STATE_LOW, schedule};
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
    for &symbol in symbols.iter().rev() {
        let (start, frequency) = model.locate(u32::from(symbol));
        while state >= frequency << 16 {
            emitted.push(state as u8);
            state >>= 8;
        }
        state = ((state / frequency) << 16) + state % frequency + start;
    }
    let mut body = state.to_be_bytes().to_vec();
    body.extend(emitted.iter().rev());
    if trim {
        while body.last() == Some(&0) {
            body.pop();
        }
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

/// A whole chunk from lane-major symbols (`units` per lane).
pub fn chunk(
    symbols: &[u8],
    widths: &[u32],
    units: usize,
    styles: &[Style],
    models: &Models,
) -> Vec<u8> {
    let mut queues: Vec<VecDeque<u8>> = widths
        .iter()
        .enumerate()
        .map(|(index, &width)| {
            let lane_symbols = &symbols[index * units..(index + 1) * units];
            lane(lane_symbols, width, styles[index % styles.len()], models).into()
        })
        .collect();
    let mut stream = Vec::new();
    let decoded = schedule(widths, units, models, |index| {
        let byte = queues[index].pop_front().ok_or(Error::Truncated)?;
        stream.push(byte);
        Ok(byte)
    })
    .expect("the encoder's own lanes decode");
    assert_eq!(decoded, symbols, "the scheduler replays the lanes");
    assert!(
        queues.iter().all(VecDeque::is_empty),
        "every lane byte is used"
    );
    stream
}

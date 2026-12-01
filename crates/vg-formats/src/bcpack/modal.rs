//! What the modal formats, BC6H and BC7, share: the two references of a
//! block, index sets and their prediction, partition anchors, and a bit
//! writer for the output blocks.
//!
//! A block of these formats spends two units. Lanes 0 and 1 each hold a
//! byte split bit by bit over the two units. Lane 1 is the distance back
//! to the block whose indices this one predicts from; lane 0, zigzag
//! coded, is the step from there to the block whose endpoints it predicts
//! from. Distance 0 means no reference, and a distance that reaches before
//! the chunk's start reads the format's history.
//!
//! Indices are coded as zigzag deltas from the index reference's, two
//! pixels per symbol with their deltas interleaved bit by bit. Unit `u`
//! carries columns `2u` and `2u + 1`, one symbol per row; the odd bits go
//! to the left pixel, except in the last row where they go to the right
//! one. The state keeps every index at full precision, anchors included;
//! a block's anchor pixels lose their top bit when written.

use super::blocks::{Lanes, interleave, zigzag};

/// The endpoint and index references of block `block`, as distances back.
pub fn references(lanes: &Lanes, block: usize) -> (usize, usize) {
    let (left, right) = (2 * block, 2 * block + 1);
    let index_distance = interleave(lanes.get(1, left), lanes.get(1, right));
    let step = zigzag(interleave(lanes.get(0, left), lanes.get(0, right)));
    let endpoint_distance = (i32::from(index_distance) + step) & 0xff;
    (endpoint_distance as usize, usize::from(index_distance))
}

/// A block, or the zero block, or a history entry, by distance back.
pub enum Reference<'a, T> {
    /// Distance 0: predict from zero.
    None,
    /// A block of the chunk or a history entry.
    Block(&'a T),
}

/// The state `distance` blocks back from `block`.
pub fn reference<'a, T>(
    block: usize,
    distance: usize,
    decoded: &'a [T],
    history: &'a [T],
) -> Reference<'a, T> {
    match distance {
        0 => Reference::None,
        back if back <= block => Reference::Block(&decoded[block - back]),
        back => Reference::Block(&history[back - block - 1]),
    }
}

/// One set of 16 indices at `bits` precision (0: the block has no such
/// set).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexSet {
    /// Bits per index.
    pub bits: u8,
    /// Per pixel, in raster order.
    pub values: [u8; 16],
}

impl IndexSet {
    /// No indices.
    pub const ABSENT: IndexSet = IndexSet {
        bits: 0,
        values: [0; 16],
    };

    /// The set's values at `bits` precision, by shifting; an absent set
    /// predicts 0.
    pub fn converted(&self, bits: u8) -> [u8; 16] {
        if self.bits == 0 {
            return [0; 16];
        }
        self.values.map(|v| {
            if bits >= self.bits {
                v << (bits - self.bits)
            } else {
                v >> (self.bits - bits)
            }
        })
    }
}

/// Per unit and row: the pixel a symbol's odd bits go to, and the one its
/// even bits go to.
const PIXEL_PAIRS: [[(usize, usize); 4]; 2] = [
    [(0, 1), (4, 5), (8, 9), (13, 12)],
    [(2, 3), (6, 7), (10, 11), (15, 14)],
];

/// Splits a byte into its odd bits and its even bits.
fn deinterleave(symbol: u8) -> (u8, u8) {
    (0..4).fold((0, 0), |(odd, even), bit| {
        (
            odd | (symbol >> (2 * bit + 1) & 1) << bit,
            even | (symbol >> (2 * bit) & 1) << bit,
        )
    })
}

/// Decodes an index set of `bits` precision from `lanes[row]` of block
/// `block`, predicted from `predicted`.
pub fn decode_indices(
    lanes: &Lanes,
    block: usize,
    rows: [usize; 4],
    bits: u8,
    predicted: [u8; 16],
) -> IndexSet {
    let mut values = [0u8; 16];
    let mask = (1i32 << bits) - 1;
    for (unit_in_block, pairs) in PIXEL_PAIRS.iter().enumerate() {
        for (row, &(odd_pixel, even_pixel)) in pairs.iter().enumerate() {
            let (odd, even) = deinterleave(lanes.get(rows[row], 2 * block + unit_in_block));
            for (pixel, delta) in [(odd_pixel, odd), (even_pixel, even)] {
                values[pixel] = ((i32::from(predicted[pixel]) + zigzag(delta)) & mask) as u8;
            }
        }
    }
    IndexSet { bits, values }
}

/// Pixel 15 is the second subset's anchor; for two subsets, by partition
/// (the same table serves BC6H's 32 partitions and BC7's 64).
pub const ANCHOR_OF_TWO: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, //
    15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2, //
    15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, //
    6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15,
];

/// The second subset's anchor for three subsets, by partition.
pub const SECOND_ANCHOR_OF_THREE: [u8; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, //
    3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5, 15, 15, //
    8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, //
    3, 15, 5, 5, 5, 8, 5, 10, 5, 10, 8, 13, 15, 12, 3, 3,
];

/// The third subset's anchor for three subsets, by partition.
pub const THIRD_ANCHOR_OF_THREE: [u8; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, //
    15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6, 10, 15, 15, 10, 8, //
    15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, //
    15, 3, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
];

/// Whether `pixel` is an anchor of a block with `subsets` subsets.
pub fn is_anchor(pixel: usize, subsets: usize, partition: usize) -> bool {
    match subsets {
        2 => pixel == 0 || pixel == usize::from(ANCHOR_OF_TWO[partition]),
        3 => {
            pixel == 0
                || pixel == usize::from(SECOND_ANCHOR_OF_THREE[partition])
                || pixel == usize::from(THIRD_ANCHOR_OF_THREE[partition])
        }
        _ => pixel == 0,
    }
}

/// Little-endian bit writer for one 128-bit block.
#[derive(Debug, Default)]
pub struct BitWriter {
    bits: u128,
    position: u32,
}

impl BitWriter {
    /// Appends the low `count` bits of `value`.
    pub fn put(&mut self, value: u32, count: u32) {
        if count == 0 {
            return;
        }
        let masked = u128::from(value) & ((1u128 << count) - 1);
        self.bits |= masked << self.position;
        self.position += count;
    }

    /// Writes an index set: `bits` per index, one less at anchors.
    pub fn put_indices(&mut self, set: &IndexSet, anchor: impl Fn(usize) -> bool) {
        for (pixel, &value) in set.values.iter().enumerate() {
            let width = u32::from(set.bits) - u32::from(anchor(pixel));
            self.put(u32::from(value), width);
        }
    }

    /// The block's 16 bytes; the writer must have written exactly 128 bits.
    pub fn finish(self) -> [u8; 16] {
        debug_assert_eq!(self.position, 128);
        self.bits.to_le_bytes()
    }
}

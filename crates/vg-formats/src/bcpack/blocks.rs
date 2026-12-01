//! Block assembly for the endpoint-and-selector formats: BC1, BC3, BC4
//! and BC5.
//!
//! Every block names a reference, a block up to 255 blocks back in the
//! chunk (or an entry of the format's history when that reaches before
//! the chunk's start), and codes its endpoints as zigzag deltas from the
//! reference's, channel by channel, modulo the channel's range. A block
//! without a reference predicts from zero (colour) or 128 (alpha).
//! Selectors are coded on their own: one symbol per 2 × 2 quadrant of a
//! colour block, or per two neighbouring pixels of an alpha block, mapped
//! through the format's code table.
//!
//! Formats with 16-byte blocks spend two units per block. Unit `u` carries
//! the selectors of the block's columns `2u` and `2u + 1`, the reference
//! distance is split over the two units bit by bit (unit 0 the even bits),
//! and each endpoint field of the block takes a lane in one unit.

use super::Error;
use super::tables::FormatTables;

/// One chunk's decoded lanes.
#[derive(Debug, Clone, Copy)]
pub struct Lanes<'a> {
    /// Lane-major symbols.
    pub symbols: &'a [u8],
    /// Symbols per lane.
    pub units: usize,
}

impl Lanes<'_> {
    /// Symbol `unit` of `lane`.
    pub fn get(&self, lane: usize, unit: usize) -> u8 {
        self.symbols[lane * self.units + unit]
    }

    /// Lane 1 of the formats without modes has always been 0; its
    /// meaning is unknown, so anything else is refused.
    fn check_reserved(&self, lane: usize) -> Result<(), Error> {
        let start = lane * self.units;
        if self.symbols[start..start + self.units]
            .iter()
            .any(|&s| s != 0)
        {
            return Err(Error::Unsupported("a nonzero symbol in the reserved lane"));
        }
        Ok(())
    }
}

/// The back-reference distance a folded symbol stands for: 0 for none,
/// even symbols 1..127 blocks back, odd ones 255 down to 128.
pub fn distance(folded: u8) -> usize {
    match folded {
        0 => 0,
        even if even % 2 == 0 => usize::from(even / 2),
        odd => 255 - usize::from(odd >> 1),
    }
}

/// Merges two 4-bit symbols into one byte: `even` gives bits 0, 2, 4, 6
/// and `odd` bits 1, 3, 5, 7.
pub fn interleave(even: u8, odd: u8) -> u8 {
    (0..4).fold(0, |byte, bit| {
        byte | (even >> bit & 1) << (2 * bit) | (odd >> bit & 1) << (2 * bit + 1)
    })
}

/// A zigzag-coded delta: 0, -1, 1, -2, 2, …
pub fn zigzag(symbol: u8) -> i32 {
    zigzag_wide(u32::from(symbol))
}

/// [`zigzag`] for symbols assembled from several lanes.
pub fn zigzag_wide(symbol: u32) -> i32 {
    let half = (symbol >> 1) as i32;
    if symbol & 1 == 0 { half } else { -half - 1 }
}

/// The endpoints block `block` predicts from.
pub fn predictor<T: Copy>(
    block: usize,
    distance: usize,
    decoded: &[T],
    history: &[T],
    none: T,
) -> T {
    match distance {
        0 => none,
        back if back <= block => decoded[block - back],
        back => history[back - block - 1],
    }
}

/// Adds zigzag deltas to predicted endpoints, each channel modulo its
/// range (a power of two).
fn add_deltas<const N: usize>(predicted: [u8; N], deltas: [u8; N], ranges: [u16; N]) -> [u8; N] {
    std::array::from_fn(|c| {
        let sum = i32::from(predicted[c]) + zigzag(deltas[c]);
        (sum & (i32::from(ranges[c]) - 1)) as u8
    })
}

/// RGB565 ranges of colour endpoints R0 G0 B0 R1 G1 B1.
const COLOUR_RANGES: [u16; 6] = [32, 64, 32, 32, 64, 32];
const ALPHA_RANGE: u16 = 256;
/// What an alpha endpoint predicts from without a reference.
const ALPHA_NONE: u8 = 128;

/// The two RGB565 colour words of endpoints R0 G0 B0 R1 G1 B1.
fn colour_words(e: [u8; 6]) -> [u8; 4] {
    let word = |r: u8, g: u8, b: u8| u16::from(r) << 11 | u16::from(g) << 5 | u16::from(b);
    let [c0, c1] = [word(e[0], e[1], e[2]), word(e[3], e[4], e[5])];
    let [c0, c1] = [c0.to_le_bytes(), c1.to_le_bytes()];
    [c0[0], c0[1], c1[0], c1[1]]
}

/// The selector bytes of a colour block from its quadrants TL TR BL BR.
fn colour_selectors(quadrants: [u8; 4]) -> [u8; 4] {
    let [tl, tr, bl, br] = quadrants;
    [
        (tl & 15) | (tr & 15) << 4,
        (tl >> 4) | (tr >> 4) << 4,
        (bl & 15) | (br & 15) << 4,
        (bl >> 4) | (br >> 4) << 4,
    ]
}

/// The 48 selector bits of an alpha block, 3 per pixel in raster order.
fn alpha_selectors(selectors: &[u8; 16]) -> [u8; 6] {
    let bits = selectors
        .iter()
        .enumerate()
        .fold(0u64, |bits, (pixel, &s)| {
            bits | u64::from(s & 7) << (3 * pixel)
        });
    let bytes = bits.to_le_bytes();
    [bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]]
}

/// Puts a pair code's two selectors at `pixel` and `pixel + 1`.
fn set_pair(selectors: &mut [u8; 16], pixel: usize, code: u8) {
    selectors[pixel] = code & 15;
    selectors[pixel + 1] = code >> 4;
}

/// The two units of 16-byte block `block`, and its folded distance.
fn wide_reference(lanes: &Lanes, block: usize) -> (usize, usize, usize) {
    let (left, right) = (2 * block, 2 * block + 1);
    let folded = interleave(lanes.get(0, left), lanes.get(0, right));
    (left, right, distance(folded))
}

/// BC1: lanes 0 distance, 1 reserved, 2-7 deltas of R0 G0 B0 R1 G1 B1,
/// 8-11 quadrants TL TR BL BR; one unit per 8-byte block.
pub fn bc1(lanes: &Lanes, tables: &FormatTables, dst: &mut [u8]) -> Result<(), Error> {
    lanes.check_reserved(1)?;
    let mut endpoints: Vec<[u8; 6]> = Vec::with_capacity(lanes.units);
    for (block, out) in dst.chunks_exact_mut(8).enumerate() {
        let back = distance(lanes.get(0, block));
        let predicted = predictor(block, back, &endpoints, &tables.bc1_history, [0; 6]);
        let deltas = std::array::from_fn(|c| lanes.get(2 + c, block));
        let colour = add_deltas(predicted, deltas, COLOUR_RANGES);
        endpoints.push(colour);
        let quadrants =
            std::array::from_fn(|q| tables.bc1_quadrants[usize::from(lanes.get(8 + q, block))]);
        out[..4].copy_from_slice(&colour_words(colour));
        out[4..].copy_from_slice(&colour_selectors(quadrants));
    }
    Ok(())
}

/// BC3: per unit, lanes 0 distance bits, 1 reserved, 2 an alpha endpoint
/// delta, 3-6 alpha pairs of rows 0-3, 7-9 a colour endpoint's deltas,
/// 10-11 the top and bottom quadrants of the unit's columns.
pub fn bc3(lanes: &Lanes, tables: &FormatTables, dst: &mut [u8]) -> Result<(), Error> {
    lanes.check_reserved(1)?;
    const RANGES: [u16; 8] = [32, 64, 32, 32, 64, 32, ALPHA_RANGE, ALPHA_RANGE];
    const NONE: [u8; 8] = [0, 0, 0, 0, 0, 0, ALPHA_NONE, ALPHA_NONE];
    let mut endpoints: Vec<[u8; 8]> = Vec::with_capacity(lanes.units / 2);
    for (block, out) in dst.chunks_exact_mut(16).enumerate() {
        let (left, right, back) = wide_reference(lanes, block);
        let predicted = predictor(block, back, &endpoints, &tables.bc3_history, NONE);
        let deltas = [
            lanes.get(7, left),
            lanes.get(8, left),
            lanes.get(9, left),
            lanes.get(7, right),
            lanes.get(8, right),
            lanes.get(9, right),
            lanes.get(2, left),
            lanes.get(2, right),
        ];
        let e = add_deltas(predicted, deltas, RANGES);
        endpoints.push(e);
        let mut alpha = [0u8; 16];
        let mut quadrants = [0u8; 4];
        for (half, unit) in [left, right].into_iter().enumerate() {
            for row in 0..4 {
                let code = tables.bc3_pairs[usize::from(lanes.get(3 + row, unit))];
                set_pair(&mut alpha, row * 4 + 2 * half, code);
            }
            quadrants[half] = tables.bc3_quadrants[usize::from(lanes.get(10, unit))];
            quadrants[2 + half] = tables.bc3_quadrants[usize::from(lanes.get(11, unit))];
        }
        out[0] = e[6];
        out[1] = e[7];
        out[2..8].copy_from_slice(&alpha_selectors(&alpha));
        out[8..12].copy_from_slice(&colour_words([e[0], e[1], e[2], e[3], e[4], e[5]]));
        out[12..].copy_from_slice(&colour_selectors(quadrants));
    }
    Ok(())
}

/// BC4: lanes 0 distance, 1 reserved, 2-3 deltas of A0 A1, 4-11 the pairs
/// of pixels 0-1, 2-3, …, 14-15.
pub fn bc4(lanes: &Lanes, tables: &FormatTables, dst: &mut [u8]) -> Result<(), Error> {
    lanes.check_reserved(1)?;
    let mut endpoints: Vec<[u8; 2]> = Vec::with_capacity(lanes.units);
    for (block, out) in dst.chunks_exact_mut(8).enumerate() {
        let back = distance(lanes.get(0, block));
        let none = [ALPHA_NONE; 2];
        let predicted = predictor(block, back, &endpoints, &tables.bc4_history, none);
        let deltas = [lanes.get(2, block), lanes.get(3, block)];
        let e = add_deltas(predicted, deltas, [ALPHA_RANGE; 2]);
        endpoints.push(e);
        let mut selectors = [0u8; 16];
        for pair in 0..8 {
            let code = tables.bc4_pairs[usize::from(lanes.get(4 + pair, block))];
            set_pair(&mut selectors, 2 * pair, code);
        }
        out[..2].copy_from_slice(&e);
        out[2..].copy_from_slice(&alpha_selectors(&selectors));
    }
    Ok(())
}

/// BC5: per unit, lanes 0 distance bits, 1 reserved, 2 a red and 3 a
/// green endpoint delta, 4-7 red pairs of rows 0-3, 8-11 green pairs.
pub fn bc5(lanes: &Lanes, tables: &FormatTables, dst: &mut [u8]) -> Result<(), Error> {
    lanes.check_reserved(1)?;
    let mut endpoints: Vec<[u8; 4]> = Vec::with_capacity(lanes.units / 2);
    for (block, out) in dst.chunks_exact_mut(16).enumerate() {
        let (left, right, back) = wide_reference(lanes, block);
        let none = [ALPHA_NONE; 4];
        let predicted = predictor(block, back, &endpoints, &tables.bc5_history, none);
        let deltas = [
            lanes.get(2, left),
            lanes.get(2, right),
            lanes.get(3, left),
            lanes.get(3, right),
        ];
        let e = add_deltas(predicted, deltas, [ALPHA_RANGE; 4]);
        endpoints.push(e);
        let mut red = [0u8; 16];
        let mut green = [0u8; 16];
        for (half, unit) in [left, right].into_iter().enumerate() {
            for row in 0..4 {
                let pixel = row * 4 + 2 * half;
                set_pair(
                    &mut red,
                    pixel,
                    tables.bc5_pairs[usize::from(lanes.get(4 + row, unit))],
                );
                set_pair(
                    &mut green,
                    pixel,
                    tables.bc5_pairs[usize::from(lanes.get(8 + row, unit))],
                );
            }
        }
        out[..2].copy_from_slice(&e[..2]);
        out[2..8].copy_from_slice(&alpha_selectors(&red));
        out[8..10].copy_from_slice(&e[2..]);
        out[10..].copy_from_slice(&alpha_selectors(&green));
    }
    Ok(())
}

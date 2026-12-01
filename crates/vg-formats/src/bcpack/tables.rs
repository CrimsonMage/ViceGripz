//! The table file: BCPack's constant tables, read at run time.
//!
//! The constants are not part of this repository; the user supplies them
//! as one file of 77,982 bytes, laid out as follows (offsets in bytes):
//!
//! ```text
//! 0x0000  frequency tables: width 1..8, model 0..15, a row of 9 u16
//!         (per bucket; generated here and only compared, as a check)
//! 0x0900  BC1 index codes        256 × u8, one 2 × 2 selector quadrant
//! 0x0a00  BC3 alpha pair codes    64 × u8, two 3-bit selectors
//! 0x0a40  BC3 colour index codes 256 × u8
//! 0x0b40  BC4 pair codes          64 × u8
//! 0x0b80  BC5 pair codes          64 × u8
//! 0x0bc0  BC7 mode codes          16 rows × 32 u16
//! 0x0fc0  BC1 history            255 × 22 B
//! 0x25aa  BC3 history            255 × 40 B
//! 0x4d82  BC4 history            255 × 18 B
//! 0x5f70  BC5 history            255 × 36 B
//! 0x834c  BC6H history           255 × 58 B
//! 0xbd12  BC7 history            255 × 116 B
//! ```
//!
//! Index codes hold selectors in weight order (0 is the first endpoint,
//! the largest value the second, the rest in between from the first
//! endpoint to the second); the decoder maps them to the BC selector
//! numbering. A history is the stand-in for the 255 blocks before a chunk:
//! a block that refers back further than the chunk's start reads it.
//! BC1-BC5 entries are whole blocks, endpoints then one byte per selector,
//! of which the decoder needs the endpoints (alpha ones stored offset by
//! 128); BC6H and BC7 entries are decoder states, read by those modules.

use super::Error;
use super::model::{MAX_WIDTH, MODEL_COUNT, Models};

/// Size of the table file in bytes.
pub const FILE_SIZE: usize = 77_982;
/// Entries of every history: the reach of a back-reference.
pub const HISTORY_LEN: usize = 255;

const FREQUENCY_TABLES: usize = 0x0000;
const FREQUENCY_ROW: usize = 9;
const BC1_CODES: usize = 0x0900;
const BC3_ALPHA_CODES: usize = 0x0a00;
const BC3_COLOUR_CODES: usize = 0x0a40;
const BC4_CODES: usize = 0x0b40;
const BC5_CODES: usize = 0x0b80;
pub(super) const BC7_MODE_CODES: usize = 0x0bc0;
const BC1_HISTORY: usize = 0x0fc0;
const BC1_ENTRY: usize = 22;
const BC3_HISTORY: usize = 0x25aa;
const BC3_ENTRY: usize = 40;
const BC4_HISTORY: usize = 0x4d82;
const BC4_ENTRY: usize = 18;
const BC5_HISTORY: usize = 0x5f70;
const BC5_ENTRY: usize = 36;
pub(super) const BC6_HISTORY: usize = 0x834c;
pub(super) const BC6_ENTRY: usize = 58;
pub(super) const BC7_HISTORY: usize = 0xbd12;
pub(super) const BC7_ENTRY: usize = 116;

/// Offset of stored alpha endpoints.
const ALPHA_BIAS: u8 = 0x80;

/// The 2-bit selector numbering of a BC1 colour block, by weight order.
const COLOUR_SELECTOR: [u8; 4] = [0, 2, 3, 1];
/// The 3-bit selector numbering of a BC4 alpha block, by weight order.
const ALPHA_SELECTOR: [u8; 8] = [0, 2, 3, 4, 5, 6, 7, 1];

/// The tables of the formats this decoder handles.
#[derive(Debug, Clone)]
pub struct FormatTables {
    /// BC1: index symbol to selector quadrant (BC1 numbering, 2 bits per
    /// pixel, pixels (0,0), (0,1), (1,0), (1,1)).
    pub bc1_quadrants: [u8; 256],
    /// BC3 colour half: index symbol to selector quadrant.
    pub bc3_quadrants: [u8; 256],
    /// BC3 alpha half: pair symbol to two selectors (first in the low
    /// nibble), BC4 numbering.
    pub bc3_pairs: [u8; 64],
    /// BC4: pair symbol to two selectors.
    pub bc4_pairs: [u8; 64],
    /// BC5: pair symbol to two selectors.
    pub bc5_pairs: [u8; 64],
    /// BC1 history: R0 G0 B0 R1 G1 B1 per entry.
    pub bc1_history: Vec<[u8; 6]>,
    /// BC3 history: R0 G0 B0 R1 G1 B1 A0 A1.
    pub bc3_history: Vec<[u8; 8]>,
    /// BC4 history: A0 A1.
    pub bc4_history: Vec<[u8; 2]>,
    /// BC5 history: R0 R1 G0 G1.
    pub bc5_history: Vec<[u8; 4]>,
}

/// Checks the file's size and its frequency tables, which must equal the
/// generated models.
pub fn check(file: &[u8], models: &Models) -> Result<(), Error> {
    if file.len() != FILE_SIZE {
        return Err(Error::Tables("the file has the wrong size"));
    }
    for width in 1..=MAX_WIDTH {
        for q in 0..MODEL_COUNT {
            let row = ((width as usize - 1) * MODEL_COUNT + q) * FREQUENCY_ROW;
            let stored = (0..FREQUENCY_ROW).map(|k| u16_at(file, FREQUENCY_TABLES + 2 * (row + k)));
            let generated = models
                .get(q, width)
                .bucket_frequencies()
                .chain(std::iter::repeat(0));
            if !stored.zip(generated).all(|(s, g)| u32::from(s) == g) {
                return Err(Error::Tables("the probability tables differ from the file"));
            }
        }
    }
    Ok(())
}

/// Reads the per-format tables from a file that passed [`check`].
pub fn parse(file: &[u8]) -> FormatTables {
    FormatTables {
        bc1_quadrants: quadrant_codes(file, BC1_CODES),
        bc3_quadrants: quadrant_codes(file, BC3_COLOUR_CODES),
        bc3_pairs: pair_codes(file, BC3_ALPHA_CODES),
        bc4_pairs: pair_codes(file, BC4_CODES),
        bc5_pairs: pair_codes(file, BC5_CODES),
        bc1_history: history(file, BC1_HISTORY, BC1_ENTRY, |e| {
            [e[0], e[1], e[2], e[3], e[4], e[5]]
        }),
        bc3_history: history(file, BC3_HISTORY, BC3_ENTRY, |e| {
            let [a0, a1] = [e[6] ^ ALPHA_BIAS, e[7] ^ ALPHA_BIAS];
            [e[0], e[1], e[2], e[3], e[4], e[5], a0, a1]
        }),
        bc4_history: history(file, BC4_HISTORY, BC4_ENTRY, |e| {
            [e[0] ^ ALPHA_BIAS, e[1] ^ ALPHA_BIAS]
        }),
        bc5_history: history(file, BC5_HISTORY, BC5_ENTRY, |e| {
            [e[0], e[1], e[2], e[3]].map(|v| v ^ ALPHA_BIAS)
        }),
    }
}

/// A little-endian u16 of the file.
pub fn u16_at(file: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([file[offset], file[offset + 1]])
}

fn quadrant_codes(file: &[u8], offset: usize) -> [u8; 256] {
    std::array::from_fn(|symbol| {
        let ordered = file[offset + symbol];
        (0..4).fold(0, |code, pixel| {
            let selector = COLOUR_SELECTOR[usize::from(ordered >> (2 * pixel) & 3)];
            code | selector << (2 * pixel)
        })
    })
}

fn pair_codes(file: &[u8], offset: usize) -> [u8; 64] {
    std::array::from_fn(|symbol| {
        let ordered = file[offset + symbol];
        let first = ALPHA_SELECTOR[usize::from(ordered & 7)];
        let second = ALPHA_SELECTOR[usize::from(ordered >> 4 & 7)];
        first | second << 4
    })
}

fn history<T>(file: &[u8], offset: usize, entry: usize, read: impl Fn(&[u8]) -> T) -> Vec<T> {
    (0..HISTORY_LEN)
        .map(|k| read(&file[offset + k * entry..offset + (k + 1) * entry]))
        .collect()
}

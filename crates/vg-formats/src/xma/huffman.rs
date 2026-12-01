//! Prefix-code (Huffman) decoding from a codebook given as code lengths in
//! the order of the codes: the first entry's code is all zeros, and every
//! next code is the one that follows the previous at its length.

use super::Error;
use super::bits::BitReader;

/// Bits looked up at once; longer codes go through a second table.
const FIRST_BITS: u32 = 10;

/// One entry of a lookup table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// No code starts with these bits.
    Unused,
    /// A code ends within these bits.
    Symbol { symbol: u16, length: u8 },
    /// Codes longer than the first table: look `bits` further bits up in
    /// the second table from `start`.
    Further { start: u32, bits: u8 },
}

/// A decoder for one codebook.
#[derive(Debug, Clone)]
pub struct Codebook {
    first: Vec<Slot>,
    second: Vec<Slot>,
}

impl Codebook {
    /// The codebook of `entries`, (symbol, code length) in code order.
    pub fn new(entries: impl IntoIterator<Item = (u16, u8)>) -> Codebook {
        let codes = assign_codes(entries);
        let mut first = vec![Slot::Unused; 1 << FIRST_BITS];
        let mut second = Vec::new();
        for &(code, length, symbol) in codes.iter().filter(|c| u32::from(c.1) <= FIRST_BITS) {
            let shift = FIRST_BITS - u32::from(length);
            let start = (code << shift) as usize;
            first[start..start + (1 << shift)].fill(Slot::Symbol { symbol, length });
        }
        for prefix in 0..1u32 << FIRST_BITS {
            let longer: Vec<_> = codes
                .iter()
                .filter(|c| u32::from(c.1) > FIRST_BITS)
                .filter(|c| c.0 >> (u32::from(c.1) - FIRST_BITS) == prefix)
                .collect();
            let Some(bits) = longer.iter().map(|c| u32::from(c.1) - FIRST_BITS).max() else {
                continue;
            };
            let start = second.len();
            second.resize(start + (1 << bits), Slot::Unused);
            for &&(code, length, symbol) in &longer {
                let extra = u32::from(length) - FIRST_BITS;
                let tail = code & ((1 << extra) - 1);
                let shift = bits - extra;
                let at = start + (tail << shift) as usize;
                second[at..at + (1 << shift)].fill(Slot::Symbol { symbol, length });
            }
            first[prefix as usize] = Slot::Further {
                start: start as u32,
                bits: bits as u8,
            };
        }
        Codebook { first, second }
    }

    /// Reads one code and gives its symbol.
    pub fn read(&self, reader: &mut BitReader) -> Result<u16, Error> {
        let slot = match self.first[reader.peek(FIRST_BITS) as usize] {
            Slot::Further { start, bits } => {
                let index = reader.peek(FIRST_BITS + u32::from(bits)) & ((1 << bits) - 1);
                self.second[(start + index) as usize]
            }
            slot => slot,
        };
        match slot {
            Slot::Symbol { symbol, length } => {
                reader.skip(usize::from(length))?;
                Ok(symbol)
            }
            _ => Err(Error("a bit pattern that is no code")),
        }
    }
}

/// The codes of `entries` in order: (code, length, symbol), each code
/// right-aligned in its length.
fn assign_codes(entries: impl IntoIterator<Item = (u16, u8)>) -> Vec<(u32, u8, u16)> {
    // The next code, left-aligned in 32 bits.
    let mut next = 0u64;
    entries
        .into_iter()
        .map(|(symbol, length)| {
            let code = (next >> (32 - u32::from(length))) as u32;
            next += 1u64 << (32 - u32::from(length));
            (code, length, symbol)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xma::codebooks;

    #[test]
    fn codes_follow_each_other_in_list_order() {
        // Codes 0, 10, 110, 111.
        let book = Codebook::new([(7, 1), (8, 2), (9, 3), (6, 3)]);
        let mut reader = BitReader::new(&[0b0101_1011, 0b1000_0000], 9);
        let symbols: Vec<u16> = (0..4).map(|_| book.read(&mut reader).unwrap()).collect();
        assert_eq!(symbols, [7, 8, 9, 6]);
        assert_eq!(reader.position(), 1 + 2 + 3 + 3);
    }

    #[test]
    fn long_codes_go_through_the_second_table() {
        // Eleven codes of 1..=11 bits and a last one of 11 bits: the code
        // of eleven ones.
        let mut entries: Vec<(u16, u8)> = (1..=11).map(|l| (l as u16, l)).collect();
        entries.push((99, 11));
        let book = Codebook::new(entries);
        let mut reader = BitReader::new(&[0xFF, 0xFF, 0xF8], 24);
        assert_eq!(book.read(&mut reader).unwrap(), 99);
        assert_eq!(book.read(&mut reader).unwrap(), 11);
    }

    /// Every codebook of the format is a complete prefix code.
    #[test]
    fn the_format_codebooks_are_complete() {
        let complete = |lengths: &mut dyn Iterator<Item = u8>| {
            lengths.map(|l| 1u64 << (32 - u32::from(l))).sum::<u64>() == 1 << 32
        };
        assert!(complete(&mut codebooks::SCALE_CODEBOOK.iter().map(|e| e.1)));
        assert!(complete(
            &mut codebooks::SCALE_RUN_LEVEL_CODEBOOK.iter().map(|e| e.1)
        ));
        assert!(complete(&mut codebooks::COEF0_LENGTHS.iter().copied()));
        assert!(complete(&mut codebooks::COEF1_CODEBOOK.iter().map(|e| e.1)));
        assert!(complete(&mut codebooks::VEC4_LENGTHS.iter().copied()));
        assert!(complete(&mut codebooks::VEC2_CODEBOOK.iter().map(|e| e.1)));
        assert!(complete(&mut codebooks::VEC1_CODEBOOK.iter().map(|e| e.1)));
    }
}

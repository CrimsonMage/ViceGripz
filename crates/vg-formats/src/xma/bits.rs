//! Reading a bit stream most significant bit first, as XMA and WMA Pro
//! store theirs.

use super::Error;

/// A cursor over the bits of a byte slice, of which only the first
/// `limit` bits count.
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    bytes: &'a [u8],
    position: usize,
    limit: usize,
}

impl<'a> BitReader<'a> {
    /// Reads the first `limit` bits of `bytes` (at most all of them).
    pub fn new(bytes: &'a [u8], limit: usize) -> BitReader<'a> {
        BitReader {
            bytes,
            position: 0,
            limit: limit.min(bytes.len() * 8),
        }
    }

    /// Bits read so far.
    #[cfg(test)]
    pub fn position(&self) -> usize {
        self.position
    }

    /// Bits left to read.
    pub fn remaining(&self) -> usize {
        self.limit.saturating_sub(self.position)
    }

    /// The next `count` bits (at most 32) without reading them; bits past
    /// the end read as zeros.
    pub fn peek(&self, count: u32) -> u32 {
        let mut value = 0u64;
        let first_byte = self.position / 8;
        for i in 0..5 {
            let byte = self.bytes.get(first_byte + i).copied().unwrap_or(0);
            value = value << 8 | u64::from(byte);
        }
        let skip = (self.position % 8) as u32;
        let aligned = value << (24 + skip);
        (aligned >> (64 - count)) as u32 & mask(count)
    }

    /// Reads `count` bits (at most 32) as an unsigned number.
    pub fn read(&mut self, count: u32) -> Result<u32, Error> {
        if count == 0 {
            return Ok(0);
        }
        let value = self.peek(count);
        self.skip(count as usize)?;
        Ok(value)
    }

    /// Reads one bit.
    pub fn bit(&mut self) -> Result<bool, Error> {
        Ok(self.read(1)? == 1)
    }

    /// Reads `count` bits as a two's complement number.
    pub fn signed(&mut self, count: u32) -> Result<i32, Error> {
        let value = self.read(count)?;
        let shift = 32 - count;
        Ok(((value << shift) as i32) >> shift)
    }

    /// Moves past `count` bits.
    pub fn skip(&mut self, count: usize) -> Result<(), Error> {
        if count > self.remaining() {
            return Err(Error("a frame ends before its data"));
        }
        self.position += count;
        Ok(())
    }
}

fn mask(count: u32) -> u32 {
    if count >= 32 {
        u32::MAX
    } else {
        (1 << count) - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_are_read_from_the_top_of_each_byte() {
        let mut reader = BitReader::new(&[0b1010_0000, 0xFF, 0x01], 24);
        assert!(reader.bit().unwrap());
        assert_eq!(reader.read(3).unwrap(), 0b010);
        assert_eq!(reader.read(8).unwrap(), 0b0000_1111);
        assert_eq!(reader.peek(4), 0xF);
        assert_eq!(reader.read(12).unwrap(), 0xF01);
        assert!(reader.bit().is_err());
    }

    #[test]
    fn signed_numbers_extend_their_sign() {
        let mut reader = BitReader::new(&[0b1000_0001, 0b1111_1100], 16);
        assert_eq!(reader.signed(6).unwrap(), -32);
        assert_eq!(reader.signed(6).unwrap(), 31);
    }

    #[test]
    fn the_limit_counts_not_the_bytes() {
        let mut reader = BitReader::new(&[0xFF, 0xFF], 10);
        assert_eq!(reader.read(10).unwrap(), 0x3FF);
        assert_eq!(reader.remaining(), 0);
        assert!(reader.read(1).is_err());
        assert_eq!(reader.peek(6), 0b11_1111);
    }
}

//! `RPF9` (`.rpf`): the engine's archives. Only the 64-byte header is
//! plain. The table of contents that follows it (names, offsets, sizes) is
//! not: it reads as noise (close to 8 bits of entropy per byte, no repeated
//! 16-byte block, no text, no deflate stream at any offset) while its
//! sections keep their plain sizes rounded up to 16 bytes, which is how a
//! block cipher leaves them. This reader stops there. The payloads behind
//! it are stored as they are or as zlib streams, 16-byte aligned, and can
//! be found by their own marks (`sgd5` does that) but not by name.
//!
//! ```text
//! +0x00 "RPF9" as a little-endian u32 (bytes 39 46 50 52)
//! +0x04 u32 where the table of contents ends and the payloads start
//! +0x08 u32 where the table's last section starts: `count` records of
//!           8 + `extra` bytes, the section rounded up to 16 (where the
//!           u16 at +0x22 is 1, as in every top-level archive seen; a
//!           nested one with 2 there has a larger section)
//! +0x0c u32 not decoded (a size: it can exceed the table's own)
//! +0x10 u64 differs per archive
//! +0x18 u32 0x47a00, u32 0x150 in every archive seen
//! +0x20 u16 3 to 7 (not decoded), u16 1
//! +0x24 u32 count
//! +0x28 u32 one of four values over the archives seen (not decoded)
//! +0x2c u8 extra (1 or 2), u8 0x0f, u8 0x09, u8 0
//! +0x30 u32 0x10, then zeros
//! +0x40 the table of contents
//! ```

/// The file's first four bytes.
pub const MAGIC: &[u8; 4] = b"9FPR";
pub const HEADER: usize = 0x40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Magic,
    Truncated,
    /// Offsets that do not ascend from the header.
    Order,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Error::Magic => "not an RPF9 archive",
            Error::Truncated => "the header ends early",
            Error::Order => "header offsets out of order",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Where the table of contents ends and the payloads start.
    pub data_start: u32,
    /// Where the table's last section starts.
    pub last_section: u32,
    /// The field at +0x0c.
    pub unknown_size: u32,
    /// The field at +0x10.
    pub id: u64,
    /// The fields at +0x18 and +0x1c.
    pub constants: [u32; 2],
    /// The field at +0x20.
    pub flags: u16,
    pub count: u32,
    /// The field at +0x28.
    pub scheme: u32,
    /// Bytes a record of the last section has beyond 8.
    pub extra: u8,
}

impl Header {
    pub fn parse(data: &[u8]) -> Result<Header, Error> {
        if data.get(..4) != Some(MAGIC) {
            return Err(Error::Magic);
        }
        let head: &[u8; HEADER] = data
            .get(..HEADER)
            .and_then(|h| h.try_into().ok())
            .ok_or(Error::Truncated)?;
        let u32_at =
            |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        let header = Header {
            data_start: u32_at(4),
            last_section: u32_at(8),
            unknown_size: u32_at(12),
            id: u64::from(u32_at(16)) | u64::from(u32_at(20)) << 32,
            constants: [u32_at(24), u32_at(28)],
            flags: u32_at(32) as u16,
            count: u32_at(36),
            scheme: u32_at(40),
            extra: head[44],
        };
        let ordered =
            HEADER as u32 <= header.last_section && header.last_section <= header.data_start;
        ordered.then_some(header).ok_or(Error::Order)
    }

    /// The table of contents' place in the file.
    pub fn table(&self) -> std::ops::Range<usize> {
        HEADER..self.data_start as usize
    }

    /// Whether the last section has the size its record count gives: the
    /// relation that shows the table keeps its plain sizes.
    pub fn last_section_fits(&self) -> bool {
        let records = u64::from(self.count) * (8 + u64::from(self.extra));
        u64::from(self.data_start - self.last_section) == records.next_multiple_of(16)
    }
}

/// How plain a run of bytes looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plainness {
    /// Shannon entropy in bits per byte (8 is noise).
    pub entropy: f64,
    /// 16-byte blocks (at multiples of 16) that occur more than once.
    pub repeated_blocks: usize,
    /// Runs of 8 or more printable ASCII bytes.
    pub text_runs: usize,
}

impl Plainness {
    pub fn of(bytes: &[u8]) -> Plainness {
        let mut counts = [0usize; 256];
        for &b in bytes {
            counts[usize::from(b)] += 1;
        }
        let total = bytes.len().max(1) as f64;
        let entropy = counts
            .iter()
            .filter(|&&n| n > 0)
            .map(|&n| {
                let p = n as f64 / total;
                -p * p.log2()
            })
            .sum();
        let mut blocks: Vec<&[u8]> = bytes.chunks_exact(16).collect();
        blocks.sort_unstable();
        let repeated_blocks = blocks.windows(2).filter(|w| w[0] == w[1]).count();
        let text_runs = bytes
            .split(|b| !(b.is_ascii_graphic() || *b == b' '))
            .filter(|run| run.len() >= 8)
            .count();
        Plainness {
            entropy,
            repeated_blocks,
            text_runs,
        }
    }

    /// Noise for its length: nothing a table of names and offsets would
    /// show. A short run cannot reach 8 bits, so the bar follows the length;
    /// noise holds a run of printable bytes about once in 2,500 bytes, a
    /// table of names one per name.
    pub fn is_noise(&self, len: usize) -> bool {
        let reachable = (len.max(2) as f64).log2().min(8.0);
        self.entropy > reachable - 1.0
            && self.repeated_blocks == 0
            && self.text_runs <= 1 + len / 1000
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(data_start: u32, last_section: u32, count: u32, extra: u8) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&data_start.to_le_bytes());
        out.extend_from_slice(&last_section.to_le_bytes());
        out.extend_from_slice(&0x90u32.to_le_bytes());
        out.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        out.extend_from_slice(&0x47a00u32.to_le_bytes());
        out.extend_from_slice(&0x150u32.to_le_bytes());
        out.extend_from_slice(&[5, 0, 1, 0]);
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&0xAABB_CCDDu32.to_le_bytes());
        out.extend_from_slice(&[extra, 0x0f, 0x09, 0]);
        out.resize(HEADER, 0);
        out
    }

    #[test]
    fn header_fields_and_the_last_section_relation() {
        // 4 records of 9 bytes: 36, rounded up to 48.
        let h = Header::parse(&header(0x340, 0x310, 4, 1)).unwrap();
        assert_eq!((h.data_start, h.last_section, h.count), (0x340, 0x310, 4));
        assert_eq!((h.flags, h.extra, h.scheme), (5, 1, 0xAABB_CCDD));
        assert_eq!(h.id, 0x1122_3344_5566_7788);
        assert_eq!(h.table(), 0x40..0x340);
        assert!(h.last_section_fits());
        // 265 records of 10 bytes: 2650, rounded up to 2656.
        assert!(
            Header::parse(&header(0x4660, 0x3c00, 265, 2))
                .unwrap()
                .last_section_fits()
        );
        assert!(
            !Header::parse(&header(0x4660, 0x3c00, 265, 1))
                .unwrap()
                .last_section_fits()
        );
    }

    #[test]
    fn bad_headers_are_refused() {
        assert_eq!(Header::parse(b"RPF9aaaa"), Err(Error::Magic));
        assert_eq!(
            Header::parse(&header(0x340, 0x310, 4, 1)[..0x30]),
            Err(Error::Truncated)
        );
        assert_eq!(
            Header::parse(&header(0x300, 0x310, 4, 1)),
            Err(Error::Order)
        );
        assert_eq!(Header::parse(&header(0x340, 0x20, 4, 1)), Err(Error::Order));
    }

    #[test]
    fn noise_and_structure_are_told_apart() {
        // A fixed pseudo-random sequence stands in for cipher output.
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 32) as u8
            })
            .collect();
        let p = Plainness::of(&noise);
        assert!(p.entropy > 7.9, "{}", p.entropy);
        assert!(p.is_noise(noise.len()));
        assert!(Plainness::of(&noise[..160]).is_noise(160));

        // A table as an archive would hold it plain: names and small numbers.
        let mut table = Vec::new();
        for i in 0..128u32 {
            table.extend_from_slice(&i.to_le_bytes());
            table.extend_from_slice(&[0; 12]);
            table.extend_from_slice(format!("textures/file_{i:04}.bin\0").as_bytes());
        }
        let p = Plainness::of(&table);
        assert!(p.entropy < 6.0);
        assert!(p.text_runs >= 128);
        assert!(!p.is_noise(table.len()));
        assert_eq!(Plainness::of(&[]).entropy, 0.0);
    }
}

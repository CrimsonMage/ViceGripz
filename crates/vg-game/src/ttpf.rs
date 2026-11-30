//! `RDS5` (`.ttpf`): the engine's streamed texture database. One file is a
//! paged address space cut into chunks, each packed on its own; the first
//! chunk is the directory (`ETPF`), the rest is texture memory in the
//! console's tiled layout, ready to be read into place level by level.
//!
//! ```text
//! +0x00 "RDS5"  u32 chunk count (the last one only marks the end)
//! +0x08 u40 unpacked size of the whole address space, u16 0, u8 0x16
//! +0x10 chunks  8 B each:
//!   u32 a  bits 0-25 file offset / 256, 26-28 BC number (BCPack stream),
//!          29 zlib stream, 30-31 low bits of the address page
//!   u32 b  bits 0-19 address page >> 2, 20-31 unused bytes at the end of
//!          the chunk's span in the file
//! ```
//!
//! A chunk's span in the file and in the address space ends where the next
//! chunk starts; pages are 4 KiB. With neither codec bit a chunk is stored
//! as is. Chunk 0, stored, at address 0:
//!
//! ```text
//! +0x00 "ETPF"  u32 version (0x27a), u32 texture count, u32 (16 B per
//!               texture and a part whose meaning is not known)
//! +0x10 records 16 B each (u64 x, u64 y), in address order:
//!   x  bits 0-13 width - 1, 14-27 height - 1, 28-31 mips kept together
//!      (the "base"), 32-34 mips streamed one by one above it, 35-41 DXGI
//!      format, 42-52 depth or array size - 1, 53-55 shape (1 2D, 2 cube,
//!      3 3D, 5 2D array), 56-63 not decoded
//!   y  bits 0-20 first address page, 21-63 not decoded (from bit 21, up to
//!      four 5-bit size codes of the parts: 1-8 are pages, larger codes a
//!      table)
//! then  u64 per texture, ascending: its id (a hash of its name; the file
//!       holds no names), then data not decoded (24 B per texture and the
//!       part counted in the header; high entropy)
//! ```
//!
//! A texture's memory is one console texture with all its mips (smallest
//! first, mip 0 last: `vg_formats::texture`), so a streamed mip is a
//! run of whole chunks at the end.

pub const MAGIC: &[u8; 4] = b"RDS5";
pub const DIRECTORY_MAGIC: &[u8; 4] = b"ETPF";
/// The directory version this reader was written against.
pub const DIRECTORY_VERSION: u32 = 0x27a;
pub const PAGE: u64 = 4096;
const FILE_UNIT: u64 = 256;
const HEADER: usize = 16;
const CHUNK_ENTRY: usize = 8;
const DIRECTORY_HEADER: usize = 16;
const RECORD: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Not an `RDS5` file, or a directory without its magic.
    Magic,
    /// The data ends before the structure it announces.
    Truncated,
    /// Offsets or addresses that do not ascend, or lie outside the file.
    Order,
    /// A directory version this reader does not know.
    Version(u32),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Magic => f.write_str("not an RDS5 file"),
            Error::Truncated => f.write_str("the file ends early"),
            Error::Order => f.write_str("chunk table out of order"),
            Error::Version(v) => write!(f, "unknown directory version {v:#x}"),
        }
    }
}

impl std::error::Error for Error {}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(bytes.try_into().ok()?))
}

/// How a chunk is packed in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Codec {
    Stored,
    /// A zlib stream (RFC 1950).
    Zlib,
    /// A BCPack stream of this BC format number.
    BcPack(u8),
    /// Both bits set; not seen, not decoded.
    Both(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk {
    /// Where its bytes start in the file.
    pub offset: u64,
    /// Bytes in the file, without the unused ones at the end.
    pub packed: u64,
    /// Where it lies in the address space.
    pub address: u64,
    /// Bytes in the address space (whole pages; the data may be shorter).
    pub size: u64,
    pub codec: Codec,
}

/// Bytes of header and chunk table at the start of a file, from its first
/// 16 bytes: what [`Container::parse`] needs.
pub fn table_len(start: &[u8]) -> Result<usize, Error> {
    if start.get(..4) != Some(MAGIC) {
        return Err(Error::Magic);
    }
    let count = u32_at(start, 4).ok_or(Error::Truncated)? as usize;
    count
        .checked_mul(CHUNK_ENTRY)
        .and_then(|n| n.checked_add(HEADER))
        .ok_or(Error::Truncated)
}

/// The header and chunk table of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    /// Size of the address space in bytes.
    pub unpacked: u64,
    /// The header's last byte (0x16 in every file seen).
    pub tag: u8,
    /// Without the end marker.
    pub chunks: Vec<Chunk>,
}

struct RawChunk {
    offset: u64,
    page: u64,
    unused: u64,
    codec: Codec,
}

fn raw_chunk(a: u32, b: u32) -> RawChunk {
    let bc = ((a >> 26) & 7) as u8;
    let codec = match (a >> 29 & 1 != 0, bc) {
        (false, 0) => Codec::Stored,
        (true, 0) => Codec::Zlib,
        (false, bc) => Codec::BcPack(bc),
        (true, bc) => Codec::Both(bc),
    };
    RawChunk {
        offset: u64::from(a & 0x03ff_ffff) * FILE_UNIT,
        page: u64::from(b & 0xf_ffff) << 2 | u64::from(a >> 30),
        unused: u64::from(b >> 20),
        codec,
    }
}

impl Container {
    /// From the first [`table_len`] bytes of a file.
    pub fn parse(data: &[u8]) -> Result<Container, Error> {
        let len = table_len(data)?;
        let table = data.get(HEADER..len).ok_or(Error::Truncated)?;
        let unpacked = u64_at(data, 8).ok_or(Error::Truncated)?;
        let raw: Vec<RawChunk> = table
            .chunks_exact(CHUNK_ENTRY)
            .filter_map(|e| Some(raw_chunk(u32_at(e, 0)?, u32_at(e, 4)?)))
            .collect();
        let mut chunks = Vec::with_capacity(raw.len().saturating_sub(1));
        for pair in raw.windows(2) {
            let (this, next) = (&pair[0], &pair[1]);
            if next.offset < this.offset || next.page < this.page {
                return Err(Error::Order);
            }
            let span = next.offset - this.offset;
            chunks.push(Chunk {
                offset: this.offset,
                packed: span.checked_sub(this.unused).ok_or(Error::Order)?,
                address: this.page * PAGE,
                size: (next.page - this.page) * PAGE,
                codec: this.codec,
            });
        }
        Ok(Container {
            unpacked: unpacked & 0xff_ffff_ffff,
            tag: (unpacked >> 56) as u8,
            chunks,
        })
    }

    /// The chunks that hold addresses `start..end`, in order.
    pub fn covering(&self, start: u64, end: u64) -> &[Chunk] {
        let first = self.chunks.partition_point(|c| c.address + c.size <= start);
        let last = self.chunks.partition_point(|c| c.address < end);
        self.chunks.get(first..last).unwrap_or(&[])
    }
}

/// What a texture is, by the record's shape field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Shape {
    Flat,
    Cube,
    Volume,
    Array,
    /// A value not seen.
    Other(u8),
}

/// One texture of a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// A hash of the texture's name; the file holds no names.
    pub id: u64,
    pub width: u32,
    pub height: u32,
    /// Mips kept together at the start of the texture's memory.
    pub base_mips: u32,
    /// Mips above the base, each read on its own.
    pub streamed_mips: u32,
    /// DXGI format number.
    pub format: u32,
    /// Depth of a volume, faces of a cube (6), slices of an array, else 1.
    pub depth: u32,
    pub shape: Shape,
    /// Where its memory starts in the address space.
    pub address: u64,
    /// Bytes up to the next texture (or the end of the address space).
    pub span: u64,
    /// The record's two words as stored, for the bits not decoded.
    pub raw: [u64; 2],
}

impl Entry {
    pub fn mips(&self) -> u32 {
        self.base_mips + self.streamed_mips
    }
}

/// The directory: chunk 0, unpacked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directory {
    pub version: u32,
    pub entries: Vec<Entry>,
    /// Bytes after the ids that this reader does not decode.
    pub undecoded: usize,
}

fn entry(x: u64, y: u64, id: u64) -> Entry {
    let field = |from: u32, bits: u32| ((x >> from) & ((1 << bits) - 1)) as u32;
    let shape = match field(53, 3) {
        1 => Shape::Flat,
        2 => Shape::Cube,
        3 => Shape::Volume,
        5 => Shape::Array,
        other => Shape::Other(other as u8),
    };
    Entry {
        id,
        width: field(0, 14) + 1,
        height: field(14, 14) + 1,
        base_mips: field(28, 4),
        streamed_mips: field(32, 3),
        format: field(35, 7),
        depth: field(42, 11) + 1,
        shape,
        address: (y & 0x1f_ffff) * PAGE,
        span: 0,
        raw: [x, y],
    }
}

impl Directory {
    /// `unpacked` is the size of the file's address space (the last
    /// texture ends there).
    pub fn parse(data: &[u8], unpacked: u64) -> Result<Directory, Error> {
        if data.get(..4) != Some(DIRECTORY_MAGIC) {
            return Err(Error::Magic);
        }
        let version = u32_at(data, 4).ok_or(Error::Truncated)?;
        if version != DIRECTORY_VERSION {
            return Err(Error::Version(version));
        }
        let count = u32_at(data, 8).ok_or(Error::Truncated)? as usize;
        let sized = u32_at(data, 12).ok_or(Error::Truncated)? as usize;
        let ids = count
            .checked_mul(RECORD)
            .and_then(|n| n.checked_add(DIRECTORY_HEADER))
            .ok_or(Error::Truncated)?;
        let end = count.checked_mul(8).and_then(|n| n.checked_add(ids));
        if end.is_none_or(|end| end > data.len()) {
            return Err(Error::Truncated);
        }
        let mut entries: Vec<Entry> = (0..count)
            .filter_map(|i| {
                let at = DIRECTORY_HEADER + i * RECORD;
                Some(entry(
                    u64_at(data, at)?,
                    u64_at(data, at + 8)?,
                    u64_at(data, ids + i * 8)?,
                ))
            })
            .collect();
        let mut end = unpacked;
        for e in entries.iter_mut().rev() {
            e.span = end.checked_sub(e.address).ok_or(Error::Order)?;
            end = e.address;
        }
        Ok(Directory {
            version,
            entries,
            undecoded: count * 24 + sized.saturating_sub(count * RECORD),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A chunk table entry.
    pub(crate) fn chunk_words(offset: u64, page: u64, unused: u32, codec: Codec) -> [u8; 8] {
        let bits = match codec {
            Codec::Stored => 0,
            Codec::Zlib => 8,
            Codec::BcPack(bc) => u32::from(bc),
            Codec::Both(bc) => 8 | u32::from(bc),
        };
        let a = (offset / FILE_UNIT) as u32 | bits << 26 | ((page & 3) as u32) << 30;
        let b = (page >> 2) as u32 | unused << 20;
        let mut out = [0; 8];
        out[..4].copy_from_slice(&a.to_le_bytes());
        out[4..].copy_from_slice(&b.to_le_bytes());
        out
    }

    /// A header and table for chunks given as (offset, page, unused, codec);
    /// the last one is the end marker.
    pub(crate) fn table(unpacked: u64, chunks: &[(u64, u64, u32, Codec)]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
        out.extend_from_slice(&(unpacked | 0x16 << 56).to_le_bytes());
        for &(offset, page, unused, codec) in chunks {
            out.extend_from_slice(&chunk_words(offset, page, unused, codec));
        }
        out
    }

    /// A record's first word.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_x(
        width: u32,
        height: u32,
        base: u32,
        streamed: u32,
        format: u32,
        depth: u32,
        shape: u32,
    ) -> u64 {
        u64::from(width - 1)
            | u64::from(height - 1) << 14
            | u64::from(base) << 28
            | u64::from(streamed) << 32
            | u64::from(format) << 35
            | u64::from(depth - 1) << 42
            | u64::from(shape) << 53
    }

    /// A directory of records given as (x, first page, id).
    pub(crate) fn directory(records: &[(u64, u64, u64)]) -> Vec<u8> {
        let mut out = DIRECTORY_MAGIC.to_vec();
        out.extend_from_slice(&DIRECTORY_VERSION.to_le_bytes());
        out.extend_from_slice(&(records.len() as u32).to_le_bytes());
        out.extend_from_slice(&((records.len() * RECORD) as u32).to_le_bytes());
        for &(x, page, _) in records {
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&page.to_le_bytes());
        }
        for &(_, _, id) in records {
            out.extend_from_slice(&id.to_le_bytes());
        }
        out.resize(out.len() + records.len() * 24, 0xA5);
        out
    }

    #[test]
    fn chunk_table_gives_spans_in_file_and_address_space() {
        let bytes = table(
            0x9000,
            &[
                (0x100, 0, 0, Codec::Stored),
                (0x1100, 1, 0x97, Codec::Zlib),
                (0x3300, 5, 3, Codec::BcPack(7)),
                (0x4000, 9, 0, Codec::Stored),
            ],
        );
        assert_eq!(table_len(&bytes[..16]), Ok(bytes.len()));
        let c = Container::parse(&bytes).unwrap();
        assert_eq!((c.unpacked, c.tag), (0x9000, 0x16));
        assert_eq!(c.chunks.len(), 3);
        assert_eq!(
            c.chunks[1],
            Chunk {
                offset: 0x1100,
                packed: 0x2200 - 0x97,
                address: 0x1000,
                size: 0x4000,
                codec: Codec::Zlib,
            }
        );
        assert_eq!(c.chunks[2].codec, Codec::BcPack(7));
        assert_eq!(c.chunks[2].packed, 0xd00 - 3);
        // Addresses 0x4800..0x5800 lie in chunks 1 and 2.
        let hit = c.covering(0x4800, 0x5800);
        assert_eq!(hit.len(), 2);
        assert_eq!(hit[0].address, 0x1000);
        assert_eq!(c.covering(0x5000, 0x5000).len(), 0);
        assert_eq!(c.covering(0x9000, 0xa000).len(), 0);
    }

    #[test]
    fn bad_tables_are_refused() {
        assert_eq!(table_len(b"RDS4\0\0\0\0"), Err(Error::Magic));
        let good = table(
            0x2000,
            &[(0x100, 0, 0, Codec::Stored), (0x200, 2, 0, Codec::Stored)],
        );
        assert_eq!(
            Container::parse(&good[..good.len() - 1]),
            Err(Error::Truncated)
        );
        let backwards = table(
            0x2000,
            &[(0x200, 0, 0, Codec::Stored), (0x100, 2, 0, Codec::Stored)],
        );
        assert_eq!(Container::parse(&backwards), Err(Error::Order));
        // More unused bytes than the span holds.
        let unused = table(
            0x2000,
            &[
                (0x100, 0, 0x200, Codec::Stored),
                (0x200, 2, 0, Codec::Stored),
            ],
        );
        assert_eq!(Container::parse(&unused), Err(Error::Order));
    }

    #[test]
    fn directory_records_decode_their_fields() {
        let bytes = directory(&[
            (record_x(1024, 512, 6, 3, 98, 1, 1), 1, 0x1111),
            (record_x(64, 64, 7, 0, 71, 6, 2), 0x40, 0x2222),
            (record_x(32, 64, 1, 0, 10, 32, 3), 0x46, 0x3333),
        ]);
        let d = Directory::parse(&bytes, 0xc6 * PAGE).unwrap();
        assert_eq!(d.entries.len(), 3);
        let e = d.entries[0];
        assert_eq!((e.width, e.height, e.format), (1024, 512, 98));
        assert_eq!((e.base_mips, e.streamed_mips, e.mips()), (6, 3, 9));
        assert_eq!((e.shape, e.depth, e.id), (Shape::Flat, 1, 0x1111));
        assert_eq!((e.address, e.span), (PAGE, 0x3f * PAGE));
        assert_eq!((d.entries[1].shape, d.entries[1].depth), (Shape::Cube, 6));
        assert_eq!(d.entries[2].shape, Shape::Volume);
        assert_eq!(d.entries[2].span, 0x80 * PAGE);
        assert_eq!(d.undecoded, 3 * 24);
    }

    #[test]
    fn bad_directories_are_refused() {
        let bytes = directory(&[(record_x(4, 4, 1, 0, 28, 1, 1), 1, 7)]);
        assert_eq!(Directory::parse(b"ETPG", 0), Err(Error::Magic));
        assert_eq!(
            Directory::parse(&bytes[..30], 0x2000),
            Err(Error::Truncated)
        );
        let mut newer = bytes.clone();
        newer[4] = 0x7b;
        assert_eq!(Directory::parse(&newer, 0x2000), Err(Error::Version(0x27b)));
        // The address space ends before the texture starts.
        assert_eq!(Directory::parse(&bytes, 0), Err(Error::Order));
    }
}

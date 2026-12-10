//! `ADAT`: the engine's audio banks, stored plain in its archives. A bank
//! is a header that lists streams and, per stream, tagged pieces of the
//! bank (its format, its data, tables for seeking and loudness).
//!
//! ```text
//! +0x00 "ADAT"  u32 flags, u32 stream count n, u32 header size
//! +0x10 tables the flags call for: bit 22: 4 B; bit 16: n u16; bit 21:
//!       n + 1 u32 (not decoded)
//! then  n u32: bits 0-28 stream id (a hash), bits 29-31 its tag count
//! then  the tags of every stream in order, 8 B each: bits 0-27 offset in
//!       the bank, 28-55 size, 56-63 type
//! ```
//!
//! Tag types read here: 0x55 the stream's data, 0x76 its format (32 B:
//! +0 u32 samples, +8 u16 rate, +28 u8 codec, +29 u8 channels). 0x48 marks
//! a stream of several interleaved channels (not decoded). A spoken line
//! carries its face clip in tag 0x5C ([`FaceClipImage`]) and a loudness
//! envelope in tag 0xB2 ([`loudness`]); 0xBD holds two 16-byte markers
//! (not decoded). Codec 11 is
//! Opus: the data is 2048-byte blocks, each a row of packets with a u16
//! length before each, a zero length ending the block; packets decode at
//! 48 kHz whatever the format's rate says, and the sample count is in
//! those 48 kHz samples, all channels counted. A few streams are plain
//! samples (codec 0: 16-bit, codec 2: 32-bit float) or XMA2 packets
//! (codec 5).

pub const MAGIC: &[u8; 4] = b"ADAT";
pub const HEADER: usize = 16;
pub const TAG_DATA: u8 = 0x55;
pub const TAG_FORMAT: u8 = 0x76;
pub const TAG_INTERLEAVED: u8 = 0x48;
/// A spoken line's face clip: a memory image (`RSC8`).
pub const TAG_FACE_CLIP: u8 = 0x5C;
/// A loudness envelope: (sample, decibels) pairs.
pub const TAG_LOUDNESS: u8 = 0xB2;
/// Two 16-byte markers (a hash and a number each; not decoded).
pub const TAG_MARKERS: u8 = 0xBD;
pub const CODEC_OPUS: u8 = 11;
/// 16-bit samples as they are.
pub const CODEC_PCM16: u8 = 0;
/// 32-bit float samples as they are.
pub const CODEC_FLOAT: u8 = 2;
/// XMA2: whole 2048-byte packets.
pub const CODEC_XMA: u8 = 5;
/// Bytes of an Opus data block.
pub const OPUS_BLOCK: usize = 2048;
/// Banks hold up to some thousand streams; more is not believed.
const MAX_STREAMS: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Magic,
    Truncated,
    /// The tables do not end where the header says.
    Size,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Error::Magic => "not an ADAT bank",
            Error::Truncated => "the bank's header ends early",
            Error::Size => "the bank's tables do not fill its header",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tag {
    pub kind: u8,
    /// From the start of the bank.
    pub offset: u32,
    pub size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub id: u32,
    pub tags: Vec<Tag>,
}

impl Stream {
    pub fn tag(&self, kind: u8) -> Option<Tag> {
        self.tags.iter().copied().find(|t| t.kind == kind)
    }
}

/// A stream's format tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Samples, every channel counted.
    pub samples: u32,
    pub rate: u16,
    pub codec: u8,
    pub channels: u8,
}

impl Format {
    pub fn parse(tag: &[u8]) -> Option<Format> {
        Some(Format {
            samples: u32_at(tag, 0)?,
            rate: u32_at(tag, 8)? as u16,
            codec: *tag.get(28)?,
            channels: *tag.get(29)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bank {
    pub flags: u32,
    pub header_bytes: u32,
    pub streams: Vec<Stream>,
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// Bytes of a bank's header, from its first 16 bytes: what [`Bank::parse`]
/// needs.
pub fn header_len(start: &[u8]) -> Result<usize, Error> {
    if start.get(..4) != Some(MAGIC) {
        return Err(Error::Magic);
    }
    let count = u32_at(start, 8).ok_or(Error::Truncated)? as usize;
    let size = u32_at(start, 12).ok_or(Error::Truncated)? as usize;
    // At least the stream table.
    if count > MAX_STREAMS || size < HEADER + 4 * count {
        return Err(Error::Size);
    }
    Ok(size)
}

impl Bank {
    /// From the first [`header_len`] bytes of a bank.
    pub fn parse(data: &[u8]) -> Result<Bank, Error> {
        let size = header_len(data)?;
        let header = data.get(..size).ok_or(Error::Truncated)?;
        let flags = u32_at(header, 4).ok_or(Error::Truncated)?;
        let count = u32_at(header, 8).ok_or(Error::Truncated)? as usize;
        let mut at = HEADER;
        if flags & 1 << 22 != 0 {
            at += 4;
        }
        if flags & 1 << 16 != 0 {
            at += 2 * count;
        }
        if flags & 1 << 21 != 0 {
            at += 4 * (count + 1);
        }
        let table = header.get(at..at + 4 * count).ok_or(Error::Size)?;
        let mut tags = header[at + 4 * count..].chunks_exact(8);
        let mut streams = Vec::with_capacity(count);
        for word in table.chunks_exact(4) {
            let word = u32_at(word, 0).ok_or(Error::Truncated)?;
            let mut stream = Stream {
                id: word & 0x1fff_ffff,
                tags: Vec::with_capacity((word >> 29) as usize),
            };
            for _ in 0..word >> 29 {
                let tag = tags.next().ok_or(Error::Size)?;
                let tag = u64::from_le_bytes(tag.try_into().map_err(|_| Error::Size)?);
                stream.tags.push(Tag {
                    kind: (tag >> 56) as u8,
                    offset: (tag & 0x0fff_ffff) as u32,
                    size: (tag >> 28 & 0x0fff_ffff) as u32,
                });
            }
            streams.push(stream);
        }
        if tags.next().is_some() || !tags.remainder().is_empty() {
            return Err(Error::Size);
        }
        Ok(Bank {
            flags,
            header_bytes: size as u32,
            streams,
        })
    }

    /// Bytes from the start of the bank to the end of its last piece.
    pub fn extent(&self) -> u64 {
        self.streams
            .iter()
            .flat_map(|s| &s.tags)
            .map(|t| u64::from(t.offset) + u64::from(t.size))
            .fold(u64::from(self.header_bytes), u64::max)
    }
}

/// The packets of an Opus data tag, in order.
pub fn opus_packets(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.chunks(OPUS_BLOCK).flat_map(|block| {
        let mut at = 0;
        std::iter::from_fn(move || {
            let len = usize::from(u16::from_le_bytes([*block.get(at)?, *block.get(at + 1)?]));
            let packet = block.get(at + 2..at + 2 + len).filter(|p| !p.is_empty())?;
            at += 2 + len;
            Some(packet)
        })
    })
}

/// The layout tag (0x48) of an interleaved stream: several channels, each
/// a stream of its own (listed in the bank without tags of their own),
/// whose data shares the interleaved stream's data tag.
///
/// ```text
/// +0x00 u32 (2), u32 bytes per section, u32 channel count
/// +0x0c per channel stream 16 B: u32 its id, u32 samples (every channel
///       counted), u16 (not decoded), u16 rate, u8 codec, u8 channels
///       (1 or 2), u16 ffff
/// ```
///
/// The data is sections of that many bytes (the last one shorter). A
/// section starts with a header: per channel 24 B (u32 ffffffff, u32 its
/// 2 KiB blocks in the section, u32 samples to drop at the section's start,
/// u32 samples in the section with those (both counting every channel of
/// the channel stream), u64 0), then every channel's
/// table of its blocks' first samples (u32 each), padded to whole 2 KiB
/// blocks. Then each channel's blocks follow, channel by channel, in the
/// same packet blocks as a plain Opus stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// Bytes of a section of the data.
    pub section_bytes: usize,
    pub channels: Vec<ChannelFormat>,
}

/// One channel of an interleaved stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelFormat {
    /// The id of the channel's own stream in the bank.
    pub id: u32,
    pub samples: u32,
    pub rate: u16,
    pub codec: u8,
    pub channels: u8,
}

/// One channel's share of one section of an interleaved stream's data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPart {
    /// Its packet blocks, as a byte range of the data.
    pub bytes: std::ops::Range<usize>,
    /// Samples decoded at its start that belong to the section before: a
    /// lead-in for a decoder that starts here.
    pub skip: u32,
    /// Samples it declares, the skipped ones included. A section may hold
    /// fewer; the next one then opens with the rest, under its skip.
    pub samples: u32,
}

/// Bytes of a section header's entry for one channel.
const SECTION_ENTRY: usize = 24;
/// Most channels an interleaved stream is believed to have.
const MAX_CHANNELS: usize = 64;

impl Layout {
    /// The layout in a layout tag's bytes.
    pub fn parse(tag: &[u8]) -> Option<Layout> {
        let section_bytes = u32_at(tag, 4)? as usize;
        let count = u32_at(tag, 8)? as usize;
        if count == 0
            || count > MAX_CHANNELS
            || section_bytes < OPUS_BLOCK
            || !section_bytes.is_multiple_of(OPUS_BLOCK)
        {
            return None;
        }
        let channels = (0..count)
            .map(|k| {
                let entry = tag.get(12 + 16 * k..28 + 16 * k)?;
                Some(ChannelFormat {
                    id: u32_at(entry, 0)? & 0x1fff_ffff,
                    samples: u32_at(entry, 4)?,
                    rate: u16::from_le_bytes([entry[10], entry[11]]),
                    codec: entry[12],
                    channels: entry[13],
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Layout {
            section_bytes,
            channels,
        })
    }

    /// Each channel's parts, section by section, of the stream data
    /// `data`; `None` if a section header does not read.
    pub fn parts(&self, data: &[u8]) -> Option<Vec<Vec<ChannelPart>>> {
        let mut out = vec![Vec::new(); self.channels.len()];
        for start in (0..data.len()).step_by(self.section_bytes) {
            let section = &data[start..data.len().min(start + self.section_bytes)];
            for (channel, part) in self.section(section)?.into_iter().enumerate() {
                out[channel].push(ChannelPart {
                    bytes: start + part.bytes.start..start + part.bytes.end,
                    ..part
                });
            }
        }
        Some(out)
    }

    /// The parts of one section, its byte ranges from the section's start.
    fn section(&self, section: &[u8]) -> Option<Vec<ChannelPart>> {
        let count = self.channels.len();
        let mut entries = Vec::with_capacity(count);
        for k in 0..count {
            let at = SECTION_ENTRY * k;
            if u32_at(section, at)? != u32::MAX {
                return None;
            }
            entries.push((
                u32_at(section, at + 4)? as usize,
                u32_at(section, at + 8)?,
                u32_at(section, at + 12)?,
            ));
        }
        let blocks: usize = entries.iter().map(|e| e.0).sum();
        let header = (SECTION_ENTRY * count + 4 * blocks).div_ceil(OPUS_BLOCK) * OPUS_BLOCK;
        let mut at = header;
        let mut parts = Vec::with_capacity(count);
        for (blocks, skip, samples) in entries {
            let end = at + blocks * OPUS_BLOCK;
            if end > section.len() {
                return None;
            }
            parts.push(ChannelPart {
                bytes: at..end,
                skip,
                samples,
            });
            at = end;
        }
        Some(parts)
    }
}

/// The face clip tag (0x5C) begins with this.
pub const FACE_CLIP_MAGIC: &[u8; 4] = b"RSC8";
/// Where the face clip tag's version word is (0x1F41 in every stream
/// surveyed).
const FACE_CLIP_VERSION_AT: usize = 0x04;
/// Where its size word is: the bytes after that word (the image and the
/// word before it).
const FACE_CLIP_SIZE_AT: usize = 0x08;
/// Where its count word is (1 in every stream surveyed: one segment,
/// inferred).
const FACE_CLIP_COUNT_AT: usize = 0x0C;
/// Where the memory image starts: its system segment, pointers based at
/// 0x5000_0000.
pub const FACE_CLIP_IMAGE_AT: usize = 0x10;

/// A face clip tag (0x5C): an `RSC8` header and a memory image, the
/// system segment of a clip dictionary of one clip named for the line.
///
/// ```text
/// +0x00 "RSC8"  u32 version (0x1F41)  u32 bytes after this word
/// +0x0c u32 1 (segments, inferred)
/// +0x10 the image: a clip dictionary's system segment
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaceClipImage<'a> {
    /// The header's words as stored.
    pub version: u32,
    pub size: u32,
    pub count: u32,
    /// The system segment (offset 0 is pointer 0x5000_0000).
    pub image: &'a [u8],
}

impl<'a> FaceClipImage<'a> {
    /// The header and image of a face clip tag's bytes; `None` if the
    /// magic is not there or the size word runs past the tag.
    pub fn parse(tag: &'a [u8]) -> Option<FaceClipImage<'a>> {
        if tag.get(..4)? != FACE_CLIP_MAGIC {
            return None;
        }
        let size = u32_at(tag, FACE_CLIP_SIZE_AT)?;
        let end = (FACE_CLIP_SIZE_AT + 4).checked_add(size as usize)?;
        Some(FaceClipImage {
            version: u32_at(tag, FACE_CLIP_VERSION_AT)?,
            size,
            count: u32_at(tag, FACE_CLIP_COUNT_AT)?,
            image: tag.get(FACE_CLIP_IMAGE_AT..end)?,
        })
    }
}

/// A point of a loudness envelope (tag 0xB2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessPoint {
    /// Where it is in the stream, in samples (every 4,800 in the streams
    /// surveyed: a tenth of a second at 48 kHz).
    pub sample: u32,
    /// The loudness there, in decibels (inferred from the values: -60 to
    /// 0).
    pub decibels: f32,
}

/// Bytes of one loudness point: u32 sample, f32 decibels.
const LOUDNESS_POINT: usize = 8;

/// The points of a loudness tag's bytes, in order.
pub fn loudness(tag: &[u8]) -> Vec<LoudnessPoint> {
    tag.chunks_exact(LOUDNESS_POINT)
        .filter_map(|p| {
            Some(LoudnessPoint {
                sample: u32_at(p, 0)?,
                decibels: f32::from_bits(u32_at(p, 4)?),
            })
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A bank's header for streams given as (id, tags as (kind, offset,
    /// size)), with the tables `flags` call for.
    pub(crate) fn header(flags: u32, streams: &[(u32, Vec<(u8, u32, u32)>)]) -> Vec<u8> {
        let n = streams.len();
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&(n as u32).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        if flags & 1 << 22 != 0 {
            out.extend_from_slice(&[0xAA; 4]);
        }
        if flags & 1 << 16 != 0 {
            out.resize(out.len() + 2 * n, 0xBB);
        }
        if flags & 1 << 21 != 0 {
            out.resize(out.len() + 4 * (n + 1), 0xCC);
        }
        for (id, tags) in streams {
            out.extend_from_slice(&(id | (tags.len() as u32) << 29).to_le_bytes());
        }
        for &(kind, offset, size) in streams.iter().flat_map(|(_, tags)| tags) {
            let tag = u64::from(kind) << 56 | u64::from(size) << 28 | u64::from(offset);
            out.extend_from_slice(&tag.to_le_bytes());
        }
        let size = out.len() as u32;
        out[12..16].copy_from_slice(&size.to_le_bytes());
        out
    }

    #[test]
    fn a_bank_lists_its_streams_and_tags() {
        for flags in [0xff02_0001u32, 0xff21_0001, 0xff61_0001] {
            let bytes = header(
                flags,
                &[
                    (
                        0x0123_4567,
                        vec![
                            (0x36, 0x300, 0x1a),
                            (TAG_DATA, 0x4a80, 0x1800),
                            (TAG_FORMAT, 0x228, 0x20),
                        ],
                    ),
                    (0x1fff_fff0, vec![]),
                    (7, vec![(TAG_DATA, 0x8000, 0x800)]),
                ],
            );
            assert_eq!(header_len(&bytes[..16]), Ok(bytes.len()));
            let bank = Bank::parse(&bytes).unwrap();
            assert_eq!(bank.flags, flags);
            assert_eq!(bank.streams.len(), 3);
            assert_eq!(bank.streams[0].id, 0x0123_4567);
            assert_eq!(
                bank.streams[0].tag(TAG_DATA),
                Some(Tag {
                    kind: TAG_DATA,
                    offset: 0x4a80,
                    size: 0x1800
                })
            );
            assert_eq!(bank.streams[1].tag(TAG_FORMAT), None);
            assert_eq!(bank.streams[2].id, 7);
            assert_eq!(bank.extent(), 0x8800);
        }
    }

    #[test]
    fn bad_banks_are_refused() {
        let good = header(0xff02_0001, &[(1, vec![(TAG_DATA, 0x100, 0x10)])]);
        assert_eq!(header_len(b"ADAX0000000000000000"), Err(Error::Magic));
        assert_eq!(Bank::parse(&good[..good.len() - 1]), Err(Error::Truncated));
        // A header size that leaves half a tag.
        let mut odd = good.clone();
        odd.extend_from_slice(&[0; 4]);
        let size = odd.len() as u32;
        odd[12..16].copy_from_slice(&size.to_le_bytes());
        assert_eq!(Bank::parse(&odd), Err(Error::Size));
        // More tags counted than the header holds.
        let mut more = good.clone();
        more[16 + 3] |= 0x40;
        assert_eq!(Bank::parse(&more), Err(Error::Size));
        // A stream count the header cannot hold.
        let mut many = good;
        many[8..12].copy_from_slice(&0x0010_0001u32.to_le_bytes());
        assert_eq!(header_len(&many), Err(Error::Size));
    }

    #[test]
    fn format_and_packets_are_read() {
        let mut tag = vec![0u8; 32];
        tag[..4].copy_from_slice(&60741u32.to_le_bytes());
        tag[8..10].copy_from_slice(&32000u16.to_le_bytes());
        tag[28] = CODEC_OPUS;
        tag[29] = 2;
        let f = Format::parse(&tag).unwrap();
        assert_eq!(
            (f.samples, f.rate, f.codec, f.channels),
            (60741, 32000, 11, 2)
        );
        assert_eq!(Format::parse(&tag[..29]), None);

        // Two packets and padding in the first block, one in the second.
        let mut data = vec![3, 0, 1, 2, 3, 2, 0, 9, 9];
        data.resize(OPUS_BLOCK, 0);
        data.extend_from_slice(&[1, 0, 7]);
        let packets: Vec<&[u8]> = opus_packets(&data).collect();
        assert_eq!(packets, [&[1u8, 2, 3][..], &[9, 9], &[7]]);
        // A length that runs past the block ends it.
        assert_eq!(opus_packets(&[5, 0, 1]).count(), 0);
    }

    #[test]
    fn an_interleaved_layout_splits_its_sections_by_channel() {
        let mut tag = Vec::new();
        for word in [2u32, 4 * OPUS_BLOCK as u32, 2] {
            tag.extend_from_slice(&word.to_le_bytes());
        }
        for id in [0x11u32, 0x22] {
            tag.extend_from_slice(&id.to_le_bytes());
            tag.extend_from_slice(&5000u32.to_le_bytes());
            tag.extend_from_slice(&[0, 0, 0x80, 0xbb, CODEC_OPUS, 1, 0xff, 0xff]);
        }
        let layout = Layout::parse(&tag).unwrap();
        assert_eq!(layout.section_bytes, 4 * OPUS_BLOCK);
        assert_eq!(
            (layout.channels[1].id, layout.channels[1].rate),
            (0x22, 48_000)
        );
        // Two sections: 1 + 2 blocks for channel 0 + 1 for channel 1, then
        // a shorter one of 1 + 1 + 1 with 300 samples to drop on channel 1.
        let section = |blocks: [u32; 2], skips: [u32; 2]| {
            let mut out = Vec::new();
            for k in 0..2 {
                for word in [u32::MAX, blocks[k], skips[k], 1000, 0, 0] {
                    out.extend_from_slice(&word.to_le_bytes());
                }
            }
            out.resize(OPUS_BLOCK * (1 + (blocks[0] + blocks[1]) as usize), 0);
            out
        };
        let mut data = section([2, 1], [0, 0]);
        data.extend(section([1, 1], [0, 300]));
        let parts = layout.parts(&data).unwrap();
        let block = |n: usize| n * OPUS_BLOCK;
        assert_eq!(parts[0][0].bytes, block(1)..block(3));
        assert_eq!(parts[1][0].bytes, block(3)..block(4));
        assert_eq!(parts[0][1].bytes, block(5)..block(6));
        assert_eq!(
            (parts[1][1].bytes.clone(), parts[1][1].skip),
            (block(6)..block(7), 300)
        );
        // A section header that is not one is refused.
        data[block(4)] = 0;
        assert_eq!(layout.parts(&data), None);
    }

    #[test]
    fn a_face_clip_tag_gives_its_header_and_image() {
        let image = [0u8, 1, 2, 3, 4, 5, 6, 7];
        let mut tag = FACE_CLIP_MAGIC.to_vec();
        for word in [0x1f41u32, image.len() as u32 + 4, 1] {
            tag.extend_from_slice(&word.to_le_bytes());
        }
        tag.extend_from_slice(&image);
        let read = FaceClipImage::parse(&tag).unwrap();
        assert_eq!((read.version, read.size, read.count), (0x1f41, 12, 1));
        assert_eq!(read.image, &image);
        // A size past the tag, and a wrong magic, are refused.
        assert_eq!(FaceClipImage::parse(&tag[..tag.len() - 1]), None);
        tag[0] = b'X';
        assert_eq!(FaceClipImage::parse(&tag), None);
    }

    #[test]
    fn a_loudness_tag_gives_its_points() {
        let mut tag = Vec::new();
        for (sample, decibels) in [(0u32, -38.5f32), (4800, -12.25)] {
            tag.extend_from_slice(&sample.to_le_bytes());
            tag.extend_from_slice(&decibels.to_le_bytes());
        }
        tag.push(0);
        let points = loudness(&tag);
        assert_eq!(points.len(), 2);
        assert_eq!(points[1], LoudnessPoint { sample: 4800, decibels: -12.25 });
    }
}

//! Shader records: the compiled shader programs of the title's shader
//! archive, each a deflate-packed shader container behind a name.
//!
//! A shader file starts with the magic [`MAGIC`] and holds one record per
//! program, with other data between them. Every record is found by its
//! marker, so the archive that holds the file needs no readable index. In
//! byte order a record is:
//!
//! | bytes | what |
//! | --- | --- |
//! | 1 | the name's length plus one (for its NUL) |
//! | n | the name, printable ASCII |
//! | 1 | NUL |
//! | 1 | the record's type (meaning not known) |
//! | 4 | the record's size from the marker on |
//! | 4 | the marker, `0x000DDCE7` (the record's offset is here) |
//! | 4 | the record's size again |
//! | 4 | the size of the unpacked container |
//! | size - 12 | a raw deflate stream (no zlib header) of the container |
//!
//! All numbers are little-endian. The size written on both sides of the
//! marker is what tells a record from four bytes that happen to match it;
//! the name is optional (a record without the length and NUL before it has
//! none). The search does not skip a record's stream, so a marker inside
//! one is looked at too.

/// The magic at the start of a shader file.
pub const MAGIC: &[u8; 4] = b"SGD5";

/// The four bytes every record is found by.
const MARKER: [u8; 4] = 0x000D_DCE7u32.to_le_bytes();

/// Bytes from the marker to the packed stream: the marker, the size and
/// the unpacked size.
const HEADER: usize = 12;

/// The largest container a record may say it unpacks to. Shader
/// containers are far smaller; a bigger size is four bytes that only look
/// like a marker.
const MAX_UNPACKED: usize = 64 << 20;

/// Bytes before the marker that are not the name: its NUL, the type byte
/// and the first copy of the size.
const BEFORE_MARKER: usize = 6;

/// One shader record of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record<'a> {
    /// Where the record's marker is in the bytes it was found in.
    pub offset: usize,
    /// The program's name, when one stands before the record.
    pub name: Option<&'a str>,
    /// The record's type byte (meaning not known).
    pub kind: u8,
    /// The deflate stream of the container.
    packed: &'a [u8],
    /// The size of the container once unpacked.
    unpacked: usize,
}

impl Record<'_> {
    /// Bytes of the record's deflate stream.
    pub fn packed_len(&self) -> usize {
        self.packed.len()
    }

    /// Bytes of the shader container the stream unpacks to.
    pub fn unpacked_len(&self) -> usize {
        self.unpacked
    }

    /// The record's shader container, or `None` when the stream is broken
    /// or does not give the size the record says.
    pub fn unpack(&self) -> Option<Vec<u8>> {
        inflate_raw(self.packed, self.unpacked)
    }
}

/// Every record in `file` (any bytes: a whole archive or a part of one),
/// in file order.
pub fn records(file: &[u8]) -> impl Iterator<Item = Record<'_>> {
    memchr::memmem::find_iter(file, &MARKER).filter_map(|at| record_at(file, at))
}

/// A material shader's description in a shader file: its name and the
/// numbers of its vertex and pixel programs. The file holds one per
/// material shader (a material names its shader by the hash of this
/// name), after the records: the name led by its length plus one and
/// ended by a NUL, a u32 not known, a u32 count of vertex programs and
/// their numbers (among all records), a u32 count of pixel programs and
/// their numbers (counted from the first pixel program), then the
/// shader's states and parameters (its blend state is read by
/// [`crate::shader_states`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShaderBlock<'a> {
    /// Where the name's length byte is.
    pub offset: usize,
    pub name: &'a str,
    pub vertex: Vec<u32>,
    pub pixel: Vec<u32>,
    /// Where the bytes after the pixel programs' list start: the
    /// shader's other program lists, then its states.
    pub states: usize,
}

/// Programs a shader lists at most (more is bytes that only look like a
/// description).
const MOST_PROGRAMS: u32 = 500;

/// Every material shader's description in `file`, found by its shape: a
/// name of letters, digits and `_` led by its length, then lists of
/// program numbers under `programs` (the file's records).
pub fn shader_blocks(file: &[u8], programs: u32) -> Vec<ShaderBlock<'_>> {
    let mut out = Vec::new();
    for nul in memchr::memchr_iter(0, file) {
        if let Some(block) = block_ending_at(file, nul, programs) {
            out.push(block);
        }
    }
    out
}

/// The description whose name ends at the NUL at `nul`, if the bytes make
/// one.
fn block_ending_at(file: &[u8], nul: usize, programs: u32) -> Option<ShaderBlock<'_>> {
    let mut start = nul;
    while start > 0 && (file[start - 1].is_ascii_alphanumeric() || file[start - 1] == b'_') && nul - start < 120 {
        start -= 1;
    }
    // The length byte is the one before the name, possibly inside the run
    // (a length byte can itself look like a name's letter).
    let lead = (start.saturating_sub(1)..nul.saturating_sub(2)).find(|&at| usize::from(file[at]) == nul - at)?;
    let name = std::str::from_utf8(&file[lead + 1..nul]).ok()?;
    if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return None;
    }
    let list = |at: usize| -> Option<(Vec<u32>, usize)> {
        let count = read_u32(file, at)?;
        if count > MOST_PROGRAMS {
            return None;
        }
        let numbers: Option<Vec<u32>> = (0..count as usize).map(|k| read_u32(file, at + 4 + 4 * k)).collect();
        let numbers = numbers?;
        numbers.iter().all(|&n| n < programs).then_some((numbers, at + 4 + 4 * count as usize))
    };
    let (vertex, next) = list(nul + 5)?;
    let (pixel, states) = list(next)?;
    Some(ShaderBlock { offset: lead, name, vertex, pixel, states })
}

/// The record whose marker is at `at`, if the bytes around it make one.
fn record_at(file: &[u8], at: usize) -> Option<Record<'_>> {
    let size_before = read_u32(file, at.checked_sub(4)?)?;
    let size = read_u32(file, at + 4)?;
    if size != size_before || (size as usize) < HEADER {
        return None;
    }
    let unpacked = read_u32(file, at + 8)? as usize;
    if unpacked > MAX_UNPACKED {
        return None;
    }
    let packed = file.get(at + HEADER..at.checked_add(size as usize)?)?;
    let nul = at.checked_sub(BEFORE_MARKER)?;
    Some(Record {
        offset: at,
        name: name_before(file, nul),
        kind: file[nul + 1],
        packed,
        unpacked,
    })
}

/// The name that ends at the NUL at `nul`: the longest run of printable
/// bytes before it that is led by its own length plus one. No NUL, no name.
fn name_before(file: &[u8], nul: usize) -> Option<&str> {
    if file[nul] != 0 {
        return None;
    }
    let mut found = None;
    for length in 0..usize::from(u8::MAX) {
        let Some(lead) = nul.checked_sub(length + 1) else {
            break;
        };
        if length > 0 && !is_name_byte(file[lead + 1]) {
            break;
        }
        if usize::from(file[lead]) == length + 1 {
            found = Some(&file[lead + 1..nul]);
        }
    }
    found.and_then(|name| std::str::from_utf8(name).ok())
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_graphic() || byte == b' '
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(word.try_into().ok()?))
}

/// Inflates a raw deflate stream that must give exactly `size` bytes.
fn inflate_raw(stream: &[u8], size: usize) -> Option<Vec<u8>> {
    // One byte of room past `size` shows a stream that gives too much.
    let mut out = vec![0u8; size + 1];
    let mut state = zlib_rs::Inflate::new(false, 15);
    let status = state
        .decompress(stream, &mut out, zlib_rs::InflateFlush::Finish)
        .ok()?;
    if status != zlib_rs::Status::StreamEnd || state.total_out() as usize != size {
        return None;
    }
    out.truncate(size);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shader_description_names_its_programs() {
        let mut file = b"junk".to_vec();
        file.push(9);
        file.extend(b"standard\0");
        for word in [7u32, 2, 3, 4, 1, 5] {
            file.extend(word.to_le_bytes());
        }
        file.extend([0u8; 8]);
        let blocks = shader_blocks(&file, 100);
        assert_eq!(blocks.len(), 1);
        assert_eq!((blocks[0].name, blocks[0].vertex.as_slice(), blocks[0].pixel.as_slice()), ("standard", &[3u32, 4][..], &[5u32][..]));
        // Program numbers past the file's records are not a description.
        assert!(shader_blocks(&file, 4).is_empty());
    }

    /// A record around a stored deflate block of `payload`.
    fn record(name: &str, kind: u8, payload: &[u8]) -> Vec<u8> {
        let length = payload.len() as u16;
        let mut packed = vec![1];
        packed.extend_from_slice(&length.to_le_bytes());
        packed.extend_from_slice(&(!length).to_le_bytes());
        packed.extend_from_slice(payload);
        let size = (packed.len() + HEADER) as u32;
        let mut out = vec![name.len() as u8 + 1];
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&[0, kind]);
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&MARKER);
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&packed);
        out
    }

    /// Where the marker of a record named `name` is, from the record's start.
    fn marker_offset(name: &str) -> usize {
        1 + name.len() + BEFORE_MARKER
    }

    #[test]
    fn records_are_found_by_their_marker() {
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&[0x90; 33]);
        let first_at = file.len() + marker_offset("PS_one");
        file.extend(record("PS_one", 0x32, b"container"));
        file.extend_from_slice(&[0xAB; 17]);
        file.extend(record("CS_two:main", 0x41, &[7; 300]));

        let found: Vec<_> = records(&file).collect();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].offset, first_at);
        assert_eq!(found[0].name, Some("PS_one"));
        assert_eq!(found[0].kind, 0x32);
        assert_eq!(found[0].packed_len(), 5 + 9);
        assert_eq!(found[0].unpack().as_deref(), Some(&b"container"[..]));
        assert_eq!(found[1].name, Some("CS_two:main"));
        assert_eq!(found[1].unpacked_len(), 300);
        assert_eq!(found[1].unpack(), Some(vec![7; 300]));
    }

    #[test]
    fn a_marker_without_matching_sizes_is_not_a_record() {
        let mut file = record("VS_x", 1, b"abc");
        file[marker_offset("VS_x") - 4] ^= 1;
        assert_eq!(records(&file).count(), 0);
    }

    #[test]
    fn a_record_too_big_to_be_a_container_is_not_listed() {
        let mut file = record("VS_x", 1, b"abc");
        let unpacked_at = marker_offset("VS_x") + 8;
        file[unpacked_at..unpacked_at + 4].copy_from_slice(&(MAX_UNPACKED as u32).to_le_bytes());
        assert_eq!(records(&file).count(), 1);
        file[unpacked_at..unpacked_at + 4].copy_from_slice(&(MAX_UNPACKED as u32 + 1).to_le_bytes());
        assert_eq!(records(&file).count(), 0);
    }

    #[test]
    fn a_record_cut_short_is_not_listed() {
        let mut file = record("VS_x", 1, b"abcdef");
        file.truncate(file.len() - 1);
        assert_eq!(records(&file).count(), 0);
    }

    #[test]
    fn a_wrong_unpacked_size_does_not_unpack() {
        let mut file = record("VS_x", 1, b"abcdef");
        file[marker_offset("VS_x") + 8] = 5;
        let found = records(&file).next().unwrap();
        assert_eq!(found.unpacked_len(), 5);
        assert_eq!(found.unpack(), None);
    }

    #[test]
    fn a_record_without_a_name_has_none() {
        let mut file = record("VS_x", 9, b"z");
        file[marker_offset("VS_x") - BEFORE_MARKER] = b'!';
        let found = records(&file).next().unwrap();
        assert_eq!(found.name, None);
        assert_eq!(found.kind, 9);
        assert_eq!(found.unpack().as_deref(), Some(&b"z"[..]));
    }

    #[test]
    fn an_empty_name_is_a_name() {
        let file = record("", 9, b"z");
        assert_eq!(records(&file).next().unwrap().name, Some(""));
    }

    #[test]
    fn the_longest_name_led_by_its_length_wins() {
        // The `)` (41) 41 bytes before the NUL could lead the forty `b`s.
        let name = format!("{}){}", "a".repeat(10), "b".repeat(40));
        let file = record(&name, 1, b"z");
        assert_eq!(records(&file).next().unwrap().name, Some(name.as_str()));
    }
}

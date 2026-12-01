//! The DXBC container: Microsoft's chunked wrapper around a compiled shader.
//!
//! Layout (all little-endian): `"DXBC"`, a 16-byte digest, a version of
//! two `u16` (major, minor), the container's total size as `u32`, the
//! number of parts as `u32`, then that many `u32` offsets from the start of
//! the container. Each part is a four-character code, its size as `u32` and
//! its bytes.

use crate::ShaderError::{self, Malformed};

const MAGIC: &[u8; 4] = b"DXBC";
/// Magic, digest, version, total size and part count.
const HEADER: usize = 32;
/// A part's code and size before its bytes.
const PART_HEADER: usize = 8;
/// More parts than any compiler writes: a sign the bytes are something else.
const MAX_PARTS: usize = 1024;

/// A part's four-character code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FourCC(pub [u8; 4]);

impl FourCC {
    /// A DXIL program; in the console's containers, the native programs.
    pub const DXIL: FourCC = FourCC(*b"DXIL");
    /// A program another compiler made (AMD's, for the FidelityFX passes).
    pub const ACCC: FourCC = FourCC(*b"ACCC");
    /// The shader's hash.
    pub const HASH: FourCC = FourCC(*b"HASH");
    /// Shader feature flags.
    pub const SFI0: FourCC = FourCC(*b"SFI0");
}

/// One part of a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part<'a> {
    /// What the part holds.
    pub fourcc: FourCC,
    /// Where the part's bytes start in the container.
    pub offset: usize,
    /// The part's bytes, without its code and size.
    pub data: &'a [u8],
}

/// A container's header and parts, borrowing its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container<'a> {
    /// The digest the compiler wrote over the rest of the container.
    pub digest: [u8; 16],
    /// Format version (major, minor).
    pub version: (u16, u16),
    /// The parts in the order the header lists them.
    pub parts: Vec<Part<'a>>,
}

impl<'a> Container<'a> {
    /// Reads the container at the start of `data`; bytes past its stated
    /// size are ignored.
    pub fn parse(data: &'a [u8]) -> Result<Self, ShaderError> {
        if data.get(..4) != Some(MAGIC.as_slice()) {
            return Err(Malformed("not a DXBC container"));
        }
        let total = u32_at(data, 24)? as usize;
        let data = data
            .get(..total)
            .ok_or(Malformed("DXBC container shorter than its size"))?;
        let count = u32_at(data, 28)? as usize;
        if count > MAX_PARTS {
            return Err(Malformed("implausible DXBC part count"));
        }
        let parts = (0..count)
            .map(|index| part(data, u32_at(data, HEADER + 4 * index)? as usize))
            .collect::<Result<_, _>>()?;
        let mut digest = [0; 16];
        digest.copy_from_slice(&data[4..20]);
        let version = (u16_at(data, 20), u16_at(data, 22));
        Ok(Container {
            digest,
            version,
            parts,
        })
    }

    /// The first part with code `fourcc`.
    pub fn part(&self, fourcc: FourCC) -> Option<&Part<'a>> {
        self.parts.iter().find(|p| p.fourcc == fourcc)
    }

    /// The part that holds the native programs: `DXIL` in the title's own
    /// containers, `ACCC` in those AMD's compiler made.
    pub fn code_part(&self) -> Option<&Part<'a>> {
        self.part(FourCC::DXIL).or_else(|| self.part(FourCC::ACCC))
    }
}

/// The part whose header starts at `at`.
fn part(data: &[u8], at: usize) -> Result<Part<'_>, ShaderError> {
    let header = data
        .get(at..at + PART_HEADER)
        .ok_or(Malformed("DXBC part outside the container"))?;
    let size = u32_at(header, 4)? as usize;
    let start = at + PART_HEADER;
    let bytes = data
        .get(start..start + size)
        .ok_or(Malformed("DXBC part runs past the container"))?;
    Ok(Part {
        fourcc: FourCC([header[0], header[1], header[2], header[3]]),
        offset: start,
        data: bytes,
    })
}

/// The little-endian `u32` at `at`.
pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Result<u32, ShaderError> {
    let word = bytes.get(at..at + 4).ok_or(Malformed("truncated"))?;
    Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

/// The little-endian `u16` at `at`, which the caller has checked lies in `bytes`.
fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

/// A container of `parts` (code, bytes), for tests: our own bytes, no
/// shipped container's.
#[cfg(test)]
pub(crate) fn build(parts: &[(FourCC, &[u8])]) -> Vec<u8> {
    let mut offset = HEADER + 4 * parts.len();
    let mut offsets = Vec::new();
    for (_, bytes) in parts {
        offsets.push(offset as u32);
        offset += PART_HEADER + bytes.len();
    }
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&[0xD1; 16]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(offset as u32).to_le_bytes());
    out.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    for o in offsets {
        out.extend_from_slice(&o.to_le_bytes());
    }
    for (fourcc, bytes) in parts {
        out.extend_from_slice(&fourcc.0);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_header_and_parts() {
        let bytes = build(&[(FourCC::SFI0, &[1, 2, 3, 4]), (FourCC::DXIL, b"code")]);
        let container = Container::parse(&bytes).expect("container");
        assert_eq!(container.version, (1, 0));
        assert_eq!(container.digest, [0xD1; 16]);
        assert_eq!(container.parts.len(), 2);
        assert_eq!(container.parts[0].fourcc, FourCC::SFI0);
        assert_eq!(container.parts[0].offset, HEADER + 8 + PART_HEADER);
        let code = container.code_part().expect("code part");
        assert_eq!((code.fourcc, code.data), (FourCC::DXIL, b"code".as_slice()));
        assert!(container.part(FourCC::ACCC).is_none());
    }

    #[test]
    fn bytes_after_the_container_are_ignored() {
        let mut bytes = build(&[(FourCC::ACCC, &[9; 12])]);
        bytes.extend_from_slice(&[0xEE; 40]);
        let container = Container::parse(&bytes).expect("container");
        assert_eq!(container.code_part().map(|p| p.fourcc), Some(FourCC::ACCC));
    }

    #[test]
    fn rejects_broken_containers() {
        let good = build(&[(FourCC::HASH, &[7; 20])]);
        let broken = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = good.clone();
            change(&mut bytes);
            Container::parse(&bytes).unwrap_err()
        };
        assert_eq!(broken(&|b| b[0] = b'X'), Malformed("not a DXBC container"));
        assert_eq!(
            broken(&|b| b.truncate(30)),
            Malformed("DXBC container shorter than its size")
        );
        assert_eq!(
            broken(&|b| b[29] = 0xFF),
            Malformed("implausible DXBC part count")
        );
        assert_eq!(
            broken(&|b| b[HEADER] = 0xF0),
            Malformed("DXBC part outside the container")
        );
        assert_eq!(
            broken(&|b| b[HEADER + 8] = 0x40),
            Malformed("DXBC part runs past the container")
        );
        assert!(Container::parse(b"DXBC").is_err());
    }
}

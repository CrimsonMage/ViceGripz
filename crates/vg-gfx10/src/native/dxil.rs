//! The `DXIL` part of the title's containers: a DXIL program header whose
//! bitcode is only the marker `NOBC`, and between the two a directory of
//! the console's own data. Layout as observed (offsets from the part's
//! start):
//!
//! ```text
//! +0x00 u32 program version (kind << 16 | shader model), u32 size in dwords
//! +0x08 "DXIL" u32 version, u32 bitcode offset (from +0x08), u32 bitcode size
//! +0x18 "XDAT" u32 entry count, u32 offset of the entries; entries of 12 B:
//!       u32 kind, u32 offset, u32 size
//! kind 0x0d  an XBCH payload: a deflated FSSM, one per program set (a
//!            vertex shader that may feed a geometry shader has two)
//! kind 0x12  a 16-byte hash (not read)
//! kind 0x07  a second, empty DXIL program header (not read)
//! XBCH       "XBCH" u32 version (3), u32 deflated size, u32 0,
//!            u32 inflated size, u32 0, then the zlib stream
//! ```

use super::bytes;
use crate::ShaderError::{self, Malformed};
use crate::dxbc::u32_at;

const DXIL_MAGIC: &[u8; 4] = b"DXIL";
const DXIL_AT: usize = 0x08;
const XDAT_MAGIC: &[u8; 4] = b"XDAT";
const XDAT_AT: usize = 0x18;
const ENTRY: usize = 12;
/// More entries than a part has room for: a sign of other data.
const MAX_ENTRIES: usize = 256;
const KIND_PAYLOAD: u32 = 0x0d;
const XBCH_MAGIC: &[u8; 4] = b"XBCH";
const XBCH_HEADER: usize = 0x18;
/// Inflated payloads beyond this are not programs (the title's are under 1 MiB).
const MAX_INFLATED: usize = 64 << 20;

/// Every XBCH payload of the part, inflated, in directory order.
pub(super) fn payloads(part: &[u8]) -> Result<Vec<Vec<u8>>, ShaderError> {
    if part.get(DXIL_AT..DXIL_AT + 4) != Some(DXIL_MAGIC.as_slice()) {
        return Err(Malformed("code part is not a DXIL program"));
    }
    if part.get(XDAT_AT..XDAT_AT + 4) != Some(XDAT_MAGIC.as_slice()) {
        return Err(Malformed("DXIL part without the console's directory"));
    }
    let count = u32_at(part, XDAT_AT + 4)? as usize;
    if count > MAX_ENTRIES {
        return Err(Malformed("implausible XDAT entry count"));
    }
    let entries = u32_at(part, XDAT_AT + 8)? as usize;
    let mut out = Vec::new();
    for index in 0..count {
        let at = entries + ENTRY * index;
        if u32_at(part, at)? != KIND_PAYLOAD {
            continue;
        }
        let (offset, size) = (u32_at(part, at + 4)?, u32_at(part, at + 8)?);
        let payload = bytes(part, offset.into(), size.into())
            .ok_or(Malformed("XDAT entry outside the part"))?;
        out.push(inflate_xbch(payload)?);
    }
    Ok(out)
}

/// The bytes an XBCH payload deflates.
fn inflate_xbch(payload: &[u8]) -> Result<Vec<u8>, ShaderError> {
    if !payload.starts_with(XBCH_MAGIC) {
        return Err(Malformed("XDAT payload is not XBCH"));
    }
    let deflated = u32_at(payload, 8)?;
    let inflated = u32_at(payload, 16)? as usize;
    if inflated > MAX_INFLATED {
        return Err(Malformed("implausible XBCH size"));
    }
    let stream = bytes(payload, XBCH_HEADER as u64, deflated.into())
        .ok_or(Malformed("XBCH stream runs past its entry"))?;
    let mut out = vec![0; inflated];
    let mut inflate = zlib_rs::Inflate::new(true, 15);
    let status = inflate.decompress(stream, &mut out, zlib_rs::InflateFlush::Finish);
    if status != Ok(zlib_rs::Status::StreamEnd) || inflate.total_out() as usize != inflated {
        return Err(Malformed("XBCH stream does not inflate to its size"));
    }
    Ok(out)
}

/// Builders of synthetic parts (test code; no shipped program's bytes).
#[cfg(test)]
pub(crate) mod build {
    use super::*;

    /// `data` as a zlib stream of stored blocks.
    pub(crate) fn zlib_stored(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        let mut blocks = data.chunks(0xFFFF).peekable();
        if blocks.peek().is_none() {
            out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
        }
        while let Some(block) = blocks.next() {
            let last = u8::from(blocks.peek().is_none());
            let len = block.len() as u16;
            out.push(last);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(block);
        }
        out.extend_from_slice(&adler32(data).to_be_bytes());
        out
    }

    fn adler32(data: &[u8]) -> u32 {
        let (mut low, mut high) = (1u32, 0u32);
        for &byte in data {
            low = (low + u32::from(byte)) % 65521;
            high = (high + low) % 65521;
        }
        high << 16 | low
    }

    /// An XBCH payload around `inflated`.
    pub(crate) fn xbch(inflated: &[u8]) -> Vec<u8> {
        let stream = zlib_stored(inflated);
        let mut out = XBCH_MAGIC.to_vec();
        for word in [3, stream.len() as u32, 0, inflated.len() as u32, 0] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(&stream);
        out
    }

    /// A DXIL part whose directory holds a hash, one XBCH per payload and
    /// the empty program header, as the title's parts do.
    pub(crate) fn part(payloads: &[&[u8]]) -> Vec<u8> {
        let mut entries: Vec<(u32, Vec<u8>)> = vec![(0x12, vec![0x5A; 16])];
        entries.extend(payloads.iter().map(|p| (KIND_PAYLOAD, xbch(p))));
        entries.push((0x07, vec![0; 0x1c]));
        let mut at = XDAT_AT + 12 + ENTRY * entries.len();
        let mut directory = Vec::new();
        for (kind, bytes) in &entries {
            for word in [*kind, at as u32, bytes.len() as u32] {
                directory.extend_from_slice(&word.to_le_bytes());
            }
            at += bytes.len();
        }
        let mut out = Vec::new();
        for word in [0x0001_0066, (at as u32).div_ceil(4)] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(DXIL_MAGIC);
        for word in [0x106, 0x10, 4] {
            out.extend_from_slice(&(word as u32).to_le_bytes());
        }
        out.extend_from_slice(XDAT_MAGIC);
        for word in [entries.len(), XDAT_AT + 12] {
            out.extend_from_slice(&(word as u32).to_le_bytes());
        }
        out.extend_from_slice(&directory);
        for (_, bytes) in &entries {
            out.extend_from_slice(bytes);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_inflates_every_payload() {
        let first: Vec<u8> = (0..300u32).map(|n| n as u8).collect();
        let part = build::part(&[&first, b"second payload"]);
        let found = payloads(&part).expect("payloads");
        assert_eq!(found, [first, b"second payload".to_vec()]);
        // a payload larger than one stored block
        let large = vec![0xA5; 70_000];
        assert_eq!(
            payloads(&build::part(&[&large])).expect("payloads"),
            [large]
        );
    }

    #[test]
    fn rejects_broken_parts() {
        let good = build::part(&[b"payload"]);
        let broken = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut part = good.clone();
            change(&mut part);
            payloads(&part).unwrap_err()
        };
        assert_eq!(
            broken(&|p| p[DXIL_AT] = b'X'),
            Malformed("code part is not a DXIL program")
        );
        assert_eq!(
            broken(&|p| p[XDAT_AT] = b'Y'),
            Malformed("DXIL part without the console's directory")
        );
        assert_eq!(
            broken(&|p| p[XDAT_AT + 5] = 1),
            Malformed("implausible XDAT entry count")
        );
        // the payload entry (the second) pointing past the part
        let payload_entry = XDAT_AT + 12 + ENTRY;
        assert_eq!(
            broken(&|p| p[payload_entry + 7] = 1),
            Malformed("XDAT entry outside the part")
        );
        let xbch = u32_at(&good, payload_entry + 4).unwrap() as usize;
        assert_eq!(
            broken(&|p| p[xbch] = b'Y'),
            Malformed("XDAT payload is not XBCH")
        );
        assert_eq!(
            broken(&|p| p[xbch + 16] += 1),
            Malformed("XBCH stream does not inflate to its size")
        );
        assert_eq!(
            broken(&|p| p[xbch + XBCH_HEADER + 9] ^= 0xFF),
            Malformed("XBCH stream does not inflate to its size")
        );
        assert_eq!(
            broken(&|p| p[xbch + 19] = 0x10),
            Malformed("implausible XBCH size")
        );
    }
}

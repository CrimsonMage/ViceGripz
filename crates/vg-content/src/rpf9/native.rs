//! Executable-backed native RPF9 indexes. The executable is parsed as data.

// SPDX-License-Identifier: GPL-3.0-only
// Derived from Two-Play/openRAGE v0.7.0 (ae1ffe4), copyright OpenRAGE contributors.
// This local copy uses the upstream native read path and carries its GPL-3.0 terms.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

use super::cipher::Cipher;
use super::index::{Catalog, Chunk, ENCRYPTION, NativeEntry, Storage};
use super::names;

pub(super) struct Materials {
    cipher: Cipher,
    names: names::Dictionary,
}

impl Materials {
    /// Reads the keys and the candidate names from the executable; the
    /// extra names are added after the executable's own.
    pub(super) fn load(runtime_input: &Path, extra_names: &[String]) -> Result<Arc<Self>, String> {
        let bytes = std::fs::read(runtime_input)
            .map_err(|error| format!("reading the native RPF9 runtime input: {error}"))?;
        let cipher = Cipher::from_exe(&bytes).ok_or("unsupported native RPF9 runtime input")?;
        let mut dictionary = names::Dictionary::default();
        for candidate in names::candidates(&bytes) {
            dictionary.add(&candidate);
        }
        for name in extra_names {
            dictionary.add(name.trim());
        }
        Ok(Arc::new(Self {
            cipher,
            names: dictionary,
        }))
    }
}

pub(super) struct NativeArchive {
    pub(super) catalog: Catalog,
    pub(super) materials: Arc<Materials>,
    pub(super) paths: Vec<String>,
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// Where the pieces of a selector-9 header lie: the descriptor directory
/// ends at `blob`, the first CBC span at `prefix`, the second at `split`.
struct HeaderLayout {
    count: usize,
    blob: usize,
    prefix: usize,
    split: usize,
}

/// The entry count and the offset where the descriptor blob starts.
fn directory_end(h: &[u8]) -> Option<(usize, usize)> {
    let count = u16_at(h, 0x1a)?;
    let directory_len = count.checked_mul(8)?.checked_add(15)? & !15;
    let blob = 64usize.checked_add(directory_len)?;
    Some((count, blob))
}

fn header_layout(h: &[u8]) -> Option<HeaderLayout> {
    let (count, blob) = directory_end(h)?;
    let metadata_end = blob.checked_add(u32_at(h, 0x1c)?)?;
    let tail = u32_at(h, 0x30)?;
    let prefix = metadata_end.checked_sub(tail)?;
    let split = u32_at(h, 8)?;
    if prefix < blob || split < metadata_end || split > h.len() {
        return None;
    }
    Some(HeaderLayout {
        count,
        blob,
        prefix,
        split,
    })
}

/// The offset of the type-1 descriptor.
fn find_descriptor(h: &[u8], layout: &HeaderLayout) -> Option<usize> {
    (0..layout.count).find_map(|i| {
        let at = 64 + i * 8;
        (u16_at(h, at)? == 1)
            .then(|| layout.blob.checked_add(u32_at(h, at + 4)?))
            .flatten()
    })
}

/// The key id and the initial counter of a descriptor.
fn descriptor_key(h: &[u8], descriptor: usize) -> Option<(u32, [u8; 16])> {
    let key = u32_at(h, descriptor)? as u32;
    if u16_at(h, descriptor + 4)? != 16 {
        return None;
    }
    let initial: [u8; 16] = h.get(descriptor + 6..descriptor + 22)?.try_into().ok()?;
    Some((key, initial))
}

fn decrypt_payload(
    cipher: &Cipher,
    h: &mut [u8],
    layout: &HeaderLayout,
    descriptor: usize,
) -> Option<()> {
    let (key, initial) = descriptor_key(h, descriptor)?;
    let mut iv = initial;
    cipher.decrypt_cbc(key, h.get_mut(layout.prefix..layout.split)?, &mut iv)?;
    let mut iv = initial;
    cipher.decrypt_cbc(key, h.get_mut(layout.split..)?, &mut iv)?;
    Some(())
}

/// The transform selector of a header, if it has the magic and its fixed part.
fn header_selector(h: &[u8]) -> Option<u8> {
    if h.len() < 64 || h.get(..4)? != b"9FPR" {
        return None;
    }
    Some(h[0x2e])
}

/// Decrypts the descriptor directory and the first metadata span, which share one CBC chain.
fn decrypt_directory(cipher: &Cipher, h: &mut [u8], layout: &HeaderLayout) -> Option<()> {
    let mut iv = cipher.header_iv();
    cipher.decrypt_cbc(0x10000001, h.get_mut(64..layout.blob)?, &mut iv)?;
    cipher.decrypt_cbc(0x10000001, h.get_mut(layout.blob..layout.prefix)?, &mut iv)
}

pub(crate) fn decode_header(cipher: &Cipher, h: &mut [u8]) -> Option<()> {
    let selector = header_selector(h)?;
    if selector == 0 {
        return Some(());
    }
    // The supported native tables use selector 9: two metadata spans
    // share one CBC chain, leaving the secondary transform prefix intact.
    if selector != 9 {
        return None;
    }
    let layout = header_layout(h)?;
    decrypt_directory(cipher, h, &layout)?;
    let descriptor = find_descriptor(h, &layout)?;
    decrypt_payload(cipher, h, &layout, descriptor)
}

impl NativeArchive {
    pub(super) fn open(
        path: &Path,
        base: u64,
        extent: u64,
        materials: Arc<Materials>,
    ) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        file.seek(SeekFrom::Start(base))
            .map_err(|e| e.to_string())?;
        let mut head = [0u8; 64];
        file.read_exact(&mut head).map_err(|e| e.to_string())?;
        let len = u32_at(&head, 4).ok_or("short header")?;
        if !(64..=64 << 20).contains(&len) || len as u64 > extent {
            return Err("native header extent is outside the archive".into());
        }
        let mut bytes = vec![0u8; len];
        bytes[..64].copy_from_slice(&head);
        file.read_exact(&mut bytes[64..])
            .map_err(|e| e.to_string())?;
        decode_header(&materials.cipher, &mut bytes)
            .ok_or("unsupported or damaged native header transform")?;
        let catalog = Catalog::parse(bytes, extent)?;
        let paths = name_entries(&catalog, &materials.names);
        Ok(Self {
            catalog,
            materials,
            paths,
        })
    }

    /// Writes a member's decoded bytes to `out` and returns their number. A
    /// resource comes out as its system part followed by its graphics part.
    pub(super) fn copy_to(
        &self,
        path: &Path,
        base: u64,
        entry: &NativeEntry,
        out: &mut dyn Write,
    ) -> Result<u64, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        // A resource starts with a clear 16-byte prefix; the encryption
        // pattern and the chunks count from its end.
        let resource = matches!(entry.storage, Storage::Resource { .. });
        let prefix = if resource { RESOURCE_PREFIX } else { 0 };
        let start = base
            .checked_add(entry.offset)
            .and_then(|v| v.checked_add(prefix))
            .ok_or("offset overflow")?;
        let len = if entry.stored == 0 {
            0
        } else {
            entry
                .stored
                .checked_sub(prefix)
                .ok_or("a resource is shorter than its prefix")?
        };
        let cipher = match self.catalog.record(entry.slot, ENCRYPTION) {
            Some(record) => Some((&self.materials.cipher, Encryption::parse(record, len)?)),
            None => None,
        };
        let mut member = Member {
            file,
            start,
            len,
            at: 0,
            cipher,
        };
        if let Some(chunks) = self.catalog.chunks(entry.slot)? {
            return copy_chunks(&mut member, &chunks, entry.size, out);
        }
        copy_whole(&mut member, (entry.layout, resource), entry.size, out)
    }
}

/// Writes a member that is not cut into chunks: stored as it is (layout 0)
/// or as one raw DEFLATE stream (layout 1).
fn copy_whole<F: Read + Seek>(
    member: &mut Member<'_, F>,
    (layout, resource): (u8, bool),
    size: u64,
    out: &mut dyn Write,
) -> Result<u64, String> {
    let unsupported = || format!("storage layout {layout} is not supported");
    let written = match layout {
        _ if resource => return Err(unsupported()),
        0 => copy_stored(member, size, out).ok_or_else(unsupported)??,
        1 => inflate_whole(member, size, out)?,
        _ => return Err(unsupported()),
    };
    if written == size {
        Ok(written)
    } else {
        Err("decoded size differs from the index".into())
    }
}

/// A member stored as it is; `None` when it is shorter than its size.
fn copy_stored<F: Read + Seek>(
    member: &mut Member<'_, F>,
    size: u64,
    out: &mut dyn Write,
) -> Option<Result<u64, String>> {
    (size <= member.len)
        .then(|| std::io::copy(&mut member.by_ref().take(size), out).map_err(|e| e.to_string()))
}

/// A member that is one raw DEFLATE stream, padded like the member. An empty member has no stream.
fn inflate_whole<F: Read + Seek>(
    member: &mut Member<'_, F>,
    size: u64,
    out: &mut dyn Write,
) -> Result<u64, String> {
    let len = member.len;
    if len == 0 && size == 0 {
        return Ok(0);
    }
    inflate_exact(member, out, false, len, ALIGN, size)
}

pub(super) const UNNAMED: &str = "entries";

fn name_entries(catalog: &Catalog, dictionary: &names::Dictionary) -> Vec<String> {
    let mut seen = HashSet::new();
    catalog
        .entries
        .iter()
        .map(|entry| {
            let path = entry
                .name_hash64
                .and_then(|hash| dictionary.find(hash, entry.name_hash32, entry.type_id))
                .filter(|name| !seen.contains(&name.to_ascii_lowercase()))
                .unwrap_or_else(|| {
                    let ext = names::type_extension(entry.type_id);
                    format!(
                        "{UNNAMED}/{:06}_{:016x}.{ext}",
                        entry.slot,
                        entry.name_hash64.unwrap_or(0)
                    )
                });
            seen.insert(path.to_ascii_lowercase());
            path
        })
        .collect()
}

/// Clear bytes in front of a resource's chunks.
const RESOURCE_PREFIX: u64 = 16;
/// Members whose data is one stream are padded to a multiple of this.
const ALIGN: u64 = 16;

/// Which bytes of a member are encrypted, and with what. Members are often
/// encrypted only in part: `head` bytes, then from there on `run` bytes of
/// every `run + gap`, and `tail` bytes at the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Encryption {
    key: u32,
    iv: [u8; 16],
    head: u64,
    run: u64,
    gap: u64,
    tail_start: u64,
}

impl Encryption {
    fn parse(record: &[u8], len: u64) -> Result<Self, String> {
        let word = |at: usize| {
            u32_at(record, at)
                .map(|v| v as u64)
                .ok_or("short encryption record")
        };
        if u16_at(record, 4) != Some(17) {
            return Err("unsupported encryption algorithm".into());
        }
        let iv = record
            .get(6..22)
            .and_then(|iv| iv.try_into().ok())
            .ok_or("short encryption record")?;
        let (head, run, gap, tail) = (word(24)?, word(32)?, word(40)?, word(48)?);
        if [head, run, gap, tail].iter().any(|v| v % 16 != 0) {
            return Err("unaligned encryption pattern".into());
        }
        Ok(Self {
            key: word(0)? as u32,
            iv,
            head,
            run,
            gap,
            tail_start: len.saturating_sub(tail),
        })
    }

    /// Whether the byte at `at` is encrypted, and where that may change next.
    fn span(&self, at: u64) -> (bool, u64) {
        if at < self.head {
            return (true, self.head);
        }
        if at >= self.tail_start {
            return (true, u64::MAX);
        }
        let period = self.run + self.gap;
        if period == 0 {
            return (false, self.tail_start);
        }
        let within = (at - self.head) % period;
        let (encrypted, left) = if within < self.run {
            (true, self.run - within)
        } else {
            (false, period - within)
        };
        (encrypted, at.saturating_add(left).min(self.tail_start))
    }
}

/// A member's stored bytes, decrypted.
struct Member<'a, F = File> {
    file: F,
    start: u64,
    len: u64,
    at: u64,
    cipher: Option<(&'a Cipher, Encryption)>,
}

impl<F: Read + Seek> Read for Member<'_, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut want = (self.len - self.at).min(buf.len() as u64);
        if want == 0 {
            return Ok(0);
        }
        let span = self.cipher.as_ref().map(|(_, e)| e.span(self.at));
        if let Some((_, end)) = span {
            want = want.min(end - self.at);
        }
        self.file.seek(SeekFrom::Start(self.start + self.at))?;
        let n = self.file.read(&mut buf[..want as usize])?;
        if let (Some((cipher, e)), Some((true, _))) = (&self.cipher, span) {
            cipher
                .crypt_ctr(e.key, &mut buf[..n], &e.iv, self.at)
                .ok_or_else(|| std::io::Error::other("no key for this member"))?;
        }
        self.at += n as u64;
        Ok(n)
    }
}

fn copy_chunks<F: Read + Seek>(
    member: &mut Member<'_, F>,
    chunks: &[Chunk],
    size: u64,
    out: &mut dyn Write,
) -> Result<u64, String> {
    if chunks
        .iter()
        .try_fold(0u64, |sum, c| sum.checked_add(c.size))
        != Some(size)
    {
        return Err("chunk sizes do not add up to the member size".into());
    }
    for chunk in chunks {
        if chunk
            .offset
            .checked_add(chunk.stored)
            .is_none_or(|end| end > member.len)
        {
            return Err("a chunk lies outside its member".into());
        }
        member.at = chunk.offset;
        let mut stored = member.by_ref().take(chunk.stored);
        if chunk.zlib {
            // The table gives a chunk's stored bytes without padding.
            inflate_exact(&mut stored, out, true, chunk.stored, 1, chunk.size)?;
        } else if std::io::copy(&mut stored, out).map_err(|e| e.to_string())? != chunk.size {
            return Err("decoded size differs from the index".into());
        }
    }
    Ok(size)
}

/// Inflates one zlib (`zlib`) or raw DEFLATE stream from `stored` bytes into
/// exactly `size` bytes. The stream has to reach its proper end, which for
/// zlib includes a matching checksum, and end where its stored bytes do,
/// padded to a multiple of `align`: more bytes left over mean that the index
/// and the data disagree.
fn inflate_exact(
    input: &mut impl Read,
    out: &mut dyn Write,
    zlib: bool,
    stored: u64,
    align: u64,
    size: u64,
) -> Result<u64, String> {
    let mut inflater = flate2::Decompress::new(zlib);
    let mut source = vec![0u8; 1 << 16];
    let mut target = vec![0u8; 1 << 16];
    let (mut at, mut filled) = (0, 0);
    loop {
        if at == filled {
            filled = input.read(&mut source).map_err(|e| e.to_string())?;
            at = 0;
        }
        let (read, written) = (inflater.total_in(), inflater.total_out());
        // Room for one byte more than is left shows a stream longer than
        // declared without decoding all of it.
        let room = (size - written).saturating_add(1).min(target.len() as u64) as usize;
        let flush = if filled == 0 {
            flate2::FlushDecompress::Finish
        } else {
            flate2::FlushDecompress::None
        };
        let status = inflater
            .decompress(&source[at..filled], &mut target[..room], flush)
            .map_err(|e| format!("broken compressed stream: {e}"))?;
        let consumed = (inflater.total_in() - read) as usize;
        let produced = (inflater.total_out() - written) as usize;
        at += consumed;
        if inflater.total_out() > size {
            return Err("decoded data is longer than the index says".into());
        }
        out.write_all(&target[..produced])
            .map_err(|e| e.to_string())?;
        if status == flate2::Status::StreamEnd {
            if inflater.total_in().next_multiple_of(align) != stored {
                return Err("compressed stream size differs from the index".into());
            }
            if inflater.total_out() != size {
                return Err("decoded size differs from the index".into());
            }
            return Ok(size);
        }
        if consumed == 0 && produced == 0 {
            return Err("compressed stream ends early".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encryption_patterns_name_the_encrypted_spans() {
        let mut record = [0u8; 64];
        record[4] = 17;
        for (at, v) in [(24, 0x400u32), (32, 0x400), (40, 0x1c00)] {
            record[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        let e = Encryption::parse(&record, 0x10000).unwrap();
        assert_eq!(e.span(0), (true, 0x400));
        assert_eq!(e.span(0x400), (true, 0x800));
        assert_eq!(e.span(0x800), (false, 0x2400));
        assert_eq!(e.span(0x2410), (true, 0x2800));
        assert!(e.span(0xffff).0 == ((0xffff - 0x400) % 0x2000 < 0x400));
        record[48..52].copy_from_slice(&0x1000u32.to_le_bytes());
        let e = Encryption::parse(&record, 0x10000).unwrap();
        assert_eq!(e.span(0xf000), (true, u64::MAX));
        // Without a gap everything is encrypted.
        record[24..28].fill(0);
        record[40..44].fill(0);
        let e = Encryption::parse(&record, 0x10000).unwrap();
        assert!((0..0x10000).step_by(0x100).all(|at| e.span(at).0));
        record[4] = 16;
        assert!(Encryption::parse(&record, 0x10000).is_err());
        assert!(Encryption::parse(&record[..30], 0x10000).is_err());
    }

    fn inflate(data: &[u8], zlib: bool, stored: usize, size: u64) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        inflate_exact(
            &mut &data[..stored],
            &mut out,
            zlib,
            stored as u64,
            if zlib { 1 } else { ALIGN },
            size,
        )?;
        Ok(out)
    }

    #[test]
    fn zlib_streams_need_their_end_checksum_and_exact_sizes() {
        use flate2::{Compression, write::ZlibEncoder};
        let text =
            b"a small zlib stream that is long enough to compress a little, a little".repeat(50);
        let size = text.len() as u64;
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&text).unwrap();
        let data = encoder.finish().unwrap();
        assert_eq!(
            inflate(&data, true, data.len(), size).as_deref(),
            Ok(&text[..])
        );
        // Cut into the checksum, or into the compressed data itself.
        for cut in [1, 2, 3, 4, 5, data.len() / 2] {
            assert!(
                inflate(&data, true, data.len() - cut, size).is_err(),
                "cut {cut}"
            );
        }
        let mut bad = data.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(inflate(&bad, true, bad.len(), size).is_err());
        // More stored bytes than the stream uses.
        let mut longer = data.clone();
        longer.push(0);
        assert!(inflate(&longer, true, longer.len(), size).is_err());
        // Decoded size larger or smaller than the index says.
        assert!(inflate(&data, true, data.len(), size - 1).is_err());
        assert!(inflate(&data, true, data.len(), size + 1).is_err());
    }

    #[test]
    fn raw_deflate_streams_need_their_end_and_padded_size() {
        use flate2::{Compression, write::DeflateEncoder};
        let text = b"raw DEFLATE without a header or checksum, raw DEFLATE".repeat(40);
        let size = text.len() as u64;
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&text).unwrap();
        let data = encoder.finish().unwrap();
        // Stored like a member: padded to a multiple of 16 bytes.
        let mut padded = data.clone();
        padded.resize(data.len().next_multiple_of(16), 0);
        assert_eq!(
            inflate(&padded, false, padded.len(), size).as_deref(),
            Ok(&text[..])
        );
        assert!(inflate(&data, false, data.len() - 1, size).is_err());
        // Padding beyond the next multiple of 16.
        padded.resize(padded.len() + 16, 0);
        assert!(inflate(&padded, false, padded.len(), size).is_err());
        assert!(inflate(&data, false, data.len(), size - 1).is_err());
    }
}

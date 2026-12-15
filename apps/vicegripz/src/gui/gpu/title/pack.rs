//! The decompiled title programs as naga IR: one packed file of IR blobs
//! (naga's serde form through bincode) behind an offset index, written by
//! 6StarWarrant's shader lab ("Round 4" format), read here through a
//! memory map so that only the programs a view draws are deserialised.
//!
//! Layout (little-endian): `SLPK`, a u32 version (2), the blobs, then the
//! index: `count` entries of (u64 key, u32 program, u32 stage, u64 offset,
//! u64 length), then a footer of the u64 index offset and the u32 count. A
//! program's key is the FNV-1a 64 of its shader container
//! (`vg_content::shaders::fnv1a64`); `program` numbers the native programs
//! of one container (0 for nearly all).
//!
//! From the lab's `meta_version` 3, the programs that read constant tables
//! of their own take them from a buffer (`code_words`, `roles.rs`) whose
//! words are in `code.pack` beside the IR pack: the same layout, each blob
//! the program's little-endian u32 words.

use std::collections::HashMap;
use std::path::Path;

use vg_content::map::Mapped;

const MAGIC: &[u8; 4] = b"SLPK";
const VERSION: u32 = 2;
/// Bytes of one index entry.
const ENTRY: usize = 32;
/// Bytes of the footer: the index's offset and the entry count.
const FOOTER: usize = 12;

/// The stage a pack entry says its program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Compute,
    Pixel,
    Vertex,
    Mesh,
    Other(u32),
}

impl Stage {
    fn of(code: u32) -> Stage {
        match code {
            0 => Stage::Compute,
            1 => Stage::Pixel,
            2 => Stage::Vertex,
            3 => Stage::Mesh,
            other => Stage::Other(other),
        }
    }
}

/// Where a program's blob lies in the pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    stage: Stage,
    offset: usize,
    length: usize,
}

/// An IR pack, mapped, with the code words beside it where there are any.
pub struct Pack {
    map: Mapped,
    entries: HashMap<(u64, u32), Entry>,
    code: Option<(Mapped, HashMap<(u64, u32), Entry>)>,
}

/// The file of code words beside an IR pack.
const CODE_PACK: &str = "code.pack";

impl Pack {
    /// Maps the pack at `path` and reads its index (the blobs are left on
    /// disk until asked for).
    pub fn open(path: &Path) -> Result<Pack, String> {
        let map = Mapped::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let entries = index(map.bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        let code_path = path.with_file_name(CODE_PACK);
        let code = match Mapped::open(&code_path) {
            Ok(code_map) => {
                let code_entries = index(code_map.bytes()).map_err(|e| format!("{}: {e}", code_path.display()))?;
                Some((code_map, code_entries))
            }
            Err(_) => None,
        };
        Ok(Pack { map, entries, code })
    }

    /// The code words of program `program` of the container `key`, where
    /// `code.pack` holds them.
    pub fn code_words(&self, key: u64, program: u32) -> Option<Vec<u32>> {
        let (map, entries) = self.code.as_ref()?;
        let entry = entries.get(&(key, program))?;
        let blob = map.bytes().get(entry.offset..entry.offset + entry.length)?;
        Some(blob.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect())
    }

    /// Programs the pack holds.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether program `program` of the container `key` is in the pack, and
    /// its stage.
    pub fn stage(&self, key: u64, program: u32) -> Option<Stage> {
        self.entries.get(&(key, program)).map(|e| e.stage)
    }

    /// The IR of program `program` of the container `key`, deserialised.
    pub fn module(&self, key: u64, program: u32) -> Result<naga::Module, String> {
        let entry = self.entries.get(&(key, program)).ok_or_else(|| format!("{key:016x}/{program}: not in the pack"))?;
        let blob = self.map.bytes().get(entry.offset..entry.offset + entry.length).ok_or("a blob past the pack's end")?;
        bincode::deserialize(blob).map_err(|e| format!("{key:016x}/{program}: {e}"))
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// The pack's index by (key, program).
fn index(bytes: &[u8]) -> Result<HashMap<(u64, u32), Entry>, &'static str> {
    if bytes.len() < 8 + FOOTER || &bytes[..4] != MAGIC {
        return Err("not an IR pack");
    }
    if u32_at(bytes, 4) != Some(VERSION) {
        return Err("an IR pack of another version");
    }
    let end = bytes.len();
    let index_at = u64_at(bytes, end - FOOTER).ok_or("no footer")? as usize;
    let count = u32_at(bytes, end - 4).ok_or("no footer")? as usize;
    if index_at.checked_add(count * ENTRY) != Some(end - FOOTER) {
        return Err("the index does not end at the footer");
    }
    let mut out = HashMap::with_capacity(count);
    for k in 0..count {
        let at = index_at + ENTRY * k;
        let (Some(key), Some(program), Some(stage), Some(offset), Some(length)) = (u64_at(bytes, at), u32_at(bytes, at + 8), u32_at(bytes, at + 12), u64_at(bytes, at + 16), u64_at(bytes, at + 24)) else {
            return Err("an index entry cut short");
        };
        let (offset, length) = (offset as usize, length as usize);
        if offset < 8 || offset.checked_add(length).is_none_or(|e| e > index_at) {
            return Err("a blob outside the blobs");
        }
        out.insert((key, program), Entry { stage: Stage::of(stage), offset, length });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pack of the given (key, program, stage, blob).
    fn pack(items: &[(u64, u32, u32, &[u8])]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend(VERSION.to_le_bytes());
        let mut index = Vec::new();
        for (key, program, stage, blob) in items {
            index.extend(key.to_le_bytes());
            index.extend(program.to_le_bytes());
            index.extend(stage.to_le_bytes());
            index.extend((out.len() as u64).to_le_bytes());
            index.extend((blob.len() as u64).to_le_bytes());
            out.extend_from_slice(blob);
        }
        let index_at = out.len() as u64;
        out.extend(index);
        out.extend(index_at.to_le_bytes());
        out.extend((items.len() as u32).to_le_bytes());
        out
    }

    #[test]
    fn the_index_finds_each_blob() {
        let bytes = pack(&[(0xabc, 0, 3, b"mesh"), (0xdef, 1, 1, b"pixel!")]);
        let entries = index(&bytes).unwrap();
        let mesh = entries[&(0xabc, 0)];
        assert_eq!((mesh.stage, &bytes[mesh.offset..mesh.offset + mesh.length]), (Stage::Mesh, &b"mesh"[..]));
        let pixel = entries[&(0xdef, 1)];
        assert_eq!((pixel.stage, &bytes[pixel.offset..pixel.offset + pixel.length]), (Stage::Pixel, &b"pixel!"[..]));
    }

    #[test]
    fn code_words_are_read_beside_the_pack() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ir.pack"), pack(&[(0xabc, 0, 1, b"pixel")])).unwrap();
        let words: Vec<u8> = [7u32, 0xdead_beef].iter().flat_map(|w| w.to_le_bytes()).collect();
        let without = Pack::open(&dir.path().join("ir.pack")).unwrap();
        assert_eq!(without.code_words(0xabc, 0), None);
        std::fs::write(dir.path().join(CODE_PACK), pack(&[(0xabc, 0, 1, &words)])).unwrap();
        let with = Pack::open(&dir.path().join("ir.pack")).unwrap();
        assert_eq!(with.code_words(0xabc, 0), Some(vec![7, 0xdead_beef]));
        assert_eq!(with.code_words(0xabc, 1), None);
    }

    #[test]
    fn a_broken_pack_is_refused() {
        let mut bytes = pack(&[(1, 0, 1, b"x")]);
        assert!(index(&bytes[1..]).is_err());
        let n = bytes.len();
        bytes[n - 4] = 5;
        assert_eq!(index(&bytes), Err("the index does not end at the footer"));
        assert_eq!(index(b"SLPK\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0"), Err("an IR pack of another version"));
    }
}

//! The scenario info files: which file defines each scenario type.
//!
//! The title keeps its scenario types' definitions in data files, one per
//! kind (`data/scenario/info/sit`, `lean`, `stand`, `animals_bird`, ...),
//! PSIN payloads whose records of the definition's struct (a `Name` among
//! 128 bytes or more of members) name the types by hash. Their names come
//! from the native tables (`rpf9`, given the dictionary's names as extra
//! names), so they are read only with the reader's workspace set. The
//! file a type is defined in says what kind of activity it is where its
//! own name is not known (`activity.rs`). Measured on a dump: 1,277 of
//! the 1,638 types of the world's points, 54% of the points.

use std::path::{Path, PathBuf};

use crate::names::{Collector, Names, Source};
use crate::rpf9::{Archive, Reader};
use crate::schema::{hash, hash_lower, kind};

/// The folder of the files, as the reader names them.
const FOLDER: &str = "scenario/info/";

/// The definition's struct is at least this large.
const DEFINITION: u32 = 128;

/// The members of `archive` in the folder: their slots and their names.
fn in_folder(archive: &Archive, parent: &str, out: &mut Vec<(String, String)>) {
    for e in archive.entries() {
        let id = if parent.is_empty() { e.slot.to_string() } else { format!("{parent}/{}", e.slot) };
        if e.is_archive() {
            if let Ok(child) = archive.open_child(e.slot) {
                in_folder(&child, &id, out);
            }
        } else if let Ok(name) = archive.entry_name(e.slot)
            && name.contains(FOLDER)
        {
            out.push((id, name.to_owned()));
        }
    }
}

/// The name of a file without its folders and extension, in lower case.
fn stem(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.split_once('.').map_or(base, |(s, _)| s).to_ascii_lowercase()
}

/// The types the PSIN payload `bytes` defines.
pub fn defined(bytes: &[u8]) -> Vec<u32> {
    let Some(pso) = crate::pso::Pso::read(bytes) else {
        return Vec::new();
    };
    let name = hash("Name");
    let mut out = Vec::new();
    for s in pso.structs.iter().filter(|s| s.size >= DEFINITION) {
        let Some(m) = s.members.iter().find(|m| m.name == name && m.kind == kind::NAME) else {
            continue;
        };
        for (_, block) in pso.blocks.iter().filter(|b| b.0 == s.name) {
            for record in block.chunks_exact(s.size as usize) {
                let at = m.offset as usize;
                if let Some(word) = record.get(at..at + 4) {
                    out.push(u32::from_le_bytes([word[0], word[1], word[2], word[3]]));
                }
            }
        }
    }
    out
}

/// Which file defines each type, read from the archives `files` through
/// the reader of `workspace`: (type, the hash of the file's stem), sorted
/// by type (of two, one whose name tells the activity, else the first);
/// the stems are added to the names.
pub fn read(workspace: &Path, files: &[PathBuf], names: &mut Names) -> Vec<(u32, u32)> {
    let candidates: Vec<String> = names.dictionary.lower_names().map(str::to_owned).collect();
    let Ok(reader) = Reader::open_with(workspace, None, &candidates) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stems = Collector::default();
    for file in files {
        let Ok(archive) = reader.archive_at(file) else {
            continue;
        };
        let mut found = Vec::new();
        in_folder(&archive, "", &mut found);
        for (id, name) in found {
            let mut bytes = Vec::new();
            if !crate::sealed::read(&reader, file, &id, &mut bytes) {
                continue;
            }
            let stem = stem(&name);
            stems.add(&stem, Source::Member);
            let file_hash = hash_lower(&stem);
            // A file whose name tells the activity before one whose does not.
            let telling = crate::activity::of_name(&stem).is_some();
            out.extend(defined(&bytes).into_iter().map(|t| (t, !telling, file_hash)));
        }
    }
    names.dictionary.absorb(&stems.finish());
    out.sort_by_key(|r| (r.0, r.1));
    out.dedup_by_key(|r| r.0);
    out.into_iter().map(|(t, _, f)| (t, f)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_stem_is_its_name_without_folders_and_extension() {
        assert_eq!(stem("data/scenario/info/animals_Bird.#mt"), "animals_bird");
        assert_eq!(stem("sit"), "sit");
    }
}

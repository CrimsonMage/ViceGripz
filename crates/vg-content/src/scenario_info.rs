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
//! the 1,638 types of the world's points defined (54% of the points),
//! 1,599 defined or named (99.7%).
//!
//! A definition may also list **props** the title places at each of its
//! points ([`PointProp`]: pickups, litter, collectible cards, hoses,
//! things carried): 883 records of 851 types, 645 of them with points
//! (3,772 points), measured on a dump (the evaluator's interactables
//! note, 2a). Without them a point of these types showed only its
//! marker.

use std::path::{Path, PathBuf};

use crate::names::{Collector, Names, Source};
use crate::rpf9::{Archive, Reader};
use crate::schema::{hash, hash_lower, kind};

/// The folder of the files, as the reader names them.
const FOLDER: &str = "scenario/info/";

/// The definition's struct is at least this large.
const DEFINITION: u32 = 128;

/// A definition's list of props (an array of [`PointProp`] records; its
/// member's name is not known: found by its hash, read in the files).
const PROPS: u32 = 0x0458_3de9;
/// A prop record's model, and the key that names it where the model is
/// 0 (names not known; the key equals the model where both are set in
/// the files read).
const PROP_MODEL: u32 = 0x91b5_90b0;
const PROP_KEY: u32 = 0xe30a_73b2;

/// A model a scenario type places at each of its points: its name's hash,
/// where it stands from the point in the point's own frame (metres, the
/// point's heading turning it) and how it is turned from that frame
/// (degrees about x, y and z).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PointProp {
    /// The scenario type that places it.
    pub scenario: u32,
    pub model: u32,
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
}

/// The props the definitions of the PSIN payload `bytes` list.
pub fn props(bytes: &[u8]) -> Vec<PointProp> {
    use vg_game::pso::Pso;
    let Some(pso) = Pso::read(bytes) else {
        return Vec::new();
    };
    let Some(record) = pso.structs.iter().find(|s| s.members.iter().any(|m| m.name == PROP_MODEL)) else {
        return Vec::new();
    };
    let at_member = |name: u32| record.members.iter().find(|m| m.name == name).map(|m| m.offset);
    let (Some(model_at), key_at) = (at_member(PROP_MODEL), at_member(PROP_KEY)) else {
        return Vec::new();
    };
    let (offset_at, rotation_at) = (record.member("Offset").map(|m| m.offset), record.member("Rotation").map(|m| m.offset));
    let vec3 = |at: Option<usize>| -> [f32; 3] {
        let float = |at: usize| pso.u32_at(at).map(f32::from_bits);
        at.and_then(|at| Some([float(at)?, float(at + 4)?, float(at + 8)?])).unwrap_or_default()
    };
    let mut out = Vec::new();
    for definition in pso.structs.iter().filter(|s| s.size >= DEFINITION as usize) {
        let (Some(name), Some(list)) = (definition.member("Name"), definition.members.iter().find(|m| m.name == PROPS)) else {
            continue;
        };
        for at in pso.instances(definition) {
            let Some(scenario) = pso.u32_at(at + name.offset) else {
                continue;
            };
            for e in pso.array(at + list.offset, record.size) {
                let model = pso.u32_at(e + model_at).filter(|&m| m != 0).or_else(|| key_at.and_then(|k| pso.u32_at(e + k)));
                if let Some(model) = model.filter(|&m| m != 0) {
                    out.push(PointProp { scenario, model, offset: vec3(offset_at.map(|o| e + o)), rotation: vec3(rotation_at.map(|o| e + o)) });
                }
            }
        }
    }
    out
}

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
/// by type; the stems are added to the names. A type of `wanted` a file
/// does not define but names somewhere in its bytes (the mammals', whose
/// definitions are smaller) counts as of that file after those that
/// define it; of two files, one whose name tells the activity first. The
/// props the definitions list go to `props`, in the order of their types.
pub fn read(workspace: &Path, files: &[PathBuf], wanted: &std::collections::HashSet<u32>, names: &mut Names, props: &mut Vec<PointProp>) -> Vec<(u32, u32)> {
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
            let telling = u8::from(crate::activity::of_name(&stem).is_none());
            out.extend(defined(&bytes).into_iter().map(|t| (t, telling, file_hash)));
            props.extend(self::props(&bytes));
            let named = bytes.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).filter(|w| wanted.contains(w));
            out.extend(named.map(|t| (t, 2 + telling, file_hash)));
        }
    }
    names.dictionary.absorb(&stems.finish());
    props.sort_by_key(|p| p.scenario);
    props.dedup();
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

    /// A definition listing two of three records, its array's reference
    /// pointing into the middle of their block.
    #[test]
    fn a_definitions_props_are_read_with_their_offsets() {
        use crate::schema::hash;
        const VEC3: u8 = 0x32;
        let (definition, record) = (hash("made_up_definition"), hash("made_up_record"));
        let structs = vec![
            (definition, 384, vec![(hash("Name"), 8, 0x4a, 0), (PROPS, 192, 0x5c, record)]),
            (record, 112, vec![(PROP_KEY, 0, 0x4a, 0), (PROP_MODEL, 4, 0x4a, 0), (hash("Offset"), 32, VEC3, 0), (hash("Rotation"), 48, VEC3, 0)]),
        ];
        let mut defined = vec![0u8; 384];
        defined[8..12].copy_from_slice(&77u32.to_le_bytes());
        defined[192..196].copy_from_slice(&2u32.to_le_bytes());
        defined[200..208].copy_from_slice(&(2u64 | 112 << 20).to_le_bytes());
        let mut records = vec![0u8; 3 * 112];
        let floats = |values: [f32; 3]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        // The second record names its model by its key alone.
        records[112..116].copy_from_slice(&55u32.to_le_bytes());
        records[224 + 4..224 + 8].copy_from_slice(&66u32.to_le_bytes());
        records[224 + 32..224 + 44].copy_from_slice(&floats([0.0, 0.6, 0.9]));
        records[224 + 48..224 + 60].copy_from_slice(&floats([0.0, 0.0, -90.0]));
        let bytes = crate::pso::synthetic_of(&structs, &[(definition, defined), (record, records)]);
        let read = props(&bytes);
        assert_eq!(read.iter().map(|p| (p.scenario, p.model)).collect::<Vec<_>>(), vec![(77, 55), (77, 66)]);
        assert_eq!((read[1].offset, read[1].rotation), ([0.0, 0.6, 0.9], [0.0, 0.0, -90.0]));
    }
}

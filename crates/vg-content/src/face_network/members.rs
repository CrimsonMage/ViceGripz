//! Where a network head's members lie in its archive: the face graph
//! (`.#cg`), its weights (`.#cgc`), its face set-up (`.#fc`), and its
//! schemes (`.#cps`) with their formula graphs.
//!
//! The archive's native table (read through the owner's reader, `rpf9`,
//! where its workspace is set: `VG_RPF9_WORKSPACE`) names every member
//! by two hashes of its name: a 64-bit one, and the name's 32-bit hash
//! (the one a drawable dictionary keys its drawables by). A head's
//! members all carry its drawable's name (its 32-bit hash is the head
//! model's); a scheme's `.#cps`, `.#cg` and `.#cgc` the scheme's (its
//! 32-bit hash the one the `.#fc` and the `.#cps` state). A head's
//! drawable dictionary (`.#dd`) carries no 32-bit hash in the table, so
//! it is found by the 64-bit one its graph shares. The members of these
//! types are listed once per archive (the dictionaries only of the heads
//! with a graph), with the item of the scan each starts in, and kept in
//! the cache folder.

use std::path::Path;

use crate::rpf9;
use crate::scan::Item;

/// The member types listed, by their extensions.
pub const GRAPH: &str = "#cg";
pub const CONSTANTS: &str = "#cgc";
pub const SETUP: &str = "#fc";
pub const SCHEME: &str = "#cps";
pub const DRAWABLES: &str = "#dd";
const TYPES: [&str; 5] = [GRAPH, CONSTANTS, SETUP, SCHEME, DRAWABLES];

const MAGIC: &str = "VGFACEMEMBERS1";

/// One member: its names' hashes (the 32-bit one 0 where the table has
/// none), its type and the scan item it starts in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub hash64: u64,
    pub hash32: u32,
    pub extension: String,
    pub item: u32,
}

/// The members of an archive of the listed types.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Members {
    pub list: Vec<Member>,
}

impl Members {
    /// The item of the member of type `extension` whose name's 32-bit
    /// hash is `hash32` (the first listed).
    pub fn item(&self, hash32: u32, extension: &str) -> Option<u32> {
        self.list
            .iter()
            .find(|m| m.hash32 == hash32 && m.extension == extension)
            .map(|m| m.item)
    }

    /// The item of the member of type `extension` whose name's 64-bit
    /// hash is the one the member of type `of` and 32-bit hash `hash32`
    /// carries (a head's drawable dictionary, by its graph's).
    pub fn item_beside(&self, hash32: u32, of: &str, extension: &str) -> Option<u32> {
        let hash64 = self
            .list
            .iter()
            .find(|m| m.hash32 == hash32 && m.extension == of)?
            .hash64;
        self.list
            .iter()
            .find(|m| m.hash64 == hash64 && m.extension == extension)
            .map(|m| m.item)
    }

    /// Whether a member of type `extension` carries `hash32`.
    pub fn has(&self, hash32: u32, extension: &str) -> bool {
        self.item(hash32, extension).is_some()
    }

    fn text(&self) -> String {
        self.list
            .iter()
            .map(|m| {
                format!(
                    "{:016x} {:08x} {} {}\n",
                    m.hash64, m.hash32, m.extension, m.item
                )
            })
            .collect()
    }

    fn parse(body: &str) -> Members {
        let line = |l: &str| {
            let mut words = l.split(' ');
            Some(Member {
                hash64: u64::from_str_radix(words.next()?, 16).ok()?,
                hash32: u32::from_str_radix(words.next()?, 16).ok()?,
                extension: words.next()?.to_owned(),
                item: words.next()?.parse().ok()?,
            })
        };
        Members {
            list: body.lines().filter_map(line).collect(),
        }
    }
}

/// The members of `archive`'s table (down through its nested archives)
/// of the listed types, each as the item of `items` it starts in.
fn collect(archive: &rpf9::Archive, items: &[Item], out: &mut Vec<Member>) {
    for e in archive.entries() {
        if e.is_archive() {
            if let Ok(child) = archive.open_child(e.slot) {
                collect(&child, items, out);
            }
            continue;
        }
        let extension = e.type_extension();
        if !TYPES.contains(&extension.as_str()) {
            continue;
        }
        let (Some(hash64), Ok(outer)) = (e.name_hash64, archive.outer_offset(e.slot)) else {
            continue;
        };
        let hash32 = e.name_hash32.unwrap_or(0);
        // The item whose start lies in the member's stored bytes.
        let i = items.partition_point(|item| item.offset < outer);
        if items
            .get(i)
            .is_some_and(|item| item.offset < outer + e.stored.max(1))
        {
            out.push(Member {
                hash64,
                hash32,
                extension,
                item: i as u32,
            });
        }
    }
}

/// The face members of `archive` (whose scan is `items`), from the cache
/// or read through the reader's workspace and kept; empty where no
/// workspace is set or it does not open.
pub fn face_members(cache: &Path, archive: &Path, items: &[Item]) -> Members {
    let path = crate::cachekey::archive_file(cache, archive, "face-members");
    let stamp = format!("{MAGIC} {}", items.len());
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Some((head, body)) = text.split_once('\n')
        && head == stamp
    {
        return Members::parse(body);
    }
    let Some(workspace) = crate::sealed::workspace() else {
        return Members::default();
    };
    let Ok(table) = rpf9::Reader::open(&workspace).and_then(|r| r.archive_at(archive)) else {
        return Members::default();
    };
    let mut list = Vec::new();
    collect(&table, items, &mut list);
    let graphs: std::collections::HashSet<u64> = list
        .iter()
        .filter(|m| m.extension == GRAPH)
        .map(|m| m.hash64)
        .collect();
    list.retain(|m| m.extension != DRAWABLES || graphs.contains(&m.hash64));
    let members = Members { list };
    if crate::ensure_outside_repo(&path).is_ok() {
        let partial = path.with_extension("face-members-new");
        if std::fs::write(&partial, format!("{stamp}\n{}", members.text())).is_ok() {
            let _ = std::fs::rename(partial, &path);
        }
    }
    members
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_keep_through_their_text() {
        let members = Members {
            list: vec![
                Member {
                    hash64: 0x0123_4567_89ab_cdef,
                    hash32: 0x1000_2001,
                    extension: GRAPH.into(),
                    item: 7,
                },
                Member {
                    hash64: 0x0123_4567_89ab_cdef,
                    hash32: 0x1000_2001,
                    extension: CONSTANTS.into(),
                    item: 8,
                },
                Member {
                    hash64: 0x0fed_cba9_8765_4321,
                    hash32: 0x3000_4003,
                    extension: SCHEME.into(),
                    item: 90,
                },
                Member {
                    hash64: 0x0123_4567_89ab_cdef,
                    hash32: 0,
                    extension: DRAWABLES.into(),
                    item: 3,
                },
            ],
        };
        let read = Members::parse(&members.text());
        assert_eq!(read, members);
        assert_eq!(read.item(0x1000_2001, CONSTANTS), Some(8));
        assert!(read.has(0x3000_4003, SCHEME));
        assert!(!read.has(0x3000_4003, GRAPH));
        assert_eq!(read.item_beside(0x1000_2001, GRAPH, DRAWABLES), Some(3));
        assert_eq!(read.item_beside(0x3000_4003, GRAPH, DRAWABLES), None);
    }
}

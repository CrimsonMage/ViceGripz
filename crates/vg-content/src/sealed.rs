//! Directories the scan cannot load, read through the native tables.
//!
//! Some directories that describe entities and interiors (285 in the
//! world archive and the shared minigame pack of the dump surveyed) do
//! not load from the scan: what follows their first page is ciphered. The
//! owner's reader of the archives' native tables (`rpf9`) decodes them
//! as members of their archive; this module only asks it. With the
//! reader's workspace set (`VG_RPF9_WORKSPACE`, the folder whose `input`
//! holds the archives and the executable, as `vicegripz rpf9` takes), for
//! each archive (opened where it lies, `Reader::archive_at`) the directories with entities or interiors whose system
//! segment does not load are matched to the members they lie in, once,
//! and kept in the cache as (item, member) pairs; each opening of the
//! world decodes those members and reads them as the scan reads a
//! directory. What they hold carries the scan's item number, so it joins
//! the world as any other directory's contents (it cannot be edited in
//! place: its bytes in the archive are ciphered).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::rpf9::{Archive, Reader};
use crate::scan::{self, Item, Kind};
use crate::{Error, image, interior, world};

const MAGIC: &[u8; 8] = b"VVSEALD2";

/// The reader's workspace, if one is set and staged.
pub fn workspace() -> Option<PathBuf> {
    let at = PathBuf::from(std::env::var_os("VG_RPF9_WORKSPACE")?);
    at.join("input").is_dir().then_some(at)
}

/// The native table's extension of metadata members, and the largest
/// read (the vehicles' handling is 3.8 MB).
const METADATA: &str = "#mt";
const MAX_METADATA: u64 = 32 << 20;

/// Hands `found` every plain payload (`PSIN`) among the metadata members
/// of the archive at `path` and the archives within it, read through
/// the native tables: the model sets, the scenario info files and the
/// people's profiles are ciphered in the data archive, so the scan does
/// not find them as items.
pub fn each_payload(workspace: &Path, path: &Path, found: &mut dyn FnMut(&[u8])) {
    let Ok(reader) = Reader::open(workspace) else {
        return;
    };
    if let Ok(archive) = reader.archive_at(path) {
        payloads_in(&archive, found);
    }
}

fn payloads_in(archive: &Archive, found: &mut dyn FnMut(&[u8])) {
    for e in archive.entries() {
        if e.is_archive() {
            if let Ok(child) = archive.open_child(e.slot) {
                payloads_in(&child, found);
            }
            continue;
        }
        if e.resource_parts().is_some() || e.size > MAX_METADATA || e.type_extension() != METADATA {
            continue;
        }
        let mut bytes = Vec::new();
        if archive.copy_to(e.slot, &mut bytes).is_ok() && bytes.starts_with(b"PSIN") {
            found(&bytes);
        }
    }
}

/// The reader of the workspace and `archive` opened through its native
/// table ([`Reader::archive_at`]).
pub fn open(workspace: &Path, archive: &Path) -> Option<(Reader, Archive)> {
    let reader = Reader::open(workspace).ok()?;
    let opened = reader.archive_at(archive).ok()?;
    Some((reader, opened))
}

/// A member of the native table: where it lies in its archive, its slots
/// down from the archive's table (`a/b/c`) and, for a resource, its system
/// segment's size.
pub struct Member {
    pub outer: u64,
    pub stored: u64,
    pub id: String,
    pub system: Option<u64>,
}

/// Every member of `archive` (not the nested archives themselves), down
/// through its nested archives.
pub fn members(archive: &Archive, parent: &str, out: &mut Vec<Member>) {
    for e in archive.entries() {
        let id = if parent.is_empty() { e.slot.to_string() } else { format!("{parent}/{}", e.slot) };
        if e.is_archive() {
            if let Ok(child) = archive.open_child(e.slot) {
                members(&child, &id, out);
            }
        } else if let Ok(outer) = archive.outer_offset(e.slot) {
            out.push(Member { outer, stored: e.stored, id, system: e.resource_parts().map(|p| p.0) });
        }
    }
}

/// The bytes of the member `id` (its slots) of `archive`, decoded.
pub fn read(reader: &Reader, path: &Path, id: &str, out: &mut Vec<u8>) -> bool {
    let Ok(slots) = crate::rpf9::parse_slots(id) else {
        return false;
    };
    reader.archive_at(path).and_then(|a| a.descend(&slots)).and_then(|(a, slot)| a.copy_to(slot, out)).is_ok()
}

/// Whether a payload of the scan starts inside `m`.
pub fn scanned(starts: &[u64], m: &Member) -> bool {
    let i = starts.partition_point(|&s| s < m.outer);
    starts.get(i).is_some_and(|&s| s < m.outer + m.stored.max(1))
}

/// Whether the directory at `at` describes entities or interiors and its
/// system segment does not load from the scan.
fn sealed(bytes: &[u8], items: &[Item], at: usize) -> bool {
    let item = &items[at];
    if item.kind != Kind::Directory || !item.packed {
        return false;
    }
    let Ok(first) = scan::streams(bytes, &Item { count: 1, ..*item }) else {
        return false;
    };
    let head = first.first().map_or(&[][..], Vec::as_slice);
    let wanted = interior::has_interiors(head) == Some(true) || world::has_entities(head) == Some(true);
    wanted && !matches!(image::load_system(bytes, items, at), Ok(Some(_)))
}

/// The sealed directories of `archive` and the members they lie in:
/// (item, member id, system size), kept under `cache`.
fn list(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item], table: &Archive, progress: &mut dyn FnMut(usize) -> bool) -> Result<Option<Vec<(u32, String, u64)>>, Error> {
    let path = crate::cachekey::archive_file(cache, archive, "sealed");
    let (size, modified) = crate::cachekey::stamp(archive)?;
    let stamp = format!("{size} {modified} {}", items.len());
    if let Ok(text) = std::fs::read(&path)
        && let Some(rest) = text.strip_prefix(&MAGIC[..])
        && let Ok(text) = std::str::from_utf8(rest)
        && let Some((head, body)) = text.split_once('\n')
        && head == stamp
    {
        let rows = body.lines().filter_map(|l| {
            let mut w = l.split(' ');
            Some((w.next()?.parse().ok()?, w.next()?.to_owned(), w.next()?.parse().ok()?))
        });
        return Ok(Some(rows.collect()));
    }
    let mut found = Vec::new();
    for at in 0..items.len() {
        if at % 2_000 == 1_999 && !progress(at + 1) {
            return Ok(None);
        }
        if sealed(bytes, items, at) {
            found.push(at);
        }
    }
    // The table is walked only for an archive with sealed directories.
    let mut all = Vec::new();
    if !found.is_empty() {
        members(table, "", &mut all);
    }
    all.retain(|m| m.system.is_some());
    all.sort_by_key(|m| m.outer);
    let mut rows = Vec::new();
    for at in found {
        let offset = items[at].offset;
        let i = all.partition_point(|m| m.outer <= offset);
        if let Some(m) = i.checked_sub(1).map(|i| &all[i]).filter(|m| offset < m.outer + m.stored.max(1)) {
            rows.push((at as u32, m.id.clone(), m.system.unwrap_or(0)));
        }
    }
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(stamp.as_bytes());
    out.push(b'\n');
    for (at, id, system) in &rows {
        writeln!(out, "{at} {id} {system}")?;
    }
    std::fs::create_dir_all(cache)?;
    let temporary = path.with_extension(format!("sealed-new-{}", std::process::id()));
    std::fs::write(&temporary, out)?;
    std::fs::rename(temporary, path)?;
    Ok(Some(rows))
}

/// What the sealed directories of `archive` hold, added to its world
/// index and its interiors: how many directories were read. Nothing where
/// no workspace is set.
pub fn add(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item], index: &mut world::Index, inner: &mut interior::Index, progress: &mut dyn FnMut(usize) -> bool) -> Result<usize, Error> {
    let systems = systems(cache, archive, bytes, items, progress)?;
    for (at, system) in &systems {
        world::add_directory(system, *at as usize, index);
        if interior::add_directory(system, *at as usize, inner) {
            inner.counts.unreadable = inner.counts.unreadable.saturating_sub(1);
        }
    }
    Ok(systems.len())
}

/// The system segments of the sealed directories of `archive`, by their
/// items, as the reader decodes them; none where no workspace is set.
pub fn systems(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item], progress: &mut dyn FnMut(usize) -> bool) -> Result<Vec<(u32, Vec<u8>)>, Error> {
    let Some(workspace) = workspace() else {
        return Ok(Vec::new());
    };
    let Some((reader, table)) = open(&workspace, archive) else {
        return Ok(Vec::new());
    };
    let Some(rows) = list(cache, archive, bytes, items, &table, progress)? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (at, id, system) in rows {
        let mut bytes = Vec::new();
        if !read(&reader, archive, &id, &mut bytes) {
            continue;
        }
        bytes.truncate(system as usize);
        out.push((at, bytes));
    }
    Ok(out)
}

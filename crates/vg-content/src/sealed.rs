//! Directories the scan cannot load, read through the native tables.
//!
//! Some directories that describe entities and interiors (285 in the
//! world archive and the shared minigame pack of the dump surveyed) do
//! not load from the scan: what follows their first page is ciphered. The
//! owner's reader of the archives' native tables (`rpf9`) decodes them
//! as members of their archive; this module only asks it. For an archive
//! the reader's workspace stages (`VG_RPF9_WORKSPACE`, the folder whose
//! `input` holds the archives and the executable, as `vicegripz rpf9`
//! takes), the directories with entities or interiors whose system
//! segment does not load are matched to the members they lie in, once,
//! and kept in the cache as (item, member) pairs; each opening of the
//! world decodes those members and reads them as the scan reads a
//! directory. What they hold carries the scan's item number, so it joins
//! the world as any other directory's contents (it cannot be edited in
//! place: its bytes in the archive are ciphered).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::rpf9::{EntryId, Reader, Root};
use crate::scan::{self, Item, Kind};
use crate::{Error, image, interior, world};

const MAGIC: &[u8; 8] = b"VVSEALD1";

/// The reader's workspace, if one is set and staged.
pub fn workspace() -> Option<PathBuf> {
    let at = PathBuf::from(std::env::var_os("VG_RPF9_WORKSPACE")?);
    at.join("input").is_dir().then_some(at)
}

/// The root of the workspace that is `archive` (the same file), if any.
fn root_of(workspace: &Path, archive: &Path) -> Option<Root> {
    let archive = archive.canonicalize().ok()?;
    Root::ALL.into_iter().find(|r| workspace.join("input").join(r.relative_path()).canonicalize().ok().as_ref() == Some(&archive))
}

/// A member of the native table: where it lies in its root, its id and
/// its system segment's size.
struct Member {
    outer: u64,
    stored: u64,
    id: String,
    system: u64,
}

fn members(archive: &crate::rpf9::Archive, parent: &str, out: &mut Vec<Member>) {
    for e in archive.entries() {
        let id = format!("{parent}/{}", e.slot);
        if e.is_archive() {
            if let Ok(child) = archive.open_child(e.slot) {
                members(&child, &id, out);
            }
        } else if let (Some((system, _)), Ok(outer)) = (e.resource_parts(), archive.outer_offset(e.slot)) {
            out.push(Member { outer, stored: e.stored, id, system });
        }
    }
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
fn list(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item], reader: &Reader, root: Root, progress: &mut dyn FnMut(usize) -> bool) -> Result<Option<Vec<(u32, String, u64)>>, Error> {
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
    let mut all = Vec::new();
    members(&reader.archive(root).map_err(|e| Error::Unsupported(e.to_string()))?, root.alias(), &mut all);
    all.sort_by_key(|m| m.outer);
    let mut rows = Vec::new();
    for at in 0..items.len() {
        if at % 2_000 == 1_999 && !progress(at + 1) {
            return Ok(None);
        }
        if !sealed(bytes, items, at) {
            continue;
        }
        let offset = items[at].offset;
        let i = all.partition_point(|m| m.outer <= offset);
        if let Some(m) = i.checked_sub(1).map(|i| &all[i]).filter(|m| offset < m.outer + m.stored.max(1)) {
            rows.push((at as u32, m.id.clone(), m.system));
        }
    }
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(stamp.as_bytes());
    out.push(b'\n');
    for (at, id, system) in &rows {
        writeln!(out, "{at} {id} {system}")?;
    }
    std::fs::create_dir_all(cache)?;
    let temporary = path.with_extension("sealed-new");
    std::fs::write(&temporary, out)?;
    std::fs::rename(temporary, path)?;
    Ok(Some(rows))
}

/// What the sealed directories of `archive` hold, added to its world
/// index and its interiors: how many directories were read. Nothing where
/// no workspace is set or it does not stage this archive.
pub fn add(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item], index: &mut world::Index, inner: &mut interior::Index, progress: &mut dyn FnMut(usize) -> bool) -> Result<usize, Error> {
    let Some(workspace) = workspace() else {
        return Ok(0);
    };
    let Some(root) = root_of(&workspace, archive) else {
        return Ok(0);
    };
    let reader = Reader::open(&workspace).map_err(|e| Error::Unsupported(e.to_string()))?;
    let Some(rows) = list(cache, archive, bytes, items, &reader, root, progress)? else {
        return Ok(0);
    };
    let mut read = 0;
    for (at, id, system) in rows {
        let Ok(id) = id.parse::<EntryId>() else {
            continue;
        };
        let mut out = Vec::new();
        if reader.resolve(&id).and_then(|(a, slot)| a.copy_to(slot, &mut out)).is_err() {
            continue;
        }
        let system = &out[..(system as usize).min(out.len())];
        world::add_directory(system, at as usize, index);
        if interior::add_directory(system, at as usize, inner) {
            inner.counts.unreadable = inner.counts.unreadable.saturating_sub(1);
        }
        read += 1;
    }
    Ok(read)
}

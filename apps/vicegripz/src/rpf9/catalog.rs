//! Recursive native catalogs, entries found by name, and streaming payload
//! verification, over the staged roots or any RPF9 file.

use std::{
    io::{self, BufWriter, Write},
    path::PathBuf,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use vg_content::rpf9::{self, Archive, Entry, EntryId, Reader, Root};

/// Which archives a command reads: one staged root, any RPF9 file, or by
/// default every staged root.
#[derive(clap::Args, Default)]
pub(super) struct Scope {
    /// Restrict the command to this staged root archive.
    #[arg(long)]
    archive: Option<Root>,
    /// Read this RPF9 file instead of the staged roots, from anywhere.
    #[arg(long, conflicts_with = "archive")]
    file: Option<PathBuf>,
}

/// One archive a command starts from.
enum Source {
    Root(Root),
    File(PathBuf),
}

impl Source {
    fn open(&self, reader: &Reader) -> Result<Archive> {
        Ok(match self {
            Self::Root(root) => reader.archive(*root)?,
            Self::File(path) => reader.archive_at(path)?,
        })
    }

    /// The archive as rows name it.
    fn label(&self) -> String {
        match self {
            Self::Root(root) => root.relative_path().to_owned(),
            Self::File(path) => path.display().to_string(),
        }
    }

    /// What entry IDs start with: the root's alias, or nothing for a file,
    /// whose IDs are its slots alone (`read --file` takes them).
    fn prefix(&self) -> &'static str {
        match self {
            Self::Root(root) => root.alias(),
            Self::File(_) => "",
        }
    }
}

impl Scope {
    fn sources(&self) -> Vec<Source> {
        match (&self.file, self.archive) {
            (Some(path), _) => vec![Source::File(path.clone())],
            (None, Some(root)) => vec![Source::Root(root)],
            (None, None) => Root::ALL.into_iter().map(Source::Root).collect(),
        }
    }
}

/// The ID of the entry in `slot` below `parent`.
fn child_id(parent: &str, slot: usize) -> String {
    if parent.is_empty() {
        slot.to_string()
    } else {
        format!("{parent}/{slot}")
    }
}

#[derive(Serialize)]
struct Row<'a> {
    id: &'a str,
    archive: &'a str,
    nested_path: &'a [String],
    displayed_name: &'a str,
    name_resolved: bool,
    name_hash32: Option<String>,
    name_hash64: Option<String>,
    offset: u64,
    outer_offset: u64,
    stored_size: u64,
    decoded_size: u64,
    system_size: Option<u64>,
    graphics_size: Option<u64>,
    nested_archive: bool,
    traversal_error: Option<String>,
}

/// Prints a row per entry, at any depth, as JSON Lines; with `names`, only
/// the entries whose name hashes match one of them.
pub(super) fn list(reader: &Reader, scope: &Scope, names: &[String]) -> Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    for source in scope.sources() {
        let archive = source.open(reader)?;
        let label = source.label();
        eprintln!(
            "{label}: {} slots from the decrypted TOC",
            archive.entries().len()
        );
        let mut listing = Listing {
            label: &label,
            names,
            out: &mut out,
        };
        let result = listing.archive(&archive, source.prefix(), &mut Vec::new());
        if let Err(error) = result {
            if error.chain().any(closed_pipe) {
                return Ok(());
            }
            return Err(error);
        }
    }
    match out.flush() {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => Ok(result?),
    }
}

fn closed_pipe(error: &(dyn std::error::Error + 'static)) -> bool {
    let kind = error
        .downcast_ref::<io::Error>()
        .map(io::Error::kind)
        .or_else(|| error.downcast_ref::<serde_json::Error>()?.io_error_kind());
    kind == Some(io::ErrorKind::BrokenPipe)
}

/// What a listing writes, and where.
struct Listing<'a, W> {
    label: &'a str,
    /// Only entries matching one of these names are written, unless empty.
    names: &'a [String],
    out: &'a mut W,
}

impl<W: Write> Listing<'_, W> {
    fn archive(&mut self, archive: &Archive, parent: &str, path: &mut Vec<String>) -> Result<()> {
        let wanted: Option<Vec<usize>> = (!self.names.is_empty()).then(|| {
            self.names
                .iter()
                .flat_map(|name| archive.find(name))
                .collect()
        });
        for entry in archive.entries() {
            let id = child_id(parent, entry.slot);
            let child = entry.is_archive().then(|| archive.open_child(entry.slot));
            if wanted
                .as_ref()
                .is_none_or(|slots| slots.contains(&entry.slot))
            {
                let traversal_error = child
                    .as_ref()
                    .and_then(|child| child.as_ref().err())
                    .map(ToString::to_string);
                self.row(archive, entry, &id, path, traversal_error)?;
            }
            if let Some(Ok(child)) = child {
                path.push(archive.entry_name(entry.slot)?.to_owned());
                self.archive(&child, &id, path)?;
                path.pop();
            }
        }
        Ok(())
    }

    fn row(
        &mut self,
        archive: &Archive,
        entry: &Entry,
        id: &str,
        path: &[String],
        traversal_error: Option<String>,
    ) -> Result<()> {
        let resource = entry.resource_parts();
        serde_json::to_writer(
            &mut *self.out,
            &Row {
                id,
                archive: self.label,
                nested_path: path,
                displayed_name: archive.entry_name(entry.slot)?,
                name_resolved: archive.has_resolved_name(entry.slot)?,
                name_hash32: entry.name_hash32.map(|hash| format!("{hash:08x}")),
                name_hash64: entry.name_hash64.map(|hash| format!("{hash:016x}")),
                offset: entry.offset,
                outer_offset: archive.outer_offset(entry.slot)?,
                stored_size: entry.stored,
                decoded_size: entry.size,
                system_size: resource.map(|(system, _)| system),
                graphics_size: resource.map(|(_, graphics)| graphics),
                nested_archive: entry.is_archive(),
                traversal_error,
            },
        )?;
        self.out.write_all(b"\n")?;
        Ok(())
    }
}

#[derive(Default)]
struct Counts {
    entries: AtomicU64,
    bytes: AtomicU64,
    failures: AtomicU64,
}

impl Counts {
    fn failed(&self, id: &str, error: impl std::fmt::Display) {
        self.failures.fetch_add(1, Relaxed);
        eprintln!("{id}: {error}");
    }
}

fn verify_entry(archive: &Archive, parent: &str, entry: &Entry, counts: &Counts) {
    let id = child_id(parent, entry.slot);
    match archive.copy_to(entry.slot, &mut io::sink()) {
        Ok(written) if written == entry.size => {
            counts.bytes.fetch_add(written, Relaxed);
        }
        Ok(written) => counts.failed(
            &id,
            format_args!("read {written} bytes, expected {}", entry.size),
        ),
        Err(error) => counts.failed(&id, error),
    }
    let checked = counts.entries.fetch_add(1, Relaxed) + 1;
    if checked.is_multiple_of(20_000) {
        eprintln!(
            "{}: {checked} entries checked",
            parent.split('/').next().unwrap_or(parent)
        );
    }
    if entry.is_archive() {
        match archive.open_child(entry.slot) {
            Ok(child) => {
                for entry in child.entries() {
                    verify_entry(&child, &id, entry, counts);
                }
            }
            Err(error) => counts.failed(&id, error),
        }
    }
}

pub(super) fn verify(reader: &Reader, scope: &Scope) -> Result<()> {
    let mut failures = 0;
    for source in scope.sources() {
        let archive = source.open(reader)?;
        let counts = Counts::default();
        let next = AtomicUsize::new(0);
        let workers = std::thread::available_parallelism().map_or(1, |count| count.get().min(4));
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    while let Some(entry) = archive.entries().get(next.fetch_add(1, Relaxed)) {
                        verify_entry(&archive, source.prefix(), entry, &counts);
                    }
                });
            }
        });
        let failed = counts.failures.load(Relaxed);
        println!(
            "{}: {} entries, {} decoded bytes, {failed} failures",
            source.label(),
            counts.entries.load(Relaxed),
            counts.bytes.load(Relaxed)
        );
        failures += failed;
    }
    ensure!(failures == 0, "{failures} native RPF9 reads failed");
    Ok(())
}

/// The entry a `read` names.
pub(super) enum Target {
    /// An entry of a staged root, which may carry saved placement edits.
    Root(EntryId),
    /// An entry of a file given by `--file`: its archive and its slot.
    File(Archive, usize),
}

/// Resolves `read`'s entry: an ID, or the one entry matching `name` in the scope.
pub(super) fn target(
    reader: &Reader,
    scope: &Scope,
    id: Option<&str>,
    name: Option<&str>,
) -> Result<Target> {
    match (&scope.file, id, name) {
        (Some(path), Some(id), _) => {
            let slots = rpf9::parse_slots(id).context("with --file, the ID is its slots alone")?;
            let (archive, slot) = reader.archive_at(path)?.descend(&slots)?;
            Ok(Target::File(archive, slot))
        }
        (None, Some(id), _) => {
            let id: EntryId = id.parse()?;
            ensure!(
                scope.archive.is_none_or(|root| root == id.root()),
                "the ID {id} is not in --archive"
            );
            Ok(Target::Root(id))
        }
        (_, None, Some(name)) => target_by_name(reader, scope, name),
        (_, None, None) => bail!("give an entry ID or --name"),
    }
}

fn target_by_name(reader: &Reader, scope: &Scope, name: &str) -> Result<Target> {
    let mut found = Vec::new();
    for source in scope.sources() {
        for slots in find_slots(&source.open(reader)?, name)? {
            found.push((source.prefix(), child_id_of(source.prefix(), &slots), slots));
        }
    }
    let [(prefix, _, slots)] = found.as_slice() else {
        ensure!(!found.is_empty(), "no entry matches {name}");
        let ids: Vec<_> = found.iter().map(|(_, id, _)| id.as_str()).collect();
        bail!("{} entries match {name}: {}", ids.len(), ids.join(", "));
    };
    match (&scope.file, prefix.parse::<Root>()) {
        (Some(path), _) => {
            let (archive, slot) = reader.archive_at(path)?.descend(slots)?;
            Ok(Target::File(archive, slot))
        }
        (None, Ok(root)) => Ok(Target::Root(EntryId::new(root, slots.clone())?)),
        (None, Err(error)) => Err(error.into()),
    }
}

fn child_id_of(prefix: &str, slots: &[u32]) -> String {
    slots
        .iter()
        .fold(prefix.to_owned(), |id, &slot| child_id(&id, slot as usize))
}

/// The slot paths, at any depth, of the entries whose name hashes match `name`.
fn find_slots(archive: &Archive, name: &str) -> Result<Vec<Vec<u32>>> {
    let mut found = Vec::new();
    let mut slots = Vec::new();
    find_below(archive, name, &mut slots, &mut found)?;
    Ok(found)
}

fn find_below(
    archive: &Archive,
    name: &str,
    slots: &mut Vec<u32>,
    found: &mut Vec<Vec<u32>>,
) -> Result<()> {
    for slot in archive.find(name) {
        found.push([slots.as_slice(), &[slot as u32]].concat());
    }
    for entry in archive.entries().iter().filter(|entry| entry.is_archive()) {
        // A nested archive that cannot be opened is reported by `list`.
        let Ok(child) = archive.open_child(entry.slot) else {
            continue;
        };
        slots.push(entry.slot as u32);
        find_below(&child, name, slots, found)?;
        slots.pop();
    }
    Ok(())
}

/// Prints each path with its native 32-bit and 64-bit name hashes, tab separated.
pub(super) fn print_hashes(paths: &[String]) {
    for path in paths {
        println!(
            "{path}\t{:08x}\t{:016x}",
            rpf9::name_hash32(path),
            rpf9::name_hash64(path)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_ids_are_slots_alone_and_root_ids_start_with_the_alias() {
        assert_eq!(child_id_of("", &[3, 42]), "3/42");
        assert_eq!(child_id_of("levels", &[3, 42]), "levels/3/42");
        assert_eq!(rpf9::parse_slots("3/42").unwrap(), [3, 42]);
        assert!(rpf9::parse_slots("").is_err());
        assert!(rpf9::parse_slots("levels/3").is_err());
    }
}

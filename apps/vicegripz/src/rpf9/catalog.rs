//! Recursive native catalogs and streaming payload verification.

use std::{
    io::{self, BufWriter, Write},
    path::Path,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
};

use anyhow::{Result, ensure};
use serde::Serialize;
use vg_content::rpf9::{Archive, Entry, Reader, Root};

#[derive(Serialize)]
struct Row<'a> {
    id: &'a str,
    archive: &'static str,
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

fn roots(selected: &Option<Root>) -> &[Root] {
    if let Some(root) = selected {
        std::slice::from_ref(root)
    } else {
        &Root::ALL
    }
}

pub(super) fn list(workspace: &Path, selected: Option<Root>) -> Result<()> {
    let reader = Reader::open(workspace)?;
    let mut out = BufWriter::new(io::stdout().lock());
    for &root in roots(&selected) {
        let archive = reader.archive(root)?;
        eprintln!(
            "{}: {} slots from the decrypted TOC",
            root.relative_path(),
            archive.entries().len()
        );
        let result = list_archive(&archive, root, root.alias(), &mut Vec::new(), &mut out);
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

fn list_archive(
    archive: &Archive,
    root: Root,
    parent: &str,
    path: &mut Vec<String>,
    out: &mut impl Write,
) -> Result<()> {
    for entry in archive.entries() {
        let id = format!("{parent}/{}", entry.slot);
        let name = archive.entry_name(entry.slot)?;
        let child = entry.is_archive().then(|| archive.open_child(entry.slot));
        let traversal_error = child
            .as_ref()
            .and_then(|child| child.as_ref().err())
            .map(ToString::to_string);
        let resource = entry.resource_parts();
        serde_json::to_writer(
            &mut *out,
            &Row {
                id: &id,
                archive: root.relative_path(),
                nested_path: path,
                displayed_name: name,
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
        out.write_all(b"\n")?;
        if let Some(Ok(child)) = child {
            path.push(name.to_owned());
            list_archive(&child, root, &id, path, out)?;
            path.pop();
        }
    }
    Ok(())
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
    let id = format!("{parent}/{}", entry.slot);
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

pub(super) fn verify(workspace: &Path, selected: Option<Root>) -> Result<()> {
    let reader = Reader::open(workspace)?;
    let mut failures = 0;
    for &root in roots(&selected) {
        let archive = reader.archive(root)?;
        let counts = Counts::default();
        let next = AtomicUsize::new(0);
        let workers = std::thread::available_parallelism().map_or(1, |count| count.get().min(4));
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    while let Some(entry) = archive.entries().get(next.fetch_add(1, Relaxed)) {
                        verify_entry(&archive, root.alias(), entry, &counts);
                    }
                });
            }
        });
        let failed = counts.failures.load(Relaxed);
        println!(
            "{}: {} entries, {} decoded bytes, {failed} failures",
            root.relative_path(),
            counts.entries.load(Relaxed),
            counts.bytes.load(Relaxed)
        );
        failures += failed;
    }
    ensure!(failures == 0, "{failures} native RPF9 reads failed");
    Ok(())
}

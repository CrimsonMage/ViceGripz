//! On-demand access to native RPF9 entries and ViceGripz placement overlays.

mod catalog;
mod placements;
mod world_patches;

use std::{
    fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use vg_content::rpf9::{EntryId, Reader, Root};

const WORKSPACE: &str = "/mnt/data/rpf9-exports";
const MAX_WORLD_RESOURCE: u64 = 128 << 20;

#[derive(clap::Args)]
pub(crate) struct Arguments {
    /// Workspace containing the staged archives and ViceGripz overlays.
    #[arg(long, default_value = WORKSPACE, global = true)]
    workspace: PathBuf,
    /// Use the same patch folder as the World view for an already indexed map.
    #[arg(long, global = true)]
    world_patches: Option<PathBuf>,
    #[command(subcommand)]
    command: Operation,
}

#[derive(Subcommand)]
enum Operation {
    /// List entries in decrypted tables of contents, recursively, as JSON Lines.
    List {
        /// Restrict the catalog to this root archive.
        #[arg(long)]
        archive: Option<Root>,
    },
    /// Decode every member in the source archives and check its declared size.
    Verify {
        /// Restrict verification to this root archive.
        #[arg(long)]
        archive: Option<Root>,
    },
    /// Read one entry, including any saved placement edits.
    Read {
        id: EntryId,
        /// Save the bytes to a new file. Otherwise write to standard output.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Read the source entry with its original placement values.
        #[arg(long)]
        original: bool,
    },
    /// Print world placements, interior instances, and definitions in one entry.
    Inspect {
        id: EntryId,
        /// Show original placements.
        #[arg(long)]
        original: bool,
    },
    /// Save placement edits in a ViceGripz overlay.
    Edit {
        id: EntryId,
        #[command(flatten)]
        edit: placements::Change,
    },
}

fn overlay_path(workspace: &Path, id: &EntryId) -> PathBuf {
    workspace
        .join("overlays")
        .join(id.to_string())
        .with_extension("patch")
}

impl Arguments {
    pub(crate) fn run(self, cache: Option<&Path>) -> Result<()> {
        let workspace = &self.workspace;
        let world_patches = self.world_patches.as_deref();
        match self.command {
            Operation::List { archive } => catalog::list(workspace, archive),
            Operation::Verify { archive } => catalog::verify(workspace, archive),
            Operation::Read { id, out, original } => read(
                workspace,
                &id,
                out.as_deref(),
                original,
                world_patches,
                cache,
            ),
            Operation::Inspect { id, original } => {
                let mut resource = Resource::open(workspace, &id)?;
                if !original {
                    apply(&mut resource, workspace, &id, world_patches, cache)?;
                }
                placements::inspect(resource.system())
            }
            Operation::Edit { id, edit } => match world_patches {
                Some(dir) => {
                    world_patches::save(workspace, &id, edit, dir, &crate::items::cache(cache)?)
                }
                None => placements::save(workspace, &id, edit),
            },
        }
    }
}

fn read(
    workspace: &Path,
    id: &EntryId,
    out: Option<&Path>,
    original: bool,
    patches: Option<&Path>,
    cache: Option<&Path>,
) -> Result<()> {
    if let Some(out) = out {
        vg_content::ensure_outside_repo(out)?;
    }
    let overlay = overlay_path(workspace, id);
    if original || patches.is_none() && !overlay.try_exists()? {
        let (archive, slot) = Reader::open(workspace)?.resolve(id)?;
        return write_output(out, |writer| {
            archive.copy_to(slot, writer)?;
            Ok(())
        });
    }
    let mut resource = Resource::open(workspace, id)?;
    apply(&mut resource, workspace, id, patches, cache)?;
    write_output(out, |writer| Ok(writer.write_all(&resource.bytes)?))
}

fn write_output(
    out: Option<&Path>,
    write: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<()> {
    if let Some(out) = out {
        let mut output = temporary_for(out)?;
        let mut writer = BufWriter::with_capacity(256 * 1024, &mut output);
        write(&mut writer)?;
        writer.flush()?;
        drop(writer);
        output.persist_noclobber(out)?;
    } else {
        let mut writer = BufWriter::with_capacity(256 * 1024, io::stdout().lock());
        write(&mut writer)?;
        writer.flush()?;
    }
    Ok(())
}

fn apply(
    resource: &mut Resource,
    workspace: &Path,
    id: &EntryId,
    patches: Option<&Path>,
    cache: Option<&Path>,
) -> Result<()> {
    match patches {
        Some(dir) => {
            world_patches::apply(resource, workspace, id, dir, &crate::items::cache(cache)?)
        }
        None => resource.apply_overlay(&overlay_path(workspace, id), id),
    }
}

fn temporary_for(path: &Path) -> io::Result<tempfile::NamedTempFile> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    tempfile::NamedTempFile::new_in(parent)
}

struct Resource {
    bytes: Vec<u8>,
    system_size: usize,
    outer_offset: u64,
}

impl Resource {
    fn open(workspace: &Path, id: &EntryId) -> Result<Self> {
        let (archive, slot) = Reader::open(workspace)?.resolve(id)?;
        let entry = archive.entry(slot)?;
        let (system, graphics) = entry
            .resource_parts()
            .context("entry has no resource system segment")?;
        ensure!(
            system > 0 && system + graphics == entry.size && entry.size <= MAX_WORLD_RESOURCE,
            "invalid or oversized world resource {id}"
        );
        let mut bytes = Vec::with_capacity(entry.size as usize);
        archive.copy_to(slot, &mut bytes)?;
        Ok(Self {
            bytes,
            system_size: system as usize,
            outer_offset: archive.outer_offset(slot)?,
        })
    }

    fn system(&self) -> &[u8] {
        &self.bytes[..self.system_size]
    }
}

fn open_overlay(path: &Path) -> Result<Option<vg_content::patch::Patch>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(
            vg_content::patch::Patch::parse(&text).map_err(anyhow::Error::msg)?,
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_entry_ids_and_refuses_path_components() {
        let id: EntryId = "levels/003/42".parse().unwrap();
        assert_eq!(id.to_string(), "levels/3/42");
        assert!("levels/../42".parse::<EntryId>().is_err());
        assert!("/levels/42".parse::<EntryId>().is_err());
        assert_eq!(
            overlay_path(Path::new("testing"), &id),
            Path::new("testing/overlays/levels/3/42.patch")
        );
    }
}

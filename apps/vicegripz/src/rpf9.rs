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
use vg_content::rpf9::{EntryId, Reader};

use catalog::Scope;

const MAX_WORLD_RESOURCE: u64 = 128 << 20;

#[derive(clap::Args)]
pub(crate) struct Arguments {
    /// Workspace containing the staged archives and ViceGripz overlays
    /// (else `VG_RPF9_WORKSPACE`, as the window takes it).
    #[arg(long, env = "VG_RPF9_WORKSPACE", global = true)]
    workspace: Option<PathBuf>,
    /// Use the same patch folder as the World view for an already indexed map.
    #[arg(long, global = true)]
    world_patches: Option<PathBuf>,
    /// Read the archive keys from this executable instead of the workspace's.
    #[arg(long, global = true)]
    executable: Option<PathBuf>,
    /// A text file of candidate paths, one per line, to name entries with.
    /// A line only names an entry whose hashes it matches. May be repeated.
    #[arg(long, global = true)]
    names: Vec<PathBuf>,
    #[command(subcommand)]
    command: Operation,
}

#[derive(Subcommand)]
enum Operation {
    /// List entries in decrypted tables of contents, recursively, as JSON Lines.
    List {
        #[command(flatten)]
        scope: Scope,
    },
    /// Decode every member in the source archives and check its declared size.
    Verify {
        #[command(flatten)]
        scope: Scope,
    },
    /// List the entries, at any depth, whose name hashes match these paths.
    Find {
        /// Paths relative to their archive, with or without the extension.
        #[arg(required = true)]
        paths: Vec<String>,
        #[command(flatten)]
        scope: Scope,
    },
    /// Print the native 32-bit and 64-bit name hashes of these paths.
    Hash {
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Read one entry, including any saved placement edits.
    Read(ReadArgs),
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

/// The entry `read` reads, and where its bytes go.
#[derive(clap::Args)]
struct ReadArgs {
    /// The entry ID from `list`: `levels/3/42`, or only the slots
    /// (`3/42`) with `--file`. Leave it out to name the entry by `--name`.
    #[arg(required_unless_present = "name")]
    id: Option<String>,
    /// Read the entry whose name hashes match this path (see `find`).
    #[arg(long, conflicts_with = "id")]
    name: Option<String>,
    #[command(flatten)]
    scope: Scope,
    /// Save the bytes to a new file. Otherwise write to standard output.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Read the source entry with its original placement values.
    #[arg(long)]
    original: bool,
}

fn overlay_path(workspace: &Path, id: &EntryId) -> PathBuf {
    workspace
        .join("overlays")
        .join(id.to_string())
        .with_extension("patch")
}

/// Opens the reader with the chosen executable and the extra candidate names.
fn open_reader(
    workspace: &Path,
    executable: Option<&Path>,
    name_files: &[PathBuf],
) -> Result<Reader> {
    let mut names = Vec::new();
    for path in name_files {
        let text = fs::read_to_string(path)
            .with_context(|| format!("reading names from {}", path.display()))?;
        names.extend(
            text.lines()
                .filter(|line| !line.trim().is_empty())
                .map(String::from),
        );
    }
    Ok(Reader::open_with(workspace, executable, &names)?)
}

impl Arguments {
    // A flat dispatch over the subcommands; each `?` counts toward its score.
    pub(crate) fn run(self, cache: Option<&Path>) -> Result<()> {
        let Self {
            workspace,
            world_patches,
            executable,
            names,
            command,
        } = self;
        let workspace = &workspace.context("no workspace: pass --workspace or set VG_RPF9_WORKSPACE")?;
        let world_patches = world_patches.as_deref();
        let reader = || open_reader(workspace, executable.as_deref(), &names);
        match command {
            Operation::List { scope } => catalog::list(&reader()?, &scope, &[]),
            Operation::Verify { scope } => catalog::verify(&reader()?, &scope),
            Operation::Find { paths, scope } => catalog::list(&reader()?, &scope, &paths),
            Operation::Hash { paths } => {
                catalog::print_hashes(&paths);
                Ok(())
            }
            Operation::Read(args) => {
                read_command(&reader()?, workspace, args, world_patches, cache)
            }
            Operation::Inspect { id, original } => {
                let mut resource = Resource::open(&reader()?, &id)?;
                if !original {
                    apply(&mut resource, workspace, &id, world_patches, cache)?;
                }
                placements::inspect(resource.system())
            }
            Operation::Edit { id, edit } => {
                let reader = reader()?;
                match world_patches {
                    Some(dir) => world_patches::save(
                        &reader,
                        workspace,
                        &id,
                        edit,
                        dir,
                        &crate::items::cache(cache)?,
                    ),
                    None => placements::save(&reader, workspace, &id, edit),
                }
            }
        }
    }
}

/// Reads the entry `args` names: a root entry with its overlays, or a raw
/// entry of a file given by `--file`.
fn read_command(
    reader: &Reader,
    workspace: &Path,
    args: ReadArgs,
    patches: Option<&Path>,
    cache: Option<&Path>,
) -> Result<()> {
    let ReadArgs { id, name, scope, out, original } = args;
    match catalog::target(reader, &scope, id.as_deref(), name.as_deref())? {
        catalog::Target::Root(id) => {
            read(reader, workspace, &id, out.as_deref(), original, patches, cache)
        }
        // Overlays are kept per root entry ID; a file read is raw.
        catalog::Target::File(archive, slot) => write_output(out.as_deref(), |writer| {
            archive.copy_to(slot, writer)?;
            Ok(())
        }),
    }
}

fn read(
    reader: &Reader,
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
        let (archive, slot) = reader.resolve(id)?;
        return write_output(out, |writer| {
            archive.copy_to(slot, writer)?;
            Ok(())
        });
    }
    let mut resource = Resource::open(reader, id)?;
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
    fn open(reader: &Reader, id: &EntryId) -> Result<Self> {
        let (archive, slot) = reader.resolve(id)?;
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

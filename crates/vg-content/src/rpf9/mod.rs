//! Opens local RPF9 tables and streams their native entries.

mod cipher;
mod index;
mod names;
mod native;

use std::{
    fmt,
    io::Write,
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
};

use index::Storage;
use native::{Materials, NativeArchive, UNNAMED};

pub use index::NativeEntry as Entry;

/// Why an archive, a table, or one of its members could not be read.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Error(String);

/// One of the two native archives staged in the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    /// The archive of world levels.
    Levels,
    /// The shared minigame pack.
    Shared,
}

impl Root {
    /// The root archives in catalog order.
    pub const ALL: [Self; 2] = [Self::Levels, Self::Shared];

    /// The archive's path below the input directory.
    pub fn relative_path(self) -> &'static str {
        match self {
            Self::Levels => "levels.rpf",
            Self::Shared => "pack/shared_minigame000/shared_minigame000.rpf",
        }
    }

    /// The archive alias used in catalog IDs.
    pub fn alias(self) -> &'static str {
        match self {
            Self::Levels => "levels",
            Self::Shared => "shared_minigame000",
        }
    }
}

impl FromStr for Root {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Error> {
        Self::ALL
            .into_iter()
            .find(|id| {
                id.alias() == value
                    || id.relative_path() == value
                    || id.relative_path().rsplit('/').next() == Some(value)
            })
            .ok_or_else(|| Error(format!("unknown RPF9 root archive {value}")))
    }
}

/// A root archive alias and the sequence of native table slots down to its entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryId {
    root: Root,
    slots: Vec<u32>,
}

impl EntryId {
    /// The entry reached from a root archive through these table slots.
    pub fn new(root: Root, slots: Vec<u32>) -> Result<Self, Error> {
        check_slots(&slots)?;
        Ok(Self { root, slots })
    }

    /// The root archive of this entry.
    pub fn root(&self) -> Root {
        self.root
    }

    /// The table slots from the root archive down to the entry.
    pub fn slots(&self) -> &[u32] {
        &self.slots
    }
}

/// Parses `3/4/5`: the table slots from an archive down to one of its entries.
pub fn parse_slots(value: &str) -> Result<Vec<u32>, Error> {
    let slots = value
        .split('/')
        .map(str::parse)
        .collect::<Result<Vec<u32>, _>>()
        .map_err(|_| Error("expected decimal TOC slots".into()))?;
    check_slots(&slots)?;
    Ok(slots)
}

fn check_slots(slots: &[u32]) -> Result<(), Error> {
    if slots.is_empty() {
        return Err(Error("empty catalog ID".into()));
    }
    if slots.len() > usize::from(MAX_DEPTH) + 1 {
        return Err(Error("too many nested archive levels".into()));
    }
    Ok(())
}

/// The native 32-bit name hash of an entry name (case and slash folded).
pub fn name_hash32(name: &str) -> u32 {
    names::hash32(name.as_bytes())
}

/// The native 64-bit name hash of an entry name (case and slash folded).
/// Tables key their entries by this hash of the name, without the extension
/// when the extension names the entry's type.
pub fn name_hash64(name: &str) -> u64 {
    names::hash64(name.as_bytes())
}

impl FromStr for EntryId {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Error> {
        let (root, slots) = value
            .split_once('/')
            .ok_or_else(|| Error("expected an archive and TOC slots".into()))?;
        Ok(Self {
            root: root.parse()?,
            slots: parse_slots(slots)?,
        })
    }
}

impl fmt::Display for EntryId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.root.alias())?;
        for slot in &self.slots {
            write!(formatter, "/{slot}")?;
        }
        Ok(())
    }
}

const MAX_DEPTH: u8 = 16;
const MATERIALS_FILE: &str = "game_scarlett_master.exe";

/// On-demand reader for the staged archive set. Native materials are held in memory.
pub struct Reader {
    input: PathBuf,
    materials: Arc<Materials>,
}

impl Reader {
    /// Opens a workspace and loads its native runtime input.
    pub fn open(workspace: &Path) -> Result<Self, Error> {
        Self::open_with(workspace, None, &[])
    }

    /// Opens a workspace, reading the keys from `executable` when given
    /// instead of the workspace's own copy. `extra_names` are more candidate
    /// paths (`mount:/path` or plain names) for naming entries; like the
    /// executable's own strings, each is used only where its hashes match.
    pub fn open_with(
        workspace: &Path,
        executable: Option<&Path>,
        extra_names: &[String],
    ) -> Result<Self, Error> {
        let input = workspace.join("input");
        let executable = executable.map_or_else(|| input.join(MATERIALS_FILE), Path::to_path_buf);
        let materials = Materials::load(&executable, extra_names).map_err(Error)?;
        Ok(Self { input, materials })
    }

    /// Opens a root through its native table.
    pub fn archive(&self, root: Root) -> Result<Archive, Error> {
        self.archive_at(&self.input.join(root.relative_path()))
    }

    /// Opens any RPF9 file through its native table, wherever it lies.
    pub fn archive_at(&self, path: &Path) -> Result<Archive, Error> {
        let size = std::fs::metadata(path)
            .map_err(|error| Error(format!("opening {}: {error}", path.display())))?
            .len();
        Archive::open(path.to_path_buf(), 0, size, 0, &self.materials)
    }

    /// Opens the containing archive and resolves the final slot in an ID.
    pub fn resolve(&self, id: &EntryId) -> Result<(Archive, usize), Error> {
        self.archive(id.root)?.descend(&id.slots)
    }
}

/// One archive opened through its native table, at a 64-bit position in its root.
pub struct Archive {
    path: PathBuf,
    base: u64,
    depth: u8,
    native: NativeArchive,
}

impl Archive {
    fn open(
        path: PathBuf,
        base: u64,
        size: u64,
        depth: u8,
        materials: &Arc<Materials>,
    ) -> Result<Self, Error> {
        let native =
            NativeArchive::open(&path, base, size, materials.clone()).map_err(|reason| {
                Error(format!(
                    "opening native table at byte {base} in {}: {reason}",
                    path.display()
                ))
            })?;
        if depth == 0 && native.catalog.header[0x2e] == 0 {
            return Err(Error(format!("{} has no encrypted TOC", path.display())));
        }
        Ok(Self {
            path,
            base,
            depth,
            native,
        })
    }

    /// Entries in native table order.
    pub fn entries(&self) -> &[Entry] {
        &self.native.catalog.entries
    }

    /// The record for a slot in this table.
    pub fn entry(&self, slot: usize) -> Result<&Entry, Error> {
        self.entries().get(slot).ok_or_else(|| {
            Error(format!(
                "native table has no slot {slot} at byte {}",
                self.base
            ))
        })
    }

    /// Resolved path or slot-and-hash fallback for the entry.
    pub fn entry_name(&self, slot: usize) -> Result<&str, Error> {
        self.entry(slot)?;
        Ok(&self.native.paths[slot])
    }

    /// Whether an entry's name was resolved against its native name hashes.
    pub fn has_resolved_name(&self, slot: usize) -> Result<bool, Error> {
        Ok(!self
            .entry_name(slot)?
            .strip_prefix(UNNAMED)
            .is_some_and(|rest| rest.starts_with('/')))
    }

    /// The root-relative file position of an entry.
    pub fn outer_offset(&self, slot: usize) -> Result<u64, Error> {
        let entry = self.entry(slot)?;
        self.base
            .checked_add(entry.offset)
            .ok_or_else(|| Error("entry offset overflow".into()))
    }

    /// Opens the nested archives along `slots` and checks the last slot:
    /// the archive holding the entry, and the entry's slot in it.
    pub fn descend(self, slots: &[u32]) -> Result<(Self, usize), Error> {
        let (leaf, parents) = slots
            .split_last()
            .ok_or_else(|| Error("empty catalog ID".into()))?;
        let mut archive = self;
        for &slot in parents {
            archive = archive.open_child(slot as usize)?;
        }
        archive.entry(*leaf as usize)?;
        Ok((archive, *leaf as usize))
    }

    /// The slots of this table's entries whose name hashes match `name`,
    /// a path relative to the archive. The name may carry its extension.
    pub fn find(&self, name: &str) -> Vec<usize> {
        let matches = |entry: &&Entry| {
            names::candidate_keys(name, entry.type_id).any(|key| {
                entry.name_hash64 == Some(names::hash64(key.as_bytes()))
                    && entry
                        .name_hash32
                        .is_none_or(|hash| hash == names::hash32(key.as_bytes()))
            })
        };
        self.entries()
            .iter()
            .filter(matches)
            .map(|entry| entry.slot)
            .collect()
    }

    /// Opens a nested archive in place.
    pub fn open_child(&self, slot: usize) -> Result<Self, Error> {
        let entry = self.entry(slot)?;
        if !entry.is_archive() || entry.stored != entry.size || self.depth >= MAX_DEPTH {
            return Err(Error(format!(
                "slot {slot} cannot be opened as a nested RPF9"
            )));
        }
        Self::open(
            self.path.clone(),
            self.outer_offset(slot)?,
            entry.size,
            self.depth + 1,
            &self.native.materials,
        )
    }

    /// Streams one member's native decoded bytes to the writer.
    pub fn copy_to(&self, slot: usize, out: &mut dyn Write) -> Result<u64, Error> {
        let entry = self.entry(slot)?;
        self.native
            .copy_to(&self.path, self.base, entry, out)
            .map_err(|reason| Error(format!("reading {}: {reason}", self.native.paths[slot])))
    }
}

impl Entry {
    /// The extension the entry's type is shown with (`#dr`, `rpf`, ...).
    pub fn type_extension(&self) -> String {
        names::type_extension(self.type_id)
    }

    /// Whether this entry is a nested RPF9.
    pub fn is_archive(&self) -> bool {
        self.type_id == 0
    }

    /// Byte counts for the decoded system and graphics segments.
    pub fn resource_parts(&self) -> Option<(u64, u64)> {
        match self.storage {
            Storage::Resource {
                system_flags,
                graphics_flags,
            } => Some((
                u64::from(system_flags & 0x7fff_fff0),
                u64::from(graphics_flags & 0xffff_fff0),
            )),
            _ => None,
        }
    }
}

//! A file mapped read-only.

use std::path::{Path, PathBuf};

pub struct Mapped {
    path: PathBuf,
    map: memmap2::Mmap,
}

impl Mapped {
    pub fn open(path: &Path) -> std::io::Result<Mapped> {
        let file = std::fs::File::open(path)?;
        // SAFETY: the mapping is read-only and private to this process. The
        // dump's files are not written while a viewer runs (the title only
        // reads them); a file truncated underneath would fault, as it would
        // for any reader that maps.
        let map = unsafe { memmap2::Mmap::map(&file) }?;
        Ok(Mapped {
            path: path.to_path_buf(),
            map,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn bytes(&self) -> &[u8] {
        &self.map
    }

    /// Lets the pages of `len` bytes at `offset` go from this process's
    /// memory (they stay in the system's cache and are read again from
    /// there when touched): a pass over a whole archive does not keep
    /// what it has read resident. Unix only: elsewhere the system trims a
    /// mapping's pages from the process on its own.
    #[cfg(unix)]
    pub fn release(&self, offset: u64, len: u64) {
        let (Ok(offset), Ok(len)) = (usize::try_from(offset), usize::try_from(len)) else {
            return;
        };
        if offset.checked_add(len).is_none_or(|end| end > self.map.len()) || len == 0 {
            return;
        }
        // SAFETY: the mapping is read-only and backed by the file, so
        // dropping its pages loses nothing: a later read faults them in
        // again from the file. No reference into those pages is held
        // across this call by the callers (they copy what they unpack).
        let _ = unsafe { self.map.unchecked_advise_range(memmap2::UncheckedAdvice::DontNeed, offset, len) };
    }

    /// Nothing where pages cannot be handed back (see the Unix version).
    #[cfg(not(unix))]
    pub fn release(&self, _offset: u64, _len: u64) {}

    /// `len` bytes at `offset`, if the file holds them.
    pub fn range(&self, offset: u64, len: u64) -> Option<&[u8]> {
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(len).ok()?)?;
        self.map.get(start..end)
    }
}

/// A private copy of a file in memory: what is written to it stays in
/// this process and never reaches the file (pages are copied when first
/// written).
pub struct PrivateCopy {
    map: memmap2::MmapMut,
}

impl PrivateCopy {
    pub fn open(path: &Path) -> std::io::Result<PrivateCopy> {
        let file = std::fs::File::open(path)?;
        // SAFETY: as for `Mapped`; the mapping is copy-on-write, so the
        // file opened for reading only is not changed by writes to it.
        // No swap is reserved for it: only the pages written are copied.
        let map = unsafe { memmap2::MmapOptions::new().no_reserve_swap().map_copy(&file) }?;
        Ok(PrivateCopy { map })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.map
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.map
    }
}

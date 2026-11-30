//! Counts and sizes of a dump's files by kind, and of what the texture
//! databases hold. Reads headers and directories only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use vg_game::ttpf::{Codec, Shape};

use crate::archive;
use crate::textures::TextureFile;
use crate::{Error, Kind};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub count: u64,
    pub bytes: u64,
}

impl Count {
    fn add(&mut self, bytes: u64) {
        self.count += 1;
        self.bytes += bytes;
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextureStats {
    pub entries: u64,
    /// Entries by DXGI format, with the bytes they span unpacked.
    pub formats: BTreeMap<u32, Count>,
    pub shapes: BTreeMap<Shape, u64>,
    /// Chunks by codec, with their packed bytes.
    pub codecs: BTreeMap<Codec, Count>,
    /// Entries whose every mip has a known place.
    pub complete: u64,
    /// Entries of which only the base can be read.
    pub base_only: u64,
    /// Entries with no known layout, by reason.
    pub unreadable: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArchiveStats {
    /// Archives whose table of contents reads as noise (encrypted).
    pub noise_tables: u64,
    pub table_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    pub kinds: BTreeMap<Kind, Count>,
    pub textures: TextureStats,
    pub archives: ArchiveStats,
    /// Files that could not be read, with the reason.
    pub errors: Vec<(PathBuf, String)>,
}

impl TextureStats {
    pub fn add(&mut self, file: &TextureFile) {
        for chunk in &file.container().chunks {
            self.codecs
                .entry(chunk.codec)
                .or_default()
                .add(chunk.packed);
        }
        for entry in file.entries() {
            self.entries += 1;
            self.formats
                .entry(entry.format)
                .or_default()
                .add(entry.span);
            *self.shapes.entry(entry.shape).or_default() += 1;
            match file.plan(entry) {
                Ok(plan) if plan.complete => self.complete += 1,
                Ok(_) => self.base_only += 1,
                Err(e) => *self.unreadable.entry(e.to_string()).or_default() += 1,
            }
        }
    }
}

/// Every regular file under `dir` (links followed), sorted.
pub fn files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next)? {
            let path = entry?.path();
            let meta = std::fs::metadata(&path)?;
            if meta.is_dir() {
                pending.push(path);
            } else if meta.is_file() {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn add(stats: &mut Stats, path: &Path) -> Result<(), Error> {
    let size = std::fs::metadata(path)?.len();
    let kind = Kind::of_file(path)?;
    stats.kinds.entry(kind).or_default().add(size);
    match kind {
        Kind::Textures => stats.textures.add(&TextureFile::open(path)?),
        Kind::Archive => {
            let info = archive::info(path)?;
            stats.archives.noise_tables += u64::from(info.table_is_noise);
            stats.archives.table_bytes += info.table_bytes as u64;
        }
        Kind::Other => {}
    }
    Ok(())
}

pub fn gather(dir: &Path) -> Result<Stats, Error> {
    let mut stats = Stats::default();
    for path in files(dir)? {
        if let Err(e) = add(&mut stats, &path) {
            stats.errors.push((path, e.to_string()));
        }
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_counted_by_kind_and_bad_ones_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("a.bin"), [1; 10]).unwrap();
        std::fs::write(dir.path().join("sub/b.txt"), [2; 5]).unwrap();
        // Magic of a texture database, nothing behind it.
        std::fs::write(dir.path().join("sub/c.ttpf"), b"RDS5").unwrap();
        std::fs::write(dir.path().join("d.rpf"), b"9FPR\0\0").unwrap();
        std::fs::write(dir.path().join("empty"), []).unwrap();

        assert_eq!(files(dir.path()).unwrap().len(), 5);
        let stats = gather(dir.path()).unwrap();
        assert_eq!(
            stats.kinds[&Kind::Other],
            Count {
                count: 3,
                bytes: 15
            }
        );
        assert_eq!(stats.kinds[&Kind::Textures].count, 1);
        assert_eq!(stats.kinds[&Kind::Archive].bytes, 6);
        assert_eq!(stats.errors.len(), 2);
        assert_eq!(stats.textures.entries, 0);
    }
}

//! The names of what the cache folder keeps for an archive. They were
//! once a hash of the archive's whole path, so a dump folder moved or
//! renamed was scanned again from the start. Now they are a fingerprint
//! of the archive itself: its file name, size, time of last change and
//! first 4 KiB (an archive's header and the start of its table, which
//! differ from archive to archive), so the same file finds its indexes
//! wherever its folder lies. Files kept under the old names are still
//! found: the first time a new name is asked for and missing, the file
//! of the old name is linked to it (copied where a link cannot be made).

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The bytes of the start of an archive the fingerprint takes.
const HEAD: usize = 4096;

/// FNV-1a, 64 bits, carried on from `h`.
fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

/// The size and the time of last change (seconds) of a file.
pub fn stamp(path: &Path) -> std::io::Result<(u64, u64)> {
    let meta = std::fs::metadata(path)?;
    let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    Ok((meta.len(), modified))
}

/// The fingerprint of the file at `path`: its name, size, time of last
/// change and first bytes. `None` if it cannot be read. Kept per path
/// and stamp, so asking again reads nothing.
pub fn fingerprint(path: &Path) -> Option<u64> {
    static KNOWN: OnceLock<Mutex<HashMap<PathBuf, ((u64, u64), u64)>>> = OnceLock::new();
    let stamp = stamp(path).ok()?;
    let known = KNOWN.get_or_init(Mutex::default);
    if let Some(&(s, key)) = known.lock().ok()?.get(path)
        && s == stamp
    {
        return Some(key);
    }
    let mut head = Vec::with_capacity(HEAD);
    std::fs::File::open(path).ok()?.take(HEAD as u64).read_to_end(&mut head).ok()?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut h = fnv(FNV_START, name.as_bytes());
    h = fnv(h, &stamp.0.to_le_bytes());
    h = fnv(h, &stamp.1.to_le_bytes());
    h = fnv(h, &head);
    if let Ok(mut map) = known.lock() {
        map.insert(path.to_path_buf(), (stamp, h));
    }
    Some(h)
}

/// The key of the old names: a hash of the whole path.
pub fn legacy(path: &Path) -> u64 {
    let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    fnv(FNV_START, full.as_os_str().as_encoded_bytes())
}

/// Makes `new` the file `old` is, if `new` is missing and `old` is there:
/// a hard link, else a copy. Whether `new` is there afterwards.
pub fn adopt(old: &Path, new: &Path) -> bool {
    if new.exists() {
        return true;
    }
    if old == new || !old.is_file() {
        return false;
    }
    std::fs::hard_link(old, new).is_ok() || std::fs::copy(old, new).is_ok()
}

/// The file of an archive kept under `cache` with the ending `ending`
/// (`index`, `world`, `interiors`, ...), named `<archive's name>-<key>`;
/// one under the old name is linked to the new on the way.
pub fn archive_file(cache: &Path, archive: &Path, ending: &str) -> PathBuf {
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let named = |key: u64| cache.join(format!("{name}-{key:016x}.{ending}"));
    let old = named(legacy(archive));
    let Some(key) = fingerprint(archive) else {
        return old;
    };
    let new = named(key);
    adopt(&old, &new);
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made_up(path: &Path, bytes: &[u8], time: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(time)).unwrap();
    }

    #[test]
    fn a_renamed_folder_keeps_its_names_and_another_file_does_not_share_them() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("dump-a/x.rpf"), dir.path().join("dump-b/x.rpf"));
        made_up(&a, b"RPF9 one", 1_700_000_000);
        made_up(&b, b"RPF9 one", 1_700_000_000);
        let cache = dir.path().join("cache");
        assert_eq!(archive_file(&cache, &a, "index"), archive_file(&cache, &b, "index"));
        let c = dir.path().join("dump-b/y.rpf");
        made_up(&c, b"RPF9 one", 1_700_000_000);
        assert_ne!(archive_file(&cache, &a, "index"), archive_file(&cache, &c, "index"));
        let d = dir.path().join("dump-c/x.rpf");
        made_up(&d, b"RPF9 two", 1_700_000_000);
        assert_ne!(archive_file(&cache, &a, "index"), archive_file(&cache, &d, "index"));
    }

    #[test]
    fn a_file_under_the_old_name_is_found_under_the_new() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("dump/x.rpf");
        made_up(&archive, b"RPF9 made up", 1_700_000_000);
        let cache = dir.path().join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let old = cache.join(format!("x.rpf-{:016x}.world", legacy(&archive)));
        std::fs::write(&old, b"kept").unwrap();
        let new = archive_file(&cache, &archive, "world");
        assert_ne!(new, old);
        assert_eq!(std::fs::read(&new).unwrap(), b"kept");
        // Nothing under the old name: nothing made.
        assert!(!archive_file(&cache, &archive, "index").exists());
    }
}

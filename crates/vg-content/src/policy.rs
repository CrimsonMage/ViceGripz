//! The asset-policy guard at run time: whatever is made from a dump
//! (indexes, exports, pictures) is never written inside a ViceGripz source
//! tree, so it cannot end up committed. A source tree is any folder with
//! the [`ROOT_MARKER`] file in it; the rest of the policy is in
//! CONTRIBUTING.md.

use std::path::{Path, PathBuf};

/// The file that marks the top of a ViceGripz source tree.
pub const ROOT_MARKER: &str = ".vicegripz-root";

/// Why a path may not be written.
#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
    /// The path lies in the source tree whose top is `root`.
    #[error(
        "{} is inside the ViceGripz source tree at {}; data made from a dump \
         is kept outside it (CONTRIBUTING.md)",
        path.display(),
        root.display()
    )]
    InsideRepo { path: PathBuf, root: PathBuf },
    /// The path could not be resolved to check it.
    #[error("cannot check {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Fails if `path`, a file or folder that may not exist yet, lies inside a
/// ViceGripz source tree: if a folder above it, as written or with links
/// resolved, holds the [`ROOT_MARKER`] file.
pub fn ensure_outside_repo(path: &Path) -> Result<(), PolicyError> {
    let io_error = |source| PolicyError::Io {
        path: path.to_path_buf(),
        source,
    };
    let absolute = std::path::absolute(path).map_err(io_error)?;
    let resolved = resolve_existing(&absolute).map_err(io_error)?;
    for candidate in [&absolute, &resolved] {
        if let Some(root) = tree_root(candidate) {
            return Err(PolicyError::InsideRepo {
                path: path.to_path_buf(),
                root,
            });
        }
    }
    Ok(())
}

/// `path` with links resolved as far as it exists; the parts that do not
/// exist yet are kept as written.
fn resolve_existing(path: &Path) -> std::io::Result<PathBuf> {
    let mut missing = Vec::new();
    let mut existing = path;
    while !existing.exists() {
        let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
            break;
        };
        missing.push(name.to_owned());
        existing = parent;
    }
    let mut resolved = existing.canonicalize()?;
    resolved.extend(missing.iter().rev());
    Ok(resolved)
}

/// The nearest folder at or above `path` that holds the marker.
fn tree_root(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|folder| folder.join(ROOT_MARKER).is_file())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary source tree with an `out` folder in it.
    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(ROOT_MARKER), "marker").unwrap();
        std::fs::create_dir(dir.path().join("out")).unwrap();
        dir
    }

    #[test]
    fn paths_in_a_source_tree_are_refused() {
        let dir = tree();
        let refused = |p: PathBuf| matches!(ensure_outside_repo(&p), Err(PolicyError::InsideRepo { .. }));
        assert!(refused(dir.path().join("out")));
        assert!(refused(dir.path().join("out/new/deeper/file.png")));
        assert!(refused(dir.path().to_path_buf()));
    }

    #[test]
    fn paths_outside_are_allowed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(ensure_outside_repo(&dir.path().join("exports/a.glb")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_into_a_source_tree_is_refused() {
        let repo = tree();
        let elsewhere = tempfile::tempdir().unwrap();
        let link = elsewhere.path().join("shortcut");
        std::os::unix::fs::symlink(repo.path().join("out"), &link).unwrap();
        assert!(matches!(
            ensure_outside_repo(&link.join("file.png")),
            Err(PolicyError::InsideRepo { .. })
        ));
    }
}

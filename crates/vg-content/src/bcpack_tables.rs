//! Which BCPack tables decoding uses: the ones built into `vg-formats`,
//! or a file named by `$VG_BCPACK_TABLES` over them.

use std::path::PathBuf;

use vg_formats::bcpack::{Error, Tables};

/// Environment variable naming a table file to use over the built-in one.
pub const TABLES_ENV: &str = "VG_BCPACK_TABLES";

/// The table file named by `$VG_BCPACK_TABLES`, if any.
pub fn path() -> Option<PathBuf> {
    std::env::var_os(TABLES_ENV).map(PathBuf::from)
}

/// The tables: from the file in `$VG_BCPACK_TABLES` when it is set, else
/// the built-in ones.
pub fn load() -> Result<Tables, Error> {
    match path() {
        Some(path) => {
            let file = std::fs::read(path).map_err(|_| Error::Tables("cannot read the file"))?;
            Tables::from_bytes(&file)
        }
        None => Tables::builtin(),
    }
}

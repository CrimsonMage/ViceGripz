//! Where the BCPack table file lives, and reading it.
//!
//! The decoder in `vg-formats` takes the tables as bytes; finding the file
//! is this crate's part. The file is the user's own and never ships with
//! ViceGripz.

use std::path::PathBuf;

use vg_formats::bcpack::{Error, Tables};

/// Environment variable naming the table file, over the default place.
pub const TABLES_ENV: &str = "VG_BCPACK_TABLES";
/// The table file's place under the user's home directory.
const TABLES_PATH: &str = ".local/share/vicegripz/bcpack-tables.bin";

/// Where the table file is looked for: `$VG_BCPACK_TABLES`, or else
/// `~/.local/share/vicegripz/bcpack-tables.bin`.
pub fn path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(TABLES_ENV) {
        return Some(PathBuf::from(path));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(TABLES_PATH))
}

/// Reads and checks the table file from [`path`].
pub fn load() -> Result<Tables, Error> {
    let path = path().ok_or(Error::Tables("no path (set VG_BCPACK_TABLES)"))?;
    let file = std::fs::read(path).map_err(|_| Error::Tables("cannot read the file"))?;
    Tables::from_bytes(&file)
}

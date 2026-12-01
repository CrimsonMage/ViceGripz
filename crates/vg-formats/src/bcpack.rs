//! BCPack: the console's lossless packing of BC block streams.
//!
//! A packed chunk decodes to a known number of bytes of BC blocks (the
//! container gives it), in the order they lie in GPU memory. Decoding has
//! two layers:
//!
//! - `entropy`: the chunk's bytes to lanes of symbols, one symbol per
//!   lane for every 8 output bytes. Each lane is a chain of rANS records
//!   under static models (`model`), and the lanes share the stream by
//!   the rules of a fixed hardware scheduler.
//! - block assembly: the lanes to blocks. Every block refers back to an
//!   earlier block of the chunk and codes its endpoints as deltas from
//!   that block's. `blocks` handles BC1, BC3, BC4 and BC5, whose
//!   selectors go through code tables; `bc7` and `bc6` (with what they
//!   share in `modal`) handle the modal formats, whose indices are
//!   deltas too.
//!
//! Some of the format's constants (code tables, the history that stands
//! in for the blocks before a chunk) are not in this repository: they are
//! read at run time from a file the user supplies ([`Tables::builtin`],
//! layout in `tables`).
//!
//! The record format, the rANS coder, the model law, the scheduler and the
//! BC1 block layout are as described in Tim0219800's `bcpack-decoder`
//! specification (MIT); the record header and the model tables agree with
//! Microsoft's MIT-licensed `silicon-rans` sample decoder. The block
//! layouts of the other formats and the table file's layout were worked
//! out from data.

mod bc6;
mod bc7;
mod blocks;
mod entropy;
mod modal;
mod model;
mod tables;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use blocks::Lanes;
use entropy::LaneModels;
use model::Models;
use tables::FormatTables;

/// Environment variable naming the table file, over the default place.
pub const TABLES_ENV: &str = "VG_BCPACK_TABLES";
/// The table file's place under the user's data directory.
const TABLES_PATH: &str = ".local/share/vicegripz/bcpack-tables.bin";

/// Output bytes per lane symbol.
const UNIT_BYTES: usize = 8;

/// Why a BCPack chunk could not be unpacked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The stream ends before every lane has its symbols.
    Truncated,
    /// The stream breaks the format.
    Corrupt(&'static str),
    /// Something this decoder does not handle.
    Unsupported(&'static str),
    /// The table file is missing or not the expected one.
    Tables(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Truncated => write!(f, "the stream ends early"),
            Error::Corrupt(what) => write!(f, "corrupt stream: {what}"),
            Error::Unsupported(what) => write!(f, "not supported: {what}"),
            Error::Tables(what) => write!(f, "table file: {what}"),
        }
    }
}

impl std::error::Error for Error {}

/// Everything decoding needs besides the chunk: the generated probability
/// models and the tables read from the user's file.
#[derive(Debug, Clone)]
pub struct Tables {
    lanes: LaneModels,
    formats: FormatTables,
    bc6_history: Vec<bc6::State>,
    bc7: bc7::Bc7Tables,
}

impl Tables {
    /// Reads the table file from `$VG_BCPACK_TABLES`, or else from
    /// `~/.local/share/vicegripz/bcpack-tables.bin`.
    pub fn builtin() -> Result<Tables, Error> {
        let path = tables_path().ok_or(Error::Tables("no path (set VG_BCPACK_TABLES)"))?;
        let file = std::fs::read(path).map_err(|_| Error::Tables("cannot read the file"))?;
        Tables::from_bytes(&file)
    }

    /// The tables from the table file's bytes.
    pub fn from_bytes(file: &[u8]) -> Result<Tables, Error> {
        let models = Models::new();
        tables::check(file, &models)?;
        Ok(Tables {
            lanes: LaneModels::new(&models),
            formats: tables::parse(file),
            bc6_history: bc6::parse_history(file)?,
            bc7: bc7::parse_tables(file)?,
        })
    }
}

/// Where [`Tables::builtin`] looks for the table file.
pub fn tables_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(TABLES_ENV) {
        return Some(PathBuf::from(path));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(TABLES_PATH))
}

/// One format's lane widths and block size.
struct Format {
    widths: &'static [u32],
    block_bytes: usize,
}

/// Each format's lane widths (as Tim0219800's specification lists them;
/// every chunk of the data decodes with them) and block size.
fn format(bc: u8) -> Option<Format> {
    let (widths, block_bytes): (&'static [u32], usize) = match bc {
        1 => (&[8, 8, 5, 6, 5, 5, 6, 5, 8, 8, 8, 8], 8),
        3 => (&[4, 4, 8, 6, 6, 6, 6, 5, 6, 5, 8, 8], 16),
        4 => (&[8, 8, 8, 8, 6, 6, 6, 6, 6, 6, 6, 6], 8),
        5 => (&[4, 4, 8, 8, 6, 6, 6, 6, 6, 6, 6, 6], 16),
        6 => (&[4, 4, 8, 8, 8, 5, 5, 5, 6, 6, 6, 8, 8, 8, 8, 5], 16),
        7 => (&[4, 4, 8, 8, 8, 8, 8, 7, 7, 5, 6, 8, 8, 8, 8, 5], 16),
        _ => return None,
    };
    Some(Format {
        widths,
        block_bytes,
    })
}

/// Unpacks one chunk of BC format `bc` (1, 3, 4, 5, 6 or 7) into `dst`,
/// whose length is the chunk's unpacked size.
pub fn decode(bc: u8, src: &[u8], dst: &mut [u8], tables: &Tables) -> Result<(), Error> {
    let format = format(bc).ok_or(Error::Unsupported("BC format number"))?;
    if dst.is_empty() {
        return Ok(());
    }
    if !dst.len().is_multiple_of(format.block_bytes) {
        return Err(Error::Unsupported(
            "an output size that is not whole blocks",
        ));
    }
    let units = dst.len() / UNIT_BYTES;
    let rows = entropy::decode_rows(src, format.widths, units, &tables.lanes)?;
    let lanes = Lanes { rows: &rows, units };
    match bc {
        1 => blocks::bc1(&lanes, &tables.formats, dst),
        3 => blocks::bc3(&lanes, &tables.formats, dst),
        4 => blocks::bc4(&lanes, &tables.formats, dst),
        5 => blocks::bc5(&lanes, &tables.formats, dst),
        6 => bc6::decode(&lanes, &tables.bc6_history, dst),
        _ => bc7::decode(&lanes, &tables.bc7, dst),
    }
}

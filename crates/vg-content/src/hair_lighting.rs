//! The tables the title's hair lighting (`TL_PS_PBR_MATERIAL_HAIR`)
//! reads, as the dump keeps them: four float textures of the graphics
//! texture database (`data/ttdb/graphics/ttdb_graphics.ttpf`). The
//! database holds no names, so each is known by its shape and format,
//! which no other texture there shares (and which match how the lighting
//! program reads it):
//!
//! - the **longitudinal lobes**: a volume of 32 × 32 × 32 half-float
//!   RGBA, read at the sines of the light's and the eye's angles to the
//!   strand and the roughness; R, TT, TRT and the rest;
//! - the **azimuthal lobes**: a volume of 32 × 64 × 32 half-float RGBA,
//!   read at `|sin|^3` of the eye's angle, the azimuth's cosine in two
//!   stacked tables and the offset across the fibre; R, TT, TRT;
//! - the **fibre's surface**: 256 × 2 half-float RGBA, read at the
//!   squared sine of the eye's angle: Fresnel terms and the path through
//!   the fibre;
//! - the **scattering's colour**: a volume of 256 × 32 × 8 half floats
//!   (one channel), read per colour channel at the hair's colour, the
//!   share passed on through the hair and the roughness.
//!
//! The texels are handed over as stored (half floats), for the renderer
//! to upload as they are.

use std::path::Path;

use vg_game::ttpf::{Entry, Shape};

use crate::Error;
use crate::textures::TextureFile;

/// The graphics texture database, under a dump's folder.
pub const DATABASE: &str = "data/ttdb/graphics/ttdb_graphics.ttpf";

/// DXGI's four-channel and one-channel half-float formats.
const RGBA_HALF: u32 = 10;
const R_HALF: u32 = 54;

/// One table: its size in texels (width, height, depth), its DXGI format
/// and its texels untiled, rows tight, layers one after another.
#[derive(Debug, Clone)]
pub struct Table {
    pub size: [u32; 3],
    pub format: u32,
    pub texels: Vec<u8>,
}

/// The hair lighting's four tables.
#[derive(Debug, Clone)]
pub struct HairTables {
    pub longitudinal: Table,
    pub azimuthal: Table,
    pub surface: Table,
    pub scattering: Table,
}

/// What a table looks like: its size and format, and whether it is a
/// volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Signature {
    size: [u32; 3],
    format: u32,
    volume: bool,
}

const LONGITUDINAL: Signature = Signature { size: [32, 32, 32], format: RGBA_HALF, volume: true };
const AZIMUTHAL: Signature = Signature { size: [32, 64, 32], format: RGBA_HALF, volume: true };
const SURFACE: Signature = Signature { size: [256, 2, 1], format: RGBA_HALF, volume: false };
const SCATTERING: Signature = Signature { size: [256, 32, 8], format: R_HALF, volume: true };

fn signature(entry: &Entry) -> Signature {
    Signature { size: [entry.width, entry.height, entry.depth], format: entry.format, volume: entry.shape == Shape::Volume }
}

/// The one entry of `entries` that looks like `wanted`.
fn only<'a>(entries: &'a [Entry], wanted: Signature, what: &str) -> Result<&'a Entry, Error> {
    let mut found = entries.iter().filter(|e| signature(e) == wanted);
    match (found.next(), found.next()) {
        (Some(entry), None) => Ok(entry),
        (None, _) => Err(Error::Unsupported(format!("no {what} table in the graphics texture database"))),
        (Some(_), Some(_)) => Err(Error::Unsupported(format!("more than one {what} table in the graphics texture database"))),
    }
}

/// Reads the four tables from the dump at `dump`.
pub fn read(dump: &Path) -> Result<HairTables, Error> {
    let file = TextureFile::open(&dump.join(DATABASE))?;
    let table = |wanted: Signature, what: &str| -> Result<Table, Error> {
        let entry = only(file.entries(), wanted, what)?;
        Ok(Table { size: wanted.size, format: wanted.format, texels: file.texels(entry, 0)? })
    };
    Ok(HairTables {
        longitudinal: table(LONGITUDINAL, "longitudinal")?,
        azimuthal: table(AZIMUTHAL, "azimuthal")?,
        surface: table(SURFACE, "fibre surface")?,
        scattering: table(SCATTERING, "scattering colour")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(size: [u32; 3], format: u32, shape: Shape) -> Entry {
        Entry { id: 0, width: size[0], height: size[1], base_mips: 1, streamed_mips: 0, format, depth: size[2], shape, address: 0, span: 0, raw: [0; 2] }
    }

    #[test]
    fn a_table_is_known_by_its_shape_alone_and_only_once() {
        let entries = [entry([32, 64, 32], RGBA_HALF, Shape::Volume), entry([32, 32, 32], RGBA_HALF, Shape::Volume), entry([32, 32, 1], RGBA_HALF, Shape::Flat)];
        assert_eq!(only(&entries, LONGITUDINAL, "l").unwrap().height, 32);
        assert_eq!(only(&entries, AZIMUTHAL, "a").unwrap().height, 64);
        assert!(only(&entries, SCATTERING, "s").is_err());
        let twice = [entries[0], entries[0]];
        assert!(only(&twice, AZIMUTHAL, "a").is_err());
    }

    #[test]
    #[ignore = "needs a dump: VG_DUMP"]
    fn the_dumps_tables_are_found_and_whole() {
        let dump = std::env::var("VG_DUMP").expect("VG_DUMP");
        let tables = read(Path::new(&dump)).expect("tables");
        for table in [&tables.longitudinal, &tables.azimuthal, &tables.surface, &tables.scattering] {
            let channels = if table.format == R_HALF { 1 } else { 4 };
            assert_eq!(table.texels.len(), (table.size.iter().product::<u32>() * channels * 2) as usize);
        }
    }
}

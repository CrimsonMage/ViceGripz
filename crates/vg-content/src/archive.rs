//! What is plain of an archive (`vg_game::rpf`): its header, and how
//! its table of contents reads. Only the header and the table are read.

use std::io::Read;
use std::path::Path;

use vg_game::rpf::{HEADER, Header, Plainness};

use crate::Error;

#[derive(Debug, Clone, PartialEq)]
pub struct ArchiveInfo {
    /// The file's size in bytes.
    pub size: u64,
    pub header: Header,
    /// Bytes of the table of contents.
    pub table_bytes: usize,
    pub table: Plainness,
    /// The table reads as noise: it is not plain (encrypted), and entries
    /// cannot be listed.
    pub table_is_noise: bool,
}

/// Tables are tens of KiB; a header that asks for more is not believed.
const MAX_TABLE: usize = 64 << 20;

pub fn info(path: &Path) -> Result<ArchiveInfo, Error> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut head = [0u8; HEADER];
    file.read_exact(&mut head)?;
    let header = Header::parse(&head)?;
    let table_bytes = header.table().len();
    if table_bytes > MAX_TABLE || header.data_start as u64 > size {
        return Err(Error::Corrupt(
            "the table of contents lies outside the file",
        ));
    }
    let mut table = vec![0u8; table_bytes];
    file.read_exact(&mut table)?;
    let plainness = Plainness::of(&table);
    Ok(ArchiveInfo {
        size,
        header,
        table_bytes,
        table: plainness,
        table_is_noise: plainness.is_noise(table_bytes),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use vg_game::rpf::MAGIC;

    fn archive(table: &[u8]) -> tempfile::NamedTempFile {
        let end = (HEADER + table.len()) as u32;
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&end.to_le_bytes());
        bytes.extend_from_slice(&(end - 16).to_le_bytes());
        bytes.resize(HEADER, 0);
        bytes[0x24] = 1;
        bytes[0x2c] = 1;
        bytes.extend_from_slice(table);
        bytes.extend_from_slice(b"payload");
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(&bytes).unwrap();
        f
    }

    #[test]
    fn a_noise_table_is_told_from_a_plain_one() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let noise: Vec<u8> = (0..2048)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect();
        let got = info(archive(&noise).path()).unwrap();
        assert_eq!(got.table_bytes, 2048);
        assert_eq!(got.size, (HEADER + 2048 + 7) as u64);
        assert!(got.table_is_noise);
        assert!(got.header.last_section_fits());

        let plain = b"data/file_one.bin\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".repeat(64);
        assert!(!info(archive(&plain).path()).unwrap().table_is_noise);
    }

    #[test]
    fn a_table_past_the_end_of_the_file_is_refused() {
        let f = archive(&[7; 64]);
        let mut bytes = std::fs::read(f.path()).unwrap();
        bytes[4..8].copy_from_slice(&0x10_0000u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&0x0f_fff0u32.to_le_bytes());
        let mut g = tempfile::NamedTempFile::new().unwrap();
        g.write_all(&bytes).unwrap();
        assert!(matches!(info(g.path()), Err(Error::Corrupt(_))));
    }
}

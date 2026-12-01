//! Files made up for tests (ours and those of crates that show them):
//! texture databases, and archives of pages; the formats' writer side, as
//! far as a reader's tests need it.

use vg_game::ttpf::{DIRECTORY_MAGIC, DIRECTORY_VERSION, MAGIC, PAGE};

/// One texture of a made-up file.
pub struct Texture {
    /// The record's first word: [`record`].
    pub x: u64,
    pub id: u64,
    /// Its parts in file order, one chunk each: the tiled bytes, and
    /// whether the chunk is a zlib stream (else stored).
    pub parts: Vec<(Vec<u8>, bool)>,
}

/// A record's first word for a 2D texture; `class` goes to bits 56-57
/// (0: 64 KiB tiling, else 4 KiB).
pub fn record(width: u32, height: u32, base: u32, streamed: u32, format: u32, class: u64) -> u64 {
    u64::from(width - 1)
        | u64::from(height - 1) << 14
        | u64::from(base) << 28
        | u64::from(streamed) << 32
        | u64::from(format) << 35
        | 1 << 53
        | class << 56
}

/// [`record`] made a cube: six faces.
pub fn cube(record: u64) -> u64 {
    (record & !(7 << 53)) | 2 << 53 | 5 << 42
}

fn chunk_words(offset: u64, page: u64, unused: u32, zlib: bool) -> [u8; 8] {
    let a = (offset / 256) as u32 | u32::from(zlib) << 29 | ((page & 3) as u32) << 30;
    let b = (page >> 2) as u32 | unused << 20;
    let mut out = [0; 8];
    out[..4].copy_from_slice(&a.to_le_bytes());
    out[4..].copy_from_slice(&b.to_le_bytes());
    out
}

/// `data` as a zlib stream of stored deflate blocks.
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = data.chunks(0xffff).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        out.extend_from_slice(&(block.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        out.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&(b << 16 | a).to_be_bytes());
    out
}

struct Writer {
    table: Vec<u8>,
    payload: Vec<u8>,
    offset: u64,
    page: u64,
}

impl Writer {
    fn push(&mut self, data: &[u8], pages: u64, zlib: bool) {
        let span = (data.len() as u64).next_multiple_of(256);
        let unused = (span - data.len() as u64) as u32;
        self.table
            .extend_from_slice(&chunk_words(self.offset, self.page, unused, zlib));
        self.payload.extend_from_slice(data);
        self.payload
            .resize(self.payload.len() + unused as usize, 0xEE);
        self.offset += span;
        self.page += pages;
    }
}

/// The bytes of a file holding `textures`.
pub fn file(textures: &[Texture]) -> Vec<u8> {
    let table_len = 16 + 8 * (2 + textures.iter().map(|t| t.parts.len()).sum::<usize>());
    let start = (table_len as u64).next_multiple_of(256);
    let mut directory = DIRECTORY_MAGIC.to_vec();
    directory.extend_from_slice(&DIRECTORY_VERSION.to_le_bytes());
    directory.extend_from_slice(&(textures.len() as u32).to_le_bytes());
    directory.extend_from_slice(&(16 * textures.len() as u32).to_le_bytes());
    let directory_pages = ((16 + 48 * textures.len()) as u64).div_ceil(PAGE);
    let mut page = directory_pages;
    for t in textures {
        directory.extend_from_slice(&t.x.to_le_bytes());
        directory.extend_from_slice(&page.to_le_bytes());
        page += t.parts.iter().map(|(p, _)| pages(p)).sum::<u64>();
    }
    for t in textures {
        directory.extend_from_slice(&t.id.to_le_bytes());
    }
    directory.resize(directory.len() + 24 * textures.len(), 0x5A);

    let mut w = Writer {
        table: Vec::new(),
        payload: Vec::new(),
        offset: start,
        page: 0,
    };
    w.push(&directory, directory_pages, false);
    for (tiled, zlib) in textures.iter().flat_map(|t| &t.parts) {
        if *zlib {
            w.push(&zlib_stored(tiled), pages(tiled), true);
        } else {
            w.push(tiled, pages(tiled), false);
        }
    }
    w.table
        .extend_from_slice(&chunk_words(w.offset, w.page, 0, false));

    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&((w.table.len() / 8) as u32).to_le_bytes());
    bytes.extend_from_slice(&((w.page * PAGE) | (0x16 << 56)).to_le_bytes());
    bytes.extend_from_slice(&w.table);
    bytes.resize(start as usize, 0);
    bytes.extend_from_slice(&w.payload);
    bytes
}

fn pages(tiled: &[u8]) -> u64 {
    (tiled.len() as u64).div_ceil(PAGE)
}

/// The bytes of an archive holding `pages` one after the other, each a
/// zlib stream at a multiple of 16 bytes, behind a header whose table of
/// contents is filler: what a scan (`scan.rs`) finds items in.
pub fn archive(pages: &[&[u8]]) -> Vec<u8> {
    const DATA_START: u32 = 0x80;
    let mut out = vg_game::rpf::MAGIC.to_vec();
    out.extend_from_slice(&DATA_START.to_le_bytes());
    out.extend_from_slice(&(DATA_START - 16).to_le_bytes());
    out.resize(vg_game::rpf::HEADER, 0);
    out[0x24] = 1;
    out[0x2c] = 1;
    out.resize(DATA_START as usize, 0xA7);
    for page in pages {
        out.resize(out.len().next_multiple_of(16), 0);
        out.extend(zlib_stored(page));
    }
    out.resize(out.len().next_multiple_of(4096), 0);
    out
}

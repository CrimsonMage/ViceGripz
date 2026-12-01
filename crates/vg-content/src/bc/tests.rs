//! Plain mips out of made-up texture databases.

use std::io::Write;

use vg_formats::texture::Swizzle;
use vg_game::ttpf::{Entry, PAGE, Shape};

use super::*;
use crate::synthetic::{self, record};
use crate::textures::{Library, Part, parts};

/// BC1 (8-byte blocks).
const BC1: u32 = 71;

/// The block (bx, by) of `level`: bytes saying where it is.
fn block(level: u32, bx: u32, by: u32) -> [u8; 8] {
    [level as u8, bx as u8, by as u8, 0xB1, 1, 2, 3, 4]
}

/// A part's tiled memory, every block [`block`].
fn tiled(part: &Part) -> Vec<u8> {
    let layout = part.layout();
    let mut out = vec![0u8; part.size as usize];
    for local in 0..part.mips {
        let placed = layout.mips[local as usize];
        let linear: Vec<u8> =
            (0..placed.height).flat_map(|by| (0..placed.width).flat_map(move |bx| block(part.first_mip + local, bx, by))).collect();
        let row = placed.width as usize * 8;
        layout.tile(&mut out, local, 0, &linear, row, linear.len()).unwrap();
    }
    out
}

/// A 64x32 BC1 texture: mips 2 to 4 in the base, 1 and 0 streamed; the
/// streamed mip 1 stored, the rest zlib.
fn database() -> tempfile::NamedTempFile {
    let x = record(64, 32, 3, 2, BC1, 1);
    let probe = Entry {
        id: 0,
        width: 64,
        height: 32,
        base_mips: 3,
        streamed_mips: 2,
        format: BC1,
        depth: 1,
        shape: Shape::Flat,
        address: PAGE,
        span: 0,
        raw: [x, 1],
    };
    let layout = parts(&probe, Swizzle::SW_4KB_S).unwrap();
    let chunks: Vec<_> = layout.iter().enumerate().map(|(i, p)| (tiled(p), i != 1)).collect();
    let bytes = synthetic::file(&[synthetic::Texture { x, id: 0xBC1, parts: chunks }]);
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(&bytes).unwrap();
    f
}

#[test]
fn a_texture_gives_its_base_and_each_streamed_mip_as_blocks() {
    let f = database();
    let file = TextureFile::open(f.path()).unwrap();
    let entry = file.entries()[0];
    let layout = file.bc_layout(&entry).unwrap();
    assert_eq!((layout.format, layout.width, layout.height, layout.levels), (BC1, 64, 32, 5));
    assert_eq!(layout.parts, [2..5, 1..2, 0..1]);
    assert_eq!((layout.part_holding(3), layout.part_holding(0), layout.part_holding(5)), (Some(0), Some(2), None));
    assert_eq!(layout.first_level(), 0);

    let base = file.decode_bc(&entry, 0).unwrap();
    assert_eq!(base.mips.iter().map(|m| m.level).collect::<Vec<_>>(), [2, 3, 4]);
    for part in 0..3 {
        for mip in file.decode_bc(&entry, part).unwrap().mips {
            let (across, down) = (mip.width.div_ceil(4), mip.height.div_ceil(4));
            assert_eq!((mip.width, mip.height), ((64 >> mip.level).max(1), (32 >> mip.level).max(1)));
            assert_eq!((mip.row_bytes, mip.rows), (across * 8, down));
            let expected: Vec<u8> = (0..down).flat_map(|by| (0..across).flat_map(move |bx| block(mip.level, bx, by))).collect();
            assert_eq!(mip.bytes, expected, "mip {}", mip.level);
        }
    }
    assert!(file.decode_bc(&entry, 3).is_err());

    // Through the library, by id.
    let library = Library::of(vec![file]);
    assert_eq!(library.bc_layout(0xBC1), Some(layout));
    assert_eq!(library.decode_bc(0xBC1, 0).unwrap(), base);
    assert!(library.bc_layout(0x1234).is_none());
}

#[test]
fn units_of_the_formats_given_as_stored() {
    assert_eq!(unit(71), Some((8, 4)));
    assert_eq!(unit(99), Some((16, 4)));
    assert_eq!(unit(29), Some((4, 1)));
    // B8G8R8A8 would need its channels swapped: the pixel path.
    assert_eq!(unit(87), None);
}

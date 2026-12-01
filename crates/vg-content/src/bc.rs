//! A texture's mips as plain data a GPU takes as stored: rows of 4x4
//! blocks of a block-compressed format (BC1 to BC7), or rows of texels of
//! an 8-bit RGBA one; detiled from the console's layout, not decoded.
//! A renderer uploads them as they are and the GPU decodes the blocks
//! when it samples, where the pixel path (`pixels::to_rgba`) decodes
//! every block on the CPU.
//!
//! A database texture's memory is a row of parts (`textures.rs`): the
//! base (its smallest mips together), then one part per streamed mip,
//! from the smallest to mip 0, each its own chunk or chunks. [`BcLayout`]
//! says which mips each part holds, so a viewer reads the base first and
//! each larger mip when it needs it, unpacking only that part's chunks
//! ([`TextureFile::decode_bc`]). A dictionary texture (`dictionary.rs`)
//! is one part holding every mip.
//!
//! Only flat 2D textures are given this way; cubes, arrays and volumes
//! keep the pixel path.

use std::ops::Range;
use std::sync::Mutex;

use vg_formats::texture::Layout;
use vg_game::ttpf::{Entry, Shape};

use crate::Error;
use crate::textures::TextureFile;

/// One mip as rows of 4x4 blocks (or of texels, for RGBA8), top row
/// first: plain data any renderer can upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BcMip {
    /// Its level in the texture: 0 is the largest.
    pub level: u32,
    /// Texels across and down (the visible size, not rounded to blocks).
    pub width: u32,
    pub height: u32,
    /// Bytes per row of blocks, and rows of blocks.
    pub row_bytes: u32,
    pub rows: u32,
    pub bytes: Vec<u8>,
}

/// Mips of one texture (or of one part of it) in one format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BcMips {
    /// The DXGI format number.
    pub format: u32,
    /// The mips, the largest first.
    pub mips: Vec<BcMip>,
}

impl BcMips {
    /// Bytes of all its mips.
    pub fn bytes(&self) -> usize {
        self.mips.iter().map(|m| m.bytes.len()).sum()
    }
}

/// What a texture is as plain mips, and which mips each of its parts
/// holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BcLayout {
    /// The DXGI format number.
    pub format: u32,
    /// Texels across and down mip 0.
    pub width: u32,
    pub height: u32,
    /// Mips of the whole chain, mip 0 included.
    pub levels: u32,
    /// The levels each part holds, the base (the smallest mips) first and
    /// mip 0's part last. Mips that no part holds cannot be read (a
    /// texture whose streamed parts do not fit is its base alone).
    pub parts: Vec<Range<u32>>,
}

impl BcLayout {
    /// The part that holds `level`.
    pub fn part_holding(&self, level: u32) -> Option<usize> {
        self.parts.iter().position(|p| p.contains(&level))
    }

    /// The smallest level number (the largest mip) any part holds.
    pub fn first_level(&self) -> u32 {
        self.parts.iter().map(|p| p.start).min().unwrap_or(self.levels)
    }
}

/// Bytes of one unit of `format` (a 4x4 block, or a texel) and texels a
/// side of one unit, for the formats whose data is given as it is
/// stored: BC1 to BC7, and RGBA8.
pub fn unit(format: u32) -> Option<(u32, u32)> {
    match format {
        71 | 72 | 80 | 81 => Some((8, 4)),
        74 | 75 | 77 | 78 | 83 | 84 | 95 | 96 | 98 | 99 => Some((16, 4)),
        28 | 29 => Some((4, 1)),
        _ => None,
    }
}

/// Mip `local` of `layout` (2D, slice 0) out of its tiled memory, as
/// rows of units; the mip is the texture's `level`, of `width` by
/// `height` texels at mip 0.
pub(crate) fn detile_mip(layout: &Layout, tiled: &[u8], local: u32, level: u32, size: (u32, u32)) -> Result<BcMip, Error> {
    let format = layout.desc.format;
    let (unit_bytes, side) = unit(format).ok_or_else(|| Error::Unsupported(format!("pixel format {format} is not given as blocks")))?;
    let placed = layout.mips.get(local as usize).ok_or(Error::Corrupt("a mip outside its part"))?;
    let (width, height) = ((size.0 >> level).max(1), (size.1 >> level).max(1));
    let (across, rows) = (width.div_ceil(side), height.div_ceil(side));
    if layout.element_bytes != unit_bytes || placed.width < across || placed.height < rows {
        return Err(Error::Corrupt("a mip's layout does not match its size"));
    }
    let row = placed.width as usize * unit_bytes as usize;
    let plane = row * placed.height as usize;
    let mut linear = vec![0u8; plane];
    let tiled = tiled.get(..layout.size as usize).ok_or(Error::Corrupt("a part shorter than its layout"))?;
    layout.detile(tiled, local, 0, &mut linear, row, plane).map_err(Error::Layout)?;
    let row_bytes = across * unit_bytes;
    let bytes = if row == row_bytes as usize {
        linear.truncate(row_bytes as usize * rows as usize);
        linear
    } else {
        linear.chunks_exact(row).take(rows as usize).flat_map(|r| &r[..row_bytes as usize]).copied().collect()
    };
    Ok(BcMip { level, width, height, row_bytes, rows, bytes })
}

/// Whether `entry` can be given as plain mips: a flat 2D texture of a
/// format [`unit`] knows.
fn plain_entry(entry: &Entry) -> bool {
    entry.shape == Shape::Flat && entry.depth == 1 && unit(entry.format).is_some()
}

impl TextureFile {
    /// What `entry` is as plain mips, and its parts.
    pub fn bc_layout(&self, entry: &Entry) -> Result<BcLayout, Error> {
        if !plain_entry(entry) {
            return Err(Error::Unsupported("only flat 2D textures of block or RGBA8 formats are given as blocks".into()));
        }
        let plan = self.plan(entry)?;
        Ok(BcLayout {
            format: entry.format,
            width: entry.width,
            height: entry.height,
            levels: entry.mips(),
            parts: plan.parts.iter().map(|p| p.first_mip..p.first_mip + p.mips).collect(),
        })
    }

    /// The mips of part `part` of `entry` (numbered as in
    /// [`BcLayout::parts`]) as plain blocks: only that part's chunks are
    /// unpacked.
    pub fn decode_bc(&self, entry: &Entry, part: usize) -> Result<BcMips, Error> {
        if !plain_entry(entry) {
            return Err(Error::Unsupported("only flat 2D textures of block or RGBA8 formats are given as blocks".into()));
        }
        let plan = self.plan(entry)?;
        let part = plan.parts.get(part).ok_or_else(|| Error::Unsupported(format!("no part {part}")))?;
        // A part packed with BCPack is read from the cache of decoded
        // parts where one is kept, and kept there once decoded.
        let cache = self.bcpacked(part.address, part.size).then(|| self.decoded_cache()).flatten();
        if let Some(kept) = cache.and_then(|c| c.get(part.address)).filter(|k| k.format == entry.format && k.mips.len() == part.mips as usize) {
            return Ok(kept);
        }
        let tiled = self.read(part.address, part.size)?;
        let mips = (0..part.mips)
            .map(|local| detile_mip(part.layout(), &tiled, local, part.first_mip + local, (entry.width, entry.height)))
            .collect::<Result<Vec<_>, _>>()?;
        let decoded = BcMips { format: entry.format, mips };
        if let Some(cache) = cache {
            // A cache that cannot be written only costs the decoding the
            // next time.
            let _ = cache.put(part.address, &decoded);
        }
        Ok(decoded)
    }

    /// Decodes every part packed with BCPack of the flat 2D textures this
    /// file gives as plain blocks into the cache of decoded parts
    /// ([`TextureFile::keep_decoded`]), those not kept yet, on up to
    /// `threads` threads; `progress` is told each part done. What was
    /// written: parts and bytes of plain blocks.
    pub fn fill_decoded(&self, threads: usize, progress: &(dyn Fn(usize) + Sync)) -> Result<(usize, u64), Error> {
        let cache = self.decoded_cache().ok_or_else(|| Error::Unsupported("no cache of decoded parts".into()))?;
        let mut jobs = Vec::new();
        for entry in self.entries().iter().filter(|e| plain_entry(e)) {
            let Ok(plan) = self.plan(entry) else {
                continue;
            };
            let packed = plan.parts.iter().enumerate().filter(|(_, p)| self.bcpacked(p.address, p.size) && !cache.contains(p.address));
            jobs.extend(packed.map(|(n, _)| (*entry, n)));
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let written = Mutex::new((0usize, 0u64));
        std::thread::scope(|scope| {
            for _ in 0..threads.clamp(1, 64).min(jobs.len().max(1)) {
                scope.spawn(|| {
                    while let Some((entry, part)) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        if let Ok(decoded) = self.decode_bc(entry, *part)
                            && let Ok(mut total) = written.lock()
                        {
                            total.0 += 1;
                            total.1 += decoded.bytes() as u64;
                        }
                        progress(1);
                    }
                });
            }
        });
        cache.save()?;
        Ok(written.into_inner().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests;

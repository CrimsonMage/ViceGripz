//! A view of an effect list's memory image for reading its structures:
//! the system segment and the graphics segment side by side in one
//! address space, as the title's pointers lead into both (`image.rs`:
//! `0x5000_0000 + offset` for the system segment, `0x6000_0000 +
//! offset` for the graphics segment).
//!
//! An address of this view is an offset into the system segment, or the
//! system segment's length plus an offset into the graphics segment. A
//! structure lies wholly in one segment, so every read stays in one.
//! Pure: byte slices in, values out.

use crate::image;
use crate::model::{u16_at, u32_at, u64_at};

/// The two segments of an image, read through the title's pointers.
#[derive(Debug, Clone, Copy)]
pub struct Resource<'a> {
    system: &'a [u8],
    graphics: &'a [u8],
}

/// How far a segment's pointers reach.
const SEGMENT_SPAN: u64 = 0x1000_0000;

/// An array as the title lays one out: a pointer, then a u16 count and a
/// u16 capacity (`atArray`).
pub const ARRAY_COUNT: usize = 8;

impl<'a> Resource<'a> {
    /// A view of the segments `system` and `graphics`.
    pub fn new(system: &'a [u8], graphics: &'a [u8]) -> Resource<'a> {
        Resource { system, graphics }
    }

    /// The bytes from address `at` to the end of its segment.
    fn tail(&self, at: usize) -> Option<&'a [u8]> {
        match at.checked_sub(self.system.len()) {
            None => self.system.get(at..),
            Some(offset) => self.graphics.get(offset..),
        }
    }

    /// `len` bytes from address `at`, if they lie in one segment.
    pub fn bytes(&self, at: usize, len: usize) -> Option<&'a [u8]> {
        self.tail(at)?.get(..len)
    }

    /// Up to `len` bytes from address `at`: fewer where the segment ends
    /// first (a structure's raw copy at the end of a segment).
    pub fn bytes_up_to(&self, at: usize, len: usize) -> Option<&'a [u8]> {
        let tail = self.tail(at)?;
        Some(&tail[..len.min(tail.len())])
    }

    pub fn u8(&self, at: usize) -> Option<u8> {
        self.tail(at)?.first().copied()
    }

    pub fn u16(&self, at: usize) -> Option<u16> {
        u16_at(self.tail(at)?, 0)
    }

    pub fn u32(&self, at: usize) -> Option<u32> {
        u32_at(self.tail(at)?, 0)
    }

    pub fn i32(&self, at: usize) -> Option<i32> {
        self.u32(at).map(|word| word as i32)
    }

    pub fn u64(&self, at: usize) -> Option<u64> {
        u64_at(self.tail(at)?, 0)
    }

    pub fn f32(&self, at: usize) -> Option<f32> {
        self.u32(at).map(f32::from_bits)
    }

    /// `N` floats from `at`.
    pub fn floats<const N: usize>(&self, at: usize) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for (k, value) in out.iter_mut().enumerate() {
            *value = self.f32(at + 4 * k)?;
        }
        Some(out)
    }

    /// The address a pointer value leads to, if it leads into the image.
    /// Unlike [`image::pointer`] an odd address is taken: names are
    /// packed byte by byte.
    pub fn resolve(&self, value: u64) -> Option<usize> {
        let offset = (value & (SEGMENT_SPAN - 1)) as usize;
        match value & !(SEGMENT_SPAN - 1) {
            image::SYSTEM_BASE => (offset < self.system.len()).then_some(offset),
            image::GRAPHICS_BASE => (offset < self.graphics.len()).then_some(self.system.len() + offset),
            _ => None,
        }
    }

    /// The address the pointer stored at `at` leads to.
    pub fn pointer(&self, at: usize) -> Option<usize> {
        self.resolve(self.u64(at)?)
    }

    /// The zero-ended text the pointer at `at` leads to (Latin-1 bytes
    /// taken as they are; at most 256 of them).
    pub fn text(&self, at: usize) -> Option<String> {
        let start = self.pointer(at)?;
        let rest = self.bytes_up_to(start, 256)?;
        let end = rest.iter().position(|&b| b == 0)?;
        Some(rest[..end].iter().map(|&b| char::from(b)).collect())
    }

    /// Where the elements of the array at `at` start, and how many there
    /// are (empty for a null pointer or a count of 0).
    pub fn array(&self, at: usize) -> Option<(usize, usize)> {
        let count = usize::from(self.u16(at + ARRAY_COUNT)?);
        if count == 0 || self.u64(at)? == 0 {
            return Some((0, 0));
        }
        Some((self.pointer(at)?, count))
    }

    /// The addresses the pointers of the pointer array at `at` lead to;
    /// a pointer that leads nowhere in the image is left out.
    pub fn pointers(&self, at: usize) -> Vec<usize> {
        let Some((start, count)) = self.array(at) else {
            return Vec::new();
        };
        (0..count).filter_map(|k| self.pointer(start + 8 * k)).collect()
    }
}

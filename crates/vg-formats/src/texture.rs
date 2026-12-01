//! The console GPU's tiled texture layouts, and copies between a tiled mip
//! and linear rows.
//!
//! The GPU (RDNA2, "GFX10") keeps a texture in blocks of 256 B, 4 KiB or
//! 64 KiB. Inside a block an element's address is its coordinates' bits
//! interleaved in a fixed order, the block's *pattern*, which depends on
//! the swizzle mode and the element's size; blocks follow each other in
//! rows. This module lays out the "standard" (`_S`) and "display" (`_D`)
//! modes without address XOR, the ones the title's texture databases use.
//!
//! - **Thin** blocks hold one slice (2D textures and arrays). The first
//!   256 B have a pattern of their own per element size; above that the
//!   address takes a bit of y, then of x, in turn.
//! - **Thick** blocks hold a cube of elements (3D textures, standard mode
//!   only). Above their first 64 B the address takes a bit of x, z and y
//!   in turn.
//! - A **mip chain** starts with its smallest mips: mip 0 is last. Its
//!   space is reckoned from mip sizes rounded up (`ceil(size / 2^mip)`,
//!   where the texels are rounded down). Mips
//!   small enough (at most the block with its last pattern bit's side
//!   halved) share one block, the *tail*, at the start of the chain, each
//!   at a fixed place in it. 256 B blocks and single mips have no tail.
//! - An array keeps one chain per slice. A 3D texture keeps one chain per
//!   layer of blocks, each of its mips one layer of blocks deep there.

/// A GPU swizzle mode, by the number the hardware gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Swizzle(pub u32);

impl Swizzle {
    /// 256 B blocks, standard pattern.
    pub const SW_256B_S: Swizzle = Swizzle(1);
    /// 256 B blocks, display pattern.
    pub const SW_256B_D: Swizzle = Swizzle(2);
    /// 4 KiB blocks, standard pattern.
    pub const SW_4KB_S: Swizzle = Swizzle(5);
    /// 4 KiB blocks, display pattern.
    pub const SW_4KB_D: Swizzle = Swizzle(6);
    /// 64 KiB blocks, standard pattern.
    pub const SW_64KB_S: Swizzle = Swizzle(9);
    /// 64 KiB blocks, display pattern.
    pub const SW_64KB_D: Swizzle = Swizzle(10);

    /// The log2 of the block size and the pattern family, for the modes
    /// laid out here.
    fn mode(self) -> Option<(u32, Family)> {
        match self.0 {
            1 => Some((8, Family::Standard)),
            2 => Some((8, Family::Display)),
            5 => Some((12, Family::Standard)),
            6 => Some((12, Family::Display)),
            9 => Some((16, Family::Standard)),
            10 => Some((16, Family::Display)),
            _ => None,
        }
    }
}

/// The two pattern families: `_S` and `_D` modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Standard,
    Display,
}

/// What a texture is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimension {
    /// Slices of 2D images: a texture, an array or a cube's faces.
    Tex2d,
    /// A volume.
    Tex3d,
}

/// Why a texture cannot be laid out or copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The description is not a texture (a zero size, no mips).
    Invalid(&'static str),
    /// A texture this module does not lay out (format, mode, samples).
    Unsupported(&'static str),
    /// A mip, slice or coordinate outside the texture, or a buffer too
    /// short for what is copied.
    OutOfRange(&'static str),
}

/// A texture as the title describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureDesc {
    pub dimension: Dimension,
    /// Size of mip 0 in texels.
    pub width: u32,
    pub height: u32,
    /// Depth of a volume, or the number of slices of anything else.
    pub depth_or_array: u32,
    /// Number of mips, mip 0 included.
    pub mips: u32,
    /// The DXGI format number.
    pub format: u32,
    /// Samples per texel; only 1 is laid out.
    pub samples: u32,
    pub swizzle: Swizzle,
}

/// One mip of a [`Layout`]. Sizes are in elements: texels, or 4x4 blocks
/// of a block-compressed format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mip {
    pub width: u32,
    pub height: u32,
    /// Layers of a volume's mip; 1 for 2D.
    pub depth: u32,
    /// The mip's size rounded up, in elements, which its space is
    /// reckoned from.
    room: [u32; 2],
    /// Where the mip starts in its slice's chain.
    offset: u64,
    /// Where the mip starts in the tail block, if it is in the tail.
    tail: Option<u64>,
    /// Blocks per row of the mip.
    pitch: u32,
}

impl Mip {
    /// Where the mip starts in its slice's chain, in bytes (0 for a mip in
    /// the tail, which is the chain's first block).
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Blocks per row of the mip (0 for a mip in the tail).
    pub fn pitch(&self) -> u32 {
        self.pitch
    }

    /// Where the mip starts inside the tail block, if it is in the tail.
    pub fn tail_slot(&self) -> Option<u64> {
        self.tail
    }
}

/// Where every element of a texture lies in its tiled memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub desc: TextureDesc,
    /// Bytes per element.
    pub element_bytes: u32,
    /// A block's size in elements: width, height, depth.
    pub block: [u32; 3],
    /// Every mip, mip 0 first.
    pub mips: Vec<Mip>,
    /// Bytes of the whole texture.
    pub size: u64,
    /// The alignment the texture needs: its block size.
    pub alignment: u64,
    /// Bytes of one slice's chain (one layer of blocks for a volume).
    slice_size: u64,
    block_bytes: u64,
    /// For x, y and z within a block, the address bits each value sets.
    lanes: [Vec<u64>; 3],
}

/// A coordinate's axis in a block pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
    Z,
}

/// One bit of a pattern: which bit of which coordinate an address bit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bit {
    axis: Axis,
    index: u32,
}

const fn x(index: u32) -> Bit {
    Bit {
        axis: Axis::X,
        index,
    }
}

const fn y(index: u32) -> Bit {
    Bit {
        axis: Axis::Y,
        index,
    }
}

const fn z(index: u32) -> Bit {
    Bit {
        axis: Axis::Z,
        index,
    }
}

/// The first 256 B of a thin standard block, by log2 of the element size:
/// address bits from the first one above the element's bytes.
const THIN_STANDARD: [&[Bit]; 5] = [
    &[x(0), x(1), x(2), x(3), y(0), y(1), y(2), y(3)],
    &[x(0), x(1), x(2), y(0), y(1), y(2), x(3)],
    &[x(0), x(1), y(0), y(1), y(2), x(2)],
    &[x(0), y(0), y(1), x(1), x(2)],
    &[y(0), y(1), x(0), x(1)],
];

/// The first 256 B of a thin display block, as [`THIN_STANDARD`].
const THIN_DISPLAY: [&[Bit]; 5] = [
    &[x(0), x(1), x(2), y(1), y(0), y(2), x(3), y(3)],
    &[x(0), x(1), x(2), y(0), y(1), y(2), x(3)],
    &[x(0), x(1), y(0), y(1), x(2), y(2)],
    &[x(0), y(0), x(1), x(2), y(1)],
    &[x(0), y(0), x(1), y(1)],
];

/// The first 64 B of a thick standard block, as [`THIN_STANDARD`].
const THICK_STANDARD: [&[Bit]; 5] = [
    &[x(0), x(1), z(0), y(0), z(1), y(1)],
    &[x(0), z(0), y(0), z(1), y(1)],
    &[x(0), y(0), z(0), y(1)],
    &[x(0), z(0), y(0)],
    &[z(0), y(0)],
];

/// Where the mips of a thin tail start in their block below 2 KiB: the
/// ones before take halves of the block, from the top.
const THIN_TAIL_SMALL: [u64; 6] = [0x600, 0x500, 0x400, 0x300, 0x200, 0x100];

/// Where the mips of a thick tail start, largest mip first, in a 4 KiB
/// block and in a 64 KiB block. Halves of the block go by its x and y bits
/// only, never its z bits.
const THICK_TAIL_4KB: [u64; 5] = [0x800, 0x300, 0x200, 0x100, 0x000];
const THICK_TAIL_64KB: [u64; 7] = [0x8000, 0x4000, 0x1000, 0xA00, 0x900, 0x800, 0x300];

/// The address bits of a whole block, above the element's bytes.
fn block_pattern(family: Family, thick: bool, block_log2: u32, bytes_log2: u32) -> Vec<Bit> {
    let micro = match (thick, family) {
        (false, Family::Standard) => THIN_STANDARD,
        (false, Family::Display) => THIN_DISPLAY,
        (true, _) => THICK_STANDARD,
    };
    let mut bits = micro[bytes_log2 as usize].to_vec();
    let cycle: &[Axis] = if thick {
        &[Axis::X, Axis::Z, Axis::Y]
    } else {
        &[Axis::Y, Axis::X]
    };
    let wanted = (block_log2 - bytes_log2) as usize;
    let mut turn = 0;
    while bits.len() < wanted {
        let axis = cycle[turn % cycle.len()];
        let index = bits.iter().filter(|b| b.axis == axis).count() as u32;
        bits.push(Bit { axis, index });
        turn += 1;
    }
    bits
}

/// Bytes per element and texels per element side, by DXGI format. Left
/// out: formats with a stencil plane or a view of one (which the console
/// keeps apart from depth), packed 4:2:2 and video formats, and 1-bit
/// texels. 116 and 117 are the console's 7e3 and 6e4 float formats; 189
/// (10:10:10 signed, 2-bit unsigned alpha), 190 (two 4-bit channels) and
/// 191 (24-bit unorm plus 8 bits) are the console's other extra formats.
fn element_format(dxgi: u32) -> Option<(u32, u32)> {
    let texel = |bytes| Some((bytes, 1));
    match dxgi {
        1..=4 => texel(16),
        5..=8 => texel(12),
        9..=18 => texel(8),
        23..=43 | 67 | 87..=93 | 116 | 117 | 189 | 191 => texel(4),
        48..=59 | 85 | 86 | 115 => texel(2),
        60..=65 | 190 => texel(1),
        70..=72 | 79..=81 => Some((8, 4)),
        73..=78 | 82..=84 | 94..=99 => Some((16, 4)),
        _ => None,
    }
}

/// The per-axis tables of address bits a pattern gives, and the block's
/// size in elements.
fn lanes(pattern: &[Bit], bytes_log2: u32) -> ([Vec<u64>; 3], [u32; 3]) {
    let axes = [Axis::X, Axis::Y, Axis::Z];
    let dims = axes.map(|axis| 1u32 << pattern.iter().filter(|b| b.axis == axis).count());
    let tables = std::array::from_fn(|a| {
        (0..dims[a])
            .map(|value| {
                pattern
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.axis == axes[a] && value >> b.index & 1 == 1)
                    .map(|(at, _)| 1u64 << (bytes_log2 + at as u32))
                    .sum()
            })
            .collect()
    });
    (tables, dims)
}

/// The size of a mip in elements: `size` texels at mip 0, `per` texels per
/// element.
fn mip_extent(size: u32, mip: u32, per: u32) -> u32 {
    (size >> mip).max(1).div_ceil(per)
}

/// The size a mip's space is reckoned from: its texels rounded up rather
/// than down.
fn mip_room(size: u32, mip: u32, per: u32) -> u32 {
    size.div_ceil(1 << mip).div_ceil(per)
}

/// Where the mips of a tail start in its block, largest first.
fn tail_slots(thick: bool, block_log2: u32) -> Vec<u64> {
    match (thick, block_log2) {
        (true, 12) => THICK_TAIL_4KB.to_vec(),
        (true, _) => THICK_TAIL_64KB.to_vec(),
        (false, _) => (11..block_log2)
            .rev()
            .map(|bit| 1u64 << bit)
            .chain(THIN_TAIL_SMALL)
            .collect(),
    }
}

fn check(desc: &TextureDesc) -> Result<(u32, Family, u32, u32), Error> {
    if desc.width == 0 || desc.height == 0 || desc.depth_or_array == 0 || desc.mips == 0 {
        return Err(Error::Invalid("a texture with no texels or no mips"));
    }
    if desc.samples != 1 {
        return Err(Error::Unsupported("a multisampled texture"));
    }
    let (block_log2, family) = desc
        .swizzle
        .mode()
        .ok_or(Error::Unsupported("a swizzle mode not laid out here"))?;
    let (bytes, per) =
        element_format(desc.format).ok_or(Error::Unsupported("a format not laid out here"))?;
    if !bytes.is_power_of_two() {
        return Err(Error::Unsupported(
            "an element size that is not a power of two",
        ));
    }
    let thick = desc.dimension == Dimension::Tex3d;
    if thick && (family == Family::Display || block_log2 == 8) {
        return Err(Error::Unsupported("a volume in a thin swizzle mode"));
    }
    Ok((block_log2, family, bytes, per))
}

impl Layout {
    /// Lays out the texture `desc` describes.
    pub fn new(desc: &TextureDesc) -> Result<Layout, Error> {
        let (block_log2, family, bytes, per) = check(desc)?;
        let thick = desc.dimension == Dimension::Tex3d;
        let bytes_log2 = bytes.trailing_zeros();
        let pattern = block_pattern(family, thick, block_log2, bytes_log2);
        let (lanes, block) = lanes(&pattern, bytes_log2);
        let block_bytes = 1u64 << block_log2;

        let mut mips: Vec<Mip> = (0..desc.mips)
            .map(|mip| Mip {
                width: mip_extent(desc.width, mip, per),
                height: mip_extent(desc.height, mip, per),
                depth: if thick {
                    mip_extent(desc.depth_or_array, mip, 1)
                } else {
                    1
                },
                room: [
                    mip_room(desc.width, mip, per),
                    mip_room(desc.height, mip, per),
                ],
                offset: 0,
                tail: None,
                pitch: 0,
            })
            .collect();
        let first_tail = first_tail_mip(&mips, &pattern, block, block_log2);
        let slots = tail_slots(thick, block_log2);
        if mips.len() - first_tail > slots.len() {
            return Err(Error::Unsupported(
                "more mips in the tail than it has places",
            ));
        }
        // The chain from its start: the tail, then the other mips from the
        // smallest to mip 0.
        let mut chain = if first_tail < mips.len() {
            block_bytes
        } else {
            0
        };
        for (mip, slot) in mips[first_tail..].iter_mut().zip(slots) {
            mip.tail = Some(slot);
        }
        for mip in mips[..first_tail].iter_mut().rev() {
            mip.pitch = mip.room[0].div_ceil(block[0]);
            mip.offset = chain;
            chain += u64::from(mip.pitch) * u64::from(mip.room[1].div_ceil(block[1])) * block_bytes;
        }
        let slices = if thick {
            desc.depth_or_array.div_ceil(block[2])
        } else {
            desc.depth_or_array
        };
        Ok(Layout {
            desc: *desc,
            element_bytes: bytes,
            block,
            mips,
            size: chain * u64::from(slices),
            alignment: block_bytes,
            slice_size: chain,
            block_bytes,
            lanes,
        })
    }

    /// Bytes of one slice's mip chain (one layer of blocks for a volume):
    /// array slice `n` starts `n` times this far in.
    pub fn slice_size(&self) -> u64 {
        self.slice_size
    }

    /// The byte offset of element (`x`, `y`) of `mip`, in array slice
    /// `layer` of a 2D texture or at depth `layer` of a volume.
    pub fn offset(&self, mip: u32, x: u32, y: u32, layer: u32) -> Result<u64, Error> {
        let m = self
            .mips
            .get(mip as usize)
            .ok_or(Error::OutOfRange("no such mip"))?;
        let layers = self.layers(m);
        if x >= m.width || y >= m.height || layer >= layers {
            return Err(Error::OutOfRange("a coordinate outside the mip"));
        }
        let [width, height, depth] = self.block;
        let (slice, z) = match self.desc.dimension {
            Dimension::Tex3d => (layer / depth, layer % depth),
            Dimension::Tex2d => (layer, 0),
        };
        let within = self.lanes[0][(x % width) as usize]
            | self.lanes[1][(y % height) as usize]
            | self.lanes[2][z as usize];
        let start = u64::from(slice) * self.slice_size + m.offset;
        let block = match m.tail {
            Some(slot) => slot,
            None => {
                let index = u64::from(y / height) * u64::from(m.pitch) + u64::from(x / width);
                index * self.block_bytes
            }
        };
        Ok(start + block + within)
    }

    /// Copies `mip` of array slice `slice` (0 for a volume, whose every
    /// layer is copied) from `tiled` to `linear`, rows `row_pitch` bytes
    /// and layers `depth_pitch` bytes apart.
    pub fn detile(
        &self,
        tiled: &[u8],
        mip: u32,
        slice: u32,
        linear: &mut [u8],
        row_pitch: usize,
        depth_pitch: usize,
    ) -> Result<(), Error> {
        let copy = Transfer {
            mip,
            slice,
            row_pitch,
            depth_pitch,
        };
        self.check_buffers(tiled.len(), linear.len(), &copy)?;
        let bytes = self.element_bytes as usize;
        self.walk(&copy, |tiled_at, linear_at| {
            linear[linear_at..linear_at + bytes]
                .copy_from_slice(&tiled[tiled_at..tiled_at + bytes]);
        })
    }

    /// Copies linear rows into `mip` of array slice `slice` of `tiled`:
    /// the reverse of [`Layout::detile`].
    pub fn tile(
        &self,
        tiled: &mut [u8],
        mip: u32,
        slice: u32,
        linear: &[u8],
        row_pitch: usize,
        depth_pitch: usize,
    ) -> Result<(), Error> {
        let copy = Transfer {
            mip,
            slice,
            row_pitch,
            depth_pitch,
        };
        self.check_buffers(tiled.len(), linear.len(), &copy)?;
        let bytes = self.element_bytes as usize;
        self.walk(&copy, |tiled_at, linear_at| {
            tiled[tiled_at..tiled_at + bytes]
                .copy_from_slice(&linear[linear_at..linear_at + bytes]);
        })
    }

    /// Layers a copy of `mip` covers: a volume's depth, or one slice.
    fn layers(&self, mip: &Mip) -> u32 {
        match self.desc.dimension {
            Dimension::Tex3d => mip.depth,
            Dimension::Tex2d => self.desc.depth_or_array,
        }
    }

    fn check_buffers(&self, tiled: usize, linear: usize, copy: &Transfer) -> Result<(), Error> {
        let m = self
            .mips
            .get(copy.mip as usize)
            .ok_or(Error::OutOfRange("no such mip"))?;
        let (_, count) = self.copied_layers(m, copy.slice)?;
        if (tiled as u64) < self.size {
            return Err(Error::OutOfRange("tiled memory shorter than the texture"));
        }
        let row = m.width as usize * self.element_bytes as usize;
        let needed = (count as usize - 1) * copy.depth_pitch
            + (m.height as usize - 1) * copy.row_pitch
            + row;
        if linear < needed || copy.row_pitch < row {
            return Err(Error::OutOfRange("linear rows too short for the mip"));
        }
        Ok(())
    }

    /// The first layer and number of layers a copy of `slice` of `mip`
    /// covers.
    fn copied_layers(&self, mip: &Mip, slice: u32) -> Result<(u32, u32), Error> {
        match self.desc.dimension {
            Dimension::Tex3d if slice == 0 => Ok((0, mip.depth)),
            Dimension::Tex3d => Err(Error::OutOfRange("a volume has no slices")),
            Dimension::Tex2d if slice < self.desc.depth_or_array => Ok((slice, 1)),
            Dimension::Tex2d => Err(Error::OutOfRange("no such slice")),
        }
    }

    /// Calls `each(tiled offset, linear offset)` for every element of a
    /// copy, after its buffers were checked.
    fn walk(&self, copy: &Transfer, mut each: impl FnMut(usize, usize)) -> Result<(), Error> {
        let m = self.mips[copy.mip as usize];
        let (first, count) = self.copied_layers(&m, copy.slice)?;
        let bytes = self.element_bytes as usize;
        for layer in 0..count {
            for row in 0..m.height {
                let linear_row = layer as usize * copy.depth_pitch + row as usize * copy.row_pitch;
                for column in 0..m.width {
                    let tiled_at = self.offset(copy.mip, column, row, first + layer)? as usize;
                    each(tiled_at, linear_row + column as usize * bytes);
                }
            }
        }
        Ok(())
    }
}

/// What a tile or detile call copies.
struct Transfer {
    mip: u32,
    slice: u32,
    row_pitch: usize,
    depth_pitch: usize,
}

/// The first mip that fits the tail: a block with the side of its last
/// pattern bit halved. Single mips and 256 B blocks have no tail.
fn first_tail_mip(mips: &[Mip], pattern: &[Bit], block: [u32; 3], block_log2: u32) -> usize {
    if mips.len() == 1 || block_log2 < 12 {
        return mips.len();
    }
    let mut tail = block;
    if let Some(top) = pattern.last() {
        tail[top.axis as usize] /= 2;
    }
    mips.iter()
        .position(|m| m.room[0] <= tail[0] && m.room[1] <= tail[1])
        .unwrap_or(mips.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(
        dimension: Dimension,
        size: [u32; 3],
        mips: u32,
        format: u32,
        swizzle: Swizzle,
    ) -> TextureDesc {
        TextureDesc {
            dimension,
            width: size[0],
            height: size[1],
            depth_or_array: size[2],
            mips,
            format,
            samples: 1,
            swizzle,
        }
    }

    const RGBA8: u32 = 28;
    const R8: u32 = 61;
    const BC1: u32 = 71;
    const BC7: u32 = 98;
    const RGBA16F: u32 = 10;
    const RGBA32F: u32 = 2;

    #[test]
    fn standard_4kb_rgba8_interleaves_as_the_pattern_says() {
        let layout = Layout::new(&desc(
            Dimension::Tex2d,
            [64, 64, 1],
            1,
            RGBA8,
            Swizzle::SW_4KB_S,
        ))
        .unwrap();
        assert_eq!(layout.block, [32, 32, 1]);
        let at = |x, y| layout.offset(0, x, y, 0).unwrap();
        // Bytes 0-1, then x0 x1 y0 y1 y2 x2, then y3 x3 y4 x4.
        assert_eq!(
            [at(1, 0), at(2, 0), at(4, 0), at(8, 0), at(16, 0)],
            [4, 8, 128, 512, 2048]
        );
        assert_eq!(
            [at(0, 1), at(0, 2), at(0, 4), at(0, 8), at(0, 16)],
            [16, 32, 64, 256, 1024]
        );
        // The block to the right, then the row of blocks below.
        assert_eq!(at(32, 0), 4096);
        assert_eq!(at(0, 32), 2 * 4096);
    }

    #[test]
    fn display_and_standard_differ_in_the_first_256_bytes_only() {
        let standard = Layout::new(&desc(
            Dimension::Tex2d,
            [256, 256, 1],
            1,
            R8,
            Swizzle::SW_64KB_S,
        ))
        .unwrap();
        let display = Layout::new(&desc(
            Dimension::Tex2d,
            [256, 256, 1],
            1,
            R8,
            Swizzle::SW_64KB_D,
        ))
        .unwrap();
        assert_eq!(display.offset(0, 8, 0, 0), Ok(64));
        assert_eq!(standard.offset(0, 8, 0, 0), Ok(8));
        assert_eq!(display.offset(0, 0, 1, 0), Ok(16));
        assert_eq!(display.offset(0, 0, 2, 0), Ok(8));
        for (x, y) in [(16, 0), (0, 16), (200, 100)] {
            let high = |l: &Layout| l.offset(0, x, y, 0).unwrap() & !0xFF;
            assert_eq!(high(&standard), high(&display), "{x},{y}");
        }
    }

    /// The address bit each coordinate bit lands on, for single bits of x
    /// and y in a texture of `format` and `swizzle` large enough for whole
    /// blocks.
    fn bit_positions(
        format: u32,
        swizzle: Swizzle,
        x_bits: u32,
        y_bits: u32,
    ) -> (Vec<u32>, Vec<u32>) {
        let layout =
            Layout::new(&desc(Dimension::Tex2d, [4096, 4096, 1], 1, format, swizzle)).unwrap();
        let bit = |x, y| layout.offset(0, x, y, 0).unwrap().trailing_zeros();
        (
            (0..x_bits).map(|i| bit(1 << i, 0)).collect(),
            (0..y_bits).map(|i| bit(0, 1 << i)).collect(),
        )
    }

    #[test]
    fn display_64kb_blocks_of_bc_elements_interleave_as_measured() {
        // 8-byte elements (BC1): x0 y0 x1 x2 y1 y2 x3 y3 x4 y4 x5 y5 x6
        // from bit 3; a block is 128 x 64 elements.
        let (x, y) = bit_positions(BC1, Swizzle::SW_64KB_D, 7, 6);
        assert_eq!(x, [3, 5, 6, 9, 11, 13, 15]);
        assert_eq!(y, [4, 7, 8, 10, 12, 14]);
        // 16-byte elements (BC7): x0 y0 x1 y1 y2 x2 y3 x3 y4 x4 y5 x5 from
        // bit 4; a block is 64 x 64 elements.
        let (x, y) = bit_positions(BC7, Swizzle::SW_64KB_D, 6, 6);
        assert_eq!(x, [4, 6, 9, 11, 13, 15]);
        assert_eq!(y, [5, 7, 8, 10, 12, 14]);
        // The standard mode differs below 256 bytes: BC7 y0 y1 x0 x1.
        let (x, y) = bit_positions(BC7, Swizzle::SW_64KB_S, 2, 2);
        assert_eq!((x, y), (vec![6, 7], vec![4, 5]));
    }

    #[test]
    fn mips_are_stored_smallest_first_with_a_tail() {
        // 64x32 RGBA8, 4 KiB blocks of 32x32: mips 0 and 1 have blocks of
        // their own, mips 2 and on share the tail at the start.
        let layout = Layout::new(&desc(
            Dimension::Tex2d,
            [64, 32, 1],
            7,
            RGBA8,
            Swizzle::SW_4KB_S,
        ))
        .unwrap();
        let starts: Vec<u64> = (0..7).map(|m| layout.offset(m, 0, 0, 0).unwrap()).collect();
        assert_eq!(starts, [0x2000, 0x1000, 0x800, 0x600, 0x500, 0x400, 0x300]);
        assert_eq!(layout.size, 0x4000);
        assert_eq!(layout.mips[2].tail, Some(0x800));
    }

    #[test]
    fn mips_tell_their_place_in_the_chain() {
        // 64x32 RGBA8 in 4 KiB blocks of 32x32, two slices.
        let layout = Layout::new(&desc(
            Dimension::Tex2d,
            [64, 32, 2],
            7,
            RGBA8,
            Swizzle::SW_4KB_S,
        ))
        .unwrap();
        assert_eq!(layout.slice_size(), 0x4000);
        assert_eq!(
            (
                layout.mips[0].offset(),
                layout.mips[0].pitch(),
                layout.mips[0].tail_slot()
            ),
            (0x2000, 2, None)
        );
        assert_eq!(
            (layout.mips[1].offset(), layout.mips[1].pitch()),
            (0x1000, 1)
        );
        assert_eq!(
            (layout.mips[2].offset(), layout.mips[2].tail_slot()),
            (0, Some(0x800))
        );
        assert_eq!(layout.offset(0, 0, 0, 1), Ok(layout.slice_size() + 0x2000));
    }

    #[test]
    fn a_single_mip_has_no_tail() {
        let layout = Layout::new(&desc(
            Dimension::Tex2d,
            [16, 16, 1],
            1,
            RGBA8,
            Swizzle::SW_4KB_S,
        ))
        .unwrap();
        assert_eq!(layout.offset(0, 0, 0, 0), Ok(0));
        assert_eq!(layout.mips[0].tail, None);
    }

    #[test]
    fn block_compressed_mips_count_blocks() {
        let layout = Layout::new(&desc(
            Dimension::Tex2d,
            [256, 128, 1],
            9,
            BC1,
            Swizzle::SW_4KB_S,
        ))
        .unwrap();
        let sizes: Vec<_> = layout.mips.iter().map(|m| (m.width, m.height)).collect();
        assert_eq!(sizes[..4], [(64, 32), (32, 16), (16, 8), (8, 4)]);
        assert_eq!(sizes[6..], [(1, 1), (1, 1), (1, 1)]);
        assert_eq!(layout.element_bytes, 8);
    }

    #[test]
    fn a_volume_keeps_a_chain_per_layer_of_blocks() {
        // RGBA8 4 KiB thick blocks are 8x16x8: a 64^3 volume has eight.
        let layout = Layout::new(&desc(
            Dimension::Tex3d,
            [64, 64, 64],
            7,
            RGBA8,
            Swizzle::SW_4KB_S,
        ))
        .unwrap();
        assert_eq!(layout.block, [8, 16, 8]);
        let slice = layout.size / 8;
        assert_eq!(
            layout.offset(0, 0, 0, 8).unwrap(),
            layout.offset(0, 0, 0, 0).unwrap() + slice
        );
        assert_eq!(
            layout.offset(1, 0, 0, 1).unwrap() - layout.offset(1, 0, 0, 0).unwrap(),
            16
        );
        assert_eq!(layout.mips[3].tail, Some(0x800));
    }

    #[test]
    fn unsupported_layouts_are_errors() {
        let volume = desc(Dimension::Tex3d, [8, 8, 8], 1, RGBA8, Swizzle::SW_64KB_D);
        assert!(matches!(Layout::new(&volume), Err(Error::Unsupported(_))));
        let xor = desc(Dimension::Tex2d, [8, 8, 1], 1, RGBA8, Swizzle(27));
        assert!(matches!(Layout::new(&xor), Err(Error::Unsupported(_))));
        let empty = desc(Dimension::Tex2d, [0, 8, 1], 1, RGBA8, Swizzle::SW_4KB_S);
        assert!(matches!(Layout::new(&empty), Err(Error::Invalid(_))));
    }

    /// Every element of every mip and slice has an address of its own
    /// inside the texture.
    fn assert_one_to_one(layout: &Layout) {
        let mut seen = std::collections::HashSet::new();
        for (mip, m) in layout.mips.iter().enumerate() {
            for layer in 0..layout.layers(m) {
                for y in 0..m.height {
                    for x in 0..m.width {
                        let at = layout.offset(mip as u32, x, y, layer).unwrap();
                        assert!(at + u64::from(layout.element_bytes) <= layout.size);
                        assert!(seen.insert(at), "mip {mip} {x},{y},{layer} at {at:#x}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_element_has_its_own_address() {
        let cases = [
            desc(Dimension::Tex2d, [100, 60, 3], 7, RGBA8, Swizzle::SW_64KB_S),
            desc(Dimension::Tex2d, [32, 64, 1], 7, R8, Swizzle::SW_4KB_D),
            desc(Dimension::Tex2d, [256, 256, 1], 9, BC7, Swizzle::SW_64KB_D),
            desc(
                Dimension::Tex2d,
                [48, 20, 2],
                6,
                RGBA16F,
                Swizzle::SW_256B_D,
            ),
            desc(Dimension::Tex2d, [64, 64, 1], 7, RGBA32F, Swizzle::SW_4KB_S),
            desc(Dimension::Tex3d, [16, 8, 16], 5, R8, Swizzle::SW_4KB_S),
            desc(Dimension::Tex3d, [64, 32, 32], 7, R8, Swizzle::SW_64KB_S),
            desc(Dimension::Tex3d, [32, 16, 8], 6, RGBA8, Swizzle::SW_64KB_S),
        ];
        for case in cases {
            assert_one_to_one(&Layout::new(&case).unwrap());
        }
    }

    #[test]
    fn tile_then_detile_gives_the_rows_back() {
        let layout = Layout::new(&desc(
            Dimension::Tex2d,
            [40, 24, 2],
            4,
            RGBA8,
            Swizzle::SW_4KB_S,
        ))
        .unwrap();
        let mut tiled = vec![0u8; layout.size as usize];
        let m = layout.mips[1];
        let row = m.width as usize * 4 + 8;
        let rows: Vec<u8> = (0..row * m.height as usize)
            .map(|i| (i * 7 % 251) as u8)
            .collect();
        layout
            .tile(&mut tiled, 1, 1, &rows, row, rows.len())
            .unwrap();
        let mut back = vec![0u8; rows.len()];
        layout
            .detile(&tiled, 1, 1, &mut back, row, rows.len())
            .unwrap();
        for y in 0..m.height as usize {
            let used = y * row..y * row + m.width as usize * 4;
            assert_eq!(back[used.clone()], rows[used]);
        }
        assert!(
            layout
                .detile(&tiled, 1, 2, &mut back, row, rows.len())
                .is_err()
        );
        assert!(
            layout
                .detile(&tiled[1..], 1, 0, &mut back, row, rows.len())
                .is_err()
        );
    }
}

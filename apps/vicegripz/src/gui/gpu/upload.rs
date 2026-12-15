//! Textures onto the GPU from plain per-mip data: block-compressed (BC1 to
//! BC7) blocks uploaded as they are, so the GPU decodes them when sampling,
//! or RGBA8 texels where the device has no BC support.
//!
//! The module knows no game format: a texture arrives as its format, its
//! size and mips of rows of 4x4 blocks (or texels). A texture can be made
//! with only its smallest mips and get the larger ones later
//! ([`write_mip`]), which is what streaming does.

use eframe::egui_wgpu::wgpu;

/// How a texture's data is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlainFormat {
    /// 8-byte blocks: colour with 1-bit alpha.
    Bc1,
    /// 16-byte blocks: colour with explicit alpha.
    Bc2,
    /// 16-byte blocks: colour with interpolated alpha.
    Bc3,
    /// 8-byte blocks: one channel, unsigned or signed. (The particle
    /// sprites upload BC4 and BC6H as they are; the other views read them
    /// as pixels, `view_textures.rs`.)
    Bc4 { signed: bool },
    /// 16-byte blocks: two channels, unsigned or signed.
    Bc5 { signed: bool },
    /// 16-byte blocks: half-float colour, unsigned or signed.
    Bc6h { signed: bool },
    /// 16-byte blocks: colour and alpha in modes.
    Bc7,
    /// 4 bytes a texel, red first.
    Rgba8,
}

impl PlainFormat {
    /// Whether the data is 4x4 blocks.
    pub fn is_block_compressed(self) -> bool {
        self != PlainFormat::Rgba8
    }

    /// Bytes per block (per texel for RGBA8).
    pub fn unit_bytes(self) -> u32 {
        match self {
            PlainFormat::Bc1 | PlainFormat::Bc4 { .. } => 8,
            PlainFormat::Rgba8 => 4,
            _ => 16,
        }
    }

    /// Texels per side of one unit: 4 for blocks, 1 for texels.
    pub fn unit_side(self) -> u32 {
        if self.is_block_compressed() { 4 } else { 1 }
    }

    /// The wgpu format, and its sRGB view format where there is one.
    pub fn wgpu(self) -> (wgpu::TextureFormat, Option<wgpu::TextureFormat>) {
        use wgpu::TextureFormat as F;
        match self {
            PlainFormat::Bc1 => (F::Bc1RgbaUnorm, Some(F::Bc1RgbaUnormSrgb)),
            PlainFormat::Bc2 => (F::Bc2RgbaUnorm, Some(F::Bc2RgbaUnormSrgb)),
            PlainFormat::Bc3 => (F::Bc3RgbaUnorm, Some(F::Bc3RgbaUnormSrgb)),
            PlainFormat::Bc4 { signed: false } => (F::Bc4RUnorm, None),
            PlainFormat::Bc4 { signed: true } => (F::Bc4RSnorm, None),
            PlainFormat::Bc5 { signed: false } => (F::Bc5RgUnorm, None),
            PlainFormat::Bc5 { signed: true } => (F::Bc5RgSnorm, None),
            PlainFormat::Bc6h { signed: false } => (F::Bc6hRgbUfloat, None),
            PlainFormat::Bc6h { signed: true } => (F::Bc6hRgbFloat, None),
            PlainFormat::Bc7 => (F::Bc7RgbaUnorm, Some(F::Bc7RgbaUnormSrgb)),
            PlainFormat::Rgba8 => (F::Rgba8Unorm, Some(F::Rgba8UnormSrgb)),
        }
    }
}

/// One mip of a texture: rows of blocks (or texels), top row first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlainMip {
    /// Its level: 0 is the largest.
    pub level: u32,
    /// Texels across and down (the visible size, not rounded to blocks).
    pub width: u32,
    pub height: u32,
    /// Bytes per row of blocks, and rows of blocks.
    pub row_bytes: u32,
    pub rows: u32,
    pub bytes: Vec<u8>,
}

impl PlainMip {
    /// Whether its byte count, rows and row size agree with `format`.
    pub fn is_whole(&self, format: PlainFormat) -> bool {
        let side = format.unit_side();
        let across = self.width.div_ceil(side);
        self.rows == self.height.div_ceil(side)
            && self.row_bytes == across * format.unit_bytes()
            && self.bytes.len() as u64 == u64::from(self.row_bytes) * u64::from(self.rows)
    }
}

/// A texture's description and the mips it starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlainTexture {
    pub format: PlainFormat,
    /// Texels across and down mip 0.
    pub width: u32,
    pub height: u32,
    /// Mips of the whole chain, mip 0 included.
    pub levels: u32,
    /// The mips given now (any of the chain; the rest can follow).
    pub mips: Vec<PlainMip>,
}

/// A texture on the GPU, with a view of each kind.
pub struct Uploaded {
    pub texture: wgpu::Texture,
    /// Views reading the data as it is, and as sRGB colour (the same view
    /// for formats without an sRGB form).
    pub view: wgpu::TextureView,
    pub srgb: wgpu::TextureView,
    /// Bytes of GPU memory the whole chain takes.
    pub bytes: u64,
}

/// Whether textures of `format` and this size can be made on `device`:
/// BC formats need the device feature and a mip 0 of whole blocks.
pub fn can_upload(device: &wgpu::Device, format: PlainFormat, width: u32, height: u32) -> bool {
    if !format.is_block_compressed() {
        return true;
    }
    device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        && width.is_multiple_of(4)
        && height.is_multiple_of(4)
}

/// Bytes the full chain of a texture takes.
pub fn chain_bytes(format: PlainFormat, width: u32, height: u32, levels: u32) -> u64 {
    let side = format.unit_side();
    (0..levels)
        .map(|level| {
            let across = (width >> level).max(1).div_ceil(side);
            let down = (height >> level).max(1).div_ceil(side);
            u64::from(across) * u64::from(down) * u64::from(format.unit_bytes())
        })
        .sum()
}

/// Makes the texture and writes the mips it comes with. The caller checks
/// [`can_upload`] first.
pub fn create(device: &wgpu::Device, queue: &wgpu::Queue, plain: &PlainTexture) -> Uploaded {
    let texture = create_empty(device, plain.format, plain.width, plain.height, plain.levels);
    for mip in &plain.mips {
        write_mip(queue, &texture, plain.format, mip);
    }
    let (view, srgb) = views(&texture, plain.format, 0);
    let bytes = chain_bytes(plain.format, plain.width, plain.height, plain.levels.max(1));
    Uploaded { texture, view, srgb, bytes }
}

/// A texture of `levels` mips, nothing written: one [`create`] makes, or
/// one a streamed texture is made again in with more or less room
/// (copied from as well as written to).
pub fn create_empty(device: &wgpu::Device, format: PlainFormat, width: u32, height: u32, levels: u32) -> wgpu::Texture {
    let (texture_format, srgb_format) = format.wgpu();
    let view_formats: Vec<wgpu::TextureFormat> = srgb_format.into_iter().collect();
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("material"),
        size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
        mip_level_count: levels.max(1),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: texture_format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &view_formats,
    })
}

/// Copies the mips of chain levels `levels` (of a chain whose mip 0 is
/// `width` by `height`) from `from`, whose own level 0 is the chain's
/// level `from_skip`, to `to`, whose is `to_skip`: a streamed texture
/// made again with other room keeps what it had. A mip smaller than a
/// block is copied at its block-rounded size, as wgpu requires.
pub struct ChainCopy<'a> {
    pub from: &'a wgpu::Texture,
    pub from_skip: u32,
    pub to: &'a wgpu::Texture,
    pub to_skip: u32,
    pub format: PlainFormat,
    pub width: u32,
    pub height: u32,
}

impl ChainCopy<'_> {
    /// Records the copies of chain levels `levels` into `encoder`.
    pub fn record(&self, encoder: &mut wgpu::CommandEncoder, levels: std::ops::Range<u32>) {
        let side = self.format.unit_side();
        for level in levels.filter(|&l| l >= self.from_skip && l >= self.to_skip) {
            let (width, height) = ((self.width >> level).max(1), (self.height >> level).max(1));
            let at = |texture, mip_level| wgpu::TexelCopyTextureInfo { texture, mip_level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All };
            encoder.copy_texture_to_texture(
                at(self.from, level - self.from_skip),
                at(self.to, level - self.to_skip),
                wgpu::Extent3d { width: width.div_ceil(side) * side, height: height.div_ceil(side) * side, depth_or_array_layers: 1 },
            );
        }
    }
}

/// Views of a texture made by [`create`] that start at `first_level`:
/// read as it is, and as sRGB colour (the same view for formats without
/// an sRGB form). A texture whose larger mips are not written yet is
/// viewed from the largest that is, so they are never sampled.
pub fn views(texture: &wgpu::Texture, format: PlainFormat, first_level: u32) -> (wgpu::TextureView, wgpu::TextureView) {
    let base_mip_level = first_level.min(texture.mip_level_count() - 1);
    let view = texture.create_view(&wgpu::TextureViewDescriptor { base_mip_level, ..Default::default() });
    let srgb = match format.wgpu().1 {
        Some(srgb) => texture.create_view(&wgpu::TextureViewDescriptor { format: Some(srgb), base_mip_level, ..Default::default() }),
        None => view.clone(),
    };
    (view, srgb)
}

/// Writes one mip into a texture made by [`create`]. A mip smaller than a
/// block is copied at its block-rounded size, as wgpu requires.
pub fn write_mip(queue: &wgpu::Queue, texture: &wgpu::Texture, format: PlainFormat, mip: &PlainMip) {
    if !mip.is_whole(format) || mip.level >= texture.mip_level_count() {
        return;
    }
    let side = format.unit_side();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture, mip_level: mip.level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        &mip.bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(mip.row_bytes), rows_per_image: Some(mip.rows) },
        wgpu::Extent3d { width: mip.width.div_ceil(side) * side, height: mip.height.div_ceil(side) * side, depth_or_array_layers: 1 },
    );
}

/// A cube's mips as RGBA8 texels: `levels[k]` holds the six faces of
/// mip k (+x, -x, +y, -y, +z, -z), each `size >> k` texels a side.
pub struct PlainCube<'a> {
    pub size: u32,
    pub levels: Vec<[&'a [u8]; 6]>,
}

impl PlainCube<'_> {
    /// Whether every face holds the texels its mip's size says.
    pub fn is_whole(&self) -> bool {
        self.size > 0
            && self.levels.iter().enumerate().all(|(k, faces)| {
                let side = (self.size >> k).max(1) as usize;
                faces.iter().all(|face| face.len() == side * side * 4)
            })
    }

    /// Bytes the cube takes on the GPU.
    pub fn bytes(&self) -> u64 {
        self.levels.iter().flat_map(|faces| faces.iter()).map(|face| face.len() as u64).sum()
    }
}

/// Makes a cube texture of `cube`'s mips (RGBA8, read as it is or as
/// sRGB colour) and its two cube views. `None` where the faces do not
/// hold what their sizes say.
pub fn create_cube(device: &wgpu::Device, queue: &wgpu::Queue, cube: &PlainCube) -> Option<Uploaded> {
    if !cube.is_whole() || cube.levels.is_empty() {
        return None;
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("material cube"),
        size: wgpu::Extent3d { width: cube.size, height: cube.size, depth_or_array_layers: 6 },
        mip_level_count: cube.levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
    });
    for (level, faces) in cube.levels.iter().enumerate() {
        let side = (cube.size >> level).max(1);
        for (face, texels) in faces.iter().enumerate() {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level as u32, origin: wgpu::Origin3d { x: 0, y: 0, z: face as u32 }, aspect: wgpu::TextureAspect::All },
                texels,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side * 4), rows_per_image: Some(side) },
                wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            );
        }
    }
    let cube_view = |format: Option<wgpu::TextureFormat>| texture.create_view(&wgpu::TextureViewDescriptor { format, dimension: Some(wgpu::TextureViewDimension::Cube), ..Default::default() });
    let (view, srgb) = (cube_view(None), cube_view(Some(wgpu::TextureFormat::Rgba8UnormSrgb)));
    Some(Uploaded { bytes: cube.bytes(), texture, view, srgb })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mip(format: PlainFormat, width: u32, height: u32) -> PlainMip {
        let side = format.unit_side();
        let row_bytes = width.div_ceil(side) * format.unit_bytes();
        let rows = height.div_ceil(side);
        PlainMip { level: 0, width, height, row_bytes, rows, bytes: vec![0; (row_bytes * rows) as usize] }
    }

    #[test]
    fn mips_of_blocks_round_up_to_whole_blocks() {
        let small = mip(PlainFormat::Bc1, 2, 1);
        assert_eq!((small.row_bytes, small.rows), (8, 1));
        assert!(small.is_whole(PlainFormat::Bc1));
        let bc7 = mip(PlainFormat::Bc7, 100, 60);
        assert_eq!((bc7.row_bytes, bc7.rows), (25 * 16, 15));
        let mut short = bc7.clone();
        short.bytes.pop();
        assert!(!short.is_whole(PlainFormat::Bc7));
        assert!(!bc7.is_whole(PlainFormat::Bc1));
    }

    #[test]
    fn a_chain_counts_every_mip_in_whole_blocks() {
        // 8x8 BC1: 4 blocks, then 1, 1, 1 (4x4, 2x2, 1x1).
        assert_eq!(chain_bytes(PlainFormat::Bc1, 8, 8, 4), (4 + 1 + 1 + 1) * 8);
        assert_eq!(chain_bytes(PlainFormat::Rgba8, 4, 2, 3), (8 + 2 + 1) * 4);
    }

    #[test]
    fn a_cube_is_whole_when_each_mip_holds_six_faces_of_its_size() {
        let (big, small) = (vec![0u8; 4 * 4 * 4], vec![0u8; 2 * 2 * 4]);
        let cube = PlainCube { size: 4, levels: vec![[&big[..]; 6], [&small[..]; 6]] };
        assert!(cube.is_whole());
        assert_eq!(cube.bytes(), 6 * (64 + 16));
        // A face of the wrong size, or no size at all.
        let wrong = PlainCube { size: 4, levels: vec![[&big[..], &big[..], &small[..], &big[..], &big[..], &big[..]]] };
        assert!(!wrong.is_whole());
        assert!(!PlainCube { size: 0, levels: Vec::new() }.is_whole());
    }

    #[test]
    fn colour_formats_have_an_srgb_view_and_data_formats_none() {
        assert_eq!(PlainFormat::Bc7.wgpu().1, Some(wgpu::TextureFormat::Bc7RgbaUnormSrgb));
        assert_eq!(PlainFormat::Bc5 { signed: false }.wgpu(), (wgpu::TextureFormat::Bc5RgUnorm, None));
        assert_eq!(PlainFormat::Bc4 { signed: true }.unit_bytes(), 8);
        assert_eq!(PlainFormat::Bc6h { signed: false }.unit_bytes(), 16);
    }
}

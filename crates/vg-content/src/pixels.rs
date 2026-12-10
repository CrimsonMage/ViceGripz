//! Texture data in linear rows to RGBA8 for viewing. Values are shown as
//! stored: a one-channel format as grey, two channels as red and green,
//! float formats clamped to 0..1; no colour-space conversion.

use crate::Error;

/// A picture, 4 bytes per pixel (R, G, B, A), rows top down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// How a DXGI format is turned into pixels here.
#[derive(Clone, Copy)]
enum Reader {
    /// Texels of `bytes` bytes.
    Texel {
        bytes: usize,
        read: fn(&[u8]) -> [u8; 4],
    },
    /// 4x4 blocks of `bytes` bytes.
    Block {
        bytes: usize,
        read: fn(&[u8]) -> [[u8; 4]; 16],
    },
}

/// The DXGI name of a format number, for the formats read here.
pub fn format_name(format: u32) -> &'static str {
    match format {
        10 => "R16G16B16A16_FLOAT",
        11 => "R16G16B16A16_UNORM",
        28 => "R8G8B8A8_UNORM",
        29 => "R8G8B8A8_UNORM_SRGB",
        54 => "R16_FLOAT",
        56 => "R16_UNORM",
        61 => "R8_UNORM",
        65 => "A8_UNORM",
        71 => "BC1_UNORM",
        72 => "BC1_UNORM_SRGB",
        74 => "BC2_UNORM",
        75 => "BC2_UNORM_SRGB",
        77 => "BC3_UNORM",
        78 => "BC3_UNORM_SRGB",
        80 => "BC4_UNORM",
        81 => "BC4_SNORM",
        83 => "BC5_UNORM",
        84 => "BC5_SNORM",
        87 => "B8G8R8A8_UNORM",
        88 => "B8G8R8X8_UNORM",
        91 => "B8G8R8A8_UNORM_SRGB",
        93 => "B8G8R8X8_UNORM_SRGB",
        95 => "BC6H_UF16",
        96 => "BC6H_SF16",
        98 => "BC7_UNORM",
        99 => "BC7_UNORM_SRGB",
        _ => "unknown",
    }
}

fn reader(format: u32) -> Option<Reader> {
    let texel = |bytes, read| Some(Reader::Texel { bytes, read });
    let block = |bytes, read| Some(Reader::Block { bytes, read });
    match format {
        10 => texel(8, |t| [half(t, 0), half(t, 2), half(t, 4), half(t, 6)]),
        11 => texel(8, |t| [t[1], t[3], t[5], t[7]]),
        28 | 29 => texel(4, |t| [t[0], t[1], t[2], t[3]]),
        54 => texel(2, |t| grey(half(t, 0))),
        56 => texel(2, |t| grey(t[1])),
        61 | 65 => texel(1, |t| grey(t[0])),
        87 | 91 => texel(4, |t| [t[2], t[1], t[0], t[3]]),
        88 | 93 => texel(4, |t| [t[2], t[1], t[0], 255]),
        71 | 72 => block(8, |b| rgba_block(b, bcdec_rs::bc1)),
        74 | 75 => block(16, |b| rgba_block(b, bcdec_rs::bc2)),
        77 | 78 => block(16, |b| rgba_block(b, bcdec_rs::bc3)),
        80 => block(8, |b| bc4(b, false)),
        81 => block(8, |b| bc4(b, true)),
        83 => block(16, |b| bc5(b, false)),
        84 => block(16, |b| bc5(b, true)),
        95 => block(16, |b| bc6h(b, false)),
        96 => block(16, |b| bc6h(b, true)),
        98 | 99 => block(16, |b| rgba_block(b, bcdec_rs::bc7)),
        _ => None,
    }
}

/// Whether [`to_rgba`] reads this format.
pub fn readable(format: u32) -> bool {
    reader(format).is_some()
}

fn grey(v: u8) -> [u8; 4] {
    [v, v, v, 255]
}

/// A half float at `at`, clamped to 0..1, as a byte.
fn half(texel: &[u8], at: usize) -> u8 {
    unit(half_to_f32(u16::from_le_bytes([texel[at], texel[at + 1]])))
}

fn unit(v: f32) -> u8 {
    // NaN clamps to 0 in the cast.
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// The value of an IEEE half float stored as its 16 bits.
pub(crate) fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((h >> 10) & 0x1f);
    let fraction = f32::from(h & 0x3ff);
    let magnitude = match exponent {
        0 => fraction * 2f32.powi(-24),
        31 if fraction == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + fraction / 1024.0) * 2f32.powi(e - 15),
    };
    sign * magnitude
}

fn rgba_block(block: &[u8], decode: fn(&[u8], &mut [u8], usize)) -> [[u8; 4]; 16] {
    let mut out = [0u8; 64];
    decode(block, &mut out, 16);
    std::array::from_fn(|i| [out[4 * i], out[4 * i + 1], out[4 * i + 2], out[4 * i + 3]])
}

/// A signed channel as the decoder gives it (the bits of an `i8`) to grey:
/// -1 black, 1 white.
fn signed(v: u8) -> u8 {
    (v as i8 as i16 + 128).clamp(0, 255) as u8
}

fn bc4(block: &[u8], is_signed: bool) -> [[u8; 4]; 16] {
    let mut out = [0u8; 16];
    bcdec_rs::bc4(block, &mut out, 4, is_signed);
    out.map(|v| grey(if is_signed { signed(v) } else { v }))
}

fn bc5(block: &[u8], is_signed: bool) -> [[u8; 4]; 16] {
    let mut out = [0u8; 32];
    bcdec_rs::bc5(block, &mut out, 8, is_signed);
    let channel = |v| if is_signed { signed(v) } else { v };
    std::array::from_fn(|i| [channel(out[2 * i]), channel(out[2 * i + 1]), 0, 255])
}

fn bc6h(block: &[u8], is_signed: bool) -> [[u8; 4]; 16] {
    let mut out = [0f32; 48];
    bcdec_rs::bc6h_float(block, &mut out, 12, is_signed);
    std::array::from_fn(|i| {
        [
            unit(out[3 * i]),
            unit(out[3 * i + 1]),
            unit(out[3 * i + 2]),
            255,
        ]
    })
}

/// Turns `data`, the rows of a `width` x `height` texel picture in a DXGI
/// format (block formats: rows of 4x4 blocks covering it), into RGBA8.
pub fn to_rgba(format: u32, data: &[u8], width: u32, height: u32) -> Result<Image, Error> {
    let reader = reader(format)
        .ok_or_else(|| Error::Unsupported(format!("pixel format {format} is not read")))?;
    let (w, h) = (width as usize, height as usize);
    let mut rgba = vec![0u8; w * h * 4];
    match reader {
        Reader::Texel { bytes, read } => {
            let texels = data.chunks_exact(bytes).take(w * h);
            if texels.len() < w * h {
                return Err(Error::Corrupt("fewer texels than the picture has"));
            }
            for (texel, out) in texels.zip(rgba.chunks_exact_mut(4)) {
                out.copy_from_slice(&read(texel));
            }
        }
        Reader::Block { bytes, read } => {
            let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
            if data.len() / bytes < bw * bh {
                return Err(Error::Corrupt("fewer blocks than the picture has"));
            }
            for (i, block) in data.chunks_exact(bytes).take(bw * bh).enumerate() {
                put_block(&mut rgba, w, h, i % bw, i / bw, &read(block));
            }
        }
    }
    Ok(Image {
        width,
        height,
        rgba,
    })
}

/// Writes the texels of block (`bx`, `by`) that lie inside the picture.
fn put_block(rgba: &mut [u8], w: usize, h: usize, bx: usize, by: usize, texels: &[[u8; 4]; 16]) {
    for (i, texel) in texels.iter().enumerate() {
        let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
        if x < w && y < h {
            rgba[(y * w + x) * 4..][..4].copy_from_slice(texel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_formats_reorder_their_channels() {
        let rgba = to_rgba(28, &[1, 2, 3, 4, 5, 6, 7, 8], 2, 1).unwrap();
        assert_eq!(rgba.rgba, [1, 2, 3, 4, 5, 6, 7, 8]);
        let bgra = to_rgba(87, &[1, 2, 3, 4], 1, 1).unwrap();
        assert_eq!(bgra.rgba, [3, 2, 1, 4]);
        let r8 = to_rgba(61, &[9, 200], 1, 2).unwrap();
        assert_eq!(r8.rgba, [9, 9, 9, 255, 200, 200, 200, 255]);
        assert_eq!((r8.width, r8.height), (1, 2));
    }

    #[test]
    fn half_floats_clamp_to_bytes() {
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0x3800), 0.5);
        assert_eq!(half_to_f32(0xc000), -2.0);
        assert_eq!(half_to_f32(0x0001), 2f32.powi(-24));
        assert!(half_to_f32(0x7e00).is_nan());
        // 0.5, 4.0 (clamped), -2.0 (clamped), NaN alpha.
        let texel = [0x00, 0x38, 0x00, 0x44, 0x00, 0xc0, 0x00, 0x7e];
        assert_eq!(to_rgba(10, &texel, 1, 1).unwrap().rgba, [128, 255, 0, 0]);
    }

    #[test]
    fn bc1_block_of_one_colour_fills_and_crops() {
        // Both endpoints pure red (RGB565 0xF800), every index 0.
        let block = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];
        // 6x5 texels: 2x2 blocks, cropped at the right and bottom.
        let data = block.repeat(4);
        let image = to_rgba(71, &data, 6, 5).unwrap();
        assert_eq!(image.rgba.len(), 6 * 5 * 4);
        assert!(image.rgba.chunks_exact(4).all(|p| p == [255, 0, 0, 255]));
    }

    #[test]
    fn bc4_and_bc5_show_their_channels() {
        // Endpoints 255 and 0, every index 0: the first endpoint.
        let block = [255, 0, 0, 0, 0, 0, 0, 0];
        let grey = to_rgba(80, &block, 4, 4).unwrap();
        assert!(grey.rgba.chunks_exact(4).all(|p| p == [255, 255, 255, 255]));
        let mut two = block.to_vec();
        two.extend_from_slice(&[0, 255, 0, 0, 0, 0, 0, 0]);
        let rg = to_rgba(83, &two, 4, 4).unwrap();
        assert!(rg.rgba.chunks_exact(4).all(|p| p == [255, 0, 0, 255]));
    }

    #[test]
    fn short_data_and_unknown_formats_are_errors() {
        assert!(matches!(to_rgba(28, &[0; 7], 2, 1), Err(Error::Corrupt(_))));
        assert!(matches!(
            to_rgba(98, &[0; 16], 8, 4),
            Err(Error::Corrupt(_))
        ));
        assert!(matches!(
            to_rgba(2, &[0; 64], 1, 1),
            Err(Error::Unsupported(_))
        ));
        assert!(!readable(2));
        assert!(readable(98));
        assert_eq!(format_name(99), "BC7_UNORM_SRGB");
    }
}

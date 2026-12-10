//! The title's paint writer's byte rules: how a vehicle's layer records
//! are made from the vehicle metadata's records (the evaluator's feed
//! 76, "the paint writer", section 10.3: the writer READ in the
//! executable, each record-to-bytes rule FITTED against every record of
//! its table, and the layer records rebuilt from the files alone equal to
//! 94.8% of the live paints in every field they copy).
//!
//! Pure: raw records in (each whole, its name hash at +8), words out.
//! Reading the tables and resolving a preset to its records belongs to
//! [`crate::vehicle_colours`].

use crate::face_network::half;

/// A palette record's fields (table 1576, 88 bytes; READ).
mod palette {
    /// The row (i32) and the layer (i8) of the palette texture.
    pub const ROW: usize = 0x0c;
    pub const LAYER: usize = 0x10;
    /// The colour word (sRGB).
    pub const COLOUR: usize = 0x14;
    /// Wear layer B's colour sets: set 0's rows (three i32) and layers
    /// (three i8), set 1's, then six colour words (set 0's three, set
    /// 1's three).
    pub const SET0_ROWS: usize = 0x20;
    pub const SET0_LAYERS: usize = 0x2c;
    pub const SET1_ROWS: usize = 0x30;
    pub const SET1_LAYERS: usize = 0x3c;
    pub const SET_COLOURS: usize = 0x40;
}

/// A material record's fields (table 446, 72 bytes; READ).
pub mod material {
    /// Wear layer A's palette record's name.
    pub const WEAR_A_PALETTE: usize = 0x1c;
    /// The base's and wear layer A's roughness sets' names.
    pub const BASE_ROUGHNESS: usize = 0x20;
    pub const WEAR_A_ROUGHNESS: usize = 0x24;
    /// The two flake and anisotropy records' names (table 647).
    pub const FLAKES_FIRST: usize = 0x28;
    pub const FLAKES_SECOND: usize = 0x2c;
    /// The default paint type's name.
    pub const PAINT_TYPE: usize = 0x30;
    /// Which of the palette's wear-B colour sets the paint takes (u8).
    pub const WEAR_B_SET: usize = 0x3c;
}

/// The default paint config's metal and roughness word, wear layer B's
/// +24 (READ: config 70082353).
pub const WEAR_B_METAL_ROUGHNESS: u32 = 0xdeb5_0000;

fn word(raw: &[u8], at: usize) -> u32 {
    raw.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn signed(raw: &[u8], at: usize) -> i32 {
    word(raw, at) as i32
}

fn signed_byte(raw: &[u8], at: usize) -> i8 {
    raw.get(at).map_or(0, |&b| b as i8)
}

fn byte(raw: &[u8], at: usize) -> u32 {
    raw.get(at).map_or(0, |&b| u32::from(b))
}

fn float(raw: &[u8], at: usize) -> f32 {
    f32::from_bits(word(raw, at))
}

fn half_bits(raw: &[u8], at: usize) -> u32 {
    raw.get(at..at + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])))
}

fn half_float(raw: &[u8], at: usize) -> f32 {
    half::from_bits(half_bits(raw, at) as u16)
}

/// A value 0 to 1 as a byte, truncated as the writer does.
fn unit_byte(value: f32) -> u32 {
    (value.clamp(0.0, 1.0) * 255.0) as u32
}

/// A signed value -1 to 1 as a byte: (v + 1) * 127, truncated.
fn signed_unit_byte(value: f32, scale: f32) -> u32 {
    (((value + 1.0) * scale) as i32 & 0xff) as u32
}

/// A record's name (the hash at +8).
pub fn name_of(raw: &[u8]) -> u32 {
    word(raw, 8)
}

/// An sRGB colour word made linear per channel, rounded to bytes, its
/// fourth byte kept.
pub fn linear_word(srgb: u32) -> u32 {
    let mut out = srgb & 0xff00_0000;
    for k in 0..3 {
        let v = ((srgb >> (8 * k)) & 0xff) as f32 / 255.0;
        let l = if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        out |= ((l * 255.0).round() as u32) << (8 * k);
    }
    out
}

/// A palette row and layer as a layer record's +20: the row's low byte,
/// the layer's byte above it (255 none).
fn row_layer(row: i32, layer: i8) -> u32 {
    (row as u32 & 0xff) | (u32::from(layer as u8)) << 8
}

/// A base layer's own colour (linear) and palette row and layer (+16,
/// +20) from its palette record.
pub fn palette_base(raw: &[u8]) -> [u32; 2] {
    [linear_word(word(raw, palette::COLOUR)), row_layer(signed(raw, palette::ROW), signed_byte(raw, palette::LAYER))]
}

/// Wear layer B's colour and row and layer from the paint's palette
/// record: colour set `set` (the material's +0x3c), entry `variant`
/// (0 to 2); an entry whose row is -1 takes entry 0's.
pub fn palette_wear_b(raw: &[u8], set: u8, variant: u8) -> [u32; 2] {
    let (rows, layers, colours) = if set == 0 { (palette::SET0_ROWS, palette::SET0_LAYERS, palette::SET_COLOURS) } else { (palette::SET1_ROWS, palette::SET1_LAYERS, palette::SET_COLOURS + 12) };
    let entry = |j: usize| (signed(raw, rows + 4 * j), signed_byte(raw, layers + j), word(raw, colours + 4 * j));
    let picked = entry(usize::from(variant.min(2)));
    let (row, layer, colour) = if picked.0 >= 0 { picked } else { entry(0) };
    [linear_word(colour), row_layer(row, layer)]
}

/// A roughness set's two words (+24, +28; table 1081): the metal's and
/// the roughness's ends, then the grime per layer and the value and
/// saturation shifts.
pub fn roughness_words(raw: &[u8]) -> [u32; 2] {
    let b = |at: usize| unit_byte(float(raw, at));
    [b(0x0c) | b(0x10) << 8 | b(0x14) << 16 | b(0x18) << 24, b(0x24) << 8 | b(0x1c) << 16 | b(0x20) << 24]
}

/// A flake and anisotropy record's three words for row `k` (0 or 1;
/// table 647): the first two equal, the third the detail scale's half,
/// a signed byte and the anisotropy detail layer.
pub fn flake_words(raw: &[u8], k: usize) -> [u32; 3] {
    let index = raw.get(0x0c + 2 * k..0x0e + 2 * k).map_or(-1, |b| i16::from_le_bytes([b[0], b[1]]));
    let flag = if byte(raw, 0x4c) != 0 { 0x80 } else { 0 };
    let first = if index < 0 { 0x7f } else { (index as u32 & 0x7f) | flag };
    let w = first | ((float(raw, 0x10 + 4 * k) * 255.0) as i32 as u32 & 0xff) << 8 | signed_unit_byte(float(raw, 0x18 + 4 * k), 127.0) << 16 | signed_unit_byte(float(raw, 0x28 + 4 * k), 127.0) << 24;
    let third = u32::from(half::to_bits(15.0 * float(raw, 0x50))) | signed_unit_byte(float(raw, 0x20 + 4 * k), 127.0) << 16 | byte(raw, 0x4d) << 24;
    [w, w, third]
}

/// A paint type's words (table 1801): the absorption halves of the three
/// layers (+12 of k = 0, 1, 2), then +60 the coat, +64 the flakes, +68
/// and +72.
pub fn paint_type_words(raw: &[u8]) -> ([u32; 3], [u32; 4]) {
    let h = |at: usize| half_bits(raw, at);
    let absorption = [h(0x46) | h(0x48) << 16, h(0x4a) | h(0x40) << 16, h(0x3e) | h(0x44) << 16];
    let hf = |at: usize| half_float(raw, at);
    let coat_flags = byte(raw, 0x20) | byte(raw, 0x16) << 2 | byte(raw, 0x11) << 3;
    let coat = unit_byte(hf(0x12) * byte(raw, 0x10) as f32) | unit_byte(hf(0x14)) << 8 | unit_byte(float(raw, 0x24)) << 16 | coat_flags << 24;
    let flakes = (if byte(raw, 0x18) != 0 { 255 } else { 0 }) | unit_byte(hf(0x1c)) << 8 | unit_byte(hf(0x1e)) << 16 | (if byte(raw, 0x20) != 0 { unit_byte(hf(0x0e)) } else { 0 }) << 24;
    let extra = ((hf(0x2e) * 51.0) as i32 as u32 & 0xff) | ((hf(0x30) * 85.0) as i32 as u32 & 0xff) << 8 | unit_byte(float(raw, 0x28)) << 16 | byte(raw, 0x34) << 24;
    let lobe = unit_byte(hf(0x38)) | unit_byte(hf(0x3a)) << 8 | signed_unit_byte(hf(0x3c), 127.5) << 16 | unit_byte(hf(0x42)) << 24;
    (absorption, [coat, flakes, extra, lobe])
}

/// The flag bits the writer takes from the paint type's bytes, as
/// (bit, byte offset): a bit is set where its byte is not 0 (feed 76
/// §10.5, READ; equal on all 72,279 live vehicle paints).
const PAINT_TYPE_FLAGS: [(u32, usize); 6] = [(4, 0x17), (10, 0x16), (11, 0x18), (12, 0x10), (13, 0x0c), (14, 0x20)];
/// The flag bits it takes from the material's bytes (READ, the same).
const MATERIAL_FLAGS: [(u32, usize); 2] = [(9, 0x3d), (16, 0x3e)];
/// The flag bit the slot table's per-part dirt mask sets (+0xd00, READ).
const DIRT_MASKED_FLAG: u32 = 1 << 3;

/// A paint's flag word (PAINT+48): `stand_in`'s bits where the sources
/// are not read (the wear preset's, the model's), the paint type's,
/// the material's and the dirt mask's where they are.
pub fn paint_flags(stand_in: u32, paint_type: Option<&[u8]>, material: Option<&[u8]>, dirt_masked: bool) -> u32 {
    let mut flags = stand_in & !DIRT_MASKED_FLAG;
    if dirt_masked {
        flags |= DIRT_MASKED_FLAG;
    }
    let mut take = |raw: Option<&[u8]>, bits: &[(u32, usize)]| {
        let Some(raw) = raw else {
            return;
        };
        for &(bit, at) in bits {
            flags = flags & !(1 << bit) | u32::from(byte(raw, at) != 0) << bit;
        }
    };
    take(paint_type, &PAINT_TYPE_FLAGS);
    take(material, &MATERIAL_FLAGS);
    flags
}

#[cfg(test)]
mod tests;

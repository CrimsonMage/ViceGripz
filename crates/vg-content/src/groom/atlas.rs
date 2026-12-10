//! What the title's strand programs read to size and colour a strand,
//! beside the groom itself: three atlases of 64-texel rows and the
//! per-instance record that picks each groom's rows (as
//! `VS_HairStrandGeometry` and `hair_resolve` read them; the evaluator's
//! feed 56).
//!
//! Every atlas row is four **bands**, one per strand type (two bits a
//! strand), of sixteen samples from root to tip, read between the two
//! samples about `15 t` (`t` 0 at the root, 1 at the tip):
//!
//! - the **width** atlas: 64 × 320 single floats, the strand's width in
//!   metres (a head's rows: about 0.13 mm at the root, 0.2 at the
//!   widest, 0.1 at the tip);
//! - the **colour** atlas: 64 × 150 RGBA8 in sRGB, a root-to-tip ramp;
//! - the **property** atlas: 64 × 128 RGBA8 (R the roughness, G the light
//!   through the strand, B the light round it, A the width's profile).
//!
//! Rows are copies of streamed band objects named by sets
//! ([`super::bands`]), one row per live set.
//!
//! The atlases are not among the dump's textures (none of its texture
//! databases holds a texture of their sizes and formats; their rows sit
//! scattered, as an allocator at run time would place them), and the
//! records are written while the title runs, by character variation data
//! not read. So the viewer draws every groom with the fallback rows here
//! ([`WidthRow::fallback`], marked inferred); the readers are for data
//! that has them (a capture, or the running title). Where a character's
//! hair colour and scalp bedding come from is its appearance bag, per
//! component (the evaluator's feed 64: a hair component names a colour
//! record, two colours, a translucency and a texture, and a bedding
//! record, four scalp textures); the bag is not read yet, so that join is
//! the real source these fallbacks stand in for.
//!
//! The drawn width and its coverage: a strand is widened to at least the
//! pixel's footprint at its distance ([`footprint`]) and covers the share
//! of that its own width is ([`coverage`]); a groom drawn with a share of
//! its strands has each strand widened by that share ([`drawn_width`]).

use super::{half, u16_at, u32_at};

/// Bands of an atlas row: one per strand type.
pub const BANDS: usize = 4;
/// Samples of a band, root to tip.
pub const SAMPLES: usize = 16;
/// Texels of an atlas row.
pub const ROW_TEXELS: usize = BANDS * SAMPLES;

/// The bytes of the per-instance record (the program's bindless table,
/// indexed by the draw's instance number times this).
pub const RECORD_BYTES: usize = 336;
/// +84: points per strand, by level of detail (level 0 in bits 16-23,
/// the coarser levels' in bits 24-31).
pub const RECORD_POINTS_PER_LOD: usize = 84;
/// +92: the low half, a half float: the share of the groom's strands
/// drawn (times a per-draw value).
pub const RECORD_DRAWN_SHARE: usize = 92;
/// +132: the atlas rows: width (low 16 bits), property (bits 16-23),
/// colour (bits 24-31).
pub const RECORD_ATLAS_ROWS: usize = 132;
/// +140: the tint's strength (byte 0), the coverage boost (byte 1), the
/// 2 × 2 quad mask (byte 3).
pub const RECORD_LOOK: usize = 140;
/// +144: read by feed 56 as three palette rows and a half float scale,
/// but the captured objects hold a half from 7.7 to 277 in its low half
/// and zero in the high (feed 69, R5): more like a distance each frame.
/// Kept raw ([`Record::palette_rows`]); nothing tints by it.
pub const RECORD_PALETTE_ROWS: usize = 144;
/// +288: the groom buffer's address.
pub const RECORD_GROOM_BUFFER: usize = 288;
/// +296: the root coordinates' map.
pub const RECORD_ROOT_UV_MAP: usize = 296;
/// +304: the root map (a texture: palette blend weights and the tint's
/// alpha at the strand's root).
pub const RECORD_ROOT_MAP: usize = 304;
/// +308: the palette ramp (a texture: rows of tints along u).
pub const RECORD_PALETTE_RAMP: usize = 308;
/// +312: a class flag (its low half picks a resolve tile class).
pub const RECORD_CLASS: usize = 312;

/// The fewest of a groom's strands taken as drawn, dividing the width.
pub const MIN_DRAWN_SHARE: f32 = 0.01;
/// The narrowest and widest pixel footprint a strand is widened to,
/// metres.
pub const FOOTPRINT_MIN: f32 = 1e-6;
pub const FOOTPRINT_MAX: f32 = 0.01;
/// The coverage boost byte's scale: `1 + byte × this / screen height`.
pub const BOOST_SCALE: f32 = 720.0 / 255.0;
/// The coverage boost where no record says it (inferred: none).
pub const FALLBACK_BOOST: u8 = 0;

/// The fallback width row (inferred): one profile in every band, through
/// the medians of the title's head rows as measured in a captured frame
/// (root 0.134 mm, widest 0.200 mm a third of the way down, tip
/// 0.095 mm), straight between them. Not any one groom's row.
const FALLBACK_ROOT: f32 = 0.000_134;
const FALLBACK_WIDEST: f32 = 0.000_200;
const FALLBACK_WIDEST_AT: f32 = 1.0 / 3.0;
const FALLBACK_TIP: f32 = 0.000_095;

/// The place of `t` in a band: the sample before it and the share of the
/// way to the next.
fn band_place(t: f32) -> (usize, f32) {
    let place = t.clamp(0.0, 1.0) * (SAMPLES - 1) as f32;
    let before = (place as usize).min(SAMPLES - 2);
    (before, place - before as f32)
}

/// A row of the width atlas: per band sixteen widths, metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidthRow {
    pub bands: [[f32; SAMPLES]; BANDS],
}

impl WidthRow {
    /// One width all along every band.
    pub fn constant(width: f32) -> WidthRow {
        WidthRow { bands: [[width; SAMPLES]; BANDS] }
    }

    /// The fallback row (inferred; [`FALLBACK_ROOT`]).
    pub fn fallback() -> WidthRow {
        let at = |k: usize| {
            let t = k as f32 / (SAMPLES - 1) as f32;
            if t <= FALLBACK_WIDEST_AT {
                FALLBACK_ROOT + (FALLBACK_WIDEST - FALLBACK_ROOT) * t / FALLBACK_WIDEST_AT
            } else {
                FALLBACK_WIDEST + (FALLBACK_TIP - FALLBACK_WIDEST) * (t - FALLBACK_WIDEST_AT) / (1.0 - FALLBACK_WIDEST_AT)
            }
        };
        let band: [f32; SAMPLES] = std::array::from_fn(at);
        WidthRow { bands: [band; BANDS] }
    }

    /// Row `row` of a width atlas's texels (64 floats a row), if it has it.
    pub fn from_atlas(texels: &[f32], row: usize) -> Option<WidthRow> {
        let start = row.checked_mul(ROW_TEXELS)?;
        let texels = texels.get(start..start + ROW_TEXELS)?;
        Some(WidthRow { bands: std::array::from_fn(|b| std::array::from_fn(|k| texels[b * SAMPLES + k])) })
    }

    /// The width of a strand of type `band` at `t`, metres.
    pub fn at(&self, band: usize, t: f32) -> f32 {
        let samples = &self.bands[band % BANDS];
        let (before, share) = band_place(t);
        samples[before] + (samples[before + 1] - samples[before]) * share
    }
}

/// A strand's width as drawn: its row's over the share of the groom's
/// strands drawn (fewer strands, each wider).
pub fn drawn_width(width: f32, drawn_share: f32) -> f32 {
    width / drawn_share.max(MIN_DRAWN_SHARE)
}

/// The footprint of a pixel at `distance` metres, where a pixel spans
/// `pixel_per_metre` metres a metre away, clamped as the title clamps it.
pub fn footprint(pixel_per_metre: f32, distance: f32) -> f32 {
    (pixel_per_metre * distance).clamp(FOOTPRINT_MIN, FOOTPRINT_MAX)
}

/// The share of its drawn width a strand of width `width` covers when
/// drawn at least `footprint` wide, raised by the record's boost byte on a
/// screen `screen_height` pixels high.
pub fn coverage(width: f32, footprint: f32, boost: u8, screen_height: f32) -> f32 {
    (width / footprint).clamp(0.0, 1.0) * (1.0 + f32::from(boost) * BOOST_SCALE / screen_height.max(1.0))
}

/// The bytes of a RGBA8 atlas row's band at `t`, between the samples
/// about it (0-255).
pub fn rgba_at(texels: &[u8], row: usize, band: usize, t: f32) -> Option<[f32; 4]> {
    let (before, share) = band_place(t);
    let at = |k: usize| -> Option<[f32; 4]> {
        let start = (row * ROW_TEXELS + (band % BANDS) * SAMPLES + k) * 4;
        let px = texels.get(start..start + 4)?;
        Some(std::array::from_fn(|c| f32::from(px[c])))
    };
    let (a, b) = (at(before)?, at(before + 1)?);
    Some(std::array::from_fn(|c| a[c] + (b[c] - a[c]) * share))
}

/// sRGB's transfer undone (0-1 in, linear out).
fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// A strand's base colour from the colour atlas (sRGB texels), linear.
pub fn colour_at(texels: &[u8], row: usize, band: usize, t: f32) -> Option<[f32; 3]> {
    let rgba = rgba_at(texels, row, band, t)?;
    Some(std::array::from_fn(|c| to_linear(rgba[c] / 255.0)))
}

fn lerp3(a: [f32; 3], b: [f32; 3], share: f32) -> [f32; 3] {
    std::array::from_fn(|c| a[c] + (b[c] - a[c]) * share)
}

/// The palette's tint at a strand's root: the ramp (`ramp(row, u)`) read
/// at `u` = the root map's green, in the first palette row, then blended
/// toward the second row by the root map's red and toward the third by
/// its blue, a row of 255 skipped. `root` is the root map's texel (0-1).
pub fn palette_tint(ramp: impl Fn(u8, f32) -> [f32; 3], root: [f32; 4], rows: [u8; 3]) -> [f32; 3] {
    let u = root[1];
    let mut tint = if rows[0] == u8::MAX { [1.0; 3] } else { ramp(rows[0], u) };
    for (row, weight) in [(rows[1], root[0]), (rows[2], root[2])] {
        if row != u8::MAX {
            tint = lerp3(tint, ramp(row, u), weight);
        }
    }
    tint
}

/// A strand's colour: its base times the palette tint, as strongly as the
/// record's tint byte times the root map's alpha (0-1) say.
pub fn tinted(base: [f32; 3], tint: [f32; 3], strength: u8, root_alpha: f32) -> [f32; 3] {
    let share = f32::from(strength) / 255.0 * root_alpha;
    std::array::from_fn(|c| base[c] * (1.0 + (tint[c] - 1.0) * share))
}

/// The per-instance record's fields the strand programs read for a
/// groom's look and density, and the whole record as read.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub width_row: u16,
    pub property_row: u8,
    pub colour_row: u8,
    pub tint_strength: u8,
    pub coverage_boost: u8,
    /// Byte 2 of +140 (not interpreted).
    pub look_byte2: u8,
    pub quad_mask: u8,
    /// +144 as feed 56 read it (three palette rows, a half scale); its
    /// values say otherwise ([`RECORD_PALETTE_ROWS`]): not used.
    pub palette_rows: [u8; 3],
    pub palette_scale: f32,
    pub drawn_share: f32,
    pub points_per_lod: u32,
    /// The record's bytes, every field kept.
    pub raw: Vec<u8>,
}

impl Record {
    /// The record at the start of `bytes`, if they hold one.
    pub fn read(bytes: &[u8]) -> Option<Record> {
        let raw = bytes.get(..RECORD_BYTES)?.to_vec();
        let rows = u32_at(&raw, RECORD_ATLAS_ROWS)?;
        let look = u32_at(&raw, RECORD_LOOK)?.to_le_bytes();
        let palette = u32_at(&raw, RECORD_PALETTE_ROWS)?.to_le_bytes();
        Some(Record {
            width_row: rows as u16,
            property_row: (rows >> 16) as u8,
            colour_row: (rows >> 24) as u8,
            tint_strength: look[0],
            coverage_boost: look[1],
            look_byte2: look[2],
            quad_mask: look[3],
            palette_rows: [palette[0], palette[1], palette[2]],
            palette_scale: half(u16_at(&raw, RECORD_PALETTE_ROWS + 2)?),
            drawn_share: half(u16_at(&raw, RECORD_DRAWN_SHARE)?),
            points_per_lod: u32_at(&raw, RECORD_POINTS_PER_LOD)?,
            raw,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_width_row_reads_its_band_between_samples() {
        let texels: Vec<f32> = (0..2 * ROW_TEXELS).map(|i| i as f32).collect();
        let row = WidthRow::from_atlas(&texels, 1).unwrap();
        // Band 2 of row 1 starts at texel 64 + 32.
        assert_eq!(row.at(2, 0.0), 96.0);
        assert_eq!(row.at(2, 1.0), 111.0);
        assert!((row.at(2, 0.5) - 103.5).abs() < 1e-4);
        assert!(WidthRow::from_atlas(&texels, 2).is_none());
    }

    #[test]
    fn the_fallback_row_is_a_heads_widths_in_metres() {
        let row = WidthRow::fallback();
        assert!((row.at(0, 0.0) - 0.000_134).abs() < 1e-9);
        assert!((row.at(3, 1.0) - 0.000_095).abs() < 1e-9);
        let widest = (0..=100).map(|k| row.at(1, k as f32 / 100.0)).fold(0.0, f32::max);
        assert!((widest - 0.000_200).abs() < 1e-6, "{widest}");
    }

    #[test]
    fn a_strand_is_widened_to_the_footprint_and_covers_its_share() {
        // Half the groom drawn: each strand twice as wide.
        assert!((drawn_width(0.0001, 0.5) - 0.0002).abs() < 1e-9);
        assert!((drawn_width(0.0001, 0.0) - 0.01).abs() < 1e-9);
        // A millimetre a metre away, two metres off; clamped at 1 cm.
        assert!((footprint(0.001, 2.0) - 0.002).abs() < 1e-9);
        assert_eq!(footprint(0.001, 100.0), FOOTPRINT_MAX);
        assert_eq!(footprint(0.0, 1.0), FOOTPRINT_MIN);
        assert!((coverage(0.0005, 0.002, 0, 900.0) - 0.25).abs() < 1e-6);
        assert_eq!(coverage(0.004, 0.002, 0, 900.0), 1.0);
        // A boost of 255 on a 720-line screen doubles it.
        assert!((coverage(0.0005, 0.002, 255, 720.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_colour_is_its_ramp_tinted_by_the_palette_at_the_root() {
        // A ramp from black at the root to white at the tip in band 1.
        let mut texels = vec![0u8; ROW_TEXELS * 4];
        for k in 0..SAMPLES {
            let v = (k * 17) as u8;
            texels[(SAMPLES + k) * 4..(SAMPLES + k) * 4 + 4].copy_from_slice(&[v, v, v, 255]);
        }
        assert_eq!(colour_at(&texels, 0, 1, 0.0), Some([0.0; 3]));
        assert!((colour_at(&texels, 0, 1, 1.0).unwrap()[0] - 1.0).abs() < 1e-5);
        assert!(colour_at(&texels, 1, 1, 0.0).is_none());
        // Rows 3 (red) and 7 (blue), the second half taken by the root's red.
        let ramp = |row: u8, _u: f32| if row == 3 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
        assert_eq!(palette_tint(ramp, [0.5, 0.2, 1.0, 1.0], [3, 7, 255]), [0.5, 0.0, 0.5]);
        assert_eq!(palette_tint(ramp, [0.5, 0.2, 1.0, 1.0], [255, 255, 255]), [1.0; 3]);
        // Full strength at a root of full alpha: the tint; none: the base.
        let full = tinted([0.5; 3], [0.2, 1.0, 0.0], 255, 1.0);
        assert!(
            full.iter()
                .zip([0.1, 0.5, 0.0])
                .all(|(a, b)| (a - b).abs() < 1e-6),
            "{full:?}"
        );
        assert_eq!(tinted([0.5; 3], [0.2, 1.0, 0.0], 255, 0.0), [0.5; 3]);
    }

    #[test]
    fn a_record_reads_its_rows_and_look_bytes() {
        let mut raw = vec![0u8; RECORD_BYTES];
        raw[RECORD_ATLAS_ROWS..RECORD_ATLAS_ROWS + 4].copy_from_slice(&(0x2a05_0063u32).to_le_bytes());
        raw[RECORD_LOOK..RECORD_LOOK + 4].copy_from_slice(&[64, 142, 9, 0xff]);
        raw[RECORD_PALETTE_ROWS..RECORD_PALETTE_ROWS + 4].copy_from_slice(&[4, 41, 0, 0x3c]);
        raw[RECORD_DRAWN_SHARE..RECORD_DRAWN_SHARE + 2].copy_from_slice(&0x3800u16.to_le_bytes());
        let record = Record::read(&raw).unwrap();
        assert_eq!(
            (record.width_row, record.property_row, record.colour_row),
            (0x63, 5, 0x2a)
        );
        assert_eq!(
            (
                record.tint_strength,
                record.coverage_boost,
                record.look_byte2,
                record.quad_mask
            ),
            (64, 142, 9, 0xff)
        );
        assert_eq!(record.palette_rows, [4, 41, 0]);
        assert_eq!((record.palette_scale, record.drawn_share), (1.0, 0.5));
        assert_eq!(record.raw.len(), RECORD_BYTES);
        assert!(Record::read(&raw[..RECORD_BYTES - 1]).is_none());
    }
}

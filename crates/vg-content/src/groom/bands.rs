//! Where the title's colour, property and width atlas rows come from (the
//! evaluator's feed 69, "where the rows come from"): not computed, but
//! byte copies of streamed **band** objects, four to a row, one per strand
//! type, named by a **set** on the hair object (its colour set and its
//! property set). The CPU keeps one row per distinct live set and fills it
//! only when the set is new.
//!
//! - A set (0x1c bytes, the layout of `data.rpf` payload 471's type
//!   `cb8380c7`): its own hash, four band hashes, an RGBA8 average.
//! - A colour band (0xf0 bytes): its hash, three more, four RGBA float
//!   keys, floats, an RGBA8 average, then the sixteen baked sRGB RGBA8
//!   texels the row receives (+0xa4).
//! - A property band (0x19c bytes): its hash, its widest width in metres
//!   (+0x04, at an A of 255), some eighty floats not decoded, then the sixteen RGBA8
//!   texels the row receives (+0x154): R the roughness, G the light
//!   through the strand, B the light round it, A the width's profile.
//!
//! Which sets a hair takes (feed 71): its property set and default colour
//! set hang on the hair drawable's 64-bit name in the hair pack's own
//! same-named `#mt` (a map of 56-byte records); the worn colour set is the
//! appearance bag's hair colour (`f7b14eb8`) where it has one (not read:
//! the default is worn). The bands and sets are not stored as these
//! objects: the title builds them at load from four binary XML databases
//! (feed 72), read and baked by [`super::library`], which also reads the
//! `#mt` join; these readers are the live objects' layouts. The width row
//! has a second source, the groom's own page ([`page_width`]), which
//! comes first.

use super::atlas::{BANDS, SAMPLES, WidthRow};
use super::{half, u16_at, u32_at};

/// Bytes of a set.
pub const SET_BYTES: usize = 0x1c;
/// Bytes of a colour band, and where its sixteen texels start.
pub const COLOUR_BAND_BYTES: usize = 0xf0;
pub const COLOUR_BAND_TEXELS: usize = 0xa4;
/// Bytes of a property band, where its widest width (metres) is, and
/// where its sixteen texels start.
pub const PROPERTY_BAND_BYTES: usize = 0x19c;
pub const PROPERTY_BAND_WIDTH: usize = 0x04;
pub const PROPERTY_BAND_TEXELS: usize = 0x154;
/// The narrowest and widest a width row's sample is clamped to, metres.
pub const WIDTH_MIN: f32 = 1e-6;
pub const WIDTH_MAX: f32 = 0.0255;
/// The groom page root's flag byte (+0x25) and the bit that says its
/// width profile fills the groom's width row; the profile's scale (a half
/// float, metres at a byte of 255) and its sixteen bytes.
pub const PAGE_FLAGS: usize = 0x25;
pub const PAGE_WIDTH_BIT: u8 = 1 << 1;
pub const PAGE_WIDTH_SCALE: usize = 0xf0;
pub const PAGE_WIDTH_PROFILE: usize = 0x110;

/// Sixteen RGBA8 texels from root to tip: one band of a row.
pub type Band = [[u8; 4]; SAMPLES];

/// A colour or property set: its hash and its four bands' hashes, one
/// per strand type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Set {
    pub hash: u32,
    pub bands: [u32; BANDS],
    pub average: [u8; 4],
}

impl Set {
    /// The set at the start of `bytes`.
    pub fn read(bytes: &[u8]) -> Option<Set> {
        let word = |k: usize| u32_at(bytes, 4 * k);
        Some(Set {
            hash: word(0)?,
            bands: [word(1)?, word(2)?, word(3)?, word(4)?],
            average: word(5)?.to_le_bytes(),
        })
    }

    /// The row the set fills: its four bands' texels, each found by its
    /// hash (`band`); none if one is missing.
    pub fn row(&self, band: impl Fn(u32) -> Option<Band>) -> Option<[Band; BANDS]> {
        let found = self.bands.map(band);
        found.iter().all(Option::is_some).then(|| found.map(|b| b.unwrap_or_default()))
    }
}

/// The sixteen texels at `at` in `bytes`.
fn band_texels(bytes: &[u8], at: usize) -> Option<Band> {
    let texels = bytes.get(at..at + 4 * SAMPLES)?;
    Some(std::array::from_fn(|k| std::array::from_fn(|c| texels[4 * k + c])))
}

/// A colour band's hash and texels (sRGB), from its bytes.
pub fn colour_band(bytes: &[u8]) -> Option<(u32, Band)> {
    (bytes.len() >= COLOUR_BAND_BYTES).then_some(())?;
    Some((u32_at(bytes, 0)?, band_texels(bytes, COLOUR_BAND_TEXELS)?))
}

/// A property band: its hash, its widest width (metres) and texels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PropertyBand {
    pub hash: u32,
    pub width: f32,
    pub texels: Band,
}

impl PropertyBand {
    /// The band from its bytes.
    pub fn read(bytes: &[u8]) -> Option<PropertyBand> {
        (bytes.len() >= PROPERTY_BAND_BYTES).then_some(())?;
        let width = f32::from_le_bytes(bytes.get(PROPERTY_BAND_WIDTH..PROPERTY_BAND_WIDTH + 4)?.try_into().ok()?);
        Some(PropertyBand { hash: u32_at(bytes, 0)?, width, texels: band_texels(bytes, PROPERTY_BAND_TEXELS)? })
    }

    /// The band's widths, metres: its width over 255 times each texel's
    /// A, clamped (the property set's path to a width row).
    pub fn widths(&self) -> [f32; SAMPLES] {
        self.texels.map(|t| (self.width / 255.0 * f32::from(t[3])).clamp(WIDTH_MIN, WIDTH_MAX))
    }
}

/// The width row of a property set's four bands.
pub fn property_width(bands: &[PropertyBand; BANDS]) -> WidthRow {
    WidthRow { bands: bands.map(|b| b.widths()) }
}

/// The width row the groom's page root fills where its flag says so: the
/// half at +0xf0 over 255 times each of the sixteen bytes at +0x110,
/// clamped, the same in every band (`system` the groom's system page).
pub fn page_width(system: &[u8]) -> Option<WidthRow> {
    if system.get(PAGE_FLAGS)? & PAGE_WIDTH_BIT == 0 {
        return None;
    }
    let scale = half(u16_at(system, PAGE_WIDTH_SCALE)?) / 255.0;
    let profile = system.get(PAGE_WIDTH_PROFILE..PAGE_WIDTH_PROFILE + SAMPLES)?;
    let band: [f32; SAMPLES] = std::array::from_fn(|k| (scale * f32::from(profile[k])).clamp(WIDTH_MIN, WIDTH_MAX));
    (scale.is_finite()).then_some(WidthRow { bands: [band; BANDS] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_reads_its_four_bands_and_fills_a_row_from_them() {
        let mut bytes = vec![0u8; SET_BYTES];
        for (k, v) in [7u32, 1, 2, 3, 4, 0x8040_2010].iter().enumerate() {
            bytes[4 * k..4 * k + 4].copy_from_slice(&v.to_le_bytes());
        }
        let set = Set::read(&bytes).unwrap();
        assert_eq!((set.hash, set.bands, set.average), (7, [1, 2, 3, 4], [0x10, 0x20, 0x40, 0x80]));
        let row = set.row(|h| Some([[h as u8; 4]; SAMPLES])).unwrap();
        assert_eq!(row[2][5], [3; 4], "band 2 is the third hash's");
        assert!(set.row(|h| (h != 3).then_some([[0; 4]; SAMPLES])).is_none(), "a missing band: no row");
    }

    #[test]
    fn a_property_bands_width_is_its_metres_times_the_texels_alpha() {
        let mut bytes = vec![0u8; PROPERTY_BAND_BYTES];
        bytes[PROPERTY_BAND_WIDTH..PROPERTY_BAND_WIDTH + 4].copy_from_slice(&0.000_2f32.to_le_bytes());
        for k in 0..SAMPLES {
            bytes[PROPERTY_BAND_TEXELS + 4 * k + 3] = if k == 0 { 0 } else { 255 };
        }
        let band = PropertyBand::read(&bytes).unwrap();
        let widths = band.widths();
        assert_eq!(widths[0], WIDTH_MIN, "clamped");
        assert!((widths[8] - 0.000_2).abs() < 1e-9, "{widths:?}");
        assert!((property_width(&[band; BANDS]).at(1, 0.5) - 0.000_2).abs() < 1e-9);
    }

    #[test]
    fn a_groom_page_fills_its_width_row_only_where_its_flag_says() {
        let mut system = vec![0u8; PAGE_WIDTH_PROFILE + SAMPLES];
        // A scale of about 0.0255 m and a profile of 1, then 2.
        system[PAGE_WIDTH_SCALE..PAGE_WIDTH_SCALE + 2].copy_from_slice(&0x2687u16.to_le_bytes());
        system[PAGE_WIDTH_PROFILE..].fill(2);
        system[PAGE_WIDTH_PROFILE] = 1;
        assert!(page_width(&system).is_none(), "no flag: not the page's");
        system[PAGE_FLAGS] = PAGE_WIDTH_BIT;
        let row = page_width(&system).unwrap();
        let scale = half(0x2687) / 255.0;
        assert!((row.bands[3][0] - scale).abs() < 1e-9 && (row.bands[0][9] - 2.0 * scale).abs() < 1e-9, "{row:?}");
    }
}

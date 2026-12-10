//! Half floats (IEEE binary16): what the title's face programs store and
//! compute in. Its formula interpreter writes every result as a half and
//! its graph's tensors and weights are halves, so a faithful port rounds
//! to one after each step ([`round`]).

/// The 16 bits of the half float nearest `value`, ties to even (the
/// GPU's conversion): subnormals kept, values past the largest half
/// (65,504, with its rounding margin) infinite, NaN kept a NaN.
pub fn to_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let magnitude = bits & 0x7fff_ffff;
    if magnitude >= 0x7f80_0000 {
        // Infinity stays infinite; a NaN keeps a quiet NaN's top bit.
        return sign | 0x7c00 | if magnitude > 0x7f80_0000 { 0x0200 } else { 0 };
    }
    // 65,520 and up round to infinity.
    if magnitude >= 0x477f_f000 {
        return sign | 0x7c00;
    }
    // Under 2^-14: a subnormal half, a whole number of 2^-24.
    if magnitude < 0x3880_0000 {
        let units = (f32::from_bits(magnitude) * 16_777_216.0).round_ties_even() as u16;
        return sign | units;
    }
    let exponent = (magnitude >> 23) as i32 - 127 + 15;
    let mantissa = magnitude & 0x7f_ffff;
    let mut half = ((exponent as u32) << 10) | (mantissa >> 13);
    let rest = mantissa & 0x1fff;
    // Round to nearest, ties to even; a carry moves into the exponent.
    if rest > 0x1000 || (rest == 0x1000 && half & 1 == 1) {
        half += 1;
    }
    sign | half as u16
}

/// The value of a half float stored as its 16 bits.
pub fn from_bits(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exponent = u32::from((bits >> 10) & 0x1f);
    let mantissa = u32::from(bits & 0x3ff);
    match exponent {
        0 => {
            let value = mantissa as f32 / 16_777_216.0;
            if sign != 0 { -value } else { value }
        }
        31 => f32::from_bits(sign | 0x7f80_0000 | mantissa << 13),
        _ => f32::from_bits(sign | (exponent + 127 - 15) << 23 | mantissa << 13),
    }
}

/// `value` rounded to the nearest half float.
pub fn round(value: f32) -> f32 {
    from_bits(to_bits(value))
}

/// The half float stored at byte `at` of `bytes`.
pub fn read(bytes: &[u8], at: usize) -> Option<f32> {
    Some(from_bits(u16::from_le_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

/// The `count` half floats stored from byte `at` of `bytes`, as floats.
pub fn read_many(bytes: &[u8], at: usize, count: usize) -> Option<Vec<f32>> {
    let end = at.checked_add(count.checked_mul(2)?)?;
    Some(
        bytes
            .get(at..end)?
            .chunks_exact(2)
            .map(|h| from_bits(u16::from_le_bytes([h[0], h[1]])))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_round_to_nearest_even_and_back() {
        assert_eq!(to_bits(1.0), 0x3c00);
        assert_eq!(to_bits(-2.0), 0xc000);
        assert_eq!(to_bits(65504.0), 0x7bff);
        assert_eq!(to_bits(65520.0), 0x7c00, "past the largest: infinite");
        assert_eq!(to_bits(2f32.powi(-24)), 0x0001, "the smallest subnormal");
        assert_eq!(
            to_bits(2f32.powi(-26)),
            0x0000,
            "a quarter of it rounds to zero"
        );
        // 1 + 2^-11 lies halfway between 1 and the next half: to even (1).
        assert_eq!(to_bits(1.0 + 2f32.powi(-11)), 0x3c00);
        // 1 + 3 * 2^-11 lies halfway between two: to even (up).
        assert_eq!(to_bits(1.0 + 3.0 * 2f32.powi(-11)), 0x3c02);
        assert!(from_bits(to_bits(f32::NAN)).is_nan());
        for bits in [0x0001u16, 0x03ff, 0x0400, 0x3555, 0x7bff, 0x8001, 0xc000] {
            assert_eq!(to_bits(from_bits(bits)), bits, "{bits:#06x}");
            assert_eq!(
                from_bits(bits),
                crate::pixels::half_to_f32(bits),
                "{bits:#06x}"
            );
        }
        assert_eq!(round(0.1), 0.099975586);
    }
}

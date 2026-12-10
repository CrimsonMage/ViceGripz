//! A vehicle's cabin as its paint records see it (the evaluator's feed
//! 77, section 9): the title has no interior shader or drawable; the
//! dashboard, seats, door cards and lining are vertices of the body's own
//! materials whose first colour stream's alpha names an interior part,
//! and those parts take their own paint slots through the same slot map
//! as the body (MEASURED on four models and in the live slot maps).
//!
//! Which preset slots fill the cabin's paints ("Interior Primary Textile
//! Material/Colour", carpet, roof lining, ...) is not read yet, so the
//! cabin takes two neutral stand-in paints, hard trim and textile, with
//! the flags, coat and fabric words the live interior paints hold.

use super::{coat_flag, colour_bytes, layer_offset, paint_offset, LayerRecord, PaintChoice, PaintRecord, LAYERS_A_PAINT};

/// The two kinds of cabin paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cabin {
    /// Dashboard, consoles, door cards, pedals, steering wheel.
    Trim,
    /// Seats, belts, roof lining, carpet and mats.
    Textile,
}

/// The interior part ids (MEASURED, feed 77 §9.1 and §9.3: the part ids
/// are global, the same number the same part on every model).
const CABIN_PARTS: [(u8, u8); 3] = [(40, 58), (172, 195), (201, 207)];

/// The textile parts among them: those whose live paints carry the
/// textile flag (feed 77 §9.4: 46-48, 51-54, 178; MEASURED) and those
/// named "Interior Primary Textile Material" (§9.3: 175, 195), plus the
/// carpet (49; its paint holds the carpet's second lobe, §9.4; inferred).
const TEXTILE_PARTS: [u8; 11] = [46, 47, 48, 49, 51, 52, 53, 54, 175, 178, 195];

/// The cabin paint a part id takes, or `None` for a body part.
pub fn cabin_of(part: u8) -> Option<Cabin> {
    if TEXTILE_PARTS.contains(&part) {
        return Some(Cabin::Textile);
    }
    CABIN_PARTS.iter().any(|&(low, high)| (low..=high).contains(&part)).then_some(Cabin::Trim)
}

/// The flag words of live interior paints (MEASURED, feed 77 §9.4): bit 3
/// on every interior paint and on no body paint (the simple dirt masked),
/// bit 14 on the textiles.
const TRIM_FLAGS: u32 = 0x8790_0009;
const TEXTILE_FLAGS: u32 = 0x8790_4009;

/// The stand-in colours (linear, by look): a near-black plastic, a dark
/// grey cloth. Not the title's: the interior slots' presets are not read.
const TRIM_COLOUR: [f32; 3] = [0.02, 0.02, 0.021];
const TEXTILE_COLOUR: [f32; 3] = [0.035, 0.034, 0.033];

/// Metal 0, roughness within the ranges the live paints hold (MEASURED,
/// feed 77 §9.4): hard trim 0.26 to 0.66, textile 0.55 to 0.95.
const TRIM_METAL_ROUGHNESS: u32 = 0xa842_0000;
const TEXTILE_METAL_ROUGHNESS: u32 = 0xf28c_0000;

/// The coat word: amount 0 on every interior paint (MEASURED); a
/// textile's roughness fixed at byte 2, 0xd2 = 0.82 (MEASURED, one of the
/// two values the live textiles hold).
const TRIM_COAT: u32 = 0x00b2_1900;
const TEXTILE_COAT: u32 = coat_flag::FIXED_ROUGHNESS | 0x00d2_1900;

/// The second-lobe word (LAYER+72, MEASURED): hard trim none; a seat's
/// textile a second lobe of 0.35. Carried as the title holds it; the
/// lighting does not read it yet (the sheen family's entry is open).
const TRIM_LOBE: u32 = 0xff7f_ff00;
const TEXTILE_LOBE: u32 = 0xff3f_e558;

/// The paint record and three layer records of a cabin paint.
pub fn records(cabin: Cabin) -> (PaintRecord, [LayerRecord; LAYERS_A_PAINT]) {
    let (colour, flags, metal_roughness, coat, lobe) = match cabin {
        Cabin::Trim => (TRIM_COLOUR, TRIM_FLAGS, TRIM_METAL_ROUGHNESS, TRIM_COAT, TRIM_LOBE),
        Cabin::Textile => (TEXTILE_COLOUR, TEXTILE_FLAGS, TEXTILE_METAL_ROUGHNESS, TEXTILE_COAT, TEXTILE_LOBE),
    };
    let mut paint = PaintRecord::of(&PaintChoice::default());
    paint.set(paint_offset::FLAGS, flags);
    // The wear layers in the paint's own colour and finish (a stand-in:
    // the textile masks then grain the roughness, not the colour).
    let mut layers = LayerRecord::of(&PaintChoice { colour, ..PaintChoice::default() });
    for layer in &mut layers {
        layer.set(layer_offset::OWN_COLOUR, colour_bytes(colour));
        layer.set(layer_offset::METAL_ROUGHNESS, metal_roughness);
        layer.set(layer_offset::COAT, coat);
        layer.set(layer_offset::LOBE, lobe);
    }
    (paint, layers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::paint::paint_flag;

    #[test]
    fn parts_are_sorted_into_cabin_and_body() {
        assert_eq!(cabin_of(0), None);
        assert_eq!(cabin_of(61), None);
        assert_eq!(cabin_of(40), Some(Cabin::Trim));
        assert_eq!(cabin_of(186), Some(Cabin::Trim));
        assert_eq!(cabin_of(207), Some(Cabin::Trim));
        assert_eq!(cabin_of(47), Some(Cabin::Textile));
        assert_eq!(cabin_of(175), Some(Cabin::Textile));
        assert_eq!(cabin_of(255), None);
    }

    #[test]
    fn cabin_paints_take_no_dirt_and_no_coat() {
        for cabin in [Cabin::Trim, Cabin::Textile] {
            let (paint, layers) = records(cabin);
            assert_ne!(paint.word(paint_offset::FLAGS) & paint_flag::DIRT_MASKED, 0);
            assert!(layers.iter().all(|l| l.word(layer_offset::COAT) & 0xff == 0));
        }
        let (_, textile) = records(Cabin::Textile);
        assert_ne!(textile[0].word(layer_offset::COAT) & coat_flag::FIXED_ROUGHNESS, 0);
    }
}

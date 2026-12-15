//! Skin under clothes. A character's body comes in sections: the upper
//! body and arms (the `hand` parts) and the lower body and legs (the
//! `feet` parts), each in variants cut to fit what is worn over them,
//! named for it: `<section>_<body>_000_tshirt_a02` (the upper body with
//! the skin a t-shirt covers left out), `_croptop_a00`, `_pantshigh_a02`
//! (only the feet and ankles), `_shortshigh_a02`, `_gstring_a00`,
//! `_pantsrip_a00` (the knees, for torn trousers), and the whole one
//! (`_nude_cull`, `_full`). The engine picks one by the garment's
//! variation data, which is not among the plain payloads; this picks
//! one by the garment's word, so skin that a garment hides is not drawn
//! (it shows through the cloth otherwise).

use crate::assembly::{Ped, PedChoice, Slot};

/// The variant words that fit under a garment, the better first.
fn fits(garment: &str, slot: Slot) -> &'static [&'static str] {
    let crop = ["crop", "cropped"].iter().any(|w| garment.contains(w));
    match slot {
        Slot::Hands if crop => &["croptop", "tshirt"],
        Slot::Hands if ["tanktop", "bra", "bodice", "swimsuit", "bikini", "lingerie"].iter().any(|w| garment.starts_with(w)) => &[],
        Slot::Hands => &["tshirt"],
        Slot::Feet if garment.starts_with("shorts") => &["shorts", "gstring"],
        Slot::Feet if ["undies", "swimsuit", "bikini", "lingerie", "brabikini"].iter().any(|w| garment.starts_with(w)) => &["gstring"],
        Slot::Feet if garment.starts_with("skirt") || garment.starts_with("dress") => &["gstring"],
        Slot::Feet => &["pantshigh", "pantsmid", "pantslow"],
        _ => &[],
    }
}

/// Garments that hide a body section whole when no cut of it fits: long
/// trousers and full suits over the lower body (the feet are the shoes'),
/// tops with sleeves over the upper body (the hands stay: they are part
/// of no garment).
fn hides_whole(garment: &str, slot: Slot) -> bool {
    match slot {
        Slot::Feet => ["pants", "basebottoms", "fullbody", "costume"].iter().any(|w| garment.starts_with(w)),
        _ => false,
    }
}

/// Which body sections a slot's garment covers.
fn covers(slot: Slot) -> &'static [Slot] {
    match slot {
        Slot::Top | Slot::Outer => &[Slot::Hands],
        Slot::Bottoms => &[Slot::Feet],
        Slot::FullBody => &[Slot::Hands, Slot::Feet],
        _ => &[],
    }
}

/// The variant `chosen` if it is a whole one, else the first whole one
/// there is.
fn whole(variants: &[(String, u32)], chosen: usize) -> Option<usize> {
    let is_whole = |v: usize| variants.get(v).is_some_and(|(words, _)| WHOLE.contains(&words.as_str()));
    if is_whole(chosen) {
        return Some(chosen);
    }
    WHOLE.iter().find_map(|w| variants.iter().position(|(words, _)| words == w))
}

/// The garment word of a drawable's label (`tshirtcrewneck 000` →
/// `tshirtcrewneck`).
fn garment_of(label: &str) -> &str {
    label.split(' ').next().unwrap_or(label)
}

/// The variants of a body section that are the whole of it (no skin cut
/// away), the better first.
const WHOLE: [&str; 2] = ["full", "nude_cull"];

/// `choice` with the body sections cut to fit what is worn: each section
/// covered by a garment takes the variant named for it, or is left out
/// where the garment hides it whole and shoes are worn. Where no cut fits
/// what is worn over a section (or nothing is), it is whole: a whole
/// variant chosen stays, a cut chosen gives way to [`WHOLE`]'s first (a
/// body type's first variant can be a cut: `mr1`'s upper body's is the
/// t-shirt's, which left a bare chest open).
pub fn covered(ped: &Ped, choice: &PedChoice) -> PedChoice {
    let mut out = choice.clone();
    if ped.animal {
        return out;
    }
    let worn = |slot: Slot| ped.slots.iter().zip(choice).any(|(s, c)| s.slot == slot && c.is_some());
    for (k, s) in ped.slots.iter().enumerate() {
        if !matches!(s.slot, Slot::Hands | Slot::Feet) {
            continue;
        }
        let Some((d, _)) = out[k] else {
            continue;
        };
        let garments: Vec<&str> = ped
            .slots
            .iter()
            .zip(choice)
            .filter(|(g, _)| covers(g.slot).contains(&s.slot))
            .filter_map(|(g, c)| c.map(|(gd, _)| garment_of(&g.drawables[gd].label)))
            .collect();
        let Some(variants) = s.drawables.get(d).map(|dr| &dr.variants) else {
            continue;
        };
        let cut = garments.iter().find_map(|g| fits(g, s.slot).iter().find_map(|w| variants.iter().position(|(v, _)| v.starts_with(w))));
        if let Some(v) = cut {
            out[k] = Some((d, v));
        } else if garments.iter().any(|g| hides_whole(g, s.slot)) && (s.slot != Slot::Feet || worn(Slot::Shoes)) {
            out[k] = None;
        } else if let Some(v) = whole(variants, out[k].map_or(0, |(_, v)| v)) {
            out[k] = Some((d, v));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembly::{Drawable, PedSlot};

    fn slot(slot: Slot, drawables: &[(&str, &[&str])]) -> PedSlot {
        PedSlot {
            slot,
            label: slot.name().to_owned(),
            drawables: drawables
                .iter()
                .map(|(label, variants)| Drawable { label: (*label).to_owned(), variants: variants.iter().enumerate().map(|(n, v)| ((*v).to_owned(), n as u32)).collect() })
                .collect(),
        }
    }

    fn made_up() -> Ped {
        Ped {
            name: "xr1".into(),
            animal: false,
            slots: vec![
                slot(Slot::Hands, &[("hand 000", &["full", "nude_cull", "croptop_a00", "tshirt_a02"])]),
                slot(Slot::Feet, &[("feet 000", &["full", "nude_cull", "gstring_a00", "pantshigh_a02", "shortshigh_a02"])]),
                slot(Slot::Top, &[("tshirtcrewneck 000", &["full"]), ("tshirtcrop 001", &["full"]), ("tanktopcasual 002", &["full"])]),
                slot(Slot::Bottoms, &[("pantsjeans 000", &["full"]), ("shortsjeans 001", &["full"]), ("skirtpencil 002", &["full"])]),
                slot(Slot::Shoes, &[("shoessneakers 000", &["full"])]),
            ],
            skeleton: None,
            hair_shells: Vec::new(),
            shells_skeleton: None,
            spare_eyes: None,
            face_stand_ins: Vec::new(),
        }
    }

    #[test]
    fn a_body_section_takes_the_cut_its_garment_names() {
        let ped = made_up();
        let dressed = covered(&ped, &vec![Some((0, 0)), Some((0, 0)), Some((0, 0)), Some((0, 0)), Some((0, 0))]);
        assert_eq!(dressed[0], Some((0, 3)), "a t-shirt: the upper body's tshirt cut");
        assert_eq!(dressed[1], Some((0, 3)), "jeans: the feet alone");
        let crop = covered(&ped, &vec![Some((0, 0)), Some((0, 0)), Some((1, 0)), Some((1, 0)), None]);
        assert_eq!(crop[0], Some((0, 2)), "a crop top: its own cut");
        assert_eq!(crop[1], Some((0, 4)), "shorts: the shorts cut");
        let open = covered(&ped, &vec![Some((0, 1)), Some((0, 1)), Some((2, 0)), Some((2, 0)), None]);
        assert_eq!(open[0], Some((0, 1)), "a tank top hides no cut: left as chosen");
        assert_eq!(open[1], Some((0, 2)), "a skirt: the legs to the hips");
        let nude = covered(&ped, &vec![Some((0, 1)), Some((0, 1)), None, None, None]);
        assert_eq!(nude[..2], [Some((0, 1)), Some((0, 1))]);
    }

    #[test]
    fn long_trousers_without_a_cut_hide_the_legs_when_shoes_are_worn() {
        let mut ped = made_up();
        ped.slots[1] = slot(Slot::Feet, &[("feet 000", &["nude_cull", "pantsrip_a00", "shortsmid_a02"])]);
        let shod = covered(&ped, &vec![None, Some((0, 0)), None, Some((0, 0)), Some((0, 0))]);
        assert_eq!(shod[1], None);
        let barefoot = covered(&ped, &vec![None, Some((0, 0)), None, Some((0, 0)), None]);
        assert_eq!(barefoot[1], Some((0, 0)));
    }

    #[test]
    fn a_cut_chosen_with_nothing_over_it_gives_way_to_the_whole_section() {
        let mut ped = made_up();
        // `mr1`'s upper body: its first variant is the t-shirt's cut.
        ped.slots[0] = slot(Slot::Hands, &[("hand 000", &["tshirt_a02", "tshirt_b00", "nude_cull", "nude_cull_fp"])]);
        let bare = covered(&ped, &vec![Some((0, 0)), None, None, None, None]);
        assert_eq!(bare[0], Some((0, 2)), "a bare chest: the whole upper body");
        let dressed = covered(&ped, &vec![Some((0, 0)), None, Some((0, 0)), None, None]);
        assert_eq!(dressed[0], Some((0, 0)), "under a t-shirt: its cut");
    }
}

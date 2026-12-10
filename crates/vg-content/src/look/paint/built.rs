//! The paints a vehicle's slot table builds (`vehicle_colours::slots`,
//! the evaluator's feed 78) added to its records: each slot a paint and
//! three layer records as the writer makes them, and the parts whose
//! paint the table knows sent to their slot's paint in every body slot
//! map: every part, where the model's colour data was found (its
//! defaults, `vehicle_colours::model`).
//!
//! Without it, a part no rule reached keeps its draw's use; a cabin part
//! among those keeps the cabin's stand-in paint ([`super::cabin`]).

use super::{paint_offset, LayerRecord, PaintChoice, PaintRecord, PaintUse, VehicleRecords};

/// Parts a slot map covers.
pub const PARTS: usize = 256;

/// One slot's paint.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BuiltPaint {
    /// Its colour, finish, wear and the writer's words.
    pub choice: PaintChoice,
    /// The flag word (PAINT+48) as the writer makes it.
    pub flags: u32,
    /// The window tint (PAINT+96: the slot table's tint at the slot's
    /// index, for slots under 16; 0 none).
    pub window_tint: u32,
    /// The body colour the panel's picker sets for it instead of its
    /// palette colour: 1 the primary, 2 the secondary, 0 neither.
    pub follows: u8,
}

/// A vehicle's built slots and which part takes which.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltSlots {
    pub paints: Vec<BuiltPaint>,
    pub part_slot: [u8; PARTS],
    /// Whether the table knows the part's paint (`SlotTable::set`).
    pub set: [bool; PARTS],
}

impl VehicleRecords {
    /// These records with `built`'s paints after the uses' and the body
    /// maps sending the parts it set to them; a follower takes `primary`
    /// or `secondary` (linear) for its colour.
    pub fn with_built(mut self, built: &BuiltSlots, primary: [f32; 3], secondary: [f32; 3]) -> VehicleRecords {
        let first = PaintUse::ALL.len() as u32;
        for paint in &built.paints {
            let colour = match paint.follows {
                1 => primary,
                2 => secondary,
                _ => paint.choice.colour,
            };
            let choice = PaintChoice { colour, ..paint.choice };
            let mut record = PaintRecord::of(&choice);
            record.set(paint_offset::FLAGS, paint.flags);
            record.set(paint_offset::WINDOW_TINT, paint.window_tint & 0x00ff_ffff);
            self.paints.push(record);
            self.layers.push(LayerRecord::of(&choice));
        }
        for paint_use in PaintUse::ALL.into_iter().filter(|u| u.carries_cabin()) {
            let map = &mut self.slot_maps[paint_use as usize].0;
            for part in (0..PARTS).filter(|&p| built.set[p] && usize::from(built.part_slot[p]) < built.paints.len()) {
                map[part] = first + u32::from(built.part_slot[part]);
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::paint::{layer_offset, colour_bytes};

    #[test]
    fn built_parts_take_their_slots_paint() {
        let primary = PaintChoice { colour: [0.5; 3], ..PaintChoice::default() };
        let seat = BuiltPaint { choice: PaintChoice { colour: [0.2, 0.1, 0.05], ..PaintChoice::default() }, flags: 0x8790_4009, window_tint: 0, follows: 0 };
        let body = BuiltPaint { follows: 1, ..BuiltPaint::default() };
        let mut built = BuiltSlots { paints: vec![body, seat], part_slot: [0; PARTS], set: [false; PARTS] };
        built.part_slot[46] = 1;
        built.set[46] = true;
        built.set[59] = true;
        let records = VehicleRecords::new(&primary, &primary, 0.0, 0).with_built(&built, [0.9, 0.0, 0.0], [0.0; 3]);
        let first = PaintUse::ALL.len();
        assert_eq!(records.paints.len(), first + 2);
        let map = &records.slot_maps[PaintUse::Primary as usize].0;
        assert_eq!(map[46], (first + 1) as u32);
        assert_eq!(map[59], first as u32);
        assert_eq!(map[60], PaintUse::Primary as u32, "an unset part keeps its use");
        assert_eq!(map[47], PaintUse::CabinTextile as u32, "an unset cabin part keeps the stand-in");
        assert_eq!(records.slot_maps[PaintUse::Rim as usize].0[46], PaintUse::Rim as u32);
        assert_eq!(records.paints[first + 1].word(paint_offset::FLAGS), 0x8790_4009);
        assert_eq!(records.layers[first][0].word(layer_offset::OWN_COLOUR), colour_bytes([0.9, 0.0, 0.0]), "the body follows the primary picker");
    }
}

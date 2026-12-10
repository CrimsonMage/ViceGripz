//! A vehicle's paint inputs from its preset (`gpu::vehicle_records`):
//! the words the title's paint writer makes from the vehicle metadata's
//! records (`look::paint::writer`), found through the preset's resolved
//! records (`vehicle_colours`), and the windows' tint. Where a record is
//! not named or not read, the paint's finish stands in. The preset's
//! slot table (`vehicle_colours::slots`) gives each part its own paint
//! ([`built`]).

use std::sync::Arc;

use vg_content::look::paint::built::{BuiltPaint, BuiltSlots};
use vg_content::look::paint::writer::{self, material};
use vg_content::look::paint::{cabin, Finish, PaintChoice, Written, LIVE_PAINT_FLAGS};
use vg_content::vehicle_colours::{self, slots, Database, Palette, Preset, PresetColours};

use super::super::super::gpu::vehicle_records::PaintInputs;

/// The wear-B variant a slot takes: the per-vehicle slot table's byte
/// (feed 76 §10.2) is built at run time from the vehicle's state, not
/// held in any record; variant 0 stands in (INFERRED).
const WEAR_B_VARIANT: u8 = 0;

/// `chosen` (the panel's and the self-test's finish and wear) with the
/// words of the preset `resolved` filled from `database`, unless the
/// finish is forced.
pub(crate) fn inputs(database: Option<&Database>, resolved: Option<&PresetColours>, built: Option<&Arc<BuiltSlots>>, chosen: PaintInputs) -> PaintInputs {
    let mut out = PaintInputs { written: [Written::default(); 2], window_tint: 0, built: None, ..chosen };
    let Some(colours) = resolved else {
        return out;
    };
    out.window_tint = colours.window_tint.as_ref().map_or(0, |t| t.colour);
    if chosen.finish_forced {
        return out;
    }
    out.built = built.cloned();
    if let Some(database) = database {
        for (k, written) in out.written.iter_mut().enumerate() {
            *written = slot_words(database, colours, k);
        }
    }
    out
}

/// The writer's words for body slot `slot` (0 primary, 1 secondary).
fn slot_words(database: &Database, colours: &PresetColours, slot: usize) -> Written {
    let paint = colours.paint[slot];
    let source = Source {
        palette: colours.body[slot].as_ref(),
        specular: colours.specular[slot],
        paint_type: paint.paint_type.or(paint.material_paint_type),
        material: paint.material,
        variant: WEAR_B_VARIANT,
    };
    words(database, &source)
}

/// What one paint's words are made from: its palette record, specular
/// colour word (sRGB), paint type and material names (`None` where none
/// is named: a missing paint type is the material's default) and its
/// wear-B variant.
struct Source<'a> {
    palette: Option<&'a Palette>,
    specular: Option<u32>,
    paint_type: Option<u32>,
    material: Option<u32>,
    variant: u8,
}

/// The paint type a paint takes: its own, else its material's default.
fn paint_type_of<'a>(database: &'a Database, source: &Source) -> Option<&'a Vec<u8>> {
    let material = source.material.and_then(|name| database.tables.materials.get(&name));
    let name = source.paint_type.or(material.map(|m| word(m, material::PAINT_TYPE)));
    name.and_then(|name| database.tables.paint_types.get(&name))
}

/// The writer's words for one paint.
fn words(database: &Database, source: &Source) -> Written {
    let tables = &database.tables;
    let mut written = Written::default();
    let material = source.material.and_then(|name| tables.materials.get(&name));
    let set = material.and_then(|m| m.get(material::WEAR_B_SET).copied()).unwrap_or(0);
    if let Some(palette) = source.palette {
        written.colours[0] = Some(writer::palette_base(&palette.raw));
        written.colours[1] = Some(writer::palette_wear_b(&palette.raw, set, source.variant));
    }
    written.specular = source.specular.map(|word| writer::linear_word(word) & 0x00ff_ffff);
    written.paint_type = paint_type_of(database, source).map(|raw| writer::paint_type_words(raw));
    let Some(material) = material else {
        return written;
    };
    written.colours[2] = database.palettes.get(&word(material, material::WEAR_A_PALETTE)).map(|p| writer::palette_base(&p.raw));
    let roughness = |at: usize| tables.roughness_sets.get(&word(material, at)).map(|raw| writer::roughness_words(raw));
    written.roughness = [roughness(material::BASE_ROUGHNESS), roughness(material::WEAR_A_ROUGHNESS)];
    let flakes = |at: usize| tables.flakes.get(&word(material, at));
    if let (Some(first), Some(second)) = (flakes(material::FLAKES_FIRST), flakes(material::FLAKES_SECOND)) {
        let row = |k: usize| {
            let [a, b, c] = writer::flake_words(first, k);
            let [d, e, f] = writer::flake_words(second, k);
            [a, b, c, d, e, f]
        };
        written.flakes = Some([row(0), row(1)]);
    }
    written
}

/// The paints `preset`'s slot table builds (`vehicle_colours::slots`),
/// each made by the writer from its records; `colours` the preset's
/// resolved body colours (the slots painted with them follow the
/// panel's pickers). Where the model has no colour data, the cabin's
/// parts stand in for its per-part dirt mask (feed 77 §9.4: bit 3 on
/// every interior paint; inferred).
pub(crate) fn built(database: &Database, preset: &Preset, colours: &PresetColours) -> BuiltSlots {
    let masked: [bool; slots::PARTS] = std::array::from_fn(|part| cabin::cabin_of(part as u8).is_some());
    let table = slots::build(database, preset, &masked);
    let named = |name: u32| (name != 0).then_some(name);
    let follows = |palette: u32| colours.body.iter().take(2).position(|b| b.as_ref().is_some_and(|b| b.name == palette && palette != 0)).map_or(0, |k| k as u8 + 1);
    let paints = table
        .slots
        .iter()
        .enumerate()
        .map(|(s, part)| {
            let palette = database.palettes.get(&part.palette);
            let source = Source {
                palette,
                specular: database.speculars.get(&part.specular).map(|c| c.colour),
                paint_type: named(part.paint_type),
                material: named(part.material),
                variant: table.variants[s],
            };
            let material = source.material.and_then(|name| database.tables.materials.get(&name));
            let flags = writer::paint_flags(LIVE_PAINT_FLAGS, paint_type_of(database, &source).map(Vec::as_slice), material.map(Vec::as_slice), part.dirt_masked);
            let colour = palette.map_or([0.5; 3], |p| vehicle_colours::linear_rgb(p.colour));
            let choice = PaintChoice { colour, finish: Finish::Default, wear: 0.0, written: words(database, &source) };
            BuiltPaint { choice, flags, window_tint: table.tints[s], follows: follows(part.palette) }
        })
        .collect();
    BuiltSlots { paints, part_slot: table.part_slot, set: table.set }
}

fn word(raw: &[u8], at: usize) -> u32 {
    raw.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The finish a self-test step names (`pfinish:<default|gloss|metallic>`)
/// forced over the preset's records, or `preset` (the records again).
pub(super) fn forced_finish(inputs: &mut PaintInputs, name: &str) {
    match Finish::named(name) {
        Some(finish) => {
            inputs.finishes = [finish; 2];
            inputs.finish_forced = true;
        }
        None => inputs.finish_forced = false,
    }
}

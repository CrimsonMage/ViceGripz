use super::*;
use crate::vehicle_colours::{Colour, Mod};

/// A database of one preset whose single mod holds `settings` and
/// `definitions`, named 1, 2, 3, ... in that order.
fn database(definitions: Vec<PartDefinition>, settings: Vec<Setting>, alternatives: &[(usize, Vec<(u32, u32, u16)>)]) -> (Database, Preset) {
    let mut db = Database::default();
    let mut names = Vec::new();
    for (k, definition) in definitions.into_iter().enumerate() {
        let name = 100 + k as u32;
        db.parts.insert(name, PartDefinition { name, ..definition });
        names.push(name);
    }
    for (k, setting) in settings.into_iter().enumerate() {
        let name = 200 + k as u32;
        let alternatives = alternatives.iter().find(|a| a.0 == k).map(|a| a.1.clone()).unwrap_or_default();
        db.settings.insert(name, SettingRecord { name, setting, alternatives, raw: Vec::new() });
        names.push(name);
    }
    db.mods.insert(1, Mod { name: 1, slot: 0, settings: names, raw: Vec::new() });
    let preset = Preset { name: 9, label: 0, model: 0, mods: vec![1], swatch: 0, spec: 0, raw: Vec::new() };
    (db, preset)
}

fn definition(key: u32, priority: i8, parts: &[u8]) -> PartDefinition {
    PartDefinition { name: 0, key, priority, parts: parts.to_vec() }
}

fn rule(group: u32, part: u32, priority: i32, channels: u8) -> Setting {
    Setting::Rule { group, part, priority, channels }
}

const ALL: u8 = 63;

#[test]
fn the_variant_order_is_the_titles_generator() {
    // The lab port's values (feed 78 §11.6).
    assert_eq!(variant_order(0), [1, 0, 2]);
    assert_eq!(variant_order(0x2c14), [1, 2, 0]);
    assert_eq!(variant_order(0x4eea), [2, 0, 1]);
    assert_eq!(variant_order(12345), [2, 1, 0]);
}

#[test]
fn a_rule_paints_the_parts_of_its_part_key() {
    let (db, preset) = database(
        vec![definition(0xb0d1, 5, &[59, 61]), definition(0xc0b1, 5, &[46, 47])],
        vec![
            rule(0x7ed7, 0xb0d1, 0, ALL),
            rule(0x30e7, 0xc0b1, 0, ALL),
            Setting::Colour { group: 0x7ed7, albedo: 0xaaaa, second: 0, index: 0 },
            Setting::Colour { group: 0x30e7, albedo: 0xbbbb, second: 0, index: 0 },
            Setting::Finish { group: 0x7ed7, paint_type: 0x9105, config: 0, index: 0 },
        ],
        &[],
    );
    let table = build(&db, &preset, &[false; PARTS]);
    let paint = |part: usize| table.slots[usize::from(table.part_slot[part])];
    assert_eq!(paint(59).palette, 0xaaaa);
    assert_eq!(paint(61), paint(59), "equal paints share a slot");
    assert_eq!(paint(59).paint_type, 0x9105);
    assert_eq!(paint(46).palette, 0xbbbb);
    assert_eq!(paint(46).paint_type, 0, "no finish reached the seat: the material's default");
    assert!(table.set[59] && table.set[46] && !table.set[0]);
    assert_eq!(table.slots.len(), 3, "the unset parts, the body, the seats");
    assert_eq!(table.part_slot[0], 0);
}

#[test]
fn priority_goes_to_the_part_definition_then_the_rule_then_the_later() {
    let (db, preset) = database(
        vec![definition(1, 3, &[10]), definition(2, 2, &[10, 11]), definition(3, 3, &[11])],
        vec![
            rule(0xa, 1, 0, channel::PALETTE),
            rule(0xb, 2, 9, channel::PALETTE),
            rule(0xc, 3, 0, channel::PALETTE),
            Setting::Colour { group: 0xa, albedo: 0xa1, second: 0, index: 0 },
            Setting::Colour { group: 0xb, albedo: 0xb1, second: 0, index: 0 },
            Setting::Colour { group: 0xc, albedo: 0xc1, second: 0, index: 0 },
            Setting::Colour { group: 0xc, albedo: 0xc2, second: 0, index: 0 },
        ],
        &[],
    );
    let table = build(&db, &preset, &[false; PARTS]);
    let palette = |part: usize| table.slots[usize::from(table.part_slot[part])].palette;
    // Part 10: definition priority 3 beats 2 though the later RULE's is 9.
    assert_eq!(palette(10), 0xa1);
    // Part 11: the two of priority 3 tie: the later setting.
    assert_eq!(palette(11), 0xc2);
}

#[test]
fn an_assign_class_picks_a_colour_alternative() {
    let (db, preset) = database(
        vec![definition(1, 1, &[46]), definition(2, 1, &[41])],
        vec![
            rule(0x30, 1, 0, ALL),
            rule(0x30, 2, 0, channel::PALETTE),
            Setting::Assign { group: 0x30, material: 0xb4a1, second: 0, paint_type: 0, specular: 0, class: 0x7320 },
            Setting::Colour { group: 0x30, albedo: 0xd059, second: 0, index: 0 },
        ],
        &[(3, vec![(0x7320, 0x6f7f, 0)])],
    );
    let table = build(&db, &preset, &[false; PARTS]);
    let paint = |part: usize| table.slots[usize::from(table.part_slot[part])];
    assert_eq!(paint(46).material, 0xb4a1);
    assert_eq!(paint(46).palette, 0x6f7f, "the textile class's alternative");
    assert_eq!(paint(41).palette, 0xd059, "no class: the base colour");
}

#[test]
fn wear_tint_and_the_compaction_quirk() {
    let tint = Colour { name: 0x35a9, colour: 0x0003_0303, let_through: 0, raw: Vec::new() };
    let (mut db, preset) = database(
        vec![definition(1, 0, &[2, 3]), definition(2, 0, &[40])],
        vec![
            rule(0x77, 1, 0, channel::TINT),
            rule(0x88, 2, 0, channel::WEAR | channel::MATERIAL),
            Setting::Tint { group: 0x77, tint: 0x35a9 },
            Setting::Assign { group: 0x88, material: 0xc2e5, second: 0, paint_type: 0, specular: 0, class: 0 },
            Setting::Wear { group: 0x88, level: 2, variants: 0b100 },
        ],
        &[],
    );
    db.tints.insert(0x35a9, tint);
    db.material_wears.insert(0xc2e5, [0x10, 0x11, 0x12, 0x13, 0x14, 0x14]);
    let mut masked = [false; PARTS];
    masked[40] = true;
    let table = build(&db, &preset, &masked);
    let slot = usize::from(table.part_slot[40]);
    assert_eq!(table.slots[slot].wear_level, 2);
    assert_eq!(table.slots[slot].wear_preset, 0x12, "the material's preset at its level");
    assert!(table.slots[slot].dirt_masked);
    // The tint and variant stay at their parts' indices: slot 0 (every
    // unset part, part 0's) reads part 0's tint, none.
    assert_eq!(table.tints[0], 0);
    assert_eq!(table.slots.len(), 2, "a tint is not a slot field: parts 2 and 3 share the unset slot");
    // Part 40's variant (2, the only one allowed) is at index 40, past the
    // slots: the writer never reads it.
    assert!(table.variants.iter().all(|&v| v == DEFAULT_WEAR_VARIANT));
}

#[test]
fn unset_parts_take_the_models_defaults() {
    let (db, preset) = database(vec![definition(1, 0, &[5])], vec![rule(0xa, 1, 0, channel::PALETTE), Setting::Colour { group: 0xa, albedo: 0xa1, second: 0, index: 0 }], &[]);
    let mut defaults = Defaults::none(&[false; PARTS]);
    defaults.palettes[5] = 0xd5;
    defaults.palettes[6] = 0xd6;
    defaults.materials[6] = 0xe6;
    defaults.dirt_masked[6] = true;
    defaults.found = true;
    let table = build_from(&db, &preset, &defaults);
    let paint = |part: usize| table.slots[usize::from(table.part_slot[part])];
    assert_eq!(paint(5).palette, 0xa1, "a rule's colour over the default");
    assert_eq!((paint(6).palette, paint(6).material), (0xd6, 0xe6));
    assert!(paint(6).dirt_masked);
    assert!(table.set.iter().all(|&s| s), "with the model's defaults every part is known");
}

#[test]
fn a_colour_takes_its_stored_index_an_assign_its_name() {
    let (mut db, preset) = database(
        vec![definition(1, 0, &[5]), definition(2, 0, &[6])],
        vec![
            rule(0xa, 1, 0, channel::PALETTE),
            rule(0xb, 2, 0, channel::PALETTE | channel::MATERIAL),
            // Stale: names 0xa1 but stores index 2 (0xc3's place).
            Setting::Colour { group: 0xa, albedo: 0xa1, second: 0, index: 2 },
            Setting::Assign { group: 0xb, material: 0xe1, second: 0xb2, paint_type: 0, specular: 0, class: 0 },
        ],
        &[],
    );
    db.order.palettes = vec![0xa1, 0xb2, 0xc3];
    let table = build_from(&db, &preset, &Defaults::none(&[false; PARTS]));
    let paint = |part: usize| table.slots[usize::from(table.part_slot[part])];
    assert_eq!(paint(5).palette, 0xc3, "the COLOUR's stored index wins");
    assert_eq!(paint(6).palette, 0xb2, "the ASSIGN's name wins");
}

#[test]
fn a_material_names_its_wear_record() {
    let (mut db, preset) = database(vec![definition(1, 0, &[7])], vec![rule(0xa, 1, 0, channel::MATERIAL), Setting::Assign { group: 0xa, material: 0xe1, second: 0, paint_type: 0, specular: 0, class: 0 }], &[]);
    let mut raw = vec![0u8; 72];
    raw[MATERIAL_WEAR_RECORD..MATERIAL_WEAR_RECORD + 4].copy_from_slice(&0x77u32.to_le_bytes());
    db.tables.materials.insert(0xe1, raw);
    db.material_wears.insert(0x77, [0x10, 0x11, 0x12, 0x13, 0x14, 0x15]);
    let table = build_from(&db, &preset, &Defaults::none(&[false; PARTS]));
    assert_eq!(table.slots[usize::from(table.part_slot[7])].wear_preset, 0x11, "record 0x77 at the default level");
}

#[test]
fn a_wear_record_names_a_material_for_its_level() {
    let (mut db, preset) = database(vec![definition(1, 0, &[7])], vec![rule(0xa, 1, 0, channel::MATERIAL), Setting::Assign { group: 0xa, material: 0xe1, second: 0, paint_type: 0, specular: 0, class: 0 }], &[]);
    db.wear_materials.insert(0xe1, [0, 0xe2, 0x99, 0, 0, 0]);
    db.tables.materials.insert(0xe2, Vec::new());
    let table = build_from(&db, &preset, &Defaults::none(&[false; PARTS]));
    let material = table.slots[usize::from(table.part_slot[7])].material;
    assert_eq!(material, if WEAR_MATERIALS { 0xe2 } else { 0xe1 }, "level 1's material, where taken");
}

#[test]
#[ignore = "needs a dump (VG_DUMP) and the native reader's workspace (VG_RPF9_WORKSPACE)"]
fn the_dumps_deviant_builds_its_interior_slots() {
    let dump = std::path::PathBuf::from(std::env::var_os("VG_DUMP").expect("VG_DUMP"));
    let workspace = crate::sealed::workspace().expect("VG_RPF9_WORKSPACE");
    let cache = tempfile::tempdir().unwrap();
    let db = crate::vehicle_colours::find_native(cache.path(), &workspace, &dump.join("packs.rpf")).expect("found");
    eprintln!(
        "{} part definitions, {} material wear records, {} specs, {} model colour records; tables of {} palettes, {} speculars, {} paint types",
        db.parts.len(),
        db.material_wears.len(),
        db.specs.len(),
        db.model_colours.len(),
        db.order.palettes.len(),
        db.order.speculars.len(),
        db.order.paint_types.len()
    );
    // The feed's worked presets (feed 79 §13.8): stanier's first builds
    // 124 slots, deviant's base spec preset 122.
    let stanier = 0xa1ef_d553;
    let deviant = crate::vehicle_colours::key("deviant_base_spec_preset0");
    for (model, name, slots) in [("stanier", stanier, 124), ("deviant", deviant, 122)] {
        let preset = db.presets.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("{model}'s preset"));
        let defaults = Defaults::for_preset(&db, preset, &[false; PARTS]);
        assert!(defaults.found, "{model}'s colour data");
        let colours = &db.model_colours[&db.specs[&preset.spec]];
        let alternatives = colours.alternative_material.iter().filter(|&&a| a).count();
        let table = build_from(&db, preset, &defaults);
        eprintln!("{model}: {} slots; {alternatives} parts on the alternative material; slot 0 {:x?}", table.slots.len(), table.slots[0]);
        assert_eq!(table.slots.len(), slots, "{model}'s slots");
    }
}

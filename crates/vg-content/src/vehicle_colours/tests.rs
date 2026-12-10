//! The colours' reader on a made-up image, and one on a dump.

use super::*;
use crate::schema::hash;

/// A made-up member: (name, offset, type, element member, struct).
type M = (u32, u32, u8, u16, u32);

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

fn reference(block: u64, offset: u64) -> u64 {
    block | offset << 20
}

/// A list at `at` of `count` hashes in block `block`.
fn list(bytes: &mut [u8], at: usize, block: u64, count: u32) {
    put(bytes, at, &count.to_le_bytes());
    put(bytes, at + 8, &reference(block, 0).to_le_bytes());
}

fn hashes(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// An inline string of up to 15 bytes.
fn inline(text: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[..text.len()].copy_from_slice(text.as_bytes());
    out[15] = 0x80 | text.len() as u8;
    out
}

const MODEL: &str = "stanier";
const PRIMARY_SLOT: u32 = 0x51;
const TINT_SLOT: u32 = 0x52;
const BLUE: u32 = 0xff9d_6f00;

/// One preset of `stanier` choosing a body colour mod (a COLOUR setting
/// naming a blue palette colour, and a RULE) and a window tint mod; the
/// primary slot's label is held by reference, the tint's in place.
fn image() -> Vec<u8> {
    let h = |name: u32, offset: u32, kind: u8| (name, offset, kind, 0u16, 0u32);
    let structs: Vec<(u32, u32, Vec<M>)> = vec![
        (record::SLOT, 48, vec![h(member::NAME, 8, 0x4a), h(member::STRING, 0x10, 0x44), h(member::GROUP, 0x28, 0x4a)]),
        (record::PRESET, 144, vec![h(member::NAME, 8, 0x4a), h(member::HANDLING, 0x14, 0x4a), h(0x100, 0, 0x4a), (member::PRESET_MODS, 0x20, 0x5c, 2, 0), h(member::COLOUR, 0x68, 0x15)]),
        (record::MOD, 72, vec![h(member::NAME, 8, 0x4a), h(member::SLOT, 0xc, 0x4a), h(0x100, 0, 0x4a), (member::MOD_SETTINGS, 0x30, 0x5c, 2, 0)]),
        (record::COLOUR, 56, vec![h(member::NAME, 8, 0x4a), h(member::GROUP, 0x10, 0x4a), h(member::ALBEDO, 0x14, 0x4a)]),
        (record::RULE, 40, vec![h(member::NAME, 8, 0x4a), h(member::RULE_GROUP, 0x10, 0x4a), h(member::RULE_PART, 0x14, 0x4a), h(member::PRIORITY, 0x18, 0x14), h(member::RULE_CHANNELS, 0x22, 0x11)]),
        (record::TINT, 24, vec![h(member::NAME, 8, 0x4a), h(member::TINT, 0x10, 0x4a), h(member::GROUP, 0x14, 0x4a)]),
        (record::PALETTE, 88, vec![h(member::NAME, 8, 0x4a), h(member::COLOUR, 0x14, 0x15), h(member::BASE_ROW, 0xc, 0x14), h(member::BASE_LAYER, 0x10, 0x10), h(member::WEAR_B_ROW_0, 0x20, 0x14), h(member::WEAR_B_LAYER_0, 0x2c, 0x10), h(member::WEAR_B_ROW_1, 0x30, 0x14), h(member::WEAR_B_LAYER_1, 0x3c, 0x10)]),
        (record::TINT_COLOUR, 24, vec![h(member::NAME, 8, 0x4a), h(member::COLOR, 0xc, 0x15), h(member::LET_THROUGH, 0x10, 0x15)]),
    ];
    // Blocks, numbered from 1: 1 slots, 2 the primary label, 3 preset,
    // 4 its mods, 5 mods, 6 the body mod's settings, 7 the tint mod's,
    // 8 colour, 9 rule, 10 tint, 11 palette, 12 tint colour.
    let label = b"Primary Body Colour";
    let mut slots = vec![0u8; 96];
    put(&mut slots, 8, &PRIMARY_SLOT.to_le_bytes());
    put(&mut slots, 0x10, &reference(2, 0).to_le_bytes());
    put(&mut slots, 0x18, &(label.len() as u16).to_le_bytes());
    put(&mut slots, 48 + 8, &TINT_SLOT.to_le_bytes());
    put(&mut slots, 48 + 0x10, &inline("TINT 1 COLOR"));
    let mut preset = vec![0u8; 144];
    put(&mut preset, 8, &0xa1ef_d553_u32.to_le_bytes());
    put(&mut preset, 0x14, &key(MODEL).to_le_bytes());
    list(&mut preset, 0x20, 4, 2);
    put(&mut preset, 0x68, &0xff31_1f12_u32.to_le_bytes());
    let mut mods = vec![0u8; 144];
    for (k, (name, slot, block, count)) in [(0xf2fc_u32, PRIMARY_SLOT, 6u64, 2u32), (0xd5cb, TINT_SLOT, 7, 1)].iter().enumerate() {
        put(&mut mods, 72 * k + 8, &name.to_le_bytes());
        put(&mut mods, 72 * k + 0xc, &slot.to_le_bytes());
        list(&mut mods, 72 * k + 0x30, *block, *count);
    }
    let mut colour = vec![0u8; 56];
    put(&mut colour, 8, &0xc01_u32.to_le_bytes());
    put(&mut colour, 0x10, &0x7ed7_u32.to_le_bytes());
    put(&mut colour, 0x14, &0x3304_u32.to_le_bytes());
    let mut rule = vec![0u8; 40];
    put(&mut rule, 8, &0x2u32.to_le_bytes());
    put(&mut rule, 0x10, &0x7ed7_u32.to_le_bytes());
    put(&mut rule, 0x14, &hash("bodyshell").to_le_bytes());
    put(&mut rule, 0x18, &1i32.to_le_bytes());
    rule[0x22] = 63;
    let mut tint = vec![0u8; 24];
    put(&mut tint, 8, &0xef5e_u32.to_le_bytes());
    put(&mut tint, 0x10, &0x7876_u32.to_le_bytes());
    let mut palette = vec![0u8; 88];
    put(&mut palette, 8, &0x3304_u32.to_le_bytes());
    put(&mut palette, 0x14, &BLUE.to_le_bytes());
    put(&mut palette, 0x0c, &57i32.to_le_bytes());
    palette[0x10] = 3;
    put(&mut palette, 0x20, &56i32.to_le_bytes());
    palette[0x2c] = 1;
    put(&mut palette, 0x30, &52i32.to_le_bytes());
    palette[0x3c] = 2;
    let mut tint_colour = vec![0u8; 24];
    put(&mut tint_colour, 8, &0x7876_u32.to_le_bytes());
    put(&mut tint_colour, 0x10, &0x00ff_ffff_u32.to_le_bytes());
    let blocks = vec![
        (record::SLOT, slots),
        (0x100, label.to_vec()),
        (record::PRESET, preset),
        (0x100, hashes(&[0xf2fc, 0xd5cb])),
        (record::MOD, mods),
        (0x100, hashes(&[0xc01, 0x2])),
        (0x100, hashes(&[0xef5e])),
        (record::COLOUR, colour),
        (record::RULE, rule),
        (record::TINT, tint),
        (record::PALETTE, palette),
        (record::TINT_COLOUR, tint_colour),
    ];
    schema::synthetic_directory_of(&structs, &blocks)
}

#[test]
fn records_are_read_by_their_structs_and_members() {
    let mut db = Database::default();
    db.add_image(&image());
    assert_eq!((db.images, db.presets.len(), db.mods.len(), db.settings.len()), (1, 1, 2, 3));
    assert_eq!(db.slots[&PRIMARY_SLOT].label, "Primary Body Colour");
    assert_eq!(db.slots[&TINT_SLOT].label, "TINT 1 COLOR");
    let palette = &db.palettes[&0x3304];
    assert_eq!((palette.colour, palette.base_row, palette.base_layer), (BLUE, 57, 3));
    assert_eq!((palette.wear_b_rows, palette.wear_b_layers), ([56, 52], [1, 2]));
    assert_eq!(db.presets[0].mods, [0xf2fc, 0xd5cb]);
    // A second read of the same records keeps the first.
    db.add_image(&image());
    assert_eq!(db.presets.len(), 1);
}

#[test]
fn a_preset_resolves_to_its_body_colour_tint_and_rules() {
    let mut db = Database::default();
    db.add_image(&image());
    let presets = db.presets_for(key("STANIER"));
    assert_eq!(presets.len(), 1);
    let colours = db.resolve(presets[0]);
    assert_eq!(colours.body[0].as_ref().map(|p| p.colour), Some(BLUE));
    assert!(colours.body[1].is_none());
    assert_eq!(colours.window_tint.as_ref().map(|t| t.let_through), Some(0x00ff_ffff));
    assert_eq!(colours.rules, [Setting::Rule { group: 0x7ed7, part: hash("bodyshell"), priority: 1, channels: 63 }]);
}

#[test]
fn colour_words_are_srgb_bytes_from_the_lowest() {
    assert_eq!(rgba(BLUE), [0x00, 0x6f, 0x9d, 0xff]);
    let [r, g, b] = linear_rgb(BLUE);
    assert_eq!(r, 0.0);
    assert!((g - 0.159).abs() < 1e-3 && (b - 0.337).abs() < 1e-3);
    assert_eq!(linear(255), 1.0);
}

/// The dump's database: `VG_DUMP` the dump's folder, `VG_RPF9_WORKSPACE`
/// the native reader's workspace.
#[test]
#[ignore = "needs a dump (VG_DUMP) and the native reader's workspace (VG_RPF9_WORKSPACE)"]
fn the_dumps_presets_resolve_to_palette_colours() {
    let dump = std::path::PathBuf::from(std::env::var_os("VG_DUMP").expect("VG_DUMP"));
    let workspace = crate::sealed::workspace().expect("VG_RPF9_WORKSPACE");
    let cache = tempfile::tempdir().unwrap();
    let started = std::time::Instant::now();
    let db = find_native(cache.path(), &workspace, &dump.join("packs.rpf")).expect("found");
    eprintln!("{} images, {} presets, {} mods, {} settings, {} palette colours, {} tints in {:.2} s", db.images, db.presets.len(), db.mods.len(), db.settings.len(), db.palettes.len(), db.tints.len(), started.elapsed().as_secs_f64());
    assert!(db.palettes.len() > 1000 && db.presets.len() > 1000);
    let stanier = db.presets_for(key("stanier"));
    assert!(!stanier.is_empty());
    let colours = db.resolve(stanier[0]);
    assert!(colours.body[0].is_some(), "the first preset paints its primary colour");
    let resolved = db.presets.iter().filter(|p| db.resolve(p).body[0].is_some()).count();
    eprintln!("{resolved} of {} presets resolve a primary body colour", db.presets.len());
    let t = &db.tables;
    eprintln!("raw tables: {} paint types, {} materials, {} roughness sets, {} flakes, {} wear presets", t.paint_types.len(), t.materials.len(), t.roughness_sets.len(), t.flakes.len(), t.wear_presets.len());
    assert!(t.paint_types.len() > 100 && t.materials.len() > 700, "the paint tables are read");
    // Feed 76: base rows run -1 (own colour) to 333.
    assert!(db.palettes.values().all(|p| (-1..=333).contains(&p.base_row)), "base rows in the palette's range");
    let with_row = db.palettes.values().filter(|p| p.base_row >= 0).count();
    let painted = db.presets.iter().map(|p| db.resolve(p)).filter(|c| c.paint[0].paint_type.is_some() || c.paint[0].material.is_some()).count();
    eprintln!("{with_row} palette colours name a base row; {painted} presets name a primary paint type or material");
}

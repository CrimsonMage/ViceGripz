use super::*;

#[test]
fn a_slot_map_finds_its_paint_as_the_programs_do() {
    let mut map = SlotMap::uniform(2, 10);
    assert_eq!(map.paint(0.0), 12);
    map.0[255] = 300;
    assert_eq!(map.paint(1.0), 10, "a slot of 256 or more is slot 0");
    map.0[128] = 5;
    assert_eq!(map.paint(128.0 / 255.0), 15);
}

#[test]
fn a_base_layer_holds_its_colour_linear_and_its_finish() {
    let written = Written { colours: [Some([0, 56]), None, None], ..Written::default() };
    let choice = PaintChoice { colour: [1.0, 0.0, 0.5], finish: Finish::Metallic, written, ..PaintChoice::default() };
    let [base, layer_b, layer_a] = LayerRecord::of(&choice);
    assert_eq!(base.word(layer_offset::OWN_COLOUR), 0xff80_00ff);
    assert_eq!(base.word(layer_offset::PALETTE), 56);
    assert_eq!(base.word(layer_offset::COAT) & 0xff, 0xff, "a metallic paint is coated");
    assert_eq!(base.word(layer_offset::FLAKES) & 0xff, 0xff, "with flakes of density 1");
    assert_eq!(base.word(layer_offset::ABSORPTION), LIVE_ABSORPTION[0]);
    assert_eq!(layer_b.word(layer_offset::OWN_COLOUR), LIVE_LAYER_B.0);
    assert_eq!(layer_a.word(layer_offset::ABSORPTION), LIVE_ABSORPTION[2]);
    let plain = LayerRecord::of(&PaintChoice::default())[BASE_LAYER];
    assert_eq!((plain.word(layer_offset::METAL_ROUGHNESS), plain.word(layer_offset::COAT) & 0xff), (DEFAULT_METAL_ROUGHNESS, 0));
}

#[test]
fn wear_raises_layer_a_scale_toward_full() {
    let clean = PaintRecord::of(&PaintChoice::default());
    let worn = PaintRecord::of(&PaintChoice { wear: 1.0, ..PaintChoice::default() });
    assert_eq!(clean.word(paint_offset::LAYER_A_SCALE), 0, "no wear: the stand-in");
    assert_eq!(worn.word(paint_offset::LAYER_A_SCALE), 0x00ff_ffff);
    assert_eq!(clean.word(paint_offset::FLAGS) & paint_flag::LAYER_A, paint_flag::LAYER_A);
}

#[test]
fn the_buffer_lays_its_parts_where_its_header_says() {
    let primary = PaintChoice { colour: [0.5; 3], ..PaintChoice::default() };
    let records = VehicleRecords::new(&primary, &primary, 0.3, 0);
    let words = records.words();
    let (maps, paints, layers, count) = (words[0] as usize, words[1] as usize, words[2] as usize, words[3] as usize);
    assert_eq!(count, PaintUse::ALL.len());
    assert_eq!(maps, HEADER_WORDS + VEHICLE_BYTES / 4);
    assert_eq!(paints, maps + count * SLOT_MAP_WORDS);
    assert_eq!(layers, paints + count * PAINT_BYTES / 4);
    assert_eq!(words.len(), layers + count * LAYERS_A_PAINT * LAYER_BYTES / 4);
    // The trim's slot map gives every alpha its slot.
    let trim_map = maps + PaintUse::Trim as usize * SLOT_MAP_WORDS;
    assert_eq!(words[trim_map + 77], PaintUse::Trim as u32);
    // The body's maps send a seat's part to the cabin's textile, the
    // rim's does not.
    let primary_map = maps + PaintUse::Primary as usize * SLOT_MAP_WORDS;
    assert_eq!(words[primary_map + 47], PaintUse::CabinTextile as u32);
    assert_eq!(words[primary_map + 186], PaintUse::CabinTrim as u32);
    assert_eq!(words[primary_map + 61], PaintUse::Primary as u32);
    let rim_map = maps + PaintUse::Rim as usize * SLOT_MAP_WORDS;
    assert_eq!(words[rim_map + 47], PaintUse::Rim as u32);
    // The vehicle record's dirt amount.
    let dirt = f32::from_bits(words[HEADER_WORDS + vehicle_offset::DIRT_AMOUNT / 4]);
    assert!((dirt - 0.3).abs() < 1e-6);
    // The windows' record holds the clear stand-in tint.
    assert_eq!(records.paints[PaintUse::Glass as usize].word(paint_offset::WINDOW_TINT), CLEAR_WINDOW_TINT);
    assert_eq!(VehicleRecords::new(&primary, &primary, 0.0, 0xff4a_4a4a).paints[PaintUse::Glass as usize].word(paint_offset::WINDOW_TINT), 0x004a_4a4a);
    // The primary base layer's own colour.
    assert_eq!(words[layers + layer_offset::OWN_COLOUR / 4], colour_bytes([0.5; 3]));
}

#[test]
fn finishes_go_by_name() {
    assert_eq!(Finish::named("gloss"), Some(Finish::Gloss));
    assert_eq!(Finish::named("chrome"), None);
    assert_eq!(Finish::Metallic.name(), "metallic");
}

#[test]
fn the_writers_words_replace_the_stand_ins() {
    let written = Written {
        specular: Some(0xff11_2233),
        paint_type: Some(([1, 2, 3], [4, 5, 6, 7])),
        roughness: [Some([8, 9]), Some([10, 11])],
        flakes: Some([[12; 6], [13; 6]]),
        ..Written::default()
    };
    let layers = LayerRecord::of(&PaintChoice { written, ..PaintChoice::default() });
    assert_eq!(layers.map(|l| l.word(layer_offset::ADDED_TINT)), [0x0011_2233; 3]);
    assert_eq!(layers.map(|l| l.word(layer_offset::ABSORPTION)), [1, 2, 3]);
    assert_eq!(layers.map(|l| l.word(layer_offset::LOBE)), [7; 3]);
    assert_eq!(layers.map(|l| l.word(layer_offset::METAL_ROUGHNESS)), [8, writer::WEAR_B_METAL_ROUGHNESS, 10]);
    assert_eq!(layers.map(|l| l.word(layer_offset::FLAKE_RECORDS + 20)), [12, 12, 13]);
}

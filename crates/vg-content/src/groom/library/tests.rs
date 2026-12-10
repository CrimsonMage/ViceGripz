//! The library's readers and bakes on synthetic databases and a
//! synthetic hair pack's metadata, and (ignored) on a real dump.

use super::*;
use vg_game::pso::hash;
use vg_game::rbf::Value;

/// A straight curve from (0, 0) to (1, 1): its control points evenly
/// spaced on the line, so it reads `t` at `t`.
fn straight() -> Curve {
    Curve { points: std::array::from_fn(|k| [k as f32 / 9.0, k as f32 / 9.0]) }
}

fn element(name: &str, values: Vec<(&str, Value)>, children: Vec<Element>) -> Element {
    Element { name: name.into(), values: values.into_iter().map(|(n, v)| (n.into(), v)).collect(), children, data: Vec::new() }
}

/// An element whose data is `text` with its NUL (a `UniqueName`, a set's
/// member).
fn text(name: &str, text: &str) -> Element {
    Element { data: vec![[text.as_bytes(), b"\0"].concat()], ..element(name, Vec::new(), Vec::new()) }
}

fn curve(name: &str, curve: &Curve) -> Element {
    let data = curve.points.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
    Element { data: vec![data], ..element(name, vec![("content", Value::Text("vector2_array".into()))], Vec::new()) }
}

fn colour_item(name: &str, keys: [[f32; 3]; 4]) -> Element {
    let values = (0..4).map(|k| (["Color0", "Color1", "Color2", "Color3"][k], Value::Vector(keys[k]))).collect();
    element("Item", values, vec![text("UniqueName", name), curve("ColorBezierPoints", &straight())])
}

fn set_item(name: &str, list: &str, members: &[&str]) -> Element {
    element("Item", Vec::new(), vec![text("UniqueName", name), element(list, Vec::new(), members.iter().map(|m| text("Item", m)).collect())])
}

fn database(root: &str, list: &str, items: Vec<Element>) -> Element {
    element(root, Vec::new(), vec![element(list, Vec::new(), items)])
}

#[test]
fn a_straight_curve_reads_its_share_and_starts_flat_before_its_first_point() {
    let line = straight();
    for t in [0.0, 0.2, 0.5, 0.93, 1.0] {
        assert!((line.at(t) - t).abs() < 1e-5, "{t}: {}", line.at(t));
    }
    let mut late = line;
    late.points[0] = [0.3, 0.7];
    assert_eq!(late.at(0.1), 0.7, "before the first point's x: its y");
    assert_eq!(Curve::flat(0.4).at(0.6), 0.4);
}

#[test]
fn where_a_segments_x_turns_back_the_last_crossing_is_read() {
    // The first segment runs x out to about 0.56 and back to 0.2, y
    // rising from 0 to 1: x = 0.4 is crossed twice, the later higher.
    let mut curve = straight();
    curve.points[..4].copy_from_slice(&[[0.0, 0.0], [0.75, 0.33], [0.75, 0.66], [0.2, 1.0]]);
    let y = curve.at(0.4);
    assert!(y > 0.6, "the later crossing: {y}");
}

#[test]
fn a_colour_band_blends_its_keys_under_a_power_of_two_point_four() {
    let keys = [[0.0, 0.0, 0.0], [0.2, 0.4, 0.6], [0.8, 0.6, 0.4], [1.0, 1.0, 1.0]];
    let band = ColourBand::read(&colour_item("Brown_000", keys)).unwrap();
    let texels = band.bake();
    assert_eq!(texels[0], [0, 0, 0, 255]);
    assert_eq!(texels[15], [255, 255, 255, 255]);
    // t = 0.5: s = 1.5, halfway from the second key to the third.
    let expected = |c: usize| (((keys[1][c] as f64).powf(2.4) + (keys[2][c] as f64).powf(2.4)) / 2.0).powf(1.0 / 2.4);
    // Texel 5: t = 1/3, s = 1, the second key itself.
    assert_eq!(texels[5][..3], [51, 102, 153], "the second key");
    let mid = ColourBand { curve: Curve::flat(0.5), ..band }.bake();
    for c in 0..3 {
        assert_eq!(mid[3][c], (expected(c) * 255.0 + 0.5) as u8);
    }
}

#[test]
fn a_material_bakes_each_scale_by_its_curve_and_takes_one_where_absent() {
    let mut low = straight();
    low.points.iter_mut().for_each(|p| p[1] *= 0.5);
    let item = element(
        "Item",
        vec![("Thickness", Value::Float(0.001)), ("Roughness", Value::Float(0.8)), ("Translucency", Value::Integer(1))],
        vec![text("UniqueName", "Standard_Flat"), curve("RoughnessBezierPoints", &straight()), curve("ThicknessBezierPoints", &low)],
    );
    let material = Material::read(&item);
    assert_eq!((material.thickness, material.roughness, material.binormal_roughness, material.translucency), (0.001, 0.8, 1.0, 1.0));
    let texels = material.bake();
    assert_eq!(texels[15], [204, 255, 255, 128], "R 0.8 x 1; G and B absent curves read 1; A the thickness curve");
    assert_eq!(texels[0], [0, 255, 255, 0]);
    let band = material.band(7);
    assert_eq!((band.hash, band.width), (7, 0.001));
    assert!((band.widths()[15] - 0.001 * 128.0 / 255.0).abs() < 1e-9);
}

fn library() -> Library {
    let mut library = Library::default();
    let grey = [[0.5; 3]; 4];
    library.add(&database(COLOUR_DATABASE, "Colors", ["A", "B", "C", "D"].iter().map(|n| colour_item(n, grey)).collect()));
    library.add(&database(COLOUR_SET_DATABASE, "Presets", vec![set_item("Dark_Set", "Colors", &["A", "b", "C", "D"]), set_item("Short", "Colors", &["A"])]));
    let material = element("Item", vec![("Thickness", Value::Float(0.0002))], vec![text("UniqueName", "Flat")]);
    library.add(&database(MATERIAL_DATABASE, "Materials", vec![material]));
    library.add(&database(MATERIAL_SET_DATABASE, "Presets", vec![set_item("Flat_Set", "Materials", &["Flat"; 4]), set_item("Lost", "Materials", &["Flat", "Flat", "Gone", "Flat"])]));
    library.add(&database("rage__SomethingElse", "Items", vec![colour_item("E", grey)]));
    library
}

#[test]
fn the_cache_keeps_the_four_files_and_nothing_else_reads_as_them() {
    let files: Vec<Vec<u8>> = (0..4u8).map(|k| vec![k; usize::from(k) * 3]).collect();
    assert_eq!(unpack(&pack(&files)), Some(files.clone()));
    assert_eq!(unpack(&pack(&files[..3])), None, "three files");
    assert_eq!(unpack(b"VGHAIRLIBRARY1\n\x09\0\0\0ab"), None, "cut short");
    assert_eq!(unpack(b"other"), None);
}

#[test]
fn a_set_names_its_bands_by_their_lower_case_hash_and_fills_a_row() {
    let library = library();
    assert_eq!(library.colour_bands.len(), 4, "the other root is passed by");
    let row = library.colour_row(hash_lower("dark_set")).expect("names are matched in lower case");
    assert_eq!(row[1][0], [128, 128, 128, 255], "grey keys of 0.5 bake to 0.5 x 255");
    assert!(library.colour_row(hash_lower("Short")).is_none(), "a set of fewer than four names");
    let property = library.property_row(hash_lower("Flat_Set")).unwrap();
    assert_eq!((property[3].width, property[3].texels[8]), (0.0002, [255; 4]));
    assert!(library.property_row(hash_lower("Lost")).is_none(), "a band not in the library");
}

/// A hair pack's metadata: one record keyed `key` naming `property` and
/// `colour` as its sets.
fn style_payload(key: u64, property: u32, colour: u32) -> Vec<u8> {
    const RECORD: u32 = 0x20e0_f6ed;
    const PROPERTIES: u32 = 0x1234_5678;
    let reference = |block: u64, offset: u64| (offset << 20) | block;
    let mut root = [1u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
    root.extend(reference(2, 0).to_le_bytes());
    let mut groups = vec![0x80u8; 16];
    groups[0] = 0;
    let mut entry = key.to_le_bytes().to_vec();
    entry.extend(1u64.to_le_bytes());
    entry.extend(reference(3, 0).to_le_bytes());
    entry.extend([2u8, 0, 2, 0]);
    entry.resize(64, 0);
    groups.extend(entry);
    groups.resize(16 + 16 * 64, 0);
    let mut pairs = Vec::new();
    for (k, name) in [PROPERTY_SET_PROPERTY, COLOUR_SET_PROPERTY].iter().enumerate() {
        pairs.extend(name.to_le_bytes());
        pairs.extend([0u8; 4]);
        pairs.extend([1u32, 1].iter().flat_map(|w| w.to_le_bytes()));
        pairs.extend(reference(4, 4 * k as u64).to_le_bytes());
    }
    let mut values = [property, colour].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
    values.resize(16, 0);
    let blocks = [(STYLE_ROOT, root), (0x101, groups), (0x102, pairs), (0x4a, values)];
    let structs: [(u32, u32, Vec<(u32, u32, u8, u32)>); 3] = [
        (STYLE_ROOT, 16, vec![(0x100, 0, kind::U64, 0), (0x100, 0, kind::STRUCT, RECORD), (STYLE_MAP, 0, kind::HASH_MAP, 1 << 16)]),
        (0x100, 64, vec![(hash("Key"), 0, kind::U64, 0), (hash("Item"), 8, kind::STRUCT, RECORD)]),
        (RECORD, 56, vec![(PROPERTIES, 0, kind::SMALL_MAP, 0)]),
    ];
    crate::pso::synthetic_of(&structs, &blocks)
}

#[test]
fn a_hair_packs_metadata_names_each_styles_property_and_colour_sets() {
    let key = crate::wardrobe::asset_key("hair_fr1_000_long");
    let mut sets = StyleSets::default();
    sets.add(&style_payload(key, hash_lower("Flat_Set"), hash_lower("Dark_Set")));
    let style = sets.of("Hair_FR1_000_long");
    assert_eq!(sets.of("hair_fr1_000_long.#dr"), style, "the drawable's ending left out");
    assert_eq!(style, StyleSet { property: Some(hash_lower("Flat_Set")), colour: Some(hash_lower("Dark_Set")) });
    assert_eq!(sets.of("another"), StyleSet::default());
    let library = library();
    let rows = StyleRows::of(&library, style, None);
    assert!(rows.colour.is_some() && rows.property.is_some());
    let worn = StyleRows::of(&library, style, Some(hash_lower("Short")));
    assert!(worn.colour.is_none(), "the worn colour set, not the default");
}

/// On a real dump (`VG_DUMP`, `packs.rpf` scanned into the default
/// cache; the databases read through the native table once,
/// `VG_RPF9_WORKSPACE`): the library reads every band and set of the four databases,
/// and the protagonist's hair style resolves to both rows. With
/// `VG_HAIR_MAPS` (the evaluator's local file of live objects, never
/// committed or read by the viewer) the rebuilt texels are compared with
/// the live ones: the protagonist's colour row exactly, property within
/// 1, and how many of all bands rebuild within 1 is printed.
#[test]
#[ignore]
fn the_library_and_the_styles_sets_read_on_a_dump() {
    dump::check();
}

mod dump;

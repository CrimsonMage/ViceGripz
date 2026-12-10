//! The looks worked out from synthetic materials and meshes.

use super::*;

fn quad(size: f32, uv: f32) -> Mesh {
    let mut mesh = Mesh::plain(
        vec![[0.0, 0.0, 0.0], [size, 0.0, 0.0], [0.0, size, 0.0], [size, size, 0.0]],
        vec![[0, 1, 2], [2, 1, 3]],
    );
    mesh.uvs = vec![[0.0, 0.0], [uv, 0.0], [0.0, uv], [uv, uv]];
    mesh
}

#[test]
fn a_colour_or_specular_map_in_no_file_is_the_titles_default() {
    let library = Library::of(Vec::new());
    let named = |parameter: &str| TextureRef { parameter: hash(parameter), id: 0x1234, name_hash: None };
    let material = Material { textures: vec![named("diffusetex"), named("speculartex"), named("bumptex")], ..Material::default() };
    let drawn = look(&material, &quad(1.0, 1.0), &library, None, None);
    assert_eq!(drawn.colour, Some(TitleDefault::White.key()));
    assert_eq!(drawn.specular, Some(TitleDefault::Specular.key()));
    // A missing normal map is drawn as the title's flat one already.
    assert_eq!(drawn.normal, None);
    // Naming none leaves it untextured.
    assert_eq!(look(&Material::default(), &quad(1.0, 1.0), &library, None, None).colour, None);
    assert_eq!(library.decode(TitleDefault::Specular.key(), 64).map(|i| i.rgba).ok(), Some(vec![0, 243, 126, 255]));
    assert!(library.info(TitleDefault::White.key()).is_some_and(|i| is_srgb(i.format)));
}

#[test]
fn a_blending_decal_reads_its_colour_opacity_after_its_blend_mode() {
    use crate::model::Value;
    let value = |parameter: u32, offset: u16, v: f32| Value { parameter, offset, count: 1, value: [v, 0.0, 0.0, 0.0] };
    let material = Material {
        values: vec![value(hash("decalblendmode"), 0xb0, 2.0), value(7, 0xb8, 0.0), value(8, 0xbc, 1.0), value(9, 0xc8, 2.5)],
        ..Material::default()
    };
    let values = Values::of(&material);
    assert_eq!((values.decal_scale, values.decal_power), (0, 2500));
    // A decal without the blend's values, and any other material.
    assert_eq!(decal_opacity(&Material::default()), [1.0, 1.0]);
    assert_eq!(Values::of(&Material::default()).more(), [1.0, 1.0, 1.0, 0.0]);
    // The normal's and the roughness's opacities, where all four are stated.
    assert_eq!(decal_targets(&material), None);
    let mut full = material.clone();
    full.values.extend([value(10, 0xc0, 0.5), value(11, 0xcc, 3.0), value(12, 0xd0, 4.0)]);
    assert_eq!(decal_targets(&full).map(|t| t.map(f32::from_bits)), Some([1.0, 3.0, 0.5, 4.0]));
}

#[test]
fn a_two_layer_material_reads_its_tints_and_which_colour_each_takes() {
    use crate::model::Value;
    let value = |parameter: u32, offset: u16, v: f32| Value { parameter, offset, count: 1, value: [v, 0.0, 0.0, 0.0] };
    let material = Material {
        values: vec![value(hash("lyr0tint"), 0x10, 0.0), value(7, 0x34, 1.0), value(hash("lyr1tint"), 0x44, 1.0), value(8, 0x6c, 2.0)],
        ..Material::default()
    };
    assert_eq!(layer_tints(&material).map(|t| t.map(f32::from_bits)), Some([0.0, 1.0, 1.0, 2.0]));
    assert_eq!(layer_tints(&Material::default()), None);
}

#[test]
fn a_layered_grime_takes_the_dirt_rows_and_keeps_its_layer() {
    use crate::model::Value;
    let value = |name: &str, value: [f32; 4], count: u8| Value { parameter: hash(name), offset: 0, count, value };
    let material = Material {
        values: vec![value("dirtintensity", [0.5, 0.0, 0.0, 0.0], 1), value("dirtuvscale", [4.0, 6.0, 0.0, 0.0], 2), value("dirtdiffuseintensity", [0.8, 0.0, 0.0, 0.0], 1)],
        ..Material::default()
    };
    let look = Look { layer: Some(7), dirt: Some(9), layer_scale: [2.0f32, 3.0].map(f32::to_bits), ..Look::default() };
    let out = with_layered_dirt(look, &material);
    let rows = out.dirt_values.expect("the dirt's rows").map(|r| r.map(f32::from_bits));
    assert_eq!((out.layer, out.dirt, out.layer_scale), (Some(7), Some(9), look.layer_scale));
    assert_eq!((rows[0], rows[LAYERED_DIRT_SCALE_ROW]), ([0.0, 0.0, 0.5, 0.8], [2.0, 2.0, 1.0, 0.0]));
    // No grime map, no dirt.
    assert_eq!(with_layered_dirt(Look { dirt: None, ..look }, &material).dirt_values, None);
}

#[test]
fn the_microdetail_is_read_after_the_bumpiness_and_24_both_ways_is_none() {
    use crate::model::Value;
    let one = |parameter: u32, offset: u16, v: f32| Value { parameter, offset, count: 1, value: [v, 0.0, 0.0, 0.0] };
    let four = |offset: u16, value: [f32; 4]| Value { parameter: 1, offset, count: 4, value };
    let with = |scale: f32| Material {
        values: vec![
            one(hash("bumpiness"), 0x6c, 1.0),
            four(0xb0, [0.0, 0.7, scale, 8.0]),
            one(2, 0xc0, -1.0),
            one(3, 0xc4, 5.0),
            one(4, 0xcc, 90.0),
            four(0xf0, [f32::from_bits(0b1101), f32::from_bits(0), f32::from_bits(2), 0.0]),
        ],
        ..Material::default()
    };
    let rows = detail_values(&with(4.0)).map(|r| r.map(|v| v.map(f32::from_bits)));
    let rows = rows.expect("the detail's values");
    assert_eq!((rows[0], rows[1][..2].to_vec()), ([0.7, 4.0, 8.0, -1.0], vec![5.0, 90.0]));
    assert_eq!(rows[2][1].to_bits(), 0b1101);
    // The scale both ways 24 is no detail; nor is a material without it.
    let mut none = with(24.0);
    none.values[1].value[3] = 24.0;
    assert_eq!((detail_values(&none), detail_values(&Material::default())), (None, None));
}

#[test]
fn a_standard_surface_is_found_by_its_places_in_either_layout() {
    use crate::model::Value;
    let one = |offset: u16, v: f32| Value { parameter: u32::from(offset), offset, count: 1, value: [v, 0.0, 0.0, 0.0] };
    let three = |offset: u16| Value { parameter: 3, offset, count: 3, value: [0.2, 0.4, 0.6, 0.0] };
    let alpha = |offset: u16| Value { parameter: hash("hardalphablend"), offset, count: 1, value: [0.0; 4] };
    // standard: the mask and the hardening just before the colour.
    let standard = Material { values: vec![alpha(0x74), one(0x84, 0.3), one(0x98, 0.5), one(0x9c, 0.25), three(0xa0)], ..Material::default() };
    // standard_emissive_layer: a gap before the colour (its alignment).
    let emissive = Material { values: vec![alpha(0xb4), one(0xc0, 0.3), one(0xd4, 0.5), one(0xd8, 0.25), three(0xe0)], ..Material::default() };
    for material in [standard, emissive] {
        let rows = standard_surface(&material).map(|r| r.map(|v| v.map(f32::from_bits)));
        assert_eq!(rows, Some([[0.2, 0.4, 0.6, 0.5], [0.25, 0.3, 0.0, 0.0]]));
    }
    assert_eq!(standard_surface(&Material::default()), None);
}

#[test]
fn a_four_layer_material_reads_its_layers_values_by_its_layout() {
    let mut second = vec![0u8; 0x1b0];
    let put = |block: &mut Vec<u8>, at: usize, v: [f32; 4]| {
        for (k, f) in v.iter().enumerate() {
            block[at + 4 * k..at + 4 * k + 4].copy_from_slice(&f.to_le_bytes());
        }
    };
    put(&mut second, 0x00, [2.0, 3.0, 0.5, 0.0]);
    put(&mut second, 0x20, [1.0, 2.0, 1.0, 1.0]);
    put(&mut second, 0xf0, [1.0, 1.0, 1.0, 1.0]);
    put(&mut second, 0x110, [0.6, 0.6, 0.7, 0.8]);
    put(&mut second, 0xd0, [9.0; 4]);
    // The tints and the overlay: from 0x130 in the displacing shaders.
    put(&mut second, 0x140, [0.5, 0.5, 0.5, 0.5]);
    put(&mut second, 0x190, [1.0, 0.0, 0.0, 0.0]);
    let uber = Uber { textures: [None; UBER_TEXTURES], values: Uber::values_of("standard_uber_4lyr_dpm_dm_hbb", &second) };
    let [a, _, set, _, contrast, _, softness, ..] = uber.floats();
    assert_eq!((a, set, contrast, softness), ([2.0, 3.0, 0.5, 0.0], [1.0, 2.0, 1.0, 1.0], [1.0; 4], [0.6, 0.6, 0.7, 0.8]));
    let floats = uber.floats();
    assert_eq!((floats[8], floats[13][0]), ([0.5; 4], 1.0));
    // The parallax's depth and bias in the parallax shaders alone.
    assert_eq!(floats[14], [0.0; 4]);
    let parallax = Uber::values_of("standard_uber_4lyr_pxm_hbb", &second).map(|v| v.map(f32::from_bits));
    assert_eq!(parallax[15], [9.0; 4]);
    // The deforming shaders without displacement keep them 0x20 lower.
    let deforming = Uber { textures: [None; UBER_TEXTURES], values: Uber::values_of("standard_uber_4lyr_dfm_dm_hbb", &second) };
    assert_eq!(deforming.floats()[4], [9.0; 4]);
}

#[test]
fn a_shader_named_by_no_program_is_found_with_words_added() {
    let families = ShaderFamilies::of_names(vec!["standard".to_owned(), "standard_vehicle".to_owned()]);
    assert_eq!(families.get(hash("standard_decal_blend_ground")), Some(Family::Decal));
    assert_eq!(families.get(hash("standard_vehicle_glass")), Some(Family::Glass));
    assert_eq!(families.get(hash("standard")), Some(Family::Plain));
    assert_eq!(families.get(hash("no_such_shader")), None);
    // Asked again, the search is not run again.
    assert_eq!(families.get(hash("standard_decal_blend_ground")), Some(Family::Decal));
}

#[test]
fn the_lowest_prop_keeps_its_palette_and_values_without_coordinates() {
    let prop = Look { family: Family::Prop, palette: Some(5), prop: Some([0; 4]), surface: Some([[0; 4]; 2]), colour: Some(6), ..Look::default() };
    let bare = prop.untextured();
    assert_eq!((bare.palette, bare.prop.is_some(), bare.surface.is_some(), bare.colour), (Some(5), true, true, None));
    // Any other family loses every texture.
    let plain = Look { family: Family::Plain, ..prop };
    assert_eq!((plain.untextured().palette, plain.untextured().prop), (None, None));
}

#[test]
fn shader_names_choose_a_family() {
    assert_eq!(Family::of_shader("standard_vehicle_2lyr_tyre_inst"), Some(Family::Rubber));
    assert_eq!(Family::of_shader("prop_batch_slod_regiontint"), Some(Family::Prop));
    assert_eq!(Family::of_shader("prop_batch_lod"), Some(Family::Plain));
    assert_eq!(Family::of_shader("standard_vehicle_emissive_layer"), Some(Family::Lamp));
    assert_eq!(Family::of_shader("standard_vehicle_2lyr_decal"), Some(Family::Decal));
    assert_eq!(Family::of_shader("standard_vehicle_2lyr_wheel_inst"), Some(Family::Chrome));
    assert_eq!(Family::of_shader("ped_standard_skin"), Some(Family::Skin));
    assert_eq!(Family::of_shader("ped_standard_head"), Some(Family::Skin));
    assert_eq!(Family::of_shader("ped_standard_eye"), Some(Family::Eye));
    assert_eq!(Family::of_shader("ped_standard_muv"), Some(Family::Cloth));
    assert_eq!(Family::of_shader("ped_standard"), Some(Family::Cloth));
    assert_eq!(Family::of_shader("weapon"), Some(Family::Gun));
    assert_eq!(Family::of_shader("standard_hair_accessory"), Some(Family::Plain));
    assert_eq!(Family::of_shader("standard_2lyr"), Some(Family::Plain));
    assert_eq!(Family::of_shader("trees_standard_wind"), Some(Family::Foliage));
    assert_eq!(Family::of_shader("trunk_wind"), Some(Family::Plain));
    assert_eq!(Family::of_shader("terrain_lod_grass_wetness"), None);
    assert_eq!(Family::of_shader("grass_batch_wind"), Some(Family::Foliage));
    assert_eq!(Family::of_shader("standard_dirt_alpha"), Some(Family::Decal));
    assert_eq!(Family::of_shader("distance_map"), Some(Family::Decal));
    assert_eq!(Family::of_shader("signs_emissive"), Some(Family::Lamp));
    assert_eq!(Family::of_shader("water_micro_geom"), Some(Family::Water));
    assert_eq!(Family::of_shader("water_fountain"), Some(Family::Water));
    assert_eq!(Family::of_shader("vehicle_water_stencil"), None);
    assert_eq!(Family::of_shader("standard_fabric_secmo"), Some(Family::Cloth));
    assert_eq!(Family::of_shader("standard_clearcoat"), Some(Family::Coat));
    let names = ["standard".to_owned()];
    assert!(variants(names.iter()).any(|n| n == "standard_decal"));
    let vehicle = ["standard_vehicle".to_owned()];
    assert!(variants(vehicle.iter()).any(|n| n == "standard_vehicle_glass"));
    assert!(Family::Glass.blended() && !Family::Paint.blended());
}

#[test]
fn parameters_are_known_by_the_hash_of_their_names() {
    assert_eq!(Role::of(hash("diffusetex")), Role::Colour);
    assert_eq!(Role::of(hash("lyr1diffusetex")), Role::Layer(1));
    assert_eq!(Role::of(hash("dirtdiffusetex")), Role::Dirt);
    assert_eq!(Role::of(hash("bumptex")), Role::Other);
}

#[test]
fn a_four_layer_look_takes_the_second_set_where_the_mesh_has_one() {
    let uber = Some(Uber::default());
    let mut mesh = quad(10.0, 1.0);
    assert_eq!(with_uber_sets(Look { uber, ..Look::default() }, &mesh).layer_set, 0, "no second set");
    mesh.uvs2 = mesh.uvs.clone();
    let look = with_uber_sets(Look { uber, ..Look::default() }, &mesh);
    assert_eq!((look.layer_set, look.layer_scale), (1, [1.0f32.to_bits(); 2]));
    assert_eq!(with_uber_sets(Look::default(), &mesh).layer_set, 0, "not four layers");
}

#[test]
fn density_is_texels_a_metre_and_the_first_set_is_read() {
    // Ten metres read once by a texture 1024 wide: about 102 texels
    // a metre; read 100 times, 10240.
    let once = quad(10.0, 1.0);
    assert!((density(&once, &once.uvs, 1024).unwrap() - 102.4).abs() < 0.5);
    let mut tiled = quad(10.0, 100.0);
    assert!((density(&tiled, &tiled.uvs, 1024).unwrap() - 10240.0).abs() < 50.0);
    tiled.uvs2 = once.uvs.clone();
    assert_eq!(set_for(&tiled), 0);
    tiled.uvs.clear();
    assert_eq!(set_for(&tiled), 1);
    assert_eq!(density(&Mesh::default(), &[], 64), None);
    // A layer's scale: u times the first, v about its far edge.
    assert_eq!(uv_transform([0.5, 0.75], [2.0f32, 4.0].map(f32::to_bits)), [1.0, 0.0]);
    assert_eq!(uv_transform([0.5, 0.75], [0, 0]), [0.5, 0.75]);
    // Palettes: their width says their rows and row length.
    assert_eq!(palette_shape(37), (4, 8));
    assert_eq!(palette_shape(2051), (64, 32));
    assert_eq!(palette_shape(256), (1, 256));
}

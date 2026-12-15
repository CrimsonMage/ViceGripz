//! Tests for the assembly of vehicles, weapons and characters.

use super::*;

#[test]
fn liveries_and_one_panels_damage_exclude_each_other() {
    let part = |name: &str, slot: &str| VehiclePart { name: name.into(), slot: slot.into(), lods: Lods::default(), bones: 1 };
    assert_eq!(part("oceanbeach_livery", "livery").exclusive().as_deref(), Some("livery"));
    assert_eq!(part("dmg_bonnet_03", "dmg").exclusive().as_deref(), Some("dmg bonnet"));
    assert_eq!(part("bumf_offr_04", "bumf").exclusive(), None);
}
use crate::skeleton::Bone;

fn entry(model: u32, name: &str, bones: u16, fragment: bool) -> Entry<'_> {
    Entry { model, name, bones, fragment, bytes: 0 }
}

#[test]
fn matrices_compose_and_invert() {
    let t = [[0.0, -2.0, 0.0, 1.0], [2.0, 0.0, 0.0, 2.0], [0.0, 0.0, 2.0, 3.0]];
    let p = apply(&t, [1.0, 0.0, 0.0]);
    assert_eq!(p, [1.0, 4.0, 3.0]);
    let back = apply(&inverse_rigid(&t), p);
    assert!((0..3).all(|k| (back[k] - [1.0, 0.0, 0.0][k]).abs() < 1e-5), "{back:?}");
    assert_eq!(apply(&mul(&HALF_TURN, &t), [1.0, 0.0, 0.0]), [-1.0, -4.0, 3.0]);
    let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let mesh = Mesh::plain(vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![[0, 1, 2]]);
    let flipped = transformed(&mesh, &mirror);
    assert_eq!(flipped.triangles, [[0, 2, 1]]);
    assert_eq!(flipped.points[1], [-1.0, 0.0, 0.0]);
}

#[test]
fn a_merge_keeps_the_archive_its_pieces_agree_on() {
    const IDENTITY: Matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let piece = |archive: &str| Loaded { archive: Some(archive.into()), ..Loaded::default() };
    let same = merge([(piece("a.rpf"), IDENTITY), (piece("a.rpf"), IDENTITY)]);
    assert_eq!(same.archive, Some("a.rpf".into()));
    let mixed = merge([(piece("a.rpf"), IDENTITY), (piece("b.rpf"), IDENTITY)]);
    assert_eq!(mixed.archive, None);
}

#[test]
fn names_split_into_stem_and_detail() {
    assert_eq!(stem("van_hi.#ft"), "van_hi");
    assert_eq!(stem("no_ending"), "no_ending");
    assert_eq!(detail("car_hi"), ("car", Detail::Hi));
    assert_eq!(detail("car_mid"), ("car", Detail::Mid));
    assert_eq!(detail("car"), ("car", Detail::Plain));
    let lods = Lods { hi: Some(1), mid: Some(2), plain: None };
    assert_eq!((lods.pick(true), lods.pick(false)), (Some(1), Some(2)));
}

#[test]
fn a_vehicle_seen_from_afar_takes_its_far_model_never_the_high() {
    assert_eq!(Lods { hi: Some(1), mid: Some(2), plain: Some(3) }.distant(), Some(3));
    assert_eq!(Lods { hi: Some(1), mid: Some(2), plain: None }.distant(), Some(2));
    assert_eq!(Lods { hi: Some(1), mid: None, plain: None }.distant(), None);
}

#[test]
fn a_vehicle_gathers_its_parts_and_the_shared_wheels() {
    let entries = [
        entry(0, "van.#ft", 120, true),
        entry(1, "van_hi", 120, true),
        entry(2, "van_mid.#ft", 120, true),
        entry(3, "van_bumf_02_hi.#ft", 1, true),
        entry(4, "van_bumf_02.#ft", 1, true),
        entry(5, "van_cargo_hi", 30, true),
        entry(6, "rim_sport_001_hi.#dr", 15, false),
        entry(7, "tyre_car_001.#dr", 15, false),
        entry(8, "lamp_hi", 3, true),
        entry(9, "lamp_mid", 3, true),
    ];
    let g = garage(&entries);
    assert_eq!(g.vehicles.len(), 1);
    let v = &g.vehicles[0];
    assert_eq!((v.name.as_str(), v.body.hi, v.body.mid, v.body.plain), ("van", Some(1), Some(2), Some(0)));
    let parts: Vec<_> = v.parts.iter().map(|p| (p.name.as_str(), p.slot.as_str(), p.is_body())).collect();
    assert_eq!(parts, [("bumf_02", "bumf", false), ("cargo", "cargo", true)]);
    assert_eq!(v.parts[0].lods, Lods { hi: Some(3), mid: None, plain: Some(4) });
    assert_eq!((g.rims[0].family.as_str(), g.tyres[0].family.as_str()), ("sport", "car"));
    assert_eq!(Garage::suggest(&g.rims, v, true), Some(0));
}

fn bone(name: &str, at: [f32; 3]) -> Bone {
    Bone { name: Some(name.into()), parent: None, at, turn: [0.0, 0.0, 0.0, 1.0] }
}

#[test]
fn wheels_stand_at_their_bones_and_the_right_ones_are_turned() {
    assert!(is_wheel_bone("wheel_lf") && is_wheel_bone("wheel_rr") && is_wheel_bone("wheel_lm1") && is_wheel_bone("wheel_f"));
    assert!(!is_wheel_bone("wheel_lf_drive") && !is_wheel_bone("spacer_wheel_lf") && !is_wheel_bone("wheelie"));
    let skeleton = Skeleton {
        bones: vec![bone("chassis", [0.0; 3]), bone("wheel_lf", [-0.8, 1.5, -0.4]), bone("wheel_rr", [0.8, -1.5, -0.4])],
        signature: 0,
    };
    let frames = wheel_frames(&skeleton, 0.7);
    assert_eq!(frames.len(), 2);
    // A point on the rim's outer side (+x of a metre wide wheel)
    // stands outside on both sides.
    let left = apply(&frames[0].1, [0.1, 0.0, 0.0]);
    let right = apply(&frames[1].1, [0.1, 0.0, 0.0]);
    assert!((left[0] - (-0.8 + 0.07)).abs() < 1e-5 && (right[0] - (0.8 - 0.07)).abs() < 1e-5, "{left:?} {right:?}");
    assert!((wheel_radius(&frames) - 0.33).abs() < 1e-4);
}

#[test]
fn a_vehicle_plan_puts_wheels_at_its_wheel_bones_and_parts_at_their_bones() {
    let entries = [
        entry(0, "van_hi", 120, true),
        entry(1, "van_mid", 120, true),
        entry(2, "van_bonnet_a_hi", 1, true),
        entry(3, "rim_sport_001", 15, false),
        entry(4, "tyre_car_001", 15, false),
    ];
    let g = garage(&entries);
    let v = &g.vehicles[0];
    let mut choice = VehicleChoice::first(&g, v);
    choice.parts = vec![0];
    let body = Skeleton {
        bones: vec![bone("chassis", [0.0; 3]), bone("bonnet", [0.3, 1.7, 0.3]), bone("wheel_lf", [-0.8, 1.5, -0.4]), bone("wheel_rf", [0.8, 1.5, -0.4])],
        signature: 0,
    };
    let (placed, radius) = plan_vehicle(&g, v, &choice, |m| (m == 0).then(|| body.clone()), |_| Some(([-0.5; 3], [0.5; 3])));
    let roles: Vec<_> = placed.iter().map(|p| (p.model, p.role.clone())).collect();
    assert_eq!(roles[0], (0, Role::Body));
    assert_eq!(roles[1], (2, Role::Part("bonnet_a".into())));
    // The bonnet even about x keeps x = 0.
    assert_eq!(apply(&placed[1].matrix, [0.0; 3]), [0.0, 1.7, 0.3]);
    assert_eq!(placed.iter().filter(|p| p.role == Role::Wheel).count(), 2);
    assert_eq!(placed.iter().filter(|p| p.role == Role::Tyre).count(), 2);
    assert!((radius - 0.28).abs() < 1e-5, "{radius}");
    // The tyre reaches 0.5 in its own space: scaled by radius / 0.5.
    // A rim point half a metre up (the rim's edge) stands a radius up.
    let wheel = placed.iter().find(|p| p.role == Role::Wheel).unwrap();
    let edge = apply(&wheel.matrix, [0.0, 0.0, 0.5]);
    assert!((edge[2] - (-0.4 + 0.28)).abs() < 1e-5, "{edge:?}");
}

#[test]
fn a_weapon_plan_meets_anchors_with_attach_points() {
    let entries = [
        entry(0, "w_ar_test_01", 4, false),
        entry(1, "w_ar_test_01_barrel_01", 2, false),
        entry(2, "w_ar_test_01_barrel_02", 2, false),
        entry(3, "w_at_ar_suppressor_01", 1, false),
    ];
    assert_eq!(accepts("muzzle"), ["muzzle", "suppressor", "choke"]);
    let a = armoury(&entries);
    let w = &a.weapons[0];
    let skeleton = |m: u32| -> Option<Skeleton> {
        let bones = match m {
            0 => vec![bone("Wpn_Root", [0.0; 3]), bone("WAP_Barrel", [0.1, 0.0, 0.02])],
            1 | 2 => vec![bone("AAP_Barrel", [0.0; 3]), bone("WAP_Muzzle", [0.4, 0.0, 0.0])],
            _ => vec![bone("AAP_Suppressor", [0.0; 3])],
        };
        Some(Skeleton { bones, signature: 0 })
    };
    let anchor_of = |m: u32| skeleton(m).and_then(|s| anchor(&s));
    let fits = fittings(&a, w, anchor_of);
    assert_eq!(fits["barrel"], [Fitting::Own(0), Fitting::Own(1)]);
    assert_eq!(fits["suppressor"], [Fitting::Shared(0)]);
    assert_eq!(candidates(&fits, "muzzle"), [Fitting::Shared(0)]);
    let mut choice = WeaponChoice { high: true, ..WeaponChoice::default() };
    let (placed, slots) = plan_weapon(&a, w, &fits, &choice, skeleton);
    assert_eq!(slots, ["barrel", "muzzle"]);
    // The first barrel at the receiver's point; the muzzle left empty.
    assert_eq!(placed.len(), 2);
    assert_eq!(apply(&placed[1].matrix, [0.0; 3]), [0.1, 0.0, 0.02]);
    choice.picks.insert("muzzle".into(), Some(Fitting::Shared(0)));
    choice.picks.insert("barrel".into(), Some(Fitting::Own(1)));
    let (placed, _) = plan_weapon(&a, w, &fits, &choice, skeleton);
    assert_eq!(placed[1].model, 2);
    assert_eq!(placed[2].role, Role::Part("muzzle".into()));
    let tip = apply(&placed[2].matrix, [0.0; 3]);
    assert!((tip[0] - 0.5).abs() < 1e-6 && (tip[2] - 0.02).abs() < 1e-6, "{tip:?}");
}

#[test]
fn weapons_gather_their_attachments_by_name() {
    let entries = [
        entry(0, "w_ar_test_01.#dr", 4, false),
        entry(1, "w_ar_test_01_barrel_01.#dr", 4, false),
        entry(2, "w_ar_test_01_barrel_01_hi.#dr", 4, false),
        entry(3, "w_ar_test_01_mag_02.#ft", 8, true),
        entry(4, "w_at_ar_suppressor_01.#dr", 2, false),
        entry(5, "w_ammo_9mm_01.#dr", 1, false),
    ];
    let a = armoury(&entries);
    assert_eq!(a.weapons.len(), 1);
    let parts: Vec<_> = a.weapons[0].parts.iter().map(|p| (p.name.as_str(), p.slot.as_str())).collect();
    assert_eq!(parts, [("barrel_01", "barrel"), ("mag_02", "mag")]);
    assert_eq!(a.shared[0].slot, "suppressor");
    let skeleton = Skeleton { bones: vec![bone("AAP_Barrel", [0.0; 3]), bone("WAP_Muzzle", [0.4, 0.0, 0.0])], signature: 0 };
    assert_eq!(anchor(&skeleton).as_deref(), Some("barrel"));
    assert_eq!(attach_points(&skeleton)[0].0, "muzzle");
    assert_eq!(attach_points(&skeleton)[0].1[0][3], 0.4);
}

#[test]
fn a_head_without_eyes_borrows_the_body_types_of_its_people() {
    let head = |label: &str, variants: &[(&str, u32)]| Drawable { label: label.into(), variants: variants.iter().map(|(w, m)| ((*w).to_owned(), *m)).collect() };
    let generic = [head("head 000 afr", &[("m_full", 1), ("m_eyes_full", 2)]), head("head 000 lat", &[("m_full", 3), ("m_eyecap_full", 9), ("m_eyes_full", 4)])];
    assert_eq!(eyes_variant(&generic[1]), Some(4));
    let capped = head("head 000 lat", &[("m", 7), ("m_eyecap", 9), ("m_eyes", 8)]);
    assert_eq!((eyes_variant(&capped), variant_with(&capped, "eyecap")), (Some(8), Some(9)));
    assert_eq!(spare_eyes(&[head("head 000 lat", &[("y_full", 7)])], &generic), Some(4));
    assert_eq!(spare_eyes(&[head("head 000 xyz", &[("y_full", 7)])], &generic), Some(2));
    // A head with eyes of its own needs none.
    assert_eq!(spare_eyes(&[head("head 000 lat", &[("y_full", 7), ("y_eyes_full", 8)])], &generic), None);
}

#[test]
fn character_parts_go_to_slots_by_their_words() {
    assert_eq!(Slot::of("tshirtcrewneck"), Slot::Top);
    assert_eq!(Slot::of("hairflow"), Slot::Hair);
    assert_eq!(Slot::of("hairaccsclip"), Slot::Other);
    assert_eq!(Slot::of("beltattachmentpolice"), Slot::Gear);
    // A bangle is no bra (a bare chest was cut to fit a t-shirt under it).
    assert_eq!(Slot::of("braceletbangle"), Slot::Wrists);
    assert_eq!(Slot::of("brasports"), Slot::Top);
    assert!(is_body_type("mr1") && is_body_type("fsk1") && !is_body_type("m00") && !is_body_type("000"));
    let (owner, body, garment, number, rest) = split_part("tshirtcrewneck_mr1_000_slim_cc_tu_long_full").unwrap();
    assert_eq!((owner.as_str(), body, garment.as_str(), number.as_str(), rest.as_str()), ("", "mr1", "tshirtcrewneck", "000", "slim_cc_tu_long_full"));
    let (owner, _, garment, number, rest) = split_part("cs_someone_head_mr1_abc_001_m_full").unwrap();
    assert_eq!((owner.as_str(), garment.as_str(), number.as_str(), rest.as_str()), ("cs_someone", "head", "001 abc", "m_full"));
    assert!(split_part("prop_bin_01").is_none());
    let (owner, body, garment, _, _) = split_part("player_story000_00_head_fr1_lat_000_m").unwrap();
    assert_eq!((owner.as_str(), body, garment.as_str()), ("player_story000_00", "fr1", "head"));
    assert!(!left_out("player_story000_00_head_fr1_lat_000_m") && left_out("player_zero"));
    let entries = [
        entry(0, "head_mr1_abc_000_m_full.#dr", 40, false),
        entry(1, "tshirtcrewneck_mr1_000_slim_cull_00.#dr", 9, false),
        entry(2, "tshirtcrewneck_mr1_000_slim_full.#dr", 51, false),
        entry(3, "tshirtcrewneck_mr1_000_slim_full.#dr", 51, false),
        entry(4, "hand_mr1_000_nude_cull.#dr", 20, false),
        entry(5, "cs_bob_head_mr1_abc_000_m_full.#dr", 40, false),
        entry(12, "cs_bob_legacyheadcs_mr1_001_regular_ws00_full.#dr", 40, false),
        entry(13, "player_story000_01_head_mr1_abc_000_m.#dr", 40, false),
        entry(6, "char_bipedbounds_male.#ft", 10, true),
        entry(11, "armor_helmettactical_mr1_002_large_ws00_full.#ft", 2, true),
        entry(10, "ambient_malebody.#ft", 560, true),
        // An animal's base is a fragment, its parts drawables.
        entry(7, "crm_goat_wild_f_00.#ft", 150, true),
        entry(8, "crm_goat_wild_f_00_body_00.#dr", 150, false),
        entry(9, "crm_goat_wild_f_00_fur_body_short_00.#dr", 150, false),
    ];
    let peds = peds(&entries);
    let names: Vec<_> = peds.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["mr1", "cs_bob mr1", "player_story000_01 mr1", "crm_goat_wild_f_00"]);
    let mr1 = &peds[0];
    let top = mr1.slots.iter().find(|s| s.slot == Slot::Top).unwrap();
    assert_eq!(top.drawables[0].label, "tshirtcrewneck 000");
    // The whole garment first, the same name once.
    assert_eq!(top.drawables[0].variants, [("slim_full".to_owned(), 2), ("slim_cull_00".to_owned(), 1)]);
    // The named character has its own head and the body type's hands.
    assert_eq!(mr1.skeleton, Some(10));
    assert_eq!((skeleton_name("fr1"), skeleton_name("mb1"), skeleton_name("mk1")), ("ambient_femalebody", "ambient_malebb", "ambient_kidbody"));
    let bob = &peds[1];
    let player = peds.iter().find(|p| p.name == "player_story000_01 mr1").expect("the story player is a character");
    assert_eq!(player.face_stand_ins, [12], "a story player may take any named character's face of its body type");
    assert_eq!(bob.face_stand_ins, [12], "the low-detail head is kept for the face, not worn");
    assert!(bob.slots.iter().all(|s| s.drawables.iter().all(|d| !d.label.starts_with("legacy"))));
    let slots: Vec<_> = bob.slots.iter().map(|s| (s.slot, s.drawables[0].variants[0].1)).collect();
    assert!(slots.contains(&(Slot::Head, 5)) && slots.contains(&(Slot::Hands, 4)));
    let deer = &peds[3];
    assert_eq!(deer.skeleton, Some(7));
    let parts: Vec<_> = deer.slots.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(parts, ["base", "body", "fur_body"]);
    assert_eq!(deer.slots[2].drawables[0].label, "fur_body_short");
    assert_eq!(first_choice(deer), [None, Some((0, 0)), Some((0, 0))]);
    let placed = plan_ped(deer, &first_choice(deer));
    assert_eq!(placed.iter().map(|p| p.model).collect::<Vec<_>>(), [8, 9]);
    assert_eq!(split_animal("crm_goat_wild_f_00_fur_body_short_00"), Some(("crm_goat_wild_f_00".into(), "fur_body_short".into())));
}

#[test]
fn an_animal_wears_its_body_and_fur_not_its_accessories() {
    assert!(animal_accessory("generic_harness"));
    assert!(animal_accessory("collar"));
    assert!(animal_accessory("ribbon_head"));
    assert!(!animal_accessory("fur_body"));
    assert!(!animal_accessory("head_feather"));
    assert!(!animal_accessory("body"));
}

#[test]
fn an_animal_takes_a_grown_ones_part_without_accessories_at_first() {
    let slot = |label: &str, names: &[&str]| PedSlot { slot: Slot::Other, label: label.into(), drawables: names.iter().map(|n| Drawable { label: (*n).into(), variants: vec![("plain".into(), 0)] }).collect() };
    let ped = Ped {
        name: "crm_cat_x_m_00".into(),
        animal: true,
        slots: vec![slot("base", &["base"]), slot("body_13", &["body_13_collarharness"]), slot("fur_body", &["fur_body_baby", "fur_body_short"]), slot("collar", &["collar_00"])],
        skeleton: None,
        hair_shells: Vec::new(),
        shells_skeleton: None,
        spare_eyes: None,
        face_stand_ins: Vec::new(),
    };
    assert_eq!(first_choice(&ped), [None, Some((0, 0)), Some((1, 0)), None]);
    assert!(animal_young("fur_body_baby") && !animal_young("fur_body_short"));
}

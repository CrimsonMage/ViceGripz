use super::*;

/// A member for the made-up payloads: (name hash, offset, type, the
/// struct type it is or holds).
type M = (u32, u32, u8, u32);

/// Writes a made-up `PSIN` payload: `structs` as (name, size, members),
/// `blocks` as (type, bytes); a block is numbered from 1 in this order.
fn payload(structs: &[(u32, u32, Vec<M>)], blocks: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (kind, bytes) in blocks {
        body.extend_from_slice(&kind.to_le_bytes());
        body.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        body.extend_from_slice(&[0xaa; 8]);
    }
    // Blocks start at multiples of 16 in the payload, whose body starts
    // 8 bytes in.
    let align = |body: &mut Vec<u8>, fill: u8| body.resize((body.len() + 8).next_multiple_of(16) - 8, fill);
    body.push(b'p');
    align(&mut body, b'p');
    for (_, bytes) in blocks {
        align(&mut body, 0);
        body.extend_from_slice(bytes);
    }
    let mut schema = Vec::new();
    for (name, size, members) in structs {
        schema.extend_from_slice(&name.to_le_bytes());
        schema.extend_from_slice(&[0; 12]);
        schema.extend_from_slice(&[0xaa; 8]);
        schema.extend_from_slice(&size.to_le_bytes());
        schema.extend_from_slice(&[0, 0]);
        schema.extend_from_slice(&(members.len() as u16).to_le_bytes());
    }
    for (_, _, members) in structs {
        for &(name, offset, of_kind, more) in members {
            schema.extend_from_slice(&name.to_le_bytes());
            schema.extend_from_slice(&offset.to_le_bytes());
            schema.extend_from_slice(&[of_kind, 0, 0, 0]);
            schema.extend_from_slice(&more.to_le_bytes());
        }
    }
    let section = |tag: &[u8], body: Vec<u8>| {
        let mut out = tag.to_vec();
        out.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
        out.extend(body);
        out
    };
    let mut out = section(b"PSIN", body);
    out.extend(section(b"LSCH", schema));
    out
}

fn reference(block: u64, offset: u64) -> u64 {
    block | offset << 20
}

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

const ENTRY: u32 = 0x9077_9a14;
const BODY: u32 = 0xb4e0_f8b0;
const CONTAINER: u32 = 0xc746_f5ed;
const AXLE: u32 = 0xbdaf_2dc0;
const SET: u32 = 0x3f3b_e9c5;
const ELEMENT: u32 = 0x100;

/// Two handling entries (a class `car` with a body, `akane` under it
/// with two axles' suspension), a vehicle set and a spawn type.
fn data() -> Vec<u8> {
    let structs = vec![
        (ENTRY, 32, vec![(member::ENTRY_NAME, 8, kind::U32, 0), (member::ENTRY_PARENT, 12, kind::U32, 0), (ELEMENT, 0, kind::POINTER, 0), (hash("HandlingData"), 16, kind::ARRAY_COUNTED, 0)]),
        (BODY, 48, vec![(hash("fMass"), 8, kind::F32, 0), (hash("fInitialDragCoeff"), 12, kind::F32, 0), (member::CENTRE_OF_MASS, 16, kind::VEC3, 0), (member::INERTIA, 32, kind::VEC3, 0)]),
        (CONTAINER, 24, vec![(ELEMENT, 0, kind::STRUCT, AXLE), (member::SUSPENSION_AXLES, 8, kind::ARRAY_16, 0)]),
        (
            AXLE,
            32,
            vec![
                (hash("fSuspensionCompDamp"), 0, kind::F32, 0),
                (hash("fSuspensionReboundDamp"), 4, kind::F32, 0),
                (hash("fSuspensionUpperLimit"), 8, kind::F32, 0),
                (hash("fSuspensionLowerLimit"), 12, kind::F32, 0),
                (hash("Axles"), 16, kind::FLAGS, 0),
            ],
        ),
        (SET, 48, vec![(hash("Name"), 8, kind::U32, 0), (ELEMENT, 0, kind::STRUCT, hash("CAmbientModel")), (hash("Models"), 16, kind::ARRAY_16, 0), (member::SET_SIZE, 32, kind::VEC3, 0)]),
        (hash("CAmbientModel"), 24, vec![(hash("Name"), 0, 0x4f, 0), (hash("Probability"), 16, kind::F32, 0)]),
        (hash("CScenarioVehicleInfo"), 16, vec![(hash("Name"), 8, kind::U32, 0)]),
    ];
    let (car, akane) = (hash("car"), hash("akane"));
    let mut entries = vec![0u8; 64];
    put(&mut entries, 8, &car.to_le_bytes());
    put(&mut entries, 16, &1u32.to_le_bytes());
    put(&mut entries, 24, &reference(5, 0).to_le_bytes());
    put(&mut entries, 32 + 8, &akane.to_le_bytes());
    put(&mut entries, 32 + 12, &car.to_le_bytes());
    put(&mut entries, 32 + 16, &1u32.to_le_bytes());
    put(&mut entries, 32 + 24, &reference(6, 0).to_le_bytes());
    let mut body = vec![0u8; 48];
    put(&mut body, 8, &floats(&[1295.0, 0.0005, 0.0, 0.025, 0.0]));
    put(&mut body, 32, &floats(&[1.18, 1.485, 1.41]));
    let mut container = vec![0u8; 24];
    put(&mut container, 8, &reference(4, 0).to_le_bytes());
    put(&mut container, 16, &2u16.to_le_bytes());
    let mut axles = vec![0u8; 64];
    put(&mut axles, 0, &floats(&[0.26, 0.645, 0.125, -0.135]));
    put(&mut axles, 16, &1u32.to_le_bytes());
    put(&mut axles, 32, &floats(&[0.26, 0.56, 0.125, -0.135]));
    put(&mut axles, 48, &4u32.to_le_bytes());
    let mut set = vec![0u8; 48];
    put(&mut set, 8, &hash("sports").to_le_bytes());
    put(&mut set, 16, &reference(8, 0).to_le_bytes());
    put(&mut set, 24, &1u16.to_le_bytes());
    put(&mut set, 32, &floats(&[2.0, 4.5, 1.4]));
    let mut model = vec![0u8; 24];
    put(&mut model, 0, &crate::wardrobe::asset_key("akane").to_le_bytes());
    put(&mut model, 16, &0.5f32.to_le_bytes());
    let mut info = vec![0u8; 16];
    put(&mut info, 8, &hash("parked").to_le_bytes());
    payload(
        &structs,
        &[
            (ENTRY, entries),
            (BODY, body),
            (CONTAINER, container),
            (AXLE, axles),
            (0x7, reference(2, 0).to_le_bytes().to_vec()),
            (0x7, reference(3, 0).to_le_bytes().to_vec()),
            (SET, set),
            (hash("CAmbientModel"), model),
            (hash("CScenarioVehicleInfo"), info),
        ],
    )
}

#[test]
fn a_vehicle_takes_its_classes_parts_where_it_has_none() {
    let mut v = Vehicles::default();
    v.add(&data());
    assert_eq!(v.handling_entries(), 2);
    let h = v.handling(hash("akane")).unwrap();
    // The body is the class's; the suspension the vehicle's own.
    assert_eq!((h.mass, h.centre_of_mass, h.inertia), (1295.0, [0.0, 0.025, 0.0], [1.18, 1.485, 1.41]));
    let masks: Vec<u32> = h.axles.iter().map(|a| a.mask).collect();
    assert_eq!(masks, [1, 4]);
    assert_eq!((h.axles[1].rebound_damping, h.axles[1].lower), (0.56, -0.135));
    assert!(v.handling(hash("car")).unwrap().axles.is_empty());
    assert_eq!(v.handling(hash("nothing")), None);
}

#[test]
fn sets_name_their_models_by_key_and_spawn_types_by_name() {
    let mut v = Vehicles::default();
    v.add(&data());
    let set = &v.sets[&hash("sports")];
    assert_eq!(set.models, [SetModel { key: crate::wardrobe::asset_key("akane"), probability: 0.5 }]);
    assert_eq!(set.size, Some([2.0, 4.5, 1.4]));
    assert!(v.spawn_types.contains(&hash("parked")));
}

#[test]
fn a_payload_of_other_types_adds_nothing() {
    let mut v = Vehicles::default();
    v.add(&payload(&[(hash("Other"), 4, vec![(hash("x"), 0, kind::F32, 0)])], &[(hash("Other"), vec![0; 4])]));
    v.add(b"not a payload");
    assert_eq!((v.handling_entries(), v.sets.len(), v.spawn_types.len()), (0, 0, 0));
}

#[test]
fn the_engine_is_read_by_its_values_beside_the_oil() {
    let engine = 0x88d3_a1a3;
    let structs = vec![
        (ENTRY, 32, vec![(member::ENTRY_NAME, 8, kind::U32, 0), (member::ENTRY_PARENT, 12, kind::U32, 0), (ELEMENT, 0, kind::POINTER, 0), (hash("HandlingData"), 16, kind::ARRAY_COUNTED, 0)]),
        (engine, 16, vec![(hash("fOilVolume"), 0, kind::F32, 0), (member::ENGINE_TORQUE, 4, kind::F32, 0), (member::ENGINE_RPM, 8, kind::F32, 0)]),
    ];
    let mut entry = vec![0u8; 32];
    put(&mut entry, 8, &hash("bus").to_le_bytes());
    put(&mut entry, 16, &1u32.to_le_bytes());
    put(&mut entry, 24, &reference(3, 0).to_le_bytes());
    let bytes = payload(&structs, &[(ENTRY, entry), (engine, floats(&[5.0, 1230.0, 1600.0, 0.0])), (0x7, reference(2, 0).to_le_bytes().to_vec())]);
    let mut v = Vehicles::default();
    v.add(&bytes);
    let h = v.handling(hash("bus")).unwrap();
    assert_eq!((h.engine_torque, h.engine_rpm), (1230.0, 1600.0));
}

//! Tests of the vehicles' effect info on a made-up payload, and one on a
//! dump.

use super::*;

/// A made-up struct's member: (name hash, offset, type, struct).
type M = (u32, u32, u8, u32);

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

fn reference(block: u64, offset: u64) -> u64 {
    block | offset << 20
}

const VEHICLE: u32 = hash("CVfxVehicleInfo");
const EXHAUST: u32 = hash("CVfxVehicleExhaustInfo");
const SMOKE: u32 = hash("CVfxVehicleExhaustSmokeInfo");
const BACKFIRE: u32 = hash("CVfxVehicleBackfireInfo");
const F32: u8 = 0x21;
const U32: u8 = 0x4a;

/// Keys and effects of the made-up records.
const SPORTS_EXHAUST: u32 = 0x5e5e;
const SPORTS_SMOKE: u32 = 0x5a0e;
const BANG: u32 = 0xba9;
const SMOKE_EFFECT: u32 = 0xe001;
const BANG_EFFECT: u32 = 0xe002;

/// A root of four maps: two vehicles (sports, and one naming an exhaust
/// that is not there), one exhaust record, one smoke, one backfire.
fn payload() -> Vec<u8> {
    let maps = [VEHICLE_INFOS, EXHAUST_INFOS, EXHAUST_SMOKE_INFOS, BACKFIRE_INFOS];
    let mut root_members: Vec<M> = Vec::new();
    for (k, name) in maps.iter().enumerate() {
        let at = 24 * k as u32;
        root_members.extend([(UNNAMED, 0, U32, 0), (UNNAMED, 8, 0x07, 0), (*name, at, SMALL_MAP, 0)]);
    }
    let smoke_names = [PT_FX_HASH_NAME, PT_FX_CUT_OFF_SPEED, PT_FX_RANGE, PT_FX_SCALE, PT_FX_SPEED_EVO_MIN, PT_FX_SPEED_EVO_MAX, PT_FX_TEMP_EVO_MIN, PT_FX_TEMP_EVO_MAX];
    let mut smoke_members: Vec<M> = smoke_names.iter().enumerate().map(|(k, &n)| (n, 4 * k as u32, if k == 0 { U32 } else { F32 }, 0)).collect();
    smoke_members.push((PT_FX_THROTTLE_EVO_ON_GEAR_CHANGE, 32, 0x10, 0));
    let exhaust_names = [EXHAUST_SMOKE_INFO, NITROUS_INFO, IGNITION_INFO, ENGINE_STARTUP_INFO, ENGINE_STALL_INFO, MISFIRE_INFO, BACKFIRE_INFO, QUICK_SHIFT_INFO];
    let structs = vec![
        (ROOT, 96, root_members),
        (VEHICLE, 8, vec![(EXHAUST_INFO, 0, U32, 0), (WHEEL_INFO, 4, U32, 0)]),
        (EXHAUST, 36, exhaust_names.iter().enumerate().map(|(k, &n)| (n, 4 * k as u32, U32, 0)).collect()),
        (SMOKE, 36, smoke_members),
        (BACKFIRE, 8, vec![(PT_FX_HASH_NAME, 0, U32, 0), (PT_FX_RANGE, 4, F32, 0)]),
    ];
    // Blocks: 1 root, 2..5 the maps' pairs, 6..9 the records.
    let mut root = vec![0u8; 96];
    let counts = [2u16, 1, 1, 1];
    for (k, count) in counts.iter().enumerate() {
        put(&mut root, 24 * k + 8, &reference(2 + k as u64, 0).to_le_bytes());
        put(&mut root, 24 * k + 16, &count.to_le_bytes());
    }
    let pairs = |entries: &[(u32, u64, u64)]| {
        let mut out = vec![0u8; MAP_PAIR * entries.len()];
        for (n, (key, block, offset)) in entries.iter().enumerate() {
            put(&mut out, MAP_PAIR * n, &key.to_le_bytes());
            put(&mut out, MAP_PAIR * n + PAIR_ITEM, &reference(*block, *offset).to_le_bytes());
        }
        out
    };
    let mut vehicles = vec![0u8; 16];
    put(&mut vehicles, 0, &SPORTS_EXHAUST.to_le_bytes());
    put(&mut vehicles, 8, &0xdead_u32.to_le_bytes());
    let mut exhaust = vec![0u8; 36];
    put(&mut exhaust, 0, &SPORTS_SMOKE.to_le_bytes());
    put(&mut exhaust, 24, &BANG.to_le_bytes());
    let mut smoke = vec![0u8; 36];
    put(&mut smoke, 0, &SMOKE_EFFECT.to_le_bytes());
    for (k, v) in [20.0f32, 60.0, 1.0, 0.0, 3.0, 20.0, 25.0].iter().enumerate() {
        put(&mut smoke, 4 + 4 * k, &v.to_le_bytes());
    }
    smoke[32] = 1;
    let mut backfire = vec![0u8; 8];
    put(&mut backfire, 0, &BANG_EFFECT.to_le_bytes());
    put(&mut backfire, 4, &30.0f32.to_le_bytes());
    let blocks = [
        (ROOT, root),
        (UNNAMED, pairs(&[(info_key(class::CAR_SPORTS), 6, 0), (info_key("BROKEN"), 6, 8)])),
        (UNNAMED, pairs(&[(SPORTS_EXHAUST, 7, 0)])),
        (UNNAMED, pairs(&[(SPORTS_SMOKE, 8, 0)])),
        (UNNAMED, pairs(&[(BANG, 9, 0)])),
        (VEHICLE, vehicles),
        (EXHAUST, exhaust),
        (SMOKE, smoke),
        (BACKFIRE, backfire),
    ];
    crate::pso::synthetic_of(&structs, &blocks)
}

#[test]
fn every_map_and_record_is_kept_with_its_members() {
    let info = read(&payload()).expect("reads");
    assert_eq!(info.maps.iter().map(|m| (m.name, m.records.len())).collect::<Vec<_>>(), [(VEHICLE_INFOS, 2), (EXHAUST_INFOS, 1), (EXHAUST_SMOKE_INFOS, 1), (BACKFIRE_INFOS, 1)]);
    let smoke = info.record(EXHAUST_SMOKE_INFOS, SPORTS_SMOKE).expect("smoke record");
    assert_eq!((smoke.type_name, smoke.members.len(), smoke.raw.len()), (SMOKE, 9, 36));
    assert_eq!(smoke.float(PT_FX_RANGE), Some(60.0));
    assert_eq!(info.vehicle_keys(), [info_key("CAR_SPORTS"), info_key("BROKEN")]);
}

#[test]
fn a_vehicles_exhaust_names_its_smoke_and_backfire() {
    let info = read(&payload()).expect("reads");
    let exhaust = info.exhaust(info_key("car_sports")).expect("exhaust");
    let smoke = exhaust.smoke.expect("smoke");
    assert_eq!((smoke.effect.pt_fx_hash_name, smoke.effect.range, smoke.effect.scale), (SMOKE_EFFECT, 60.0, 1.0));
    assert_eq!((smoke.cut_off_speed, smoke.speed_evo, smoke.temp_evo, smoke.throttle_evo_on_gear_change), (20.0, [0.0, 3.0], [20.0, 25.0], true));
    let backfire = exhaust.backfire.expect("backfire");
    assert_eq!((backfire.pt_fx_hash_name, backfire.range, backfire.scale), (BANG_EFFECT, 30.0, 1.0));
    assert!(exhaust.nitrous.is_none() && exhaust.ignition.is_none());
    assert_eq!(exhaust.effects().map(|e| e.pt_fx_hash_name).collect::<Vec<_>>(), [SMOKE_EFFECT, BANG_EFFECT]);
    // A vehicle naming an exhaust record that is not there has none.
    assert!(info.exhaust(info_key("BROKEN")).is_none());
}

#[test]
fn a_vehicle_takes_its_own_record_then_its_class_then_cars() {
    let info = read(&payload()).expect("reads");
    assert_eq!(info.for_vehicle("broken", &[class::CAR_SPORTS]), Some(info_key("BROKEN")));
    assert_eq!(info.for_vehicle("zentorno", &[class::TRUCK, class::CAR_SPORTS]), Some(info_key("CAR_SPORTS")));
    // No CAR record in this payload: nothing.
    assert_eq!(info.for_vehicle("zentorno", &[class::TRUCK]), None);
}

#[test]
fn another_payload_is_not_it() {
    assert!(read(&crate::pso::synthetic_of(&[], &[])).is_none());
    assert!(!names_root(b"PSIN1234"));
}

/// The dump's info: `VG_DUMP` the dump's folder, `VG_RPF9_WORKSPACE` the
/// native reader's workspace.
#[test]
#[ignore = "needs a dump (VG_DUMP) and the native reader's workspace (VG_RPF9_WORKSPACE)"]
fn the_dumps_vehicle_effect_info_names_exhausts() {
    let dump = std::path::PathBuf::from(std::env::var_os("VG_DUMP").expect("VG_DUMP"));
    let workspace = crate::sealed::workspace().expect("VG_RPF9_WORKSPACE");
    let cache = tempfile::tempdir().unwrap();
    let info = find_native(cache.path(), &workspace, &dump.join("packs.rpf")).expect("found");
    assert!(info.maps.len() > 10);
    assert!(info.vehicle_keys().len() > 10);
    let car = info.exhaust(info_key(class::CAR)).expect("cars have an exhaust");
    assert!(car.smoke.is_some_and(|s| s.effect.range > 0.0));
    assert!(car.backfire.is_some());
}

/// The generic car's engine damage on a dump: its entries are read, each
/// with its params.
#[test]
#[ignore = "needs a dump (VG_DUMP) and the native reader's workspace (VG_RPF9_WORKSPACE)"]
fn the_dumps_generic_car_names_engine_damage_entries() {
    let dump = std::path::PathBuf::from(std::env::var_os("VG_DUMP").expect("VG_DUMP"));
    let workspace = crate::sealed::workspace().expect("VG_RPF9_WORKSPACE");
    let cache = tempfile::tempdir().unwrap();
    let info = find_native(cache.path(), &workspace, &dump.join("packs.rpf")).expect("found");
    let damage = info.engine_damage(info_key(class::CAR)).expect("the generic car names engine damage");
    let record = info.maps.iter().flat_map(|m| &m.records).find(|r| r.key == damage.key).expect("its record");
    let members: Vec<(usize, u8, u32)> = record.members.iter().map(|m| (m.offset, m.kind, m.name)).collect();
    let arrays: Vec<(u32, usize)> = record.arrays.iter().map(|(n, a)| (*n, a.len())).collect();
    assert!(!damage.entries.is_empty(), "members {members:x?}, arrays {arrays:x?}");
    assert!(damage.entries.iter().all(|e| e.range > 0.0 && e.params.start[0] <= e.params.start[1]));
}

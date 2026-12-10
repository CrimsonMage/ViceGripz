//! A vehicle's engine-damage effects (`CVfxVehicleEngineDamageInfo`):
//! the smoke, fire, sparks and leaks its record of the vehicles' effect
//! info names, each at a bone of the vehicle with an offset, played
//! while the engine's damage lies within a range of the entry's params.
//!
//! The chain, read by the structs' layouts (the evaluator's feed on the
//! vehicles' effects, §2b; the records are found by their structs' hashes,
//! as the maps that hold them are not named):
//!
//! ```text
//! vehicle record   a key of an engine group (struct 9c16e563, 12 B)
//! engine group     +0 the engine-damage key (CVfxVehicleEngineDamageInfo)
//! damage info      +0 u8 ptFxHasPanel, +16 array of entries (8f1be117)
//! entry (112 B)    +0 ptFxHashName  +8 ptFxAttachBoneId  +12 params key
//!                  +32 ptFxAttachBoneOffset (vec3)  +48 ptFxRange
//!                  +52 scale
//! params (21bc1e6b, 28 words)
//!   [0] category   [2] ptFxTriggerMode   [3] ptFxProbability
//!   [4,5] ptFxDamageRangeStartMin/Max    [6,7] damage range end min/max
//!   [8,9] ptFxPanelRatioRangeMin/Max     [10,11] ptFxSpeedEvoMin/Max
//!   [12,13] ptFxDamageEvoMin/Max         [14,15] ptFxPanelEvoMin/Max
//!   [20] a condition (0 none, 1 the zone's fire, else a timer)
//!   [21] the timer's seconds
//! ```
//!
//! The layouts and the field names are read; the category's and the
//! condition's meanings are inferred from the data.

use super::{Record, VehicleEffectInfo};

/// The structs of the chain, by their hashes (read).
const ENGINE_GROUP: u32 = 0x9c16_e563;
const ENGINE_DAMAGE_INFO: u32 = 0x3fb1_5300;
const DAMAGE_PARAMS: u32 = 0x21bc_1e6b;
/// Where the damage info's entries lie (an array).
const ENTRIES_AT: usize = 16;
/// Where an entry's members lie.
const ENTRY_EFFECT: usize = 0;
const ENTRY_BONE: usize = 8;
const ENTRY_PARAMS: usize = 12;
const ENTRY_OFFSET: usize = 32;
const ENTRY_RANGE: usize = 48;
const ENTRY_SCALE: usize = 52;

/// When an entry plays, by its params (`21bc1e6b`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DamageParams {
    /// Word 0: 0 burst, 1 bonnet fire, 2 wreck, 6 smoke, 7 sparks,
    /// 8 leak, 10 generic (inferred from the data).
    pub category: u32,
    /// `ptFxTriggerMode`: 0 plays while within the range; the others
    /// are events (a radiator pop, the bonnet opening or shutting, the
    /// engine's explosion).
    pub trigger_mode: u32,
    /// `ptFxProbability`: the share of vehicles it plays on.
    pub probability: f32,
    /// The damage it starts at, drawn per vehicle within
    /// `ptFxDamageRangeStartMin..Max`, and ends at, within words 6..7.
    pub start: [f32; 2],
    pub end: [f32; 2],
    /// `ptFxPanelRatioRangeMin..Max`: how far the panel (the bonnet)
    /// must be open.
    pub panel_ratio: [f32; 2],
    /// The ranges the `speed`, `damage` and `panel` evolutions run over.
    pub speed_evo: [f32; 2],
    pub damage_evo: [f32; 2],
    pub panel_evo: [f32; 2],
    /// Word 20: 0 none, 1 the damage zone's fire, else a timer of
    /// `condition_seconds` (inferred).
    pub condition: u32,
    pub condition_seconds: f32,
}

/// One engine-damage effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DamageEntry {
    /// `ptFxHashName`: the effect rule's key.
    pub pt_fx_hash_name: u32,
    /// `ptFxAttachBoneId`: the hash of the bone's name, in lower case.
    pub attach_bone: u32,
    /// `ptFxAttachBoneOffset`, in the bone's frame (metres).
    pub offset: [f32; 3],
    /// `ptFxRange`: how near the eye it plays (metres).
    pub range: f32,
    pub scale: f32,
    pub params: DamageParams,
}

/// A vehicle's engine-damage effects.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineDamage {
    /// The damage info record's key.
    pub key: u32,
    /// `ptFxHasPanel`: the vehicle has a bonnet.
    pub has_panel: bool,
    pub entries: Vec<DamageEntry>,
}

impl Record {
    /// The word at byte `at` of the record.
    fn raw_word(&self, at: usize) -> u32 {
        self.raw.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn raw_float(&self, at: usize) -> f32 {
        f32::from_bits(self.raw_word(at))
    }

    /// The records of its array at byte `at`.
    fn array_at(&self, at: usize) -> &[Record] {
        self.members.iter().find(|m| m.offset == at && super::is_array(m.kind)).map_or(&[], |m| self.array(m.name))
    }
}

impl DamageParams {
    /// The params of record `r` (`21bc1e6b`).
    fn of(r: &Record) -> DamageParams {
        let float = |word: usize| r.raw_float(4 * word);
        let pair = |word: usize| [float(word), float(word + 1)];
        DamageParams {
            category: r.raw_word(0),
            trigger_mode: r.raw_word(8),
            probability: float(3),
            start: pair(4),
            end: pair(6),
            panel_ratio: pair(8),
            speed_evo: pair(10),
            damage_evo: pair(12),
            panel_evo: pair(14),
            condition: r.raw_word(80),
            condition_seconds: float(21),
        }
    }
}

impl VehicleEffectInfo {
    /// The record of struct `type_name` keyed `key`, in whichever map.
    fn typed(&self, type_name: u32, key: u32) -> Option<&Record> {
        (key != 0).then(|| self.maps.iter().flat_map(|m| &m.records).find(|r| r.type_name == type_name && r.key == key)).flatten()
    }

    /// The engine-damage effects of vehicle record `key`, where it names
    /// them (its member that keys an engine group).
    pub fn engine_damage(&self, key: u32) -> Option<EngineDamage> {
        let vehicle = self.record(super::VEHICLE_INFOS, key)?;
        let group = vehicle.members.iter().find_map(|m| self.typed(ENGINE_GROUP, m.bits))?;
        let info = self.typed(ENGINE_DAMAGE_INFO, group.raw_word(0))?;
        let entries = info.array_at(ENTRIES_AT).iter().filter_map(|e| self.damage_entry(e)).collect();
        Some(EngineDamage { key: info.key, has_panel: info.raw.first().is_some_and(|&b| b != 0), entries })
    }

    fn damage_entry(&self, e: &Record) -> Option<DamageEntry> {
        let pt_fx_hash_name = Some(e.raw_word(ENTRY_EFFECT)).filter(|&h| h != 0)?;
        let params = DamageParams::of(self.typed(DAMAGE_PARAMS, e.raw_word(ENTRY_PARAMS))?);
        let offset = [0, 1, 2].map(|k| e.raw_float(ENTRY_OFFSET + 4 * k));
        Some(DamageEntry { pt_fx_hash_name, attach_bone: e.raw_word(ENTRY_BONE), offset, range: e.raw_float(ENTRY_RANGE), scale: e.raw_float(ENTRY_SCALE), params })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Map, Member};
    use super::*;

    fn record(key: u32, type_name: u32, raw: Vec<u8>) -> Record {
        Record { key, type_name, members: Vec::new(), arrays: Vec::new(), raw }
    }

    fn words(values: &[(usize, u32)], size: usize) -> Vec<u8> {
        let mut raw = vec![0u8; size];
        for &(at, v) in values {
            raw[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        raw
    }

    /// A vehicle naming an engine group, its damage info of one entry at
    /// the bone `engine` 0.2 m up, played from 100..120 to 1000.
    fn info() -> VehicleEffectInfo {
        let bone = crate::schema::hash_lower("engine");
        let entry = record(0, 0x8f1b_e117, words(&[(0, 0xe1), (8, bone), (12, 0x77), (40, 0.2f32.to_bits()), (48, 80f32.to_bits()), (52, 1f32.to_bits())], 112));
        let mut damage = record(0xd1, ENGINE_DAMAGE_INFO, words(&[], 48));
        damage.raw[0] = 1;
        damage.members.push(Member { name: 0xaaaa, kind: super::super::ARRAY, offset: ENTRIES_AT, bits: 0 });
        damage.arrays.push((0xaaaa, vec![entry]));
        let floats = [(12, 1f32), (16, 100.0), (20, 120.0), (24, 1000.0), (28, 1000.0), (36, 0.2), (48, 100.0), (52, 600.0)];
        let params = record(0x77, DAMAGE_PARAMS, words(&floats.map(|(at, v)| (at, v.to_bits())), 112));
        let group = record(0x6e, ENGINE_GROUP, words(&[(0, 0xd1)], 12));
        let mut vehicle = record(super::super::info_key("CAR"), 0, Vec::new());
        vehicle.members.push(Member { name: 0x1234, kind: 0x4a, offset: 4, bits: 0x6e });
        let map = |name, records| Map { name, records };
        VehicleEffectInfo { maps: vec![map(super::super::VEHICLE_INFOS, vec![vehicle]), map(1, vec![group]), map(2, vec![damage]), map(3, vec![params])] }
    }

    #[test]
    fn a_vehicle_names_its_engine_damage_through_its_engine_group() {
        let damage = info().engine_damage(super::super::info_key("CAR")).expect("engine damage");
        assert!(damage.has_panel);
        let [entry] = damage.entries[..] else { panic!("one entry") };
        assert_eq!((entry.pt_fx_hash_name, entry.attach_bone), (0xe1, crate::schema::hash_lower("engine")));
        assert_eq!(entry.offset, [0.0, 0.0, 0.2]);
        assert_eq!((entry.range, entry.scale), (80.0, 1.0));
        let p = entry.params;
        assert_eq!((p.probability, p.start, p.end, p.panel_ratio, p.damage_evo), (1.0, [100.0, 120.0], [1000.0, 1000.0], [0.0, 0.2], [100.0, 600.0]));
        assert_eq!((p.trigger_mode, p.condition), (0, 0));
    }

    #[test]
    fn a_vehicle_without_an_engine_group_has_none() {
        assert!(info().engine_damage(super::super::info_key("TRUCK")).is_none());
    }
}

//! The ambient effects placed in the world: the particle effect
//! extensions of `fxType` 0 ([`super::extension`]) where their owners
//! stand, each joined to its entry of the entity effect info's ambient
//! map ([`super::entity_info`]) for the effect it plays.
//!
//! An effect's owner and its frame in the world:
//!
//! - an archetype: at every placement of it (`world::Placement::matrix`;
//!   an interior's entities are among the placements, already in the
//!   world);
//! - an interior's definition (`CMloArchetypeDef`): at every instance of
//!   it (`World::index.instances`), in the interior's space
//!   ([`super::extension::interior_frame`]);
//! - a map's entity: at its own placement;
//! - an interior's entity: at its placements (by archive, item and
//!   number, as the light effects of interiors' entities are placed).
//!
//! The effect's frame is its owner's frame times the record's own offset
//! and turn (the turn applied as stored, inferred); its `scale` is not
//! put in the frame. The instances are not placed (see `extension.rs`);
//! [`ParticleExtensions::record`] gives them back by [`Source`].

use crate::world::{Placement, World};

use super::entity_info::EntityInfo;
use super::extension::{ParticleEffectExtension, interior_frame};
use super::extension_pass::ParticleExtensions;

/// What placed an effect, and which of its owner's records it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// An archetype's record, at `placement` (a number in
    /// `World::index.placements`).
    Archetype { name: u32, record: u16, placement: u32 },
    /// An interior definition's record, at `instance` (a number in
    /// `World::index.instances`).
    Interior { name: u32, record: u16, instance: u32 },
    /// A map's entity's record (a number in
    /// [`ParticleExtensions::entities`]).
    Entity { index: u32 },
    /// An interior's entity's record, at `placement`.
    InteriorEntity { archive: u8, item: u32, ordinal: u32, record: u16, placement: u32 },
}

/// One ambient effect placed in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedEffect {
    /// Its frame: three rows of four (turn and scale of its owner, then
    /// the place), as `world::Placement::matrix`.
    pub transform: [[f32; 4]; 3],
    /// The effect rule's key (`ptFxHashName`); 0 where the entity effect
    /// info has no entry for its `fx_name`.
    pub effect: u32,
    /// The extension's key into the entity effect info.
    pub fx_name: u32,
    /// The extension's `scale`, `color` (raw), `probability` (0 to 100),
    /// `flags`.
    pub scale: f32,
    pub color: u32,
    pub probability: i32,
    pub flags: u32,
    /// The entry's culling distance and fade hours (0 where there is no
    /// entry; see `entity_info.rs`).
    pub culling_distance: f32,
    pub fade_hours: [f32; 4],
    /// How many instances its record has.
    pub instances: u16,
    /// For an effect inside a placed interior: its instance (1 + its
    /// number, as `Placement::inside`) and room; (0, 0) outside.
    pub room: (u32, u16),
    pub source: Source,
}

impl PlacedEffect {
    /// Where it stands in the world.
    pub fn position(&self) -> [f32; 3] {
        self.transform.map(|row| row[3])
    }
}

impl ParticleExtensions {
    /// The record a placed effect came from (its instances, its raw
    /// members).
    pub fn record(&self, source: &Source) -> Option<&ParticleEffectExtension> {
        match *source {
            Source::Archetype { name, record, .. } | Source::Interior { name, record, .. } => self.archetypes.get(&name)?.get(usize::from(record)),
            Source::Entity { index } => self.entities.get(index as usize).map(|(_, r)| r),
            Source::InteriorEntity { archive, item, ordinal, record, .. } => self.interior.get(&(archive, item, ordinal))?.get(usize::from(record)),
        }
    }
}

/// The matrix of the turn `q` (x, y, z, w) and the place `t`.
fn frame_of(q: [f32; 4], t: [f32; 3]) -> [[f32; 4]; 3] {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w), t[0]],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w), t[1]],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y), t[2]],
    ]
}

/// `a` times `b`, each three rows of four (the fourth row 0, 0, 0, 1).
fn times(a: &[[f32; 4]; 3], b: &[[f32; 4]; 3]) -> [[f32; 4]; 3] {
    std::array::from_fn(|r| std::array::from_fn(|c| a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c] + if c == 3 { a[r][3] } else { 0.0 }))
}

/// The world frame of a record placed by `owner`.
pub fn effect_frame(owner: &Placement, record: &ParticleEffectExtension) -> [[f32; 4]; 3] {
    times(&owner.matrix(), &frame_of(record.offset_rotation, record.offset_position))
}

/// The ambient effect of `record`, placed by `owner`.
fn placed(info: &EntityInfo, owner: &Placement, record: &ParticleEffectExtension, source: Source) -> PlacedEffect {
    let entry = info.ambient(record.fx_name);
    PlacedEffect {
        transform: effect_frame(owner, record),
        effect: entry.map_or(0, |e| e.entry.pt_fx_hash_name),
        fx_name: record.fx_name,
        scale: record.scale,
        color: record.color,
        probability: record.probability,
        flags: record.flags,
        culling_distance: entry.map_or(0.0, |e| e.culling_distance),
        fade_hours: entry.map_or([0.0; 4], |e| e.fade_hours),
        instances: record.instances.len() as u16,
        room: if owner.inside != 0 { (owner.inside, owner.room) } else { (0, 0) },
        source,
    }
}

/// The ambient records of a list with their numbers in it.
fn ambient(records: &[ParticleEffectExtension]) -> impl Iterator<Item = (u16, &ParticleEffectExtension)> {
    records.iter().enumerate().filter(|(_, r)| r.is_ambient()).map(|(n, r)| (n as u16, r))
}

/// Whether `p` lies within `radius` of `centre`, seen from above.
fn within(p: [f32; 3], centre: [f32; 2], radius: f32) -> bool {
    let (dx, dy) = (p[0] - centre[0], p[1] - centre[1]);
    dx * dx + dy * dy <= radius * radius
}

/// Every ambient effect placed by what stands within `radius` of
/// `centre` (seen from above): the world's placements there (as
/// `World::within` gives them, interiors' entities among them), the
/// interiors' instances and the maps' entities that carry records.
/// What the app calls when a region loads, with the world the region's
/// placements come from, the records of its archives
/// (`ParticleExtensions::of_world`) and the entity effect info
/// (`entity_info::find`). Every level of detail and optional set is
/// placed; the caller filters by `Source` as it draws.
pub fn ambient_in_region(world: &World, extensions: &ParticleExtensions, info: &EntityInfo, centre: [f32; 2], radius: f32) -> Vec<PlacedEffect> {
    let mut out = Vec::new();
    for number in world.within(centre, radius) {
        let placement = &world.index.placements[number as usize];
        if let Some(records) = extensions.archetypes.get(&placement.model) {
            let source = |record| Source::Archetype { name: placement.model, record, placement: number };
            out.extend(ambient(records).map(|(n, r)| placed(info, placement, r, source(n))));
        }
        if placement.inside == 0 {
            continue;
        }
        let key = (placement.archive, placement.item, placement.ordinal);
        if let Some(records) = extensions.interior.get(&key) {
            let source = |record| Source::InteriorEntity { archive: key.0, item: key.1, ordinal: key.2, record, placement: number };
            out.extend(ambient(records).map(|(n, r)| placed(info, placement, r, source(n))));
        }
    }
    for (number, instance) in world.index.instances.iter().enumerate() {
        let Some(records) = extensions.archetypes.get(&instance.model).filter(|_| within(instance.position, centre, radius)) else {
            continue;
        };
        let frame = Placement { inside: number as u32 + 1, room: 0, ..interior_frame(instance) };
        let source = |record| Source::Interior { name: instance.model, record, instance: number as u32 };
        out.extend(ambient(records).map(|(n, r)| placed(info, &frame, r, source(n))));
    }
    for (index, (placement, record)) in extensions.entities.iter().enumerate() {
        if record.is_ambient() && within(placement.position, centre, radius) {
            out.push(placed(info, placement, record, Source::Entity { index: index as u32 }));
        }
    }
    out
}

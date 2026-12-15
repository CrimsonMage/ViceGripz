//! One category per placement, for colouring the world flat and
//! choosing what is shown. Every category comes from data the plain
//! payloads give: the placement's own record and marks, its archetype's
//! definition (`marks.rs`), its model's image (its root and its box),
//! and, once its model is loaded, whether its meshes cover a terrain
//! tile (`scene::covers_its_tile`), and what the gathered names say of
//! its use (`usable.rs`: player interactables, each with why it is
//! counted). Where several apply, the first in [`Category::ALL`] is
//! taken.

use std::collections::HashMap;

use crate::marks::{ALWAYS, mark};
use crate::usable::{self, Firmness, Usable};
use crate::model::Root;
use crate::world::{FINEST, Placement, World};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Category {
    /// A scenario point (a marker, not a model).
    Point,
    Door,
    Ladder,
    /// Player interactables by kind (`usable.rs`).
    Machine,
    Storage,
    Washing,
    Seat,
    Opening,
    Ride,
    /// Marked usable by data, of no kind its name tells.
    Usable,
    /// Its archetype exists at some hours only.
    Timed,
    /// It carries scenario points of its own (seats, counters, ...).
    Activity,
    /// An entity of an interior's optional set.
    Set,
    Interior,
    /// A coarser stand-in of the levels of detail.
    StandIn,
    Terrain,
    /// Its model is a fragment: an object that can break or move.
    Dynamic,
    /// It carries a light effect.
    Light,
    /// A static model at least [`LARGE`] across: buildings, roads,
    /// bridges, walls.
    Structure,
    Prop,
    /// Scattered by an instance list (`instanced.rs`): plants, rocks,
    /// litter.
    Scattered,
}

/// A model at least this many metres across (its box's diagonal times
/// its scale) is a structure.
pub const LARGE: f32 = 30.0;

impl Category {
    pub const ALL: [Category; 21] = [
        Category::Point,
        Category::Door,
        Category::Ladder,
        Category::Machine,
        Category::Storage,
        Category::Washing,
        Category::Seat,
        Category::Opening,
        Category::Ride,
        Category::Usable,
        Category::Timed,
        Category::Activity,
        Category::Set,
        Category::Interior,
        Category::StandIn,
        Category::Terrain,
        Category::Dynamic,
        Category::Light,
        Category::Structure,
        Category::Prop,
        Category::Scattered,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Category::Point => "Scenario points",
            Category::Door => "Doors",
            Category::Ladder => "Ladders",
            Category::Machine => "Machines and counters",
            Category::Storage => "Safes, lockers, storage",
            Category::Washing => "Toilets, showers, sinks",
            Category::Seat => "Seats and beds",
            Category::Opening => "Doors, gates, lifts (no door extension)",
            Category::Ride => "Bikes, workbenches, tools",
            Category::Usable => "Other usable (data)",
            Category::Timed => "Time-gated objects",
            Category::Activity => "Objects with scenario points",
            Category::Set => "Interior entity sets",
            Category::Interior => "Interiors",
            Category::StandIn => "LOD stand-ins",
            Category::Terrain => "Terrain",
            Category::Dynamic => "Breakable or movable (fragments)",
            Category::Light => "Light fittings",
            Category::Structure => "Buildings and structures",
            Category::Prop => "Props",
            Category::Scattered => "Scattered props (instance lists)",
        }
    }

    /// A short name, for the self-test's steps.
    pub fn short(self) -> &'static str {
        match self {
            Category::Point => "point",
            Category::Door => "door",
            Category::Ladder => "ladder",
            Category::Machine => "machine",
            Category::Storage => "storage",
            Category::Washing => "washing",
            Category::Seat => "seat",
            Category::Opening => "opening",
            Category::Ride => "ride",
            Category::Usable => "usable",
            Category::Timed => "timed",
            Category::Activity => "activity",
            Category::Set => "set",
            Category::Interior => "interior",
            Category::StandIn => "standin",
            Category::Terrain => "terrain",
            Category::Dynamic => "dynamic",
            Category::Light => "light",
            Category::Structure => "structure",
            Category::Prop => "prop",
            Category::Scattered => "scattered",
        }
    }

    /// What it is taken from, in a line.
    pub fn source(self) -> &'static str {
        match self {
            Category::Point => "scenario points of maps and scenario regions (ScenarioType, ModelSet, Components)",
            Category::Door => "a CExtensionDefDoor on the entity or its archetype",
            Category::Ladder => "a CExtensionDefLadder on the entity or its archetype",
            Category::Machine => "player interactable: ATMs, vending machines, payphones, tills, arcades, pumps (data where it says so, else a word of the name)",
            Category::Storage => "player interactable: safes, wardrobes, lockers, mailboxes, cabinets, fridges",
            Category::Washing => "player interactable: toilets, showers, sinks, baths",
            Category::Seat => "player interactable: benches, chairs, sofas, stools, beds",
            Category::Opening => "player interactable: doors and gates without a door extension, lifts, hatches, shutters",
            Category::Ride => "player interactable: bikes, scooters, workbenches, toolboxes",
            Category::Usable => "player interactable: named in a plain XML file of interactions (keycards, climbing, ...), of no kind its name tells",
            Category::Timed => "a CTimeArchetypeDef with timeFlags short of all 24 hours",
            Category::Activity => "an extension holding scenario points in the entity's space",
            Category::Set => "listed by a CMloEntitySet of its interior",
            Category::Interior => "placed through a CMloInstanceDef",
            Category::StandIn => "lodLevel coarser than the finest",
            Category::Terrain => "its meshes' first texture coordinates stay in the tile, the second repeat (known once loaded)",
            Category::Dynamic => "its model's image is a fragment",
            Category::Light => "a CExtensionDefLightEffect on the entity or its archetype",
            Category::Structure => "a static model 30 m or more across",
            Category::Prop => "a static model under 30 m across",
            Category::Scattered => "an instance of a rage__fwPropInstanceListDef of a map's rage__fwInstancedMapData",
        }
    }

    /// Its flat colour (linear RGB, opaque).
    pub fn colour(self) -> [f32; 4] {
        let [r, g, b] = match self {
            Category::Point => [1.0, 0.1, 0.8],
            Category::Door => [0.95, 0.25, 0.15],
            Category::Ladder => [1.0, 0.6, 0.0],
            Category::Machine => [0.0, 1.0, 0.6],
            Category::Storage => [0.75, 0.5, 1.0],
            Category::Washing => [0.3, 0.8, 1.0],
            Category::Seat => [1.0, 0.85, 0.0],
            Category::Opening => [1.0, 0.45, 0.35],
            Category::Ride => [0.6, 1.0, 0.3],
            Category::Usable => [1.0, 1.0, 1.0],
            Category::Timed => [0.6, 0.2, 0.95],
            Category::Activity => [0.1, 0.85, 0.85],
            Category::Set => [0.95, 0.85, 0.2],
            Category::Interior => [0.85, 0.6, 0.45],
            Category::StandIn => [0.55, 0.62, 0.75],
            Category::Terrain => [0.42, 0.62, 0.3],
            Category::Dynamic => [0.25, 0.45, 0.95],
            Category::Light => [1.0, 0.95, 0.6],
            Category::Structure => [0.8, 0.78, 0.74],
            Category::Prop => [0.55, 0.5, 0.45],
            Category::Scattered => [0.35, 0.7, 0.2],
        };
        [r, g, b, 1.0]
    }
}

/// The usable objects by archetype (`usable::usables`), once names are
/// gathered.
pub type Uses = HashMap<u32, Usable>;

/// The category of a usable object.
pub fn of_use(u: &Usable) -> Category {
    match u.kind {
        usable::Kind::Machine => Category::Machine,
        usable::Kind::Storage => Category::Storage,
        usable::Kind::Washing => Category::Washing,
        usable::Kind::Seat => Category::Seat,
        usable::Kind::Opening => Category::Opening,
        usable::Kind::Ride => Category::Ride,
        usable::Kind::Other => Category::Usable,
    }
}

/// What a placement's use is, if it counts: of the finest level, and a
/// guess by its name only for a model under [`LARGE`] across (a building
/// whose name holds a word is no prop to use).
pub fn usable<'a>(world: &World, p: &Placement, uses: Option<&'a Uses>) -> Option<&'a Usable> {
    let u = uses?.get(&p.model)?;
    if !FINEST.contains(&p.level) {
        return None;
    }
    let small = || world.model(p.model).is_none_or(|m| across(m.low, m.high) * p.scale[0].abs().max(p.scale[1].abs()) < LARGE);
    (u.firmness() != Firmness::Guess || small()).then_some(u)
}

/// The category of a placement; `terrain` says whether its model is
/// known to cover a terrain tile, `uses` what is usable.
pub fn of(world: &World, p: &Placement, terrain: bool, uses: Option<&Uses>) -> Category {
    let archetype = world.archetype(p.model);
    let marks = p.marks | archetype.map_or(0, |a| a.marks);
    let model = world.model(p.model);
    if marks & mark::DOOR != 0 {
        Category::Door
    } else if marks & mark::LADDER != 0 {
        Category::Ladder
    } else if let Some(u) = usable(world, p, uses) {
        of_use(u)
    } else if archetype.is_some_and(|a| a.hours != ALWAYS) {
        Category::Timed
    } else if marks & mark::POINTS != 0 {
        Category::Activity
    } else if p.marks & mark::SET != 0 {
        Category::Set
    } else if p.inside != 0 {
        Category::Interior
    } else if !FINEST.contains(&p.level) {
        Category::StandIn
    } else if terrain {
        Category::Terrain
    } else if model.is_some_and(|m| m.root == Root::Fragment) {
        Category::Dynamic
    } else if marks & mark::LIGHT != 0 {
        Category::Light
    } else if model.is_some_and(|m| across(m.low, m.high) * p.scale[0].abs().max(p.scale[1].abs()) >= LARGE) {
        Category::Structure
    } else {
        Category::Prop
    }
}

/// The hours a placement exists at: its archetype's.
pub fn hours(world: &World, p: &Placement) -> u32 {
    world.archetype(p.model).map_or(ALWAYS, |a| a.hours)
}

fn across(low: [f32; 3], high: [f32; 3]) -> f32 {
    (0..3).map(|a| (high[a] - low[a]).powi(2)).sum::<f32>().sqrt()
}

/// Hours as text: runs of hours as `from-to` (to the end of the last
/// hour), `always` for all of them, `never` for none.
pub fn hours_text(hours: u32) -> String {
    let hours = hours & ALWAYS;
    if hours == ALWAYS {
        return "always".into();
    }
    if hours == 0 {
        return "never".into();
    }
    // Start at an hour that is not set, so a run past midnight is one.
    let first_off = (0..24).find(|h| hours >> h & 1 == 0).unwrap_or(0);
    let mut runs = Vec::new();
    let mut start = None;
    for i in 1..=24 {
        let h = (first_off + i) % 24;
        let on = hours >> h & 1 != 0;
        match (on, start) {
            (true, None) => start = Some(h),
            (false, Some(s)) => {
                runs.push(format!("{s:02}-{h:02}"));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        runs.push(format!("{s:02}-{:02}", first_off));
    }
    runs.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marks::{Archetype, hours_between};
    use crate::usable::{Kind, Why};
    use crate::world::{Index, ModelEntry};

    fn of_(world: &World, p: &Placement, terrain: bool) -> Category {
        of(world, p, terrain, None)
    }

    fn placement(model: u32) -> Placement {
        Placement {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            model,
            flags: 0,
            distance: -1.0,
            level: 0,
            item: 0,
            ordinal: 0,
            children: 0,
            child_distance: 0.0,
            parent: -1,
            archive: 0,
            inside: 0,
            marks: 0,
            tint: 0,
            set: 0,
            room: 0,
        }
    }

    fn model(name: u32, root: Root, side: f32) -> ModelEntry {
        ModelEntry {
            name,
            item: 0,
            root,
            at: 0,
            sphere: [0.0, 0.0, 0.0, side],
            low: [0.0; 3],
            high: [side, 0.0, 0.0],
            archive: 0,
        }
    }

    #[test]
    fn a_placement_takes_the_first_category_that_applies() {
        let archetype = |name: u32, hours: u32, marks: u16| Archetype {
            name,
            distance: 100.0,
            kind: u8::from(hours != ALWAYS),
            hours,
            marks,
            asset: 0,
        };
        let index = Index {
            models: vec![model(1, Root::Drawable, 50.0), model(2, Root::Drawable, 2.0), model(3, Root::Fragment, 2.0), model(4, Root::Drawable, 2.0)],
            archetypes: vec![archetype(4, hours_between(19, 6), mark::DOOR), archetype(5, hours_between(19, 6), 0), archetype(2, ALWAYS, mark::LIGHT)],
            ..Index::default()
        };
        let world = World::new(index);
        assert_eq!(of_(&world, &placement(1), false), Category::Structure);
        assert_eq!(of_(&world, &placement(1), true), Category::Terrain);
        assert_eq!(of_(&world, &placement(2), false), Category::Light);
        assert_eq!(of_(&world, &placement(3), false), Category::Dynamic);
        // A door before a time-gated one; without the door, timed.
        assert_eq!(of_(&world, &placement(4), false), Category::Door);
        assert_eq!(of_(&world, &placement(5), false), Category::Timed);
        assert_eq!(hours(&world, &placement(5)), hours_between(19, 6));
        assert_eq!(hours(&world, &placement(1)), ALWAYS);
        // The entity's own marks, its interior, its level.
        let ladder = Placement { marks: mark::LADDER, ..placement(1) };
        assert_eq!(of_(&world, &ladder, false), Category::Ladder);
        let inside = Placement { inside: 3, ..placement(1) };
        assert_eq!(of_(&world, &inside, false), Category::Interior);
        let set = Placement { marks: mark::SET, ..inside };
        assert_eq!(of_(&world, &set, false), Category::Set);
        let coarse = Placement { level: 2, ..placement(1) };
        assert_eq!(of_(&world, &coarse, true), Category::StandIn);
        // Scaled down, a large model is a prop.
        let small = Placement { scale: [0.1, 0.1], ..placement(1) };
        assert_eq!(of_(&world, &small, false), Category::Prop);
        assert_eq!(Category::ALL.len(), Category::Scattered as usize + 1);
    }

    #[test]
    fn usable_objects_come_after_doors_and_a_guess_only_for_props() {
        let index = Index {
            models: vec![model(1, Root::Drawable, 50.0), model(2, Root::Drawable, 2.0), model(3, Root::Drawable, 2.0)],
            archetypes: vec![Archetype { name: 3, distance: 100.0, kind: 0, hours: ALWAYS, marks: mark::DOOR, asset: 0 }],
            ..Index::default()
        };
        let world = World::new(index);
        let seat = |why| Usable { kind: Kind::Seat, why };
        let uses: Uses = [(1, seat(Why::Word("bench"))), (2, seat(Why::Word("bench"))), (3, seat(Why::Word("bench")))].into();
        assert_eq!(of(&world, &placement(2), false, Some(&uses)), Category::Seat);
        assert_eq!(of(&world, &placement(3), false, Some(&uses)), Category::Door, "a door extension first");
        assert_eq!(of(&world, &placement(1), false, Some(&uses)), Category::Structure, "a large thing is no guessed seat");
        let firm: Uses = [(1, seat(Why::Xml("made up".into())))].into();
        assert_eq!(of(&world, &placement(1), false, Some(&firm)), Category::Seat);
        let coarse = Placement { level: 2, ..placement(2) };
        assert_eq!(of(&world, &coarse, false, Some(&uses)), Category::StandIn);
    }

    #[test]
    fn hours_read_as_runs() {
        assert_eq!(hours_text(ALWAYS), "always");
        assert_eq!(hours_text(0), "never");
        assert_eq!(hours_text(hours_between(7, 21)), "07-21");
        assert_eq!(hours_text(hours_between(19, 6)), "19-06");
        assert_eq!(hours_text(1 << 3 | 1 << 10), "03-04, 10-11");
    }
}

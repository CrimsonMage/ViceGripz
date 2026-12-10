//! A vehicle's slot table: which paint each of its 256 parts takes, as
//! the title's builder makes it from the vehicle's mods (the evaluator's
//! feed 78, section 11, READ in the builder's code; its lab port
//! rebuilds every slot of 186 live vehicles from their mod states).
//!
//! A part is a vertex's first colour stream's alpha (0 to 255). The mods'
//! part definitions list the parts a part key covers; a RULE sends a
//! colour group to a part key on the channels of its mask; the group's
//! settings then write their channel for every part they reach, a part
//! taken by the higher part-definition priority, then the higher RULE
//! priority, the later setting on a tie. The stages run in the title's
//! order: ASSIGN, COLOUR, FINISH, SPECULAR, WEAR, TINT, then the
//! material's wear preset by the part's wear level, then the parts with
//! equal paints share a slot.
//!
//! Every part starts from its model's defaults (`model`, feed 79 §14:
//! the model colour data its vehicle spec names), each default found by
//! its name, never by the file's precomputed indices (stale on 8 of 70).
//!
//! References are kept as names (hashes) rather than the title's table
//! indices: every index equals its record's place in its table
//! (MEASURED), and a name missing from its table is "none" (the title's
//! 0xffff), so the two agree. The title resolves an ASSIGN's references
//! by name; a COLOUR's, SPECULAR's and FINISH's by their stored index
//! (feed 79 §13.8, MEASURED on 345 of 345 vehicles), so those names are
//! the ones at their stored places in the tables ([`model::by_index`]).
//!
//! Not known, and stood in for (marked): which mods are active (every
//! mod the preset lists is taken, in its order: how a preset becomes the
//! title's mod state is only partly traced, feed 79 §13), the
//! per-vehicle wear level, wear-B variant default and the variant
//! order's seed, the default set's entry (request +0x51: the first, as
//! on 346 of 347 live vehicles), and the alternative material a part's
//! byte 3 switches to for its wear (its file source not known: the
//! part's own material's wear stands in).

use std::collections::HashMap;

use super::{model, Database, PartDefinition, Preset, Setting, SettingRecord};

/// Parts a vehicle has, and the parts that take a tint (its windows).
pub const PARTS: usize = 256;
pub const TINTED_PARTS: usize = 16;
/// The most slots a table holds.
pub const MOST_SLOTS: usize = 255;

/// A RULE's channel bits (feed 78 §11.5).
pub mod channel {
    pub const PALETTE: u8 = 1 << 0;
    pub const SPECULAR: u8 = 1 << 1;
    pub const PAINT_TYPE: u8 = 1 << 2;
    pub const MATERIAL: u8 = 1 << 3;
    pub const WEAR: u8 = 1 << 4;
    pub const TINT: u8 = 1 << 5;
}

/// The wear preset a part starts with: the one named `default` (READ).
pub const DEFAULT_WEAR_PRESET: u32 = 0xe4df_46d5;
/// The vehicle's default wear level and wear-B variant (the request's
/// bytes +0x50 and +0x52, whose writer is not traced; the lowest values
/// the live vehicles hold, 1 and 0: stand-ins).
pub const DEFAULT_WEAR_LEVEL: u8 = 1;
pub const DEFAULT_WEAR_VARIANT: u8 = 0;
/// The per-vehicle seed of the wear-B variants' order (its writer not
/// traced; any seed only reorders the allowed variants).
pub const VARIANT_SEED: u32 = 0;

/// Where a material record names its wear record (READ by comparison:
/// a material wear record's name on 762 of 763 materials, and stanier's
/// first slot then takes the feed's wear preset) and the alternative
/// material a part's byte 3 switches its wear to (a material's name on
/// all 763; INFERRED from the resident object's layout, wear record at
/// +0x58 then the alternative at +0x60).
const MATERIAL_WEAR_RECORD: usize = 0x34;
const MATERIAL_ALTERNATIVE: usize = 0x38;

/// Whether the wear record's material for the level replaces the part's
/// (READ: where the resident object resolves one; it was null on every
/// object the evaluator inspected, while the files name one on most
/// records, so off: INFERRED).
const WEAR_MATERIALS: bool = false;

/// A part's paint: names into the vehicle metadata's tables (0 none:
/// the model's default, not read), its wear level, and whether its
/// simple dirt is masked (the model's per-part byte, slot table +0xd00).
/// Parts whose paints are equal share a slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PartPaint {
    pub palette: u32,
    pub specular: u32,
    /// 0: the material's default paint type.
    pub paint_type: u32,
    pub material: u32,
    pub wear_preset: u32,
    pub wear_level: u8,
    pub dirt_masked: bool,
}

/// The paint every part starts from: its model's defaults (feed 79
/// §14.2, READ), or "none" where the model has no colour data.
#[derive(Debug, Clone, PartialEq)]
pub struct Defaults {
    pub palettes: [u32; PARTS],
    pub speculars: [u32; PARTS],
    pub materials: [u32; PARTS],
    pub dirt_masked: [bool; PARTS],
    /// Whether the part's wear follows its material's alternative.
    pub alternative: [bool; PARTS],
    /// Whether the model's colour data was found.
    pub found: bool,
}

impl Defaults {
    /// No defaults: every part "none", the dirt masked on `masked`.
    pub fn none(masked: &[bool; PARTS]) -> Defaults {
        Defaults { palettes: [0; PARTS], speculars: [0; PARTS], materials: [0; PARTS], dirt_masked: *masked, alternative: [false; PARTS], found: false }
    }

    /// The defaults of `colours`: the default set's palette and specular
    /// names and its material set's materials per part, and the dirt
    /// mask; parts past its lists "none".
    pub fn of(colours: &model::ModelColours) -> Defaults {
        let mut out = Defaults::none(&[false; PARTS]);
        let Some((set, materials)) = colours.defaults() else {
            return out;
        };
        let fill = |to: &mut [u32; PARTS], from: &[u32]| to.iter_mut().zip(from).for_each(|(t, f)| *t = *f);
        fill(&mut out.palettes, &set.palettes);
        fill(&mut out.speculars, &set.speculars);
        fill(&mut out.materials, materials);
        out.dirt_masked.iter_mut().zip(&colours.dirt_mask).for_each(|(t, f)| *t = *f);
        out.alternative.iter_mut().zip(&colours.alternative_material).for_each(|(t, f)| *t = *f);
        out.found = true;
        out
    }

    /// The defaults of `preset`'s model (its spec's colour data), else
    /// none with `masked` as the dirt mask.
    pub fn for_preset(database: &Database, preset: &Preset, masked: &[bool; PARTS]) -> Defaults {
        let colours = database.specs.get(&preset.spec).and_then(|key| database.model_colours.get(key));
        colours.map_or_else(|| Defaults::none(masked), Defaults::of)
    }
}

/// A vehicle's slot table.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotTable {
    /// The slots' paints, at most [`MOST_SLOTS`].
    pub slots: Vec<PartPaint>,
    /// Each part's slot (the draw's slot map, words 0 to 255).
    pub part_slot: [u8; PARTS],
    /// Whether the part's paint is known: the model's defaults were found,
    /// or a rule gave the part its palette or material (the wear and tint
    /// rules reach every part).
    pub set: [bool; PARTS],
    /// The wear-B variant and tint colour word the paint writer reads for
    /// each slot: written per part but not moved when the parts are
    /// compacted, so slot `s` reads part `s`'s (READ, a quirk of the
    /// title's compaction); the tint 0 where none.
    pub variants: Vec<u8>,
    pub tints: Vec<u32>,
}

/// The slot table `preset` builds from `database`'s records, from its
/// model's defaults; `masked` stands in for the per-part dirt mask
/// (slot table +0xd00) where the model has no colour data.
pub fn build(database: &Database, preset: &Preset, masked: &[bool; PARTS]) -> SlotTable {
    build_from(database, preset, &Defaults::for_preset(database, preset, masked))
}

/// The slot table `preset` builds from `defaults`.
pub fn build_from(database: &Database, preset: &Preset, defaults: &Defaults) -> SlotTable {
    let (definitions, settings) = collect(database, preset);
    let groups = join(&definitions, &settings);
    let mut builder = Builder::new(defaults);
    for record in &settings {
        builder.assign(&groups, record);
    }
    let order = &database.order;
    for record in &settings {
        builder.colour(&groups, record, &order.palettes);
    }
    let variants = variant_order(VARIANT_SEED);
    for record in &settings {
        builder.finish(&groups, record, &order.paint_types);
    }
    for record in &settings {
        builder.specular(&groups, record, &order.speculars);
    }
    for record in &settings {
        builder.wear(&groups, record, variants);
    }
    for record in &settings {
        builder.tint(&groups, record, database);
    }
    builder.wear_presets(database, &defaults.alternative);
    builder.compacted()
}

/// The part definitions and settings of every mod `preset` lists, in
/// the preset's order and each mod's (all taken as active: stand-in).
fn collect<'a>(database: &'a Database, preset: &Preset) -> (Vec<&'a PartDefinition>, Vec<&'a SettingRecord>) {
    let names: Vec<u32> = preset.mods.iter().filter_map(|m| database.mods.get(m)).flat_map(|m| m.settings.iter().copied()).collect();
    let definitions = names.iter().filter_map(|n| database.parts.get(n)).collect();
    let settings = names.iter().filter_map(|n| database.settings.get(n)).collect();
    (definitions, settings)
}

/// A RULE met with a part definition of its part key: the parts it
/// reaches, its two priorities and its channels.
struct Entry<'a> {
    parts: &'a [u8],
    definition_priority: i8,
    rule_priority: i8,
    channels: u8,
}

/// Each RULE meets every part definition with its part key, filed under
/// the RULE's group (READ, feed 78 §11.4).
fn join<'a>(definitions: &[&'a PartDefinition], settings: &[&SettingRecord]) -> HashMap<u32, Vec<Entry<'a>>> {
    let mut groups: HashMap<u32, Vec<Entry<'a>>> = HashMap::new();
    for record in settings {
        let Setting::Rule { group, part, priority, channels } = record.setting else {
            continue;
        };
        for definition in definitions.iter().filter(|d| d.key == part) {
            // The RULE's priority is a 32-bit number the title truncates to
            // a signed byte (READ).
            let entry = Entry { parts: &definition.parts, definition_priority: definition.priority, rule_priority: priority as i8, channels };
            groups.entry(group).or_default().push(entry);
        }
    }
    groups
}

/// The parts group `group` reaches on channel `bit`, each with the
/// entry's priorities.
fn reached<'g>(groups: &'g HashMap<u32, Vec<Entry<'_>>>, group: u32, bit: u8) -> impl Iterator<Item = (usize, i8, i8)> + 'g {
    groups.get(&group).into_iter().flatten().filter(move |e| e.channels & bit != 0).flat_map(|e| e.parts.iter().map(move |&p| (usize::from(p), e.definition_priority, e.rule_priority)))
}

/// One channel's priorities per part: the part definition's and the
/// RULE's of the setting that took it, -1 before any.
#[derive(Clone, Copy)]
struct Priorities {
    definition: [i8; PARTS],
    rule: [i8; PARTS],
}

impl Priorities {
    const NONE: Priorities = Priorities { definition: [-1; PARTS], rule: [-1; PARTS] };

    /// Whether a setting at these priorities takes `part` (and if so,
    /// they become the part's): the part definition's first, the RULE's
    /// second, the later setting on a tie (READ).
    fn take(&mut self, part: usize, definition: i8, rule: i8) -> bool {
        let wins = self.definition[part] < definition || (self.definition[part] == definition && self.rule[part] <= rule);
        if wins {
            self.set(part, definition, rule);
        }
        wins
    }

    fn set(&mut self, part: usize, definition: i8, rule: i8) {
        self.definition[part] = definition;
        self.rule[part] = rule;
    }
}

/// The channels with priorities of their own.
#[derive(Clone, Copy)]
enum Channel {
    Palette,
    Specular,
    PaintType,
    Material,
    Wear,
    Tint,
}

/// The table being built.
struct Builder {
    parts: [PartPaint; PARTS],
    set: [bool; PARTS],
    priorities: [Priorities; 6],
    /// The winning ASSIGN's class (keys a COLOUR's alternatives) and
    /// FINISH's config (keys a SPECULAR's), per part.
    class: [u32; PARTS],
    config: [u32; PARTS],
    variants: [u8; PARTS],
    tints: [u32; TINTED_PARTS],
}

impl Builder {
    fn new(defaults: &Defaults) -> Builder {
        let parts = std::array::from_fn(|p| PartPaint {
            palette: defaults.palettes[p],
            specular: defaults.speculars[p],
            paint_type: 0,
            material: defaults.materials[p],
            wear_preset: DEFAULT_WEAR_PRESET,
            wear_level: DEFAULT_WEAR_LEVEL,
            dirt_masked: defaults.dirt_masked[p],
        });
        Builder {
            parts,
            set: [defaults.found; PARTS],
            priorities: [Priorities::NONE; 6],
            class: [0; PARTS],
            config: [0; PARTS],
            variants: [DEFAULT_WEAR_VARIANT; PARTS],
            tints: [0; TINTED_PARTS],
        }
    }

    /// Whether a setting at these priorities takes `part` on `channel`.
    fn take(&mut self, channel: Channel, part: usize, definition: i8, rule: i8) -> bool {
        let taken = self.priorities[channel as usize].take(part, definition, rule);
        self.set[part] |= taken && matches!(channel, Channel::Palette | Channel::Material);
        taken
    }

    /// ASSIGN: the material (its own priorities decide), with the
    /// palette, specular and paint type where the RULE's mask has them
    /// (these take over those channels' priorities unconditionally).
    fn assign(&mut self, groups: &HashMap<u32, Vec<Entry<'_>>>, record: &SettingRecord) {
        let Setting::Assign { group, material, second, paint_type, specular, class } = record.setting else {
            return;
        };
        for entry in groups.get(&group).into_iter().flatten().filter(|e| e.channels & channel::MATERIAL != 0) {
            for &part in entry.parts {
                let part = usize::from(part);
                if !self.take(Channel::Material, part, entry.definition_priority, entry.rule_priority) {
                    continue;
                }
                self.parts[part].material = material;
                self.class[part] = class;
                let shared = [(channel::PALETTE, Channel::Palette, second), (channel::SPECULAR, Channel::Specular, specular), (channel::PAINT_TYPE, Channel::PaintType, paint_type)];
                for (_, channel, name) in shared.into_iter().filter(|s| entry.channels & s.0 != 0) {
                    match channel {
                        Channel::Palette => self.parts[part].palette = name,
                        Channel::Specular => self.parts[part].specular = name,
                        _ => self.parts[part].paint_type = name,
                    }
                    self.priorities[channel as usize].set(part, entry.definition_priority, entry.rule_priority);
                }
            }
        }
    }

    /// COLOUR: its second colour where named, else its albedo (by the
    /// stored index, in `palettes`' order); a part whose ASSIGN class is
    /// in its alternatives takes that entry's.
    fn colour(&mut self, groups: &HashMap<u32, Vec<Entry<'_>>>, record: &SettingRecord, palettes: &[u32]) {
        let Setting::Colour { group, albedo, second, index } = record.setting else {
            return;
        };
        let base = model::by_index(palettes, index, if second != 0 { second } else { albedo });
        for (part, definition, rule) in reached(groups, group, channel::PALETTE) {
            if self.take(Channel::Palette, part, definition, rule) {
                self.parts[part].palette = alternative(&record.alternatives, self.class[part], second, base, palettes);
            }
        }
    }

    /// FINISH: the paint type (by its stored index, in `paint_types`'
    /// order), and the config a SPECULAR keys by.
    fn finish(&mut self, groups: &HashMap<u32, Vec<Entry<'_>>>, record: &SettingRecord, paint_types: &[u32]) {
        let Setting::Finish { group, paint_type, config, index } = record.setting else {
            return;
        };
        let paint_type = model::by_index(paint_types, index, paint_type);
        for (part, definition, rule) in reached(groups, group, channel::PAINT_TYPE) {
            if self.take(Channel::PaintType, part, definition, rule) {
                self.parts[part].paint_type = paint_type;
                self.config[part] = config;
            }
        }
    }

    /// SPECULAR: as COLOUR, its alternatives keyed by the FINISH config.
    fn specular(&mut self, groups: &HashMap<u32, Vec<Entry<'_>>>, record: &SettingRecord, speculars: &[u32]) {
        let Setting::Specular { group, specular, second, index } = record.setting else {
            return;
        };
        let base = model::by_index(speculars, index, if second != 0 { second } else { specular });
        for (part, definition, rule) in reached(groups, group, channel::SPECULAR) {
            if self.take(Channel::Specular, part, definition, rule) {
                self.parts[part].specular = alternative(&record.alternatives, self.config[part], second, base, speculars);
            }
        }
    }

    /// WEAR: the wear level, and the first variant of the vehicle's
    /// order the setting allows (else the default).
    fn wear(&mut self, groups: &HashMap<u32, Vec<Entry<'_>>>, record: &SettingRecord, order: [u8; 3]) {
        let Setting::Wear { group, level, variants } = record.setting else {
            return;
        };
        let variant = order.into_iter().find(|v| variants >> v & 1 != 0).unwrap_or(DEFAULT_WEAR_VARIANT);
        for (part, definition, rule) in reached(groups, group, channel::WEAR) {
            if self.take(Channel::Wear, part, definition, rule) {
                self.parts[part].wear_level = level;
                self.variants[part] = variant;
            }
        }
    }

    /// TINT: its tint colour for the parts under 16 it reaches, by the
    /// part definition's priority alone (READ).
    fn tint(&mut self, groups: &HashMap<u32, Vec<Entry<'_>>>, record: &SettingRecord, database: &Database) {
        let Setting::Tint { group, tint } = record.setting else {
            return;
        };
        let colour = database.tints.get(&tint).map_or(0, |t| t.colour);
        for (part, definition, _) in reached(groups, group, channel::TINT).filter(|p| p.0 < TINTED_PARTS) {
            if self.take(Channel::Tint, part, definition, 0) {
                self.tints[part] = colour;
            }
        }
    }

    /// Each part's wear preset from its material's wear record at its
    /// wear level (READ: not chosen by a mod; the material's alternative's
    /// record where the model's byte 3 says so); a part whose material
    /// has no wear record keeps the default preset.
    fn wear_presets(&mut self, database: &Database, alternative: &[bool; PARTS]) {
        let materials = &database.tables.materials;
        let named = |material: u32, at: usize| materials.get(&material).and_then(|raw| raw.get(at..at + 4)).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        for (part, &alternative) in self.parts.iter_mut().zip(alternative) {
            let material = if alternative { named(part.material, MATERIAL_ALTERNATIVE).unwrap_or(part.material) } else { part.material };
            let record = named(material, MATERIAL_WEAR_RECORD).unwrap_or(material);
            let level = usize::from(part.wear_level);
            let preset = database.material_wears.get(&record).and_then(|levels| levels.get(level)).copied();
            if let Some(preset) = preset.filter(|&p| p != 0) {
                part.wear_preset = preset;
            }
            let replaced = database.wear_materials.get(&record).and_then(|levels| levels.get(level)).copied();
            if let Some(replaced) = replaced.filter(|m| WEAR_MATERIALS && materials.contains_key(m)) {
                part.material = replaced;
            }
        }
    }

    /// The parts with equal paints put in one slot each, in part order
    /// (READ, feed 78 §11.8).
    fn compacted(self) -> SlotTable {
        let mut slots: Vec<PartPaint> = Vec::new();
        let mut part_slot = [0u8; PARTS];
        for (part, paint) in self.parts.iter().enumerate() {
            if let Some(slot) = slots.iter().position(|s| s == paint) {
                part_slot[part] = slot as u8;
            } else if slots.len() < MOST_SLOTS {
                part_slot[part] = slots.len() as u8;
                slots.push(*paint);
            }
        }
        let variants = (0..slots.len()).map(|s| self.variants[s]).collect();
        let tints = (0..slots.len()).map(|s| self.tints.get(s).copied().unwrap_or(0)).collect();
        SlotTable { slots, part_slot, set: self.set, variants, tints }
    }
}

/// A COLOUR's or SPECULAR's colour for a part whose key (ASSIGN class
/// or FINISH config) is `key`: the alternative entry's colour (by its
/// stored index, in `order`) where the key has one and it differs from
/// the second colour, else `base`.
fn alternative(alternatives: &[(u32, u32, u16)], key: u32, second: u32, base: u32, order: &[u32]) -> u32 {
    if key == 0 {
        return base;
    }
    match alternatives.iter().find(|a| a.0 == key) {
        Some(&(_, colour, index)) if colour != second => model::by_index(order, index, colour),
        _ => base,
    }
}

/// The multiplier of the title's multiply-with-carry generator.
const VARIANT_MULTIPLIER: u64 = 0x5cdc_faa7;

/// The vehicle's order of the three wear-B variants from its seed
/// (READ, feed 78 §11.6: one draw of the title's generator).
pub fn variant_order(seed: u32) -> [u8; 3] {
    let seeded = u64::from(seed) + u64::from(seed == 0);
    let state = seeded.wrapping_mul(VARIANT_MULTIPLIER).wrapping_add(u64::from(seed.rotate_right(16) ^ seed));
    let x = (state & 0xffff_ffff).wrapping_mul(VARIANT_MULTIPLIER).wrapping_add(state >> 32);
    let first = ((x & 0x7fff_ffff) % 3) as u8;
    let bit = ((((x >> 32) & 0xff) + (x & 0xff)) & 1) as u8;
    let second = bit + u8::from(bit == first);
    [first, second, (first ^ 3) - second]
}

#[cfg(test)]
mod tests;

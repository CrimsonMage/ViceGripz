//! The vehicles' colours: the title keeps no colour table per model
//! (no `carcols`); a database of "mods" does that work, in the packs
//! archive's vehicle metadata archive (`vehicle_metadata.rpf`, 1,962
//! resourced metadata images, not ciphered; the evaluator's feed 73).
//!
//! Each image is a page directory (`schema.rs`) whose blocks hold
//! records; every record has its name's hash at `Name`. The records read
//! here, found by their structs' hashes and read by their members'
//! hashes (offsets from each image's own schema):
//!
//! ```text
//! 51019114 PRESET        Name, label 73b59518, handling (the model's name,
//!                        joaat), e89b8540 list: one mod name per slot
//! 0caef606 MOD           Name, slot, 61e1e572 list: its settings' names
//! c328e66e COLOUR        Name, GROUP, c8d27281 albedo -> PALETTE
//! 84f5099b SPECULAR      Name, GROUP, specular -> SPECULAR COLOUR
//! 1f6c6730 FINISH        Name, GROUP, db4bdec4 paint type, fe2cf67c config
//! 501ff112 RULE          Name, 178cc382 group, 662d9b79 part key,
//!                        Priority, 08615607 channel mask
//! ec982b65 TINT          Name, GROUP, 1d74b72b -> TINT COLOUR
//! 000639e9 SLOT          Name, string (its label), GROUP
//! f1379639 PALETTE       Name, colour (sRGB), c8313558 base palette row,
//!                        adb52ec3 base layer + 1, aa45174e layer-B row,
//!                        bc3d1f2b layer-B layer - 1
//! e50efcde SPECULAR COLOUR  Name, 8d7d1121 colour
//! 40f4fa58 TINT COLOUR   Name, color (absorbed), 46405b99 (let through)
//! 6225734f PART          Name, part key 662d9b79, Priority, e9bf9f2d
//!                        list: the part ids (colour0 alpha) it covers
//! 08b2439a WEAR          Name, 5f89e0d0 wear level, GROUP, 47909786
//!                        the wear-B variants allowed (bits)
//! 1b1a2e6c MATERIAL WEAR Name (a material's), edad007e list: its wear
//!                        preset per wear level, 0723c6c9 list: material
//! 78814510 SPEC          Name, 9629979a the model colour data's key (u64)
//! f14244fd MODEL COLOURS Name (u64), the model's per-part defaults
//!                        ([`model`])
//! ```
//!
//! The slot table a preset builds (which part takes which paint) is
//! [`slots`]'s.
//!
//! A colour word holds R, G, B, A in its bytes from the lowest (sRGB).
//! The join (read, feed 73 §3): a model's presets name one mod per slot;
//! a mod's settings name the palette colour, specular colour, finish and
//! tint of its colour group, and the rules that paint mesh parts with a
//! group. Which preset the title's spawner picks is not known; the
//! Assembled view offers them all, the first by default.
//!
//! Pure: [`Database::add_image`] reads one image's system segment;
//! [`find_native`] reads the archive through the native tables.

use std::collections::HashMap;
use std::path::Path;

use crate::image::{self, Segment};
use crate::rpf9::{Archive as RpfArchive, Reader};
use crate::schema::{self, Struct};

/// The records' structs, by their hashes.
pub mod record {
    pub const ROOT: u32 = 0xd25f_fb01;
    pub const PRESET: u32 = 0x5101_9114;
    pub const MOD: u32 = 0x0cae_f606;
    pub const COLOUR: u32 = 0xc328_e66e;
    pub const SPECULAR: u32 = 0x84f5_099b;
    pub const FINISH: u32 = 0x1f6c_6730;
    pub const RULE: u32 = 0x501f_f112;
    pub const TINT: u32 = 0xec98_2b65;
    pub const SLOT: u32 = 0x0006_39e9;
    pub const PALETTE: u32 = 0xf137_9639;
    pub const SPECULAR_COLOUR: u32 = 0xe50e_fcde;
    pub const TINT_COLOUR: u32 = 0x40f4_fa58;
    /// The ASSIGN setting: a colour group's paint material.
    pub const ASSIGN: u32 = 0xb943_08f5;
    /// The global tables kept as raw records ([`RawTables`](super::RawTables)).
    pub const PAINT_TYPE: u32 = 0x2b84_f07e;
    pub const MATERIAL: u32 = 0x9e4d_e959;
    pub const ROUGHNESS_SET: u32 = 0x307f_162c;
    pub const FLAKE: u32 = 0xcf98_0e6f;
    pub const WEAR_PRESET: u32 = 0xcc51_8af0;
    /// A part definition: a part key's part ids (feed 78 §11.4).
    pub const PART: u32 = 0x6225_734f;
    /// The WEAR setting: a colour group's wear level and wear-B variants.
    pub const WEAR: u32 = 0x08b2_439a;
    /// A material's wear presets by wear level (feed 78 §11.5).
    pub const MATERIAL_WEAR: u32 = 0x1b1a_2e6c;
    /// A vehicle spec (the preset's +0x10) and the model colour data it
    /// names (feed 79 §14).
    pub const SPEC: u32 = 0x7881_4510;
    pub const MODEL_COLOURS: u32 = 0xf142_44fd;
}

/// The members read, by their names' hashes (the names known spelled
/// out, the rest as stored).
///
/// These images hash their members' names in lower case
/// (`schema::hash_lower`: `Name` is stored as e6e17f14), unlike the
/// `PSIN` payloads.
pub mod member {
    use crate::schema::hash_lower;
    pub const NAME: u32 = hash_lower("Name");
    pub const SLOT: u32 = hash_lower("slot");
    pub const GROUP: u32 = hash_lower("GROUP");
    pub const COLOUR: u32 = hash_lower("colour");
    pub const COLOR: u32 = hash_lower("color");
    pub const PRIORITY: u32 = hash_lower("Priority");
    pub const SPECULAR: u32 = hash_lower("specular");
    pub const HANDLING: u32 = hash_lower("handling");
    pub const STRING: u32 = hash_lower("string");
    pub const LABEL: u32 = 0x73b5_9518;
    pub const PRESET_MODS: u32 = 0xe89b_8540;
    pub const MOD_SETTINGS: u32 = 0x61e1_e572;
    pub const ALBEDO: u32 = 0xc8d2_7281;
    pub const SECOND_ALBEDO: u32 = 0x2c89_a8d2;
    pub const PAINT_TYPE: u32 = 0xdb4b_dec4;
    /// An ASSIGN setting's paint material, its paint type and specular.
    pub const MATERIAL: u32 = hash_lower("material");
    pub const ASSIGN_PAINT_TYPE: u32 = 0xa816_7b82;
    pub const ASSIGN_SPECULAR: u32 = 0xb2e1_5619;
    pub const FINISH_CONFIG: u32 = 0xfe2c_f67c;
    pub const RULE_GROUP: u32 = 0x178c_c382;
    pub const RULE_PART: u32 = 0x662d_9b79;
    pub const RULE_CHANNELS: u32 = 0x0861_5607;
    pub const TINT: u32 = 0x1d74_b72b;
    pub const LET_THROUGH: u32 = 0x4640_5b99;
    pub const SPECULAR_COLOUR: u32 = 0x8d7d_1121;
    /// The palette colour's base palette row (-1: none, its own colour)
    /// and layer (feed 76, read from the paint writer).
    pub const BASE_ROW: u32 = 0x9bdd_4c51;
    pub const BASE_LAYER: u32 = 0x0971_4f5c;
    /// The wear-B rows and layers, variant 0 of set 0 and of set 1 (the
    /// material picks the set; feed 76).
    pub const WEAR_B_ROW_0: u32 = 0xc831_3558;
    pub const WEAR_B_LAYER_0: u32 = 0xadb5_2ec3;
    pub const WEAR_B_ROW_1: u32 = 0xaa45_174e;
    pub const WEAR_B_LAYER_1: u32 = 0xbc3d_1f2b;
    /// A COLOUR's and a SPECULAR's alternative lists (12-byte entries:
    /// a key, a colour's name, its index) and an ASSIGN's class, which
    /// keys the COLOUR's list (feed 78 §11.5).
    pub const COLOUR_ALTERNATIVES: u32 = 0xc843_40c4;
    pub const SPECULAR_ALTERNATIVES: u32 = 0x413f_da43;
    pub const ASSIGN_CLASS: u32 = 0x4339_4f02;
    /// A SPECULAR's second colour (the base where named).
    pub const SECOND_SPECULAR: u32 = 0xb2e1_5619;
    /// A part definition's part key and part ids.
    pub const PART_KEY: u32 = 0x662d_9b79;
    pub const PART_IDS: u32 = 0xe9bf_9f2d;
    /// The WEAR setting's level and allowed variants.
    pub const WEAR_LEVEL: u32 = 0x5f89_e0d0;
    pub const WEAR_VARIANTS: u32 = 0x4790_9786;
    /// A material wear record's wear presets and materials by level.
    pub const WEAR_PRESETS: u32 = 0xedad_007e;
    pub const WEAR_MATERIALS: u32 = 0x0723_c6c9;
    /// The stored table indices: a COLOUR's second colour's and albedo's,
    /// a SPECULAR's second's and own, a FINISH's paint type's (the title
    /// keeps these for COLOUR, SPECULAR and FINISH, feed 79 §13.8).
    pub const SECOND_INDEX: u32 = 0x2cf9_98b1;
    pub const ALBEDO_INDEX: u32 = 0xe29a_99a3;
    pub const SECOND_SPECULAR_INDEX: u32 = 0x96d2_4ddf;
    pub const SPECULAR_INDEX: u32 = 0x6cef_9d0b;
    pub const PAINT_TYPE_INDEX: u32 = 0xd7d0_0ba3;
    /// A preset's vehicle spec, and the spec's model colour data key.
    pub const PRESET_SPEC: u32 = 0x7204_a391;
    pub const COLOUR_DATA: u32 = 0x9629_979a;
}

/// The labels of the slots the body colours and the windows' tint are
/// chosen in (as the slot records state them).
pub const BODY_SLOTS: [&str; 5] = ["Primary Body Colour", "Secondary Body Colour", "Tertiary Body Colour", "Quaternary Body Colour", "Quinary Body Colour"];
pub const WINDOW_TINT_SLOT: &str = "TINT 1 COLOR";

/// A colour word as RGBA bytes.
pub fn rgba(word: u32) -> [u8; 4] {
    word.to_le_bytes()
}

/// An sRGB byte as linear light.
pub fn linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// A colour word's red, green and blue as linear light.
pub fn linear_rgb(word: u32) -> [f32; 3] {
    let [r, g, b, _] = rgba(word);
    [linear(r), linear(g), linear(b)]
}

/// A palette colour (`PALETTE`).
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub name: u32,
    /// The colour word (sRGB).
    pub colour: u32,
    /// The palette texture's base row and layer (-1: none, the colour
    /// word is the paint's own; feed 76, read from the paint writer).
    pub base_row: i32,
    pub base_layer: i8,
    /// The wear-B rows and layers of variant 0 of its two sets (the
    /// material chooses the set; the other variants and the wear-B
    /// colours stay in `raw`, +0x24.. and +0x40..).
    pub wear_b_rows: [i32; 2],
    pub wear_b_layers: [i8; 2],
    pub raw: Vec<u8>,
}

/// A colour record of one word (`SPECULAR COLOUR`), or a tint colour
/// (`TINT COLOUR`: the word absorbed, and the one let through).
#[derive(Debug, Clone, PartialEq)]
pub struct Colour {
    pub name: u32,
    pub colour: u32,
    /// A tint's light let through (0 for other colours).
    pub let_through: u32,
    pub raw: Vec<u8>,
}

/// A slot: its label (`Primary Body Colour`, `TINT 1 COLOR`, ...) and
/// group.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub name: u32,
    pub label: String,
    pub group: u32,
}

/// A mod: one choice for one slot, and its settings' names.
#[derive(Debug, Clone, PartialEq)]
pub struct Mod {
    pub name: u32,
    pub slot: u32,
    pub settings: Vec<u32>,
    pub raw: Vec<u8>,
}

/// A setting of a mod, by its struct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// The colour group's albedo and second colour (palette names), and
    /// the palette table index the title takes (the second's where it is
    /// named, else the albedo's).
    Colour { group: u32, albedo: u32, second: u32, index: u16 },
    /// Its specular colour's name, and a second one (the base where
    /// named, feed 78 §11.5).
    Specular { group: u32, specular: u32, second: u32, index: u16 },
    /// Its paint type, finish config and the paint type's stored index.
    Finish { group: u32, paint_type: u32, config: u32, index: u16 },
    /// A colour group painting a mesh part key, at a priority, on the
    /// channels of the mask.
    Rule { group: u32, part: u32, priority: i32, channels: u8 },
    /// A tint colour's name.
    Tint { group: u32, tint: u32 },
    /// Its paint material, second colour, paint type and specular
    /// (names into the raw tables; 0 for none), and its class (which
    /// keys a COLOUR's alternatives).
    Assign { group: u32, material: u32, second: u32, paint_type: u32, specular: u32, class: u32 },
    /// The colour group's wear level and the wear-B variants it allows
    /// (bits 0 to 2).
    Wear { group: u32, level: u8, variants: u8 },
}

/// A setting record: its setting and bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingRecord {
    pub name: u32,
    pub setting: Setting,
    /// A COLOUR's or SPECULAR's alternatives: (key, colour name, stored
    /// table index), the key an ASSIGN's class or a FINISH's config.
    pub alternatives: Vec<(u32, u32, u16)>,
    pub raw: Vec<u8>,
}

/// A part definition: the part ids (a vertex's first colour stream's
/// alpha, 0 to 255) a part key covers, at a priority.
#[derive(Debug, Clone, PartialEq)]
pub struct PartDefinition {
    pub name: u32,
    pub key: u32,
    pub priority: i8,
    pub parts: Vec<u8>,
}

/// A vehicle preset: the model it is for and one mod per slot.
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub name: u32,
    pub label: u32,
    /// The model's name hash (lower case, `schema::hash_lower`).
    pub model: u32,
    pub mods: Vec<u32>,
    /// The swatch colour the shop shows (`colour`).
    pub swatch: u32,
    /// Its vehicle spec's name (which names the model colour data).
    pub spec: u32,
    pub raw: Vec<u8>,
}

/// What a preset resolves to: the body colours of the five colour slots
/// (palette records), their specular colours, the windows' tint and the
/// rules that say which group paints which part.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PresetColours {
    pub body: [Option<Palette>; 5],
    pub specular: [Option<u32>; 5],
    /// Each body slot's paint type, finish config and material.
    pub paint: [SlotPaint; 5],
    pub window_tint: Option<Colour>,
    pub rules: Vec<Setting>,
}

/// A body slot's paint as the preset's FINISH and ASSIGN settings name
/// it (those of the slot's colour group, from any of its mods):
/// names (hashes) into [`RawTables`], `None` where no setting names one
/// (a missing paint type is the material's default, its +0x30).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SlotPaint {
    /// The FINISH setting's paint type (`PAINT_TYPE`) and config.
    pub paint_type: Option<u32>,
    pub config: Option<u32>,
    /// The ASSIGN setting's material (`MATERIAL`) and its paint type.
    pub material: Option<u32>,
    pub material_paint_type: Option<u32>,
}

/// The global tables the paint writer reads, each record whole (its
/// name hash at +8), by name; their meaning is the paint writer's
/// (`look/paint`), not read here.
#[derive(Debug, Clone, Default)]
pub struct RawTables {
    pub paint_types: HashMap<u32, Vec<u8>>,
    pub materials: HashMap<u32, Vec<u8>>,
    pub roughness_sets: HashMap<u32, Vec<u8>>,
    /// The flake and anisotropy records (`FLAKE`, inferred meaning).
    pub flakes: HashMap<u32, Vec<u8>>,
    pub wear_presets: HashMap<u32, Vec<u8>>,
}

impl RawTables {
    /// The table records of struct `kind` go in.
    fn table(&mut self, kind: u32) -> Option<&mut HashMap<u32, Vec<u8>>> {
        Some(match kind {
            record::PAINT_TYPE => &mut self.paint_types,
            record::MATERIAL => &mut self.materials,
            record::ROUGHNESS_SET => &mut self.roughness_sets,
            record::FLAKE => &mut self.flakes,
            record::WEAR_PRESET => &mut self.wear_presets,
            _ => return None,
        })
    }
}

/// The records of the vehicle metadata, by name; the first record of a
/// name read is kept (the aggregate images repeat the others').
#[derive(Debug, Clone, Default)]
pub struct Database {
    pub presets: Vec<Preset>,
    preset_names: HashMap<u32, usize>,
    pub mods: HashMap<u32, Mod>,
    pub settings: HashMap<u32, SettingRecord>,
    pub slots: HashMap<u32, Slot>,
    pub palettes: HashMap<u32, Palette>,
    pub speculars: HashMap<u32, Colour>,
    pub tints: HashMap<u32, Colour>,
    pub tables: RawTables,
    pub parts: HashMap<u32, PartDefinition>,
    /// A material's wear presets by wear level, by the material's name.
    pub material_wears: HashMap<u32, [u32; WEAR_LEVELS]>,
    /// A material's materials by wear level (0 none), by its name.
    pub wear_materials: HashMap<u32, [u32; WEAR_LEVELS]>,
    /// A vehicle spec's model colour data key, by the spec's name.
    pub specs: HashMap<u32, u64>,
    /// The model colour data by key ([`model`]).
    pub model_colours: HashMap<u64, model::ModelColours>,
    /// The global tables' names in their order (a stored index is a
    /// place in these: feed 76 §10.2, MEASURED).
    pub order: model::TableOrder,
    /// Images read.
    pub images: usize,
}

/// A record's members by the image's schema.
struct Fields<'a> {
    system: &'a [u8],
    described: &'a Struct,
    at: usize,
}

impl Fields<'_> {
    fn offset(&self, name: u32) -> Option<usize> {
        self.described.member_offset(name).map(|o| self.at + o)
    }

    fn word(&self, name: u32) -> u32 {
        self.offset(name).and_then(|o| self.system.get(o..o + 4)).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or_default()))
    }

    fn int(&self, name: u32) -> i32 {
        self.word(name) as i32
    }

    fn byte(&self, name: u32) -> u8 {
        self.offset(name).and_then(|o| self.system.get(o)).copied().unwrap_or(0)
    }

    /// The hashes of the list member `name`.
    fn hashes(&self, name: u32) -> Vec<u32> {
        let Some((_, start, count)) = self.offset(name).and_then(|o| schema::list_at(self.system, o)) else {
            return Vec::new();
        };
        (0..count).filter_map(|k| self.system.get(start + 4 * k..start + 4 * k + 4)).map(|b| u32::from_le_bytes(b.try_into().unwrap_or_default())).collect()
    }

    /// The string member `name`: up to 15 bytes in place (the last byte
    /// 0x80 and the length), else a reference and a 16-bit length
    /// (read off the slot records).
    fn text(&self, name: u32) -> String {
        let Some(bytes) = self.offset(name).and_then(|o| self.system.get(o..o + 16)) else {
            return String::new();
        };
        let text = if bytes[15] & 0x80 != 0 {
            bytes.get(..usize::from(bytes[15] & 0x7f)).unwrap_or_default()
        } else {
            let reference = u64::from_le_bytes(bytes[..8].try_into().unwrap_or_default());
            let length = usize::from(u16::from_le_bytes([bytes[8], bytes[9]]));
            schema::reference(self.system, reference).and_then(|(_, at)| self.system.get(at..at + length)).unwrap_or_default()
        };
        String::from_utf8_lossy(text).trim_end_matches('\0').to_owned()
    }

    /// The `size`-byte elements of the list member `name`.
    fn elements(&self, name: u32, size: usize) -> Vec<&[u8]> {
        let Some((_, start, count)) = self.offset(name).and_then(|o| schema::list_at(self.system, o)) else {
            return Vec::new();
        };
        (0..count).filter_map(|k| self.system.get(start + size * k..start + size * (k + 1))).collect()
    }

    /// The (key, colour name, index) entries of an alternatives list.
    fn alternatives(&self, name: u32) -> Vec<(u32, u32, u16)> {
        self.elements(name, ALTERNATIVE_BYTES).iter().map(|e| (word_at(e, 0), word_at(e, 4), u16::from_le_bytes([e[8], e[9]]))).collect()
    }

    fn short(&self, name: u32) -> u16 {
        self.offset(name).and_then(|o| self.system.get(o..o + 2)).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
    }

    fn long(&self, name: u32) -> u64 {
        self.offset(name).and_then(|o| self.system.get(o..o + 8)).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap_or_default()))
    }

    fn raw(&self) -> Vec<u8> {
        self.system.get(self.at..self.at + self.described.size as usize).map(<[u8]>::to_vec).unwrap_or_default()
    }

    fn name(&self) -> u32 {
        self.word(member::NAME)
    }
}

/// The setting a record of struct `kind` holds.
fn setting(kind: u32, f: &Fields) -> Option<Setting> {
    let group = f.word(member::GROUP);
    Some(match kind {
        record::COLOUR => {
            let second = f.word(member::SECOND_ALBEDO);
            let index = if second != 0 { f.short(member::SECOND_INDEX) } else { f.short(member::ALBEDO_INDEX) };
            Setting::Colour { group, albedo: f.word(member::ALBEDO), second, index }
        }
        record::SPECULAR => {
            let second = f.word(member::SECOND_SPECULAR);
            let index = if second != 0 { f.short(member::SECOND_SPECULAR_INDEX) } else { f.short(member::SPECULAR_INDEX) };
            Setting::Specular { group, specular: f.word(member::SPECULAR), second, index }
        }
        record::FINISH => Setting::Finish { group, paint_type: f.word(member::PAINT_TYPE), config: f.word(member::FINISH_CONFIG), index: f.short(member::PAINT_TYPE_INDEX) },
        record::RULE => Setting::Rule { group: f.word(member::RULE_GROUP), part: f.word(member::RULE_PART), priority: f.int(member::PRIORITY), channels: f.byte(member::RULE_CHANNELS) },
        record::TINT => Setting::Tint { group, tint: f.word(member::TINT) },
        record::ASSIGN => Setting::Assign {
            group,
            material: f.word(member::MATERIAL),
            second: f.word(member::SECOND_ALBEDO),
            paint_type: f.word(member::ASSIGN_PAINT_TYPE),
            specular: f.word(member::ASSIGN_SPECULAR),
            class: f.word(member::ASSIGN_CLASS),
        },
        record::WEAR => Setting::Wear { group, level: f.byte(member::WEAR_LEVEL), variants: f.byte(member::WEAR_VARIANTS) },
        _ => return None,
    })
}

impl Database {
    /// Adds the records of one image's system segment (a page
    /// directory); nothing for other bytes.
    pub fn add_image(&mut self, system: &[u8]) {
        let (Some(structs), Some(blocks)) = (schema::structs_in(system), image::blocks_in(system)) else {
            return;
        };
        self.images += 1;
        for block in blocks.iter().filter(|b| b.segment == Segment::System) {
            let Some(described) = structs.iter().find(|s| s.name == block.kind).filter(|s| s.size > 0) else {
                continue;
            };
            let size = described.size as usize;
            let records: Vec<Fields> = (0..block.size as usize / size).map(|k| Fields { system, described, at: block.offset + k * size }).collect();
            self.order.offer(block.kind, &records);
            for f in &records {
                self.add_record(f);
            }
        }
    }

    fn add_record(&mut self, f: &Fields) {
        let name = f.name();
        match f.described.name {
            record::PRESET if !self.preset_names.contains_key(&name) => {
                self.preset_names.insert(name, self.presets.len());
                let preset = Preset {
                    name,
                    label: f.word(member::LABEL),
                    model: f.word(member::HANDLING),
                    mods: f.hashes(member::PRESET_MODS),
                    swatch: f.word(member::COLOUR),
                    spec: f.word(member::PRESET_SPEC),
                    raw: f.raw(),
                };
                self.presets.push(preset);
            }
            record::MOD => {
                self.mods.entry(name).or_insert_with(|| Mod { name, slot: f.word(member::SLOT), settings: f.hashes(member::MOD_SETTINGS), raw: f.raw() });
            }
            record::SLOT => {
                self.slots.entry(name).or_insert_with(|| Slot { name, label: f.text(member::STRING), group: f.word(member::GROUP) });
            }
            record::PALETTE => {
                self.palettes.entry(name).or_insert_with(|| Palette {
                    name,
                    colour: f.word(member::COLOUR),
                    base_row: f.int(member::BASE_ROW),
                    base_layer: f.byte(member::BASE_LAYER) as i8,
                    wear_b_rows: [f.int(member::WEAR_B_ROW_0), f.int(member::WEAR_B_ROW_1)],
                    wear_b_layers: [f.byte(member::WEAR_B_LAYER_0) as i8, f.byte(member::WEAR_B_LAYER_1) as i8],
                    raw: f.raw(),
                });
            }
            record::SPECULAR_COLOUR => {
                self.speculars.entry(name).or_insert_with(|| Colour { name, colour: f.word(member::SPECULAR_COLOUR), let_through: 0, raw: f.raw() });
            }
            record::TINT_COLOUR => {
                self.tints.entry(name).or_insert_with(|| Colour { name, colour: f.word(member::COLOR), let_through: f.word(member::LET_THROUGH), raw: f.raw() });
            }
            record::PART => {
                let priority = f.byte(member::PRIORITY) as i8;
                let parts = f.elements(member::PART_IDS, 1).iter().map(|e| e[0]).collect();
                self.parts.entry(name).or_insert_with(|| PartDefinition { name, key: f.word(member::PART_KEY), priority, parts });
            }
            record::SPEC => {
                self.specs.entry(name).or_insert_with(|| f.long(member::COLOUR_DATA));
            }
            record::MODEL_COLOURS => {
                let key = f.long(member::NAME);
                if let std::collections::hash_map::Entry::Vacant(slot) = self.model_colours.entry(key) {
                    slot.insert(model::ModelColours::read(f));
                }
            }
            record::MATERIAL_WEAR => {
                let by_level = |list: Vec<u32>| -> [u32; WEAR_LEVELS] { std::array::from_fn(|level| list.get(level).copied().unwrap_or(0)) };
                self.material_wears.entry(name).or_insert_with(|| by_level(f.hashes(member::WEAR_PRESETS)));
                self.wear_materials.entry(name).or_insert_with(|| by_level(f.hashes(member::WEAR_MATERIALS)));
            }
            kind => {
                if let Some(table) = self.tables.table(kind) {
                    table.entry(name).or_insert_with(|| f.raw());
                } else if let Some(setting) = setting(kind, f) {
                    let alternatives = match kind {
                        record::COLOUR => f.alternatives(member::COLOUR_ALTERNATIVES),
                        record::SPECULAR => f.alternatives(member::SPECULAR_ALTERNATIVES),
                        _ => Vec::new(),
                    };
                    self.settings.entry(name).or_insert_with(|| SettingRecord { name, setting, alternatives, raw: f.raw() });
                }
            }
        }
    }

    /// The presets of the model named `name` (its name's lower-case
    /// hash), in the order read.
    pub fn presets_for(&self, model: u32) -> Vec<&Preset> {
        self.presets.iter().filter(|p| p.model == model).collect()
    }

    /// The label of the slot mod `m` is chosen in.
    fn slot_label(&self, m: &Mod) -> Option<&str> {
        self.slots.get(&m.slot).map(|s| s.label.as_str())
    }

    /// What `preset` resolves to.
    pub fn resolve(&self, preset: &Preset) -> PresetColours {
        let mut out = PresetColours::default();
        let mods: Vec<&Mod> = preset.mods.iter().filter_map(|name| self.mods.get(name)).collect();
        // The colour groups the body slots' colours paint: a finish or
        // material chosen in another slot reaches a body slot by group.
        let mut groups: HashMap<u32, usize> = HashMap::new();
        for m in &mods {
            let label = self.slot_label(m).unwrap_or_default();
            let body = BODY_SLOTS.iter().position(|s| s.eq_ignore_ascii_case(label));
            for setting in m.settings.iter().filter_map(|s| self.settings.get(s)).map(|s| s.setting) {
                if let (Setting::Colour { group, .. }, Some(k)) = (setting, body) {
                    groups.entry(group).or_insert(k);
                }
                self.apply(&mut out, setting, body, label);
            }
        }
        for setting in mods.iter().flat_map(|m| m.settings.iter()).filter_map(|s| self.settings.get(s)).map(|s| s.setting) {
            apply_paint(&mut out.paint, setting, &groups);
        }
        out
    }

    /// Adds `setting` of a mod chosen in the slot labelled `label` (body
    /// slot `body`, if one) to `out`; the first of each kept.
    fn apply(&self, out: &mut PresetColours, setting: Setting, body: Option<usize>, label: &str) {
        match (setting, body) {
            (Setting::Colour { albedo, .. }, Some(k)) => out.body[k] = out.body[k].take().or_else(|| self.palettes.get(&albedo).cloned()),
            (Setting::Specular { specular, .. }, Some(k)) => out.specular[k] = out.specular[k].or_else(|| self.speculars.get(&specular).map(|c| c.colour)),
            (Setting::Tint { tint, .. }, _) if label.eq_ignore_ascii_case(WINDOW_TINT_SLOT) => out.window_tint = self.tints.get(&tint).cloned(),
            (rule @ Setting::Rule { .. }, _) => out.rules.push(rule),
            _ => {}
        }
    }
}

/// Adds a FINISH or ASSIGN setting to the body slot whose colour group
/// it paints (`groups`: a group to its body slot); the first of each kept.
fn apply_paint(paint: &mut [SlotPaint; 5], setting: Setting, groups: &HashMap<u32, usize>) {
    match setting {
        Setting::Finish { group, paint_type, config, .. } => {
            if let Some(slot) = groups.get(&group).map(|&k| &mut paint[k]) {
                slot.paint_type = slot.paint_type.or(named(paint_type));
                slot.config = slot.config.or(named(config));
            }
        }
        Setting::Assign { group, material, paint_type, .. } => {
            if let Some(slot) = groups.get(&group).map(|&k| &mut paint[k]) {
                slot.material = slot.material.or(named(material));
                slot.material_paint_type = slot.material_paint_type.or(named(paint_type));
            }
        }
        _ => {}
    }
}

/// Wear levels a material's wear record names a preset for.
pub const WEAR_LEVELS: usize = 6;

/// Bytes of an alternatives list's entry: key, colour name, index.
const ALTERNATIVE_BYTES: usize = 12;

fn word_at(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A name hash, `None` for 0 (no record named).
fn named(name: u32) -> Option<u32> {
    (name != 0).then_some(name)
}

/// The native table's extension of metadata members, and a member count
/// below which an archive is not the vehicle metadata.
const METADATA: &str = "#mt";
const FEWEST_MEMBERS: usize = 100;

/// What the cache folder keeps of which archive member it was.
const FOUND: crate::cachekey::FoundItem = crate::cachekey::FoundItem { ending: "vehiclemetadata", magic: *b"VGVEHMD1" };

/// The system segment of resourced metadata member `slot`.
fn system_of(archive: &RpfArchive, slot: usize) -> Option<Vec<u8>> {
    let entry = archive.entries().get(slot)?;
    let (system, _) = entry.resource_parts()?;
    if entry.type_extension() != METADATA {
        return None;
    }
    let mut bytes = Vec::with_capacity(system as usize);
    archive.copy_to(slot, &mut bytes).ok()?;
    bytes.truncate(system as usize);
    Some(bytes)
}

/// Whether nested archive `slot` of `packs` is the vehicle metadata: many
/// metadata members, the first of the root's struct.
fn metadata_archive(packs: &RpfArchive, slot: usize) -> Option<RpfArchive> {
    if !packs.entries().get(slot)?.is_archive() {
        return None;
    }
    let child = packs.open_child(slot).ok()?;
    if child.entries().len() < FEWEST_MEMBERS {
        return None;
    }
    let first = (0..child.entries().len()).find_map(|s| system_of(&child, s))?;
    schema::structs_in(&first)?.iter().any(|s| s.name == record::ROOT).then_some(child)
}

/// The vehicle metadata among the nested archives of the packs archive
/// at `path`, read through the native tables of the reader's workspace
/// `workspace`; which nested archive it was is kept under `cache`.
pub fn find_native(cache: &Path, workspace: &Path, path: &Path) -> Option<Database> {
    let reader = Reader::open(workspace).ok()?;
    let packs = reader.archive_at(path).ok()?;
    let count = packs.entries().len();
    let cached = crate::cachekey::found_item(cache, path, FOUND, count).and_then(|slot| Some((slot, metadata_archive(&packs, slot)?)));
    let (slot, archive) = cached.or_else(|| (0..count).find_map(|slot| Some((slot, metadata_archive(&packs, slot)?))))?;
    crate::cachekey::keep_found_item(cache, path, FOUND, count, slot);
    let mut database = Database::default();
    for member in 0..archive.entries().len() {
        if let Some(system) = system_of(&archive, member) {
            database.add_image(&system);
        }
    }
    Some(database)
}

/// The name hash the title stores for text `name` in these records (the
/// one-at-a-time hash of its lower case, as the preset's model).
pub fn key(name: &str) -> u32 {
    schema::hash_lower(name)
}

pub mod model;
pub mod slots;

#[cfg(test)]
mod tests;

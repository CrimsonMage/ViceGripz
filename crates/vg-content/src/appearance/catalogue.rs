//! The characters' catalogue: which outfits a ped model may wear, what
//! an outfit is made of, and what each piece carries (the evaluator's
//! feed 64, "the character -> appearance join", J1; READ from the
//! schemas and the title's code, offsets below).
//!
//! - **Model info** (`eb66d086`, 384 bytes, one plain payload of the
//!   packs' archive): +0 the asset key of the model's name, +8 the
//!   one-at-a-time hash of that name in lower case, +16 the asset key of
//!   the body skeleton it is posed on (`ambient_malebody`, ...: measured,
//!   the keys of those names).
//! - **Choices** (one plain payload: a map by the model name's hash of
//!   arrays of `a5ea6310`, 32 bytes): +0 the choice's name hash, +4 an
//!   outfit's key, +8 an array of u32, +24 a flag byte, +28 a scale.
//! - **Outfit** (`a9d57751`, 80 bytes): +0 key, +4 parent, +8 a property
//!   map, +32 a weight map, +56 an array of 8-byte parts (+0 an item's or
//!   another outfit's key, +4 the item state worn), +72 a second key,
//!   +76 a scale.
//! - **Item** (`f795e8ba`, 88 bytes): +0 key, +4 parent (an item takes
//!   what it lacks from its parents, nearest first), +8 an array of
//!   184-byte states, +24 its category's hash (`heads`, `eyes`, `hair`,
//!   `haircolor`, ...), +28 a hash, +32..+35 four bytes, +36 a hash, +40
//!   a property map, +64 a weight map.
//! - **Item state** (`37e52277`, 184 bytes): +0 key, +4 a word, +8 the
//!   asset (four asset keys: the drawable, the albedo, the normal map,
//!   the material: the wardrobe's `Asset`), +64 a hash, +160 a property
//!   map.
//!
//! The outfits and items lie in the packs' plain payloads (a few
//! thousand) and in its page directories (some 42,000 outfits and
//! 297,000 items, measured); both are read the same way (`records.rs`).

use std::collections::HashMap;

use super::records::{self, Properties, Records, Weights};

/// The struct types read, by their names' hashes, and their sizes.
pub const MODEL_INFO: u32 = 0xeb66_d086;
pub const MODEL_INFO_SIZE: usize = 384;
pub const CHOICE: u32 = 0xa5ea_6310;
pub const CHOICE_SIZE: usize = 32;
pub const OUTFIT: u32 = 0xa9d5_7751;
pub const OUTFIT_SIZE: usize = 80;
pub const ITEM: u32 = 0xf795_e8ba;
pub const ITEM_SIZE: usize = 88;
pub const ITEM_STATE_SIZE: usize = 184;

/// Offsets in a model info record.
mod model_at {
    pub const ASSET: usize = 0;
    pub const NAME: usize = 8;
    pub const BODY: usize = 16;
}

/// Offsets in a choice record.
mod choice_at {
    pub const NAME: usize = 0;
    pub const OUTFIT: usize = 4;
    pub const WORDS: usize = 8;
    pub const FLAG: usize = 24;
    pub const SCALE: usize = 28;
}

/// The map of choices: its entries (the payload's local struct with a
/// `Key` and an `Item`) are 24 bytes, the model name's hash at +0 and
/// the array of choices at +8.
const CHOICE_ENTRY_KEY: usize = 0;
const CHOICE_ENTRY_ARRAY: usize = 8;

/// Offsets in an outfit record.
mod outfit_at {
    pub const KEY: usize = 0;
    pub const PARENT: usize = 4;
    pub const PROPERTIES: usize = 8;
    pub const WEIGHTS: usize = 32;
    pub const PARTS: usize = 56;
    pub const SECOND_KEY: usize = 72;
    pub const SCALE: usize = 76;
    /// The bytes of a part: the key, then the state.
    pub const PART: usize = 8;
}

/// Offsets in an item record.
mod item_at {
    pub const KEY: usize = 0;
    pub const PARENT: usize = 4;
    pub const STATES: usize = 8;
    pub const CATEGORY: usize = 24;
    pub const WORD_28: usize = 28;
    pub const BYTES_32: usize = 32;
    pub const WORD_36: usize = 36;
    pub const PROPERTIES: usize = 40;
    pub const WEIGHTS: usize = 64;
}

/// Offsets in an item state record.
mod state_at {
    pub const KEY: usize = 0;
    pub const WORD_4: usize = 4;
    pub const DRAWABLE: usize = 8;
    pub const ALBEDO: usize = 16;
    pub const NORMAL: usize = 24;
    pub const MATERIAL: usize = 32;
    pub const WORD_64: usize = 64;
    pub const PROPERTIES: usize = 160;
}

/// A ped model's info: the keys it is known by and its body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelInfo {
    /// The asset key of the model's name (`wardrobe::asset_key`).
    pub asset: u64,
    /// The hash of the name (`schema::hash_lower`).
    pub name: u32,
    /// The asset key of its body skeleton's name.
    pub body: u64,
}

/// One outfit a model may wear.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub name: u32,
    pub outfit: u32,
    /// The array at +8 (u32 each, meaning not traced).
    pub words: Vec<u32>,
    pub flag: u8,
    pub scale: f32,
}

/// A part of an outfit: an item (or another outfit) and the state worn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub key: u32,
    pub state: u32,
}

/// An outfit.
#[derive(Debug, Clone, PartialEq)]
pub struct Outfit {
    pub key: u32,
    pub parent: u32,
    pub properties: Properties,
    pub weights: Weights,
    pub parts: Vec<Part>,
    pub second_key: u32,
    pub scale: f32,
}

/// One state of an item: what is drawn and its own properties.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemState {
    pub key: u32,
    pub word_4: u32,
    /// The asset keys of the drawable, the albedo, the normal map and the
    /// material (0 none: a head's, eyes' and hair's states name none).
    pub drawable: u64,
    pub albedo: u64,
    pub normal: u64,
    pub material: u64,
    pub word_64: u32,
    pub properties: Properties,
}

/// A catalogue item.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub key: u32,
    pub parent: u32,
    pub states: Vec<ItemState>,
    pub category: u32,
    pub word_28: u32,
    pub bytes_32: [u8; 4],
    pub word_36: u32,
    pub properties: Properties,
    pub weights: Weights,
}

/// What the catalogue holds, by key.
#[derive(Debug, Default)]
pub struct Catalogue {
    /// Model infos by the model name's hash.
    pub models: HashMap<u32, ModelInfo>,
    /// Each model's choices by the model name's hash, in the file's order.
    pub choices: HashMap<u32, Vec<Choice>>,
    pub outfits: HashMap<u32, Outfit>,
    pub items: HashMap<u32, Item>,
}

impl Catalogue {
    /// Adds what a plain payload or a directory holds (a record kept
    /// once: the first read stays).
    pub fn add(&mut self, records: &dyn Records) {
        for at in records::instances(records, MODEL_INFO, MODEL_INFO_SIZE) {
            let info = ModelInfo { asset: records::u64_at(records, at + model_at::ASSET), name: records::u32_at(records, at + model_at::NAME), body: records::u64_at(records, at + model_at::BODY) };
            self.models.entry(info.name).or_insert(info);
        }
        self.add_choices(records);
        for at in records::instances(records, OUTFIT, OUTFIT_SIZE) {
            let outfit = read_outfit(records, at);
            self.outfits.entry(outfit.key).or_insert(outfit);
        }
        for at in records::instances(records, ITEM, ITEM_SIZE) {
            let item = read_item(records, at);
            self.items.entry(item.key).or_insert(item);
        }
    }

    /// The choices' map: the entries of the struct whose array holds
    /// choices (found as the arrays that lead to choice records).
    fn add_choices(&mut self, records: &dyn Records) {
        if records.size_of(CHOICE) != Some(CHOICE_SIZE) {
            return;
        }
        let choice_blocks = records.blocks_of(CHOICE);
        let in_choices = |at: usize| choice_blocks.iter().any(|&(start, bytes)| (start..start + bytes).contains(&at));
        for (start, bytes) in records.blocks_of(MAP_ENTRY) {
            for entry in (0..bytes / MAP_ENTRY_SIZE).map(|k| start + k * MAP_ENTRY_SIZE) {
                let model = records::u32_at(records, entry + CHOICE_ENTRY_KEY);
                let list = records::array(records, entry + CHOICE_ENTRY_ARRAY, CHOICE_SIZE);
                if model == 0 || list.is_empty() || !list.iter().all(|&at| in_choices(at)) {
                    continue;
                }
                let read = list.into_iter().map(|at| read_choice(records, at)).collect();
                self.choices.entry(model).or_insert(read);
            }
        }
    }

    /// The item or outfit `key` is, if either.
    pub fn knows(&self, key: u32) -> bool {
        self.outfits.contains_key(&key) || self.items.contains_key(&key)
    }

    /// The model infos' count, the choices', the outfits' and the items'.
    pub fn counts(&self) -> [usize; 4] {
        [self.models.len(), self.choices.values().map(Vec::len).sum(), self.outfits.len(), self.items.len()]
    }
}

/// The type of a map's entries in a plain payload (a local struct: the
/// first one, `0x100`), and the size of the choices' map's entries.
const MAP_ENTRY: u32 = 0x100;
const MAP_ENTRY_SIZE: usize = 24;

fn read_choice(records: &dyn Records, at: usize) -> Choice {
    Choice {
        name: records::u32_at(records, at + choice_at::NAME),
        outfit: records::u32_at(records, at + choice_at::OUTFIT),
        words: records::array(records, at + choice_at::WORDS, 4).into_iter().map(|v| records::u32_at(records, v)).collect(),
        flag: records::u8_at(records, at + choice_at::FLAG),
        scale: records::f32_at(records, at + choice_at::SCALE),
    }
}

fn read_outfit(records: &dyn Records, at: usize) -> Outfit {
    let parts = records::array(records, at + outfit_at::PARTS, outfit_at::PART).into_iter().map(|p| Part { key: records::u32_at(records, p), state: records::u32_at(records, p + 4) });
    Outfit {
        key: records::u32_at(records, at + outfit_at::KEY),
        parent: records::u32_at(records, at + outfit_at::PARENT),
        properties: records::properties(records, at + outfit_at::PROPERTIES),
        weights: records::weights(records, at + outfit_at::WEIGHTS),
        parts: parts.collect(),
        second_key: records::u32_at(records, at + outfit_at::SECOND_KEY),
        scale: records::f32_at(records, at + outfit_at::SCALE),
    }
}

fn read_state(records: &dyn Records, at: usize) -> ItemState {
    ItemState {
        key: records::u32_at(records, at + state_at::KEY),
        word_4: records::u32_at(records, at + state_at::WORD_4),
        drawable: records::u64_at(records, at + state_at::DRAWABLE),
        albedo: records::u64_at(records, at + state_at::ALBEDO),
        normal: records::u64_at(records, at + state_at::NORMAL),
        material: records::u64_at(records, at + state_at::MATERIAL),
        word_64: records::u32_at(records, at + state_at::WORD_64),
        properties: records::properties(records, at + state_at::PROPERTIES),
    }
}

fn read_item(records: &dyn Records, at: usize) -> Item {
    Item {
        key: records::u32_at(records, at + item_at::KEY),
        parent: records::u32_at(records, at + item_at::PARENT),
        states: records::array(records, at + item_at::STATES, ITEM_STATE_SIZE).into_iter().map(|s| read_state(records, s)).collect(),
        category: records::u32_at(records, at + item_at::CATEGORY),
        word_28: records::u32_at(records, at + item_at::WORD_28),
        bytes_32: std::array::from_fn(|k| records::u8_at(records, at + item_at::BYTES_32 + k)),
        word_36: records::u32_at(records, at + item_at::WORD_36),
        properties: records::properties(records, at + item_at::PROPERTIES),
        weights: records::weights(records, at + item_at::WEIGHTS),
    }
}

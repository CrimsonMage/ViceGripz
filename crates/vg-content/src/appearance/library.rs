//! The character appearance library: a plain payload of the data
//! archive (the evaluator's "data.rpf root payload 471", READ: its root
//! struct `aa11a32d`, 248 bytes, holds four groups the title's managers
//! own: "Skin Tones", "Skin Layer Presets", "Hair Bedding" and "Eye
//! Presets", named in the executable). Every record is keyed by the
//! one-at-a-time hash of its name (lower case), which is what an
//! appearance bag's values are (`bag.rs`). Texture ids are the texture
//! databases' (most in `peds_loose.ttpf`, measured by the evaluator).
//!
//! Records read (type hash, size; offsets READ from the schema, roles
//! from the managers and the joins, partly inferred where marked):
//!
//! | record | type | size | what |
//! |---|---|---|---|
//! | skin tone | `27a7a4ef` | 80 | +16 a colour (3 floats), +32 the base tone's name, +36 three offsets |
//! | base tone | `24526cbf` | 176 | +16 a colour (3 floats), the rest kept raw |
//! | layer preset | `8a641355` | 88 | +56 an array of entries, +72 name, +80 its category |
//! | layer entry | `9b5a0392` | 128 | +0 three ARGB words, +24 a texture, +48 uv scale, +104 a mask layer's name, +108 opacity, +116 layer type, +117 enable |
//! | mask layer | `aa690696` | 96 | +0 a mask texture (BC4), +72 name, +76 a colour layer's name, +80 saturation, +92 mode, +93 category |
//! | colour layer | `18a74dd2` | 176 | +0/+16/+32 three textures (BC1), +96 three ARGB words, +116 name, +120 saturation, +140 tint, +164 metallic, +168 mode |
//! | hair bedding | `1e875c1c` | 256 | +0 name, four slots at +8/+64/+120/+176 (one per strand type, inferred from the member names a colour set shares), each +0 a bedding layer's name, +16/+32 two textures |
//! | bedding layer | `7fc56571` | 120 | +0 name, +8/+24/+40/+56 four scalp textures (BC7), +92 uv scale |
//! | hair colour | `6f03dd54` | 72 | +0 name, +4/+8 two ARGB words, +40 translucency, +48 a texture |
//! | colour set | `cb8380c7` | 48 | +0 name, +4..+16 four band names (the hair library's colour sets, an older form: `groom::library`) |
//! | eye preset | `2855f7e3` | 176 | +0 name, +8/+12/+16 three iris ARGB words, +32 the iris texture, +72 the sclera's, +88 another |

use std::collections::HashMap;

use super::records::{self, Records, TEXTURE_REF, TextureRef};
use crate::scan::Item;

/// The library's root struct: how its payload is told from the others.
pub const ROOT: u32 = 0xaa11_a32d;

/// A record's name hash is its first word.
const NAME: usize = 0;

/// The record types and sizes.
pub const SKIN_TONE: (u32, usize) = (0x27a7_a4ef, 80);
pub const BASE_TONE: (u32, usize) = (0x2452_6cbf, 176);
pub const LAYER_PRESET: (u32, usize) = (0x8a64_1355, 88);
pub const LAYER_ENTRY_SIZE: usize = 128;
pub const MASK_LAYER: (u32, usize) = (0xaa69_0696, 96);
pub const COLOUR_LAYER: (u32, usize) = (0x18a7_4dd2, 176);
pub const BEDDING: (u32, usize) = (0x1e87_5c1c, 256);
pub const BEDDING_LAYER: (u32, usize) = (0x7fc5_6571, 120);
pub const HAIR_COLOUR: (u32, usize) = (0x6f03_dd54, 72);
pub const COLOUR_SET: (u32, usize) = (0xcb83_80c7, 48);
pub const EYE_PRESET: (u32, usize) = (0x2855_f7e3, 176);

/// A skin tone: its colour, its base tone and offsets (their space and
/// how the title applies them are not traced: the tone is applied in
/// the shader from a per-ped index, inferred from the bindings).
#[derive(Debug, Clone, PartialEq)]
pub struct SkinTone {
    pub name: u32,
    pub colour: [f32; 3],
    pub base: u32,
    pub offsets: [f32; 3],
    pub raw: Vec<u8>,
}

/// A base skin tone.
#[derive(Debug, Clone, PartialEq)]
pub struct BaseTone {
    pub name: u32,
    pub colour: [f32; 3],
    pub raw: Vec<u8>,
}

/// One layer of a skin layer preset.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerEntry {
    pub colours: [u32; 3],
    pub texture: TextureRef,
    pub uv_scale: [f32; 2],
    /// The mask layer's name (`aa690696`).
    pub mask: u32,
    pub opacity: f32,
    pub layer_type: u8,
    pub enable: u8,
    pub raw: Vec<u8>,
}

/// A skin layer preset: its layers and its category (one of five bins
/// the title composites, READ; which bin is which map, inferred).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerPreset {
    pub name: u32,
    pub entries: Vec<LayerEntry>,
    pub word_76: u32,
    pub category: u8,
}

/// A mask layer.
#[derive(Debug, Clone, PartialEq)]
pub struct MaskLayer {
    pub name: u32,
    pub mask: TextureRef,
    pub colour_layer: u32,
    pub saturation: f32,
    pub mode: u8,
    pub category: u8,
    pub raw: Vec<u8>,
}

/// A colour layer.
#[derive(Debug, Clone, PartialEq)]
pub struct ColourLayer {
    pub name: u32,
    pub textures: [TextureRef; 3],
    pub colours: [u32; 3],
    pub saturation: f32,
    pub tint: u32,
    pub metallic: f32,
    pub mode: u8,
    pub raw: Vec<u8>,
}

/// A hair bedding: per strand type (four) a bedding layer and two
/// textures.
#[derive(Debug, Clone, PartialEq)]
pub struct Bedding {
    pub name: u32,
    pub slots: [BeddingSlot; 4],
}

/// One slot of a hair bedding.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BeddingSlot {
    /// The bedding layer's name (`7fc56571`; 0 none).
    pub layer: u32,
    pub textures: [TextureRef; 2],
}

/// A bedding layer: four scalp textures. Looked at (inferred roles): a
/// mask (64 or 128 texels, red: one rounded blob, a hairline's shape
/// seen from above), a coarse field (32 texels, red and green), and two
/// tiles of tufts (256 texels, a grey ground, tufts in false colours).
/// The mask is not in the head's texture coordinates (MEASURED: laid on
/// them, its blob covered the face, not the scalp); how the title
/// projects it is not read.
#[derive(Debug, Clone, PartialEq)]
pub struct BeddingLayer {
    pub name: u32,
    pub textures: [TextureRef; 4],
    pub uv_scale: f32,
    pub raw: Vec<u8>,
}

/// A hair colour record.
#[derive(Debug, Clone, PartialEq)]
pub struct HairColour {
    pub name: u32,
    pub colours: [u32; 2],
    pub translucency: f32,
    pub texture: TextureRef,
    pub raw: Vec<u8>,
}

/// An eye preset.
#[derive(Debug, Clone, PartialEq)]
pub struct EyePreset {
    pub name: u32,
    pub iris_colours: [u32; 3],
    pub iris: TextureRef,
    pub sclera: TextureRef,
    pub extra: TextureRef,
    pub raw: Vec<u8>,
}

/// The library: every record by its name's hash.
#[derive(Debug, Clone, Default)]
pub struct Library {
    pub skin_tones: HashMap<u32, SkinTone>,
    pub base_tones: HashMap<u32, BaseTone>,
    pub layer_presets: HashMap<u32, LayerPreset>,
    pub mask_layers: HashMap<u32, MaskLayer>,
    pub colour_layers: HashMap<u32, ColourLayer>,
    pub beddings: HashMap<u32, Bedding>,
    pub bedding_layers: HashMap<u32, BeddingLayer>,
    pub hair_colours: HashMap<u32, HairColour>,
    pub colour_sets: HashMap<u32, [u32; 4]>,
    pub eye_presets: HashMap<u32, EyePreset>,
}

/// Payloads unpacking to less than this are not the library (it is a
/// MiB: the search inflates only the heads of larger ones).
const LEAST_BYTES: u64 = 256 << 10;
/// The bytes inflated of a candidate to see its block table.
const HEAD_BYTES: usize = 8 << 10;

/// The records of type `(type, size)` and their names.
fn named(records: &dyn Records, (type_hash, size): (u32, usize)) -> impl Iterator<Item = (u32, usize)> + '_ {
    records::instances(records, type_hash, size).into_iter().map(move |at| (records::u32_at(records, at + NAME), at))
}

impl Library {
    /// The library in the archive whose bytes and scanned items are
    /// given: the first plain payload whose block table lists the root
    /// struct; empty where there is none.
    pub fn find(bytes: &[u8], items: &[Item]) -> Library {
        let candidates = items.iter().filter(|item| item.head.starts_with(b"PSIN") && item.unpacked >= LEAST_BYTES);
        let found = candidates.filter(|item| crate::scan::start(bytes, item, HEAD_BYTES).is_ok_and(|head| lists_root(&head))).find_map(|item| {
            let payload = crate::scan::read(bytes, item, usize::MAX).ok()?;
            let pso = vg_game::pso::Pso::read(&payload)?;
            Some(Library::read(&pso))
        });
        found.unwrap_or_default()
    }

    /// The records a payload holds.
    pub fn read(records: &dyn Records) -> Library {
        Library {
            skin_tones: named(records, SKIN_TONE).map(|(n, at)| (n, skin_tone(records, at))).collect(),
            base_tones: named(records, BASE_TONE).map(|(n, at)| (n, BaseTone { name: n, colour: records::vec3_at(records, at + 16), raw: records::raw(records, at, BASE_TONE.1) })).collect(),
            layer_presets: named_at(records, LAYER_PRESET, 72).map(|(n, at)| (n, layer_preset(records, at))).collect(),
            mask_layers: named_at(records, MASK_LAYER, 72).map(|(n, at)| (n, mask_layer(records, at))).collect(),
            colour_layers: named_at(records, COLOUR_LAYER, 116).map(|(n, at)| (n, colour_layer(records, at))).collect(),
            beddings: named(records, BEDDING).map(|(n, at)| (n, bedding(records, at))).collect(),
            bedding_layers: named(records, BEDDING_LAYER).map(|(n, at)| (n, bedding_layer(records, at))).collect(),
            hair_colours: named(records, HAIR_COLOUR).map(|(n, at)| (n, hair_colour(records, at))).collect(),
            colour_sets: named(records, COLOUR_SET).map(|(n, at)| (n, std::array::from_fn(|k| records::u32_at(records, at + 4 + 4 * k)))).collect(),
            eye_presets: named(records, EYE_PRESET).map(|(n, at)| (n, eye_preset(records, at))).collect(),
        }
    }

    /// Whether it holds nothing.
    pub fn is_empty(&self) -> bool {
        self.skin_tones.is_empty() && self.layer_presets.is_empty() && self.beddings.is_empty()
    }
}

/// Whether a payload's first bytes (its `PSIN` section's block table)
/// list a block of the library's root struct.
fn lists_root(head: &[u8]) -> bool {
    // The section's 8-byte header, then 16 bytes a block: type, size, 8 x 0xaa.
    head.get(8..).unwrap_or(&[]).chunks_exact(16).take_while(|b| b[8..16] == [0xaa; 8]).any(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) == ROOT)
}

/// The records of a type whose name is not their first word.
fn named_at(records: &dyn Records, (type_hash, size): (u32, usize), name: usize) -> impl Iterator<Item = (u32, usize)> + '_ {
    records::instances(records, type_hash, size).into_iter().map(move |at| (records::u32_at(records, at + name), at))
}

fn skin_tone(records: &dyn Records, at: usize) -> SkinTone {
    SkinTone {
        name: records::u32_at(records, at),
        colour: records::vec3_at(records, at + 16),
        base: records::u32_at(records, at + 32),
        offsets: records::vec3_at(records, at + 36),
        raw: records::raw(records, at, SKIN_TONE.1),
    }
}

fn layer_entry(records: &dyn Records, at: usize) -> LayerEntry {
    LayerEntry {
        colours: std::array::from_fn(|k| records::u32_at(records, at + 4 * k)),
        texture: TextureRef::read(records, at + 24),
        uv_scale: [records::f32_at(records, at + 48), records::f32_at(records, at + 52)],
        mask: records::u32_at(records, at + 104),
        opacity: records::f32_at(records, at + 108),
        layer_type: records::u8_at(records, at + 116),
        enable: records::u8_at(records, at + 117),
        raw: records::raw(records, at, LAYER_ENTRY_SIZE),
    }
}

fn layer_preset(records: &dyn Records, at: usize) -> LayerPreset {
    LayerPreset {
        name: records::u32_at(records, at + 72),
        entries: records::array(records, at + 56, LAYER_ENTRY_SIZE).into_iter().map(|e| layer_entry(records, e)).collect(),
        word_76: records::u32_at(records, at + 76),
        category: records::u8_at(records, at + 80),
    }
}

fn mask_layer(records: &dyn Records, at: usize) -> MaskLayer {
    MaskLayer {
        name: records::u32_at(records, at + 72),
        mask: TextureRef::read(records, at),
        colour_layer: records::u32_at(records, at + 76),
        saturation: records::f32_at(records, at + 80),
        mode: records::u8_at(records, at + 92),
        category: records::u8_at(records, at + 93),
        raw: records::raw(records, at, MASK_LAYER.1),
    }
}

fn colour_layer(records: &dyn Records, at: usize) -> ColourLayer {
    ColourLayer {
        name: records::u32_at(records, at + 116),
        textures: std::array::from_fn(|k| TextureRef::read(records, at + TEXTURE_REF * k)),
        colours: std::array::from_fn(|k| records::u32_at(records, at + 96 + 4 * k)),
        saturation: records::f32_at(records, at + 120),
        tint: records::u32_at(records, at + 140),
        metallic: records::f32_at(records, at + 164),
        mode: records::u8_at(records, at + 168),
        raw: records::raw(records, at, COLOUR_LAYER.1),
    }
}

/// Where a bedding's four slots start, and a slot's textures in it.
const BEDDING_SLOTS: [usize; 4] = [8, 64, 120, 176];
const BEDDING_SLOT_TEXTURES: [usize; 2] = [16, 32];

fn bedding(records: &dyn Records, at: usize) -> Bedding {
    Bedding {
        name: records::u32_at(records, at),
        slots: BEDDING_SLOTS.map(|slot| BeddingSlot { layer: records::u32_at(records, at + slot), textures: BEDDING_SLOT_TEXTURES.map(|t| TextureRef::read(records, at + slot + t)) }),
    }
}

fn bedding_layer(records: &dyn Records, at: usize) -> BeddingLayer {
    BeddingLayer {
        name: records::u32_at(records, at),
        textures: std::array::from_fn(|k| TextureRef::read(records, at + 8 + TEXTURE_REF * k)),
        uv_scale: records::f32_at(records, at + 92),
        raw: records::raw(records, at, BEDDING_LAYER.1),
    }
}

fn hair_colour(records: &dyn Records, at: usize) -> HairColour {
    HairColour {
        name: records::u32_at(records, at),
        colours: [records::u32_at(records, at + 4), records::u32_at(records, at + 8)],
        translucency: records::f32_at(records, at + 40),
        texture: TextureRef::read(records, at + 48),
        raw: records::raw(records, at, HAIR_COLOUR.1),
    }
}

fn eye_preset(records: &dyn Records, at: usize) -> EyePreset {
    EyePreset {
        name: records::u32_at(records, at),
        iris_colours: std::array::from_fn(|k| records::u32_at(records, at + 8 + 4 * k)),
        iris: TextureRef::read(records, at + 32),
        sclera: TextureRef::read(records, at + 72),
        extra: TextureRef::read(records, at + 88),
        raw: records::raw(records, at, EYE_PRESET.1),
    }
}

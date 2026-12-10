//! An outfit's bag joined to the appearance library (the evaluator's
//! feed 64, J1 step 5: the properties whose values are names of the
//! library's records, READ; the weights' pairing, inferred).

use super::bag::Bag;
use super::catalogue::Catalogue;
use super::library::{BaseTone, Bedding, BeddingLayer, EyePreset, HairColour, Library, SkinTone};
use crate::schema::hash_lower;

/// The bag's properties that join into the library, by their names'
/// hashes (the names the title's data asks for, where known).
pub mod property {
    use super::hash_lower;
    /// A skin tone's name.
    pub const SKIN_TONE_PRESET: u32 = hash_lower("skin_tone_preset");
    /// Skin layer presets' names (a dozen on a story player).
    pub const SKIN_LAYER_PRESET: u32 = hash_lower("skin_layer_preset");
    /// The weight map entry beside them: two values a preset (the first
    /// its opacity in hundredths; the second's role not traced).
    pub const SKIN_LAYER_WEIGHTS: u32 = 0xae94_7435;
    /// The eye presets' names.
    pub const EYE_LEFT_PRESET: u32 = hash_lower("eye_left_preset");
    pub const EYE_RIGHT_PRESET: u32 = hash_lower("eye_right_preset");
    /// A hair bedding's name (name not known).
    pub const HAIR_BEDDING: u32 = 0x023e_5a2f;
    /// The hair's colour set (a colour set of the hair library and the
    /// name of a hair colour record; name not known).
    pub const HAIR_COLOUR_SET: u32 = 0xf7b1_4eb8;
    /// Decoration presets (their records not found: feed 64, J5).
    pub const DECORATION_PRESETS: u32 = hash_lower("decorationpresets");
}

/// Item categories (their names' hashes) whose colour sets are told
/// apart: each carries its own [`property::HAIR_COLOUR_SET`] (MEASURED
/// on the story players: the hair item's is the hair's colour set the
/// evaluator saw live on the protagonist's hair; the brows' and chest
/// hair's differ).
pub mod category {
    use super::hash_lower;
    pub const HAIR: u32 = hash_lower("hair");
    pub const BROWS: u32 = hash_lower("brows");
    pub const CHEST_HAIR: u32 = hash_lower("chesthair");
    pub const SKIN_TONE: u32 = hash_lower("skintone");
}

/// A skin layer preset worn and its weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerWorn {
    pub name: u32,
    /// Whether the library holds it.
    pub found: bool,
    /// Its opacity weight (the first of its pair, over 100), if given.
    pub weight: Option<f32>,
}

/// The textures a worn item's state names for its drawable: the title
/// draws that drawable with them, not with its material's own maps (READ
/// in the live prologue frame: the protagonist's upper and lower body
/// draws bind exactly the albedos their worn states name, byte for byte;
/// her materials name a placeholder no database holds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateTextures {
    /// The drawable's asset key.
    pub drawable: u64,
    /// The colour map's id (0 none).
    pub albedo: u64,
    /// The normal map's id (0 none).
    pub normal: u64,
}

/// What an outfit gives a character's appearance.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Appearance {
    /// The outfit asked for.
    pub outfit: u32,
    pub skin_tone: Option<SkinTone>,
    pub base_tone: Option<BaseTone>,
    /// The tone's name where the library lacks it.
    pub skin_tone_missing: Option<u32>,
    pub layers: Vec<LayerWorn>,
    pub eyes: [Option<EyePreset>; 2],
    pub bedding: Option<Bedding>,
    /// The bedding's layers the library holds, in its slots' order.
    pub bedding_layers: Vec<BeddingLayer>,
    /// The hair's colour set (the hair item's value, else the bag's
    /// first; whether or not a library holds it) and the hair colour
    /// record of that name.
    pub hair_colour_set: Option<u32>,
    /// The brows' colour set (the brows item's value).
    pub brows_colour_set: Option<u32>,
    pub hair_colour: Option<HairColour>,
    pub decorations: Vec<u32>,
    /// The asset keys of the drawables its items' states name.
    pub drawables: Vec<u64>,
    /// The textures those states name, a drawable's first state met.
    pub state_textures: Vec<StateTextures>,
    /// Outfits walked and items worn.
    pub outfits: usize,
    pub items: usize,
    /// Parts and parents the catalogue lacks.
    pub unknown: usize,
}

impl Appearance {
    /// The appearance of a bag.
    pub fn of(bag: &Bag, library: &Library) -> Appearance {
        let tone_name = bag.first(property::SKIN_TONE_PRESET);
        let skin_tone = tone_name.and_then(|n| library.skin_tones.get(&n)).cloned();
        let base_tone = skin_tone.as_ref().and_then(|t| library.base_tones.get(&t.base)).cloned();
        let weights = bag.weight_values(property::SKIN_LAYER_WEIGHTS);
        let layers = bag.values(property::SKIN_LAYER_PRESET).iter().enumerate().map(|(k, &name)| LayerWorn { name, found: library.layer_presets.contains_key(&name), weight: weights.get(2 * k).map(|&w| w as f32 / 100.0) }).collect();
        let eye = |p: u32| bag.first(p).and_then(|n| library.eye_presets.get(&n)).cloned();
        let bedding = bag.first(property::HAIR_BEDDING).and_then(|n| library.beddings.get(&n)).cloned();
        let bedding_layers = bedding.iter().flat_map(|b| b.slots.iter()).filter_map(|s| library.bedding_layers.get(&s.layer)).cloned().collect();
        // The hair item's colour set, else the first the bag holds.
        let hair_colour_set = bag.of_category(category::HAIR, property::HAIR_COLOUR_SET).or_else(|| bag.first(property::HAIR_COLOUR_SET));
        Appearance {
            outfit: bag.outfits.first().copied().unwrap_or(0),
            skin_tone_missing: tone_name.filter(|_| skin_tone.is_none()),
            skin_tone,
            base_tone,
            layers,
            eyes: [eye(property::EYE_LEFT_PRESET), eye(property::EYE_RIGHT_PRESET)],
            bedding,
            bedding_layers,
            hair_colour: hair_colour_set.and_then(|n| library.hair_colours.get(&n)).cloned(),
            hair_colour_set,
            brows_colour_set: bag.of_category(category::BROWS, property::HAIR_COLOUR_SET),
            decorations: bag.values(property::DECORATION_PRESETS).to_vec(),
            drawables: bag.drawables().collect(),
            state_textures: state_textures(bag),
            outfits: bag.outfits.len(),
            items: bag.worn.len(),
            unknown: bag.unknown.len(),
        }
    }

    /// Which hops of the join resolve: the tone, the layer presets (every
    /// one found), the eyes (both), the bedding, the hair colour set.
    pub fn hops(&self) -> [bool; 5] {
        [
            self.skin_tone.is_some(),
            !self.layers.is_empty() && self.layers.iter().all(|l| l.found),
            self.eyes.iter().all(Option::is_some),
            self.bedding.is_some(),
            self.hair_colour_set.is_some(),
        ]
    }
}

/// The textures the worn states name, a drawable once (the first state
/// met: the walk's order).
fn state_textures(bag: &Bag) -> Vec<StateTextures> {
    let mut out: Vec<StateTextures> = Vec::new();
    for state in bag.worn.iter().filter_map(|w| w.state.as_ref()).filter(|s| s.drawable != 0) {
        if !out.iter().any(|t| t.drawable == state.drawable) {
            out.push(StateTextures { drawable: state.drawable, albedo: state.albedo, normal: state.normal });
        }
    }
    out
}

impl Appearance {
    /// The textures the worn states name for the drawable `drawable`
    /// (an asset key).
    pub fn textures_of(&self, drawable: u64) -> Option<StateTextures> {
        self.state_textures.iter().find(|t| t.drawable == drawable).copied()
    }
}

/// An outfit a model may wear: the choice's place among the model's,
/// and the outfit's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Offered {
    pub model: u32,
    pub choice: usize,
    pub outfit: u32,
}

impl Catalogue {
    /// The outfits the model whose name hashes to `model` may wear (its
    /// choices whose outfit the catalogue holds), in the choices' order.
    pub fn offered(&self, model: u32) -> Vec<Offered> {
        let choices = self.choices.get(&model).map_or(&[][..], Vec::as_slice);
        choices.iter().enumerate().filter(|(_, c)| self.outfits.contains_key(&c.outfit)).map(|(choice, c)| Offered { model, choice, outfit: c.outfit }).collect()
    }

    /// The appearance of the outfit `outfit`.
    pub fn appearance(&self, outfit: u32, library: &Library) -> Appearance {
        Appearance::of(&self.bag(outfit), library)
    }
}

impl Catalogue {
    /// The outfit worn at first among `offered`: the first whose every
    /// hop resolves ([`Appearance::hops`]), else the first. Inferred: the
    /// catalogue marks no default (the choices' flag byte is set on 78%
    /// of them, measured); on the story players this picks the choices the
    /// evaluator's worked examples took.
    pub fn first_worn(&self, offered: &[Offered], library: &Library) -> Option<usize> {
        let whole = offered.iter().position(|o| self.appearance(o.outfit, library).hops().iter().all(|&h| h));
        whole.or_else(|| (!offered.is_empty()).then_some(0))
    }
}

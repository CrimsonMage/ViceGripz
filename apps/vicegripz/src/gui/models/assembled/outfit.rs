//! A character's outfit and appearance as the title's catalogue gives
//! them (`vg_content::appearance`): the outfits a character may wear,
//! the one worn, and what it gives the assembly.
//!
//! Which outfits a character is offered: a named model's own choices (a
//! story player's, by its name's hash); else the choices of every model
//! whose outfit's items name drawables of this character (the drawables'
//! asset keys: a body type's garments carry its word, so an outfit that
//! names `mr1` garments is an `mr1` model's), most drawables shared
//! first. The one worn at first: the first whose every hop of the join
//! resolves, else the first (inferred: no default is marked).
//!
//! What a worn outfit gives:
//!
//! - the parts: each slot takes the drawable and variant the outfit's
//!   items name (garments, jewellery, the hair, brows, lashes, beard and
//!   body hair, a hands' and feet's variant, the teeth); the garment
//!   slots it names nothing for are emptied. The head stays as chosen:
//!   an outfit names the body type's base head and a second head
//!   (`head 235 cau` on `mr1`) that drew nothing where it was taken; a
//!   drawable that is no part of the character (a story player's own
//!   cutscene hair) is passed by;
//! - the skin tone (the tone record's colour, taken as linear light:
//!   inferred) where a skin's colour map is in no database: the body
//!   type's hands, feet and head (the title paints those per character
//!   at run time from the tone, the skin layers and the bedding; how is
//!   not read, so the tone alone stands in);
//! - the hair's colour set (the hair item's: `groom::library` rows).

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui;
use vg_content::appearance::{Appearance, Library, Offered};
use vg_content::assembly::{Ped, Slot};
use vg_content::catalogue::Facts;
use vg_content::look::tint;
use vg_content::wardrobe::{Wardrobe, asset_key};

use super::super::super::kit;
use super::super::super::world::Data;
use super::Assembled;

/// The outfits of the catalogue's characters.
#[derive(Default)]
pub struct Outfits {
    /// The wardrobe of the characters' archive (its `outfits`).
    pub wardrobe: Arc<Wardrobe>,
    /// The appearance library of the data archive.
    pub library: Library,
    /// Per character (by its number): the outfits offered, the one worn
    /// at first, and its drawables by asset key as (slot, drawable,
    /// variant).
    offered: Vec<Vec<Offered>>,
    first: Vec<Option<usize>>,
    keys: Vec<HashMap<u64, (usize, usize, usize)>>,
}

/// The character's own model's name: the first word of its list name
/// (`player_story000_00 fr1`).
fn own_model(ped: &Ped) -> u32 {
    vg_content::schema::hash_lower(ped.name.split(' ').next().unwrap_or_default())
}

/// A character's drawables by asset key: (slot, drawable, variant).
fn drawable_keys(ped: &Ped, facts: &[Option<Facts>]) -> HashMap<u64, (usize, usize, usize)> {
    keys_by_name(ped, |model| facts.get(model as usize).and_then(|f| f.as_ref()?.name.as_deref()))
}

/// A character's drawables by the asset keys of their names (`name_of`
/// a model's number): (slot, drawable, variant).
pub(in crate::gui) fn keys_by_name<'a>(ped: &Ped, name_of: impl Fn(u32) -> Option<&'a str>) -> HashMap<u64, (usize, usize, usize)> {
    let mut keys = HashMap::new();
    for (k, slot) in ped.slots.iter().enumerate() {
        for (d, drawable) in slot.drawables.iter().enumerate() {
            for (v, (_, model)) in drawable.variants.iter().enumerate() {
                if let Some(name) = name_of(*model) {
                    keys.entry(asset_key(vg_content::assembly::stem(name))).or_insert((k, d, v));
                }
            }
        }
    }
    keys
}

/// The parts `ped` wears in an outfit whose items name the drawables
/// `drawables` (asset keys), from the parts first chosen `first`: the
/// garments named, where any is this character's (else the parts first
/// chosen stay: an offer of another body type's), the garment slots it
/// names nothing for emptied; the head stays as chosen.
pub(in crate::gui) fn worn_parts(ped: &Ped, keys: &HashMap<u64, (usize, usize, usize)>, drawables: &[u64], first: Vec<Option<(usize, usize)>>) -> Vec<Option<(usize, usize)>> {
    let mut choice = first;
    let named: Vec<(usize, usize, usize)> = drawables.iter().filter_map(|key| keys.get(key).copied()).filter(|&(k, _, _)| ped.slots[k].slot != Slot::Head).collect();
    if named.is_empty() {
        return choice;
    }
    for (k, slot) in ped.slots.iter().enumerate() {
        if !kept(slot.slot) {
            choice[k] = None;
        }
    }
    for (k, d, v) in named {
        choice[k] = Some((d, v));
    }
    choice
}

/// The outfits that name drawables of `keys`, most shared first (one
/// offer per outfit).
fn sharing(keys: &HashMap<u64, (usize, usize, usize)>, by_drawable: &HashMap<u64, Vec<Offered>>) -> Vec<Offered> {
    let mut shared: HashMap<Offered, usize> = HashMap::new();
    for key in keys.keys() {
        for o in by_drawable.get(key).map_or(&[][..], Vec::as_slice) {
            *shared.entry(*o).or_default() += 1;
        }
    }
    let mut ranked: Vec<(Offered, usize)> = shared.into_iter().collect();
    ranked.sort_by_key(|(o, n)| (std::cmp::Reverse(*n), o.model, o.choice));
    let mut seen = std::collections::HashSet::new();
    ranked.into_iter().map(|(o, _)| o).filter(|o| seen.insert(o.outfit)).collect()
}

impl Outfits {
    /// The outfits of `peds`, from the wardrobe of their archive and the
    /// data archive's library.
    pub fn read(data: &Data, peds: &[Ped], facts: &[Option<Facts>]) -> Outfits {
        let first_model = peds.iter().filter(|p| !p.animal).flat_map(|p| &p.slots).flat_map(|s| &s.drawables).flat_map(|d| &d.variants).map(|(_, m)| *m).next();
        let Some(archive) = first_model.and_then(|m| data.world.index.models.get(m as usize)).map(|e| e.archive) else {
            return Outfits::default();
        };
        let wardrobe = data.wardrobe(archive);
        let library = data.archives.iter().find(|a| a.path.file_name().is_some_and(|n| n == "data.rpf")).map(|a| Library::find(a.file.bytes(), &a.items)).unwrap_or_default();
        let catalogue = &wardrobe.outfits;
        // Each outfit's drawables, once; then which offers name each.
        let mut drawables: HashMap<u32, Vec<u64>> = HashMap::new();
        let mut by_drawable: HashMap<u64, Vec<Offered>> = HashMap::new();
        for &model in catalogue.choices.keys() {
            for o in catalogue.offered(model) {
                let named = drawables.entry(o.outfit).or_insert_with(|| catalogue.bag(o.outfit).drawables().collect());
                for &d in named.iter() {
                    by_drawable.entry(d).or_default().push(o);
                }
            }
        }
        let mut out = Outfits { library, ..Outfits::default() };
        for ped in peds {
            let keys = if ped.animal { HashMap::new() } else { drawable_keys(ped, facts) };
            let own = catalogue.offered(own_model(ped));
            let offered = if ped.animal { Vec::new() } else if own.is_empty() { sharing(&keys, &by_drawable) } else { own };
            out.first.push(catalogue.first_worn(&offered, &out.library));
            out.offered.push(offered);
            out.keys.push(keys);
        }
        out.wardrobe = wardrobe;
        out
    }

    /// The outfits offered to character `ped`.
    pub fn offered(&self, ped: usize) -> &[Offered] {
        self.offered.get(ped).map_or(&[], Vec::as_slice)
    }

    /// The appearance of an offer.
    fn appearance(&self, offer: &Offered) -> Appearance {
        self.wardrobe.outfits.appearance(offer.outfit, &self.library)
    }
}

/// The outfit worn and what it gives.
#[derive(Default, Clone)]
pub struct OutfitState {
    /// The offer worn (its place among the character's), if any.
    pub worn: Option<usize>,
    pub appearance: Option<Appearance>,
    /// The offer's model and choice, for the panel.
    offer: Option<Offered>,
}

impl OutfitState {
    /// The hair's colour set worn, if any, and the drawables the
    /// outfit's items name (whose hair it colours).
    pub fn hair_colour_set(&self) -> Option<(u32, Vec<u64>)> {
        let appearance = self.appearance.as_ref()?;
        Some((appearance.hair_colour_set?, appearance.drawables.clone()))
    }
}

/// Slots an outfit's garments do not empty where it names nothing for
/// them: the body's own, and the hair of the head, face and body.
fn kept(slot: Slot) -> bool {
    matches!(slot, Slot::Head | Slot::Eyes | Slot::Teeth | Slot::Hair | Slot::FacialHair | Slot::BodyHair | Slot::Hands | Slot::Feet | Slot::Body)
}

impl Assembled {
    /// Wears the outfit offered first to the character shown (none
    /// where none is offered).
    pub(super) fn wear_first_outfit(&mut self) {
        let first = self.catalog.as_ref().zip(self.ped).and_then(|(c, p)| c.outfits.first.get(p).copied().flatten());
        self.wear_outfit(first);
    }

    /// Wears offer `worn` of the character shown; none (or an offer not
    /// there): the parts first chosen and the default skin tone.
    pub(super) fn wear_outfit(&mut self, worn: Option<usize>) {
        let (Some(catalog), Some(p)) = (self.catalog.clone(), self.ped) else {
            return;
        };
        let outfits = &catalog.outfits;
        let offer = worn.and_then(|k| outfits.offered(p).get(k)).copied();
        let appearance = offer.as_ref().map(|o| outfits.appearance(o));
        self.outfit = OutfitState { worn: offer.and(worn), appearance: appearance.clone(), offer };
        self.stale = true;
        let Some(ped) = catalog.peds.get(p) else {
            return;
        };
        // Each outfit starts from the parts first chosen.
        let first = vg_content::assembly::first_choice(ped);
        let Some(appearance) = appearance else {
            self.pchoice = first;
            self.shading.tints[usize::from(tint::SKIN)] = super::super::super::gpu::Shading::default().tints[usize::from(tint::SKIN)];
            return;
        };
        self.pchoice = worn_parts(ped, &outfits.keys[p], &appearance.drawables, first);
        if let Some(tone) = &appearance.skin_tone {
            self.shading.tints[usize::from(tint::SKIN)] = tone.colour;
        }
    }

    /// The panel's row of outfits: a stepper over those offered and what
    /// the one worn gives.
    pub(super) fn outfit_controls(&mut self, ui: &mut egui::Ui) {
        let (Some(catalog), Some(p)) = (self.catalog.clone(), self.ped) else {
            return;
        };
        let offered = catalog.outfits.offered(p);
        if offered.is_empty() {
            kit::note(ui, "No outfit of the title's catalogue names this character's drawables.");
            return;
        }
        let mut worn = self.outfit.worn;
        let label = |k: usize| format!("outfit {:08x} (model {:08x}, choice {})", offered[k].outfit, offered[k].model, offered[k].choice);
        if Self::stepper(ui, "assembled-outfit", &mut worn, offered.len(), true, label) {
            self.wear_outfit(worn);
        }
        kit::note(ui, &self.outfit_note(offered.len()));
    }

    /// What the outfit worn gives, in a line or two.
    fn outfit_note(&self, offered: usize) -> String {
        let (Some(appearance), Some(offer)) = (&self.outfit.appearance, &self.outfit.offer) else {
            return format!("{offered} outfits offered; none worn: the parts and colours picked.");
        };
        let hex = |v: Option<u32>| v.map_or("none".to_owned(), |v| format!("{v:08x}"));
        let tone = appearance.skin_tone.as_ref().map(|t| t.name).or(appearance.skin_tone_missing);
        let eyes = appearance.eyes.iter().map(|e| hex(e.as_ref().map(|e| e.name))).collect::<Vec<_>>().join("/");
        let layers = appearance.layers.iter().filter(|l| l.found).count();
        format!(
            "{offered} offered. Worn: model {:08x}'s choice {}: {} outfits, {} items ({} drawables); skin tone {}; {layers} of {} skin layer presets (listed, not painted); eyes {eyes}; bedding {}; hair colour set {}; brows {}.",
            offer.model,
            offer.choice,
            appearance.outfits,
            appearance.items,
            appearance.drawables.len(),
            hex(tone),
            appearance.layers.len(),
            hex(appearance.bedding.as_ref().map(|b| b.name)),
            hex(appearance.hair_colour_set),
            hex(appearance.brows_colour_set),
        )
    }

    /// `outfit:<#n|none|first>`: the n-th offer worn (from 0), none, or the
    /// first worn at first.
    pub(super) fn outfit_step(&mut self, value: &str) {
        match value {
            "none" => self.wear_outfit(None),
            "first" => self.wear_first_outfit(),
            n => match n.trim_start_matches('#').parse::<usize>() {
                Ok(k) => self.wear_outfit(Some(k)),
                Err(_) => self.message = format!("outfit: {value}?"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(model: u32, outfit: u32) -> Offered {
        Offered { model, choice: 0, outfit }
    }

    #[test]
    fn the_outfits_sharing_most_drawables_come_first_once_each() {
        let keys: HashMap<u64, (usize, usize, usize)> = [(1, (0, 0, 0)), (2, (1, 0, 0)), (3, (2, 0, 0))].into_iter().collect();
        let mut by_drawable: HashMap<u64, Vec<Offered>> = HashMap::new();
        by_drawable.insert(1, vec![offer(7, 0xa), offer(8, 0xb)]);
        by_drawable.insert(2, vec![offer(8, 0xb), offer(9, 0xb)]);
        by_drawable.insert(3, vec![offer(8, 0xb)]);
        by_drawable.insert(4, vec![offer(5, 0xc)]);
        let ranked = sharing(&keys, &by_drawable);
        // 0xb by model 8 shares three, 0xa one; 0xb again (model 9) and
        // 0xc (no drawable of ours) are not offered.
        assert_eq!(ranked, vec![offer(8, 0xb), offer(7, 0xa)]);
    }
}

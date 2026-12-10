//! Where a garment's textures come from. A character's garment drawable
//! names a placeholder texture (a checker) for its colour and normal;
//! the engine picks the real ones at run time from plain payloads
//! (`vg_game::pso`) in the packs' archive:
//!
//! * **the catalogue**: items, each with variants; a variant's `Asset`
//!   names a `Drawable`, an `Albedo`, a `Normal` and a `Material`, each
//!   by a 64-bit **asset key**;
//! * **the asset databases**: maps by asset key of `drawables` (with
//!   tag words), `normals` and `materials` (each with a small map of
//!   texture ids by a parameter's hash).
//!
//! An asset key is the hash of the asset's name ([`asset_key`]); a
//! texture's id in the texture databases is the same hash of its name,
//! so an `Albedo` key is a texture id. The key hash was read in the
//! title's executable: MurmurHash3 (x64, 128-bit, seed 0) of the name
//! lower-cased with `\` as `/`, the low half; it xors only the low byte
//! of the length in at the end (the same as the published hash for
//! names under 256 bytes). Measured on a dump: 98.6% of the drawables'
//! keys are the key of a drawable name the images state.
//!
//! What a variant's textures hold (looked at on a dump): the `Normal` is
//! the garment's normal map; the `Albedo` of a layered garment (shader
//! `ped_standard_muv`) is in pure colours, or one black texture most
//! variants share: the pixel program reads it as the coordinates of a
//! tint palette (green the column, red and blue the weights of three
//! rows) and lays fabric layers over it (not drawn yet); other
//! garments' albedo is their colour.

use std::collections::HashMap;

use vg_game::pso::{Pso, Struct, kind};

/// MurmurHash3's x64 128-bit multipliers.
const C1: u64 = 0x87c3_7b91_1142_53d5;
const C2: u64 = 0x4cf5_ad43_2745_937f;

fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
    k ^= k >> 33;
    k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    k ^ (k >> 33)
}

fn mix_k1(k1: u64) -> u64 {
    k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2)
}

fn mix_k2(k2: u64) -> u64 {
    k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1)
}

/// MurmurHash3 x64 128-bit of `data`, seed 0, the low half; the length
/// mixed in at the end is its low byte, as the title does.
fn murmur3_low(data: &[u8]) -> u64 {
    let (mut h1, mut h2) = (0u64, 0u64);
    let blocks = data.chunks_exact(16);
    let tail = blocks.remainder();
    for block in blocks {
        let k1 = u64::from_le_bytes(block[..8].try_into().unwrap_or_default());
        let k2 = u64::from_le_bytes(block[8..].try_into().unwrap_or_default());
        h1 ^= mix_k1(k1);
        h1 = h1.rotate_left(27).wrapping_add(h2).wrapping_mul(5).wrapping_add(0x52dc_e729);
        h2 ^= mix_k2(k2);
        h2 = h2.rotate_left(31).wrapping_add(h1).wrapping_mul(5).wrapping_add(0x3849_5ab5);
    }
    let word = |bytes: &[u8]| bytes.iter().rev().fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
    if tail.len() > 8 {
        h2 ^= mix_k2(word(&tail[8..]));
    }
    if !tail.is_empty() {
        h1 ^= mix_k1(word(&tail[..tail.len().min(8)]));
    }
    let length = (data.len() & 0xff) as u64;
    h1 ^= length;
    h2 ^= length;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = fmix64(h1);
    h2 = fmix64(h2);
    h1.wrapping_add(h2)
}

/// The asset key of a name (a drawable's, a texture's).
pub fn asset_key(name: &str) -> u64 {
    let folded: Vec<u8> = name.bytes().map(|b| if b == b'\\' { b'/' } else { b.to_ascii_lowercase() }).collect();
    murmur3_low(&folded)
}

/// A catalogue variant: the textures and material a garment is worn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variant {
    /// The colour texture's key (a texture id).
    pub albedo: u64,
    /// The normal map's key (a texture id, or a `normals` entry's key).
    pub normal: u64,
    /// The material's key (a `materials` entry's).
    pub material: u64,
    /// The key of the catalogue item it is a variant of (0 unknown).
    pub item: u32,
}

/// A catalogue item as far as its colour goes: its parent's key (an item
/// takes what it does not state from it), and its tint palette (the hash
/// of the palette texture's name, `Palette`; 0 none) with the three rows
/// (the bytes after it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CatalogueItem {
    pub parent: u32,
    pub palette: u32,
    pub rows: [u8; 3],
}


/// What the payloads say of garments, by asset key.
#[derive(Debug, Default)]
pub struct Wardrobe {
    /// The catalogue's variants by drawable key, in the catalogue's order.
    pub variants: HashMap<u64, Vec<Variant>>,
    /// The `normals` entries' texture ids.
    pub normals: HashMap<u64, Vec<u64>>,
    /// The `materials` entries' texture ids by parameter hash.
    pub materials: HashMap<u64, Vec<(u32, u64)>>,
    /// The catalogue's items by key.
    pub items: HashMap<u32, CatalogueItem>,
    /// The tint palette an albedo is read through (the hash of the
    /// palette texture's name, which the shared texture dictionaries
    /// know it by), by the albedo's key: its `tintpalette` property.
    pub palettes: HashMap<u64, u32>,
    /// The characters' outfits and items, read in the same pass
    /// (`crate::appearance::catalogue`).
    pub outfits: crate::appearance::Catalogue,
}

impl Wardrobe {
    /// What the plain payloads of an archive (its bytes and scanned
    /// items) say of garments.
    pub fn read(bytes: &[u8], items: &[crate::scan::Item]) -> Wardrobe {
        let mut out = Wardrobe::default();
        for (n, item) in items.iter().enumerate() {
            if item.head.starts_with(b"PSIN") {
                if let Ok(payload) = crate::scan::read(bytes, item, usize::MAX) {
                    out.add(&payload);
                }
            } else if item.kind == crate::scan::Kind::Directory {
                // Some directories' page maps do not read: the whole image.
                let system = match crate::image::load_system(bytes, items, n) {
                    Ok(Some(system)) => Some(system),
                    _ => crate::image::load(bytes, items, n).ok().map(|image| image.system),
                };
                if let Some(system) = system {
                    out.add_directory(&system);
                }
            }
        }
        out
    }

    /// Adds the catalogue variants a page directory's blocks hold (its
    /// system segment): the same structs as a payload's, in the
    /// directory's own schema (`schema.rs`).
    pub fn add_directory(&mut self, system: &[u8]) {
        use crate::schema::{self, kind as k};
        if let Some(directory) = crate::appearance::records::Directory::read(system) {
            self.outfits.add(&directory);
        }
        let Some(structs) = schema::structs_in(system) else {
            return;
        };
        let Some(asset) = structs.iter().find(|s| ["Drawable", "Albedo", "Normal", "Material"].iter().all(|n| s.has(n))) else {
            return;
        };
        let field = |name: &str| asset.offset(name, k::U64);
        let (Some(d), Some(a), Some(n), Some(m)) = (field("Drawable"), field("Albedo"), field("Normal"), field("Material")) else {
            return;
        };
        let blocks = crate::image::blocks_in(system).unwrap_or_default();
        let word = |at: usize| system.get(at..at + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap_or_default()));
        let item_of = self.add_directory_items(system, &structs, &blocks);
        for holder in &structs {
            let Some(at) = holder.offset("Asset", k::STRUCT).filter(|_| holder.size > 0) else {
                continue;
            };
            let size = holder.size as usize;
            let starts = blocks
                .iter()
                .filter(|b| b.kind == holder.name && b.segment == crate::image::Segment::System)
                .flat_map(|b| (0..b.size as usize / size).map(move |i| b.offset + i * size));
            for start in starts {
                let asset_at = start + at;
                let drawable = word(asset_at + d);
                if drawable != 0 {
                    let item = item_of.get(&start).copied().unwrap_or(0);
                    self.keep(drawable, Variant { albedo: word(asset_at + a), normal: word(asset_at + n), material: word(asset_at + m), item });
                }
            }
        }
    }

    /// The items of a directory (structs with a `Palette` and a list of
    /// variants): each kept; the places of their variants with their keys.
    fn add_directory_items(&mut self, system: &[u8], structs: &[crate::schema::Struct], blocks: &[crate::image::Block]) -> HashMap<usize, u32> {
        use crate::schema::{self, Element, kind as k};
        let mut item_of = HashMap::new();
        let word = |at: usize| system.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or_default()));
        for item in structs.iter().filter(|s| s.has("Palette") && s.size > 0) {
            let Some(palette) = item.offset("Palette", k::NAME) else {
                continue;
            };
            let holder = item.lists().find_map(|(_, at, element)| match element {
                Element::Struct(of) => structs.iter().find(|s| s.name == of && s.has("Asset")).map(|s| (at, s)),
                Element::Pointer => None,
            });
            let size = item.size as usize;
            let starts = blocks.iter().filter(|b| b.kind == item.name && b.segment == crate::image::Segment::System).flat_map(|b| (0..b.size as usize / size).map(move |i| b.offset + i * size));
            for at in starts {
                let bytes = |n: usize| system.get(at + palette + 4 + n).copied().unwrap_or(u8::MAX);
                let key = word(at);
                self.items.insert(key, CatalogueItem { parent: word(at + 4), palette: word(at + palette), rows: [bytes(0), bytes(1), bytes(2)] });
                if let Some((list, holder)) = holder {
                    for (_, variant) in schema::elements(system, at + list, true, Element::Struct(holder.name), holder.size as usize) {
                        item_of.insert(variant, key);
                    }
                }
            }
        }
        item_of
    }

    /// The tint palette and rows a variant is read through: those of its
    /// item, or of the first of the item's parents that names one (as the
    /// title resolves a worn variant). An item that says it has none names
    /// a palette no dictionary holds.
    pub fn palette_of(&self, variant: &Variant) -> Option<(u32, [u8; 3])> {
        let mut key = variant.item;
        for _ in 0..16 {
            let item = self.items.get(&key)?;
            if item.palette != 0 {
                return Some((item.palette, item.rows));
            }
            key = item.parent;
        }
        None
    }

    /// Adds what one payload holds (a catalogue, an asset database, or
    /// nothing of either).
    pub fn add(&mut self, bytes: &[u8]) {
        let Some(pso) = Pso::read(bytes) else {
            return;
        };
        self.outfits.add(&pso);
        self.add_catalogue(&pso);
        self.add_database(&pso);
    }

    fn add_catalogue(&mut self, pso: &Pso) {
        let Some(asset) = pso.having(&["Drawable", "Albedo", "Normal", "Material"]) else {
            return;
        };
        let offset = |name: &str| asset.member(name).map_or(0, |m| m.offset);
        let fields = [offset("Drawable"), offset("Albedo"), offset("Normal"), offset("Material")];
        let holders: Vec<(&Struct, usize)> = pso
            .structs
            .iter()
            .filter_map(|s| {
                let m = s.member("Asset").filter(|m| m.kind == kind::STRUCT && m.more == asset.name)?;
                Some((s, m.offset))
            })
            .collect();
        let mut item_of = HashMap::new();
        for &(holder, _) in &holders {
            self.add_payload_items(pso, holder, &mut item_of);
        }
        for (variant, at) in holders {
            for start in pso.instances(variant) {
                let [d, a, n, m] = fields.map(|f| pso.u64_at(start + at + f).unwrap_or(0));
                if d != 0 {
                    let item = item_of.get(&start).copied().unwrap_or(0);
                    self.keep(d, Variant { albedo: a, normal: n, material: m, item });
                }
            }
        }
    }

    /// The items of a payload whose lists hold `holder` variants: each
    /// kept, and the place of each of its variants noted with its key.
    fn add_payload_items(&mut self, pso: &Pso, holder: &Struct, item_of: &mut HashMap<usize, u32>) {
        let Some(item) = pso.having(&["Palette"]) else {
            return;
        };
        let Some(palette) = item.member("Palette").map(|m| m.offset) else {
            return;
        };
        let list = item.members.iter().find(|m| m.kind == kind::ARRAY && item.members.get(usize::from(m.reference)).is_some_and(|e| e.more == holder.name));
        let Some(list) = list else {
            return;
        };
        for at in pso.instances(item) {
            let bytes = |k: usize| pso.bytes.get(at + palette + 4 + k).copied().unwrap_or(u8::MAX);
            let entry = CatalogueItem { parent: pso.u32_at(at + 4).unwrap_or(0), palette: pso.u32_at(at + palette).unwrap_or(0), rows: [bytes(0), bytes(1), bytes(2)] };
            let key = pso.u32_at(at).unwrap_or(0);
            self.items.insert(key, entry);
            for variant in pso.array(at + list.offset, holder.size) {
                item_of.insert(variant, key);
            }
        }
    }

    fn add_database(&mut self, pso: &Pso) {
        let Some(root) = pso.having(&["normals", "materials"]) else {
            return;
        };
        for at in pso.instances(root) {
            for (key, item) in entries(pso, root, at, "normals") {
                self.normals.insert(key, texture_ids(pso, item.0, item.1).into_iter().map(|(_, id)| id).collect());
            }
            for (key, item) in entries(pso, root, at, "materials") {
                self.materials.insert(key, texture_ids(pso, item.0, item.1));
            }
            // The albedos' map has no name this knows: any map whose
            // items state a `tintpalette`.
            let maps = root.members.iter().filter(|m| m.kind == kind::HASH_MAP);
            for map in maps {
                for (key, (item, item_at)) in map_entries(pso, root, at, map) {
                    if let Some(&palette) = property(pso, item, item_at, "tintpalette").first() {
                        self.palettes.insert(key, palette);
                    }
                }
            }
        }
    }

    /// Keeps a variant of a drawable once (catalogues repeat them).
    fn keep(&mut self, drawable: u64, variant: Variant) {
        let list = self.variants.entry(drawable).or_default();
        if !list.contains(&variant) {
            list.push(variant);
        }
    }

    /// The variants of the drawable named `name` (its stem, without the
    /// `.#dr` ending).
    pub fn of(&self, name: &str) -> &[Variant] {
        self.variants.get(&asset_key(name)).map_or(&[], Vec::as_slice)
    }

}

/// A map's entries in the struct at `at`: each key and its item (the
/// item's struct and where it is).
fn entries<'p>(pso: &'p Pso, owner: &Struct, at: usize, name: &str) -> Vec<(u64, (&'p Struct, usize))> {
    match owner.member(name).filter(|m| m.kind == kind::HASH_MAP) {
        Some(map) => map_entries(pso, owner, at, map),
        None => Vec::new(),
    }
}

/// The entries of the hash map member `map` of the struct at `at`.
fn map_entries<'p>(pso: &'p Pso, owner: &Struct, at: usize, map: &vg_game::pso::Member) -> Vec<(u64, (&'p Struct, usize))> {
    let Some(value) = owner.members.get((map.more >> 16) as usize) else {
        return Vec::new();
    };
    let (Some(item), Some(entry)) = (pso.find(value.more), pso.entry_size(owner, map)) else {
        return Vec::new();
    };
    // The entry is the key (8 bytes) then the item.
    let item_at = entry - item.size;
    pso.hash_map(at + map.offset, entry).into_iter().filter_map(|e| Some((pso.u64_at(e)?, (item, e + item_at)))).collect()
}

/// The words of the property `name` of an item's `properties` (a small
/// map of a name's hash to an array of hashes); none without it.
fn property(pso: &Pso, item: &Struct, at: usize, name: &str) -> Vec<u32> {
    let Some(properties) = item.member("properties").filter(|m| m.kind == kind::SMALL_MAP) else {
        return Vec::new();
    };
    let wanted = vg_game::pso::hash(name);
    pso.small_map(at + properties.offset, 0x18)
        .into_iter()
        .find(|&pair| pso.u32_at(pair) == Some(wanted))
        .map(|pair| pso.array(pair + 8, 4).into_iter().filter_map(|v| pso.u32_at(v)).collect())
        .unwrap_or_default()
}

/// The texture ids of an asset database item: its small map of a u32
/// key to a u64 value.
fn texture_ids(pso: &Pso, item: &Struct, at: usize) -> Vec<(u32, u64)> {
    let textures = item.members.iter().find(|m| {
        m.kind == kind::SMALL_MAP && item.members.get((m.more >> 16) as usize).is_some_and(|v| v.kind == kind::U64)
    });
    let Some(textures) = textures else {
        return Vec::new();
    };
    pso.small_map(at + textures.offset, 0x10).into_iter().filter_map(|pair| Some((pso.u32_at(pair)?, pso.u64_at(pair + 8)?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variant_takes_the_palette_of_the_first_item_up_its_parents_that_names_one() {
        let mut wardrobe = Wardrobe::default();
        wardrobe.items.insert(1, CatalogueItem { parent: 2, palette: 0, rows: [9, 9, 9] });
        wardrobe.items.insert(2, CatalogueItem { parent: 3, palette: 0xabc, rows: [1, 2, 3] });
        wardrobe.items.insert(3, CatalogueItem { parent: 0, palette: 0xdef, rows: [4, 5, 6] });
        let variant = |item| Variant { albedo: 0, normal: 0, material: 0, item };
        assert_eq!(wardrobe.palette_of(&variant(1)), Some((0xabc, [1, 2, 3])));
        assert_eq!(wardrobe.palette_of(&variant(3)), Some((0xdef, [4, 5, 6])));
        assert_eq!(wardrobe.palette_of(&variant(7)), None);
    }

    #[test]
    fn the_asset_key_is_murmur3_low_of_the_folded_name() {
        // MurmurHash3_x64_128("hello", seed 0) = cbd8a7b341bd9b02 5b1e906a48ae1d19
        // (the published reference; the low half is the first word).
        assert_eq!(murmur3_low(b"hello"), 0xcbd8_a7b3_41bd_9b02);
        assert_eq!(murmur3_low(b""), 0);
        assert_eq!(asset_key("HeLLo"), asset_key("hello"));
        assert_eq!(asset_key("a\\b"), asset_key("a/b"));
        // Past a block and a half: both tails.
        assert_eq!(murmur3_low(b"0123456789abcdefXYZ"), 0x99d3_7502_6c4a_901d);
        assert_eq!(murmur3_low(b"The quick brown fox jumps over the lazy dog"), 0xe34b_bc7b_bc07_1b6c);
    }
}

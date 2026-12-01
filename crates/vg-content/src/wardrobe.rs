//! Where a garment's textures come from. A character's garment drawable
//! names a placeholder texture (a checker) for its colour and normal;
//! the engine picks the real ones at run time from plain payloads
//! (`vg_game::pso`) in the packs' archive:
//!
//! * **the catalogue**: items, each with variants; a variant's `Asset`
//!   names a `Drawable`, an `Albedo`, a `Normal` and a `Material`, each
//!   by a 64-bit **asset key**;
//! * **the asset databases**: maps by asset key of `drawables` (with
//!   `properties`: tag words by their hash), `normals` and `materials`
//!   (each with a small map of texture ids by a parameter's hash).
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
//! A garment found in no variant has no textures this knows (measured: a
//! quarter of the drawables have variants); a guess (off by default,
//! labelled as one) takes the variant of the catalogue drawable whose
//! tag words are most like its own ([`Wardrobe::guess`]).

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
    /// The drawables' tag words (hashes), by drawable key.
    pub tags: HashMap<u64, Vec<u32>>,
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
                    self.keep(drawable, Variant { albedo: word(asset_at + a), normal: word(asset_at + n), material: word(asset_at + m) });
                }
            }
        }
    }

    /// Adds what one payload holds (a catalogue, an asset database, or
    /// nothing of either).
    pub fn add(&mut self, bytes: &[u8]) {
        let Some(pso) = Pso::read(bytes) else {
            return;
        };
        self.add_catalogue(&pso);
        self.add_database(&pso);
    }

    fn add_catalogue(&mut self, pso: &Pso) {
        let Some(asset) = pso.having(&["Drawable", "Albedo", "Normal", "Material"]) else {
            return;
        };
        let offset = |name: &str| asset.member(name).map_or(0, |m| m.offset);
        let fields = [offset("Drawable"), offset("Albedo"), offset("Normal"), offset("Material")];
        let holders = pso.structs.iter().filter_map(|s| {
            let m = s.member("Asset").filter(|m| m.kind == kind::STRUCT && m.more == asset.name)?;
            Some((s, m.offset))
        });
        for (variant, at) in holders {
            for start in pso.instances(variant) {
                let [d, a, n, m] = fields.map(|f| pso.u64_at(start + at + f).unwrap_or(0));
                if d != 0 {
                    self.keep(d, Variant { albedo: a, normal: n, material: m });
                }
            }
        }
    }

    fn add_database(&mut self, pso: &Pso) {
        let Some(root) = pso.having(&["drawables", "normals", "materials"]) else {
            return;
        };
        for at in pso.instances(root) {
            for (map, item) in entries(pso, root, at, "drawables") {
                if let Some(tags) = tag_words(pso, item.0, item.1) {
                    self.tags.insert(map, tags);
                }
            }
            for (key, item) in entries(pso, root, at, "normals") {
                self.normals.insert(key, texture_ids(pso, item.0, item.1).into_iter().map(|(_, id)| id).collect());
            }
            for (key, item) in entries(pso, root, at, "materials") {
                self.materials.insert(key, texture_ids(pso, item.0, item.1));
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

    /// The variants of the drawable named `name`.
    pub fn of(&self, name: &str) -> &[Variant] {
        self.variants.get(&asset_key(name)).map_or(&[], Vec::as_slice)
    }

    /// A guess where the drawable has no variant: the first variant
    /// with a colour of the catalogue drawable whose tag words are most
    /// like its own (the most shared over all of both), at least half
    /// alike. A guess only: a garment's texture fits its own drawable's
    /// coordinates, and another drawable's may not.
    pub fn guess(&self, name: &str) -> Option<Variant> {
        let own = self.tags.get(&asset_key(name))?;
        let alike = |tags: &[u32]| {
            let shared = tags.iter().filter(|w| own.contains(w)).count();
            let all = own.len() + tags.len() - shared;
            if all == 0 { 0.0 } else { shared as f32 / all as f32 }
        };
        self.variants
            .iter()
            .filter_map(|(key, variants)| {
                let variant = variants.iter().find(|v| v.albedo != 0)?;
                Some((alike(self.tags.get(key)?), *key, *variant))
            })
            .filter(|(score, ..)| *score >= 0.5)
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|(.., v)| v)
    }
}

/// A map's entries in the struct at `at`: each key and its item (the
/// item's struct and where it is).
fn entries<'p>(pso: &'p Pso, owner: &Struct, at: usize, name: &str) -> Vec<(u64, (&'p Struct, usize))> {
    let Some(map) = owner.member(name).filter(|m| m.kind == kind::HASH_MAP) else {
        return Vec::new();
    };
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

/// The tag words of a drawable's `properties`: every word of every
/// property (u32 hash to an array of u32 hashes).
fn tag_words(pso: &Pso, item: &Struct, at: usize) -> Option<Vec<u32>> {
    let properties = item.member("properties").filter(|m| m.kind == kind::SMALL_MAP)?;
    let words = pso.small_map(at + properties.offset, 0x18).into_iter().flat_map(|pair| {
        let values = pso.array(pair + 8, 4);
        values.into_iter().filter_map(|v| pso.u32_at(v))
    });
    Some(words.collect())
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

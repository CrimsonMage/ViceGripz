//! Where a model's textures are found. A material's texture names its
//! texture two ways ([`TextureRef`]): by a 64-bit id, which the texture
//! databases (`.ttpf`, [`Library`]) know, and by the hash of its name,
//! which texture dictionaries in the archives' memory images
//! (`dictionary.rs`) know.
//!
//! The order a reference is looked up in, measured on a dump:
//!
//! 1. the texture databases, by id: where a dictionary also holds the
//!    reference's name, its texture is a small copy (4x4 to 128x128
//!    against the database's 512x512 and up);
//! 2. the dictionaries of the model's own archive, by name (the models
//!    of a pack's archive, for one, have some of their textures there
//!    and nowhere else);
//! 3. the dictionaries shared by all, by name: those of `textures.rpf`
//!    and `data.rpf` in the dump's folder ([`SHARED_ARCHIVES`]).
//!
//! Measured on a dump: `textures.rpf` holds 1,356 dictionaries of 1,972
//! textures, `data.rpf` 75 of 880, a pack's world archive 145 of 113
//! (copies), `levels.rpf` 1,009 of 9; the characters' archive none. A
//! first pass over `levels.rpf` takes about half a minute (most of it
//! reading the start of each of its half a million images), the others
//! a second or less; after that the list kept in the cache folder is
//! read.
//!
//! A texture found in a dictionary is known by a **key** of the same
//! width as an id ([`Library::key`]): [`DICTIONARY_KEY`] set, the
//! archive's place on the library's shelf above bit 32 and the name's
//! hash below. Everything that keeps and decodes textures by their id
//! takes keys alike ([`Library::decode`], [`Library::info`]); the
//! databases are asked first, so a database id never reads as a key.
//!
//! An archive's dictionaries are looked for when a reference first needs
//! them, read from the cache folder where a pass found them before
//! (`dictionary::kept`), and kept on the shelf while the library lives.
//! An archive whose scan index is not in the cache folder is passed
//! over: it holds no dictionaries for this library.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::Error;
use crate::bc::{self, BcLayout, BcMips};
use crate::dictionary::{self, Dictionaries};
use crate::map::Mapped;
use crate::model::TextureRef;
use crate::pixels::Image;
use crate::scan::{self, Item};
use crate::textures::Library;

/// The bit that marks a key as a dictionary texture's.
pub const DICTIONARY_KEY: u64 = 1 << 63;

/// The keys of the title's defaults ([`TitleDefault`]): both marks set
/// and a small number (no dictionary key has a slot that large).
const TITLE_DEFAULT_KEY: u64 = DICTIONARY_KEY | HELD_KEY;

/// A texture the title binds where a material's own is in none of its
/// files (measured in a running frame: the same one-block textures in
/// every such draw). A reference's id is a key of the texture's content,
/// so one the dump's databases do not hold is a content the title does
/// not have either, and it binds these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleDefault {
    /// White (BC1 `ff ff ff ff 00 00 00 00`): a colour or emissive map.
    White,
    /// A specular map (BC1 `90 07 8f 07 ff ff ff ff`): no metal, rough.
    Specular,
}

impl TitleDefault {
    /// The key it is known by in place of a texture's.
    pub fn key(self) -> u64 {
        TITLE_DEFAULT_KEY | (self as u64 + 1)
    }

    /// The default `key` stands for, if it is one.
    pub fn of(key: u64) -> Option<TitleDefault> {
        match key {
            k if k == TitleDefault::White.key() => Some(TitleDefault::White),
            k if k == TitleDefault::Specular.key() => Some(TitleDefault::Specular),
            _ => None,
        }
    }

    /// Its one texel, as its block decodes: the white's every texel is
    /// its first colour; the specular's are its fourth (a third of the
    /// first and two of the second: red 0, green 60/63, blue 15⅓/31).
    pub fn texel(self) -> [u8; 4] {
        match self {
            TitleDefault::White => [255; 4],
            TitleDefault::Specular => [0, 243, 126, 255],
        }
    }

    /// What it is as a texture: one texel, sRGB for the colour.
    pub fn info(self) -> TextureInfo {
        let format = match self {
            TitleDefault::White => RGBA8_SRGB,
            TitleDefault::Specular => RGBA8,
        };
        TextureInfo { width: 1, height: 1, format, mips: 1 }
    }
}

/// The DXGI numbers of eight-bit RGBA, plain and sRGB.
const RGBA8: u32 = 28;
const RGBA8_SRGB: u32 = 29;

/// What marks the id of a texture a model's image holds, scoped to that
/// model ([`held_id`]).
pub const HELD_KEY: u64 = 1 << 62;

/// The id a texture a model's image holds goes by, and its materials name
/// it by (`scene::drawable_level`): its own id mixed with the hash of the
/// model's name (a 64-bit finaliser) into the bits below [`HELD_KEY`].
/// Models' own textures (tint palettes) can share an id, so kept by the id
/// alone every model drew with whichever came first; a reference's name
/// does not tell them apart either (materials name a model's one palette
/// by many names, none of them the palette's own, and other models' by the
/// same ones: by the name, a stand-in found another model's texture).
pub fn held_id(id: u64, model: u32) -> u64 {
    let mut x = id ^ (u64::from(model) << 32 | u64::from(model));
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    HELD_KEY | (x & (HELD_KEY - 1))
}

/// The archives in a dump's folder whose dictionaries every model's
/// textures are looked up in, in this order.
pub const SHARED_ARCHIVES: [&str; 2] = ["textures.rpf", "data.rpf"];

/// Where a reference's texture was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Found {
    /// In a texture database, by id.
    Database,
    /// In a dictionary of the model's own archive, by name.
    OwnDictionary,
    /// In a dictionary of a shared archive, by name.
    SharedDictionary,
    /// In the model's own image, by id.
    InImage,
}

/// What a texture is, whether a database or a dictionary holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureInfo {
    /// Texels across and down mip 0.
    pub width: u32,
    pub height: u32,
    /// DXGI format number.
    pub format: u32,
    /// Mips, mip 0 included.
    pub mips: u32,
}

/// An archive opened for its texture dictionaries.
struct ArchiveTextures {
    /// The archive and its payloads; `None` where it did not open, has no
    /// complete scan index or holds no dictionary.
    opened: Option<(Mapped, Vec<Item>)>,
    dictionaries: Dictionaries,
}

impl ArchiveTextures {
    /// The dictionaries of the archive at `path`, through `cache`.
    fn open(cache: Option<&Path>, path: &Path) -> ArchiveTextures {
        let index = cache.and_then(|cache| scan::load(cache, path).ok().flatten()).filter(scan::Index::complete);
        let (Some(cache), Some(index), Ok(file)) = (cache, index, Mapped::open(path)) else {
            return ArchiveTextures { opened: None, dictionaries: Dictionaries::default() };
        };
        let dictionaries = dictionary::kept(cache, path, file.bytes(), &index.items);
        // Without dictionaries nothing is read from it again.
        let opened = (!dictionaries.is_empty()).then_some((file, index.items));
        ArchiveTextures { opened, dictionaries }
    }

    fn holds(&self, name_hash: u32) -> bool {
        self.dictionaries.get(name_hash).is_some()
    }
}

/// An archive's place on the shelf, opened once by whichever thread asks
/// first (the others wait for it).
type Slot = Arc<OnceLock<ArchiveTextures>>;

/// The archives asked for so far, by their place on the shelf.
#[derive(Default)]
struct Opened {
    slots: Vec<Slot>,
    by_path: HashMap<PathBuf, u32>,
}

/// The texture dictionaries of archives, opened as they are asked for.
#[derive(Default)]
pub(crate) struct Shelf {
    /// The folder the archives' scan indexes (and their dictionaries) are
    /// kept in; without one no archive is opened.
    cache: Option<PathBuf>,
    /// The shared archives that exist, in lookup order.
    shared: Vec<PathBuf>,
    opened: Mutex<Opened>,
    /// The shared archives' texture aliases, read when first asked for.
    aliases: OnceLock<crate::aliases::Aliases>,
}

impl Shelf {
    /// A shelf for the dump in `dir` (none for an empty path), its
    /// archives' indexes under `cache`.
    pub(crate) fn new(cache: Option<PathBuf>, dir: &Path) -> Shelf {
        let in_dump = |name: &&str| (!dir.as_os_str().is_empty()).then(|| dir.join(name));
        let shared = SHARED_ARCHIVES.iter().filter_map(in_dump).filter(|path| path.is_file()).collect();
        Shelf { cache, shared, opened: Mutex::default(), aliases: OnceLock::new() }
    }

    /// The id the texture id `id` aliases (`aliases.rs`), if it is one;
    /// the tables are read at the first call.
    pub(crate) fn alias(&self, id: u64) -> Option<u64> {
        let aliases = self.aliases.get_or_init(|| {
            let Some(cache) = self.cache.as_deref() else {
                return crate::aliases::Aliases::default();
            };
            let aliases = crate::aliases::Aliases::read(cache, &self.shared);
            eprintln!("textures: {} aliases", aliases.len());
            aliases
        });
        aliases.resolve(id)
    }

    /// The archive at `path` and its place, opened if it is not yet. It
    /// is opened outside the shelf's lock (a first pass over a large
    /// archive takes minutes), so asking for other archives goes on.
    fn slot(&self, path: &Path) -> Option<(u32, Slot)> {
        let (at, slot) = {
            let mut opened = self.opened.lock().ok()?;
            match opened.by_path.get(path) {
                Some(&at) => (at, Arc::clone(&opened.slots[at as usize])),
                None => {
                    let at = opened.slots.len() as u32;
                    opened.slots.push(Slot::default());
                    opened.by_path.insert(path.to_path_buf(), at);
                    (at, Arc::clone(&opened.slots[at as usize]))
                }
            }
        };
        slot.get_or_init(|| ArchiveTextures::open(self.cache.as_deref(), path));
        Some((at, slot))
    }

    /// The archive at place `at`, if it is open.
    fn at(&self, at: u32) -> Option<Slot> {
        let slot = self.opened.lock().ok()?.slots.get(at as usize).cloned()?;
        slot.get().is_some().then_some(slot)
    }
}

/// The key of the texture of `name_hash` in the archive at `slot`.
fn dictionary_key(slot: u32, name_hash: u32) -> u64 {
    DICTIONARY_KEY | u64::from(slot) << 32 | u64::from(name_hash)
}

/// The archive's place and the name hash a dictionary key holds.
fn split_key(key: u64) -> Option<(u32, u32)> {
    (key & DICTIONARY_KEY != 0).then_some((((key & !DICTIONARY_KEY) >> 32) as u32, key as u32))
}

/// The mip of a texture `width` by `height` with `mips` mips to read for
/// at most `side` texels a side: the largest that fits, else the
/// smallest there is.
pub fn mip_for_side(width: u32, height: u32, mips: std::ops::Range<u32>, side: u32) -> u32 {
    let fits = |mip: &u32| width.max(height) >> mip <= side;
    mips.clone().find(fits).unwrap_or(mips.end.saturating_sub(1))
}

impl Library {
    /// Keeps the textures a model holds in its own image (`InImage`):
    /// from now on they are found by the ids its materials name them by,
    /// those no database holds.
    pub fn adopt(&self, textures: &[dictionary::InImage]) {
        if textures.is_empty() {
            return;
        }
        let Ok(mut held) = self.in_image.lock() else { return };
        for texture in textures.iter().filter(|t| self.find(t.id).is_none()) {
            held.entry(texture.id).or_insert_with(|| Arc::new(texture.clone()));
        }
    }

    /// The texture of `key` a model's image held, if one was adopted.
    fn held_in_image(&self, key: u64) -> Option<Arc<dictionary::InImage>> {
        self.in_image.lock().ok()?.get(&key).cloned()
    }

    /// Where the texture of `reference` is found, for a model read from
    /// the archive at `own` ([`Found`]; the order is this module's).
    pub fn found(&self, reference: &TextureRef, own: Option<&Path>) -> Option<Found> {
        let key = self.key(reference, own)?;
        if self.find(key).is_none() && self.held_in_image(key).is_some() {
            return Some(Found::InImage);
        }
        let Some((slot, _)) = split_key(key).filter(|_| self.find(key).is_none()) else {
            return Some(Found::Database);
        };
        let own_slot = own.and_then(|path| self.shelf().slot(path)).map(|(at, _)| at);
        Some(if own_slot == Some(slot) { Found::OwnDictionary } else { Found::SharedDictionary })
    }

    /// Every archive searched for a model read from `own` (own first, in
    /// lookup order) whose dictionaries hold a texture named `name_hash`,
    /// with what that texture is: for telling which of several the lookup
    /// took (`vicegripz materials`).
    pub fn holders(&self, name_hash: u32, own: Option<&Path>) -> Vec<(PathBuf, TextureInfo)> {
        let shelf = self.shelf();
        let archives = own.into_iter().chain(shelf.shared.iter().map(PathBuf::as_path));
        archives
            .filter_map(|path| {
                let (_, slot) = shelf.slot(path)?;
                let placed = slot.get()?.dictionaries.get(name_hash)?;
                Some((path.to_path_buf(), TextureInfo { width: placed.width, height: placed.height, format: placed.format, mips: placed.mips }))
            })
            .collect()
    }

    /// The key the texture of `reference` is known by, for a model read
    /// from the archive at `own`: its id where a database holds it, else
    /// a dictionary key ([`DICTIONARY_KEY`]); `None` where it is found
    /// nowhere.
    pub fn key(&self, reference: &TextureRef, own: Option<&Path>) -> Option<u64> {
        if self.held_in_image(reference.id).is_some() {
            return Some(reference.id);
        }
        // An alias is known by the id of the copy kept, so one upload
        // serves every id that names it.
        let id = self.shelf().alias(reference.id).unwrap_or(reference.id);
        if self.find(id).is_some() {
            return Some(id);
        }
        let name_hash = reference.name_hash?;
        let shelf = self.shelf();
        let mut archives = own.into_iter().chain(shelf.shared.iter().map(PathBuf::as_path));
        archives.find_map(|path| {
            let (at, slot) = shelf.slot(path)?;
            slot.get()?.holds(name_hash).then(|| dictionary_key(at, name_hash))
        })
    }

    /// What the texture of `key` (an id or a dictionary key) is.
    pub fn info(&self, key: u64) -> Option<TextureInfo> {
        if let Some(default) = TitleDefault::of(key) {
            return Some(default.info());
        }
        if let Some((_, entry)) = self.find(key) {
            let (width, height, format, mips) = (entry.width, entry.height, entry.format, entry.mips());
            return Some(TextureInfo { width, height, format, mips });
        }
        if let Some(held) = self.held_in_image(key) {
            let t = &held.texture;
            return Some(TextureInfo { width: t.width, height: t.height, format: t.format, mips: t.mips });
        }
        let (slot, name_hash) = split_key(key)?;
        let slot = self.shelf().at(slot)?;
        let placed = slot.get()?.dictionaries.get(name_hash)?;
        Some(TextureInfo { width: placed.width, height: placed.height, format: placed.format, mips: placed.mips })
    }

    /// The texture of `reference` as pixels, for a model read from the
    /// archive at `own`: its largest mip of at most `side` texels a side.
    pub fn decode_ref(&self, reference: &TextureRef, own: Option<&Path>, side: u32) -> Result<Image, Error> {
        let key = self
            .key(reference, own)
            .ok_or_else(|| Error::Unsupported(format!("no texture {:016x}", reference.id)))?;
        self.decode(key, side)
    }

    /// What the texture of `key` (an id or a dictionary key) is as plain
    /// mips (`bc.rs`), and which mips each of its parts holds; `None`
    /// where it is not found or is not a flat 2D texture of a block or
    /// RGBA8 format.
    pub fn bc_layout(&self, key: u64) -> Option<BcLayout> {
        if TitleDefault::of(key).is_some() {
            return None;
        }
        if let Some((file, entry)) = self.find(key) {
            return file.bc_layout(entry).ok();
        }
        let info = self.info(key)?;
        bc::unit(info.format)?;
        Some(BcLayout { format: info.format, width: info.width, height: info.height, levels: info.mips, parts: std::iter::once(0..info.mips).collect() })
    }

    /// The mips of part `part` of the texture of `key` as plain blocks
    /// (numbered as in [`BcLayout::parts`]): for a database texture only
    /// that part's chunks are unpacked; a dictionary texture is one part.
    pub fn decode_bc(&self, key: u64, part: usize) -> Result<BcMips, Error> {
        if let Some((file, entry)) = self.find(key) {
            return file.decode_bc(entry, part);
        }
        if part != 0 {
            return Err(Error::Unsupported(format!("a dictionary texture has no part {part}")));
        }
        if let Some(held) = self.held_in_image(key) {
            return Ok(held.decode_bc());
        }
        let missing = || Error::Unsupported(format!("no texture {key:016x}"));
        let (slot, name_hash) = split_key(key).ok_or_else(missing)?;
        let slot = self.shelf().at(slot).ok_or_else(missing)?;
        let archive = slot.get().ok_or_else(missing)?;
        let (file, items) = archive.opened.as_ref().ok_or_else(missing)?;
        archive.dictionaries.decode_bc(file.bytes(), items, name_hash)
    }

    /// The archive scanned for the dictionary texture of `key`, and its
    /// name hash: what reading it by name needs.
    fn dictionary_of(&self, key: u64) -> Result<(Slot, u32), Error> {
        let missing = || Error::Unsupported(format!("no texture {key:016x}"));
        let (slot, name_hash) = split_key(key).ok_or_else(missing)?;
        let slot = self.shelf().at(slot).ok_or_else(missing)?;
        Ok((slot, name_hash))
    }

    /// Mip `mip` of the dictionary volume of `key` (`Library::key`), its
    /// slices one after another as pixels.
    pub fn decode_volume(&self, key: u64, mip: u32) -> Result<crate::dictionary::Volume, Error> {
        let (slot, name_hash) = self.dictionary_of(key)?;
        let archive = slot.get().ok_or_else(|| Error::Unsupported(format!("no texture {key:016x}")))?;
        let (file, items) = archive.opened.as_ref().ok_or_else(|| Error::Unsupported(format!("no texture {key:016x}")))?;
        archive.dictionaries.decode_volume(file.bytes(), items, name_hash, mip)
    }

    /// The textures in the same dictionary as the dictionary texture of
    /// `key`, each by its name and key.
    pub fn beside(&self, key: u64) -> Result<Vec<(String, u64)>, Error> {
        let (slot_at, _) = split_key(key).ok_or_else(|| Error::Unsupported(format!("no texture {key:016x}")))?;
        let (slot, name_hash) = self.dictionary_of(key)?;
        let archive = slot.get().ok_or_else(|| Error::Unsupported(format!("no texture {key:016x}")))?;
        let (file, items) = archive.opened.as_ref().ok_or_else(|| Error::Unsupported(format!("no texture {key:016x}")))?;
        let named = archive.dictionaries.beside(file.bytes(), items, name_hash)?;
        Ok(named.into_iter().map(|(name, hash)| (name, dictionary_key(slot_at, hash))).collect())
    }

    /// The dictionary texture of `key` as pixels, its largest mip of at
    /// most `side` texels a side.
    pub(crate) fn decode_dictionary(&self, key: u64, side: u32) -> Result<Image, Error> {
        if let Some(default) = TitleDefault::of(key) {
            return Ok(Image { width: 1, height: 1, rgba: default.texel().to_vec() });
        }
        if let Some(held) = self.held_in_image(key) {
            return held.decode();
        }
        let missing = || Error::Unsupported(format!("no texture {key:016x}"));
        let (slot, name_hash) = split_key(key).ok_or_else(missing)?;
        let slot = self.shelf().at(slot).ok_or_else(missing)?;
        let archive = slot.get().ok_or_else(missing)?;
        let placed = archive.dictionaries.get(name_hash).ok_or_else(missing)?;
        let (file, items) = archive.opened.as_ref().ok_or_else(missing)?;
        let mip = mip_for_side(placed.width, placed.height, 0..placed.mips, side);
        archive.dictionaries.decode(file.bytes(), items, name_hash, mip)
    }
}

#[cfg(test)]
mod tests;

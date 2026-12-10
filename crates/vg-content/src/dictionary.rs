//! Texture dictionaries: memory images (`image.rs`) whose root is a
//! dictionary of textures, their pixels in the graphics segment. A
//! model's texture that is in no texture database is found here by the
//! hash of its name ([`crate::model::TextureRef::name_hash`]).
//!
//! The root has the form of a dictionary of drawables (`model.rs`):
//! +0x20 an array of u32 hashes of the textures' names
//! (`schema::hash`, the one-at-a-time hash of the name as written),
//! +0x30 an array of as many pointers to textures. A texture:
//!
//! ```text
//! +0x18 a pointer to its pixels in the graphics segment
//! +0x30 a pointer to a record with its name from +8
//! +0x38 u16 width, u16 height, u16 depth (layers, or a volume's
//!       slices), u8 shape (1 flat or an array, 2 cubes, 3 a volume:
//!       measured on a dump, the noise volumes are 3, the arrays of
//!       slices read one at a time are 1), u8 DXGI format
//! +0x42 u8 mips
//! ```
//!
//! The pixels are one console texture with all its mips in 4 KiB blocks
//! of the standard pattern (measured on a dump: each texture's space up
//! to the next one's is that layout's size, and the textures decode as
//! pictures; the display pattern does not).
//!
//! A dictionary comes in two images, a small copy and a full-size one
//! with the same names; [`Dictionaries`] keeps the larger texture.
//!
//! A pass over an archive looks at the start of each image's root first
//! and loads the system segment only of those with a dictionary's form
//! (two arrays of one count at +0x20 and +0x30) whose first entry, where
//! it lies in the first bytes of the segment, has a texture's form (a
//! dictionary of drawables has the root's form too). What it found is
//! kept in the cache folder beside the archive's scan index ([`kept`]).

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use vg_formats::texture::{Dimension, Layout, Swizzle, TextureDesc};

use crate::Error;
use crate::image::{self, Segment};
use crate::model::{array, pointer, u16_at, u32_at, u64_at};
use crate::pixels::{self, Image};
use crate::scan::{self, Item};

/// Texels across or down a texture at most.
const MAX_SIDE: u32 = 16384;
/// Mips a texture has at most.
const MAX_MIPS: u32 = 15;

/// One texture of a dictionary, before its pixels are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryTexture {
    /// The hash of its name: its key in the dictionary.
    pub name_hash: u32,
    /// Its name, if the image holds it (shown, never kept).
    pub name: Option<String>,
    /// Texels across mip 0.
    pub width: u32,
    /// Texels down mip 0.
    pub height: u32,
    /// Layers (1 for a 2D texture), or a volume's slices.
    pub depth: u32,
    /// Whether it is a volume (its depth halves with each mip).
    pub volume: bool,
    /// Mips, mip 0 included.
    pub mips: u32,
    /// DXGI format number.
    pub format: u32,
    /// Where its pixels start in the graphics segment.
    pub data: usize,
}

impl DictionaryTexture {
    /// Where its mips lie in its pixels.
    pub fn layout(&self) -> Result<Layout, Error> {
        Layout::new(&TextureDesc {
            dimension: if self.volume { Dimension::Tex3d } else { Dimension::Tex2d },
            width: self.width,
            height: self.height,
            depth_or_array: self.depth,
            mips: self.mips,
            format: self.format,
            samples: 1,
            swizzle: Swizzle::SW_4KB_S,
        })
        .map_err(Error::Layout)
    }
}

/// A texture a model's image holds itself, its pixels copied out: found
/// by the id the model's materials name it by. Only a single row of
/// texels is taken (a tint palette, `look.rs`): such a row lies in the
/// image as it is, not tiled (measured: a ramp of colours for its width,
/// then other data; its start not on a 4 KiB boundary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InImage {
    pub id: u64,
    /// Its form (one row, one mip); its pixels are `pixels`.
    pub texture: DictionaryTexture,
    /// The row, as many units of its format as it is wide.
    pub pixels: std::sync::Arc<[u8]>,
}

impl InImage {
    /// Its row as pixels.
    pub fn decode(&self) -> Result<Image, Error> {
        pixels::to_rgba(self.texture.format, &self.pixels, self.texture.width, 1)
    }

    /// Its row as plain mips (`bc.rs`): one mip of one row of texels.
    pub fn decode_bc(&self) -> crate::bc::BcMips {
        let row_bytes = self.pixels.len() as u32;
        let mip = crate::bc::BcMip { level: 0, width: self.texture.width, height: 1, row_bytes, rows: 1, bytes: self.pixels.to_vec() };
        crate::bc::BcMips { format: self.texture.format, mips: vec![mip] }
    }
}

/// The texture `texture` a model's image holds itself, its row copied out
/// of the graphics segment, found by `id`; `None` unless it is a single
/// row of one mip in a format given as texels, whose bytes lie within the
/// segment.
pub fn in_image(texture: &DictionaryTexture, graphics: &[u8], id: u64) -> Option<InImage> {
    let (unit_bytes, 1) = crate::bc::unit(texture.format)? else {
        return None;
    };
    if (texture.height, texture.depth, texture.mips) != (1, 1, 1) {
        return None;
    }
    let size = usize::try_from(texture.width * unit_bytes).ok()?;
    let pixels = graphics.get(texture.data..texture.data.checked_add(size)?)?.into();
    Some(InImage { id, texture: DictionaryTexture { data: 0, ..texture.clone() }, pixels })
}

/// Textures a model's image holds itself listed at most.
const MAX_OWN: usize = 256;

/// The textures a drawable's image holds itself (tint palettes, for one):
/// its materials' group at `group` has at +0x30 a pointer to a list of
/// pointers to textures of the form above, which ends where an entry is
/// no texture. Each comes with the id its name record holds (at +8, as a
/// material's reference has it), which is how materials name them.
pub fn own_textures(system: &[u8], group: usize) -> Vec<(u64, DictionaryTexture)> {
    let Some(list) = pointer(system, group + 0x30) else {
        return Vec::new();
    };
    (0..MAX_OWN)
        .map_while(|i| {
            let object = pointer(system, list + 8 * i)?;
            let record = pointer(system, object + 0x30)?;
            let id = u64_at(system, record + 8)?;
            // The name's hash, where the record states one (as a
            // material's reference has it): models share an id for their
            // own palettes, each named apart.
            let name_hash = (u64_at(system, record + 0x10) == Some(crate::model::NAMED_BY_HASH)).then(|| u64_at(system, record + 0x18)).flatten().map_or(0, |v| v as u32);
            let texture = texture_at(system, object, name_hash)?;
            Some((id, texture))
        })
        .collect()
}

/// The texture at `at` of the system segment `system`, keyed
/// `name_hash`, if what lies there has a texture's form.
fn texture_at(system: &[u8], at: usize, name_hash: u32) -> Option<DictionaryTexture> {
    let (Segment::Graphics, data) = image::pointer(u64_at(system, at + 0x18)?)? else {
        return None;
    };
    let name = pointer(system, at + 0x30).and_then(|record| record_name(system, record));
    let side = |offset: usize| {
        u16_at(system, at + offset).map(u32::from).filter(|side| (1..=MAX_SIDE).contains(side))
    };
    let mips = u32::from(*system.get(at + 0x42)?);
    let texture = DictionaryTexture {
        name_hash,
        name,
        width: side(0x38)?,
        height: side(0x3a)?,
        depth: side(0x3c)?,
        volume: *system.get(at + 0x3e)? == VOLUME_SHAPE,
        mips,
        format: u32::from(*system.get(at + 0x3f)?),
        data,
    };
    // A format and size a console texture can have.
    let laid_out = (1..=MAX_MIPS).contains(&mips) && texture.layout().is_ok();
    laid_out.then_some(texture)
}

/// The shape byte (+0x3e) of a volume.
const VOLUME_SHAPE: u8 = 3;

/// The name in the record at `record` (from its +8), if it is one.
fn record_name(system: &[u8], record: usize) -> Option<String> {
    let rest = system.get(record + 8..(record + 8 + 256).min(system.len()))?;
    let end = rest.iter().position(|&byte| byte == 0)?;
    let text = std::str::from_utf8(&rest[..end]).ok()?;
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic())).then(|| text.to_owned())
}

/// Bytes of a root a dictionary's form is told by.
const ROOT: usize = 0x40;

/// Whether `root`, the start of an image's system segment, has the form
/// of a dictionary: at +0x20 and +0x30 arrays (a pointer into the system
/// segment, a count and a capacity) of one count.
fn dictionary_shaped(root: &[u8]) -> bool {
    let array = |at: usize| {
        let start = image::pointer(u64_at(root, at)?)?;
        let (count, capacity) = (u16_at(root, at + 8)?, u16_at(root, at + 10)?);
        (start.0 == Segment::System && count > 0 && count <= capacity).then_some(count)
    };
    array(0x20).is_some_and(|count| array(0x30) == Some(count))
}

/// Bytes of a system segment's start its first entry is looked for in.
const START: usize = 16 << 10;

/// Whether the first entry of the dictionary whose system segment starts
/// with `start` may be a texture: it has a texture's form, or it lies
/// beyond `start`, so only the whole segment can tell.
fn first_may_be_texture(start: &[u8]) -> bool {
    let Some((Segment::System, values)) = u64_at(start, 0x30).and_then(image::pointer) else {
        return false;
    };
    // The array of entries lies beyond the start.
    let Some(first) = u64_at(start, values) else {
        return true;
    };
    match image::pointer(first) {
        Some((Segment::System, at)) if at + 0x48 <= start.len() => texture_at(start, at, 0).is_some(),
        Some((Segment::System, _)) => true,
        _ => false,
    }
}

/// The textures of the image whose system segment is `system`, in the
/// dictionary's order; `None` if its root is not a dictionary of
/// textures.
pub fn read(system: &[u8]) -> Option<Vec<DictionaryTexture>> {
    let (hashes, count) = array(system, 0x20)?;
    let (values, value_count) = array(system, 0x30)?;
    if count != value_count {
        return None;
    }
    (0..count)
        .map(|i| texture_at(system, pointer(system, values + 8 * i)?, u32_at(system, hashes + 4 * i)?))
        .collect()
}

/// Mip `mip` of `texture` out of the graphics segment `graphics`, as
/// pixels.
pub fn decode(texture: &DictionaryTexture, graphics: &[u8], mip: u32) -> Result<Image, Error> {
    if texture.depth != 1 {
        return Err(Error::Unsupported(format!("a dictionary texture of {} layers", texture.depth)));
    }
    let layout = texture.layout()?;
    let end = texture.data.checked_add(layout.size as usize);
    let tiled = end
        .and_then(|end| graphics.get(texture.data..end))
        .ok_or(Error::Corrupt("a texture's pixels lie outside the image"))?;
    let placed = layout.mips.get(mip as usize).ok_or_else(|| Error::Unsupported(format!("no mip {mip}")))?;
    let row = placed.width as usize * layout.element_bytes as usize;
    let plane = row * placed.height as usize;
    let mut linear = vec![0u8; plane];
    layout.detile(tiled, mip, 0, &mut linear, row, plane).map_err(Error::Layout)?;
    pixels::to_rgba(texture.format, &linear, (texture.width >> mip).max(1), (texture.height >> mip).max(1))
}

/// Mip `mip` of the volume `texture` out of the graphics segment
/// `graphics`: its slices one after another, each as pixels.
pub fn decode_volume(texture: &DictionaryTexture, graphics: &[u8], mip: u32) -> Result<Volume, Error> {
    if !texture.volume {
        return Err(Error::Unsupported("not a volume".into()));
    }
    let layout = texture.layout()?;
    let end = texture.data.checked_add(layout.size as usize);
    let tiled = end
        .and_then(|end| graphics.get(texture.data..end))
        .ok_or(Error::Corrupt("a texture's pixels lie outside the image"))?;
    let placed = layout.mips.get(mip as usize).ok_or_else(|| Error::Unsupported(format!("no mip {mip}")))?;
    let row = placed.width as usize * layout.element_bytes as usize;
    let plane = row * placed.height as usize;
    let mut linear = vec![0u8; plane * placed.depth as usize];
    layout.detile(tiled, mip, 0, &mut linear, row, plane).map_err(Error::Layout)?;
    let (width, height) = ((texture.width >> mip).max(1), (texture.height >> mip).max(1));
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4 * placed.depth as usize);
    for slice in linear.chunks_exact(plane) {
        rgba.extend_from_slice(&pixels::to_rgba(texture.format, slice, width, height)?.rgba);
    }
    Ok(Volume { width, height, depth: placed.depth, rgba })
}

/// A volume's mip as pixels: `depth` slices of `width` by `height`, one
/// after another, four bytes a texel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub rgba: Vec<u8>,
}

/// Every mip of `texture` out of the graphics segment `graphics`, as
/// plain blocks (`bc.rs`), the largest first.
pub fn decode_bc(texture: &DictionaryTexture, graphics: &[u8]) -> Result<crate::bc::BcMips, Error> {
    if texture.depth != 1 {
        return Err(Error::Unsupported(format!("a dictionary texture of {} layers", texture.depth)));
    }
    let layout = texture.layout()?;
    let end = texture.data.checked_add(layout.size as usize);
    let tiled = end
        .and_then(|end| graphics.get(texture.data..end))
        .ok_or(Error::Corrupt("a texture's pixels lie outside the image"))?;
    let mips = (0..texture.mips)
        .map(|mip| crate::bc::detile_mip(&layout, tiled, mip, mip, (texture.width, texture.height)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(crate::bc::BcMips { format: texture.format, mips })
}

/// What a texture of [`Dictionaries`] is, before its pixels are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    /// The item of the archive's list its image starts at.
    pub image: u32,
    /// Its place in the image's dictionary.
    pub index: u32,
    /// Texels across and down mip 0.
    pub width: u32,
    pub height: u32,
    /// Its mips, mip 0 included.
    pub mips: u32,
    /// DXGI format number.
    pub format: u32,
}

impl Placed {
    fn texels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

/// The texture dictionaries of an archive, each texture found by the
/// hash of its name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dictionaries {
    by_hash: HashMap<u32, Placed>,
    images: usize,
}

impl Dictionaries {
    /// Every texture dictionary among the memory images of the archive
    /// whose bytes are `bytes` and whose payloads are `items`. Of
    /// textures with one name the largest stays, the first of equals.
    pub fn scan(bytes: &[u8], items: &[Item]) -> Dictionaries {
        let mut found = Dictionaries::default();
        let shaped = |at: &usize| {
            let root = scan::start(bytes, &items[*at], ROOT).is_ok_and(|root| dictionary_shaped(&root));
            root && scan::start(bytes, &items[*at], START).is_ok_and(|start| first_may_be_texture(&start))
        };
        for at in (0..items.len()).filter(|&at| image::group(items, at).is_some()).filter(shaped) {
            let Ok(Some(system)) = image::load_system(bytes, items, at) else {
                continue;
            };
            if let Some(textures) = read(&system) {
                found.add(at as u32, &textures);
            }
        }
        found
    }

    /// Adds the textures of the dictionary whose image starts at item
    /// `image`.
    pub fn add(&mut self, image: u32, textures: &[DictionaryTexture]) {
        self.images += 1;
        for (index, texture) in textures.iter().enumerate() {
            let placed = Placed {
                image,
                index: index as u32,
                width: texture.width,
                height: texture.height,
                mips: texture.mips,
                format: texture.format,
            };
            self.keep(texture.name_hash, placed);
        }
    }

    /// Keeps `placed` under `name_hash` unless a larger texture is kept.
    fn keep(&mut self, name_hash: u32, placed: Placed) {
        let kept = self.by_hash.entry(name_hash).or_insert(placed);
        if placed.texels() > kept.texels() {
            *kept = placed;
        }
    }

    /// Textures known (distinct names).
    pub fn len(&self) -> usize {
        self.by_hash.len()
    }

    /// Whether no texture is known.
    pub fn is_empty(&self) -> bool {
        self.by_hash.is_empty()
    }

    /// Images that are texture dictionaries.
    pub fn images(&self) -> usize {
        self.images
    }

    /// The texture of this name hash, if one is known.
    pub fn get(&self, name_hash: u32) -> Option<&Placed> {
        self.by_hash.get(&name_hash)
    }

    /// Every texture known, by name hash, in no set order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &Placed)> {
        self.by_hash.iter().map(|(&hash, placed)| (hash, placed))
    }

    /// Dictionaries made of textures already placed, as a list kept on
    /// disk gives them back; `images` is how many images they came from.
    pub fn of(placed: impl IntoIterator<Item = (u32, Placed)>, images: usize) -> Dictionaries {
        let mut out = Dictionaries { by_hash: HashMap::new(), images };
        for (hash, placed) in placed {
            out.keep(hash, placed);
        }
        out
    }

    /// Mip `mip` of the texture of this name hash, as pixels, out of the
    /// archive scanned (its bytes and payloads).
    pub fn decode(&self, bytes: &[u8], items: &[Item], name_hash: u32, mip: u32) -> Result<Image, Error> {
        let (texture, image) = self.texture(bytes, items, name_hash)?;
        decode(&texture, &image.graphics, mip)
    }

    /// Mip `mip` of the volume of this name hash, out of the archive
    /// scanned (its bytes and payloads).
    pub fn decode_volume(&self, bytes: &[u8], items: &[Item], name_hash: u32, mip: u32) -> Result<Volume, Error> {
        let (texture, image) = self.texture(bytes, items, name_hash)?;
        decode_volume(&texture, &image.graphics, mip)
    }

    /// The names and name hashes of the textures in the same dictionary
    /// as the texture of `name_hash` (its own among them), out of the
    /// archive scanned: where a dictionary holds the textures of one
    /// system, the others of it found by their names.
    pub fn beside(&self, bytes: &[u8], items: &[Item], name_hash: u32) -> Result<Vec<(String, u32)>, Error> {
        let (_, image) = self.texture(bytes, items, name_hash)?;
        let textures = read(&image.system).ok_or(Error::Corrupt("a texture dictionary no longer reads"))?;
        Ok(textures.into_iter().filter_map(|t| Some((t.name?, t.name_hash))).collect())
    }

    /// Every mip of the texture of this name hash as plain blocks, out of
    /// the archive scanned (its bytes and payloads).
    pub fn decode_bc(&self, bytes: &[u8], items: &[Item], name_hash: u32) -> Result<crate::bc::BcMips, Error> {
        let (texture, image) = self.texture(bytes, items, name_hash)?;
        decode_bc(&texture, &image.graphics)
    }

    /// The texture of this name hash and the image it is read from.
    fn texture(&self, bytes: &[u8], items: &[Item], name_hash: u32) -> Result<(DictionaryTexture, image::Image), Error> {
        let placed = self
            .get(name_hash)
            .ok_or_else(|| Error::Unsupported(format!("no texture named {name_hash:08x}")))?;
        let image = image::load(bytes, items, placed.image as usize)?;
        let textures = read(&image.system).ok_or(Error::Corrupt("a texture dictionary no longer reads"))?;
        let texture = textures
            .get(placed.index as usize)
            .cloned()
            .ok_or(Error::Corrupt("a texture dictionary lost a texture"))?;
        Ok((texture, image))
    }
}

/// The start of a kept list of dictionaries.
const MAGIC: &[u8; 8] = b"VGTEXDC1";
/// Header: the magic, then the archive's size and time of last change,
/// its payloads, the dictionaries' images and the textures listed.
const HEADER: usize = 48;
/// A texture listed: its name's hash, then [`Placed`]'s six words.
const RECORD: usize = 28;

/// Where the dictionaries of `archive` are kept under `cache`.
pub fn kept_path(cache: &Path, archive: &Path) -> PathBuf {
    crate::cachekey::archive_file(cache, archive, "textures")
}

/// The dictionaries kept for `archive`, if of the file as it is now and
/// of a list of `items` payloads.
pub fn load(cache: &Path, archive: &Path, items: usize) -> Result<Option<Dictionaries>, Error> {
    let Ok(bytes) = std::fs::read(kept_path(cache, archive)) else {
        return Ok(None);
    };
    if bytes.len() < HEADER || &bytes[..8] != MAGIC {
        return Ok(None);
    }
    let word = |n: usize| u64::from_le_bytes(std::array::from_fn(|i| bytes[8 + 8 * n + i]));
    let (size, modified) = crate::cachekey::stamp(archive)?;
    let records = &bytes[HEADER..];
    let fits = (word(0), word(1), word(2)) == (size, modified, items as u64)
        && records.len() as u64 == word(4) * RECORD as u64;
    if !fits {
        return Ok(None);
    }
    let int = |r: &[u8], n: usize| u32::from_le_bytes(std::array::from_fn(|i| r[4 * n + i]));
    let placed = records.chunks_exact(RECORD).map(|r| {
        let placed = Placed {
            image: int(r, 1),
            index: int(r, 2),
            width: int(r, 3),
            height: int(r, 4),
            mips: int(r, 5),
            format: int(r, 6),
        };
        (int(r, 0), placed)
    });
    Ok(Some(Dictionaries::of(placed, word(3) as usize)))
}

/// Keeps `found`, the dictionaries of `archive` with a list of `items`
/// payloads, under `cache`.
pub fn save(cache: &Path, archive: &Path, items: usize, found: &Dictionaries) -> Result<(), Error> {
    let (size, modified) = crate::cachekey::stamp(archive)?;
    let mut out = MAGIC.to_vec();
    for word in [size, modified, items as u64, found.images() as u64, found.len() as u64] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    let mut listed: Vec<(u32, &Placed)> = found.iter().collect();
    listed.sort_by_key(|&(hash, _)| hash);
    for (hash, p) in listed {
        for word in [hash, p.image, p.index, p.width, p.height, p.mips, p.format] {
            out.extend_from_slice(&word.to_le_bytes());
        }
    }
    std::fs::create_dir_all(cache)?;
    let path = kept_path(cache, archive);
    let temporary = path.with_extension("textures-new");
    std::fs::File::create(&temporary)?.write_all(&out)?;
    Ok(std::fs::rename(temporary, path)?)
}

/// The dictionaries of `archive` (its bytes and payloads): those kept
/// under `cache`, else found by a pass and kept there (a cache that
/// cannot be written only costs the pass the next time).
pub fn kept(cache: &Path, archive: &Path, bytes: &[u8], items: &[Item]) -> Dictionaries {
    if let Ok(Some(found)) = load(cache, archive, items.len()) {
        return found;
    }
    let found = Dictionaries::scan(bytes, items);
    let _ = save(cache, archive, items.len(), &found);
    found
}

#[cfg(test)]
pub(crate) mod tests;

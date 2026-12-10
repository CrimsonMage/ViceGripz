//! Models out of memory images, by following the structures from the
//! image's root instead of pairing buffers by their sizes.
//!
//! An image of pages without a directory has no types written in it; a
//! structure is known by its form and by what points at it. Three roots
//! hold models:
//!
//! * a **drawable** is the root itself;
//! * a **fragment** points at its drawable at +0x18;
//! * a **dictionary** has at +0x20 an array of name hashes and at +0x30
//!   an array of as many pointers to drawables.
//!
//! A drawable: +0x10 a pointer to its materials' group (there at +0x10 an
//! array of pointers to materials, and at +0x30 a pointer to a list of
//! the textures the image holds itself, `dictionary.rs`); +0x20 the middle and radius of a
//! sphere about it, +0x30 and +0x40 the corners of its box; +0x50 four
//! pointers, one per level of detail from the finest (0 for a level it
//! lacks), each to an array of pointers to parts; +0xa8 a pointer to its
//! name. A fragment has its name at the same place.
//!
//! A part: +0x08 an array of pointers to geometries, +0x20 a pointer to
//! one 16-bit material number per geometry, +0x34 its render mask
//! ([`MAIN_VIEW`]). A geometry: +0x08 a pointer
//! to the record of its vertex block, +0x40 a pointer to a pointer to
//! the record of its meshlet group (`mesh.rs` reads both buffers).
//!
//! A material: +0x00 the hash of its shader's name, +0x08 a pointer to a
//! pointer to its constants, +0x10 a pointer to a table of pointers to
//! textures, +0x20 a pointer to its parameters: a byte, the number of
//! texture parameters, then from +8 a pair per parameter (the hash of its
//! name, and a word). A texture's word is four times its place in the
//! table; behind the textures come the values, whose word is 3 in its
//! low byte, the value's place in the constants in bytes in bits 8 to 19
//! and its size in bytes in bits 20 to 31 (a float 4, a vector of four
//! 16), the constants packed as a shader's constant
//! buffer is (a vector does not cross sixteen bytes). The list ends with
//! a pair whose word is 0. A texture has at +0x30 a pointer to its name
//! record: at +8 the 64-bit id the texture databases know it by, and
//! where +0x10 holds [`NAMED_BY_HASH`], at +0x18 the hash of its name
//! (`schema::hash`), which texture dictionaries know it by
//! (`dictionary.rs`); a texture in no database is found that way.
//!
//! An array here is a pointer, a 16-bit count and a 16-bit capacity.

use crate::image::{GRAPHICS_BASE, Image, SYSTEM_BASE};
use crate::mesh::{self, Block, Mesh};

const DRAWABLE: usize = 0xb0;
/// The bit of a part's render mask (+0x34 of the part) set where the part
/// is drawn in the main view. Surveyed over every 40th model of the
/// world (9,598): ordinary parts have it (masks 0xff, 0x7f, 0x81, ...);
/// the parts without it are proxies for other passes, beside a part with
/// it: a palm's six-triangle crossed cards spanning the whole tree
/// (0x84), a road cone's 68-triangle stand-in cone and fences' simpler
/// copies (0x82), bottles' coarse copies (0xae); and alone, rain and
/// door-frame proxies and effect dummies (0xc0, 0xf8, 0x80).
pub const MAIN_VIEW: u8 = 1;
/// Levels of detail a drawable has room for.
pub const LEVELS: usize = 4;
/// Where a drawable states how far each level is drawn: four floats, the
/// finest level's first (measured on the dump: a model of four levels
/// switches at 29.5, 41.2 and 57.8 m, its last 9998; a model of one level
/// states 9998 for all four).
pub const LEVEL_DISTANCES: usize = 0x70;
/// The distance a drawable states for a level drawn however far.
pub const ALWAYS: f32 = 9998.0;

/// A buffer of 32-bit words in the graphics segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Words {
    pub offset: usize,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    pub vertices: Words,
    pub triangles: Words,
    /// Which of the drawable's materials it is drawn with.
    pub material: usize,
    /// The number of its part in its level (whose palette its skin's
    /// bones are numbers into, [`palette`]).
    pub part: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureRef {
    /// The hash of the parameter's name.
    pub parameter: u32,
    /// The id the texture databases know the texture by.
    pub id: u64,
    /// The hash of the texture's name, where its record states one: the
    /// key texture dictionaries know it by (`dictionary.rs`).
    pub name_hash: Option<u32>,
}

/// What marks a texture's name record that states the hash of the
/// texture's name (at +0x10; the hash at +0x18).
pub const NAMED_BY_HASH: u64 = 6;

/// A value parameter of a material: a float or a vector of up to four.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Value {
    /// The hash of the parameter's name.
    pub parameter: u32,
    /// Where it lies in the material's constants, in bytes.
    pub offset: u16,
    /// Its floats (1 to 4) and their values.
    pub count: u8,
    pub value: [f32; 4],
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Material {
    /// The hash of its shader's name.
    pub shader: u32,
    /// Its texture parameters that have a texture, in parameter order.
    pub textures: Vec<TextureRef>,
    /// Each of `textures`' place in the material's table of textures (the
    /// parameter's word over four): where the title's programs find it.
    pub places: Vec<u8>,
    /// Its value parameters, in parameter order.
    pub values: Vec<Value>,
    /// The first bytes of its second block of constants, where it has
    /// one (the layered shaders keep their layers' values there; the
    /// material lists no names for them).
    pub second: Vec<u8>,
    /// The bucket it is drawn in (+0x39; +0x3c holds one bit of it, a
    /// mask): 0 the solid, 2 the decals, 3 the alpha-tested (cut-out)
    /// ones, as measured on an interior's materials (a window's grille, a
    /// `standard` material with an alpha of holes, is in 3).
    pub bucket: u8,
}

/// The draw bucket of the alpha-tested materials ([`Material::bucket`]).
pub const CUTOUT_BUCKET: u8 = 3;
/// The draw bucket of the decals ([`Material::bucket`]): drawn over the
/// solid surfaces.
pub const DECAL_BUCKET: u8 = 2;

impl Material {
    /// The value of the parameter whose name hashes to `parameter`.
    pub fn value(&self, parameter: u32) -> Option<&Value> {
        self.values.iter().find(|v| v.parameter == parameter)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Drawable {
    /// Where it lies in the system segment.
    pub at: usize,
    /// The middle and radius of the sphere about it.
    pub sphere: [f32; 4],
    /// The corners of its box.
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// The geometries of each level of detail, the finest first.
    pub levels: [Vec<Geometry>; LEVELS],
    /// The render mask of each part of each level, by part number
    /// ([`MAIN_VIEW`]).
    pub part_masks: [Vec<u8>; LEVELS],
    /// How far from the eye each level is drawn, in metres
    /// ([`LEVEL_DISTANCES`]): a level out to its distance, the next one
    /// beyond. [`ALWAYS`] (9998) where a level has no limit.
    pub level_distances: [f32; LEVELS],
    pub materials: Vec<Material>,
    /// Where its materials' group lies: there at +0x30 the list of the
    /// textures the image holds itself, such as tint palettes
    /// (`dictionary::own_textures`).
    pub own_textures: Option<usize>,
}

impl Drawable {
    /// The finest level of detail the drawable has.
    pub fn finest(&self) -> &[Geometry] {
        self.finest_level().map_or(&[], |level| self.levels[level].as_slice())
    }

    /// The number of the finest level of detail it has.
    pub fn finest_level(&self) -> Option<usize> {
        self.levels.iter().position(|l| !l.is_empty())
    }

    /// Whether the part `part` of level `level` is drawn in the main view
    /// (its render mask has [`MAIN_VIEW`]).
    pub fn in_main_view(&self, level: usize, part: u16) -> bool {
        self.part_masks.get(level).and_then(|m| m.get(usize::from(part))).is_some_and(|m| m & MAIN_VIEW != 0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
    Drawable,
    Fragment,
    Dictionary,
}

/// The models of one image.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub root: Root,
    /// The drawables with the hash each is known by: a drawable's and a
    /// fragment's is the hash of its name in lower case (a drawable's
    /// without the ending behind its last dot), a dictionary's entries
    /// have theirs in the dictionary. 0 without a name.
    pub drawables: Vec<(u32, Drawable)>,
}

pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

pub(crate) fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    u32_at(bytes, at).map(f32::from_bits)
}

/// The pointer at `at`, if it leads into the system segment `bytes`.
pub(crate) fn pointer(bytes: &[u8], at: usize) -> Option<usize> {
    let value = u64_at(bytes, at)?;
    let offset = value.checked_sub(SYSTEM_BASE)?;
    (offset < bytes.len() as u64 && offset & 3 == 0).then_some(offset as usize)
}

/// The array at `at`: where its elements start and how many there are.
pub(crate) fn array(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let start = pointer(bytes, at)?;
    let (count, capacity) = (u16_at(bytes, at + 8)?, u16_at(bytes, at + 10)?);
    (count > 0 && count <= capacity).then_some((start, usize::from(count)))
}

/// The buffer of 32-bit words the record at `at` describes.
fn words(bytes: &[u8], at: usize) -> Option<Words> {
    let count = u32_at(bytes, at + 8)?;
    let element = u16_at(bytes, at + 12)?;
    let offset = u64_at(bytes, at + 0x18)?.checked_sub(GRAPHICS_BASE)?;
    (element == 4 && offset < 0x1000_0000).then_some(Words {
        offset: offset as usize,
        count: count as usize,
    })
}

fn geometries(bytes: &[u8], part: usize, number: u16, out: &mut Vec<Geometry>) -> Option<()> {
    let (start, count) = array(bytes, part + 8)?;
    let materials = pointer(bytes, part + 0x20);
    for i in 0..count {
        let Some(geometry) = pointer(bytes, start + 8 * i) else {
            continue;
        };
        let vertices = pointer(bytes, geometry + 8).and_then(|at| words(bytes, at));
        let triangles = pointer(bytes, geometry + 0x40)
            .and_then(|at| pointer(bytes, at))
            .and_then(|at| words(bytes, at));
        let material = materials.and_then(|at| u16_at(bytes, at + 2 * i));
        if let (Some(vertices), Some(triangles)) = (vertices, triangles) {
            out.push(Geometry {
                vertices,
                triangles,
                material: usize::from(material.unwrap_or(0)),
                part: number,
            });
        }
    }
    Some(())
}

/// Bytes of a material's second block of constants kept: as far as the
/// layered shaders' values read (`look::Uber`).
const SECOND_BYTES: usize = 0x1b0;

fn material(bytes: &[u8], at: usize) -> Option<Material> {
    let shader = u32_at(bytes, at)?;
    let mut textures = Vec::new();
    let mut places = Vec::new();
    let mut values = Vec::new();
    let mut second = Vec::new();
    if let (Some(table), Some(parameters)) = (pointer(bytes, at + 0x10), pointer(bytes, at + 0x20))
    {
        let count = usize::from(*bytes.get(parameters + 1)?);
        for k in 0..count {
            let pair = parameters + 8 + 8 * k;
            let (Some(parameter), Some(place)) = (u32_at(bytes, pair), u32_at(bytes, pair + 4))
            else {
                break;
            };
            let reference = pointer(bytes, table + place as usize * 2)
                .and_then(|texture| pointer(bytes, texture + 0x30))
                .and_then(|named| texture_ref(bytes, named, parameter));
            if let Some(reference) = reference {
                textures.push(reference);
                places.push((place / 4) as u8);
            }
        }
        if let Some(constants) = pointer(bytes, at + 8).and_then(|p| pointer(bytes, p)) {
            values = value_parameters(bytes, parameters + 8 + 8 * count, constants);
        }
        second = pointer(bytes, at + 8)
            .and_then(|p| pointer(bytes, p + 8))
            .map(|block| bytes[block..(block + SECOND_BYTES).min(bytes.len())].to_vec())
            .unwrap_or_default();
    }
    let bucket = bytes.get(at + 0x39).copied().unwrap_or(0);
    Some(Material { shader, textures, places, values, second, bucket })
}

/// The texture the name record at `named` names, for `parameter`; `None`
/// without an id.
fn texture_ref(bytes: &[u8], named: usize, parameter: u32) -> Option<TextureRef> {
    let id = u64_at(bytes, named + 8).filter(|&id| id != 0)?;
    let name_hash = (u64_at(bytes, named + 0x10) == Some(NAMED_BY_HASH))
        .then(|| u32_at(bytes, named + 0x18))
        .flatten();
    Some(TextureRef { parameter, id, name_hash })
}

/// The value parameters listed from `at` (after the textures), read from
/// the constants at `constants`.
fn value_parameters(bytes: &[u8], at: usize, constants: usize) -> Vec<Value> {
    let mut out = Vec::new();
    for k in 0..256 {
        let pair = at + 8 * k;
        let (Some(parameter), Some(word)) = (u32_at(bytes, pair), u32_at(bytes, pair + 4)) else {
            break;
        };
        if word & 0xff != 3 {
            break;
        }
        let offset = ((word >> 8) & 0xfff) as u16;
        let size = (word >> 20) as usize;
        if size == 0 || size > 16 || !size.is_multiple_of(4) {
            break;
        }
        let count = (size / 4) as u8;
        let mut value = [0.0; 4];
        for (i, v) in value.iter_mut().enumerate().take(usize::from(count)) {
            *v = f32_at(bytes, constants + usize::from(offset) + 4 * i).unwrap_or(0.0);
        }
        out.push(Value { parameter, offset, count, value });
    }
    out
}

/// The drawable at `at` of the system segment `bytes`, if what lies
/// there has a drawable's form.
pub fn drawable(bytes: &[u8], at: usize) -> Option<Drawable> {
    bytes.get(at..at.checked_add(DRAWABLE)?)?;
    let group = pointer(bytes, at + 0x10)?;
    let (shaders, shader_count) = array(bytes, group + 0x10)?;
    let float = |offset: usize| f32_at(bytes, at + offset).filter(|v| v.is_finite());
    let sphere = [float(0x20)?, float(0x24)?, float(0x28)?, float(0x2c)?];
    if !(sphere[3] > 0.0 && sphere.iter().all(|v| v.abs() < 1e6)) {
        return None;
    }
    let low = [float(0x30)?, float(0x34)?, float(0x38)?];
    let high = [float(0x40)?, float(0x44)?, float(0x48)?];
    let mut levels: [Vec<Geometry>; LEVELS] = Default::default();
    let mut part_masks: [Vec<u8>; LEVELS] = Default::default();
    let mut any = false;
    for (level, (out, masks)) in levels.iter_mut().zip(&mut part_masks).enumerate() {
        let slot = at + 0x50 + 8 * level;
        if u64_at(bytes, slot)? == 0 {
            continue;
        }
        // A level that is there must be an array of parts.
        let (parts, count) = array(bytes, pointer(bytes, slot)?)?;
        any = true;
        for i in 0..count {
            let part = pointer(bytes, parts + 8 * i);
            masks.push(part.and_then(|part| bytes.get(part + 0x34).copied()).unwrap_or(0));
            if let Some(part) = part {
                geometries(bytes, part, i as u16, out);
            }
        }
    }
    if !any {
        return None;
    }
    let materials = (0..shader_count)
        .map(|i| {
            pointer(bytes, shaders + 8 * i)
                .and_then(|at| material(bytes, at))
                .unwrap_or_default()
        })
        .collect();
    let level_distances = std::array::from_fn(|level| float(LEVEL_DISTANCES + 4 * level).filter(|d| *d > 0.0).unwrap_or(ALWAYS));
    Some(Drawable {
        at,
        sphere,
        low,
        high,
        levels,
        part_masks,
        level_distances,
        materials,
        own_textures: Some(group),
    })
}

/// The palette of part `part` of level `level` of the drawable at `at`:
/// the bones a skinned geometry's points name by number, each as the
/// hash of its name in lower case (the public hash `schema.rs` uses),
/// in ascending order. A part keeps at +0x14 the number of them and at
/// +0x28 a pointer to them. Empty for a part that is not skinned.
pub fn palette(bytes: &[u8], at: usize, level: usize, part: u16) -> Vec<u32> {
    match part_bones(bytes, at, level, part) {
        Some(PartBones::Hashes(hashes)) => hashes,
        _ => Vec::new(),
    }
}

/// What a part's list at +0x28 holds: the hashes of the bones its skin
/// names (a character's parts: as many as +0x14 says, ascending), or a
/// mask of the skeleton's bones its rigid meshlets ride on (a vehicle's:
/// +0x14 the skeleton's bone count, the list one bit a bone, 32 a word).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartBones {
    Hashes(Vec<u32>),
    /// The bones' numbers in the skeleton.
    Mask(Vec<usize>),
}

/// The bones part `part` of level `level` of the drawable at `at` names
/// ([`PartBones`]). A list of hashes is strictly ascending; a mask is
/// not (its words are mostly 0), so the first `count` words tell them
/// apart, read only as far as the mask's words when they are not hashes.
pub fn part_bones(bytes: &[u8], at: usize, level: usize, part: u16) -> Option<PartBones> {
    let (parts, count) = array(bytes, pointer(bytes, at + 0x50 + 8 * level)?)?;
    let part = pointer(bytes, parts + 8 * usize::from(part).min(count.checked_sub(1)?))?;
    let n = usize::from(u16_at(bytes, part + 0x14)?);
    let list = pointer(bytes, part + 0x28)?;
    if n == 0 || n > 1024 {
        return None;
    }
    let mask_words = n.div_ceil(32);
    let words: Vec<u32> = (0..mask_words).filter_map(|i| u32_at(bytes, list + 4 * i)).collect();
    let ascending = words.windows(2).all(|w| w[0] < w[1]);
    if !ascending || n > 32 && words.contains(&0) {
        let bones = (0..n).filter(|&b| words.get(b / 32).is_some_and(|w| w >> (b % 32) & 1 == 1)).collect();
        return Some(PartBones::Mask(bones));
    }
    Some(PartBones::Hashes((0..n).filter_map(|i| u32_at(bytes, list + 4 * i)).collect()))
}

/// The text the pointer at `at` leads to, if it is a name: printable
/// characters up to a zero byte.
pub(crate) fn text_at(bytes: &[u8], at: usize) -> Option<&str> {
    let start = pointer(bytes, at)?;
    let rest = bytes.get(start..(start + 256).min(bytes.len()))?;
    let end = rest.iter().position(|&b| b == 0)?;
    let text = std::str::from_utf8(&rest[..end]).ok()?;
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic())).then_some(text)
}

/// The name a drawable at `at` of a system segment states for itself,
/// if it states one (a dictionary's entries often do not).
pub fn drawable_name(bytes: &[u8], at: usize) -> Option<String> {
    text_at(bytes, at + 0xa8).map(str::to_owned)
}

/// The hash a model of the name `text` is placed by: of the name in
/// lower case, without an ending of the form `.#xx`.
pub fn name_hash(text: &str) -> u32 {
    let stem = match text.rfind(".#") {
        Some(dot) if dot + 4 == text.len() => &text[..dot],
        _ => text,
    };
    crate::schema::hash_lower(stem)
}

/// The models of the image whose system segment is `bytes`; `None` if
/// its root is none of the three forms.
pub fn read(bytes: &[u8]) -> Option<Model> {
    let hash = |at: usize| text_at(bytes, at + 0xa8).map_or(0, name_hash);
    if let Some(found) = drawable(bytes, 0) {
        return Some(Model {
            root: Root::Drawable,
            drawables: vec![(hash(0), found)],
        });
    }
    if let Some(found) = pointer(bytes, 0x18).and_then(|at| drawable(bytes, at)) {
        return Some(Model {
            root: Root::Fragment,
            drawables: vec![(hash(0), found)],
        });
    }
    let (hashes, count) = array(bytes, 0x20)?;
    let (values, value_count) = array(bytes, 0x30)?;
    if count != value_count {
        return None;
    }
    let drawables: Vec<(u32, Drawable)> = (0..count)
        .filter_map(|i| {
            let hash = u32_at(bytes, hashes + 4 * i)?;
            let found = drawable(bytes, pointer(bytes, values + 8 * i)?)?;
            Some((hash, found))
        })
        .collect();
    (!drawables.is_empty()).then_some(Model {
        root: Root::Dictionary,
        drawables,
    })
}

/// The mesh of `geometry` out of the image's graphics segment; `None`
/// if its buffers do not lie in it or do not read.
pub fn mesh(image: &Image, geometry: &Geometry) -> Option<Mesh> {
    let bytes = |w: Words| {
        image
            .graphics
            .get(w.offset..w.offset.checked_add(w.count.checked_mul(4)?)?)
    };
    let block = Block::read(bytes(geometry.vertices)?).ok()?;
    let group = bytes(geometry.triangles)?;
    let (triangles, largest) = mesh::group(group)?;
    let head = u32::from_le_bytes(group.get(..4)?.try_into().ok()?);
    let bones = block.rigid_bones(head).unwrap_or_default();
    ((largest as usize) < block.count()).then(|| Mesh { bones, ..Mesh::new(&block, triangles) })
}

/// The triangles of `geometry` as its meshlet group's head counts them
/// (no buffer is read past the head); `None` if the group does not lie
/// in the image's graphics segment.
pub fn triangle_count(image: &Image, geometry: &Geometry) -> Option<usize> {
    let at = geometry.triangles.offset;
    let head = image.graphics.get(at..at.checked_add(8)?)?;
    let word = |n: usize| u32::from_le_bytes([head[4 * n], head[4 * n + 1], head[4 * n + 2], head[4 * n + 3]]);
    (word(0) >> 31 == 1).then(|| word(1) as usize)
}

/// Why [`mesh`] gives nothing for `geometry`; `None` if it reads.
pub fn refusal(image: &Image, geometry: &Geometry) -> Option<&'static str> {
    let bytes = |w: Words| {
        image
            .graphics
            .get(w.offset..w.offset.checked_add(w.count.checked_mul(4)?)?)
    };
    let Some(vertices) = bytes(geometry.vertices) else {
        return Some("the vertex block lies outside the graphics segment");
    };
    let Some(triangles) = bytes(geometry.triangles) else {
        return Some("the meshlet group lies outside the graphics segment");
    };
    let block = match Block::read(vertices) {
        Ok(block) => block,
        Err(mesh::Refusal::Short) => return Some("a vertex block too short"),
        Err(mesh::Refusal::NoPosition) => return Some("no position stream"),
        Err(mesh::Refusal::Streams) => return Some("streams out of order"),
        Err(mesh::Refusal::Box) => return Some("no sane box"),
        Err(mesh::Refusal::Uneven) => return Some("streams of uneven length"),
        Err(mesh::Refusal::Axes) => return Some("an unknown axis word"),
    };
    match mesh::group(triangles) {
        None => Some("a meshlet group that does not read"),
        Some((_, largest)) if largest as usize >= block.count() => {
            Some("a reference past the vertex block")
        }
        Some(_) => None,
    }
}

/// Writes images of models for tests.
#[cfg(any(test, feature = "synthetic"))]
pub mod synthetic {
    use crate::image::{GRAPHICS_BASE, Image, SYSTEM_BASE};

    /// A system segment under construction: structures are appended at
    /// multiples of 16 and pointers written where they are known.
    #[derive(Default)]
    pub struct Builder {
        pub system: Vec<u8>,
        pub graphics: Vec<u8>,
    }

    impl Builder {
        pub fn reserve(&mut self, size: usize) -> usize {
            let at = self.system.len().next_multiple_of(16);
            self.system.resize(at + size, 0);
            at
        }

        pub fn put(&mut self, at: usize, bytes: &[u8]) {
            self.system[at..at + bytes.len()].copy_from_slice(bytes);
        }

        pub fn point(&mut self, at: usize, to: usize) {
            self.put(at, &(SYSTEM_BASE + to as u64).to_le_bytes());
        }

        /// An array of pointers to `targets`, its head written at `at`.
        pub fn array(&mut self, at: usize, targets: &[usize]) {
            let start = self.reserve(8 * targets.len());
            for (i, &to) in targets.iter().enumerate() {
                self.point(start + 8 * i, to);
            }
            self.point(at, start);
            let count = (targets.len() as u16).to_le_bytes();
            self.put(at + 8, &count);
            self.put(at + 10, &count);
        }

        /// A buffer of words in the graphics segment and its record.
        pub fn buffer(&mut self, words: &[u8]) -> usize {
            let offset = self.graphics.len() as u64;
            self.graphics.extend_from_slice(words);
            let grown = self.graphics.len().next_multiple_of(16);
            self.graphics.resize(grown, 0);
            let at = self.reserve(0x30);
            self.put(at + 8, &(words.len() as u32 / 4).to_le_bytes());
            self.put(at + 12, &4u16.to_le_bytes());
            self.put(at + 0x18, &(GRAPHICS_BASE + offset).to_le_bytes());
            at
        }

        /// A material with the textures (parameter hash, id, name hash)
        /// given; a texture without a name hash has a pointer in its
        /// record where the mark would be.
        pub fn material(&mut self, shader: u32, textures: &[(u32, u64, Option<u32>)]) -> usize {
            self.material_with_values(shader, textures, &[])
        }

        /// A material with textures and value parameters (hash, floats),
        /// the values packed as a shader's constants are.
        pub fn material_with_values(&mut self, shader: u32, textures: &[(u32, u64, Option<u32>)], values: &[(u32, &[f32])]) -> usize {
            let at = self.reserve(0x40);
            self.put(at, &shader.to_le_bytes());
            let table = self.reserve(8 * textures.len().max(1));
            let parameters = self.reserve(8 + 8 * (textures.len() + values.len() + 1));
            self.system[parameters + 1] = textures.len() as u8;
            let constants = self.reserve(16 * values.len().max(1));
            let holder = self.reserve(16);
            self.point(holder, constants);
            self.point(at + 8, holder);
            for (k, (parameter, floats)) in values.iter().enumerate() {
                let pair = parameters + 8 + 8 * (textures.len() + k);
                let word = 3 | ((16 * k as u32) << 8) | ((floats.len() as u32 * 4) << 20);
                self.put(pair, &parameter.to_le_bytes());
                self.put(pair + 4, &word.to_le_bytes());
                for (i, f) in floats.iter().enumerate() {
                    self.put(constants + 16 * k + 4 * i, &f.to_le_bytes());
                }
            }
            for (k, (parameter, id, name_hash)) in textures.iter().enumerate() {
                self.put(parameters + 8 + 8 * k, &parameter.to_le_bytes());
                self.put(parameters + 12 + 8 * k, &(4 * k as u32).to_le_bytes());
                let named = self.reserve(0x20);
                self.put(named + 8, &id.to_le_bytes());
                match name_hash {
                    Some(hash) => {
                        self.put(named + 0x10, &super::NAMED_BY_HASH.to_le_bytes());
                        self.put(named + 0x18, &hash.to_le_bytes());
                    }
                    None => self.point(named + 0x10, at),
                }
                let texture = self.reserve(0x50);
                self.point(texture + 0x30, named);
                self.point(table + 8 * k, texture);
            }
            self.point(at + 0x10, table);
            self.point(at + 0x20, parameters);
            at
        }

        /// A drawable at `at` (reserved by the caller, 0xb0 bytes) named
        /// `name`, with one part per level of detail given: its
        /// geometries as (vertex block, meshlet group, material number).
        pub fn drawable(
            &mut self,
            at: usize,
            name: &str,
            materials: &[usize],
            levels: &[&[(Vec<u8>, Vec<u8>, u16)]],
        ) {
            let group = self.reserve(0x20);
            self.array(group + 0x10, materials);
            self.point(at + 0x10, group);
            for (i, v) in [0.0f32, 0.0, 0.0, 2.0, -1.0, -1.0, -1.0, 0.0, 1.0, 1.0, 1.0]
                .iter()
                .enumerate()
            {
                self.put(at + 0x20 + 4 * i, &v.to_le_bytes());
            }
            for (level, parts) in levels.iter().enumerate() {
                if parts.is_empty() {
                    continue;
                }
                let part = self.reserve(0x40);
                let numbers = self.reserve(2 * parts.len());
                let mut placed = Vec::new();
                for (i, (vertices, triangles, material)) in parts.iter().enumerate() {
                    self.put(numbers + 2 * i, &material.to_le_bytes());
                    let geometry = self.reserve(0x50);
                    let block = self.buffer(vertices);
                    let group = self.buffer(triangles);
                    let link = self.reserve(16);
                    self.point(link, group);
                    self.point(geometry + 8, block);
                    self.point(geometry + 0x40, link);
                    placed.push(geometry);
                }
                self.array(part + 8, &placed);
                self.point(part + 0x20, numbers);
                self.put(part + 0x34, &[0xff]);
                let list = self.reserve(16);
                self.array(list, &[part]);
                self.point(at + 0x50 + 8 * level, list);
            }
            let text = self.reserve(name.len() + 1);
            self.put(text, name.as_bytes());
            self.point(at + 0xa8, text);
        }

        /// The image: the page map is written last.
        pub fn finish(mut self) -> Image {
            let map = self.reserve(16);
            self.system[map + 8] = 1;
            self.system[map + 9] = u8::from(!self.graphics.is_empty());
            self.point(8, map);
            Image {
                system: self.system,
                graphics: self.graphics,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synthetic::Builder;
    use super::*;
    use crate::mesh::tests::{block_with, group_bytes};

    fn square() -> (Vec<u8>, Vec<u8>) {
        let corners = [[0, 0, 0], [8, 0, 0], [0, 8, 0], [8, 8, 0]];
        (
            block_with(&corners, 2, &[[0.0, 0.0, 1.0]; 4], &[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]),
            group_bytes(&[(&[0, 1, 2, 3], &[[0, 1, 2], [2, 1, 3]])]),
        )
    }

    #[test]
    fn a_drawable_is_followed_from_the_root_to_its_buffers_and_textures() {
        let mut b = Builder::default();
        let root = b.reserve(DRAWABLE);
        let plain = b.material(0x1111, &[]);
        let textured = b.material_with_values(0x2222, &[(0xAAAA, 0x1234_5678_9ABC_DEF0, None), (0xBBBB, 7, Some(0x5150_4E44))], &[(0xCCCC, &[0.5]), (0xDDDD, &[1.0, 0.25, 0.0, 1.0])]);
        let (vertices, triangles) = square();
        let fine = [(vertices.clone(), triangles.clone(), 1u16), (vertices.clone(), triangles.clone(), 0)];
        let coarse = [(vertices, triangles, 1u16)];
        b.drawable(root, "A_Thing.#dr", &[plain, textured], &[&fine, &[], &coarse]);
        let image = b.finish();
        assert_eq!(crate::image::page_counts(&image.system), Some((1, 1)));

        let model = read(&image.system).unwrap();
        assert_eq!(model.root, Root::Drawable);
        let (hash, drawable) = &model.drawables[0];
        assert_eq!(*hash, crate::schema::hash("a_thing"));
        assert_eq!(drawable.sphere, [0.0, 0.0, 0.0, 2.0]);
        assert_eq!((drawable.low, drawable.high), ([-1.0, -1.0, -1.0], [1.0, 1.0, 1.0]));
        let counts: Vec<usize> = drawable.levels.iter().map(Vec::len).collect();
        assert_eq!(counts, [2, 0, 1, 0]);
        assert_eq!(drawable.finest().len(), 2);
        assert_eq!(drawable.finest()[0].material, 1);
        assert_eq!(drawable.finest_level(), Some(0));
        assert!(drawable.in_main_view(0, 0) && drawable.in_main_view(2, 0));
        assert_eq!(drawable.materials[0], Material { shader: 0x1111, ..Material::default() });
        assert_eq!(
            drawable.materials[1].textures,
            [
                TextureRef { parameter: 0xAAAA, id: 0x1234_5678_9ABC_DEF0, name_hash: None },
                TextureRef { parameter: 0xBBBB, id: 7, name_hash: Some(0x5150_4E44) }
            ]
        );
        // Each texture's place in the material's table.
        assert_eq!(drawable.materials[1].places, [0, 1]);
        // The values: a float and a vector, packed sixteen bytes apart.
        let values = &drawable.materials[1].values;
        assert_eq!(values.len(), 2);
        assert_eq!((values[0].offset, values[0].count, values[0].value[0]), (0, 1, 0.5));
        assert_eq!(drawable.materials[1].value(0xDDDD).map(|v| (v.offset, v.count, v.value)), Some((16, 4, [1.0, 0.25, 0.0, 1.0])));
        assert!(drawable.materials[1].value(0xEEEE).is_none());
        let mesh = mesh(&image, &drawable.finest()[0]).unwrap();
        assert_eq!(mesh.triangles, [[0, 1, 2], [2, 1, 3]]);
        assert_eq!(mesh.uvs[3], [1.0, 1.0]);
        assert!(mesh.stored_normals);
        // A geometry whose buffer lies outside the graphics segment.
        let mut outside = drawable.finest()[0];
        outside.vertices.offset = image.graphics.len();
        assert!(super::mesh(&image, &outside).is_none());
    }

    #[test]
    fn a_part_without_the_main_view_bit_is_told_apart() {
        let mut b = Builder::default();
        let root = b.reserve(DRAWABLE);
        let m = b.material(1, &[]);
        let (vertices, triangles) = square();
        b.drawable(root, "palm", &[m], &[&[(vertices, triangles, 0u16)]]);
        // Its one part's render mask: a proxy's (crossed cards, 0x84).
        let list = pointer(&b.system, root + 0x50).unwrap();
        let part = pointer(&b.system, pointer(&b.system, list).unwrap()).unwrap();
        b.put(part + 0x34, &[0x84]);
        let image = b.finish();
        let drawable = drawable(&image.system, root).unwrap();
        assert_eq!(drawable.part_masks[0], [0x84]);
        assert!(!drawable.in_main_view(0, 0));
        // A part that is not there is not drawn either.
        assert!(!drawable.in_main_view(0, 1) && !drawable.in_main_view(1, 0));
        // The world's view leaves it out; the level as stored keeps it.
        assert!(crate::scene::drawable_in_view(&image, root).unwrap().parts.is_empty());
        assert_eq!(crate::scene::drawable_level(&image, root, None).unwrap().parts.len(), 1);
    }

    #[test]
    fn a_fragment_and_a_dictionary_lead_to_their_drawables() {
        let (vertices, triangles) = square();
        let parts = [(vertices, triangles, 0u16)];
        // A fragment: its drawable at +0x18, its own name at +0xa8.
        let mut b = Builder::default();
        let root = b.reserve(DRAWABLE);
        let inner = b.reserve(DRAWABLE);
        let m = b.material(1, &[]);
        b.drawable(inner, "inner", &[m], &[&parts]);
        b.point(root + 0x18, inner);
        let text = b.reserve(8);
        b.put(text, b"Outer");
        b.point(root + 0xa8, text);
        let model = read(&b.finish().system).unwrap();
        assert_eq!(model.root, Root::Fragment);
        assert_eq!(model.drawables[0].0, crate::schema::hash("outer"));
        assert_eq!(model.drawables[0].1.at, inner);

        // A dictionary of two drawables under their hashes.
        let mut b = Builder::default();
        let root = b.reserve(0x40);
        let (first, second) = (b.reserve(DRAWABLE), b.reserve(DRAWABLE));
        let m = b.material(1, &[]);
        b.drawable(first, "x", &[m], &[&parts]);
        b.drawable(second, "y", &[m], &[&parts]);
        let hashes = b.reserve(8);
        b.put(hashes, &0x10u32.to_le_bytes());
        b.put(hashes + 4, &0x20u32.to_le_bytes());
        b.point(root + 0x20, hashes);
        b.put(root + 0x28, &[2, 0, 2, 0]);
        b.array(root + 0x30, &[first, second]);
        let model = read(&b.finish().system).unwrap();
        assert_eq!(model.root, Root::Dictionary);
        let found: Vec<(u32, usize)> = model.drawables.iter().map(|(h, d)| (*h, d.at)).collect();
        assert_eq!(found, [(0x10, first), (0x20, second)]);

        // Bytes that are none of the three.
        assert!(read(&[0u8; 0x200]).is_none());
        assert!(read(&[]).is_none());
    }

    #[test]
    fn names_are_hashed_in_lower_case_without_the_ending() {
        assert_eq!(name_hash("Abc.#dr"), crate::schema::hash("abc"));
        assert_eq!(name_hash("abc"), crate::schema::hash("abc"));
        assert_eq!(name_hash("a.b"), crate::schema::hash("a.b"));
    }
}

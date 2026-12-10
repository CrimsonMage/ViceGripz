//! The hair band and set library the title loads at start (the
//! evaluator's feed 72, "band loader", READ), and which sets each hair
//! style takes.
//!
//! Four binary XML files (`vg_game::rbf`) at the root of the packs'
//! archive ([`DATABASE_PATHS`]) are each a list of `Item`s named by a
//! `UniqueName` string; the title keys each map by the one-at-a-time hash
//! of that name in lower case ([`crate::schema::hash_lower`]), which is
//! why no file holds a band's hash or its texels. The files are ciphered
//! in the archive: they are read once through the archives' native
//! tables (the owner's reader, `rpf9`, where its workspace is set:
//! `VG_RPF9_WORKSPACE`) and kept in the cache folder ([`Library::load`]).
//! The four:
//!
//! - the colour database: per colour band four RGB keys (`Color0` to
//!   `Color3`) and a curve (`ColorBezierPoints`);
//! - the material database: per property band `Thickness`, `Roughness`,
//!   `BinormalRoughness` and `Translucency` (each 1 where absent) and a
//!   curve for each (`…BezierPoints`);
//! - the two preset databases: per set the names of its four bands, one
//!   per strand type (`Colors`, `Materials`).
//!
//! The title bakes each band's sixteen texels when it loads it
//! ([`ColourBand::bake`], [`Material::bake`], MEASURED by rebuilding the
//! live objects). A hair style's sets hang on its hair drawable's name in
//! its pack's own metadata (a `#mt` plain payload, [`StyleSets`]): the
//! property set, and the colour set it wears unless the appearance names
//! another.

use std::collections::HashMap;
use std::path::Path;

use vg_game::pso::{Pso, kind};
use vg_game::rbf::{self, Element};

use super::atlas::{BANDS, SAMPLES};
use super::bands::{Band, PropertyBand};
use crate::scan::Item;
use crate::schema::hash_lower;

/// The four databases' paths in the packs' archive (its native table
/// names its members by these paths' hashes): the colour bands, the
/// colour sets, the property bands, the property sets.
pub const DATABASE_PATHS: [&str; 4] = [
    "packs/base/secondary_motion/material_databases/hair_color_database",
    "packs/base/secondary_motion/material_databases/hair_color_presets_database",
    "packs/base/secondary_motion/material_databases/hair_material_database",
    "packs/base/secondary_motion/material_databases/hair_material_presets_database",
];
/// The first line of the cache file the four are kept in, each then a
/// u32 byte count and its bytes.
const KEPT_MAGIC: &[u8] = b"VGHAIRLIBRARY1\n";

/// The root elements of the four databases read.
pub const COLOUR_DATABASE: &str = "rage__crsmHairStrandColorDatabase";
pub const COLOUR_SET_DATABASE: &str = "rage__crsmHairStrandColorPresetDatabase";
pub const MATERIAL_DATABASE: &str = "rage__crsmHairStrandMaterialDatabase";
pub const MATERIAL_SET_DATABASE: &str = "rage__crsmHairStrandMaterialPresetDatabase";

/// Points of a band's curve: a composite cubic Bezier of three segments,
/// each sharing its first point with the last's end.
pub const CURVE_POINTS: usize = 10;
const CURVE_SEGMENTS: usize = 3;
/// The power the colour keys are blended under (not the sRGB curve).
const COLOUR_GAMMA: f64 = 2.4;
/// Steps a curve segment is cut into to bracket where its x crosses a
/// sample's, and the halvings that then close in on the crossing.
const BRACKET_STEPS: usize = 64;
const BISECTIONS: usize = 40;

/// A band's curve: x the share along the strand (`t`), y what it reads
/// there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    pub points: [[f32; 2]; CURVE_POINTS],
}

impl Curve {
    /// A curve that reads `value` everywhere (a band's absent curve,
    /// inferred).
    pub fn flat(value: f32) -> Curve {
        Curve { points: std::array::from_fn(|k| [k as f32 / (CURVE_POINTS - 1) as f32, value]) }
    }

    /// The curve of an element's `vector2_array` data.
    pub fn read(element: &Element) -> Option<Curve> {
        let floats = element.floats();
        (floats.len() >= 2 * CURVE_POINTS).then(|| Curve { points: std::array::from_fn(|k| [floats[2 * k], floats[2 * k + 1]]) })
    }

    /// The curve's y where its x is `t`: the first point's y before that
    /// point's x; else in the first segment whose x passes `t`, at the
    /// last place it does; else the last point's y. The last crossing
    /// matters only where a segment's x turns back: MEASURED against the
    /// live bands (479 of 484 colour bands and 233 of 233 property bands
    /// rebuild within 1, where the first crossing gives 473 and 181).
    pub fn at(&self, t: f32) -> f32 {
        let t = f64::from(t);
        if t <= f64::from(self.points[0][0]) {
            return self.points[0][1];
        }
        (0..CURVE_SEGMENTS)
            .find_map(|s| last_crossing(&self.segment(s), t))
            .map_or(self.points[CURVE_POINTS - 1][1], |y| y as f32)
    }

    /// The four points of segment `s`.
    fn segment(&self, s: usize) -> [[f64; 2]; 4] {
        std::array::from_fn(|k| self.points[3 * s + k].map(f64::from))
    }
}

/// Coordinate `axis` of the cubic Bezier `segment` at `u`.
fn bezier(segment: &[[f64; 2]; 4], u: f64, axis: usize) -> f64 {
    let v = 1.0 - u;
    v * v * v * segment[0][axis] + 3.0 * v * v * u * segment[1][axis] + 3.0 * v * u * u * segment[2][axis] + u * u * u * segment[3][axis]
}

/// The segment's y at the last place its x crosses `t`, if it does.
fn last_crossing(segment: &[[f64; 2]; 4], t: f64) -> Option<f64> {
    let x = |u: f64| bezier(segment, u, 0);
    let step = |k: usize| k as f64 / BRACKET_STEPS as f64;
    let (low, high) = (1..=BRACKET_STEPS)
        .rev()
        .map(|k| (step(k - 1), step(k)))
        .find(|&(a, b)| (x(a) - t) * (x(b) - t) <= 0.0 && x(a) != x(b))?;
    let rising = x(low) < x(high);
    let (mut low, mut high) = (low, high);
    for _ in 0..BISECTIONS {
        let middle = 0.5 * (low + high);
        if (x(middle) < t) == rising {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(bezier(segment, 0.5 * (low + high), 1))
}

/// The share along the strand of a band's texel `k`.
fn sample_at(k: usize) -> f32 {
    k as f32 / (SAMPLES - 1) as f32
}

/// A value in 0..1 as a texel byte, to the nearest.
fn byte(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// A colour band: four keys and the curve that walks a strand through
/// them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColourBand {
    pub keys: [[f32; 3]; 4],
    pub curve: Curve,
}

impl ColourBand {
    /// The band an `Item` of the colour database describes.
    pub fn read(item: &Element) -> Option<ColourBand> {
        let key = |k: usize| item.vector(&format!("Color{k}"));
        Some(ColourBand { keys: [key(0)?, key(1)?, key(2)?, key(3)?], curve: Curve::read(item.child("ColorBezierPoints")?)? })
    }

    /// The band's sixteen texels: at each the curve's reading `s` picks
    /// a place among the keys (at 0, 1/3, 2/3 and 1), blended between
    /// the two about it under a power of 2.4; alpha 255.
    pub fn bake(&self) -> Band {
        std::array::from_fn(|k| {
            let s = f64::from(self.curve.at(sample_at(k)).clamp(0.0, 1.0)) * 3.0;
            let first = (s.floor() as usize).min(2);
            let share = s - first as f64;
            let channel = |c: usize| {
                let [a, b] = [first, first + 1].map(|n| f64::from(self.keys[n][c]).max(0.0).powf(COLOUR_GAMMA));
                byte((a + (b - a) * share).powf(1.0 / COLOUR_GAMMA))
            };
            [channel(0), channel(1), channel(2), 255]
        })
    }
}

/// A property band (a hair material): its scales and their curves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    /// The widest width (metres), and the width's profile along.
    pub thickness: f32,
    pub roughness: f32,
    pub binormal_roughness: f32,
    pub translucency: f32,
    /// The curves of the texel's channels, in their order: roughness,
    /// binormal roughness, translucency, thickness.
    pub curves: [Curve; 4],
}

impl Material {
    /// The band an `Item` of the material database describes.
    pub fn read(item: &Element) -> Material {
        let scale = |name: &str| item.number(name).map_or(1.0, |v| v as f32);
        let curve = |name: &str| item.child(name).and_then(Curve::read).unwrap_or(Curve::flat(1.0));
        Material {
            thickness: scale("Thickness"),
            roughness: scale("Roughness"),
            binormal_roughness: scale("BinormalRoughness"),
            translucency: scale("Translucency"),
            curves: [
                curve("RoughnessBezierPoints"),
                curve("BinormalRoughnessBezierPoints"),
                curve("TranslucencyBezierPoints"),
                curve("ThicknessBezierPoints"),
            ],
        }
    }

    /// The band's sixteen texels: R the roughness, G the binormal
    /// roughness, B the translucency, each its scale times its curve; A
    /// the thickness's curve alone (the width's profile).
    pub fn bake(&self) -> Band {
        let scales = [self.roughness, self.binormal_roughness, self.translucency, 1.0];
        std::array::from_fn(|k| std::array::from_fn(|c| byte(f64::from(scales[c] * self.curves[c].at(sample_at(k))))))
    }

    /// The band as the strands take it: its hash, widest width, texels.
    pub fn band(&self, hash: u32) -> PropertyBand {
        PropertyBand { hash, width: self.thickness, texels: self.bake() }
    }
}

/// The four databases' files read through the native table of the
/// archive at `archive`; none without the reader's workspace or a file.
fn read_native(archive: &Path) -> Option<Vec<Vec<u8>>> {
    let workspace = crate::sealed::workspace()?;
    let (_reader, table) = crate::sealed::open(&workspace, archive)?;
    DATABASE_PATHS
        .iter()
        .map(|name| {
            let slot = *table.find(name).first()?;
            let mut bytes = Vec::new();
            table.copy_to(slot, &mut bytes).ok()?;
            Some(bytes)
        })
        .collect()
}

/// The files as the cache keeps them.
fn pack(files: &[Vec<u8>]) -> Vec<u8> {
    let mut out = KEPT_MAGIC.to_vec();
    for file in files {
        out.extend((file.len() as u32).to_le_bytes());
        out.extend(file);
    }
    out
}

/// The files of a cache file ([`pack`]); none where it is not one.
fn unpack(kept: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut at = kept.strip_prefix(KEPT_MAGIC)?;
    let mut files = Vec::new();
    while !at.is_empty() {
        let count = u32::from_le_bytes(at.get(..4)?.try_into().ok()?) as usize;
        files.push(at.get(4..4 + count)?.to_vec());
        at = &at[4 + count..];
    }
    (files.len() == DATABASE_PATHS.len()).then_some(files)
}

/// The databases' items: those of each list under the root.
fn items(root: &Element) -> impl Iterator<Item = &Element> {
    root.children.iter().flat_map(|list| list.children_named("Item"))
}

/// The hash an item is keyed by: of its `UniqueName`, in lower case.
fn item_hash(item: &Element) -> Option<u32> {
    item.child("UniqueName")?.text().map(hash_lower)
}

/// A set's four bands' hashes: the first four names of its list `list`.
fn set_members(item: &Element, list: &str) -> Option<[u32; BANDS]> {
    let names: Vec<u32> = item.child(list)?.children_named("Item").filter_map(Element::text).map(hash_lower).take(BANDS).collect();
    names.try_into().ok()
}

/// The library: bands and sets by their names' hashes.
#[derive(Debug, Clone, Default)]
pub struct Library {
    pub colour_bands: HashMap<u32, ColourBand>,
    pub materials: HashMap<u32, Material>,
    pub colour_sets: HashMap<u32, [u32; BANDS]>,
    pub property_sets: HashMap<u32, [u32; BANDS]>,
}

impl Library {
    /// The library of the archive at `archive`: from the cache folder
    /// `cache` where kept, else read through the native table where the
    /// reader's workspace is set (and then kept); else empty.
    pub fn load(cache: &Path, archive: &Path) -> Library {
        let path = crate::cachekey::archive_file(cache, archive, "hair-library");
        if let Some(files) = std::fs::read(&path).ok().and_then(|kept| unpack(&kept)) {
            return Library::from_files(&files);
        }
        let Some(files) = read_native(archive) else {
            return Library::default();
        };
        if crate::ensure_outside_repo(&path).is_ok() {
            let partial = path.with_extension("hair-library-new");
            if std::fs::write(&partial, pack(&files)).is_ok() {
                let _ = std::fs::rename(partial, &path);
            }
        }
        Library::from_files(&files)
    }

    /// The library of the databases' files (any order; others passed by).
    pub fn from_files(files: &[Vec<u8>]) -> Library {
        let mut out = Library::default();
        for root in files.iter().filter_map(|bytes| rbf::read(bytes)) {
            out.add(&root);
        }
        out
    }

    /// Adds what a database's root holds (any other root is passed by).
    pub fn add(&mut self, root: &Element) {
        let named = || items(root).filter_map(|item| Some((item_hash(item)?, item)));
        match root.name.as_str() {
            COLOUR_DATABASE => self.colour_bands.extend(named().filter_map(|(h, item)| Some((h, ColourBand::read(item)?)))),
            MATERIAL_DATABASE => self.materials.extend(named().map(|(h, item)| (h, Material::read(item)))),
            COLOUR_SET_DATABASE => self.colour_sets.extend(named().filter_map(|(h, item)| Some((h, set_members(item, "Colors")?)))),
            MATERIAL_SET_DATABASE => self.property_sets.extend(named().filter_map(|(h, item)| Some((h, set_members(item, "Materials")?)))),
            _ => {}
        }
    }

    /// Whether nothing was found.
    pub fn is_empty(&self) -> bool {
        self.colour_bands.is_empty() && self.materials.is_empty()
    }

    /// The colour row of the colour set `set`: its four bands baked; none
    /// where the set or a band is not in the library.
    pub fn colour_row(&self, set: u32) -> Option<[Band; BANDS]> {
        let bands = self.colour_sets.get(&set)?;
        let found = bands.map(|h| self.colour_bands.get(&h).map(ColourBand::bake));
        found.iter().all(Option::is_some).then(|| found.map(Option::unwrap_or_default))
    }

    /// The property row of the property set `set`: its four bands, baked.
    pub fn property_row(&self, set: u32) -> Option<[PropertyBand; BANDS]> {
        let bands = self.property_sets.get(&set)?;
        let found = bands.map(|h| self.materials.get(&h).map(|m| m.band(h)));
        found.iter().all(Option::is_some).then(|| found.map(Option::unwrap_or_default))
    }
}

/// The struct at the root of a hair pack's metadata (`#mt`), its map of
/// records by a hair drawable's name (the first of its five maps, the
/// only one filled), and the properties of a record that name the
/// style's property set and its default colour set (one hash each).
pub const STYLE_ROOT: u32 = 0x1ede_e47e;
pub const STYLE_MAP: u32 = 0xd662_28be;
pub const PROPERTY_SET_PROPERTY: u32 = 0x86a7_e2f6;
pub const COLOUR_SET_PROPERTY: u32 = 0x3938_f375;
/// Bytes of a record's property: its name's hash (u32, padded), then an
/// array of u32 values.
const PROPERTY_BYTES: usize = 0x18;
const PROPERTY_VALUES: usize = 8;

/// The sets of a hair style: its property set and the colour set it
/// wears by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StyleSet {
    pub property: Option<u32>,
    pub colour: Option<u32>,
}

/// The hair styles' sets by their hair drawable's 64-bit name hash (the
/// key a drawable's asset is named by, `wardrobe::asset_key`).
#[derive(Debug, Clone, Default)]
pub struct StyleSets {
    pub by_drawable: HashMap<u64, StyleSet>,
}

impl StyleSets {
    /// The styles' sets among an archive's plain payloads.
    pub fn read(bytes: &[u8], items: &[Item]) -> StyleSets {
        let mut out = StyleSets::default();
        for item in items.iter().filter(|i| i.head.starts_with(b"PSIN")) {
            if let Ok(payload) = crate::scan::read(bytes, item, usize::MAX) {
                out.add(&payload);
            }
        }
        out
    }

    /// Adds the records of one payload, if it is a hair pack's metadata.
    pub fn add(&mut self, payload: &[u8]) {
        let Some(pso) = Pso::read(payload) else {
            return;
        };
        let Some(root) = pso.find(STYLE_ROOT) else {
            return;
        };
        let Some(map) = root.members.iter().find(|m| m.name == STYLE_MAP && m.kind == kind::HASH_MAP) else {
            return;
        };
        let record = root.members.get((map.more >> 16) as usize).and_then(|value| pso.find(value.more));
        let (Some(record), Some(entry)) = (record, pso.entry_size(root, map)) else {
            return;
        };
        let Some(properties) = record.members.iter().find(|m| m.kind == kind::SMALL_MAP) else {
            return;
        };
        // An entry is the key (8 bytes), then the record.
        let record_at = entry.saturating_sub(record.size);
        for at in pso.instances(root) {
            for e in pso.hash_map(at + map.offset, entry) {
                let Some(key) = pso.u64_at(e) else {
                    continue;
                };
                let first = |wanted: u32| first_value(&pso, e + record_at + properties.offset, wanted);
                self.by_drawable.insert(key, StyleSet { property: first(PROPERTY_SET_PROPERTY), colour: first(COLOUR_SET_PROPERTY) });
            }
        }
    }

    /// The sets of the style whose hair drawable is named `drawable` (its
    /// stem: an ending such as `.#dr` is left out, as the key leaves it).
    pub fn of(&self, drawable: &str) -> StyleSet {
        let stem = drawable.rsplit_once(".#").map_or(drawable, |(stem, _)| stem);
        self.by_drawable.get(&crate::wardrobe::asset_key(stem)).copied().unwrap_or_default()
    }
}

/// The first value of the property `wanted` of the small map at `at`.
fn first_value(pso: &Pso, at: usize, wanted: u32) -> Option<u32> {
    let pair = pso.small_map(at, PROPERTY_BYTES).into_iter().find(|&p| pso.u32_at(p) == Some(wanted))?;
    pso.array(pair + PROPERTY_VALUES, 4).first().and_then(|&v| pso.u32_at(v))
}

/// A hair style's rows: the colour row and the property row its sets
/// fill, each where the chain resolves.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StyleRows {
    pub colour: Option<[Band; BANDS]>,
    pub property: Option<[PropertyBand; BANDS]>,
}

impl StyleRows {
    /// The rows of the style whose sets are `sets`, the colour set
    /// `worn` instead of its default where the appearance names one.
    pub fn of(library: &Library, sets: StyleSet, worn: Option<u32>) -> StyleRows {
        StyleRows {
            colour: worn.or(sets.colour).and_then(|set| library.colour_row(set)),
            property: sets.property.and_then(|set| library.property_row(set)),
        }
    }
}

/// What an archive holds for its hair styles' rows: the library and the
/// styles' sets.
#[derive(Debug, Clone, Default)]
pub struct StyleLibrary {
    pub library: Library,
    pub styles: StyleSets,
}

impl StyleLibrary {
    /// The library ([`Library::load`], kept in `cache`) and the styles'
    /// sets of the archive at `path` (its bytes and scanned items).
    pub fn load(cache: &Path, path: &Path, bytes: &[u8], items: &[Item]) -> StyleLibrary {
        StyleLibrary { library: Library::load(cache, path), styles: StyleSets::read(bytes, items) }
    }

    /// The rows of the style whose hair drawable is named `drawable`
    /// ([`StyleRows::of`]).
    pub fn rows(&self, drawable: &str, worn: Option<u32>) -> StyleRows {
        StyleRows::of(&self.library, self.styles.of(drawable), worn)
    }
}

#[cfg(test)]
mod tests;

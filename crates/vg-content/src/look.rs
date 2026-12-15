//! How a part of a model is coloured, from what its material names.
//!
//! A material's texture parameters are known by the hash of their names
//! (`model.rs`), and the hash is the public one the directories use
//! (`schema::hash`). Asked by name, the materials of the world archive
//! answer to these (counted over the materials about one block of the
//! city):
//!
//! * `diffusetex`: the colour of the plain shaders (`standard`,
//!   `standard_dirt`, ...), with `diffusetex2` a second one;
//! * `lyr0diffusetex`, `lyr1diffusetex`, `lyr2diffusetex`: the colour
//!   layers of the layered shaders (`standard_2lyr`, `standard_3lyr`,
//!   `standard_uber_4lyr_...`), each with its `lyrNnormaltex`;
//! * `dirtdiffusetex`: a grime map over the layers, near white with grey
//!   patches, laid out like the first layer (it is multiplied in);
//! * `tintpalettetex`, `lyr2controltex`, `speculartex`, `bumptex`,
//!   `emissivetex`.
//!
//! A layered mesh carries a second colour stream (`mesh.rs`) whose red
//! runs from 0 to 255 over a surface: how much of the second layer shows.
//! On the world's meshes the first colour stream's red reads as the
//! natural ambient occlusion (255 in the open, down to about 50 in
//! corners); a vehicle's body has 0 there, so the window uses it only
//! where it is light on the whole (`gpu.rs`).
//!
//! **Not read: the material's values.** After the texture parameters a
//! material lists value parameters (a hash, then four bytes of which the
//! first is 3), and the names `lyr0tint`, `lyr1tint`, `lyr0uvset`,
//! `lyr0uvscale`, `lyr1uvset`, `lyr1uvscale`, `lyr0fresnel`,
//! `lyr0bumpiness`, `dirtuvscale` answer; but where their values lie was
//! not settled (taken as floats at the offsets the records give, a scale
//! comes out as (0, -0.3, 0, 1) and a set as (1, 1, 1, 0.6)). So every
//! layer is read by the first set of coordinates, untinted. That is what
//! a helipad's markings need: its pad is two layers of the same white
//! texture, the blend stream painting the ring and the letter where the
//! second shows; the red is that layer's tint, and near the eye the pad
//! comes out white with grey letters where its stand-in shows the red.
//!
//! Near the eye a building's finest model is its layers tiled at a few
//! hundred texels a metre (a concrete panel repeated up a facade), where
//! its coarse stand-in carries one picture baked from the whole look: the
//! layers blended by the stream and the grime multiplied in are what
//! breaks the repeat up again.

pub mod props;
pub mod flora;
pub mod vehicle;
pub mod room;
pub mod lobe;

use std::path::Path;

use crate::mesh::Mesh;
use crate::model::{Material, TextureRef};
use crate::schema::hash;
use crate::textures::{Library, is_srgb};

/// What a texture parameter of a material is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The colour of a plain shader.
    Colour,
    /// A colour layer of a layered shader (0 the first).
    Layer(u8),
    /// The grime multiplied over the layers.
    Dirt,
    Other,
}

impl Role {
    /// The role of the parameter whose name hashes to `parameter`.
    pub fn of(parameter: u32) -> Role {
        static NAMED: std::sync::OnceLock<[(u32, Role); 6]> = std::sync::OnceLock::new();
        let named = NAMED.get_or_init(|| {
            let layer = |n: u8| (hash(&format!("lyr{n}diffusetex")), Role::Layer(n));
            [(hash("diffusetex"), Role::Colour), (hash("dirtdiffusetex"), Role::Dirt), layer(0), layer(1), layer(2), layer(3)]
        });
        named.iter().find(|(h, _)| *h == parameter).map_or(Role::Other, |(_, role)| *role)
    }
}

/// The names texture parameters answer to (`model.rs` keeps their
/// hashes), for showing.
const PARAMETERS: [&str; 27] = [
    "diffusetex", "diffusetex2", "bumptex", "speculartex", "speculartex2", "emissivetex", "dirtdiffusetex",
    "tintpalettetex", "lyr0diffusetex", "lyr1diffusetex", "lyr2diffusetex", "lyr3diffusetex", "lyr0normaltex",
    "lyr1normaltex", "lyr2normaltex", "lyr3normaltex", "lyr2controltex", "lyr3controltex", "dirtnoisetex",
    "lyr0materialatex", "lyr0materialbtex", "lyr1materialatex", "lyr1materialbtex", "materialbtexture", "heighttexture",
    "tinttexture", "tintbumptexture",
];

/// The texture of `material` whose parameter's name is one of `names`,
/// the first name first, if it is found (`sources.rs`; `own` is the
/// archive the model was read from): its key.
fn by_name(material: &Material, library: &Library, own: Option<&Path>, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|n| {
        let h = hash(n);
        material.textures.iter().filter(|t| t.parameter == h).find_map(|t| library.key(t, own))
    })
}

/// The shading a part takes beyond its colour: normal, specular and
/// emissive maps by their parameters' names, the second packed map
/// (`speculartex2`) and the detail map behind it (the material's
/// texture parameter after `speculartex2`, whose name is not known), its
/// values, and its shader's family.
fn finish(look: Look, material: &Material, library: &Library, own: Option<&Path>) -> Look {
    let families = shader_families(library);
    let lowest = (families.get(material.shader) == Some(Family::Prop)).then(|| props::lowest(material)).flatten();
    let flora = families.name(material.shader).and_then(|name| flora::of(name, material));
    // The surface terms and the microdetail are found by their places in
    // `standard`'s layout (traced there; `prop_batch` shares it): another
    // shader with a like layout (a character's, an animal's) would give
    // them values that mean something else.
    let standard_like = families.name(material.shader).is_some_and(|name| (name.starts_with("standard") || name.starts_with("prop_batch")) && !name.contains("vehicle"));
    let room = families.name(material.shader).and_then(|name| room::Room::of(name, material, |p| by_parameter(material, library, own, p)));
    let lobe = families.name(material.shader).and_then(|name| lobe::Lobe::of(name, material, |p| by_parameter(material, library, own, p)));
    Look {
        normal: by_name(material, library, own, &["bumptex", "lyr0normaltex"]),
        // The two-layer shaders' metal and roughness map is their first
        // layer's `materiala` (red the metalness, green the roughness).
        specular: by_name(material, library, own, &["speculartex", "lyr0materialatex"]),
        uber: families.name(material.shader).and_then(|name| Uber::of(name, material, library, own)),
        // A cut-out shader, or a material drawn in the alpha-tested bucket
        // (a `standard` material can be, a grille).
        cutout: families.name(material.shader).is_some_and(|name| name.contains("cutout")) || material.bucket == crate::model::CUTOUT_BUCKET,
        parallax: families.name(material.shader).filter(|name| name.contains("pxm") && !name.contains("uber")).and_then(|_| {
            let get = |name: &str| material.value(hash(name)).map(|v| v.value[0]);
            Some([get("heightscale")?, get("heightbias").unwrap_or(0.0)].map(f32::to_bits))
        }),
        emissive: by_name(material, library, own, &["emissivetex"]),
        packed: by_name(material, library, own, &["speculartex2"]),
        detail: after(material, library, own, "speculartex2"),
        palette: by_name(material, library, own, &["tintpalettetex"]),
        values: Values::of(material),
        family: families.get(material.shader).unwrap_or_default(),
        prop: lowest.map(|(row, _)| row),
        // The lowest level has no colour map: no stand-in (the first sRGB
        // texture would be its palette, read at its first texel).
        colour: look.colour.filter(|_| lowest.is_none()),
        surface: lowest.map(|(_, surface)| surface).or(look.surface.filter(|_| standard_like)),
        microdetail: look.microdetail.filter(|_| standard_like),
        flora,
        // A cable's mesh program reads its radius and sway weight from
        // the second set of coordinates.
        layer_set: if flora.is_some_and(|f| f.second_set()) { 1 } else { look.layer_set },
        cubes: room.map_or(look.cubes, |r| r.cubes),
        room,
        lobe,
        ..look
    }
}

/// The texture of `material` whose parameter's name hashes to
/// `parameter`, if it is found: its key.
fn by_parameter(material: &Material, library: &Library, own: Option<&Path>, parameter: u32) -> Option<u64> {
    material.textures.iter().filter(|t| t.parameter == parameter).find_map(|t| library.key(t, own))
}

/// Textures of a four-layer material the GPU binds: each layer's colour,
/// normal map and surface map, the mask that weighs them, the overlay.
pub const UBER_TEXTURES: usize = 14;

/// Rows of four values a part's material uniform holds (`Uber::values`,
/// `Look::dirt_values`, ...), as f32 bits.
pub const MATERIAL_ROWS: usize = 18;

/// A part's material values (`MATERIAL_ROWS` rows of four), as f32 bits.
pub type MaterialValues = [[u32; 4]; MATERIAL_ROWS];

/// A four-layer material (`standard_uber_4lyr_*`, the most used shaders
/// after `standard`: a third of the world's materials), as its programs
/// read it (traced in its ray-traced resolve and pixel programs):
///
/// * its sixteen textures stand in one order (their names are not
///   known): the surface maps of layers 1 and 3, the mask, a map of the
///   parallax's steps, the surface maps of layers 0 and 2, the normal
///   map of layer 3, one not read, the colour of layer 2, the normal maps
///   of layers 1 and 2, the colours of layers 1, 3 and 0, the normal map
///   of layer 0, an overlay colour;
/// * a surface map's green is the roughness, its blue the height;
/// * the mask's red, green and blue weigh layers 0 to 2, what is left
///   layer 3; the weights are sharpened by the layers' heights (a
///   threshold, a contrast and a softness per layer);
/// * the layers' values are in the material's second block of constants:
///   two coordinate transforms (scale xy, offset zw) at 0x00 and 0x10,
///   which one each layer takes at 0x20 (1 the first), the bumpiness per
///   layer at 0x60, and contrast, threshold and softness per layer at
///   0xf0, 0x100 and 0x110 (0x20 lower in the `dfm` shaders without
///   `dpm`);
/// * each layer is tinted by the first colour stream (a scale and an
///   amount per layer, by multiplying or by the colour's luminance) and an
///   overlay colour (a sixteenth texture) is laid over it (an intensity,
///   an amount and how per layer); these values start at 0x130 in the
///   `dpm` shaders, 0x120 in the others, 0x100 in the `dfm` ones without
///   `dpm`: the overlay's mode, intensity and amount, the tint's mode,
///   scale and amount per layer, then whether to tint (+0x60), whether the
///   surface map's alpha masks the overlay (+0x74) and the tint (+0x78);
///   the overlay's coordinate set is at 0x78;
/// * the parallax shaders (`pxm`, `spx`) march the coordinates over the
///   dominant layer's height (its surface map's blue): the depth per layer
///   at 0xe0, a height bias per layer at 0xd0 (the `dpm` ones displace
///   by tessellation instead);
/// * the same two give a puddle's depth for the lighting's wetness in
///   every one that states them (rows 17 and 18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Uber {
    /// Colours of layers 0 to 3, their normal maps, their surface maps,
    /// the mask, the overlay.
    pub textures: [Option<u64>; UBER_TEXTURES],
    /// As f32 bits: the two transforms, the coordinate set per layer, the
    /// bumpiness, the contrast, the threshold and the softness per layer;
    /// the overlay's mode, intensity and amount, the tint's mode, scale
    /// and amount per layer; the switches (tint, overlay by the mask,
    /// tint by the mask, the overlay's coordinate set).
    pub values: MaterialValues,
}

impl Uber {
    /// Positions of the textures in the material's order: colours,
    /// normal maps, surface maps (layers 0 to 3), the mask.
    const ORDER: [usize; UBER_TEXTURES] = [13, 11, 8, 12, 14, 9, 10, 6, 4, 0, 5, 1, 2, 15];

    fn of(shader: &str, material: &Material, library: &Library, own: Option<&Path>) -> Option<Uber> {
        if !shader.contains("uber_4lyr") || material.textures.len() != 16 {
            return None;
        }
        let key = |k: usize| material.textures.get(k).and_then(|t| library.key(t, own));
        Some(Uber { textures: Self::ORDER.map(key), values: Self::values_of(shader, &material.second) })
    }

    /// The values a material's second block of constants holds for the
    /// shader named `shader` (as f32 bits; 0 where the block is short).
    fn values_of(shader: &str, second: &[u8]) -> MaterialValues {
        let deforming = shader.contains("_dfm") && !shader.contains("_dpm");
        let sharpening = if deforming { 0xd0 } else { 0xf0 };
        let tints = if deforming { 0x100 } else if shader.contains("_dpm") { 0x130 } else { 0x120 };
        let word = |at: usize| second.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or_default()));
        let float4 = |at: usize| -> [u32; 4] { std::array::from_fn(|k| word(at + 4 * k)) };
        let switches = [word(tints + 0x60), word(tints + 0x74), word(tints + 0x78), word(0x78)];
        // The parallax shaders' march depth and height bias per layer.
        let parallax = shader.contains("_pxm") || shader.contains("_spx");
        let (depth, bias) = if parallax { (float4(0xe0), float4(0xd0)) } else { ([0; 4], [0; 4]) };
        // The puddle's depth and offset per layer (not in the `dfm` ones
        // without `dpm`, which drop them).
        let (puddle_depth, puddle_offset) = if deforming { ([0; 4], [0; 4]) } else { (float4(0xe0), float4(0xd0)) };
        [
            float4(0x00),
            float4(0x10),
            float4(0x20),
            float4(0x60),
            float4(sharpening),
            float4(sharpening + 0x10),
            float4(sharpening + 0x20),
            float4(tints),
            float4(tints + 0x10),
            float4(tints + 0x20),
            float4(tints + 0x30),
            float4(tints + 0x40),
            float4(tints + 0x50),
            switches,
            depth,
            bias,
            puddle_depth,
            puddle_offset,
        ]
    }

    /// The values as floats (`values`' order).
    pub fn floats(&self) -> [[f32; 4]; MATERIAL_ROWS] {
        self.values.map(|v| v.map(f32::from_bits))
    }
}

/// The shape a tint palette's width `width` encodes: (rows, entries a
/// row). The low three bits are k, a row holds 256 >> k entries, and the
/// rows are the width over that (`width = rows (256 >> k) + k`: 37 is 4
/// rows of 8, 2051 64 rows of 32).
pub fn palette_shape(width: u32) -> (u32, u32) {
    let k = width & 7;
    (width >> (8 - k), 256 >> k)
}

/// The texture of the parameter right after the one named `name`, if it
/// is found: its key.
fn after(material: &Material, library: &Library, own: Option<&Path>, name: &str) -> Option<u64> {
    let h = hash(name);
    let at = material.textures.iter().position(|t| t.parameter == h)?;
    material.textures.get(at + 1).and_then(|t| library.key(t, own))
}

/// A material's values the shading takes, in thousandths (so a look
/// stays comparable and hashable): `bumpiness` (how much of the normal
/// map's slope is taken, 1 whole), `specularcolor` (a scale of the
/// specular reflectance, 1 as stored), `fresnel` (added to the
/// reflectance at normal incidence: the program scales its 0.04 by one
/// plus it) and `hardalphablend` (cut-outs: 0 soft, 1 hard).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Values {
    pub bumpiness: i16,
    pub specular: i16,
    pub fresnel: i16,
    pub hard_alpha: i16,
    /// `emissivemultiplier`: how bright an emissive surface glows (1 as
    /// stored).
    pub emissive: i16,
    /// A blending decal's colour opacity: a scale and a power its alpha
    /// is raised to (`decal_opacity`).
    pub decal_scale: i16,
    pub decal_power: i16,
    /// `translucency`: how much light a surface lets through from behind
    /// (0 as stored where it is not stated).
    pub translucency: i16,
}

impl Default for Values {
    fn default() -> Values {
        Values { bumpiness: 1000, specular: 1000, fresnel: 0, hard_alpha: 0, emissive: 1000, decal_scale: 1000, decal_power: 1000, translucency: 0 }
    }
}

impl Values {
    /// The values `material` states, the defaults for those it does not.
    pub fn of(material: &Material) -> Values {
        let get = |name: &str, default: i16| {
            material.value(hash(name)).map_or(default, |v| (v.value[0] * 1000.0).round().clamp(-30_000.0, 30_000.0) as i16)
        };
        let d = Values::default();
        let [decal_scale, decal_power] = decal_opacity(material).map(|v| (v * 1000.0).round().clamp(-30_000.0, 30_000.0) as i16);
        Values {
            bumpiness: get("bumpiness", d.bumpiness),
            specular: get("specularcolor", d.specular),
            fresnel: get("fresnel", d.fresnel),
            hard_alpha: get("hardalphablend", d.hard_alpha),
            emissive: get("emissivemultiplier", d.emissive),
            decal_scale,
            decal_power,
            translucency: get("translucency", d.translucency),
        }
    }

    /// As floats: bumpiness, specular, fresnel, hard alpha.
    pub fn floats(&self) -> [f32; 4] {
        [self.bumpiness, self.specular, self.fresnel, self.hard_alpha].map(|v| f32::from(v) / 1000.0)
    }

    /// The rest as floats: the emissive multiplier, a blending decal's
    /// colour opacity scale and power, the translucency.
    pub fn more(&self) -> [f32; 4] {
        let float = |v: i16| f32::from(v) / 1000.0;
        [float(self.emissive), float(self.decal_scale), float(self.decal_power), float(self.translucency)]
    }
}

/// A blending decal's colour opacity (`standard_decal_blend`,
/// `_hbb`: traced in their pixel programs): the alpha it writes the
/// colour with is a scale times the alpha raised to a power (the normal,
/// the roughness and a fourth target have their own pairs). The values'
/// names are not known; they follow `decalblendmode` (the colour's scale 8
/// bytes after it, its power 0x18). A scale of 0 is a decal of the normal
/// alone. Others: scale 1, power 1.
fn decal_opacity(material: &Material) -> [f32; 2] {
    let Some(mode) = material.value(hash("decalblendmode")) else {
        return [1.0, 1.0];
    };
    let at = |offset: u16| material.values.iter().find(|v| v.offset == offset && v.count == 1).map(|v| v.value[0]);
    match (at(mode.offset + 8), at(mode.offset + 0x18)) {
        (Some(scale), Some(power)) => [scale, power],
        _ => [1.0, 1.0],
    }
}

/// A standard-like material's surface (traced in `standard`'s deferred
/// program; `prop_batch` shares it): its colour is the colour map times
/// one moved toward the tint palette's colour and then toward a tint
/// colour, by amounts the packed map's alpha gives (masked by one value,
/// hardened by another, which is also the colour's amount); its roughness
/// takes an antialiasing term from how fast the normal turns across the
/// pixel. The values' names are not known; they are found by their places,
/// the same in the shaders laid out like `standard`: the colour is the
/// first three-float value after `hardalphablend`, the mask and the
/// hardening the two single values right before it, the antialiasing 0x14
/// before the mask; the grazing roughening by its hash
/// ([`GRAZING_ROUGHENING`]). None without them.
/// The hash of the name of `standard`'s grazing roughening (its roughness
/// times one and this times (1 - n.v)^10, traced in its deferred program):
/// a value whose name is not known and whose place is not the same from
/// one shader laid out like `standard` to another, so it is found by its
/// hash alone.
const GRAZING_ROUGHENING: u32 = 0x8f29_6ec1;

fn standard_surface(material: &Material) -> Option<[[u32; 4]; 2]> {
    let alpha = material.value(hash("hardalphablend"))?.offset;
    let colour = material.values.iter().filter(|v| v.count == 3 && v.offset > alpha).min_by_key(|v| v.offset)?;
    let single = |offset: u16| material.values.iter().find(|v| v.offset == offset && v.count == 1);
    let near = |before: &crate::model::Value| (1..=3u16).find_map(|k| before.offset.checked_sub(4 * k).and_then(single));
    let hardening = near(colour)?;
    let mask = near(hardening)?;
    let antialiasing = mask.offset.checked_sub(0x14).and_then(single).map_or(0.0, |v| v.value[0]);
    let grazing = material.value(GRAZING_ROUGHENING).map_or(0.0, |v| v.value[0]);
    let [r, g, b, _] = colour.value;
    Some([[r, g, b, mask.value[0]].map(f32::to_bits), [hardening.value[0], antialiasing, grazing, 0.0].map(f32::to_bits)])
}

/// A two-layer material's masks ([`LayerMasks`]), known by its
/// `blendsoftness`.
fn layer_masks(material: &Material, library: &Library, own: Option<&Path>) -> Option<LayerMasks> {
    let soft = material.value(hash("blendsoftness"))?.offset;
    let at = |offset: Option<u16>, count: u8| offset.and_then(|o| material.values.iter().find(|v| v.offset == o && v.count >= count));
    let weights = at(soft.checked_sub(0x10), 4)?.value;
    let one = |offset: Option<u16>| at(offset, 1).map_or(0.0, |v| v.value[0]);
    let switches = [one(soft.checked_sub(0x18)), one(soft.checked_sub(0x1c)), one(soft.checked_add(0x70)), 0.0];
    let textures = [by_name(material, library, own, &["lyr0materialbtex"]), by_name(material, library, own, &["lyr1materialbtex"]), after(material, library, own, "lyr1normaltex")];
    Some(LayerMasks { textures, values: [weights.map(f32::to_bits), switches.map(f32::to_bits)] })
}

/// A blending decal's opacities for its normal and its roughness (the
/// same traced tail as `decal_opacity`): each a scale times the alpha to a
/// power, the normal's scale 0xc after `decalblendmode` and its power
/// 0x1c, the roughness's 0x10 and 0x20. None where they are not stated.
fn decal_targets(material: &Material) -> Option<[u32; 4]> {
    let mode = material.value(hash("decalblendmode"))?;
    let at = |after: u16| material.values.iter().find(|v| v.offset == mode.offset + after && v.count == 1).map(|v| v.value[0]);
    Some([at(0xc)?, at(0x1c)?, at(0x10)?, at(0x20)?].map(f32::to_bits))
}

/// The name of the texture parameter whose name hashes to `parameter`,
/// if it is one of those asked for.
pub fn parameter_name(parameter: u32) -> Option<&'static str> {
    static HASHED: std::sync::OnceLock<Vec<(u32, &'static str)>> = std::sync::OnceLock::new();
    let hashed = HASHED.get_or_init(|| PARAMETERS.iter().map(|n| (hash(n), *n)).collect());
    hashed.iter().find(|(h, _)| *h == parameter).map(|(_, n)| *n)
}

/// How a part is drawn: its colour texture and the set of texture
/// coordinates (0 or 1) it is read by, a second layer blended over it by
/// the mesh's blend stream, and a grime map multiplied in (read by the
/// colour's set); its normal map (`bumptex`, else the first layer's
/// `lyr0normaltex`), its `speculartex` and `emissivetex`, the family of
/// shading its shader belongs to ([`Family`]), and which of the viewer's
/// tints colours it (0 none: see [`Tint`]). Its textures are known by
/// their keys: a database's id or a dictionary texture's key
/// ([`Library::key`]), each decoded by [`Library::decode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Look {
    pub colour: Option<u64>,
    pub colour_set: u8,
    /// How the colour's coordinates are scaled (`lyr0uvscale`), as the
    /// bits of two floats (1, 1 or 0, 0 for none).
    pub colour_scale: [u32; 2],
    pub layer: Option<u64>,
    pub layer_set: u8,
    /// The second layer's scale (`lyr1uvscale`).
    pub layer_scale: [u32; 2],
    pub dirt: Option<u64>,
    pub normal: Option<u64>,
    pub specular: Option<u64>,
    pub emissive: Option<u64>,
    /// The second packed map (`speculartex2`) and the detail map.
    pub packed: Option<u64>,
    pub detail: Option<u64>,
    /// The tint palette (`tintpalettetex`): a row of texels whose width
    /// tells its rows and their length ([`palette_shape`]), indexed by the
    /// colour stream's blue.
    pub palette: Option<u64>,
    pub values: Values,
    pub family: Family,
    pub tint: u8,
    /// A garment's layer (0 the body, 1 what is worn on it, 2 what is
    /// worn over that): where meshes of two layers pass through each
    /// other the outer one is drawn.
    pub stack: u8,
    /// Hair cards made here (`hair.rs`): the program cuts strands out of
    /// each card by its texture coordinates.
    pub strands: bool,
    /// A four-layer material (`standard_uber_4lyr_*`): its layers'
    /// textures and values (`Uber`).
    pub uber: Option<Uber>,
    /// It cuts holes by the colour's alpha: a `cutout` shader, or a
    /// material in the alpha-tested draw bucket (`model::CUTOUT_BUCKET`;
    /// the title runs the alpha test only for these).
    pub cutout: bool,
    /// A parallax shader's (`*_pxm*`, not the four-layer ones) height
    /// scale and bias (`heightscale`, `heightbias`) as f32 bits: its
    /// coordinates are marched over the height in `speculartex2`'s blue.
    pub parallax: Option<[u32; 2]>,
    /// A two-layer material's blend of its second layer (`blendsoftness`,
    /// `blendintensity`, `blendoffset`), where it states them: how the
    /// second colour stream's red is hardened, scaled and offset into the
    /// second layer's share (traced in `standard_2lyr`'s programs).
    pub layer_blend: Option<[u32; 3]>,
    /// A two-layer material's tints (`layer_tints`), as f32 bits: how much
    /// each layer takes of its palette colour (`lyr0tint`, `lyr1tint`), and
    /// which colour each takes (1 the palette's row by the first colour
    /// stream's blue, 2 the next row by the second stream's alpha).
    pub layer_tints: Option<[u32; 4]>,
    /// An emissive material's `emissivecolormultiplier` (`standard_emissive_layer`
    /// and its kin), as f32 bits: the glow's colour is the emissive map's
    /// times it.
    pub emissive_colour: Option<[u32; 3]>,
    /// A material's microdetail (`detail_values`), as f32 bits: the
    /// intensity, the coordinates' scale, the mask; the layer, the
    /// rotation, the colour's amount, the roughness's amount down; its
    /// amount up, the layer table's three words; the anti-tiling switch.
    pub microdetail: Option<[[u32; 4]; 4]>,
    /// A blending decal's normal and roughness opacities (`decal_targets`),
    /// as f32 bits: the normal's scale and power, the roughness's.
    pub decal_targets: Option<[u32; 4]>,
    /// A two-layer material's masks (`layer_masks`).
    pub layer_masks: Option<LayerMasks>,
    /// A standard-like material's surface (`standard_surface`), as f32
    /// bits: the tint colour and how much the packed map's alpha masks the
    /// tint; the tint's hardening (and the colour's amount), the specular
    /// antialiasing, the grazing roughening.
    pub surface: Option<[[u32; 4]; 2]>,
    /// A dirt shader's values (`with_dirt`), as f32 bits in the layout of
    /// the GPU's material values: the dirt coordinates' bias xy, the
    /// factor, the colour's intensity; the roughness, the overlay switch,
    /// the threshold switch.
    pub dirt_values: Option<MaterialValues>,
    /// A height-blended decal's (`standard_decal_hbb*`) height texture and
    /// values (`with_height_blend`).
    pub height_blend: Option<HeightBlend>,
    /// A garment read through its tint palette (`wardrobe.rs`): the colour
    /// texture's green is a column of the palette, the rows these three
    /// (the second blended in by the colour's red, the third by its blue;
    /// 255 none), and the palette's colour is the albedo.
    pub palette_rows: Option<[u8; 3]>,
    /// Cube maps the part samples (`cube::Cube`; the GPU's cube bindings,
    /// none for most materials).
    pub cubes: [Option<u64>; 2],
    /// The batched props' lowest level's metalness and roughness
    /// (`props::lowest`; the `prop` family only), as f32 bits.
    pub prop: Option<[u32; 4]>,
    /// A plant, cable, emissive-layer or glass material's program and its
    /// values (`flora.rs`).
    pub flora: Option<flora::Flora>,
    /// A vehicle's or weapon's material as its program reads it
    /// ([`vehicle::Shading`]), where the assembly says it is one.
    pub vehicle: Option<vehicle::Shading>,
    /// An interior's room behind its windows (`room.rs`; its cubes are
    /// also in `cubes`, its card atlas in [`ROOM_ATLAS_SLOT`]).
    pub room: Option<room::Room>,
    /// A special look the title lights by a program of its own
    /// (`lobe.rs`; its texture in [`LOBE_TEXTURE_SLOT`]).
    pub lobe: Option<lobe::Lobe>,
}

/// The GPU's texture slots of a look: the nine of every material, then a
/// four-layer material's thirteen.
pub const TEXTURE_SLOTS: usize = 9 + UBER_TEXTURES;

/// The four-layer slot a height-blended decal's height texture takes (the
/// mask's: a decal has no layers).
pub const HEIGHT_SLOT: usize = 9 + 12;

/// The four-layer slot an interior's card atlas takes (the first
/// layer's colour: an interior has no four layers).
pub const ROOM_ATLAS_SLOT: usize = 9;

/// The four-layer slot a special look's texture takes (the first layer's
/// normal map, read as it is).
pub const LOBE_TEXTURE_SLOT: usize = 9 + 4;

/// The four-layer slots a two-layer material's masks take ([`LayerMasks`]:
/// the first two surface maps' and the mask's).
pub const LAYER_MASK_SLOTS: [usize; 3] = [9 + 8, 9 + 9, 9 + 12];

/// A two-layer material's masks (traced in `standard_2lyr`'s programs):
/// each layer's material map's alpha masks its tint (`lyr0materialbtex`,
/// `lyr1materialbtex`), and a blend mask (the texture after
/// `lyr1normaltex`, its name not known) raises the second layer's share:
/// the share's colour-stream red times one and the mask's channels
/// weighed (inverted where asked). The values' names are not known; they
/// stand at fixed places by `blendsoftness`: the weights 0x10 before it,
/// whether to invert 0x18 before, the mask's coordinate set 0x1c before,
/// how much the material maps mask the tints 0x70 after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LayerMasks {
    /// The layers' material maps, the blend mask.
    pub textures: [Option<u64>; 3],
    /// As f32 bits: the mask's weights; whether to invert, its set, the
    /// tints' masking.
    pub values: [[u32; 4]; 2],
}

/// A height-blended decal (`standard_decal_hbb*`, traced in its pixel
/// program): where its height (`heighttexture` on the set `heightuvset`
/// says, its channels weighed by a mask whose name is not known, the
/// float4 0x10 before `heightuvset`) stands between `heightblendmin` and
/// `heightblendmax`, against the vertices' alpha, hardened by
/// `blendsoftness`, says how much of it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HeightBlend {
    pub texture: u64,
    /// As f32 bits: the least and most height, the softness, the set (1
    /// the first); the channel mask.
    pub values: [[u32; 4]; 2],
}

impl Look {
    /// The textures it draws with, in the order of the GPU's slots:
    /// colour, second layer, grime, normal, specular, emissive, packed,
    /// detail, tint palette, then a four-layer material's ([`Uber`]).
    pub fn slots(&self) -> [Option<u64>; TEXTURE_SLOTS] {
        let mut uber = self.uber.map_or([None; UBER_TEXTURES], |u| u.textures);
        if let (None, Some(masks)) = (self.uber, self.layer_masks) {
            for (slot, texture) in LAYER_MASK_SLOTS.into_iter().zip(masks.textures) {
                uber[slot - 9] = texture;
            }
        }
        if let (None, Some(height)) = (self.uber, self.height_blend) {
            uber[HEIGHT_SLOT - 9] = Some(height.texture);
        }
        if let (None, Some(room)) = (self.uber, self.room) {
            uber[ROOM_ATLAS_SLOT - 9] = room.atlas;
        }
        if let (None, Some(lobe)) = (self.uber, self.lobe) {
            uber[LOBE_TEXTURE_SLOT - 9] = lobe.texture;
        }
        let plain = [self.colour, self.layer, self.dirt, self.normal, self.specular, self.emissive, self.packed, self.detail, self.palette];
        std::array::from_fn(|k| if k < plain.len() { plain[k] } else { uber[k - plain.len()] })
    }

    /// Whether it lays on a two-layer material's grime by the mesh's own
    /// second set of coordinates ([`with_layered_dirt`]): the GPU carries
    /// that set beside the layers' (in a window room's place, which such a
    /// part has not; `gpu.rs`).
    pub fn reads_second_set(&self) -> bool {
        self.room.is_none() && self.dirt_values.is_some_and(|rows| rows[LAYERED_DIRT_SCALE_ROW][2] == 1.0f32.to_bits())
    }

    /// The textures it draws with.
    pub fn ids(&self) -> impl Iterator<Item = u64> {
        self.slots().into_iter().chain(self.cubes).flatten()
    }

    /// The look without its textures (a mesh without coordinates): the
    /// family, tint, values, flora program and vehicle shading stay, and so do a batched prop's lowest
    /// level's palette (read by the colour stream, not by coordinates),
    /// its values and surface terms.
    pub fn untextured(&self) -> Look {
        let lowest = self.family == Family::Prop && self.prop.is_some();
        Look {
            family: self.family,
            tint: self.tint,
            values: self.values,
            flora: self.flora,
            vehicle: self.vehicle,
            palette: self.palette.filter(|_| lowest),
            prop: self.prop.filter(|_| lowest),
            surface: self.surface.filter(|_| lowest),
            ..Look::default()
        }
    }
}

/// The viewer's tints, by number (a part's [`Look::tint`]): colours the
/// user picks where the title's own are in data that is not read (a
/// vehicle's paint, a garment's colours, a skin's tone).
pub mod tint {
    pub const NONE: u8 = 0;
    pub const PRIMARY: u8 = 1;
    pub const SECONDARY: u8 = 2;
    pub const SKIN: u8 = 3;
    pub const HAIR: u8 = 4;
    pub const FINISH: u8 = 5;
    /// A character's slots from here on, one each.
    pub const SLOTS: u8 = 6;
    pub const COUNT: usize = 32;
}

/// A family of shading: a small set the viewer's one GPU program draws,
/// chosen per material by its shader's name (from the shader archive)
/// and its texture parameters. Not a translation of the title's shaders:
/// a look good enough to judge textures by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, PartialOrd, Ord)]
pub enum Family {
    /// The plain path: the colour, layers and grime as before.
    #[default]
    Plain,
    /// A vehicle's paint: a picked colour under a clear coat.
    Paint,
    /// Chrome and bright metal: mostly a reflection.
    Chrome,
    /// Glass: blended, tinted, reflecting.
    Glass,
    /// Lamps: emissive when the lights are on.
    Lamp,
    /// Tyres and rubber.
    Rubber,
    /// Decals and liveries, blended over what is under them.
    Decal,
    /// Skin: softened light.
    Skin,
    /// Hair: cut out and blended, two-sided.
    Hair,
    /// Eyes: a sharp glint.
    Eye,
    /// Cloth: a tint over the material's detail, a soft sheen.
    Cloth,
    /// Jewellery and accessories' metal.
    Jewel,
    /// A weapon's body: metal and polymer by its mask.
    Gun,
    /// A scope's lens: blended.
    Lens,
    /// Leaves, grass and the like: cut out, two-sided, lit through.
    Foliage,
    /// A coloured surface under a clear coat (not a vehicle's paint).
    Coat,
    /// Water: the sea's surface the window lays at sea level.
    Water,
    /// The batched props' lowest level (`prop_batch_slod*`): no maps, the
    /// tint palette's colour and values of its own (`props.rs`).
    Prop,
}

impl Family {
    pub const ALL: [Family; 18] = [
        Family::Plain,
        Family::Paint,
        Family::Chrome,
        Family::Glass,
        Family::Lamp,
        Family::Rubber,
        Family::Decal,
        Family::Skin,
        Family::Hair,
        Family::Eye,
        Family::Cloth,
        Family::Jewel,
        Family::Gun,
        Family::Lens,
        Family::Foliage,
        Family::Coat,
        Family::Water,
        Family::Prop,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Family::Plain => "plain",
            Family::Paint => "paint",
            Family::Chrome => "chrome",
            Family::Glass => "glass",
            Family::Lamp => "lamp",
            Family::Rubber => "rubber",
            Family::Decal => "decal",
            Family::Skin => "skin",
            Family::Hair => "hair",
            Family::Eye => "eye",
            Family::Cloth => "cloth",
            Family::Jewel => "jewel",
            Family::Gun => "gun",
            Family::Lens => "lens",
            Family::Foliage => "foliage",
            Family::Coat => "coat",
            Family::Water => "water",
            Family::Prop => "prop",
        }
    }

    /// Drawn blended, after everything solid, farthest first.
    pub fn blended(self) -> bool {
        matches!(self, Family::Glass | Family::Decal | Family::Hair | Family::Lens | Family::Water)
    }

    /// The family a shader's name says, by its words (`None` where the
    /// name says nothing, or is not known): the first of [`SHADER_WORDS`]
    /// whose words the name holds (one of the first list, all of the
    /// second, none of the third).
    pub fn of_shader(name: &str) -> Option<Family> {
        let n = name.to_ascii_lowercase();
        let ped_cloth = n.ends_with("ped_standard") || n.contains("ped_standard_lod");
        SHADER_WORDS
            .iter()
            .find(|(_, any, all, none)| any.iter().any(|w| n.contains(w)) && all.iter().all(|w| n.contains(w)) && !none.iter().any(|w| n.contains(w)))
            .map(|(f, ..)| *f)
            .or_else(|| ped_cloth.then_some(Family::Cloth))
    }
}

/// Words of shaders' names and the family they say, the first that
/// applies taken: (family, one of these, all of these, none of these).
type ShaderWords = (Family, &'static [&'static str], &'static [&'static str], &'static [&'static str]);
const SHADER_WORDS: [ShaderWords; 19] = [
    // Water on meshes (puddles, fountains, pools): the title shades them
    // with its water surface (`flora.rs`).
    (Family::Water, &["water_"], &[], &["vehicle_water"]),
    (Family::Glass, &["glass", "window"], &[], &[]),
    (Family::Hair, &["hair"], &[], &["accessory"]),
    (Family::Eye, &["eye"], &[], &["eyewear"]),
    (Family::Rubber, &["tyre", "tire", "rubber"], &[], &[]),
    (Family::Decal, &["decal", "licenseplate", "advert"], &[], &[]),
    (Family::Lamp, &["emissive", "reflector", "lightbulb"], &[], &[]),
    (Family::Chrome, &["wheel", "brakedisc", "chrome"], &["vehicle"], &[]),
    (Family::Skin, &["skin", "head"], &["ped"], &[]),
    (Family::Jewel, &["iridescence", "sheen", "jewel", "diffraction"], &[], &[]),
    (Family::Gun, &["weapon"], &[], &[]),
    (Family::Cloth, &["muv", "cloth", "secmo"], &["ped"], &[]),
    (Family::Cloth, &["ped_standard_lod"], &[], &[]),
    (Family::Cloth, &["fabric", "_cloth"], &[], &[]),
    // `terrain_lod_grass*` is ground (traced: a terrain program), not
    // leaves.
    (Family::Foliage, &["trees", "grass", "leaves", "foliage", "bush"], &[], &["trunk", "terrain"]),
    (Family::Coat, &["clearcoat"], &[], &[]),
    // A surface blended by its texture's alpha, as a decal is.
    (Family::Decal, &["_alpha"], &[], &[]),
    // The batched props' lowest level (the higher ones are `standard`).
    (Family::Prop, &["prop_batch"], &["slod"], &[]),
    (Family::Plain, &["standard", "prop", "cable", "trunk", "signs"], &[], &["ped_"]),
];

/// The families of the materials' shaders, by the hash a material names
/// its shader with: from the names the shader archives of the library's
/// folder state, those names with one variant word put in, and, for a
/// hash none of these give, a search of the names with up to three
/// variant words added at the end ([`APPENDED_WORDS`]: measured on a
/// dump, `standard_decal_blend` is the most used such shader, on 46,000
/// materials of three archives, `standard_decal_blend_ground` another).
pub struct ShaderFamilies {
    known: std::collections::HashMap<u32, Family>,
    /// The archives' names, lower case.
    names: Vec<String>,
    /// The same by their hashes.
    by_hash: std::collections::HashMap<u32, String>,
    /// Hashes searched for, and what was found.
    searched: std::sync::Mutex<std::collections::HashMap<u32, Option<Family>>>,
}

impl ShaderFamilies {
    fn of_names(names: Vec<String>) -> ShaderFamilies {
        let mut known: std::collections::HashMap<u32, Family> = variants(names.iter()).filter_map(|n| Some((hash(&n), Family::of_shader(&n)?))).collect();
        known.extend(names.iter().filter_map(|n| Some((hash(n), Family::of_shader(n)?))));
        let by_hash = names.iter().map(|n| (hash(n), n.clone())).collect();
        ShaderFamilies { known, names, by_hash, searched: std::sync::Mutex::default() }
    }

    /// The name of the shader of hash `shader`, as the archives state it
    /// (lower case).
    pub fn name(&self, shader: u32) -> Option<&str> {
        self.by_hash.get(&shader).map(String::as_str)
    }

    /// The family of the shader of hash `shader`, if its name is found.
    pub fn get(&self, shader: u32) -> Option<Family> {
        if let Some(&family) = self.known.get(&shader) {
            return Some(family);
        }
        if let Some(&found) = self.searched.lock().ok()?.get(&shader) {
            return found;
        }
        let found = appended_name(&self.names, shader).and_then(|n| Family::of_shader(&n));
        self.searched.lock().ok()?.insert(shader, found);
        found
    }
}

/// Words a shader's name gains at its end in the variants no program is
/// named for: [`VARIANT_WORDS`] and the decal's blends and layers.
const APPENDED_WORDS: [&str; 16] =
    ["decal", "alpha", "emissive", "cutout", "doublesided", "ground", "cloth", "secmo", "lod", "batch", "glass", "blend", "hbb", "pxm", "dirt", "tnt"];

/// The one-at-a-time hash carried on over `bytes` from `state`, not
/// finished (so a name's hash is carried on word by word).
fn hash_on(mut state: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        state = state.wrapping_add(u32::from(b));
        state = state.wrapping_add(state << 10);
        state ^= state >> 6;
    }
    state
}

fn hash_finish(mut state: u32) -> u32 {
    state = state.wrapping_add(state << 3);
    state ^= state >> 11;
    state.wrapping_add(state << 15)
}

/// The name among `names` with one to three of [`APPENDED_WORDS`] added
/// whose hash is `wanted`.
fn appended_name(names: &[String], wanted: u32) -> Option<String> {
    for name in names {
        let base = hash_on(0, name.as_bytes());
        for a in APPENDED_WORDS {
            let one = hash_on(hash_on(base, b"_"), a.as_bytes());
            if hash_finish(one) == wanted {
                return Some(format!("{name}_{a}"));
            }
            for b in APPENDED_WORDS {
                let two = hash_on(hash_on(one, b"_"), b.as_bytes());
                if hash_finish(two) == wanted {
                    return Some(format!("{name}_{a}_{b}"));
                }
                for c in APPENDED_WORDS {
                    if hash_finish(hash_on(hash_on(two, b"_"), c.as_bytes())) == wanted {
                        return Some(format!("{name}_{a}_{b}_{c}"));
                    }
                }
            }
        }
    }
    None
}

/// The shader families of the library's folder (read once, on first
/// use; none for a library made of files).
pub fn shader_families(library: &Library) -> &'static ShaderFamilies {
    static FAMILIES: std::sync::OnceLock<ShaderFamilies> = std::sync::OnceLock::new();
    FAMILIES.get_or_init(|| {
        let root = library.root();
        let names = if root.as_os_str().is_empty() { Vec::new() } else { crate::shaders::names(root).into_values().map(|n| n.to_lowercase()).collect() };
        ShaderFamilies::of_names(names)
    })
}

/// Words a material shader's name is varied by (`standard` and
/// `standard_decal`, `standard_dirt` and `standard_dirt_alpha`,
/// `prop_batch` and `prop_2lyr_batch`).
const VARIANT_WORDS: [&str; 12] = ["decal", "alpha", "emissive", "cutout", "doublesided", "ground", "cloth", "secmo", "lod", "batch", "glass", "2lyr"];

/// Names the shader archive's names give with one of [`VARIANT_WORDS`]
/// put in at a word boundary or added to the end: the archive names
/// only the shaders that have programs of their own, and a variant's
/// name is found by its hash among these.
fn variants<'a>(names: impl Iterator<Item = &'a String>) -> impl Iterator<Item = String> {
    names.flat_map(|name| {
        let parts: Vec<&str> = name.split('_').collect();
        VARIANT_WORDS.iter().flat_map(move |word| {
            let parts = parts.clone();
            (1..=parts.len()).map(move |at| [&parts[..at], &[*word], &parts[at..]].concat().join("_"))
        })
    })
}

/// Texels of a texture `width` wide a metre of the mesh holds when read
/// by `uvs`: the square root of the coordinates' area over the surface's
/// area, times the width. `None` without coordinates or surface.
///
/// Measured over the parts about one city block (14,391 with a colour
/// texture), the first set holds the colour at 64 to 2,048 texels a metre
/// in four parts of five; the rest are finer (a wire mesh at 4,000, a
/// decal strip) or coarser (an atlas stretched over a wall). Choosing
/// the second set where the first is finer was tried and undone: a fine
/// mesh is meant to be fine, and read coarser its holes were drawn as
/// solid diamonds.
pub fn density(mesh: &Mesh, uvs: &[[f32; 2]], width: u32) -> Option<f32> {
    if uvs.len() != mesh.points.len() || uvs.is_empty() {
        return None;
    }
    let (mut uv_area, mut area) = (0f64, 0f64);
    for t in &mesh.triangles {
        let [a, b, c] = t.map(|i| i as usize);
        let (Some(pa), Some(pb), Some(pc)) = (mesh.points.get(a), mesh.points.get(b), mesh.points.get(c)) else {
            continue;
        };
        let e1: [f64; 3] = std::array::from_fn(|k| f64::from(pb[k] - pa[k]));
        let e2: [f64; 3] = std::array::from_fn(|k| f64::from(pc[k] - pa[k]));
        let cross = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        area += (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
        let (u1, u2) = (
            [uvs[b][0] - uvs[a][0], uvs[b][1] - uvs[a][1]],
            [uvs[c][0] - uvs[a][0], uvs[c][1] - uvs[a][1]],
        );
        uv_area += f64::from(u1[0] * u2[1] - u1[1] * u2[0]).abs();
    }
    (area > 0.0).then(|| (uv_area / area).sqrt() as f32 * width as f32)
}

/// The coordinates layer `n` of a layered material is read by, as the
/// title's programs choose them: `lyr<n>uvset` 1 the first set, else the
/// second (where the mesh has one), and `lyr<n>uvscale` the scale
/// (`uv_transform`); a material without them the first set, unscaled.
fn layer_coordinates(material: &Material, mesh: &Mesh, n: u8) -> (u8, [u32; 2]) {
    let set = material.value(hash(&format!("lyr{n}uvset"))).map(|v| v.value[0]);
    let set = match set {
        Some(s) if s != 1.0 && !mesh.uvs2.is_empty() => 1,
        _ => set_for(mesh),
    };
    let scale = material.value(hash(&format!("lyr{n}uvscale"))).filter(|v| v.count >= 2).map_or([1.0, 1.0], |v| [v.value[0], v.value[1]]);
    (set, scale.map(f32::to_bits))
}

/// Texture coordinates scaled as the title's programs scale a layer's:
/// u by the first factor, v about its far edge by the second (v grows
/// downward: `1 - b (1 - v)`).
pub fn uv_transform(uv: [f32; 2], scale: [u32; 2]) -> [f32; 2] {
    let [a, b] = scale.map(f32::from_bits);
    if (a == 1.0 && b == 1.0) || scale == [0, 0] {
        return uv;
    }
    [a * uv[0], 1.0 - b * (1.0 - uv[1])]
}

/// The set of coordinates a texture is read by: the first, or the
/// second where the mesh has no first.
pub fn set_for(mesh: &Mesh) -> u8 {
    u8::from(mesh.uvs.is_empty() && !mesh.uvs2.is_empty())
}

/// The sRGB texture of `material` in the role `role`, with its width.
fn in_role(material: &Material, library: &Library, own: Option<&Path>, role: Role) -> Option<(u64, u32)> {
    material.textures.iter().filter(|t| Role::of(t.parameter) == role).find_map(|t| srgb_key(t, library, own))
}

/// The key of the texture of `reference` and its width, where it is
/// found in an sRGB format.
pub fn srgb_key(reference: &TextureRef, library: &Library, own: Option<&Path>) -> Option<(u64, u32)> {
    let key = library.key(reference, own)?;
    library.info(key).filter(|info| is_srgb(info.format)).map(|info| (key, info.width))
}

/// How `mesh` drawn with `material` looks: the colour by its role
/// (`diffusetex`, else the first layer, else `colour` as the caller
/// chose it), the second layer where the mesh has a blend stream, and the
/// grime. Textures are known by their keys, found for a model read from
/// the archive at `own` (`sources.rs`).
pub fn look(material: &Material, mesh: &Mesh, library: &Library, own: Option<&Path>, colour: Option<u64>) -> Look {
    let named = in_role(material, library, own, Role::Colour).or_else(|| in_role(material, library, own, Role::Layer(0)));
    // A terrain's tile colour (chosen by the caller) stays.
    let (id, _) = match named {
        Some(found) if !crate::scene::covers_its_tile(mesh) => found,
        _ => {
            return finish(Look { colour, colour_set: set_for(mesh), ..Look::default() }, material, library, own);
        }
    };
    let layer = in_role(material, library, own, Role::Layer(1)).filter(|_| mesh.blend.len() == mesh.points.len());
    let (colour_set, colour_scale) = layer_coordinates(material, mesh, 0);
    let (layer_set, layer_scale) = layer_coordinates(material, mesh, 1);
    let plain = Look {
        colour: Some(id),
        colour_set,
        colour_scale,
        layer: layer.map(|(id, _)| id),
        layer_set,
        layer_scale,
        layer_blend: layer_blend(material).filter(|_| layer.is_some()),
        layer_tints: layer_tints(material).filter(|_| layer.is_some()),
        microdetail: detail_values(material),
        decal_targets: decal_targets(material),
        layer_masks: layer_masks(material, library, own).filter(|_| layer.is_some()),
        surface: standard_surface(material).filter(|_| layer.is_none()),
        emissive_colour: material.value(hash("emissivecolormultiplier")).filter(|v| v.count >= 3).map(|v| [v.value[0], v.value[1], v.value[2]].map(f32::to_bits)),
        dirt: in_role(material, library, own, Role::Dirt).map(|(id, _)| id),
        ..Look::default()
    };
    let look = with_dirt(finish(plain, material, library, own), material, mesh, library, own);
    Look { height_blend: height_blend(material, library, own), ..look }
}

/// A height-blended decal's height texture and values ([`HeightBlend`]),
/// known by its `heightblendmax` and `heighttexture`.
fn height_blend(material: &Material, library: &Library, own: Option<&Path>) -> Option<HeightBlend> {
    let one = |name: &str| material.value(hash(name)).map(|v| v.value[0]);
    let most = one("heightblendmax")?;
    let texture = by_name(material, library, own, &["heighttexture"])?;
    let set = material.value(hash("heightuvset"))?;
    let mask = material.values.iter().find(|v| v.offset + 0x10 == set.offset && v.count == 4).map_or([1.0, 0.0, 0.0, 0.0], |v| v.value);
    let row = [one("heightblendmin").unwrap_or(0.0), most, one("blendsoftness").unwrap_or(0.0), set.value[0]];
    Some(HeightBlend { texture, values: [row.map(f32::to_bits), mask.map(f32::to_bits)] })
}

/// A two-layer material's tints (`Look::layer_tints`; traced in
/// `standard_2lyr`'s programs): each layer's colour times one and its
/// palette colour mixed by its tint. Which palette colour a layer takes
/// is a value whose name is not known, 0x24 after `lyr0tint` and 0x28
/// after `lyr1tint` (1 or 2; others are taken as 1). None without either
/// tint.
fn layer_tints(material: &Material) -> Option<[u32; 4]> {
    let tint = |name: &str| material.value(hash(name));
    let (first, second) = (tint("lyr0tint"), tint("lyr1tint"));
    if first.is_none() && second.is_none() {
        return None;
    }
    let at = |offset: u16| material.values.iter().find(|v| v.offset == offset && v.count == 1).map(|v| v.value[0]);
    let which = |v: Option<&crate::model::Value>, after: u16| v.and_then(|v| at(v.offset + after)).filter(|&s| s == 1.0 || s == 2.0).unwrap_or(1.0);
    let amount = |v: Option<&crate::model::Value>| v.map_or(0.0, |v| v.value[0]);
    Some([amount(first), amount(second), which(first, 0x24), which(second, 0x28)].map(f32::to_bits))
}

/// A material's microdetail (traced in `standard`'s deferred pixel
/// program): a layer of the title's detail atlas (a global array, not one
/// of the material's textures) read by the coordinates turned and scaled,
/// times the object's scale; its red and green bend the normal, its blue
/// brightens or darkens the colour and moves the roughness, by a mask.
/// Its values' names are not known; they stand at fixed places after
/// `bumpiness` (the same in the shaders that have them): a float4 0x44
/// after it (its y the intensity, zw the coordinates' scale; a scale of
/// 24 both ways is no detail), then at 0x54 the mask (below 0: the packed
/// map's red), 0x58 the layer (below 0: picked by the packed map's green
/// from a table of three words of 2-bit fields at 0x84), 0x5c a switch
/// to read it twice at offsets a noise picks (against tiling), 0x60 the rotation
/// in degrees, 0x64 the colour's amount, 0x68 and 0x6c the roughness's
/// amounts down and up. None without them.
fn detail_values(material: &Material) -> Option<[[u32; 4]; 4]> {
    let bump = material.value(hash("bumpiness"))?;
    let at = |after: u16, count: u8| material.values.iter().find(|v| v.offset == bump.offset + after && v.count >= count);
    let [_, intensity, u, v] = at(0x44, 4)?.value;
    if u == 24.0 && v == 24.0 {
        return None;
    }
    let one = |after: u16| at(after, 1).map(|v| v.value[0]);
    let table = at(0x84, 3)?.value;
    Some([
        [intensity, u, v, one(0x54)?].map(f32::to_bits),
        [one(0x58)?, one(0x60).unwrap_or(0.0), one(0x64).unwrap_or(0.0), one(0x68).unwrap_or(0.0)].map(f32::to_bits),
        [one(0x6c).unwrap_or(0.0).to_bits(), table[0].to_bits(), table[1].to_bits(), table[2].to_bits()],
        [one(0x5c).unwrap_or(0.0).to_bits(), 0, 0, 0],
    ])
}

/// A two-layer material's blend values (`Look::layer_blend`), as f32
/// bits; none if it states neither the intensity nor the offset.
fn layer_blend(material: &Material) -> Option<[u32; 3]> {
    let get = |name: &str| material.value(hash(name)).map(|v| v.value[0]);
    let (intensity, offset) = (get("blendintensity"), get("blendoffset"));
    if intensity.is_none() && offset.is_none() {
        return None;
    }
    Some([get("blendsoftness").unwrap_or(1.0), intensity.unwrap_or(1.0), offset.unwrap_or(0.0)].map(f32::to_bits))
}

/// A dirt shader's look (`standard_dirt*`, traced in its pixel program;
/// known by its `dirtfactor`): its dirt map (`diffusetex2`) read by the
/// second set of coordinates scaled by `dirtuvscale` (the layer's
/// coordinates, which it has no layer for) and offset by `dirtuvbias`;
/// how much shows is the dirt map's alpha times the vertices' alpha times
/// `dirtfactor` (or past a threshold, with `usealphathresholddirt`), times
/// `dirtdiffuseintensity` for the colour, which is moved toward the
/// dirt's (overlaid on it with `dirtblend`); `dirtroughness` roughens.
/// An alpha one (`standard_dirt_alpha`: a window's grime sheet) is as
/// opaque as its colour's alpha raised by the dirt ([`dirt_alpha_gain`]).
fn with_dirt(look: Look, material: &Material, mesh: &Mesh, library: &Library, own: Option<&Path>) -> Look {
    if look.layer.is_some() {
        return with_layered_dirt(look, material);
    }
    let Some(factor) = material.value(hash("dirtfactor")) else {
        return look;
    };
    let Some(map) = by_name(material, library, own, &["diffusetex2"]) else {
        return look;
    };
    let pair = |name: &str, default: [f32; 2]| material.value(hash(name)).filter(|v| v.count >= 2).map_or(default, |v| [v.value[0], v.value[1]]);
    let scale = pair("dirtuvscale", [1.0, 1.0]);
    let bias = pair("dirtuvbias", [0.0, 0.0]);
    let extra = dirt_rows(material, bias, factor.value[0]);
    Look {
        dirt: Some(map),
        layer: None,
        layer_set: u8::from(!mesh.uvs2.is_empty()),
        layer_scale: scale.map(f32::to_bits),
        dirt_values: Some(extra),
        ..look
    }
}

/// The alpha up to which an alpha dirt shader's dirt grows with the
/// colour's alpha (named only by its hash; +0x12c of
/// `standard_dirt_alpha`'s constants).
const DIRT_ALPHA_REACH: u32 = 0x6be5_1f18;

/// The opacity at which an alpha dirt shader's surface is whole (named
/// only by its hash; +0x128 of `standard_dirt_alpha`'s constants).
const DIRT_ALPHA_FULL: u32 = 0x368c_c2a5;

/// A dirt shader's rows of values (`with_dirt`): the dirt coordinates'
/// bias, how much dirt, its colour's intensity; its roughness, the
/// overlay switch, the threshold switch and an alpha one's reach; in the
/// third row's last place an alpha one's coverage gain ([`dirt_alpha_gain`]).
fn dirt_rows(material: &Material, bias: [f32; 2], factor: f32) -> MaterialValues {
    let one = |name: &str, default: f32| material.value(hash(name)).map_or(default, |v| v.value[0]);
    let reach = material.value(DIRT_ALPHA_REACH).map_or(0.0, |v| v.value[0]);
    let values = [
        [bias[0], bias[1], factor, one("dirtdiffuseintensity", 1.0)],
        [one("dirtroughness", 0.0), one("dirtblend", 0.0), one("usealphathresholddirt", 0.0), reach],
    ];
    let mut extra = MaterialValues::default();
    extra[0] = values[0].map(f32::to_bits);
    extra[1] = values[1].map(f32::to_bits);
    extra[2][3] = dirt_alpha_gain(material).to_bits();
    extra
}

/// How an alpha dirt shader's opacity grows (`standard_dirt_alpha`,
/// traced in its main program, `PS_AlphaTransmission`): its colour's
/// alpha `a` raised by the dirt (its colour intensity times how much dirt
/// shows) in the share `min(a / reach, 1)`, times this gain, one over the
/// opacity at which the surface is whole (at least 1e-4, as the program
/// takes it), up to one. 0 for a dirt shader without that value: its
/// opacity is its family's (`families/world.wgsl`'s `dirt_alpha`).
fn dirt_alpha_gain(material: &Material) -> f32 {
    material.value(DIRT_ALPHA_FULL).map_or(0.0, |v| 1.0 / v.value[0].max(1e-4))
}

/// The row of a layered dirt's coordinate scale ([`with_layered_dirt`];
/// the emissive colour's row, which a layered material has not): u and v
/// factors, 1 where stated.
pub const LAYERED_DIRT_SCALE_ROW: usize = 7;

/// A two-layer material's grime (`dirtdiffusetex`, traced in
/// `standard_2lyr`'s pixel program): as a dirt shader's dirt, by
/// `dirtintensity` where those say `dirtfactor`: the grime's alpha times
/// the vertices' alpha times the intensity is how much shows, the colour
/// moved toward the grime's by `dirtdiffuseintensity`. Not multiplied in
/// (a wall's grime map is near black: multiplied, the cream paint under it
/// came out black). Read by the mesh's second set of coordinates scaled
/// by `dirtuvscale` (`uv_transform`), as the title reads it, whichever
/// set the layers are read by.
fn with_layered_dirt(look: Look, material: &Material) -> Look {
    if look.dirt.is_none() {
        return look;
    }
    let pair = |name: &str, default: [f32; 2]| material.value(hash(name)).filter(|v| v.count >= 2).map_or(default, |v| [v.value[0], v.value[1]]);
    let factor = material.value(hash("dirtintensity")).or_else(|| material.value(hash("dirtfactor"))).map_or(1.0, |v| v.value[0]);
    let mut extra = dirt_rows(material, pair("dirtuvbias", [0.0, 0.0]), factor);
    let scale = pair("dirtuvscale", [1.0, 1.0]);
    extra[LAYERED_DIRT_SCALE_ROW] = [scale[0], scale[1], 1.0, 0.0].map(f32::to_bits);
    Look { dirt_values: Some(extra), ..look }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(size: f32, uv: f32) -> Mesh {
        let mut mesh = Mesh::plain(
            vec![[0.0, 0.0, 0.0], [size, 0.0, 0.0], [0.0, size, 0.0], [size, size, 0.0]],
            vec![[0, 1, 2], [2, 1, 3]],
        );
        mesh.uvs = vec![[0.0, 0.0], [uv, 0.0], [0.0, uv], [uv, uv]];
        mesh
    }

    #[test]
    fn a_blending_decal_reads_its_colour_opacity_after_its_blend_mode() {
        use crate::model::Value;
        let value = |parameter: u32, offset: u16, v: f32| Value { parameter, offset, count: 1, value: [v, 0.0, 0.0, 0.0] };
        let material = Material {
            values: vec![value(hash("decalblendmode"), 0xb0, 2.0), value(7, 0xb8, 0.0), value(8, 0xbc, 1.0), value(9, 0xc8, 2.5)],
            ..Material::default()
        };
        let values = Values::of(&material);
        assert_eq!((values.decal_scale, values.decal_power), (0, 2500));
        // A decal without the blend's values, and any other material.
        assert_eq!(decal_opacity(&Material::default()), [1.0, 1.0]);
        assert_eq!(Values::of(&Material::default()).more(), [1.0, 1.0, 1.0, 0.0]);
        // The normal's and the roughness's opacities, where all four are stated.
        assert_eq!(decal_targets(&material), None);
        let mut full = material.clone();
        full.values.extend([value(10, 0xc0, 0.5), value(11, 0xcc, 3.0), value(12, 0xd0, 4.0)]);
        assert_eq!(decal_targets(&full).map(|t| t.map(f32::from_bits)), Some([1.0, 3.0, 0.5, 4.0]));
    }

    #[test]
    fn a_two_layer_material_reads_its_tints_and_which_colour_each_takes() {
        use crate::model::Value;
        let value = |parameter: u32, offset: u16, v: f32| Value { parameter, offset, count: 1, value: [v, 0.0, 0.0, 0.0] };
        let material = Material {
            values: vec![value(hash("lyr0tint"), 0x10, 0.0), value(7, 0x34, 1.0), value(hash("lyr1tint"), 0x44, 1.0), value(8, 0x6c, 2.0)],
            ..Material::default()
        };
        assert_eq!(layer_tints(&material).map(|t| t.map(f32::from_bits)), Some([0.0, 1.0, 1.0, 2.0]));
        assert_eq!(layer_tints(&Material::default()), None);
    }

    #[test]
    fn a_layered_grime_takes_the_dirt_rows_and_keeps_its_layer() {
        use crate::model::Value;
        let value = |name: &str, value: [f32; 4], count: u8| Value { parameter: hash(name), offset: 0, count, value };
        let material = Material {
            values: vec![value("dirtintensity", [0.5, 0.0, 0.0, 0.0], 1), value("dirtuvscale", [4.0, 6.0, 0.0, 0.0], 2), value("dirtdiffuseintensity", [0.8, 0.0, 0.0, 0.0], 1)],
            ..Material::default()
        };
        let look = Look { layer: Some(7), dirt: Some(9), layer_scale: [2.0f32, 3.0].map(f32::to_bits), ..Look::default() };
        let out = with_layered_dirt(look, &material);
        let rows = out.dirt_values.expect("the dirt's rows").map(|r| r.map(f32::from_bits));
        assert_eq!((out.layer, out.dirt, out.layer_scale), (Some(7), Some(9), look.layer_scale));
        assert_eq!((rows[0], rows[LAYERED_DIRT_SCALE_ROW]), ([0.0, 0.0, 0.5, 0.8], [4.0, 6.0, 1.0, 0.0]));
        assert!(out.reads_second_set());
        // No grime map, no dirt; a plain dirt shader's is not laid on so.
        assert_eq!(with_layered_dirt(Look { dirt: None, ..look }, &material).dirt_values, None);
        assert!(!Look { dirt_values: Some(dirt_rows(&material, [0.0, 0.0], 1.0)), ..look }.reads_second_set());
    }

    #[test]
    fn an_alpha_dirt_shader_keeps_its_reach_and_coverage_gain() {
        use crate::model::Value;
        let value = |parameter: u32, v: f32| Value { parameter, offset: 0, count: 1, value: [v, 0.0, 0.0, 0.0] };
        let material = Material { values: vec![value(DIRT_ALPHA_REACH, 0.25), value(DIRT_ALPHA_FULL, 0.5)], ..Material::default() };
        let rows = dirt_rows(&material, [0.0, 0.0], 1.0).map(|r| r.map(f32::from_bits));
        assert_eq!((rows[1][3], rows[2][3]), (0.25, 2.0));
        // Whole at 0: the program's least divisor, 1e-4.
        let sharp = Material { values: vec![value(DIRT_ALPHA_FULL, 0.0)], ..Material::default() };
        assert_eq!(dirt_alpha_gain(&sharp), 1e4);
        // Any other dirt shader: no gain, its family's opacity.
        assert_eq!(dirt_rows(&Material::default(), [0.0, 0.0], 1.0)[2][3], 0);
    }

    #[test]
    fn the_microdetail_is_read_after_the_bumpiness_and_24_both_ways_is_none() {
        use crate::model::Value;
        let one = |parameter: u32, offset: u16, v: f32| Value { parameter, offset, count: 1, value: [v, 0.0, 0.0, 0.0] };
        let four = |offset: u16, value: [f32; 4]| Value { parameter: 1, offset, count: 4, value };
        let with = |scale: f32| Material {
            values: vec![
                one(hash("bumpiness"), 0x6c, 1.0),
                four(0xb0, [0.0, 0.7, scale, 8.0]),
                one(2, 0xc0, -1.0),
                one(3, 0xc4, 5.0),
                one(4, 0xcc, 90.0),
                four(0xf0, [f32::from_bits(0b1101), f32::from_bits(0), f32::from_bits(2), 0.0]),
            ],
            ..Material::default()
        };
        let rows = detail_values(&with(4.0)).map(|r| r.map(|v| v.map(f32::from_bits)));
        let rows = rows.expect("the detail's values");
        assert_eq!((rows[0], rows[1][..2].to_vec()), ([0.7, 4.0, 8.0, -1.0], vec![5.0, 90.0]));
        assert_eq!(rows[2][1].to_bits(), 0b1101);
        // The scale both ways 24 is no detail; nor is a material without it.
        let mut none = with(24.0);
        none.values[1].value[3] = 24.0;
        assert_eq!((detail_values(&none), detail_values(&Material::default())), (None, None));
    }

    #[test]
    fn a_standard_surface_is_found_by_its_places_in_either_layout() {
        use crate::model::Value;
        let one = |offset: u16, v: f32| Value { parameter: u32::from(offset), offset, count: 1, value: [v, 0.0, 0.0, 0.0] };
        let three = |offset: u16| Value { parameter: 3, offset, count: 3, value: [0.2, 0.4, 0.6, 0.0] };
        let alpha = |offset: u16| Value { parameter: hash("hardalphablend"), offset, count: 1, value: [0.0; 4] };
        // standard: the mask and the hardening just before the colour.
        let standard = Material { values: vec![alpha(0x74), one(0x84, 0.3), one(0x98, 0.5), one(0x9c, 0.25), three(0xa0)], ..Material::default() };
        // standard_emissive_layer: a gap before the colour (its alignment).
        let emissive = Material { values: vec![alpha(0xb4), one(0xc0, 0.3), one(0xd4, 0.5), one(0xd8, 0.25), three(0xe0)], ..Material::default() };
        for material in [standard, emissive] {
            let rows = standard_surface(&material).map(|r| r.map(|v| v.map(f32::from_bits)));
            assert_eq!(rows, Some([[0.2, 0.4, 0.6, 0.5], [0.25, 0.3, 0.0, 0.0]]));
        }
        assert_eq!(standard_surface(&Material::default()), None);
    }

    #[test]
    fn a_four_layer_material_reads_its_layers_values_by_its_layout() {
        let mut second = vec![0u8; 0x1b0];
        let put = |block: &mut Vec<u8>, at: usize, v: [f32; 4]| {
            for (k, f) in v.iter().enumerate() {
                block[at + 4 * k..at + 4 * k + 4].copy_from_slice(&f.to_le_bytes());
            }
        };
        put(&mut second, 0x00, [2.0, 3.0, 0.5, 0.0]);
        put(&mut second, 0x20, [1.0, 2.0, 1.0, 1.0]);
        put(&mut second, 0xf0, [1.0, 1.0, 1.0, 1.0]);
        put(&mut second, 0x110, [0.6, 0.6, 0.7, 0.8]);
        put(&mut second, 0xd0, [9.0; 4]);
        // The tints and the overlay: from 0x130 in the displacing shaders.
        put(&mut second, 0x140, [0.5, 0.5, 0.5, 0.5]);
        put(&mut second, 0x190, [1.0, 0.0, 0.0, 0.0]);
        let uber = Uber { textures: [None; UBER_TEXTURES], values: Uber::values_of("standard_uber_4lyr_dpm_dm_hbb", &second) };
        let [a, _, set, _, contrast, _, softness, ..] = uber.floats();
        assert_eq!((a, set, contrast, softness), ([2.0, 3.0, 0.5, 0.0], [1.0, 2.0, 1.0, 1.0], [1.0; 4], [0.6, 0.6, 0.7, 0.8]));
        let floats = uber.floats();
        assert_eq!((floats[8], floats[13][0]), ([0.5; 4], 1.0));
        // The parallax's depth and bias in the parallax shaders alone.
        assert_eq!(floats[14], [0.0; 4]);
        let parallax = Uber::values_of("standard_uber_4lyr_pxm_hbb", &second).map(|v| v.map(f32::from_bits));
        assert_eq!(parallax[15], [9.0; 4]);
        // The deforming shaders without displacement keep them 0x20 lower.
        let deforming = Uber { textures: [None; UBER_TEXTURES], values: Uber::values_of("standard_uber_4lyr_dfm_dm_hbb", &second) };
        assert_eq!(deforming.floats()[4], [9.0; 4]);
    }

    #[test]
    fn a_shader_named_by_no_program_is_found_with_words_added() {
        let families = ShaderFamilies::of_names(vec!["standard".to_owned(), "standard_vehicle".to_owned()]);
        assert_eq!(families.get(hash("standard_decal_blend_ground")), Some(Family::Decal));
        assert_eq!(families.get(hash("standard_vehicle_glass")), Some(Family::Glass));
        assert_eq!(families.get(hash("standard")), Some(Family::Plain));
        assert_eq!(families.get(hash("no_such_shader")), None);
        // Asked again, the search is not run again.
        assert_eq!(families.get(hash("standard_decal_blend_ground")), Some(Family::Decal));
    }

    #[test]
    fn the_lowest_prop_keeps_its_palette_and_values_without_coordinates() {
        let prop = Look { family: Family::Prop, palette: Some(5), prop: Some([0; 4]), surface: Some([[0; 4]; 2]), colour: Some(6), ..Look::default() };
        let bare = prop.untextured();
        assert_eq!((bare.palette, bare.prop.is_some(), bare.surface.is_some(), bare.colour), (Some(5), true, true, None));
        // Any other family loses every texture.
        let plain = Look { family: Family::Plain, ..prop };
        assert_eq!((plain.untextured().palette, plain.untextured().prop), (None, None));
    }

    #[test]
    fn shader_names_choose_a_family() {
        assert_eq!(Family::of_shader("standard_vehicle_2lyr_tyre_inst"), Some(Family::Rubber));
        assert_eq!(Family::of_shader("prop_batch_slod_regiontint"), Some(Family::Prop));
        assert_eq!(Family::of_shader("prop_batch_lod"), Some(Family::Plain));
        assert_eq!(Family::of_shader("standard_vehicle_emissive_layer"), Some(Family::Lamp));
        assert_eq!(Family::of_shader("standard_vehicle_2lyr_decal"), Some(Family::Decal));
        assert_eq!(Family::of_shader("standard_vehicle_2lyr_wheel_inst"), Some(Family::Chrome));
        assert_eq!(Family::of_shader("ped_standard_skin"), Some(Family::Skin));
        assert_eq!(Family::of_shader("ped_standard_head"), Some(Family::Skin));
        assert_eq!(Family::of_shader("ped_standard_eye"), Some(Family::Eye));
        assert_eq!(Family::of_shader("ped_standard_muv"), Some(Family::Cloth));
        assert_eq!(Family::of_shader("ped_standard"), Some(Family::Cloth));
        assert_eq!(Family::of_shader("weapon"), Some(Family::Gun));
        assert_eq!(Family::of_shader("standard_hair_accessory"), Some(Family::Plain));
        assert_eq!(Family::of_shader("standard_2lyr"), Some(Family::Plain));
        assert_eq!(Family::of_shader("trees_standard_wind"), Some(Family::Foliage));
        assert_eq!(Family::of_shader("trunk_wind"), Some(Family::Plain));
        assert_eq!(Family::of_shader("terrain_lod_grass_wetness"), None);
        assert_eq!(Family::of_shader("grass_batch_wind"), Some(Family::Foliage));
        assert_eq!(Family::of_shader("standard_dirt_alpha"), Some(Family::Decal));
        assert_eq!(Family::of_shader("signs_emissive"), Some(Family::Lamp));
        assert_eq!(Family::of_shader("water_micro_geom"), Some(Family::Water));
        assert_eq!(Family::of_shader("water_fountain"), Some(Family::Water));
        assert_eq!(Family::of_shader("vehicle_water_stencil"), None);
        assert_eq!(Family::of_shader("standard_fabric_secmo"), Some(Family::Cloth));
        assert_eq!(Family::of_shader("standard_clearcoat"), Some(Family::Coat));
        let names = ["standard".to_owned()];
        assert!(variants(names.iter()).any(|n| n == "standard_decal"));
        let vehicle = ["standard_vehicle".to_owned()];
        assert!(variants(vehicle.iter()).any(|n| n == "standard_vehicle_glass"));
        assert!(Family::Glass.blended() && !Family::Paint.blended());
    }

    #[test]
    fn parameters_are_known_by_the_hash_of_their_names() {
        assert_eq!(Role::of(hash("diffusetex")), Role::Colour);
        assert_eq!(Role::of(hash("lyr1diffusetex")), Role::Layer(1));
        assert_eq!(Role::of(hash("dirtdiffusetex")), Role::Dirt);
        assert_eq!(Role::of(hash("bumptex")), Role::Other);
    }

    #[test]
    fn density_is_texels_a_metre_and_the_first_set_is_read() {
        // Ten metres read once by a texture 1024 wide: about 102 texels
        // a metre; read 100 times, 10240.
        let once = quad(10.0, 1.0);
        assert!((density(&once, &once.uvs, 1024).unwrap() - 102.4).abs() < 0.5);
        let mut tiled = quad(10.0, 100.0);
        assert!((density(&tiled, &tiled.uvs, 1024).unwrap() - 10240.0).abs() < 50.0);
        tiled.uvs2 = once.uvs.clone();
        assert_eq!(set_for(&tiled), 0);
        tiled.uvs.clear();
        assert_eq!(set_for(&tiled), 1);
        assert_eq!(density(&Mesh::default(), &[], 64), None);
        // A layer's scale: u times the first, v about its far edge.
        assert_eq!(uv_transform([0.5, 0.75], [2.0f32, 4.0].map(f32::to_bits)), [1.0, 0.0]);
        assert_eq!(uv_transform([0.5, 0.75], [0, 0]), [0.5, 0.75]);
        // Palettes: their width says their rows and row length.
        assert_eq!(palette_shape(37), (4, 8));
        assert_eq!(palette_shape(2051), (64, 32));
        assert_eq!(palette_shape(256), (1, 256));
    }
}

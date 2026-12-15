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
pub mod lettering;
pub mod paint;
mod uber;

pub use uber::{UBER_TEXTURES, Uber};

use std::path::Path;

use crate::mesh::Mesh;
use crate::model::{Material, TextureRef};
use crate::schema::hash;
use crate::sources::TitleDefault;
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
const PARAMETERS: [&str; 29] = [
    "diffusetex", "diffusetex2", "bumptex", "speculartex", "speculartex2", "emissivetex", "dirtdiffusetex",
    "tintpalettetex", "lyr0diffusetex", "lyr1diffusetex", "lyr2diffusetex", "lyr3diffusetex", "lyr0normaltex",
    "lyr1normaltex", "lyr2normaltex", "lyr3normaltex", "lyr2controltex", "lyr3controltex", "dirtnoisetex",
    "lyr0materialatex", "lyr0materialbtex", "lyr1materialatex", "lyr1materialbtex", "materialbtexture", "heighttexture",
    "tinttexture", "tintbumptexture", "bumptexture", "speculartexture",
];

/// Whether `material` names a texture by a parameter `wanted` takes and
/// none of those is in any of the files (what the title binds its
/// defaults for, `sources::TitleDefault`).
fn found_nowhere(material: &Material, library: &Library, own: Option<&Path>, wanted: impl Fn(u32) -> bool) -> bool {
    let mut named = material.textures.iter().filter(|t| wanted(t.parameter)).peekable();
    named.peek().is_some() && named.all(|t| library.key(t, own).is_none())
}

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
    let (flora, terrain_second) = flora::with_terrain_layers(flora, |name| by_name(material, library, own, &[name]));
    // The surface terms and the microdetail are found by their places in
    // `standard`'s layout (traced there; `prop_batch` shares it): another
    // shader with a like layout (a character's, an animal's) would give
    // them values that mean something else.
    let standard_like = families.name(material.shader).is_some_and(|name| (name.starts_with("standard") || name.starts_with("prop_batch")) && !name.contains("vehicle"));
    let room = families.name(material.shader).and_then(|name| room::Room::of(name, material, |p| by_parameter(material, library, own, p)));
    let lobe = families.name(material.shader).and_then(|name| lobe::Lobe::of(name, material, |p| by_parameter(material, library, own, p)));
    let lettering = families.name(material.shader).and_then(|name| lettering::Lettering::of(name, material, |p| by_parameter(material, library, own, p)));
    let unlit = families.name(material.shader).and_then(|name| unlit_glow(name, material));
    let structure = families.name(material.shader).filter(|name| *name == "structure_lod_wetness").map(|_| structure_surface(material));
    let ground = families.name(material.shader).filter(|name| name.ends_with("_ground") && !name.contains("decal")).map(|_| ground_wetness(material));
    Look {
        // The far terrain's and structures' maps have names of their own
        // (`bumptexture`, `speculartexture`; `terrain_lod*`,
        // `structure_lod*`).
        normal: by_name(material, library, own, &["bumptex", "lyr0normaltex", "bumptexture"]),
        // The two-layer shaders' metal and roughness map is their first
        // layer's `materiala` (red the metalness, green the roughness).
        // One named but in none of the files takes the title's default.
        specular: by_name(material, library, own, &["speculartex", "lyr0materialatex", "speculartexture"])
            .or_else(|| found_nowhere(material, library, own, |p| p == hash("speculartex")).then(|| TitleDefault::Specular.key())),
        uber: families.name(material.shader).and_then(|name| Uber::of(name, material, library, own)),
        // A cut-out shader, or a material drawn in the alpha-tested bucket
        // (a `standard` material can be, a grille).
        cutout: families.name(material.shader).is_some_and(|name| name.contains("cutout")) || material.bucket == crate::model::CUTOUT_BUCKET,
        parallax: families.name(material.shader).filter(|name| name.contains("pxm") && !name.contains("uber")).and_then(|_| {
            let get = |name: &str| material.value(hash(name)).map(|v| v.value[0]);
            Some([get("heightscale")?, get("heightbias").unwrap_or(0.0)].map(f32::to_bits))
        }),
        emissive: by_name(material, library, own, &["emissivetex"]),
        // The far terrain's mask (grass, blades, wetness) and the far
        // structures' (their tint's mask in its blue) where their programs
        // read it (`flora::Program::Terrain` and its two layers,
        // `structure_surface`).
        packed: by_name(material, library, own, &["speculartex2"])
            .or_else(|| (flora.is_some_and(|f| f.is_terrain()) || structure.is_some()).then(|| by_name(material, library, own, &["materialbtexture"])).flatten()),
        detail: after(material, library, own, "speculartex2"),
        palette: by_name(material, library, own, &["tintpalettetex"]),
        values: Values::of(material),
        family: families.get(material.shader).unwrap_or_default(),
        prop: lowest.map(|(row, _)| row),
        // The lowest level has no colour map: no stand-in (the first sRGB
        // texture would be its palette, read at its first texel).
        colour: look.colour.filter(|_| lowest.is_none()),
        surface: lowest.map(|(_, surface)| surface).or(structure).or(look.surface.filter(|_| standard_like)),
        microdetail: look.microdetail.filter(|_| standard_like),
        flora,
        terrain_second,
        emissive_colour: unlit.or(look.emissive_colour),
        glow_alone: unlit.is_some(),
        ground_wetness: ground,
        sheen: sheen_terms(material),
        // A cable's mesh program reads its radius and sway weight from
        // the second set of coordinates, the two-layer terrain its
        // second maps.
        layer_set: if flora.is_some_and(|f| f.second_set()) { 1 } else { look.layer_set },
        cubes: room.map_or(look.cubes, |r| r.cubes),
        room,
        lobe,
        lettering,
        vehicle_maps: families.name(material.shader).filter(|name| name.starts_with("standard_vehicle")).map_or([None; 4], |name| vehicle::maps_of(name, |p| by_parameter(material, library, own, p))),
        ..look
    }
}

/// The texture of `material` whose parameter's name hashes to
/// `parameter`, if it is found: its key.
fn by_parameter(material: &Material, library: &Library, own: Option<&Path>, parameter: u32) -> Option<u64> {
    material.textures.iter().filter(|t| t.parameter == parameter).find_map(|t| library.key(t, own))
}

/// Rows of four values a part's material uniform holds (`Uber::values`,
/// `Look::dirt_values`, ...), as f32 bits.
pub const MATERIAL_ROWS: usize = 22;

/// A part's material values (`MATERIAL_ROWS` rows of four), as f32 bits.
pub type MaterialValues = [[u32; 4]; MATERIAL_ROWS];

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

/// The hash of the name of `standard`'s grazing roughening (its roughness
/// times one and this times (1 - n.v)^10, traced in its deferred program):
/// a value whose name is not known and whose place is not the same from
/// one shader laid out like `standard` to another, so it is found by its
/// hash alone.
const GRAZING_ROUGHENING: u32 = 0x8f29_6ec1;

/// `standard_emissive`'s glow (drawn forward, traced in its `PS_Textured`:
/// the evaluator's standard-variants note 5): unlit, its colour map times
/// the second colour stream times `intensity` and `opacity` (150 and 300
/// on the materials sampled; its layout has no `emissivemultiplier`), in
/// the scene's emissive unit with no factor of its own. As the glow
/// colour's f32 bits; none for another shader or without an `intensity`.
/// Not drawn: its hours (on and off, their fades, `nightonly`: 0 on the
/// materials sampled, always on), its alpha and its blend (undetermined).
fn unlit_glow(shader: &str, material: &Material) -> Option<[u32; 3]> {
    if shader != "standard_emissive" {
        return None;
    }
    let intensity = material.value(hash("intensity"))?.value[0];
    let opacity = material.value(hash("opacity")).map_or(1.0, |v| v.value[0]);
    Some([intensity * opacity; 3].map(f32::to_bits))
}

/// A two-sided material's back (`standard_doublesided*`, traced in its
/// pixel program: the evaluator's standard-variants note 3.2): on a back
/// face the colour is mixed toward `backsidecolor` (as stored, not
/// decoded from sRGB) by `backsidecolorintensity`, before the palette's
/// tint. As f32 bits, the colour then the intensity; none where the
/// material states no colour or no intensity above 0.
fn back_colour(material: &Material) -> Option<[u32; 4]> {
    let colour = material.value(hash("backsidecolor")).filter(|v| v.count >= 3)?;
    let intensity = material.value(hash("backsidecolorintensity"))?.value[0];
    (intensity > 0.0).then(|| [colour.value[0], colour.value[1], colour.value[2], intensity].map(f32::to_bits))
}

/// The title's frame-wide weight of the normal-variance antialiasing in
/// the far terrain's and structures' programs: one and a half (one plus
/// the ground table's 0.5, the same in every captured frame).
const FAR_ANTIALIASING: f32 = 1.5;

/// A ground shader's switch: its vertex colour's green is a puddle mask
/// where this value, read as an integer, is [`PUDDLE_MASK_ON`] (its name
/// not known; traced in `standard_ground`'s pixel program: the
/// evaluator's standard-variants note 2.2).
const PUDDLE_MASK_SWITCH: u32 = 0xc68d_c426;
const PUDDLE_MASK_ON: u32 = 4785;
/// A ground shader's scale on its baked wetness (its name not known).
const BAKED_WETNESS_SCALE: u32 = 0x5ce9_b178;

/// A standard-family material's sheen scale on its height and its bias
/// (their names not known; read by `standard`, `standard_secmo`, the
/// two-sided and cut-out kin, `standard_ground` and the batched props'
/// G-buffer programs: the evaluator's standard-variants note 7).
const SHEEN_SCALE: u32 = 0xbcdf_e0e9;
const SHEEN_BIAS: u32 = 0x58a8_634f;

/// A standard-family material's sheen term, `[scale, bias]` as f32 bits
/// (traced in its G-buffer programs: the term is the bias plus the scale
/// times how far the packed map's blue, the height, stands from 126/255,
/// written to the fourth target's red, which the weathering reads back as
/// the surface's height). None where it states neither.
fn sheen_terms(material: &Material) -> Option<[u32; 2]> {
    let (scale, bias) = (material.value(SHEEN_SCALE), material.value(SHEEN_BIAS));
    if scale.is_none() && bias.is_none() {
        return None;
    }
    Some([scale, bias].map(|v| v.map_or(0.0, |v| v.value[0]).to_bits()))
}

/// A ground shader's wetness values (`*_ground` but decals; traced in
/// `standard_ground`'s pixel program, the evaluator's standard-variants
/// note 2.2; its variants taken to share the block): the terrain's full
/// wetness number (rain damp, rain puddles, baked pools) driven by the
/// vertex colour's green, with a switch that makes that green a puddle
/// mask (an integer compare) and a scale on the baked wetness. Laid out
/// as `[mask switch, baked scale, 0, 1]`, as f32 bits; the 1 marks a
/// ground (`families/wet.wgsl`).
fn ground_wetness(material: &Material) -> [u32; 4] {
    let mask = material.value(PUDDLE_MASK_SWITCH).is_some_and(|v| v.value[0].to_bits() == PUDDLE_MASK_ON);
    let baked = material.value(BAKED_WETNESS_SCALE).map_or(0.0, |v| v.value[0]);
    [f32::from(u8::from(mask)), baked, 0.0, 1.0].map(f32::to_bits)
}

/// A far structure's surface (`structure_lod_wetness`, traced in its
/// pixel program: the evaluator's terrain note 2.3), in the layout of
/// [`standard_surface`]: `standard`'s tint, but masked by its mask map's
/// (`materialbtexture`, bound as the packed map) blue where `standard`
/// takes one less the packed map's alpha (the second row's fourth 1). Its
/// values' names are not known; they are read at their offsets (a file's
/// value offsets are the program's): the mask's strength +16, the
/// hardening +20, the tint colour +32 (sRGB), the grazing roughening +44.
/// Where one is not stated: the mask 0 (the palette whole), no hardening,
/// white, and the -0.3 measured on every captured draw.
fn structure_surface(material: &Material) -> [[u32; 4]; 2] {
    let at = |offset: u16, default: f32| material.values.iter().find(|v| v.offset == offset && v.count == 1).map_or(default, |v| v.value[0]);
    let colour = material.values.iter().find(|v| v.offset == 32 && v.count >= 3).map_or([1.0; 3], |v| [v.value[0], v.value[1], v.value[2]]);
    [[colour[0], colour[1], colour[2], at(16, 0.0)], [at(20, 0.0), FAR_ANTIALIASING, at(44, -0.3), 1.0]].map(|row| row.map(f32::to_bits))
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
    /// Strands grown here (`assembled/hair.rs`), a ribbon each: drawn
    /// through the hair's visibility buffer, shaded once a pixel, not a
    /// fragment.
    pub grown: bool,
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
    /// A two-layer material's second layer's material map
    /// (`lyr1materialatex`: metalness red, roughness green, as the
    /// specular map's); the first layer's is the specular map.
    pub layer_material: Option<u64>,
    /// A two-layer material's second layer's normal map (`lyr1normaltex`),
    /// read at the layer's coordinates in the frame of their set and
    /// mixed with the first layer's by the layer's share (traced in
    /// `standard_2lyr`'s programs; `families/world.wgsl`'s
    /// `layer_normal`).
    pub layer_normal: Option<u64>,
    /// A two-layer material's bumpiness per layer (`lyr0bumpiness`,
    /// `lyr1bumpiness`, 1 where not stated), as f32 bits: how far each
    /// layer's normal map bends the normal (0 leaves the mesh's).
    pub layer_bumpiness: Option<[u32; 2]>,
    /// A two-layer material whose second layer's weight is its share
    /// alone, not its share times its colour's alpha
    /// ([`SHARE_ALONE_SWITCH`] not 0; it is 0 in every one measured).
    pub layer_share_alone: bool,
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
    /// Lettering cut from a distance field (`lettering.rs`; its atlas in
    /// [`LETTERING_SLOT`]).
    pub lettering: Option<lettering::Lettering>,
    /// The maps a vehicle's two-layer program reads beside its first
    /// layer's (`vehicle::maps_of`; in [`VEHICLE_MAP_SLOTS`]).
    pub vehicle_maps: [Option<u64>; 4],
    /// A vehicle part's slot map among its paint records, plus one (0:
    /// not a vehicle's; `paint::PaintUse`).
    pub vehicle_paint: u8,
    /// The two-layer far terrain's second maps (`flora::with_terrain_layers`;
    /// in [`TERRAIN_SECOND_SLOTS`]).
    pub terrain_second: Option<[u64; 4]>,
    /// A two-sided material's back colour and how far a back face is
    /// mixed toward it (`back_colour`), as f32 bits.
    pub back_colour: Option<[u32; 4]>,
    /// A ground shader's wetness values (`ground_wetness`), as f32 bits:
    /// whether its vertex colour's green is a puddle mask, the baked
    /// wetness's scale, 0, and 1 (a ground).
    pub ground_wetness: Option<[u32; 4]>,
    /// A standard-family material's sheen term (`sheen_terms`), as f32
    /// bits: its scale on the packed map's height and its bias. The
    /// weathering reads it back as the surface's height
    /// (`families/wet.wgsl`'s `weathering_height`).
    pub sheen: Option<[u32; 2]>,
    /// An unlit glow (`unlit_glow`): its colour map is what it gives off
    /// (times the second colour stream and `emissive_colour`), not a
    /// surface the scene lights.
    pub glow_alone: bool,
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

/// The four-layer slot a lettering's font atlas takes (the second
/// layer's normal map, read as it is: a decal has no layers, and the
/// first layer's normal slot is a road marking's retroreflection mask's).
pub const LETTERING_SLOT: usize = 9 + 5;

/// The four-layer slots a vehicle's maps take (`Look::vehicle_maps`:
/// wear layer A's mask, wear layer B's mask or a tyre's dirt map, the
/// dirt map, the grime map; linear): the third and fourth layers' normal
/// maps', the fourth and first layers' material maps' (a vehicle's part
/// has no four layers, and its program reads no two-layer masks, which
/// take slot 17 on other parts; the special looks' and the lettering's
/// slots, 13 and 14, are left to them).
pub const VEHICLE_MAP_SLOTS: [usize; 4] = [9 + 6, 9 + 7, 9 + 11, 9 + 8];

/// The four-layer slots the two-layer far terrain's second maps take
/// (`Look::terrain_second`: colour, bump, specular, mask): the first
/// layer's colour (read as sRGB), normal and surface maps and the mask (a
/// terrain has no four layers, no room, special look or two-layer masks).
pub const TERRAIN_SECOND_SLOTS: [usize; 4] = [9, 9 + 4, 9 + 8, 9 + 12];

/// The four-layer slots a two-layer material's masks take ([`LayerMasks`]:
/// the first two surface maps' and the mask's).
pub const LAYER_MASK_SLOTS: [usize; 3] = [9 + 8, 9 + 9, 9 + 12];

/// The slot a two-layer material keeps its second layer's material map
/// in (`Look::layer_material`), one of the four layers' surface maps'.
pub const LAYER_MATERIAL_SLOT: usize = 9 + 10;

/// The slot a two-layer material keeps its second layer's normal map in
/// (`Look::layer_normal`): the third layer's normal map's, which only a
/// vehicle's wear mask takes otherwise (a vehicle's part has no two
/// layers; its mask is kept where both are named).
pub const LAYER_NORMAL_SLOT: usize = 9 + 6;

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
        if self.uber.is_none() {
            for (slot, texture) in VEHICLE_MAP_SLOTS.into_iter().zip(self.vehicle_maps) {
                uber[slot - 9] = uber[slot - 9].or(texture);
            }
        }
        if let (None, Some(lobe)) = (self.uber, self.lobe) {
            uber[LOBE_TEXTURE_SLOT - 9] = lobe.texture;
        }
        if let (None, Some(lettering)) = (self.uber, self.lettering) {
            uber[LETTERING_SLOT - 9] = Some(lettering.atlas);
        }
        if let (None, Some(texture)) = (self.uber, self.layer_material) {
            uber[LAYER_MATERIAL_SLOT - 9] = Some(texture);
        }
        if let (None, Some(texture)) = (self.uber, self.layer_normal) {
            uber[LAYER_NORMAL_SLOT - 9] = uber[LAYER_NORMAL_SLOT - 9].or(Some(texture));
        }
        if let (None, Some(maps)) = (self.uber, self.terrain_second) {
            for (slot, texture) in TERRAIN_SECOND_SLOTS.into_iter().zip(maps) {
                uber[slot - 9] = Some(texture);
            }
        }
        let plain = [self.colour, self.layer, self.dirt, self.normal, self.specular, self.emissive, self.packed, self.detail, self.palette];
        std::array::from_fn(|k| if k < plain.len() { plain[k] } else { uber[k - plain.len()] })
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
    (Family::Decal, &["decal", "licenseplate", "advert", "distance_map"], &[], &[]),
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
    // A placeholder named as the colour is not one (`scene::is_placeholder`).
    let colour_in = |role: Role| in_role(material, library, own, role).filter(|&(key, _)| !crate::scene::is_placeholder(key, library.info(key)));
    // A colour named but in none of the files is the title's white (not a
    // placeholder: that one is found, and drawn as before).
    let unfound = || found_nowhere(material, library, own, |p| Role::of(p) == Role::Colour).then(|| (TitleDefault::White.key(), 1));
    let named = colour_in(Role::Colour).or_else(|| colour_in(Role::Layer(0))).or_else(unfound);
    // A terrain's tile colour (chosen by the caller) stays.
    let (id, _) = match named {
        Some(found) if !crate::scene::covers_its_tile(mesh) => found,
        _ => {
            return with_uber_sets(finish(Look { colour, colour_set: set_for(mesh), ..Look::default() }, material, library, own), mesh);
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
        layer_material: by_name(material, library, own, &["lyr1materialatex"]).filter(|_| layer.is_some()),
        layer_normal: by_name(material, library, own, &["lyr1normaltex"]).filter(|_| layer.is_some()),
        layer_bumpiness: layer.map(|_| layer_bumpiness(material)),
        layer_share_alone: material.value(SHARE_ALONE_SWITCH).is_some_and(|v| v.value[0] != 0.0),
        surface: standard_surface(material).filter(|_| layer.is_none()),
        back_colour: back_colour(material),
        emissive_colour: material.value(hash("emissivecolormultiplier")).filter(|v| v.count >= 3).map(|v| [v.value[0], v.value[1], v.value[2]].map(f32::to_bits)),
        dirt: in_role(material, library, own, Role::Dirt).map(|(id, _)| id),
        ..Look::default()
    };
    let look = with_dirt(finish(plain, material, library, own), material, mesh, library, own);
    let look = with_uber_sets(look, mesh);
    Look { height_blend: height_blend(material, library, own), ..look }
}

/// A four-layer material's second coordinate set is the mesh's second
/// (`uber_layer_uv` reads a layer by the first set or the second, each by
/// its own transform, as the title's programs do); it states no
/// `lyr1uvset`, so the second set had stayed the first, and a layer meant
/// to tile 16 times along a road's median by the second set was stretched
/// over it by the first (the evaluator's check of `uber_4lyr_pxm_hbb`).
/// Both of [`look`]'s ends take it: no four-layer ground names a
/// `diffusetex` or `lyr0diffusetex`, so it leaves by the first, and there
/// its layers on the second set had still been drawn by the first set
/// through the second's transform, 8 to 30 times too coarse and, where
/// the sets differ, turned or mirrored (the evaluator's feed 46: 70 of the
/// 117 four-layer parts about the comparison street).
fn with_uber_sets(look: Look, mesh: &Mesh) -> Look {
    if look.uber.is_none() || mesh.uvs2.is_empty() {
        return look;
    }
    Look { layer_set: 1, layer_scale: [1.0f32.to_bits(); 2], ..look }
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
/// The value (named by its hash; its name is not known) that switches a
/// two-layer material's second layer's weight from its share times its
/// colour's alpha (0) to its share alone (traced in `standard_2lyr`'s and
/// `standard_2lyr_interior`'s programs; the evaluator's retro-decal note
/// 2.2, at 0x120).
const SHARE_ALONE_SWITCH: u32 = 0xd6de_9e14;

/// A two-layer material's bumpiness per layer, as f32 bits
/// (`Look::layer_bumpiness`; read in the retroreflecting two-layer
/// decal's values at 0x0c and 0x40, the evaluator's retro-decal note);
/// the first layer's is `bumpiness` where only that is stated.
fn layer_bumpiness(material: &Material) -> [u32; 2] {
    let get = |name: &str| material.value(hash(name)).map(|v| v.value[0]);
    let first = get("lyr0bumpiness").or_else(|| get("bumpiness"));
    [first.unwrap_or(1.0), get("lyr1bumpiness").unwrap_or(1.0)].map(f32::to_bits)
}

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

/// A dirt shader's rows of values (`with_dirt`): the dirt coordinates'
/// bias, how much dirt, its colour's intensity; its roughness, the
/// overlay switch and the threshold switch.
fn dirt_rows(material: &Material, bias: [f32; 2], factor: f32) -> MaterialValues {
    let one = |name: &str, default: f32| material.value(hash(name)).map_or(default, |v| v.value[0]);
    let values = [
        [bias[0], bias[1], factor, one("dirtdiffuseintensity", 1.0)],
        [one("dirtroughness", 0.0), one("dirtblend", 0.0), one("usealphathresholddirt", 0.0), 0.0],
    ];
    let mut extra = MaterialValues::default();
    extra[0] = values[0].map(f32::to_bits);
    extra[1] = values[1].map(f32::to_bits);
    extra
}

/// The row of a layered dirt's coordinate scale against its second
/// layer's ([`with_layered_dirt`]; the emissive colour's row, which a
/// layered material has not).
pub const LAYERED_DIRT_SCALE_ROW: usize = 7;

/// A two-layer material's grime (`dirtdiffusetex`, traced in
/// `standard_2lyr`'s pixel program): as a dirt shader's dirt, by
/// `dirtintensity` where those say `dirtfactor`: the grime's alpha times
/// the vertices' alpha times the intensity is how much shows, the colour
/// moved toward the grime's by `dirtdiffuseintensity`. Not multiplied in
/// (a wall's grime map is near black: multiplied, the cream paint under it
/// came out black). Read by the second layer's coordinates, rescaled from
/// the layer's scale to `dirtuvscale` (the title reads the second set; a
/// layer read by the first leaves the grime on the first).
fn with_layered_dirt(look: Look, material: &Material) -> Look {
    if look.dirt.is_none() {
        return look;
    }
    let pair = |name: &str, default: [f32; 2]| material.value(hash(name)).filter(|v| v.count >= 2).map_or(default, |v| [v.value[0], v.value[1]]);
    let factor = material.value(hash("dirtintensity")).or_else(|| material.value(hash("dirtfactor"))).map_or(1.0, |v| v.value[0]);
    let mut extra = dirt_rows(material, pair("dirtuvbias", [0.0, 0.0]), factor);
    let scale = pair("dirtuvscale", [1.0, 1.0]);
    let layer = look.layer_scale.map(f32::from_bits).map(|s| if s == 0.0 { 1.0 } else { s });
    extra[LAYERED_DIRT_SCALE_ROW] = [scale[0] / layer[0], scale[1] / layer[1], 1.0, 0.0].map(f32::to_bits);
    Look { dirt_values: Some(extra), ..look }
}

#[cfg(test)]
mod tests;

//! The plant, cable, emissive-layer and glass families (`Look::flora`):
//! which of their programs a material's shader runs, and the values
//! those programs take from the material, as read from the title's own
//! programs (their native code, traced by hand). The window draws them
//! in `gpu/families/flora.wgsl`.
//!
//! A material's values are found by the hash of their names
//! ([`Material::value`]); where a name is not known its hash is used,
//! named here by what the programs do with the value. The values go to
//! the GPU as f32 bits in rows of four ([`FloraValues`]), in the layout
//! each [`Program`] documents.

use crate::model::Material;
use crate::schema::hash;

/// Rows of four values a family's program takes (the first of a part's
/// material values, where a four-layer material's go: the two are never
/// on one part).
pub const FLORA_ROWS: usize = 7;

/// A family program's values as the part's material values (f32 bits;
/// the rows after [`FLORA_ROWS`] are 0).
pub type FloraValues = super::MaterialValues;

/// The program a plant, cable, emissive or glass material is drawn with.
/// The numbers are what the GPU is told (bits 25 to 28 of a part's flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Program {
    /// Leaves (`trees*`; traced in `PS_PropFoliageDeferredTo_GBuffer` and
    /// the leaves' mesh programs). Rows: 0 the alpha test against the
    /// edge-on view (the threshold's base, the power of the facing, the
    /// threshold's cap) and the alpha's scale for the dither; 1 the
    /// roughness's rise at grazing angles, the tint's weight scale and its
    /// luminance scale (the albedo goes toward the instance's tint colour
    /// times the colour's luminance times the latter, by the specular
    /// map's alpha times the second colour stream's alpha times the
    /// instance's share times the former); 2 the wind's flutter: the wind
    /// speeds it rises between (min, max) and its noise's two speeds; 3
    /// the phase per unit of the colour stream's blue; 4 the flutter's
    /// amplitudes along the tangent (calm, windy) and the bitangent
    /// (calm, windy); 5 along the normal (calm, windy), which in the
    /// shaders without wind are the micro-movement's two amplitudes.
    Leaves = 1,
    /// A tree's trunk and branches (`trunk*`): the standard surface; in
    /// the wind variants its mesh program bends it with the leaves.
    Trunk = 2,
    /// Grass (`grass_batch*`; traced in `PS_DeferredTexturedStdNC` and its
    /// mesh program). Rows: 0 the alpha's scale, the roughness's rise at
    /// grazing angles; 1 the wind speeds the sway's amplitudes go between
    /// (calm, windy) and its noise's two speeds; 2 the amplitudes (calm,
    /// windy) along the instance's third and second axes; 3 along its
    /// first, the phase per unit of the tip's weight; 4 the recolour, the
    /// sway's weight, the bend's weight and its first wind speed; 5 the
    /// bend's second wind speed, its two amplitudes and its height's
    /// softening (feed 54 2b).
    Grass = 3,
    /// A cable (`cable`; traced in `MSNC_VS_Cable` and `PS_Cable_Deferred`):
    /// a strip the mesh program widens to the cable's radius (never under
    /// half a pixel) and sways. Rows: 0 the radius's scale, the fade's
    /// scale, the wind's amount, the coordinates' scale along the cable;
    /// 1 the first colour (rgb) and the metalness; 2 the second colour
    /// (rgb, blended in by the colour stream's alpha) and the gloss.
    Cable = 4,
    /// Breakable glass (`standard_glass_breakable*`; traced in
    /// `PS_BreakableGlassNoCrack` and `PS_BreakableGlassAlphaTransmission`):
    /// what light comes through it is absorbed per channel along its
    /// thickness (longer toward grazing), and its colour texture's alpha
    /// over a divisor is how opaque it is. Rows: 0 the absorption per
    /// metre (rgb) and the least thickness (below 0: the formula's alone,
    /// and the alpha takes the colour stream's); 1 the formula's thickness,
    /// how much the path grows toward grazing (above 0: by 1 / |N·V|), the
    /// path's cap, the opacity's divisor; 2 the index of refraction.
    Glass = 6,
    /// Liquids in their vessels (`standard_alpha_liquid*`; traced in their
    /// `PS_AlphaTransmission`): glass's model with the liquid's values (the
    /// same rows; the liquid's own colour table is not drawn).
    Liquid = 7,
    /// The emissive layer over a standard surface
    /// (`standard_emissive_layer*`, `standard_emissive_animated*`; traced
    /// in `PS_DeferredTextured`). Rows: 0 the day and night multipliers,
    /// how much the albedo tints the glow, the power of the fall-off by
    /// the view; 1 the tint (rgb) and the coordinate set (1 the second);
    /// 2 the exponent per channel; 3 the coordinates' turn (cosine, sine).
    Emissive = 5,
    /// A tree's imposter (the `*_imposter` models of the instanced
    /// forests: cards the title draws over an atlas it renders at run
    /// time, their own textures 4x4 placeholders): a card turned to the
    /// eye over the viewer's own atlas of the tree, views on a
    /// hemi-octahedron, the three nearest blended. Its values are set once
    /// the atlas is made: row 0 the tree's middle in its model's space and
    /// its radius, row 1 x its leaves' tint luminance scale.
    Imposter = 8,
    /// The far terrain's ground (`terrain_lod_grass_wetness`; traced in
    /// its deferred program by the evaluator): the bump map a normal in
    /// the world's axes, the specular map's green the gloss and blue the
    /// roughness toward grazing, never metal, and the mask's grass turning
    /// the normal toward the eye from 50 m out. It reads no material
    /// value.
    Terrain = 9,
    /// The two-layer far terrain (`terrain_lod_2lyr_grass_wetness`; traced
    /// by the evaluator, terrain note 2.1): the terrain's program over
    /// four maps each mixed with a second (`TERRAIN_SECOND_PARAMETERS`,
    /// read at the second coordinates) by the second colour stream's
    /// green, texel by texel, before anything else. It reads no material
    /// value either.
    TerrainTwoLayers = 10,
}

/// What a family program draws a material with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Flora {
    pub program: Program,
    /// The vertex program sways it in the wind.
    pub wind: bool,
    pub values: FloraValues,
}

impl Flora {
    /// Whether its program makes its own holes (the leaves' and grass's
    /// alpha tests and dither, a cable's coverage) in place of the
    /// cut-outs' test.
    pub fn cuts(&self) -> bool {
        matches!(self.program, Program::Leaves | Program::Grass | Program::Cable | Program::Imposter)
    }

    /// A tree imposter's card ([`Program::Imposter`]); its values come
    /// with its atlas.
    pub fn imposter() -> Flora {
        Flora { program: Program::Imposter, wind: false, values: FloraValues::default() }
    }

    /// Whether light comes through it per channel (glass, liquids: drawn
    /// with a second blend source where the device has one).
    pub fn transmits(&self) -> bool {
        matches!(self.program, Program::Glass | Program::Liquid)
    }

    /// Whether its vertex program reads the second set of coordinates
    /// (a cable's radius and sway weight, the two-layer terrain's second
    /// maps).
    pub fn second_set(&self) -> bool {
        matches!(self.program, Program::Cable | Program::TerrainTwoLayers)
    }

    /// Whether it is the far terrain's program, of one layer or two.
    pub fn is_terrain(&self) -> bool {
        matches!(self.program, Program::Terrain | Program::TerrainTwoLayers)
    }

    /// The values as floats.
    pub fn floats(&self) -> [[f32; 4]; FLORA_ROWS] {
        std::array::from_fn(|k| self.values[k].map(f32::from_bits))
    }
}

/// The two-layer far terrain's second maps, by their parameters' names:
/// colour, bump (a normal in the world's axes), specular and mask, the
/// first layer's `diffusetex`, `bumptexture`, `speculartexture` and
/// `materialbtexture` (the evaluator's terrain note 2.1, read with the
/// texture record's words the program pairs).
pub const TERRAIN_SECOND_PARAMETERS: [&str; 4] = ["diffusetex2", "bumptexture2", "speculartexture2", "materialbtexture2"];

/// A far terrain's program and, for the two-layer one, its second maps
/// in the order of [`TERRAIN_SECOND_PARAMETERS`], found by `find` from a
/// parameter's name. Without all four the two layers cannot be mixed
/// map by map as the title mixes them, and the first layer is drawn
/// alone (the one-layer program). Other programs pass through.
pub fn with_terrain_layers(flora: Option<Flora>, find: impl Fn(&str) -> Option<u64>) -> (Option<Flora>, Option<[u64; 4]>) {
    let Some(two) = flora.filter(|f| f.program == Program::TerrainTwoLayers) else {
        return (flora, None);
    };
    let [colour, bump, specular, mask] = TERRAIN_SECOND_PARAMETERS.map(find);
    match (colour, bump, specular, mask) {
        (Some(colour), Some(bump), Some(specular), Some(mask)) => (Some(two), Some([colour, bump, specular, mask])),
        _ => (Some(Flora { program: Program::Terrain, ..two }), None),
    }
}

/// The emissive layer's values whose names are not known, by their
/// names' hashes (the same in every variant of the shader, where the
/// offsets differ).
mod emissive {
    /// The multiplier at night (below 0: the day's).
    pub const NIGHT_MULTIPLIER: u32 = 0x823d_5749;
    /// The glow's tint (three floats).
    pub const TINT: u32 = 0x7ab0_fd74;
    /// How much the albedo (colour texture times the first colour
    /// stream) tints the glow, 0 to 1.
    pub const ALBEDO_SHARE: u32 = 0xc0fe_e36d;
    /// The coordinates' turn: a cosine and a sine.
    pub const TURN: u32 = 0xaee8_3fa0;
    /// Which set of coordinates the emissive map is read by (1 the
    /// second; rounded).
    pub const UV_SET: u32 = 0x4126_ac02;
    /// The power the glow falls off by as the surface turns from the
    /// eye (0 none).
    pub const FALL_OFF: u32 = 0x7fbc_292c;
    /// The exponent of each channel (three floats).
    pub const EXPONENT: u32 = 0x5fcb_8723;
}

/// The leaves' values whose names are not known, by their names'
/// hashes (the same in the shaders with and without wind, where the
/// offsets differ by 0x10).
mod leaves {
    /// The alpha test's threshold base, the power of the facing and the
    /// cap.
    pub const THRESHOLD: u32 = 0x99e1_491e;
    pub const FACING_POWER: u32 = 0x115c_0c4d;
    pub const THRESHOLD_CAP: u32 = 0x3d55_82bc;
    /// How much the roughness rises toward grazing angles (also grass's).
    pub const GRAZING: u32 = 0x8f29_6ec1;
    /// The tint's weight scale and its luminance scale.
    pub const TINT_WEIGHT: u32 = 0x295d_6036;
    pub const TINT_LUMINANCE: u32 = 0x408e_3b3c;
    /// The flutter: wind speeds (min, max), noise speeds (slow, fast),
    /// phase per unit of blue, amplitudes (calm, windy) along the
    /// tangent, bitangent and normal.
    pub const SPEEDS: u32 = 0xe42a_bc99;
    pub const NOISE: u32 = 0xfd5f_faf7;
    pub const PHASE: u32 = 0x4c36_6411;
    pub const ALONG_TANGENT: u32 = 0xd341_467c;
    pub const ALONG_BITANGENT: u32 = 0x4ce9_9e6a;
    pub const ALONG_NORMAL: u32 = 0xc24e_93d4;
}

/// Grass's values whose names are not known, by their names' hashes.
mod grass {
    /// The alpha's scale for the dither.
    pub const ALPHA_SCALE: u32 = 0x6887_a21a;
    /// The sway: the wind speeds (calm, windy) its amplitudes go between
    /// (read as distances before the evaluator's feed 54), the noise's
    /// speeds, the amplitudes (calm, windy) along the instance's third,
    /// second and first axes, the phase per unit of tip weight.
    pub const DISTANCES: u32 = 0x2830_7fe9;
    pub const NOISE: u32 = 0x341b_dabc;
    pub const ALONG_THIRD: u32 = 0xc9ab_ff88;
    pub const ALONG_SECOND: u32 = 0x195e_2abe;
    pub const ALONG_FIRST: u32 = 0xfee4_1d27;
    pub const PHASE: u32 = 0xd8c1_7a7c;
    /// How much of the shaded normal is the ground's (+176; 0.7 on the
    /// short grass), the normal map's slope scale (+44), the luminance
    /// recolour's scale (+188; 0 leaves the colour alone): the
    /// evaluator's feed 43.
    pub const GROUND_SHARE: u32 = 0x9331_bcb6;
    pub const NORMAL_SCALE: u32 = 0xf671_2b81;
    pub const RECOLOUR: u32 = 0x493a_b1b6;
}

/// A cable's values whose names are not known, by their names' hashes.
/// Glass's and liquids' transmission values, by their names' hashes (the
/// same in both, at offsets 0x20 apart).
mod transmission {
    /// The absorption per metre (three floats).
    pub const ABSORPTION: u32 = 0x1c25_0a16;
    /// The least thickness; the formula's thickness; how the path grows
    /// toward grazing; the path's cap; the opacity's divisor; the index of
    /// refraction.
    pub const LEAST_THICKNESS: u32 = 0x4fbc_8325;
    pub const THICKNESS: u32 = 0x0f2e_7960;
    pub const PATH_GROWTH: u32 = 0x4c84_4830;
    pub const PATH_CAP: u32 = 0x5775_351a;
    pub const OPACITY_DIVISOR: u32 = 0x368c_c2a5;
    pub const REFRACTION: u32 = 0xfdb5_d5a7;
    /// `standard_alpha`'s opaque threshold: the alpha from which its
    /// colour shows, opaque at 1 (breakable glass states none).
    pub const OPAQUE_THRESHOLD: u32 = 0x6be5_1f18;
}

mod cable {
    /// The coordinates' scale along the cable.
    pub const ALONG: u32 = 0x7cbf_8479;
    /// The metalness and the gloss.
    pub const SURFACE: u32 = 0x88e0_f9b2;
}

/// The program a vehicle's material takes of these, where its shader is
/// one of the vehicle's that the title draws as these families do (the
/// evaluator's feed 75 §5 and §6): its glass (`standard_vehicle_glass*`)
/// and lamp covers (`standard_vehicle_alpha`) are the absorbing glass of
/// `standard_alpha` with its values (the same names; the vehicle's own
/// window tint multiplies the absorption in the window's program), and
/// its emissive layers (`standard_vehicle_emissive_layer`,
/// `_emissive_animated_bones`) are the emissive layer's chain.
pub fn vehicle_program(shader: &str, material: &Material) -> Option<Flora> {
    let program = if shader.starts_with("standard_vehicle_glass") || shader == "standard_vehicle_alpha" {
        Program::Glass
    } else if shader.starts_with("standard_vehicle_emissive_layer") || shader.starts_with("standard_vehicle_emissive_animated") {
        Program::Emissive
    } else {
        return None;
    };
    let rows = match program {
        Program::Emissive => emissive_values(shader, material),
        _ => transmission_values(material),
    };
    let mut values = FloraValues::default();
    for (row, floats) in values.iter_mut().zip(rows) {
        *row = floats.map(f32::to_bits);
    }
    Some(Flora { program, wind: false, values })
}

/// The program `shader` (a lower-case shader name) draws `material`
/// with, if it is one of these families.
pub fn of(shader: &str, material: &Material) -> Option<Flora> {
    let program = program_of(shader)?;
    let wind = shader.contains("wind") || program == Program::Cable;
    let rows = match program {
        Program::Leaves => leaves_values(material),
        Program::Trunk | Program::Imposter | Program::Terrain | Program::TerrainTwoLayers => [[0.0; 4]; FLORA_ROWS],
        Program::Grass => grass_values(material),
        Program::Cable => cable_values(material),
        Program::Emissive => emissive_values(shader, material),
        Program::Glass | Program::Liquid => transmission_values(material),
    };
    let mut values = FloraValues::default();
    for (row, floats) in values.iter_mut().zip(rows) {
        *row = floats.map(f32::to_bits);
    }
    Some(Flora { program, wind, values })
}

/// The program a shader's name says. Vehicles', characters' and
/// weapons' shaders are their own families'; trees' `_vehicle_clip`
/// variants are not vehicles' (the title draws them with their plain
/// twins' mesh programs; their pixel programs only thin the leaves
/// inside the cabin of the vehicle the camera is in, which a viewer has
/// none of). A `trunk` without wind takes the trunk's program unmoved:
/// the title's moves its vertices a little by six material values (not
/// traced yet), much nearer that than a plain surface.
fn program_of(shader: &str) -> Option<Program> {
    if shader.starts_with("trees") {
        return Some(Program::Leaves);
    }
    if shader.starts_with("trunk") {
        return Some(Program::Trunk);
    }
    if shader == "terrain_lod_grass_wetness" {
        return Some(Program::Terrain);
    }
    if shader == "terrain_lod_2lyr_grass_wetness" {
        return Some(Program::TerrainTwoLayers);
    }
    if ["vehicle", "ped_", "weapon"].iter().any(|w| shader.contains(w)) {
        return None;
    }
    if shader.starts_with("standard_emissive_layer") || shader.starts_with("standard_emissive_animated") {
        return Some(Program::Emissive);
    }
    if shader.starts_with("grass_batch") && !shader.contains("decal") {
        return Some(Program::Grass);
    }
    // The other world glass shaders (`standard_glass`, `standard_glass_fp`:
    // five materials on a dump; plain `glass` none) take breakable glass's
    // model with the values they state.
    if shader.starts_with("standard_glass") {
        return Some(Program::Glass);
    }
    if shader.starts_with("standard_alpha_liquid") {
        return Some(Program::Liquid);
    }
    // `standard_alpha` is glass's absorbing model with its own values
    // (the evaluator's trace of its forward program), not a decal: an
    // opaque share from a threshold of alpha besides glass's coverage.
    // Its water, fur and other variants are not traced.
    if shader == "standard_alpha" {
        return Some(Program::Glass);
    }
    (shader == "cable").then_some(Program::Cable)
}

/// The end of an imposter model's name: the rest is its tree's.
const IMPOSTER_SUFFIX: &str = "_imposter";

/// The hash of the name of the tree a model named `name` stands in for,
/// if it is a tree's imposter (`<tree>_imposter`, as the instanced
/// forests' coarser lists name them; a model's image states its name
/// with its file's extension, `.#dr`).
pub fn imposter_of(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split_once('.').map_or(lower.as_str(), |(stem, _)| stem);
    let tree = stem.strip_suffix(IMPOSTER_SUFFIX).filter(|t| !t.is_empty())?;
    Some(crate::schema::hash_lower(tree))
}

/// Glass's and liquids' values ([`Program::Glass`], [`Program::Liquid`]).
fn transmission_values(material: &Material) -> [[f32; 4]; FLORA_ROWS] {
    use transmission::*;
    let absorption = three(material, ABSORPTION, [0.0; 3]);
    [
        [absorption[0], absorption[1], absorption[2], one(material, LEAST_THICKNESS, 0.01)],
        [one(material, THICKNESS, 0.0), one(material, PATH_GROWTH, 0.0), one(material, PATH_CAP, 1.0), one(material, OPACITY_DIVISOR, 1.0)],
        [one(material, REFRACTION, 1.0), one(material, OPAQUE_THRESHOLD, -1.0), 0.0, 0.0],
        [0.0; 4],
        [0.0; 4],
        [0.0; 4],
        [0.0; 4],
    ]
}

/// Two floats of a value, or `default`.
fn two(material: &Material, parameter: u32, default: [f32; 2]) -> [f32; 2] {
    material.value(parameter).filter(|v| v.count >= 2).map_or(default, |v| [v.value[0], v.value[1]])
}

/// The leaves' values ([`Program::Leaves`]).
fn leaves_values(material: &Material) -> [[f32; 4]; FLORA_ROWS] {
    let speeds = two(material, leaves::SPEEDS, [0.0, 10.0]);
    let noise = two(material, leaves::NOISE, [0.0, 0.0]);
    let tangent = two(material, leaves::ALONG_TANGENT, [0.0, 0.0]);
    let bitangent = two(material, leaves::ALONG_BITANGENT, [0.0, 0.0]);
    let normal = two(material, leaves::ALONG_NORMAL, [0.0, 0.0]);
    [
        [
            one(material, leaves::THRESHOLD, 0.0),
            one(material, leaves::FACING_POWER, 0.0),
            one(material, leaves::THRESHOLD_CAP, 1.0),
            one(material, hash("alphascale"), 1.0),
        ],
        [one(material, leaves::GRAZING, 0.0), one(material, leaves::TINT_WEIGHT, 0.0), one(material, leaves::TINT_LUMINANCE, 1.0), 0.0],
        [speeds[0], speeds[1], noise[0], noise[1]],
        [one(material, leaves::PHASE, 0.0), 0.0, 0.0, 0.0],
        [tangent[0], tangent[1], bitangent[0], bitangent[1]],
        [normal[0], normal[1], 0.0, 0.0],
        [0.0; 4],
    ]
}

/// Grass's values ([`Program::Grass`]).
fn grass_values(material: &Material) -> [[f32; 4]; FLORA_ROWS] {
    let distances = two(material, grass::DISTANCES, [0.0, 1.0]);
    let noise = two(material, grass::NOISE, [0.0, 0.0]);
    let third = two(material, grass::ALONG_THIRD, [0.0, 0.0]);
    let second = two(material, grass::ALONG_SECOND, [0.0, 0.0]);
    let first = two(material, grass::ALONG_FIRST, [0.0, 0.0]);
    // The wind's layer 1 weight and layer 2 (the bend along the wind)
    // have no names read: found by their places after the sway's speeds
    // (the evaluator's feed 54 2b: M68, M124 to M156 against M80).
    let base = material.value(grass::DISTANCES).map(|v| i32::from(v.offset));
    let after = |delta: i32, default: f32| base.and_then(|b| float_at(material, b + delta)).unwrap_or(default);
    [
        [one(material, grass::ALPHA_SCALE, 1.0), one(material, leaves::GRAZING, 0.0), one(material, grass::GROUND_SHARE, 0.0), one(material, grass::NORMAL_SCALE, 1.0)],
        [distances[0], distances[1], noise[0], noise[1]],
        [third[0], third[1], second[0], second[1]],
        [first[0], first[1], one(material, grass::PHASE, 0.0), 0.0],
        [one(material, grass::RECOLOUR, 0.0), after(-12, 1.0), after(44, 0.0), after(48, 0.0)],
        [after(52, 1.0), after(64, 0.0), after(68, 0.0), after(76, 0.0)],
        [0.0; 4],
    ]
}

/// The float of the material's constants at `offset` bytes, if a value
/// holds it.
fn float_at(material: &Material, offset: i32) -> Option<f32> {
    material.values.iter().find_map(|v| {
        let into = offset - i32::from(v.offset);
        (into >= 0 && into % 4 == 0 && into / 4 < i32::from(v.count)).then(|| v.value[(into / 4) as usize])
    })
}

/// A cable's values ([`Program::Cable`]).
fn cable_values(material: &Material) -> [[f32; 4]; FLORA_ROWS] {
    let first = three(material, hash("cablediffuse"), [0.05; 3]);
    let second = three(material, hash("cablediffuse2"), first);
    let [metal, gloss] = two(material, cable::SURFACE, [0.0, 0.3]);
    [
        [
            one(material, hash("radiusscale"), 1.0),
            one(material, hash("fadeexponent"), 1.0),
            one(material, hash("windamount"), 0.0),
            one(material, cable::ALONG, 1.0),
        ],
        [first[0], first[1], first[2], metal],
        [second[0], second[1], second[2], gloss],
        [0.0; 4],
        [0.0; 4],
        [0.0; 4],
        [0.0; 4],
    ]
}

/// One float of `material`'s value named by `parameter`'s hash, or
/// `default`.
fn one(material: &Material, parameter: u32, default: f32) -> f32 {
    material.value(parameter).map_or(default, |v| v.value[0])
}

/// Three floats of a value, or `default`.
fn three(material: &Material, parameter: u32, default: [f32; 3]) -> [f32; 3] {
    material.value(parameter).filter(|v| v.count >= 3).map_or(default, |v| [v.value[0], v.value[1], v.value[2]])
}

/// The emissive layer's values ([`Program::Emissive`]). In the animated
/// variants the hash the set is read by means something else: they read
/// the map by the first set.
fn emissive_values(shader: &str, material: &Material) -> [[f32; 4]; FLORA_ROWS] {
    let night = one(material, emissive::NIGHT_MULTIPLIER, -1.0);
    let day = one(material, hash("emissivemultiplier"), 1.0);
    let tint = three(material, emissive::TINT, [1.0; 3]);
    let exponent = three(material, emissive::EXPONENT, [1.0; 3]);
    let set = if shader.contains("animated") { 0.0 } else { one(material, emissive::UV_SET, 0.0).round() };
    let turn = material.value(emissive::TURN).filter(|v| v.count >= 2).map_or([1.0, 0.0], |v| [v.value[0], v.value[1]]);
    [
        [day, night, one(material, emissive::ALBEDO_SHARE, 0.0), one(material, emissive::FALL_OFF, 0.0)],
        [tint[0], tint[1], tint[2], set],
        [exponent[0], exponent[1], exponent[2], 0.0],
        [turn[0], turn[1], 0.0, 0.0],
        [0.0; 4],
        [0.0; 4],
        [0.0; 4],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;

    fn value(parameter: u32, offset: u16, v: &[f32]) -> Value {
        let mut value = [0.0; 4];
        value[..v.len()].copy_from_slice(v);
        Value { parameter, offset, count: v.len() as u8, value }
    }

    #[test]
    fn an_emissive_layer_reads_its_multipliers_tint_and_turn() {
        let material = Material {
            values: vec![
                value(hash("emissivemultiplier"), 0x18, &[4.0]),
                value(emissive::NIGHT_MULTIPLIER, 0x1c, &[9.0]),
                value(emissive::TINT, 0x20, &[1.0, 0.5, 0.25]),
                value(emissive::TURN, 0x34, &[0.0, 1.0]),
                value(emissive::UV_SET, 0x40, &[0.9]),
            ],
            ..Material::default()
        };
        let flora = of("standard_emissive_layer", &material).unwrap();
        assert_eq!(flora.program, Program::Emissive);
        assert!(!flora.wind);
        let f = flora.floats();
        assert_eq!(f[0], [4.0, 9.0, 0.0, 0.0]);
        assert_eq!(f[1], [1.0, 0.5, 0.25, 1.0]);
        assert_eq!(f[2], [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(f[3], [0.0, 1.0, 0.0, 0.0]);
        // Without values: the day's multiplier at night, no tint, no turn.
        let plain = of("standard_emissive_layer_wind_inst", &Material::default()).unwrap();
        assert!(plain.wind);
        assert_eq!(plain.floats()[0], [1.0, -1.0, 0.0, 0.0]);
        assert_eq!(plain.floats()[3], [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn grass_finds_its_wind_layers_by_their_places_after_its_speeds() {
        let material = Material {
            values: vec![
                value(grass::DISTANCES, 0x50, &[0.0, 45.0]),
                value(hash("layer one"), 0x44, &[0.9]),
                value(hash("bend"), 0x7c, &[1.0, 0.0, 32.0]),
                value(hash("bend amounts"), 0x8c, &[15.0, 0.0, 0.6, 0.1]),
                value(hash("softening"), 0x9c, &[0.1])],..Material::default()
        };
        let f = of("grass_batch_wind", &material).unwrap().floats();
        assert_eq!(f[1][..2], [0.0, 45.0]);
        assert_eq!(f[4][1..], [0.9, 1.0, 0.0]);
        assert_eq!(f[5], [32.0, 0.0, 0.6, 0.1]);
        // Without them: the sway whole, no bend.
        let plain = of("grass_batch_wind", &Material::default()).unwrap().floats();
        assert_eq!(plain[4][1..], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn leaves_read_their_alpha_test_and_flutter_by_hash_in_either_layout() {
        // The same hashes at the wind variant's offsets and 0x10 later.
        for shift in [0, 0x10] {
            let material = Material {
                values: vec![
                    value(leaves::SPEEDS, 0x50 + shift, &[2.0, 12.0]),
                    value(leaves::ALONG_NORMAL, 0x70 + shift, &[3.0, 9.0]),
                    value(leaves::THRESHOLD, 0x9c + shift, &[0.2]),
                    value(hash("alphascale"), 0x8c + shift, &[1.5]),
                    value(leaves::TINT_WEIGHT, 0x20, &[0.8]),
                    value(leaves::TINT_LUMINANCE, 0x24, &[1.2]),
                ],
                ..Material::default()
            };
            let flora = of("trees_standard_wind", &material).unwrap();
            assert_eq!((flora.program, flora.wind, flora.cuts()), (Program::Leaves, true, true));
            let f = flora.floats();
            assert_eq!(f[0], [0.2, 0.0, 1.0, 1.5]);
            assert_eq!(f[1], [0.0, 0.8, 1.2, 0.0]);
            assert_eq!(f[2], [2.0, 12.0, 0.0, 0.0]);
            assert_eq!(f[5], [3.0, 9.0, 0.0, 0.0]);
        }
        assert!(!of("trees_standard", &Material::default()).unwrap().wind);
    }

    #[test]
    fn trunks_sway_only_in_their_wind_variants_and_grass_is_not_its_decal() {
        assert_eq!(of("trunk_wind", &Material::default()).map(|f| (f.program, f.wind)), Some((Program::Trunk, true)));
        assert_eq!(of("trunk", &Material::default()).map(|f| (f.program, f.wind)), Some((Program::Trunk, false)));
        assert_eq!(of("trunk_vehicle_clip_wind", &Material::default()).map(|f| (f.program, f.wind)), Some((Program::Trunk, true)));
        assert_eq!(of("trees_standard_vehicle_clip_wind", &Material::default()).map(|f| (f.program, f.wind)), Some((Program::Leaves, true)));
        assert_eq!(of("grass_batch_lod_wind", &Material::default()).map(|f| (f.program, f.wind)), Some((Program::Grass, true)));
        assert_eq!(of("grass_batch_decal", &Material::default()), None);
        assert_eq!(of("terrain_lod_grass_wetness", &Material::default()).map(|f| (f.program, f.wind, f.cuts())), Some((Program::Terrain, false, false)));
        let two = of("terrain_lod_2lyr_grass_wetness", &Material::default()).unwrap();
        assert_eq!((two.program, two.wind, two.cuts(), two.second_set(), two.is_terrain()), (Program::TerrainTwoLayers, false, false, true, true));
    }

    #[test]
    fn the_two_layer_terrain_takes_its_second_maps_or_draws_its_first_alone() {
        let two = of("terrain_lod_2lyr_grass_wetness", &Material::default());
        let keys = |name: &str| TERRAIN_SECOND_PARAMETERS.iter().position(|p| *p == name).map(|k| 10 + k as u64);
        let (flora, maps) = with_terrain_layers(two, keys);
        assert_eq!((flora.map(|f| f.program), maps), (Some(Program::TerrainTwoLayers), Some([10, 11, 12, 13])));
        // One map missing: the first layer alone.
        let (flora, maps) = with_terrain_layers(two, |name| keys(name).filter(|_| name != "speculartexture2"));
        assert_eq!((flora.map(|f| f.program), maps), (Some(Program::Terrain), None));
        assert!(!flora.unwrap().second_set());
        // Other programs pass through untouched.
        let one = of("terrain_lod_grass_wetness", &Material::default());
        assert_eq!(with_terrain_layers(one, keys), (one, None));
        assert_eq!(with_terrain_layers(None, keys), (None, None));
    }

    #[test]
    fn a_cable_reads_its_radius_colours_and_surface_from_the_second_set() {
        let material = Material {
            values: vec![
                value(hash("radiusscale"), 0x00, &[0.02]),
                value(hash("windamount"), 0x08, &[0.5]),
                value(hash("cablediffuse"), 0x10, &[0.1, 0.2, 0.3]),
                value(cable::SURFACE, 0x34, &[1.0, 0.6]),
            ],
            ..Material::default()
        };
        let flora = of("cable", &material).unwrap();
        assert!(flora.wind && flora.cuts() && flora.second_set());
        let f = flora.floats();
        assert_eq!(f[0], [0.02, 1.0, 0.5, 1.0]);
        assert_eq!(f[1], [0.1, 0.2, 0.3, 1.0]);
        // The second colour defaults to the first.
        assert_eq!(f[2], [0.1, 0.2, 0.3, 0.6]);
    }

    #[test]
    fn glass_and_liquids_read_their_absorption_thickness_and_opacity() {
        // A breakable window as measured: green, a centimetre thick.
        let material = Material {
            values: vec![
                value(transmission::ABSORPTION, 0x90, &[6.0, 1.5, 2.0]),
                value(transmission::LEAST_THICKNESS, 0xc0, &[-0.1]),
                value(transmission::THICKNESS, 0xa0, &[0.01]),
                value(transmission::PATH_GROWTH, 0xb4, &[0.5]),
                value(transmission::PATH_CAP, 0xb0, &[0.2]),
                value(transmission::OPACITY_DIVISOR, 0xb8, &[0.2]),
            ],
            ..Material::default()
        };
        let glass = of("standard_glass_breakable", &material).unwrap();
        assert_eq!((glass.program, glass.cuts()), (Program::Glass, false));
        let f = glass.floats();
        assert_eq!(f[0], [6.0, 1.5, 2.0, -0.1]);
        assert_eq!(f[1], [0.01, 0.5, 0.2, 0.2]);
        assert_eq!(f[2], [1.0, -1.0, 0.0, 0.0]);
        // standard_alpha: glass's model with an opaque threshold.
        let alpha = Material { values: vec![value(transmission::OPAQUE_THRESHOLD, 0xec, &[0.3])], ..Material::default() };
        let plastic = of("standard_alpha", &alpha).unwrap();
        assert_eq!((plastic.program, plastic.floats()[2][1]), (Program::Glass, 0.3));
        assert_eq!(of("standard_alpha_water", &alpha), None);
        assert_eq!(of("standard_alpha_liquid_open_vessel", &Material::default()).map(|f| f.program), Some(Program::Liquid));
        assert_eq!(of("standard_vehicle_glass", &Material::default()), None);
    }

    #[test]
    fn an_imposter_names_its_tree_by_the_rest_of_its_name() {
        assert_eq!(imposter_of("plant_tall_IMPOSTER"), Some(crate::schema::hash_lower("plant_tall")));
        assert_eq!(imposter_of("plant_tall_imposter.#dr"), Some(crate::schema::hash_lower("plant_tall")));
        assert_eq!(imposter_of("plant_tall"), None);
        assert_eq!(imposter_of("_imposter"), None);
        let card = Flora::imposter();
        assert!(card.cuts() && !card.wind && !card.transmits());
        assert_eq!(card.program as u8, 8);
    }

    #[test]
    fn other_families_shaders_have_no_program_here() {
        assert_eq!(of("standard_vehicle_emissive_layer", &Material::default()), None);
        assert_eq!(vehicle_program("standard_vehicle_emissive_layer", &Material::default()).map(|f| f.program), Some(Program::Emissive));
        assert_eq!(vehicle_program("standard_vehicle_glass", &Material::default()).map(|f| f.program), Some(Program::Glass));
        assert_eq!(vehicle_program("standard_vehicle_2lyr", &Material::default()), None);
        assert_eq!(of("ped_standard_emissive_layer", &Material::default()), None);
        assert_eq!(of("standard", &Material::default()), None);
    }
}

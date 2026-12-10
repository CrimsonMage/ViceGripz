//! A view's frame on the GPU: uploads, its targets, the passes, and the
//! picture put on the window. egui-wgpu calls the callback's `prepare`
//! before it paints the window (our passes go into its encoder) and its
//! `paint` while it does (the picture, tone-mapped over the backdrop).
//!
//! The passes of a lit frame: the sun's shadow cascades (`shadow.rs`),
//! the depth of what is solid, the ambient occlusion from that depth
//! (`ssao.wgsl`), then the colour (`scene.wgsl`): the solid parts against
//! the depth pass's depth, the blended ones farthest first. The flat and
//! wire modes draw the colour pass alone.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use eframe::egui;
use eframe::egui_wgpu::{self, wgpu};
use vg_content::look::lobe::Kind;
use vg_content::look::{Family, HEIGHT_SLOT, LAYER_MASK_SLOTS, LAYER_MATERIAL_SLOT, LETTERING_SLOT, LOBE_TEXTURE_SLOT, ROOM_ATLAS_SLOT, tint};
use vg_content::pixels::Image;
use wgpu::util::DeviceExt as _;

use super::device::{self, CASCADES, Pass, Shared};
use super::raytrace::{self, Span};
use super::shadow::{self, Cascade};
use super::{CpuModel, FLAT_VERTEX, Frame, Gpu, GpuModel, GpuTexture, INSTANCE, Part, Run, STUDIO, UPLOAD_PER_FRAME, UPLOAD_TIME, bytes_of, coverage_mips, cuts_holes};

mod hair;
mod targets;
pub use targets::ViewTargets;
use targets::{instance_buffer, send_lights};

/// The light of a time of day: the sun's (or the moon's) strength and
/// colour, the sky light's strength, the exposure.
struct Daylight {
    sun: f32,
    colour: [f32; 3],
    sky: f32,
    exposure: f32,
}

const DAY: Daylight = Daylight { sun: 3.2, colour: [1.0, 0.95, 0.88], sky: 1.0, exposure: 0.9 };
const NIGHT: Daylight = Daylight { sun: 0.12, colour: [0.55, 0.65, 1.0], sky: 0.035, exposure: 3.0 };
/// What the lights' colours (`lamps.rs`: candela) are multiplied by
/// under the fixed day and night, whose light is not in physical units;
/// and under the timecycle cd/m² per unit of an emissive material's
/// colour (`light_scale`, `emissive_scale`).
const FIXED_LIGHT_SCALE: f32 = 0.02;
const EMISSIVE_NITS: f32 = 25.0;
/// Under the timecycle, the share of the sky's light that reaches what
/// stands indoors (the rest is cut off by the walls the title's probes
/// see; here a constant).
const INDOOR_SKY: f32 = 0.15;

/// The key of the sea's model (a square laid at sea level under the
/// eye), apart from every model's key (the World view's marker is
/// `u64::MAX - 1`).
const SEA: u64 = u64::MAX - 2;
/// Half the sea's side, in metres.
const SEA_REACH: f32 = 8000.0;

/// What a material's bind group binds: the textures' ids (0 for none)
/// and a four-layer material's values (`look::Uber`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct MaterialKey {
    ids: [u64; vg_content::look::TEXTURE_SLOTS],
    uber: vg_content::look::MaterialValues,
    /// The cube maps bound (`cubes.rs`; 0 the one-texel cube).
    cubes: [u64; 2],
}

impl MaterialKey {
    /// Whether it binds the texture `id`.
    pub fn binds(&self, id: u64) -> bool {
        self.ids.contains(&id) || self.cubes.contains(&id)
    }

    /// What the depth and shadow passes read of it (`materials.rs`): the
    /// colour, for its alpha, and the layer values; the rest left out.
    pub fn cut(&self) -> MaterialKey {
        let mut ids = [0; vg_content::look::TEXTURE_SLOTS];
        ids[0] = self.ids[0];
        MaterialKey { ids, uber: self.uber, cubes: [0; 2] }
    }

    /// A key of the textures `ids` alone (for tests).
    #[cfg(test)]
    pub fn with_ids(ids: [u64; vg_content::look::TEXTURE_SLOTS]) -> MaterialKey {
        MaterialKey { ids, ..MaterialKey::default() }
    }
}

/// One part of a model drawn for a run of instances: the model, the
/// part's number, the instances, the textures bound and the flags.
#[derive(Clone, Copy)]
struct Draw {
    key: u64,
    part: usize,
    first: u32,
    count: u32,
    /// Its material's slot (`materials.rs`).
    material: u32,
    flags: u32,
    /// Of the world about an interior the eye is in: cut to the part of
    /// the screen it is seen through (`Frame::outside_clip`).
    clipped: bool,
}

/// A part's values for the program (`PartUniforms`).
fn part_bytes(tint: [f32; 4], values: [f32; 4], words: [u32; 4], more: [f32; 4]) -> [u8; device::PART_BYTES as usize] {
    let mut out = [0u8; device::PART_BYTES as usize];
    for (k, v) in tint.iter().chain(&values).enumerate() {
        out[4 * k..4 * k + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (k, v) in words.iter().enumerate() {
        out[32 + 4 * k..36 + 4 * k].copy_from_slice(&v.to_le_bytes());
    }
    for (k, v) in more.iter().enumerate() {
        out[48 + 4 * k..52 + 4 * k].copy_from_slice(&v.to_le_bytes());
    }
    out
}

// Allocation of a part's flag bits (`PartUniforms::flags`) and material
// value rows (`MaterialKey::uber`, `UberValues` in `scene.wgsl`), with
// their owners. Check here before taking one, and add yours.
//
// | bits | what | rows | owner |
// | --- | --- | --- | --- |
// | 0-7, 9 | texture slots 0-8 bound (the palette, slot 8, is bit 9) | - | renderer |
// | 8 | hair cards | - | peds |
// | 10 | a garment's palette rows | - | peds |
// | 11 | the four layers (slots 9 on) | 0-15 (the layers' values) | renderer |
// | 12 | a dirt shader's dirt | 0-1 | renderer |
// | 13 | holes cut by the colour's alpha | - | renderer |
// | 14 | a two-layer material's blend (row 2's w, set without the bit: its second layer's material map bound in slot 19) | 2 | renderer |
// | 15 | parallax over the packed map's blue | 3 | renderer |
// | 16 | a decal's height blend | 4-5 | renderer |
// | 17 | a two-layer material's tints | 6 | renderer |
// | 18 | an emissive material's glow colour | 7 | renderer |
// | 19 | the microdetail | 8-11 | renderer |
// | 20 | a blending decal's normal and roughness opacities | 12 | renderer |
// | 21 | a two-layer material's masks | 14-15 | renderer |
// | 22 | a standard-like material's surface terms | 16-17 | renderer |
// | 23 | the four layers' parallax (four-layer parts only) | 14-15 | renderer |
// | 24 | a batched prop's lowest level | 13 (unused by non-layered parts) | xlate (translated families) |
// | 25-28, 29 | a plant, cable, emissive-layer, glass, liquid or tree imposter program (`look::flora`) and its wind; the extras are off for it | 0-6 | flora |
// | 30 | a translated program, its number in row 13's w (`XLATE_*`): 1 an interior's room behind its windows (`look::room`, `families/interior.wgsl`; slot 9 its card atlas), 2 a retroreflector, 3 an anisotropy, 4 a thin film (`look::lobe`, `families/lobes.wgsl`; row 4 their terms, slot 13 their texture) | 4-5, 12-13 (a lobe 4 and 13): a decal's (bits 16, 20) and a prop's (24), such a part is neither (a retroreflecting decal, a road marking, takes 4 and 13 where it has no height blend: bit 16's rows); clear of a vehicle's 0-2 (bit 31, never an interior); flora's 0-6 overlap but a flora part takes no extras, and the program tests bit 30 only without a flora program | xlate (translated families) |
// | 31 | a vehicle's or weapon's material (`families/vehicle.wgsl`; its kind a sub-mode in row 0); a lamp's emissive layer in rows 3, 16, 17 (`look::vehicle::PROGRAM_ROWS`) | 0-3, 16-17 (bits 12, 14, 15, 18 and 22 cleared for it) | veh |
//
// The hair's lighting (`families/hair.wgsl`, pedshade) takes no bit or
// row: a grown strand is marked by its vertices (`shade.x` < 0) and its
// direction passed on in the tangent, its fourth `STRAND_MARK`. The
// characters' skin
// and garment lobes (`families/peds.wgsl`, pedshade) take none either:
// they go by the family (skin, cloth).
// Rows of a four-layer part are its own (bit 11); the rows of the other
// features are those of a part without layers. `part.more.w` is the
// translucency (every part but a garment).

/// What a part without four layers keeps in the four-layer slots: a
/// height-blended decal its height texture, a two-layer material its
/// masks and its second layer's material map, an interior its card
/// atlas, a special look its mask, a lettering its font atlas, a
/// vehicle's part its wear masks, dirt and grime maps.
struct KeptSlots {
    height: bool,
    masks: bool,
    layer_material: bool,
    room: bool,
    lobe: bool,
    lettering: bool,
    vehicle: bool,
}

impl KeptSlots {
    fn keeps(&self, slot: usize) -> bool {
        (self.height && slot == HEIGHT_SLOT)
            || (self.masks && LAYER_MASK_SLOTS.contains(&slot))
            || (self.layer_material && slot == LAYER_MATERIAL_SLOT)
            || (self.room && slot == ROOM_ATLAS_SLOT)
            || (self.lobe && slot == LOBE_TEXTURE_SLOT)
            || (self.lettering && slot == LETTERING_SLOT)
            || (self.vehicle && vg_content::look::VEHICLE_MAP_SLOTS.contains(&slot))
    }
}

/// The translated programs of bit 30, by their number in row 13's w
/// (`families/interior.wgsl`, `families/lobes.wgsl`).
const XLATE_ROOM: f32 = 1.0;
const XLATE_RETROREFLECTION: f32 = 2.0;
const XLATE_ANISOTROPY: f32 = 3.0;
const XLATE_IRIDESCENCE: f32 = 4.0;

/// Whether the cut-outs' test makes holes by the colour's alpha
/// (cut-out shaders, leaves and hair; others are drawn whole, as the
/// title draws them). Leaves, grass and cables make their own
/// (`look::flora`).
pub(super) fn cut_by_alpha(look: &vg_content::look::Look) -> bool {
    (look.cutout || matches!(look.family, Family::Foliage | Family::Hair)) && !look.flora.is_some_and(|f| f.cuts())
}

/// The flags and values of a material without four layers: a plant,
/// cable or emissive-layer program (`look::flora`; bits 25 to 28 the
/// program, bit 29 its wind) with its values where the layers' are (it
/// has none of theirs, nor a dirt shader's, nor the extras'), else the
/// extras.
fn program_or_extras(look: &vg_content::look::Look, ids: &[Option<u64>; vg_content::look::TEXTURE_SLOTS], detail_ready: bool, dirt: bool, values: &mut vg_content::look::MaterialValues) -> u32 {
    match look.flora.filter(|_| !dirt) {
        Some(flora) => {
            *values = flora.values;
            u32::from(flora.program as u8) << 25 | u32::from(flora.wind) << 29
        }
        None => extras(look, ids, detail_ready, values),
    }
}

/// The plain path's extras (a part without four layers): each family's
/// values in the material uniform's rows and its bit of the flags.
fn extras(look: &vg_content::look::Look, ids: &[Option<u64>; vg_content::look::TEXTURE_SLOTS], detail_ready: bool, values: &mut vg_content::look::MaterialValues) -> u32 {
    let mut flags = 0;
    let mut put = |bit: u32, rows: &[(usize, [u32; 4])]| {
        for &(row, value) in rows {
            values[row] = value;
        }
        flags |= 1 << bit;
    };
    // 14: a two-layer material's blend.
    if let Some([softness, intensity, offset]) = look.layer_blend.filter(|_| ids[1].is_some()) {
        put(14, &[(2, [softness, intensity, offset, 0])]);
    }
    // 15: parallax over the packed map's blue.
    if let Some([scale, bias]) = look.parallax.filter(|_| ids[6].is_some()) {
        put(15, &[(3, [scale, bias, 0, 0])]);
    }
    // 16: a decal's height blend (its texture in the mask's slot).
    if let Some(height) = look.height_blend.filter(|_| ids[0].is_some() && ids[HEIGHT_SLOT].is_some()) {
        put(16, &[(4, height.values[0]), (5, height.values[1])]);
    }
    // 17: a two-layer material's tints.
    if let Some(tints) = look.layer_tints.filter(|_| ids[1].is_some() && ids[8].is_some()) {
        put(17, &[(6, tints)]);
    }
    // 18: an emissive material's glow colour.
    if let Some([r, g, b]) = look.emissive_colour {
        put(18, &[(7, [r, g, b, 0])]);
    }
    // 19: the microdetail, once the atlas is there.
    if let Some(rows) = look.microdetail.filter(|_| detail_ready) {
        put(19, &[(8, rows[0]), (9, rows[1]), (10, rows[2]), (11, rows[3])]);
    }
    // 20: a blending decal's normal and roughness opacities.
    if let Some(targets) = look.decal_targets.filter(|_| look.family == Family::Decal) {
        put(20, &[(12, targets)]);
    }
    // 22: a standard-like material's tint and roughness terms.
    if let Some([first, second]) = look.surface {
        put(22, &[(16, first), (17, second)]);
    }
    // 24: a batched prop's lowest level (`families/props.wgsl`), in the
    // four-layer switches' row (a prop has no layers).
    if let Some(row) = look.prop.filter(|_| look.family == Family::Prop) {
        put(24, &[(13, row)]);
    }
    // 30: a translated program, in a decal's and a prop's rows (such a
    // part is neither), its number last.
    if let Some(room) = look.room.filter(|_| !matches!(look.family, Family::Decal | Family::Prop)) {
        let [r, g, b, _] = room.rows[3];
        put(30, &[(4, room.rows[0]), (5, room.rows[1]), (12, room.rows[2]), (13, [r, g, b, XLATE_ROOM.to_bits()])]);
    } else if let Some(lobe) = look.lobe.filter(|_| look.family != Family::Prop && look.height_blend.is_none()) {
        // Road markings are retroreflecting decals: a decal's rows 4-5
        // are a height blend's, which such a decal has not.
        let program = match lobe.kind {
            Kind::Retroreflection => XLATE_RETROREFLECTION,
            Kind::Anisotropy => XLATE_ANISOTROPY,
            Kind::Iridescence => XLATE_IRIDESCENCE,
        };
        put(30, &[(4, lobe.row), (13, [0, 0, 0, program.to_bits()])]);
    }
    // 21: a two-layer material's masks (the last word whether the blend
    // mask is there).
    if let Some(masks) = look.layer_masks.filter(|_| ids[1].is_some()) {
        let [weights, [invert, set, tints, _]] = masks.values;
        let mask = if ids[LAYER_MASK_SLOTS[2]].is_some() { 1.0f32.to_bits() } else { 0 };
        put(21, &[(14, weights), (15, [invert, set, tints, mask])]);
    }
    // A decal's lettering (`look::lettering`), in the layer masks' row (a
    // decal has no layers), with no bit: the row is 0 for any other decal.
    if let Some(lettering) = look.lettering.filter(|_| look.family == Family::Decal && ids[LETTERING_SLOT].is_some()) {
        values[14] = lettering.row();
    }
    flags
}

/// A vehicle's or weapon's values in their rows (`look::vehicle`), and
/// the flags with bit 31 set and the extras whose rows they take cleared.
fn vehicle_values(vehicle: &vg_content::look::vehicle::Shading, flags: u32, values: &mut vg_content::look::MaterialValues) -> u32 {
    values[..vehicle.values.len()].copy_from_slice(&vehicle.values);
    for (row, value) in vg_content::look::vehicle::PROGRAM_ROWS.into_iter().zip(vehicle.program) {
        values[row] = value;
    }
    flags & !(1 << 12 | 1 << 14 | 1 << 15 | 1 << 18 | 1 << 22) | 1 << 31
}

/// A vehicle's lamp's last four values with its emissive multiplier 0
/// where its light is not among `lamps` (`look::vehicle::LampGroup`).
/// A lamp told apart pixel by pixel takes the switches in `more.y`; a
/// brake disc whether the brake lights are on.
fn lamp_switched(mut more: [f32; 4], part: &Part, lamps: u32) -> [f32; 4] {
    use vg_content::look::vehicle::{Kind, LampGroup};
    // A brake disc glows by its light record, which the brake lights'
    // switch stands for (`more.y`, `vehicle_paint.wgsl`'s `disc_glow`).
    if part.look.vehicle.is_some_and(|v| v.kind == Kind::Wheel && f32::from_bits(v.values[0][2]) > 0.5) {
        more[1] = f32::from(u8::from(lamps & 1 << LampGroup::Brake as u32 != 0));
        return more;
    }
    let Some(lamp) = part.look.vehicle.filter(|v| v.kind == Kind::Lamp) else {
        return more;
    };
    match lamp.lamp_group() {
        Some(group) if lamps & 1 << group as u32 == 0 => more[0] = 0.0,
        Some(_) => {}
        None => more[1] = lamps as f32,
    }
    more
}

/// A part's last four values: the emissive multiplier, then the rows of
/// a garment's tint palette (-1 for none), or else a decal's colour
/// opacity scale and power and the translucency (`Values::more`: `more.w`
/// is the translucency for every part but a garment).
fn more_values(part: &Part) -> [f32; 4] {
    let more = part.look.values.more();
    let Some(rows) = part.look.palette_rows else {
        return more;
    };
    let rows = rows.map(|r| if r == u8::MAX { -1.0 } else { f32::from(r) });
    [more[0], rows[0], rows[1], rows[2]]
}

/// A matrix given rows first as floats columns first.
fn columns(m: &[[f32; 4]; 4]) -> impl Iterator<Item = f32> + '_ {
    (0..4).flat_map(move |c| (0..4).map(move |r| m[r][c]))
}

/// The clip matrix with its depth reversed (1 near, 0 far: the depth row
/// becomes w minus depth).
pub(super) fn reversed(m: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    [m[0], m[1], std::array::from_fn(|c| m[3][c] - m[2][c]), m[3]]
}

/// The inverse of a 4 by 4 matrix (rows first), by cofactors.
pub(super) fn inverse(m: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let a: Vec<f64> = m.iter().flatten().map(|&v| f64::from(v)).collect();
    let mut inv = [0f64; 16];
    let minor = |r: usize, c: usize| {
        let rows: Vec<usize> = (0..4).filter(|&i| i != r).collect();
        let cols: Vec<usize> = (0..4).filter(|&j| j != c).collect();
        let e = |i: usize, j: usize| a[rows[i] * 4 + cols[j]];
        e(0, 0) * (e(1, 1) * e(2, 2) - e(1, 2) * e(2, 1)) - e(0, 1) * (e(1, 0) * e(2, 2) - e(1, 2) * e(2, 0)) + e(0, 2) * (e(1, 0) * e(2, 1) - e(1, 1) * e(2, 0))
    };
    let mut det = 0.0;
    for c in 0..4 {
        det += a[c] * minor(0, c) * if c % 2 == 0 { 1.0 } else { -1.0 };
    }
    for r in 0..4 {
        for c in 0..4 {
            let sign = if (r + c) % 2 == 0 { 1.0 } else { -1.0 };
            inv[c * 4 + r] = sign * minor(r, c) / det;
        }
    }
    std::array::from_fn(|r| std::array::from_fn(|c| inv[r * 4 + c] as f32))
}

/// The direction toward the light that casts the shadows: the
/// timecycle's sun or moon, else the fixed sun.
fn light_direction(frame: &Frame) -> [f32; 3] {
    if let Some(sun) = frame.sun {
        return sun;
    }
    match &frame.daylight {
        Some(conditions) => super::air::direct(conditions, frame.eye[2]).toward,
        None => {
            let sun = vg_content::raster::SUN;
            let length = (sun[0] * sun[0] + sun[1] * sun[1] + sun[2] * sun[2]).sqrt();
            sun.map(|v| v / length)
        }
    }
}

/// The light of the frame: the fixed day or night, or the timecycle's
/// direct light in lux with the exposure the GPU puts in its place
/// (`atmosphere.rs`) and the sky's light in the view's own cubes.
fn daylight_of(frame: &Frame) -> Daylight {
    let Some(conditions) = &frame.daylight else {
        return if frame.night { NIGHT } else { DAY };
    };
    let direct = super::air::direct(conditions, frame.eye[2]);
    Daylight { sun: 1.0, colour: direct.light, sky: 1.0, exposure: 1e-4 }
}

/// The frame's values for the program (`FrameUniforms`); `rooms` the
/// rooms the rooms' buffer holds.
/// `traced`: the colour pass reads the ray-traced shadows' mask.
fn frame_bytes(frame: &Frame, cascades: &[Cascade], switches: [f32; 4], (size, rooms): ([u32; 2], u32), (occlusion, traced, reflected): (f32, bool, bool)) -> Vec<u8> {
    let sun = light_direction(frame);
    let mut floats: Vec<f32> = columns(&reversed(&frame.clip)).collect();
    for k in 0..CASCADES as usize {
        let m = cascades.get(k).map_or([[0.0; 4]; 4], |c| c.matrix);
        floats.extend(columns(&m));
    }
    let light = daylight_of(frame);
    floats.extend([frame.eye[0], frame.eye[1], frame.eye[2], light.exposure]);
    floats.extend([sun[0], sun[1], sun[2], light.sun]);
    floats.extend([light.colour[0], light.colour[1], light.colour[2], light.sky]);
    let far = |k: usize| cascades.get(k).map_or(f32::MAX, |c| c.far);
    floats.extend([far(0), far(1), far(2), cascades.len() as f32]);
    floats.extend(switches);
    floats.extend([size[0] as f32, size[1] as f32, 1.0 / size[0] as f32, 1.0 / size[1] as f32]);
    let f = frame.axes[2];
    floats.extend([f[0], f[1], f[2], occlusion]);
    let lights = frame.lights.len().min(device::MAX_LIGHTS as usize);
    let indoor_sky = if frame.daylight.is_some() { INDOOR_SKY } else { 1.0 };
    floats.extend([frame.lit_by.min(lights as u32) as f32, lights as f32, light_scale(frame), indoor_sky]);
    floats.extend(frame.wind.floats());
    floats.extend([f32::from(u8::from(frame.night)), f32::from(u8::from(traced)), f32::from(u8::from(reflected)), 0.0]);
    floats.extend([rooms as f32, 0.0, frame.wetness[0], frame.wetness[1]]);
    floats.extend(sea_of(&frame.wind));
    bytes_of(&floats).to_vec()
}

/// The sea the frame's wind raises (`SeaState` of `wind.wgsl`).
fn sea_of(wind: &crate::wind_table::WindTable) -> [f32; crate::ocean::SEA_FLOATS] {
    crate::ocean::sea_floats(&wind.sea, [wind.direction[0], wind.direction[1]])
}

/// What the lights' colours (`lamps.rs`: candela) are multiplied by: 1
/// under the timecycle (its light is in lux and cd/m²), else
/// [`FIXED_LIGHT_SCALE`].
fn light_scale(frame: &Frame) -> f32 {
    if frame.daylight.is_some() { 1.0 } else { FIXED_LIGHT_SCALE }
}

/// The emissive materials' scale: lit or not under the fixed day and
/// night, under the timecycle candela per square metre per unit of the
/// material's emissive colour times its multiplier, always on (the sun
/// outshines them by day), times the timecycle's emissive scale.
fn emissive_scale(frame: &Frame, lamps: bool) -> f32 {
    match &frame.daylight {
        Some(conditions) => EMISSIVE_NITS * conditions.emissive,
        None => f32::from(u8::from(lamps)),
    }
}

/// The atmosphere's uniforms for `frame` under `conditions` (`air.rs`).
fn air_floats(conditions: &vg_content::timecycle::Conditions, frame: &Frame, cascades: &[Cascade], size: [u32; 2], number: u32) -> Vec<f32> {
    let unclip: Vec<f32> = columns(&inverse(&reversed(&frame.clip))).collect();
    let unclip: [f32; 16] = unclip.try_into().unwrap_or([0.0; 16]);
    let clip: Vec<f32> = columns(&reversed(&frame.clip)).collect();
    let clip: [f32; 16] = clip.try_into().unwrap_or([0.0; 16]);
    let view = super::air::View { eye: frame.eye, forward: frame.axes[2], unclip: &unclip, clip: &clip, size, cascades, number, sea: frame.sea, quads: !frame.water.is_empty(), wind: (&frame.wind, &sea_of(&frame.wind)) };
    super::air::air_floats(conditions, &view)
}

/// Writes the rooms' light of `frame` into `buffer` (with the timecycle's
/// direct light for the bounce, from the way it is set by hand if it
/// is, as it is shaded and casts its shadows); the rooms it holds.
fn write_rooms(queue: &wgpu::Queue, buffer: &wgpu::Buffer, frame: &Frame) -> u32 {
    let direct = frame.daylight.as_ref().map(|c| super::air::direct(c, frame.eye[2])).map(|d| (light_direction(frame), d.light));
    let lamps = super::rooms::lamp_power(&frame.lights, (light_scale(frame), crate::gui::lamps::ROOM_STEP), frame.rooms.len());
    let (vectors, rooms) = super::rooms::vectors(&frame.rooms, (direct, &lamps), device::ROOM_VECTORS as usize);
    if !vectors.is_empty() {
        queue.write_buffer(buffer, 0, bytes_of(vectors.as_flattened()));
    }
    rooms
}

/// The sun for `frame`'s ray-traced shadows, out to the cascades' range.
fn ray_sun(frame: &Frame) -> raytrace::Sun {
    let unclip: Vec<f32> = columns(&inverse(&reversed(&frame.clip))).collect();
    let toward = light_direction(frame);
    let length = (toward[0] * toward[0] + toward[1] * toward[1] + toward[2] * toward[2]).sqrt().max(1e-6);
    raytrace::Sun { unclip: unclip.try_into().unwrap_or([0.0; 16]), eye: frame.eye, toward: toward.map(|v| v / length), reach: frame.shadow_range.max(1.0) }
}

/// The ambient occlusion's values (`Params` of `ssao.wgsl`).
fn occlusion_bytes(frame: &Frame, size: [u32; 2], number: u32) -> Vec<u8> {
    let clip = reversed(&frame.clip);
    let mut floats: Vec<f32> = columns(&inverse(&clip)).collect();
    floats.extend(columns(&clip));
    floats.extend([frame.occlusion_radius, (number % 64) as f32, size[0] as f32, size[1] as f32]);
    bytes_of(&floats).to_vec()
}

/// The pipeline of a draw: `(points, pass, grown shadow)`, grown strands
/// casting by depth alone (`hair_vis.rs`).
fn pipeline_for(shared: &Shared, (points, kind, grown_shadow): (bool, Pass, bool)) -> &wgpu::RenderPipeline {
    if grown_shadow {
        return &shared.hair_vis.shadow;
    }
    if points { shared.points.get(kind) } else { shared.full.get(kind) }
}

/// The pass a part is drawn in when `kind` is asked, if it is drawn
/// there: a model of points alone has no normals (always drawn flat) and
/// no depth or shadow pass, nor has glass a shadow; hair cards write
/// their depth in their own solid pass.
fn pass_for(kind: Pass, part: &Part, points: bool, frame: &Frame) -> Option<Pass> {
    let see_through = matches!(part.look.family, Family::Glass | Family::Decal | Family::Lens);
    match kind {
        Pass::Depth | Pass::Shadow if points => None,
        Pass::Shadow if see_through => None,
        // Grass casts no cascade shadows (none drawn in the title's
        // captured frames: the evaluator's feed 43).
        Pass::Shadow if part.look.flora.is_some_and(|f| f.program == vg_content::look::flora::Program::Grass) => None,
        Pass::Depth if part.look.strands => None,
        _ if hair::drawn_through_visibility(kind, part.look.grown, frame) => None,
        Pass::Depth | Pass::Shadow => Some(kind),
        _ if frame.wire => Some(Pass::Wire),
        _ if frame.flat || points => Some(Pass::Flat),
        Pass::Opaque if part.look.strands => Some(Pass::Hair),
        Pass::Blended if part.look.flora.is_some_and(|f| f.transmits()) => Some(Pass::Transmit),
        _ => Some(kind),
    }
}

/// The uniform buffer of a material's layer values.
fn uber_buffer(device: &wgpu::Device, key: &MaterialKey) -> wgpu::Buffer {
    let values: Vec<u8> = key.uber.as_flattened().iter().flat_map(|v| v.to_le_bytes()).collect();
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("layers"), contents: &values, usage: wgpu::BufferUsages::UNIFORM })
}

/// The sun's shadow cascades over what `frame` sees.
fn frame_cascades(frame: &Frame) -> Vec<Cascade> {
    let view = shadow::View {
        eye: frame.eye,
        axes: frame.axes,
        tan_half: frame.tan_half,
        aspect: frame.aspect,
        near: frame.near,
        first: frame.shadow_first,
        range: frame.shadow_range,
    };
    shadow::cascades(&view, light_direction(frame))
}

/// The frame's draws in each cascade: (key, first, count) into the
/// instances appended to the frame's after them, and those instances.
fn cascade_draws(frame: &Frame, cascades: &[Cascade], models: &super::IdMap<GpuModel>) -> (Vec<Vec<Run>>, Vec<f32>) {
    let base = frame.instances.len() / INSTANCE;
    let mut extra = Vec::new();
    let mut all = Vec::new();
    for cascade in cascades {
        let mut draws = Vec::new();
        for run in &frame.draws {
            if models.get(&run.key).is_none_or(|m| m.stride == FLAT_VERTEX) {
                continue;
            }
            let start = (base + extra.len() / INSTANCE) as u32;
            for i in run.placements() {
                let s = frame.spheres.get(i as usize).copied().unwrap_or([0.0, 0.0, 0.0, f32::MAX]);
                // A caster smaller than a few of the cascade's texels
                // leaves no shadow worth drawing it again for.
                let visible = s[3] >= cascade.half * 0.01;
                if visible && shadow::reaches(cascade, [s[0], s[1], s[2]], s[3]) {
                    extra.extend_from_slice(&frame.instances[i as usize * INSTANCE..(i as usize + 1) * INSTANCE]);
                }
            }
            let n = (base + extra.len() / INSTANCE) as u32 - start;
            if n > 0 {
                draws.push(Run { first: start, count: n, ..*run });
            }
        }
        all.push(draws);
    }
    (all, extra)
}

/// A rectangle of the screen from -1 to 1 (x from the left, y from the
/// bottom) as a scissor of a target of `size` pixels: its left, top,
/// width and height, at least a pixel, within the target.
fn scissor(rect: [f32; 4], size: [u32; 2]) -> (u32, u32, u32, u32) {
    let [width, height] = size.map(|s| s.max(1));
    let x = |v: f32| ((v.clamp(-1.0, 1.0) + 1.0) * 0.5 * width as f32).round() as u32;
    let y = |v: f32| ((1.0 - v.clamp(-1.0, 1.0)) * 0.5 * height as f32).round() as u32;
    let (left, top) = (x(rect[0]).min(width - 1), y(rect[3]).min(height - 1));
    let (right, bottom) = (x(rect[2]).clamp(left + 1, width), y(rect[1]).clamp(top + 1, height));
    (left, top, right - left, bottom - top)
}

/// Where the sea is drawn this frame: its height, and its instance.
struct SeaDraw {
    level: f32,
    first: u32,
}

/// The sea's instance: its square under the eye at `level`, a grey
/// colour, whole, palette row 0, no tint.
fn sea_instance(frame: &Frame, level: f32) -> [f32; INSTANCE] {
    let r = SEA_REACH;
    let grey = crate::gui::view3d::packed_colour([0.7, 0.7, 0.7, 1.0]);
    [r, 0.0, 0.0, frame.eye[0], 0.0, r, 0.0, frame.eye[1], 0.0, 0.0, 1.0, level, grey, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
}

impl Gpu {
    /// Puts the sea's model (a square of side 2, flat, facing up) on the
    /// GPU if it is not there.
    fn ensure_sea(&mut self, device: &wgpu::Device) {
        if self.models.contains_key(&SEA) {
            return;
        }
        let mut mesh = vg_content::mesh::Mesh::plain(vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [-1.0, 1.0, 0.0], [1.0, 1.0, 0.0]], vec![[0, 1, 2], [2, 1, 3]]);
        mesh.normals = vec![[0.0, 0.0, 1.0]; 4];
        let model = vg_content::scene::Loaded { parts: vec![vg_content::scene::Part { mesh, material: 0 }], ..Default::default() };
        let look = vg_content::look::Look { family: Family::Water, ..Default::default() };
        let gpu = Self::upload_model(device, &CpuModel::new(&model, &[look]));
        self.models.insert(SEA, gpu);
    }

    fn upload_texture(device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &Shared, image: &Image) -> (wgpu::TextureView, wgpu::TextureView) {
        let (width, height) = (image.width.max(1), image.height.max(1));
        // A picture wider than the device takes (a tint palette of 128
        // rows is 8,194 texels in one row) is drawn without it rather than
        // ending the program.
        if width.max(height) > device.limits().max_texture_dimension_2d {
            return (shared.blank.clone(), shared.blank.clone());
        }
        let levels = 32 - width.max(height).leading_zeros();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("material"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
        });
        let write = |level: u32, image: &Image| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &image.rgba,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * image.width), rows_per_image: Some(image.height) },
                wgpu::Extent3d { width: image.width, height: image.height, depth_or_array_layers: 1 },
            );
        };
        write(0, image);
        if cuts_holes(image) {
            for (n, mip) in coverage_mips(image).iter().enumerate().take(levels as usize - 1) {
                write(n as u32 + 1, mip);
            }
        } else {
            shared.make_mips(device, encoder, &texture);
        }
        let srgb = texture.create_view(&wgpu::TextureViewDescriptor { format: Some(wgpu::TextureFormat::Rgba8UnormSrgb), ..Default::default() });
        (texture.create_view(&wgpu::TextureViewDescriptor::default()), srgb)
    }

    fn upload_model(device: &wgpu::Device, model: &CpuModel) -> GpuModel {
        let buffer = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| {
            // An empty model still gets a buffer the size of a vertex.
            let contents = if contents.is_empty() { &[0u8; 64][..] } else { contents };
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage })
        };
        GpuModel {
            stride: model.stride,
            vertices: buffer("vertices", bytes_of(&model.vertices), wgpu::BufferUsages::VERTEX | super::raytrace::model_usages(device)),
            indices: buffer("indices", bytes_of(&model.indices), wgpu::BufferUsages::INDEX | super::raytrace::model_usages(device)),
            parts: model.parts.clone(),
            bytes: model.bytes(),
            level_distances: model.level_distances.clone(),
        }
    }

    /// Moves waiting models and textures to the GPU, a bounded amount.
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &Shared) {
        if let Some(atlas) = self.waiting_detail.take() {
            self.detail = Some(super::upload_atlas(device, queue, &atlas));
            self.materials.clear();
        }
        let mut budget = UPLOAD_PER_FRAME as isize;
        let started = std::time::Instant::now();
        let time_left = || started.elapsed() < UPLOAD_TIME;
        while budget > 0 && time_left() && !self.waiting_textures.is_empty() {
            let (id, image) = self.waiting_textures.remove(0);
            // A picture wider or taller than the device takes is fitted to
            // it (a tint palette's strip folded into its rows, others
            // halved) rather than failing the frame.
            let image = super::fit_to(image, device.limits().max_texture_dimension_2d);
            let bytes = image.rgba.len() * 4 / 3;
            budget -= bytes as isize;
            crate::gui::frames::uploaded(bytes);
            let (view, srgb) = Self::upload_texture(device, queue, encoder, shared, &image);
            self.texture_bytes += bytes;
            if let Some(old) = self.textures.insert(id, GpuTexture { view, srgb, bytes, stream: None, cube: false }) {
                self.texture_bytes -= old.bytes;
                self.materials.clear();
            }
        }
        self.upload_plain(device, queue, &mut budget, started);
        self.upload_cubes(device, queue, &mut budget, started);
        while budget > 0 && time_left() && !self.waiting_models.is_empty() {
            let (key, model) = self.waiting_models.remove(0);
            budget -= model.bytes() as isize;
            crate::gui::frames::uploaded(model.bytes());
            let model = Self::upload_model(device, &model);
            self.model_bytes += model.bytes;
            self.ray.forget(key);
            self.ray.add(key, model.level_distances.len());
            if let Some(old) = self.models.insert(key, model) {
                self.model_bytes -= old.bytes;
                let unused = self.uses.remove(super::uses::looks(&old.parts));
                self.drop_textures(&unused);
            }
        }
    }

    /// The textures a part is drawn with, by the ids of those on the GPU
    /// (0 where none is bound), and its flags for the program.
    fn bound(&self, part: &Part, frame: &Frame, studio: bool) -> (MaterialKey, u32) {
        let on = |id: Option<u64>| id.filter(|_| frame.textured && !frame.wire).filter(|&id| self.bindable(id));
        let mut ids = part.look.slots().map(on);
        if ids[0].is_none() {
            (ids[1], ids[2]) = (None, None);
        }
        if !studio {
            ids[3..].fill(None);
        }
        // A four-layer material draws by its layers where its first
        // layer's colour is there.
        let uber = part.look.uber.filter(|_| ids[9].is_some());
        // A height-blended decal keeps its height texture in the mask's
        // slot.
        let height = part.look.height_blend.filter(|_| uber.is_none() && ids[0].is_some() && ids[HEIGHT_SLOT].is_some());
        // A two-layer material keeps its masks in the surface maps' and the
        // mask's slots.
        let masks = part.look.layer_masks.filter(|_| uber.is_none() && ids[1].is_some());
        if uber.is_none() {
            let kept = KeptSlots {
                height: height.is_some(),
                masks: masks.is_some(),
                layer_material: ids[1].is_some(),
                room: part.look.room.is_some(),
                lobe: part.look.lobe.is_some(),
                lettering: part.look.lettering.is_some(),
                vehicle: part.look.vehicle_paint > 0,
            };
            for (slot, id) in ids.iter_mut().enumerate().skip(9) {
                if !kept.keeps(slot) {
                    *id = None;
                }
            }
        }
        // Slot n sets bit n, but the palette's (slot 8) is bit 9: bit 8
        // marks hair cards.
        let flags = ids.iter().take(9).enumerate().fold(0u32, |f, (slot, id)| f | (u32::from(id.is_some()) << if slot == 8 { 9 } else { slot }));
        let flags = flags | u32::from(part.look.strands) << 8;
        // Bit 10: the colour is read through the tint palette by rows.
        let garment = part.look.palette_rows.is_some() && ids[0].is_some() && ids[8].is_some();
        let flags = flags | u32::from(garment) << 10;
        // Bit 11: the four layers (slots 9 on), which give the colour,
        // the normal and the roughness the plain path takes (bits 0, 3, 4).
        let flags = flags | if uber.is_some() { 1 << 11 | 1 << 0 | 1 << 3 | 1 << 4 } else { 0 };
        // Bit 23: the four layers' parallax (a depth stated: its values
        // fifteenth and sixteenth).
        let flags = flags | u32::from(uber.is_some_and(|u| u.values[14] != [0; 4])) << 23;
        // Bit 12: a dirt shader's dirt (its values where the layers' are).
        let dirt = part.look.dirt_values.filter(|_| uber.is_none() && ids[2].is_some());
        let flags = flags | u32::from(dirt.is_some()) << 12;
        // Bit 13: holes cut by the colour's alpha.
        let flags = flags | u32::from(cut_by_alpha(&part.look)) << 13;
        let mut values = uber.map(|u| u.values).or(dirt).unwrap_or_default();
        let flags = flags | if uber.is_none() { program_or_extras(&part.look, &ids, self.detail.is_some(), dirt.is_some(), &mut values) } else { 0 };
        // A two-layer material's second material map, marked bound in the
        // blend's row's fourth value (`families/world.wgsl`'s
        // `layer_has_material`).
        if uber.is_none() && ids[LAYER_MATERIAL_SLOT].is_some() {
            values[2][3] = 1.0f32.to_bits();
        }
        // A tree imposter's card: its tree's sphere, once its atlas is made.
        self.imposters.values(&part.look, &mut values);
        // Bit 31: a vehicle's or weapon's material (`families/vehicle.wgsl`),
        // its values in rows 0 to 2 (where a dirt shader's and a two-layer
        // blend's would be: those are not drawn on it).
        let flags = match part.look.vehicle.filter(|_| uber.is_none()) {
            Some(vehicle) => vehicle_values(&vehicle, flags, &mut values),
            None => flags,
        };
        let is_cube = |id: u64| frame.textured && !frame.wire && studio && self.textures.get(&id).is_some_and(|t| t.cube);
        let key = MaterialKey { ids: ids.map(|id| id.unwrap_or(0)), uber: values, cubes: super::cubes::bound_cubes(part.look.cubes, is_cube) };
        (key, flags)
    }

    /// Tells the imposters which cards `frame` draws and how near, and
    /// drops the atlases past their budget with their imposter models
    /// (`imposter.rs`).
    fn note_imposters(&mut self, frame: &Frame) {
        for &Run { key, first, count, .. } in &frame.draws {
            let Some(model) = self.models.get(&key) else {
                continue;
            };
            let Some(part) = model.parts.first().filter(|p| p.look.flora.is_some_and(|f| f.program == vg_content::look::flora::Program::Imposter)) else {
                continue;
            };
            let nearest = (first..first + count)
                .map(|n| {
                    let m = &frame.instances[n as usize * INSTANCE..][..12];
                    ((m[3] - frame.eye[0]).powi(2) + (m[7] - frame.eye[1]).powi(2) + (m[11] - frame.eye[2]).powi(2)).sqrt()
                })
                .fold(f32::MAX, f32::min);
            self.imposters.drawn(&part.look, nearest);
        }
        let (cards, ids) = self.imposters.trim();
        if !cards.is_empty() {
            self.materials.retain(|bound| !ids.iter().any(|&id| bound.binds(id)));
            self.evicted.extend(cards);
        }
    }

    /// Whether the texture `id` is there to bind in a material's plain
    /// slots: one on the GPU (not a cube map) or a tree imposter's atlas.
    fn bindable(&self, id: u64) -> bool {
        self.textures.get(&id).is_some_and(|t| !t.cube) || self.imposters.has(id)
    }

    /// Makes the bind groups of the material in slot `slot`, the whole one
    /// and its cut group (`materials.rs`), where they are not made yet.
    fn material(&mut self, device: &wgpu::Device, shared: &Shared, slot: u32) {
        if let Some((cut, key)) = self.materials.unmade_cut(slot) {
            let uber = uber_buffer(device, &key);
            let entries = [
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(self.texture_view(shared, key.ids[0], device::SRGB_SLOTS[0])) },
                wgpu::BindGroupEntry { binding: device::MATERIAL_TEXTURES, resource: uber.as_entire_binding() },
            ];
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("cut"), layout: &shared.cut_layout, entries: &entries });
            self.materials.set_cut(cut, bind);
        }
        let Some(key) = self.materials.unmade(slot) else {
            return;
        };
        let views: Vec<&wgpu::TextureView> = key.ids.iter().zip(device::SRGB_SLOTS).map(|(&id, srgb)| self.texture_view(shared, id, srgb)).collect();
        let uber = uber_buffer(device, &key);
        let mut entries: Vec<wgpu::BindGroupEntry> =
            views.iter().enumerate().map(|(k, view)| wgpu::BindGroupEntry { binding: k as u32, resource: wgpu::BindingResource::TextureView(view) }).collect();
        entries.push(wgpu::BindGroupEntry { binding: device::MATERIAL_TEXTURES, resource: uber.as_entire_binding() });
        let detail = self.detail.as_ref().unwrap_or(&shared.blank_array);
        entries.push(wgpu::BindGroupEntry { binding: device::DETAIL_BINDING, resource: wgpu::BindingResource::TextureView(detail) });
        // The cube maps: a colour one read as sRGB, a light one as it is.
        for (k, (&id, binding)) in key.cubes.iter().zip(device::CUBE_BINDINGS).enumerate() {
            let view = self.textures.get(&id).filter(|t| t.cube).map_or(&shared.blank_cube, |t| if k == 0 { &t.srgb } else { &t.view });
            entries.push(wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) });
        }
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("material"), layout: &shared.material_layout, entries: &entries });
        self.materials.set(slot, bind);
    }

    /// What the parts' materials are worked out under (`materials.rs`).
    fn materials_under(&self, frame: &Frame, studio: bool) -> super::materials::Under {
        super::materials::Under {
            changes: [self.models.changes(), self.textures.changes(), self.imposters.changes()],
            switches: [frame.textured, frame.wire, studio, self.detail.is_some()],
        }
    }

    /// `draws` in the order of their cut groups (`materials.rs`), for a
    /// pass whose result does not hang on the order (depth, shadows):
    /// each group is then set once.
    fn by_cut(&self, draws: &[Draw]) -> Vec<Draw> {
        let mut sorted = draws.to_vec();
        sorted.sort_by_key(|d| (self.materials.cut(d.material), d.key));
        sorted
    }

    /// The view a material binds for the texture `id` (read as sRGB or as
    /// it is): one on the GPU, a tree imposter's atlas, or the white texel.
    fn texture_view<'a>(&'a self, shared: &'a Shared, id: u64, srgb: bool) -> &'a wgpu::TextureView {
        self.textures.get(&id).map(|t| if srgb { &t.srgb } else { &t.view }).or_else(|| self.imposters.view(id)).unwrap_or(&shared.blank)
    }

    /// The tint a part is drawn with: (rgb, whether it applies).
    fn tint(&self, part: &Part, frame: &Frame) -> [f32; 4] {
        if frame.wire {
            return [0.12, 0.12, 0.12, 0.0];
        }
        if part.look.tint != tint::NONE {
            let [r, g, b] = self.shading.tints[usize::from(part.look.tint).min(tint::COUNT - 1)];
            return [r, g, b, 1.0];
        }
        [0.78, 0.78, 0.78, 0.0]
    }

    /// What `frame` draws, part by part: the solid parts (and hair's solid
    /// pass), and the blended ones: the decals first in their models'
    /// order, then the rest farthest first.
    fn plan(&mut self, frame: &Frame, studio: bool) -> (Vec<Draw>, Vec<Draw>) {
        self.materials.begin_frame();
        let mut materials = std::mem::take(&mut self.materials);
        let planned = self.plan_with(frame, studio, &mut materials);
        self.materials = materials;
        planned
    }

    fn plan_with(&self, frame: &Frame, studio: bool, materials: &mut super::materials::Materials) -> (Vec<Draw>, Vec<Draw>) {
        let mut solid = Vec::new();
        let mut blended: Vec<(f32, Draw)> = Vec::new();
        // Decals keep their models' order, the title's (it lays them in its
        // G-buffer pass as submitted, before anything see-through): sorted
        // by their centres' distance, a shield laid after the numbers
        // painted on it covered them wherever its centre came nearer.
        let mut decals = Vec::new();
        let clipped_from = frame.outside_clip.map_or(usize::MAX, |(_, from)| from);
        let under = self.materials_under(frame, studio);
        for (d, &Run { key, first, count, level }) in frame.draws.iter().enumerate() {
            let Some(model) = self.models.get(&key) else {
                continue;
            };
            for (n, part) in model.parts.iter().enumerate().filter(|(_, part)| part.level == level) {
                let (material, flags) = materials.part(under, (key, n), || self.bound(part, frame, studio));
                let draw = Draw { key, part: n, first, count, material, flags, clipped: d >= clipped_from };
                if studio && part.look.family == Family::Decal {
                    decals.push(draw);
                    continue;
                }
                if studio && part.look.family.blended() {
                    let row = |r: usize| &frame.instances[first as usize * INSTANCE + r * 4..][..4];
                    let at: [f32; 3] = std::array::from_fn(|r| {
                        let m = row(r);
                        m[0] * part.centre[0] + m[1] * part.centre[1] + m[2] * part.centre[2] + m[3]
                    });
                    blended.push(((0..3).map(|i| (at[i] - frame.eye[i]).powi(2)).sum::<f32>(), draw));
                    if part.look.family != Family::Hair {
                        continue;
                    }
                }
                solid.push(draw);
            }
        }
        // The farthest first; a long list is drawn as it comes (sorting it
        // each frame would cost more than it shows).
        if blended.len() <= 4096 {
            blended.sort_by(|a, b| b.0.total_cmp(&a.0));
        }
        decals.extend(blended.into_iter().map(|(_, d)| d));
        (solid, decals)
    }

    /// The parts of the models a cascade holds, as draws.
    fn shadow_draws(&mut self, lists: &[Vec<Run>], frame: &Frame, studio: bool) -> Vec<Vec<Draw>> {
        let mut materials = std::mem::take(&mut self.materials);
        let draws = self.shadow_draws_with(lists, frame, studio, &mut materials);
        self.materials = materials;
        // In the order of their cut groups: each is then set once.
        draws.iter().map(|list| self.by_cut(list)).collect()
    }

    fn shadow_draws_with(&self, lists: &[Vec<Run>], frame: &Frame, studio: bool, materials: &mut super::materials::Materials) -> Vec<Vec<Draw>> {
        let under = self.materials_under(frame, studio);
        lists
            .iter()
            .map(|list| {
                let mut out = Vec::new();
                for &Run { key, first, count, level } in list {
                    let Some(model) = self.models.get(&key) else {
                        continue;
                    };
                    for (n, part) in model.parts.iter().enumerate().filter(|(_, part)| part.level == level) {
                        let (material, flags) = materials.part(under, (key, n), || self.bound(part, frame, studio));
                        out.push(Draw { key, part: n, first, count, material, flags, clipped: false });
                    }
                }
                out
            })
            .collect()
    }

    /// Records `draws` into `pass` as `kind` (a shadow pass's cascade in
    /// `cascade`); the triangles drawn. A state already set (the
    /// pipeline, the model's buffers, the textures, the part's values) is
    /// not set again: a frame of the world draws tens of thousands of
    /// parts, and each change costs the window's thread.
    fn record(&self, pass: &mut wgpu::RenderPass, shared: &Shared, frame: &Frame, draws: &[Draw], kind: Pass, cascade: u32) -> u64 {
        let mut triangles = 0;
        let mut bound_model = None;
        let mut bound_pipeline: Option<(bool, Pass, bool)> = None;
        let mut bound_material = None;
        let mut bound_values = None;
        let mut bound_scissor = false;
        for d in draws {
            let Some(model) = self.models.get(&d.key) else {
                continue;
            };
            let part = &model.parts[d.part];
            let points = model.stride == FLAT_VERTEX;
            let Some(kind) = pass_for(kind, part, points, frame) else {
                continue;
            };
            let wanted = (points, kind, kind == Pass::Shadow && part.look.grown);
            if bound_pipeline != Some(wanted) {
                pass.set_pipeline(pipeline_for(shared, wanted));
                bound_pipeline = Some(wanted);
            }
            if bound_model != Some(d.key) {
                pass.set_vertex_buffer(0, model.vertices.slice(..));
                pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint32);
                bound_model = Some(d.key);
            }
            self.bind_material(pass, d.material, kind, &mut bound_material);
            let number = match kind {
                Pass::Blended | Pass::Transmit => 1,
                Pass::Shadow => cascade,
                _ => 0,
            };
            // Bits 24 to 31 of the last word: a vehicle part's slot map
            // plus one (`families/vehicle_paint.wgsl`; bits 16 to 23 are
            // a hair part's slot, `draw/hair.rs`).
            let words = [part.look.family as u32, d.flags, number, u32::from(frame.wire) | u32::from(part.look.stack) << 8 | u32::from(part.look.vehicle_paint) << 24];
            let values = part_bytes(self.tint(part, frame), part.look.values.floats(), words, lamp_switched(more_values(part), part, self.shading.lamps));
            if bound_values != Some(values) {
                pass.set_immediates(0, &values);
                bound_values = Some(values);
            }
            if d.clipped != bound_scissor && kind != Pass::Shadow {
                self.cut_to(pass, frame, d.clipped);
                bound_scissor = d.clipped;
            }
            pass.draw_indexed(part.first..part.first + part.count, 0, d.first..d.first + d.count);
            triangles += u64::from(part.count / 3) * u64::from(d.count);
        }
        if bound_scissor {
            self.cut_to(pass, frame, false);
        }
        triangles
    }

    /// Sets the material of slot `slot` for a draw of `kind` in `pass`,
    /// unless it is `bound` already: the depth and shadow passes bind its
    /// cut group (`materials.rs`), the others the whole one.
    fn bind_material(&self, pass: &mut wgpu::RenderPass, slot: u32, kind: Pass, bound: &mut Option<u32>) {
        let cut = matches!(kind, Pass::Depth | Pass::Shadow);
        let wanted = if cut { self.materials.cut(slot) } else { slot };
        if *bound == Some(wanted) {
            return;
        }
        let bind = if cut { self.materials.cut_bind(slot) } else { self.materials.bind(slot) };
        if let Some(bind) = bind {
            pass.set_bind_group(1, bind, &[]);
            *bound = Some(wanted);
        }
    }

    /// Cuts what `pass` draws next to the part of the screen the world
    /// about an interior is seen through (`clipped`), or lets it draw over
    /// the whole view again.
    fn cut_to(&self, pass: &mut wgpu::RenderPass, frame: &Frame, clipped: bool) {
        let Some(view) = &self.view else {
            return;
        };
        let [width, height] = view.size;
        let (x, y, w, h) = match frame.outside_clip.filter(|_| clipped) {
            Some((rect, _)) => scissor(rect, view.size),
            None => (0, 0, width, height),
        };
        pass.set_scissor_rect(x, y, w, h);
    }

    /// The shadow cascades' passes.
    fn shadow_passes(&self, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, view: &ViewTargets, draws: &[Vec<Draw>]) {
        for (c, list) in draws.iter().enumerate() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view.shadow_layers[c],
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &view.frame_bare, &[]);
            pass.set_vertex_buffer(1, view.instances.slice(..));
            self.record(&mut pass, shared, frame, list, Pass::Shadow, c as u32);
        }
    }

    /// Traces the screen's reflections of `frame` in `view` (`reflect.rs`),
    /// after its depth pass.
    fn trace_reflections(queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, view: &ViewTargets) {
        let clip = reversed(&frame.clip);
        view.reflections.trace(queue, encoder, &shared.reflect, (&clip, &inverse(&clip)), frame.eye, view.frames);
    }

    /// Keeps the frame's picture for the next frame's reflections where
    /// this one `reflected`, else forgets the one kept.
    /// After the colour pass: the atmosphere into the frame's light, the
    /// particle sprites over it, then its exposure.
    fn atmosphere_and_particles(
        atmosphere: &mut super::atmosphere::Atmosphere,
        particles: &mut super::particles::Particles,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        shared: &Shared,
        frame: &Frame,
        view: &ViewTargets,
    ) {
        let targets = super::atmosphere::Targets { size: view.size, resolved: &view.resolved, depth: &view.depth, shadow: &view.shadow_all, compare: &shared.compare };
        atmosphere.after(device, queue, encoder, &shared.atmosphere, &targets, (&frame.water, frame.daylight.as_ref().map(|c| &c.clouds)));
        if let Some(sprites) = atmosphere.sprite_targets(&shared.atmosphere, &targets, &shared.blank) {
            particles.draw(device, queue, encoder, &shared.atmosphere.particles, &sprites, frame);
        }
        atmosphere.expose(device, encoder, &shared.atmosphere, &targets);
    }

    fn keep_for_reflections(&mut self, encoder: &mut wgpu::CommandEncoder, frame: &Frame, reflected: bool) {
        let Some(view) = self.view.as_mut() else {
            return;
        };
        if reflected {
            view.reflections.keep(encoder, &view.resolved_texture, reversed(&frame.clip));
        } else {
            view.reflections.forget();
        }
    }

    /// The depth of what is solid, then the ambient occlusion from it.
    fn depth_and_occlusion(&self, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, view: &ViewTargets, solid: &[Draw], occlusion: bool) {
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &view.frame_bare, &[]);
            pass.set_vertex_buffer(1, view.instances.slice(..));
            self.record(&mut pass, shared, frame, &self.by_cut(solid), Pass::Depth, 0);
        }
        if occlusion {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("occlusion"), timestamp_writes: None });
            let groups = (view.size[0].div_ceil(8), view.size[1].div_ceil(8));
            pass.set_pipeline(&shared.occlusion);
            pass.set_bind_group(0, &view.occlusion_bind, &[]);
            pass.dispatch_workgroups(groups.0, groups.1, 1);
            pass.set_pipeline(&shared.blur);
            pass.set_bind_group(0, &view.blur_bind, &[]);
            pass.dispatch_workgroups(groups.0, groups.1, 1);
        }
    }

    /// The colour pass: the solid parts against the depth pass's depth
    /// (or a depth of their own in the flat and wire modes), then the
    /// blended ones. The triangles drawn.
    /// `keep_depth`: the depth is kept for the passes after (the
    /// atmosphere's).
    fn colour_pass(&self, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, view: &ViewTargets, (solid, blended, grown): (&[Draw], &[Draw], &[Draw]), (depth_pass, keep_depth): (bool, bool)) -> u64 {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("view"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view.colour,
                depth_slice: None,
                resolve_target: Some(&view.resolved),
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Discard },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view.depth,
                depth_ops: Some(wgpu::Operations {
                    load: if depth_pass { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(0.0) },
                    store: if keep_depth { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &view.frame_bind, &[]);
        pass.set_vertex_buffer(1, view.instances.slice(..));
        let solid_triangles = self.record(&mut pass, shared, frame, solid, Pass::Opaque, 0);
        // The grown strands, shaded once a pixel (`draw/hair.rs`).
        self.resolve_grown(&mut pass, shared, frame, view, grown);
        let triangles = solid_triangles + self.record(&mut pass, shared, frame, blended, Pass::Blended, 0);
        // The lights' glows over what is drawn (`vs_glow`); the windows
        // after them are the window pass's.
        let glows = super::windows::first_window(&frame.lights[..frame.lights.len().min(device::MAX_LIGHTS as usize)]) as u32;
        if glows > 0 && !frame.flat && !frame.wire {
            pass.set_pipeline(&shared.glow);
            pass.set_bind_group(0, &view.frame_bind, &[]);
            pass.draw(0..6, 0..glows);
        }
        triangles
    }

    /// The night's window light (`windows.rs`) from the windows among
    /// the frame's lights, against the depth pass's depth (none without
    /// a depth pass): before the colour pass, which reads it; timed
    /// between marks 0 and 1, the colour pass to mark 2.
    fn window_pass(queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, view: &ViewTargets, depth_pass: bool) {
        shared.windows.mark(encoder, 0);
        if depth_pass {
            let lights = &frame.lights[..frame.lights.len().min(device::MAX_LIGHTS as usize)];
            let clip = reversed(&frame.clip);
            let camera = super::windows::Camera { clip, unclip: inverse(&clip), eye: frame.eye, tan_half: frame.tan_half };
            view.windows.draw(queue, encoder, &shared.windows, &camera, super::windows::first_window(lights) as u32..lights.len() as u32);
        }
        shared.windows.mark(encoder, 1);
    }

    /// Writes what the view's passes read of `frame`: its uniforms (with
    /// the cascades and the switches: studio shading, occlusion, the
    /// ray-traced mask, the screen's reflections), the occlusion's, the rooms', the instances (the
    /// frame's, the cascades' `extra` and the sea's), the lights. False
    /// before the view has its targets.
    fn write_frame(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Frame, cascades: &[Cascade], (extra, sea): (&[f32], Option<&SeaDraw>), [studio, occlusion, traced, reflected]: [bool; 4]) -> bool {
        let lamps = self.shading.lights || frame.night;
        let switches = [f32::from(u8::from(studio)), emissive_scale(frame, lamps), self.shading.dirt, f32::from(u8::from(frame.flat))];
        let Some(view) = &mut self.view else {
            return false;
        };
        view.frames = view.frames.wrapping_add(1);
        let rooms = write_rooms(queue, &view.rooms, frame);
        let tint_of = |slot: u8| self.shading.tints[usize::from(slot)];
        view.vehicle_records.write(queue, (tint_of(tint::PRIMARY), tint_of(tint::SECONDARY)), &self.shading.paint, self.shading.dirt);
        queue.write_buffer(&view.frame, 0, &frame_bytes(frame, cascades, switches, (view.size, rooms), (if occlusion { 1.0 } else { 0.0 }, traced, reflected)));
        queue.write_buffer(&view.occlusion, 0, &occlusion_bytes(frame, view.size, view.frames));
        let mut bytes = bytes_of(&frame.instances).to_vec();
        bytes.extend_from_slice(bytes_of(extra));
        if let Some(sea) = sea {
            bytes.extend_from_slice(bytes_of(&sea_instance(frame, sea.level)));
        }
        if bytes.len() as u64 > view.instances.size() {
            view.instances = instance_buffer(device, (bytes.len() as u64).next_power_of_two());
        }
        if !bytes.is_empty() {
            queue.write_buffer(&view.instances, 0, &bytes);
        }
        send_lights(queue, view, frame);
        true
    }

    /// Draws `frame` into the view's targets. The triangles and instances
    /// drawn.
    fn encode(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame) -> (u64, u64) {
        let studio = STUDIO.load(Ordering::Relaxed) && !frame.flat && !frame.wire;
        let lit = studio && frame.tan_half > 0.0;
        let mut laps = super::phases::Laps::start();
        let (solid, blended) = self.plan(frame, studio);
        laps.lap(super::phases::Phase::Plan);
        let cascades = if lit { frame_cascades(frame) } else { Vec::new() };
        let (lists, extra) = cascade_draws(frame, &cascades, &self.models);
        let shadow_draws = self.shadow_draws(&lists, frame, studio);
        laps.lap(super::phases::Phase::Shadows);
        // The sea: drawn first of what is blended, its one instance after
        // the cascades'.
        // Under the timecycle the water quads are shaded by the atmosphere
        // pass instead (`atmosphere.rs`).
        let quads_instead = frame.daylight.is_some() && !frame.water.is_empty();
        let sea = frame.sea.filter(|_| studio && !quads_instead).map(|level| SeaDraw { level, first: ((frame.instances.len() + extra.len()) / INSTANCE) as u32 });
        let mut blended = blended;
        if let Some(sea) = &sea {
            self.ensure_sea(device);
            let material = self.materials.slot(MaterialKey::default());
            blended.insert(0, Draw { key: SEA, part: 0, first: sea.first, count: 1, material, flags: 0, clipped: false });
        }
        for d in solid.iter().chain(&blended).chain(shadow_draws.iter().flatten()) {
            self.material(device, shared, d.material);
        }
        laps.lap(super::phases::Phase::Materials);
        // The ray-traced shadows: the structures built before the passes,
        // the trace after the depth pass (`raytrace.rs`).
        let rays = shared.raytrace.as_ref().filter(|_| lit && !frame.flat && !frame.wire && super::raytrace::RAYTRACE.load(Ordering::Relaxed));
        let watch = rays.and_then(|programs| programs.stopwatch.as_ref());
        if let Some(watch) = watch {
            watch.begin();
        }
        raytrace::stamp(watch, encoder, Span::Structures, false);
        let traced = rays.is_some() && self.ray.prepare(device, encoder, &self.models, frame);
        raytrace::stamp(watch, encoder, Span::Structures, true);
        let occlusion = studio && frame.occlusion_radius > 0.0;
        let reflected = studio && lit && !frame.flat && !frame.wire && super::reflect::REFLECTIONS.load(Ordering::Relaxed);
        if !self.write_frame(device, queue, frame, &cascades, (&extra, sea.as_ref()), [studio, occlusion, traced, reflected]) {
            return (0, 0);
        }
        laps.lap(super::phases::Phase::Writes);
        let Some(view) = &self.view else {
            return (0, 0);
        };
        let depth_pass = !frame.flat && !frame.wire;
        let timed = shared.timer.as_ref().is_some_and(|t| t.begin(encoder));
        // The timecycle's atmosphere: its uniforms and tables first (the
        // exposure handed to the frame's uniforms), its passes after the
        // colour pass.
        let air = frame.daylight.as_ref().filter(|_| lit && depth_pass && view.timecycle_sky).map(|c| air_floats(c, frame, &cascades, view.size, view.frames));
        if let (Some(floats), Some(atmosphere)) = (&air, self.atmosphere.as_mut()) {
            atmosphere.prepare(device, queue, encoder, &shared.atmosphere, floats, &view.frame);
        }
        laps.lap(super::phases::Phase::Atmosphere);
        raytrace::stamp(watch, encoder, Span::Cascades, false);
        if lit {
            self.shadow_passes(encoder, shared, frame, view, &shadow_draws);
        }
        raytrace::stamp(watch, encoder, Span::Cascades, true);
        laps.lap(super::phases::Phase::ShadowPasses);
        if depth_pass {
            self.depth_and_occlusion(encoder, shared, frame, view, &solid, occlusion);
        }
        // The grown strands into the hair's visibility target
        // (`draw/hair.rs`), resolved in the colour pass.
        let grown = self.grown_draws(&solid, frame);
        self.visibility_pass(encoder, shared, frame, view, &grown);
        raytrace::stamp(watch, encoder, Span::Trace, false);
        if let (true, Some(programs), Some(mask)) = (traced, rays, &view.ray_mask) {
            self.ray.trace(device, queue, encoder, programs, (&view.depth, mask, view.size), &ray_sun(frame));
        }
        raytrace::stamp(watch, encoder, Span::Trace, true);
        if let Some(watch) = watch {
            watch.note(self.ray.tally(frame));
            watch.end(encoder);
        }
        if reflected {
            Self::trace_reflections(queue, encoder, shared, frame, view);
        }
        laps.lap(super::phases::Phase::Depth);
        Self::window_pass(queue, encoder, shared, frame, view, depth_pass);
        let triangles = self.colour_pass(encoder, shared, frame, view, (&solid, &blended, &grown), (depth_pass, air.is_some()));
        shared.windows.mark(encoder, 2);
        laps.lap(super::phases::Phase::Colour);
        // The hair blur over the resolved picture (`draw/hair.rs`).
        Self::blur_grown(encoder, shared, frame, view, &grown);
        self.graded = false;
        if let (Some(_), Some(atmosphere)) = (&air, self.atmosphere.as_mut()) {
            Self::atmosphere_and_particles(atmosphere, &mut self.particles, (device, queue), encoder, shared, frame, view);
            self.graded = true;
        }
        self.keep_for_reflections(encoder, frame, reflected);
        laps.lap(super::phases::Phase::After);
        if let Some(timer) = &shared.timer {
            timer.end(encoder, timed);
        }
        let instances = frame.draws.iter().filter(|run| self.models.contains_key(&run.key)).map(|run| u64::from(run.count)).sum();
        (triangles, instances)
    }

    /// Uploads what waits, sizes the targets to `size` pixels and draws
    /// `frame` into them.
    fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, shared: &Shared, frame: &Frame, size: [u32; 2]) {
        // `VG_SHADING=simple` starts with the plain path (to measure it).
        static FROM_ENV: std::sync::Once = std::sync::Once::new();
        FROM_ENV.call_once(|| {
            if std::env::var("VG_SHADING").is_ok_and(|v| v == "simple") {
                STUDIO.store(false, Ordering::Relaxed);
            }
            if std::env::var("VG_REFLECTIONS").is_ok_and(|v| v == "off") {
                super::reflect::REFLECTIONS.store(false, Ordering::Relaxed);
            }
        });
        if self.clear {
            self.drop_all();
        }
        if let Some(timer) = &shared.timer {
            timer.collect(device);
        }
        if let Some(watch) = shared.raytrace.as_ref().and_then(|programs| programs.stopwatch.as_ref()) {
            watch.collect();
        }
        let started = std::time::Instant::now();
        self.drop_evicted();
        self.upload(device, queue, encoder, shared);
        if self.imposters.waiting() {
            let queued: std::collections::HashSet<u64> = self.waiting_textures.iter().map(|(id, _)| *id).chain(self.streaming.waiting_ids()).collect();
            let again = self.imposters.make(device, encoder, shared, &self.textures, &queued);
            self.materials.retain(|bound| !again.iter().any(|&id| bound.binds(id)));
        }
        self.note_imposters(frame);
        crate::gui::frames::note(crate::gui::frames::Part::Upload, started);
        let started = std::time::Instant::now();
        if frame.daylight.is_some() && self.atmosphere.is_none() {
            self.atmosphere = Some(super::atmosphere::Atmosphere::new(device, queue, shared));
        }
        if let Some(atmosphere) = self.atmosphere.as_mut()
            && let Some(stars) = self.waiting_stars.take()
        {
            atmosphere.set_stars(device, queue, &stars);
        }
        if let Some(atmosphere) = self.atmosphere.as_mut()
            && let Some(clouds) = self.waiting_clouds.take()
        {
            atmosphere.set_clouds(device, queue, clouds);
        }
        let timecycle_sky = self.atmosphere.as_ref().filter(|_| frame.daylight.is_some()).map(|a| &a.sky);
        if self.view.as_ref().is_none_or(|v| v.size != size || v.timecycle_sky != timecycle_sky.is_some()) {
            let instances = self.view.take().map(|v| v.instances);
            let mut view = ViewTargets::new(device, shared, size, timecycle_sky);
            if let Some(instances) = instances {
                view.instances = instances;
            }
            self.view = Some(view);
        }
        self.drawn = self.encode(device, queue, encoder, shared, frame);
        self.want(frame, size);
        crate::gui::frames::note(crate::gui::frames::Part::Draw, started);
    }
}

/// The callback that draws one view's frame.
pub struct ViewCallback {
    pub gpu: Arc<Mutex<Gpu>>,
    pub frame: Frame,
    /// The view's size in points.
    pub size: egui::Vec2,
}

impl egui_wgpu::CallbackTrait for ViewCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let (Some(shared), Ok(mut gpu)) = (resources.get::<Shared>(), self.gpu.lock()) else {
            return Vec::new();
        };
        let size = [
            ((self.size.x * screen.pixels_per_point).round() as u32).clamp(1, 8192),
            ((self.size.y * screen.pixels_per_point).round() as u32).clamp(1, 8192),
        ];
        gpu.prepare(device, queue, encoder, shared, &self.frame, size);
        shared.programs.frame_encoded();
        Vec::new()
    }

    fn paint(&self, _info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let (Some(shared), Ok(gpu)) = (resources.get::<Shared>(), self.gpu.lock()) else {
            return;
        };
        if gpu.graded && gpu.atmosphere.as_ref().is_some_and(|a| a.paint(pass, &shared.atmosphere)) {
            return;
        }
        if let Some(view) = &gpu.view {
            pass.set_pipeline(&shared.composite);
            pass.set_bind_group(0, &view.composite, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_part_of_the_screen_becomes_a_scissor_within_the_target() {
        // The upper right quarter of a 200 by 100 target.
        assert_eq!(super::scissor([0.0, 0.0, 1.0, 1.0], [200, 100]), (100, 0, 100, 50));
        // Past the edges: cut to the target; empty: a pixel.
        assert_eq!(super::scissor([-3.0, -3.0, 3.0, 3.0], [200, 100]), (0, 0, 200, 100));
        assert_eq!(super::scissor([0.5, 0.5, 0.5, 0.5], [200, 100]), (150, 25, 1, 1));
    }

    use super::*;

    #[test]
    fn a_matrix_times_its_inverse_is_the_identity() {
        let m = [[1.2, 0.0, 0.3, 4.0], [0.1, 0.9, 0.0, -2.0], [0.0, 0.2, -1.0, 3.0], [0.0, 0.0, 1.0, 0.5]];
        let inv = inverse(&m);
        for r in 0..4 {
            for c in 0..4 {
                let v: f32 = (0..4).map(|k| m[r][k] * inv[k][c]).sum();
                assert!((v - if r == c { 1.0 } else { 0.0 }).abs() < 1e-4, "{r} {c} {v}");
            }
        }
        // The reversed depth: the near plane at 1, the far at 0.
        let r = reversed(&[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 2.0, -1.0], [0.0, 0.0, 1.0, 0.0]]);
        assert_eq!(r[2], [0.0, 0.0, -1.0, 1.0]);
        let bytes = part_bytes([1.0; 4], [0.5; 4], [7, 8, 9, 10], [2.0; 4]);
        assert_eq!(&bytes[32..36], &7u32.to_le_bytes());
    }
}

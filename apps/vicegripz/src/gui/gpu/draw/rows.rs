//! A part's flags and material value rows for the scene program: the
//! allocation table of the flag bits and rows (who owns which), the
//! slots a part without four layers keeps, and the writers of the rows
//! each feature takes (`families/*.wgsl` read them).

use vg_content::look::lobe::Kind;
use vg_content::look::{Family, HEIGHT_SLOT, LAYER_MASK_SLOTS, LAYER_MATERIAL_SLOT, LAYER_NORMAL_SLOT, LETTERING_SLOT, LOBE_TEXTURE_SLOT, ROOM_ATLAS_SLOT};

// Allocation of a part's flag bits (`PartUniforms::flags`) and material
// value rows (`MaterialKey::uber`, `UberValues` in `scene.wgsl`), with
// their owners. Check here before taking one, and add yours.
//
// | bits | what | rows | owner |
// | --- | --- | --- | --- |
// | 0-7, 9 | texture slots 0-8 bound (the palette, slot 8, is bit 9) | - | renderer |
// | 8 | hair cards | - | peds |
// | 10 | a garment's palette rows | - | peds |
// | 11 | the four layers (slots 9 on; the wide normal map slot 23) | 0-21 (the layers' values; 14-15 and 18 the wide normal map's, 16-17 the puddle's and the parallax's, 19-20 the weathering height's scale and bias, 21 the terrain term's switches) | renderer |
// | 12 | a dirt shader's dirt | 0-1 | renderer |
// | 13 | holes cut by the colour's alpha | - | renderer |
// | 14 | a two-layer material's blend (row 2's w, set without the bit: its second layer's material map bound in slot 19) | 2 | renderer |
// | 15 | parallax over the packed map's blue | 3 | renderer |
// | 16 | a decal's height blend | 4-5 | renderer |
// | 17 | a two-layer material's tints | 6 | renderer |
// | 18 | an emissive material's glow colour (w: 1 an unlit glow) | 7 | renderer |
// | - | a two-sided material's back colour, no bit: row 7 without bit 18 (`back_colour`) | 7 | renderer |
// | - | a ground's wetness, no bit: row 5's w 1 without bits 11, 16, 30 or a flora program (`is_ground`) | 5 | renderer |
// | - | a standard-family material's sheen term (the weathering's height), no bit: row 6's w 1 without bits 11, 17, 31 or a flora program (`unflagged_rows`, `families/wet.wgsl`'s `weathering_height`) | 6 | renderer |
// | - | a two-layer material's normals and weight, no bit: row 16's w 1 with bit 1 and without bits 11, 22, 31 (`two_layer_rows`; bit 22's rows, which a two-layer look never takes) | 16-17 | renderer |
// | 19 | the microdetail | 8-11 | renderer |
// | 20 | a blending decal's normal and roughness opacities | 12 | renderer |
// | 21 | a two-layer material's masks | 14-15 | renderer |
// | 22 | a standard-like material's surface terms | 16-17 | renderer |
// | 23 | the four layers' parallax (four-layer parts only) | 16-17 | renderer |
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

/// A two-layer material's rows without a bit (`families/world.wgsl`):
/// its second material map marked bound in the blend's row's fourth value
/// (`layer_has_material`), its normals in row 16 (`layer_normal`): each
/// layer's bumpiness, whether the second normal map is bound, and 1 to
/// mark the rows written; and in row 17's x 1 where its second layer's
/// weight is its share alone (`layer_weight`). Rows 16 and 17 are bit
/// 22's, a standard surface's, which a two-layer look never has.
pub(super) fn two_layer_rows(look: &vg_content::look::Look, ids: &[Option<u64>; vg_content::look::TEXTURE_SLOTS], values: &mut vg_content::look::MaterialValues) {
    if ids[LAYER_MATERIAL_SLOT].is_some() {
        values[2][3] = 1.0f32.to_bits();
    }
    let Some([first, second]) = look.layer_bumpiness.filter(|_| ids[1].is_some() && look.surface.is_none()) else {
        return;
    };
    let bound = if ids[LAYER_NORMAL_SLOT].is_some() { 1.0f32 } else { 0.0 };
    values[16] = [first, second, bound.to_bits(), 1.0f32.to_bits()];
    values[17][0] = if look.layer_share_alone { 1.0f32 } else { 0.0 }.to_bits();
}

/// What a part without four layers keeps in the four-layer slots: a
/// height-blended decal its height texture, a two-layer material its
/// masks and its second layer's material map, an interior its card
/// atlas, a special look its mask, a lettering its font atlas, a
/// vehicle's part its wear masks, dirt and grime maps, the two-layer far
/// terrain its second maps.
pub(super) struct KeptSlots {
    pub(super) height: bool,
    pub(super) masks: bool,
    pub(super) layer_material: bool,
    pub(super) layer_normal: bool,
    pub(super) room: bool,
    pub(super) lobe: bool,
    pub(super) lettering: bool,
    pub(super) vehicle: bool,
    pub(super) terrain: bool,
}

impl KeptSlots {
    pub(super) fn keeps(&self, slot: usize) -> bool {
        (self.height && slot == HEIGHT_SLOT)
            || (self.masks && LAYER_MASK_SLOTS.contains(&slot))
            || (self.layer_material && slot == LAYER_MATERIAL_SLOT)
            || (self.layer_normal && slot == LAYER_NORMAL_SLOT)
            || (self.room && slot == ROOM_ATLAS_SLOT)
            || (self.lobe && slot == LOBE_TEXTURE_SLOT)
            || (self.lettering && slot == LETTERING_SLOT)
            || (self.vehicle && vg_content::look::VEHICLE_MAP_SLOTS.contains(&slot))
            || (self.terrain && vg_content::look::TERRAIN_SECOND_SLOTS.contains(&slot))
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
pub(in super::super) fn cut_by_alpha(look: &vg_content::look::Look) -> bool {
    (look.cutout || matches!(look.family, Family::Foliage | Family::Hair)) && !look.flora.is_some_and(|f| f.cuts())
}

/// The flags and values of a material without four layers: a plant,
/// cable or emissive-layer program (`look::flora`; bits 25 to 28 the
/// program, bit 29 its wind) with its values where the layers' are (it
/// has none of theirs, nor a dirt shader's, nor the extras'), else the
/// extras.
pub(super) fn program_or_extras(look: &vg_content::look::Look, ids: &[Option<u64>; vg_content::look::TEXTURE_SLOTS], detail_ready: bool, dirt: bool, values: &mut vg_content::look::MaterialValues) -> u32 {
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
    // 18: an emissive material's glow colour, its fourth 1 for an unlit
    // glow (`look::Look::glow_alone`).
    if let Some([r, g, b]) = look.emissive_colour {
        put(18, &[(7, [r, g, b, f32::from(u8::from(look.glow_alone)).to_bits()])]);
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
    unflagged_rows(look, flags, values);
    flags
}

/// The rows a part takes without a bit of its own, where the extras
/// `flags` leave them free (the shaders tell them by their values).
fn unflagged_rows(look: &vg_content::look::Look, flags: u32, values: &mut vg_content::look::MaterialValues) {
    // A two-sided material's back colour, in the glow colour's row
    // (`families/world.wgsl`'s `back_colour`).
    if let Some(row) = look.back_colour.filter(|_| look.emissive_colour.is_none()) {
        values[7] = row;
    }
    // A ground's wetness values, in a height blend's second row
    // (`families/wet.wgsl`'s `is_ground`): neither a decal nor an
    // interior or lobe takes it.
    if let Some(row) = look.ground_wetness.filter(|_| flags & (1 << 16 | 1 << 30) == 0) {
        values[5] = row;
    }
    // A standard-family material's sheen term, in the two-layer tints'
    // row (`families/wet.wgsl`'s `weathering_height`): a part with tints
    // has two layers and is no standard surface.
    if let Some([scale, bias]) = look.sheen.filter(|_| flags & 1 << 17 == 0) {
        values[6] = [scale, bias, 0, 1.0f32.to_bits()];
    }
}

/// A vehicle's or weapon's values in their rows (`look::vehicle`), and
/// the flags with bit 31 set and the extras whose rows they take cleared.
pub(super) fn vehicle_values(vehicle: &vg_content::look::vehicle::Shading, flags: u32, values: &mut vg_content::look::MaterialValues) -> u32 {
    values[..vehicle.values.len()].copy_from_slice(&vehicle.values);
    for (row, value) in vg_content::look::vehicle::PROGRAM_ROWS.into_iter().zip(vehicle.program) {
        values[row] = value;
    }
    flags & !(1 << 12 | 1 << 14 | 1 << 15 | 1 << 18 | 1 << 22) | 1 << 31
}

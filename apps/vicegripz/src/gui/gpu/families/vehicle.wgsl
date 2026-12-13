// ---- Vehicles and weapons (`look::vehicle`) ----
//
// Joined after `scene.wgsl` (`device::SCENE_WGSL`); a part whose look
// carries vehicle shading has bit 31 set, and its material's values stand
// in its material values' rows 0 to 2 (`uber`):
//
//   record.uber.transform_a: x the kind (below), y the colour texture's share
//                     against the paint, z 1 on a brake disc, w 1 where
//                     the material's metal and roughness map is bound
//   record.uber.transform_b: x, y, z a lamp told apart by place (below)
//   record.uber.uv_set:      x the emissive multiplier, y the glass's opacity, z
//                     a lamp's light (`look::vehicle::LampGroup`), w 1
//                     where the lamp is an emissive layer, its values in
//                     rows 3, 16 and 17 (`look::vehicle::PROGRAM_ROWS`:
//                     `record.uber.bumpiness`, `record.uber.surface_tint`,
//                     `record.uber.surface_terms`, as `emissive_layer`'s rows 0
//                     to 2 in `flora.wgsl`)
//
// A lamp glows by `part.more.x`, its emissive multiplier, which the view
// sets to 0 where its light is switched off (`draw.rs`, `lamp_switched`).
// A lamp whose bones name no light (group 6) is told apart pixel by pixel
// by where it stands along the vehicle (`record.uber.transform_b.xy` the
// vehicle's back and front on its long axis, `.z` that axis, 0 x or 1 y;
// the switches in `part.more.y`). A brake disc's `part.more.y` is
// whether the brake lights are on.
//
// Read from the title's programs (`standard_vehicle_2lyr`'s vehicle
// variation pixel program, `weapon`'s deferred pixel program):
//
// * the paint: from the vehicle's paint records (`vehicle_paint.wgsl`):
//   a base and two wear layers, the base's flakes and clear coat, the
//   coat's absorption, the dirt and grime; mixed with the colour texture
//   by a material value (`texture_share`: 0 all paint, 1 all texture);
// * a lamp's emissive layer: its map times the vertex colour and its
//   tint, raised per channel, by its day and night multipliers, times its
//   light's switch (`emissive_layer`, feed 75 §6.3);
// * the `materialb` map's alpha, less a material value, is written to
//   the G-buffer in sixteen dithered steps as a material of its own (id
//   5; what the lighting makes of it is not traced, so it is not drawn);
// * a weapon's specular map's red is a region id (`min(7, 63 r)`), each
//   region taking its colour and finish from per-weapon records (the
//   picked finish stands for region 0).

const VEHICLE_PAINT: f32 = 1.0;
const VEHICLE_TRIM: f32 = 2.0;
const VEHICLE_GLASS: f32 = 3.0;
const VEHICLE_LAMP: f32 = 4.0;
const VEHICLE_TYRE: f32 = 5.0;
const VEHICLE_WHEEL: f32 = 6.0;
const VEHICLE_LENS: f32 = 7.0;
const WEAPON_REGIONS: f32 = 8.0;
const WEAPON_STANDARD: f32 = 9.0;

// A lamp bowl's glow per unit of its (held) multiplier, in the scene's
// emissive unit. Not traced: the bowl's program writes a flat colour per
// part and its brightness comes from the title's lighting of the bowl,
// so this keeps the bowls as bright as before the families shared one
// unit (25 cd/m² a unit) until that is read.
const LAMP_BOWL_UNITS: f32 = 25.0;

// What a vehicle's or weapon's material gives the lighting: the plain
// path's quantities, a clear coat's reflectance at normal incidence (the
// base's reflectance re-expressed under it, `under_coat_f0`), and an
// alpha (below zero: the family's own).
struct VehicleSurface {
    albedo: vec3<f32>,
    metal: f32,
    roughness: f32,
    coat: f32,
    coat_roughness: f32,
    coat_f0: f32,
    normal: vec3<f32>,
    emissive: vec3<f32>,
    alpha: f32,
}

fn vehicle_kind() -> f32 {
    return record.uber.transform_a.x;
}

// The colour a weapon's region shows (the picked finish for region 0;
// the others in fixed finishes: their per-weapon records are not read).
fn weapon_region(region: u32, finish: vec3<f32>) -> vec4<f32> {
    switch region {
        case 0u: { return vec4<f32>(finish, 0.35); }
        case 1u: { return vec4<f32>(0.035, 0.035, 0.038, 0.55); }
        case 2u: { return vec4<f32>(0.18, 0.18, 0.19, 0.3); }
        case 3u: { return vec4<f32>(0.05, 0.045, 0.04, 0.75); }
        default: { return vec4<f32>(finish * 0.6, 0.45); }
    }
}

// A light's colour (`look::vehicle::LampGroup` in `record.uber.uv_set.z`): tail
// and brake lights red, indicators amber, the rest white, a guess by the
// light. Traced in the programs' drafts: a lamp's bowl glows in its part's
// paint record's colour, gated by part flags the game sets as the lights
// switch (neither in the dump); a lens passes light by a grey
// transmittance and tints nothing.
fn lamp_colour(group: f32) -> vec3<f32> {
    switch u32(group + 0.5) {
        case 1u, 2u: { return vec3<f32>(1.0, 0.03, 0.02); }
        case 3u: { return vec3<f32>(1.0, 0.42, 0.04); }
        default: { return vec3<f32>(1.0); }
    }
}

// The light a lamp's pixel belongs to: its group, or for a lamp told
// apart by place (group 6) head at the front, tail at the back, other
// between (`LampGroup::by_place`).
fn lamp_group_at(world: vec3<f32>) -> u32 {
    if record.uber.uv_set.z < 5.5 {
        return u32(record.uber.uv_set.z + 0.5);
    }
    let place = select(world.x, world.y, record.uber.transform_b.z > 0.5);
    let span = record.uber.transform_b.y - record.uber.transform_b.x;
    let along = (place - record.uber.transform_b.x) / select(span, 0.5, abs(span) < 0.5) * 2.0 - 1.0;
    return select(select(5u, 1u, along < -0.4), 0u, along > 0.4);
}

// A lamp's emissive layer (`emissive_layer`, feed 75 §6.3, READ): the
// emissive map times the vertex colour and the tint, raised per channel
// to the exponents, times the day's multiplier (by night the night's
// where it states one at 0 or more), faded as the surface turns from the
// eye (by the vertex normal), times its light's colour (its record's
// intensity over 255 times its colour bytes: white, on 1 or off 0 by the
// switch, MEASURED), and shaded by the colour map by the occlusion's
// share. The map's coordinate set and turn are not read (the first set).
fn lamp_emissive_layer(t: Sampled, in: Varyings, lit: f32) -> vec3<f32> {
    let values = record.uber.bumpiness;
    let tint = record.uber.surface_tint.rgb;
    let exponent = record.uber.surface_terms.rgb;
    var glow = pow(max(t.emissive.rgb * emissive_vertex_colour(in) * tint, vec3<f32>(0.0)), max(exponent, vec3<f32>(1e-3)));
    let night = values.y >= 0.0 && frame.hour.x > 0.5;
    glow *= select(values.x, values.y, night);
    if values.w > 0.0 {
        glow *= pow(clamp(dot(normalize(frame.eye.xyz - in.world), normalize(in.normal)), 0.0, 1.0), values.w);
    }
    glow *= mix(vec3<f32>(1.0), select(vec3<f32>(1.0), t.colour.rgb, has(0u)), values.z);
    return glow * lit * frame.switches.y;
}

// The defaults of a part's surface before its kind says more.
fn vehicle_defaults(base: vec3<f32>, n: vec3<f32>) -> VehicleSurface {
    var out: VehicleSurface;
    out.albedo = base;
    out.normal = n;
    out.metal = 0.0;
    out.roughness = 0.5;
    out.coat = 0.0;
    out.coat_roughness = 0.03;
    out.coat_f0 = COAT_F0;
    out.emissive = vec3<f32>(0.0);
    out.alpha = -1.0;
    return out;
}

// A paint part: from its paint records where it has them, else the
// picked colour under a fixed coat.
fn vehicle_paint(t: Sampled, in: Varyings, base: vec3<f32>, tint: vec3<f32>, tinted: bool, textured: bool, n: vec3<f32>, v: vec3<f32>, mapped: bool) -> VehicleSurface {
    var out = vehicle_defaults(base, n);
    let share = select(0.0, clamp(record.uber.transform_a.y, 0.0, 1.0), textured);
    if has_vehicle_paint() {
        let paint = paint_surface(t, in, n, v, base, share);
        out.albedo = paint.albedo * paint.absorbed;
        out.metal = paint.metal;
        out.roughness = paint.roughness;
        out.coat = paint.coat;
        out.coat_roughness = paint.coat_roughness;
        out.coat_f0 = paint.coat_f0;
        out.normal = paint.normal;
        return out;
    }
    out.albedo = mix(select(vec3<f32>(0.4, 0.02, 0.02), tint, tinted), base, share);
    out.metal = select(0.15, t.specular.r, mapped);
    out.roughness = select(0.42, clamp(t.specular.g, 0.02, 1.0), mapped);
    out.coat = 1.0 - share;
    return out;
}

// A lamp: its emissive layer where its material is one, else its map (or
// colour) in its light's colour by the multiplier.
fn vehicle_lamp(t: Sampled, in: Varyings, base: vec3<f32>, textured: bool, n: vec3<f32>, mapped: bool) -> VehicleSurface {
    var out = vehicle_defaults(base, n);
    if mapped {
        out.metal = t.specular.r;
        out.roughness = clamp(t.specular.g, 0.02, 1.0);
    } else {
        out.roughness = 0.2;
    }
    let group = lamp_group_at(in.world);
    let lit = select(1.0, f32((u32(part.more.y) >> group) & 1u), record.uber.uv_set.z > 5.5) * select(0.0, 1.0, part.more.x > 0.0);
    if record.uber.uv_set.w > 0.5 {
        out.emissive = lamp_emissive_layer(t, in, lit);
        return out;
    }
    // An untextured bowl takes its part's paint record's colour in the
    // title (the reflector's light record, not read): the light's colour.
    if !textured {
        out.albedo = base * lamp_colour(f32(group));
    }
    if frame.switches.y > 0.0 {
        let glow = select(base, to_linear(t.emissive.rgb), has(5u)) * lamp_colour(f32(group)) * lit;
        // The multiplier (1 to 30 on the lamps read) is held to 4: past
        // that the tone curve washes a red or amber light out to white.
        // The facets turned toward the eye glow fuller (the bowl's
        // lighting by its light is not traced; this stands in for it).
        let facing = clamp(dot(n, normalize(frame.eye.xyz - in.world)), 0.0, 1.0);
        let facets = select(1.0, 0.3 + 0.7 * facing * facing, has(3u));
        out.emissive = glow * facets * clamp(part.more.x, 0.0, 4.0) * LAMP_BOWL_UNITS * frame.switches.y;
    }
    return out;
}

fn vehicle_surface(t: Sampled, base: vec3<f32>, tint: vec3<f32>, tinted: bool, textured: bool, in: Varyings, n: vec3<f32>, v: vec3<f32>) -> VehicleSurface {
    // The instance's vehicle's paint records (the view's own: word 0).
    records_first = records_first_word(in.tint);
    let coverage = t.colour.a;
    let mapped = record.uber.transform_a.w > 0.5 && has(4u);
    let kind = vehicle_kind();
    if kind == VEHICLE_PAINT {
        return vehicle_paint(t, in, base, tint, tinted, textured, n, v, mapped);
    }
    if kind == VEHICLE_LAMP {
        return vehicle_lamp(t, in, base, textured, n, mapped);
    }
    var out = vehicle_defaults(base, n);
    if mapped {
        out.metal = t.specular.r;
        out.roughness = clamp(t.specular.g, 0.02, 1.0);
    }
    if kind == VEHICLE_TRIM {
        // Untextured trim: a dark grey plastic, or the picked colour.
        if !textured {
            out.albedo = select(vec3<f32>(0.08), tint, tinted);
        }
        if !mapped {
            out.roughness = 0.55;
        }
    } else if kind == VEHICLE_TYRE {
        out.albedo = select(vec3<f32>(0.025), base, textured);
        out.metal = 0.0;
        if !mapped {
            out.roughness = 0.85;
        }
        // The tyre's own dirt map (`vehicle_paint.wgsl`).
        if has_vehicle_paint() {
            let dirt = tyre_dirt(t, in);
            out.albedo = mix(out.albedo, vehicle_dirt_colour(), dirt);
            out.roughness = mix(out.roughness, 1.0, dirt);
        }
    } else if kind == VEHICLE_WHEEL {
        out.albedo = select(vec3<f32>(0.92, 0.91, 0.88), base, textured);
        if !mapped {
            out.metal = 1.0;
            out.roughness = 0.15;
        }
        if record.uber.transform_a.z > 0.5 && has_vehicle_paint() {
            out.emissive = disc_glow(in, part.more.y) * frame.switches.y;
        }
    } else if kind == VEHICLE_GLASS || kind == VEHICLE_LENS {
        // Glass without the absorbing glass's values (a body material
        // with no textures): its colour texture is the tint (the opacity
        // in alpha, over the material's own opacity); a lens keeps its
        // colour.
        let tinted_by = select(select(vec3<f32>(0.02, 0.025, 0.03), tint, tinted), base, textured);
        out.albedo = tinted_by * select(0.15, 1.0, kind == VEHICLE_LENS);
        out.roughness = select(0.03, 0.08, kind == VEHICLE_LENS);
        out.metal = 0.0;
        let opacity = select(record.uber.uv_set.y + select(0.0, coverage * 0.5, textured), select(record.uber.uv_set.y, coverage, textured), kind == VEHICLE_LENS);
        out.alpha = clamp(opacity, 0.0, 0.95);
    } else if kind == WEAPON_REGIONS {
        // The region id in the specular map's red; the finish's colour.
        let region = min(7u, u32(t.specular.r * 63.0 + 0.5));
        let finish = weapon_region(region, select(vec3<f32>(0.03), tint, tinted));
        out.albedo = finish.rgb;
        out.metal = select(0.0, 0.9, region == 2u);
        out.roughness = finish.a;
    }
    return out;
}


// ---- Vehicles and weapons (`look::vehicle`) ----
//
// Joined after `scene.wgsl` (`device::SCENE_WGSL`); a part whose look
// carries vehicle shading has bit 31 set, and its material's values stand
// in its material values' rows 0 to 2 (`uber`):
//
//   uber.transform_a: x the kind (below), y the colour texture's share
//                     against the paint, z unused, w 1 where the
//                     material's metal and roughness map is bound
//   uber.transform_b: x the clear coat's strength, y its roughness, z the
//                     flakes' density (flakes a metre), w their strength
//   uber.uv_set:      x the emissive multiplier, y the glass's opacity, z
//                     a lamp's light (`look::vehicle::LampGroup`), w unused
//
// A lamp glows by `part.more.x`, its emissive multiplier, which the view
// sets to 0 where its light is switched off (`draw.rs`, `lamp_switched`).
// A lamp whose bones name no light (group 6) is told apart pixel by pixel
// by where it stands along the vehicle (`uber.transform_b.xy` the
// vehicle's back and front on its long axis, `.z` that axis, 0 x or 1 y;
// the switches in `part.more.y`).
//
// Read from the title's programs (`standard_vehicle_2lyr`'s vehicle
// variation pixel program, `weapon`'s deferred pixel program):
//
// * the paint: the first layer's colour, normal map (its bumpiness), and
//   its `materiala` map (red the metalness, green the roughness) are read
//   by the first or second set of coordinates; the paint's colour comes
//   from per-part records the game fills from the vehicle's colours (the
//   picked colours stand for them) and is mixed with the colour texture by
//   a material value (`texture_share`: 0 all paint, 1 all texture);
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

// What a vehicle's or weapon's material gives the lighting: the plain
// path's quantities, and an alpha (below zero: the family's own).
struct VehicleSurface {
    albedo: vec3<f32>,
    metal: f32,
    roughness: f32,
    coat: f32,
    coat_roughness: f32,
    normal: vec3<f32>,
    emissive: vec3<f32>,
    alpha: f32,
}

fn vehicle_kind() -> f32 {
    return uber.transform_a.x;
}

// A hash of a lattice cell in three dimensions, three values in 0..1.
fn vehicle_hash3(p: vec3<f32>) -> vec3<f32> {
    let q = vec3<f32>(dot(p, vec3<f32>(127.1, 311.7, 74.7)), dot(p, vec3<f32>(269.5, 183.3, 246.1)), dot(p, vec3<f32>(113.5, 271.9, 124.6)));
    return fract(sin(q) * 43758.5453);
}

// Metallic flakes under the clear coat: each cell of a lattice `density`
// cells a metre holds a flake tilted at random; where a cell is finer
// than the pixel the tilts average out and the normal is left as it is
// (the title tiles a three-channel flake map in its lighting; its values
// are per paint and not read, so the lattice stands for it).
fn vehicle_flakes(world: vec3<f32>, n: vec3<f32>, footprint: f32) -> vec3<f32> {
    let density = uber.transform_b.z;
    let strength = uber.transform_b.w;
    if density <= 0.0 || strength <= 0.0 {
        return n;
    }
    let resolved = clamp(1.5 - footprint * density, 0.0, 1.0);
    if resolved <= 0.0 {
        return n;
    }
    let tilt = vehicle_hash3(floor(world * density)) * 2.0 - 1.0;
    return normalize(n + tilt * strength * resolved);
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

// A light's colour (`look::vehicle::LampGroup` in `uber.uv_set.z`): tail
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
    if uber.uv_set.z < 5.5 {
        return u32(uber.uv_set.z + 0.5);
    }
    let place = select(world.x, world.y, uber.transform_b.z > 0.5);
    let span = uber.transform_b.y - uber.transform_b.x;
    let along = (place - uber.transform_b.x) / select(span, 0.5, abs(span) < 0.5) * 2.0 - 1.0;
    return select(select(5u, 1u, along < -0.4), 0u, along > 0.4);
}

fn vehicle_surface(t: Sampled, base: vec3<f32>, tint: vec3<f32>, tinted: bool, textured: bool, world: vec3<f32>, n: vec3<f32>, footprint: f32) -> VehicleSurface {
    let coverage = t.colour.a;
    var out: VehicleSurface;
    out.albedo = base;
    out.normal = n;
    out.metal = 0.0;
    out.roughness = 0.5;
    out.coat = 0.0;
    out.coat_roughness = 0.03;
    out.emissive = vec3<f32>(0.0);
    out.alpha = -1.0;
    let mapped = uber.transform_a.w > 0.5 && has(4u);
    let kind = vehicle_kind();
    if mapped {
        out.metal = t.specular.r;
        out.roughness = clamp(t.specular.g, 0.02, 1.0);
    }
    if kind == VEHICLE_PAINT {
        let paint = select(vec3<f32>(0.4, 0.02, 0.02), tint, tinted);
        let share = select(0.0, clamp(uber.transform_a.y, 0.0, 1.0), textured);
        out.albedo = mix(paint, base, share);
        if !mapped {
            out.metal = 0.15;
            out.roughness = 0.42;
        }
        out.coat = clamp(uber.transform_b.x, 0.0, 1.0) * (1.0 - share);
        out.coat_roughness = max(uber.transform_b.y, 0.01);
        out.normal = vehicle_flakes(world, n, footprint);
    } else if kind == VEHICLE_TRIM {
        // Untextured trim (its colour is in the per-part records, not
        // read): a dark grey plastic, or the picked colour.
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
    } else if kind == VEHICLE_WHEEL {
        out.albedo = select(vec3<f32>(0.92, 0.91, 0.88), base, textured);
        if !mapped {
            out.metal = 1.0;
            out.roughness = 0.15;
        }
    } else if kind == VEHICLE_GLASS || kind == VEHICLE_LENS {
        // Glass: its colour texture is the tint (the opacity in alpha,
        // over the material's own opacity); a lens keeps its colour.
        let tinted_by = select(select(vec3<f32>(0.02, 0.025, 0.03), tint, tinted), base, textured);
        out.albedo = tinted_by * select(0.15, 1.0, kind == VEHICLE_LENS);
        out.roughness = select(0.03, 0.08, kind == VEHICLE_LENS);
        out.metal = 0.0;
        let opacity = select(uber.uv_set.y + select(0.0, coverage * 0.5, textured), select(uber.uv_set.y, coverage, textured), kind == VEHICLE_LENS);
        out.alpha = clamp(opacity, 0.0, 0.95);
    } else if kind == VEHICLE_LAMP {
        out.roughness = select(0.2, out.roughness, mapped);
        // An untextured bowl takes its part's paint record's colour in the
        // title (the record is not read): the light's colour, by day too.
        let group = lamp_group_at(world);
        if !textured {
            out.albedo = base * lamp_colour(f32(group));
        }
        if frame.switches.y > 0.0 {
            let lit = select(1.0, f32((u32(part.more.y) >> group) & 1u), uber.uv_set.z > 5.5);
            let glow = select(base, to_linear(t.emissive.rgb), has(5u)) * lamp_colour(f32(group)) * lit;
            // The multiplier (1 to 30 on the lamps read) is held to 4: past
            // that the tone curve washes a red or amber light out to white.
            // The bowl's normal map (the shared lamp pattern atlas) shows in
            // its glow: the facets turned toward the eye glow fuller (the
            // program's emission is flat per part; the pattern the title
            // shows comes from its lighting of the bowl and lens normal
            // maps, not traced, so this stands in for it).
            let facing = clamp(dot(n, normalize(frame.eye.xyz - world)), 0.0, 1.0);
            let facets = select(1.0, 0.3 + 0.7 * facing * facing, has(3u));
            out.emissive = glow * facets * clamp(part.more.x, 0.0, 4.0) * frame.switches.y;
        }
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

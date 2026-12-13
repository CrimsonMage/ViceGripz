
// The batched props' lowest level (`prop_batch_slod` and its kin;
// `look::props`), as its pixel program shades it (traced in the
// translation of its `PS_DeferredTextured_*`): it has no maps, so its
// colour is the tint palette's (the texel the mesh program fetches and
// hands over as `COLOR1`) and its metalness and roughness are two values
// of its own. Its roughness then grows toward grazing angles and by the
// normal's spread as a standard material's does (bit 22, `world.wgsl`'s
// `surface_roughness`). The props' higher levels draw as `standard`
// (`look::standard_surface`). Joined to `scene.wgsl`
// (`device::SCENE_WGSL`), whose bindings and helpers it uses.

const PROP: u32 = 17u;

struct PropLowest {
    // Whether the part is drawn so: a lowest level without a colour map
    // whose values are stated (bit 24) and whose palette is bound.
    drawn: bool,
    albedo: vec3<f32>,
    metal: f32,
    roughness: f32,
}

// The lowest level's colour, metalness and roughness, from `palette`
// (the tint palette's colour) and the values in the four-layer switches'
// row (`draw.rs`: metalness, roughness).
fn prop_lowest(textured: bool, palette: vec3<f32>) -> PropLowest {
    var out: PropLowest;
    out.drawn = !textured && has(24u) && has(9u);
    out.albedo = palette;
    out.metal = clamp(record.uber.switches.x, 0.0, 1.0);
    out.roughness = clamp(record.uber.switches.y, 0.02, 1.0);
    return out;
}

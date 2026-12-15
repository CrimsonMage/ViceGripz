// Wet surfaces in rain (traced: the evaluator's wet-surfaces note, with
// the wetness numbers of its terrain and standard-variants notes). The
// title works in three steps, kept apart here:
//
// 1. Its G-buffer programs write one wetness number a pixel
//    (`wet_number`): up to `DAMP_MAX` a damp surface, above it standing
//    water.
// 2. Its weathering pass reads that number (`wet_look`): it darkens
//    porous albedo, and lays a water layer over the surface, a film where
//    it is damp and a flattened sheet where water stands.
// 3. Its lighting (`STANDARD_WETNESS`) lights the base as seen through
//    water (its reflectance against an index of 1.33) under a water lobe
//    of reflectance 0.02 on the layer's normal, weighed by the layer.
//    Here that is the scene's coat lobe (`coat_over_f0`).
//
// The rain comes from the frame (`frame.indoor.z`, how wet, standing for
// the title's rain map's red; `.w`, how soaked, for its puddle fill),
// uniform over the world. Stand-ins and gaps: no shelter test (the title
// keeps ground under roofs and bridges dry by a map not found; here only
// what stands indoors stays dry); the noise that breaks puddles' edges
// and the region map are taken at their middles (0 and 1); no ripples
// (the wind's, at the strength measured, are too faint to see; the
// rain's rings are drawn by a pass not seen); no droplets on smooth
// surfaces (their map is drawn at run time by a pass not traced); the
// surface's height (the cavity boost, the puddles' edge and depth) only
// on the standard family's parts, the four-layer ground and the far
// terrain; the water lobe's
// reflection is the sky's, not the screen's. The weather's per-frame
// values are those measured in every captured frame.

// The most a damp surface's number reaches (128.5/255 less the weather's
// dry level, 0.25); above it, standing water.
const DAMP_MAX: f32 = 0.2539;
// Below this a surface is dry.
const WET_DRY_BELOW: f32 = 0.02;
// The plain surfaces' rain damp by their slope: none below this up
// component of the vertex normal, whole a span above it.
const RAIN_SLOPE_FLOOR: f32 = 0.375;
const RAIN_SLOPE_SPAN: f32 = 0.65;
// The puddle fill counts from this much of the rain map's green.
const PUDDLE_FILL_FLOOR: f32 = 0.1;
// Flat enough for puddles from rain: whole from 0.997 up, and from 0.98
// up at the weight 0.5 times 0.95; for baked pools 0.99 at that weight.
const FLAT_FULL: f32 = 0.997;
const FLAT_SOFT: f32 = 0.98;
const FLAT_POOL: f32 = 0.99;
const FLAT_SOFT_WEIGHT: f32 = 0.475;
// A ground's softer flat test's weight at no height (its frame value
// 0.95; the far terrain's is fixed at half that).
const GROUND_SOFT_WEIGHT: f32 = 0.95;
// The weathering's albedo darkening: a dark albedo goes to 0.35 of itself,
// a white one to 0.65, on surfaces at least this porous.
const DARKEN_DARK: f32 = 0.35;
const DARKEN_LIGHT: f32 = 0.65;
const DARKEN_POROSITY_FLOOR: f32 = 0.2;
// Porosity: none for a reflectance past 0.08 (metal), rising with the
// roughness from 0.3 to 1.
const POROUS_ROUGHNESS: vec2<f32> = vec2<f32>(0.3, 1.0);
// The damp film: from 0.15 of the damp ramp, thicker on smooth sealed
// surfaces (1.5) than on porous ones (0.8).
const FILM_FROM: f32 = 0.15;
const FILM_SMOOTH: f32 = 1.5;
const FILM_POROUS: f32 = 0.8;
// Standing water fills hollows first: its edge is a height threshold
// (half-width 0.005): the water's level rises with the standing share
// over -0.5 to 0.88, from -0.05 to 0.05 (times the GROUND table's [304],
// 0.1, a compiled default measured in the title's memory; the earlier
// reading of it as 1 raised the level tenfold).
const STANDING_EDGE: f32 = 0.005;
const STANDING_RISE: vec2<f32> = vec2<f32>(-0.5, 0.88);
const STANDING_LEVEL_SCALE: f32 = 0.1;
// The surface's height as the weathering reads it: a standard-family
// G-buffer program writes its sheen term to the fourth target's red,
// scaled for the distance and over the facing, and the weathering program
// decodes it back to this (traced; the evaluator's standard-variants note
// 7 and wet-data note 2). The sheen bias plus its scale times how far the
// packed map's blue (the height) stands from 126/255, times the distance
// scale (`sheen_distance_scale`), over the facing (at least cos 80
// degrees). The far terrain has its own term (`terrain_sheen`); the
// four-layer ground its layers' blended height (`uber_weathering_height`)
// in place of the sheen term, as its programs write it near the eye (past
// 50 m they add the far terrain's grass term, not drawn here). 0, flat,
// for any other part without the term (row 6's w 1,
// `draw::unflagged_rows`): the far structures' (their distance input not
// determined), the plants' and the decals' are not read. The height's
// overlay term is not read.
const SHEEN_HEIGHT_MIDDLE: f32 = 0.49411765;
const SHEEN_FACING_FLOOR: f32 = 0.17364;
fn weathering_height(t: Sampled, distance: f32, facing: f32) -> f32 {
    let program = flora_program();
    if program == FLORA_TERRAIN || program == FLORA_TERRAIN_TWO_LAYERS {
        return terrain_sheen(t, distance, facing);
    }
    if has(11u) {
        return sheen_distance_scale(distance) * t.ground_height / max(SHEEN_FACING_FLOOR, facing);
    }
    if has(17u) || has(31u) || program != 0u || record.uber.softness.w != 1.0 {
        return 0.0;
    }
    let height = select(SHEEN_HEIGHT_MIDDLE, t.packed.b, has(6u));
    let term = record.uber.softness.y + record.uber.softness.x * (height - SHEEN_HEIGHT_MIDDLE);
    return sheen_distance_scale(distance) * term / max(SHEEN_FACING_FLOOR, facing);
}

// The sheen's scale by the distance (the GROUND table's [304..324],
// compiled defaults measured in the title's memory; the evaluator's
// terrain-lod note 1.6): 0.1 to 10 metres, then along a bias curve (its
// bias -0.1, its pivot 0.75) to 2 from 200 metres (0.31 at 25 metres, 1.12
// at 100, as measured).
const SHEEN_NEAR: f32 = 0.1;
const SHEEN_FAR: f32 = 2.0;
const SHEEN_FROM: f32 = 10.0;
const SHEEN_TO: f32 = 200.0;
// 1 - sqrt(0.1): the curve's bias of -0.1.
const SHEEN_CURVE: f32 = 0.6837722;
const SHEEN_PIVOT: f32 = 0.75;
fn sheen_distance_scale(distance: f32) -> f32 {
    let t = saturate((distance - SHEEN_FROM) / (SHEEN_TO - SHEEN_FROM));
    var eased: f32;
    if t < SHEEN_PIVOT {
        eased = SHEEN_PIVOT * t / (t + SHEEN_CURVE * (SHEEN_PIVOT - t));
    } else {
        eased = 1.0 - (1.0 - SHEEN_PIVOT) * (1.0 - t) / ((1.000001 - t) + SHEEN_CURVE * (t - SHEEN_PIVOT));
    }
    return mix(SHEEN_NEAR, SHEEN_FAR, saturate(eased));
}

// Low spots get wetter (traced, the cavity boost: the weathering
// program's branch for every kind of surface but one, which works the
// damp out again from the unboosted share): the damp share is raised by
// up to twice where the surface's height as the puddles see it
// (`surface`, within 1) lies below 0, whole at -0.05 (the GROUND table's
// [304] halved), the height faded out from 10 to 100 metres from the eye
// (by the square of the distance: the WEATHER table's [380]).
const CAVITY_REACH: f32 = 0.05;
const CAVITY_HEIGHT_LIMIT: f32 = 1.0;
const CAVITY_FADE: vec2<f32> = vec2<f32>(10.0, 100.0);
fn cavity_boost(surface: f32, distance: f32) -> f32 {
    let near = CAVITY_FADE.x * CAVITY_FADE.x;
    let fade = saturate(1.0 - (distance * distance - near) / (CAVITY_FADE.y * CAVITY_FADE.y - near));
    let low = max(-surface * fade, 0.0);
    return 2.0 - saturate(1.25 * (1.0 - low / CAVITY_REACH));
}

// Standing water's colour (traced, the evaluator's wet-textures note 3),
// where the title's tint maps are there (their places in the frame's
// texture table `frame.hour.w`, `frame.indoor.y`; 0 none): the water's
// turbidity (the density map's red, ten times over its cover and depth)
// clouds the ground toward the water's colour (the tint map's) and
// flattens the ground's own normal toward straight up by that share;
// then the ground is absorbed over the depth (`STANDING_ABSORPTION`) and
// the water scatters light back over it (20 a channel, measured with the
// absorption). Without the maps the absorption alone, as the title's
// path without them. The maps cover the whole map from fixed world
// transforms (the WEATHER table's, measured: 32 and 16 m a texel). Not
// read: the stencil's kinds that leave the water clear.
const STANDING_SCATTERING: vec3<f32> = vec3<f32>(20.0);
const TINT_DENSITY_SCALE: f32 = 10.0;
const TINT_MAP_SCALE: vec2<f32> = vec2<f32>(5.4240e-05, -4.7624e-05);
const TINT_MAP_OFFSET: vec2<f32> = vec2<f32>(0.72217, 0.53613);
struct StandingTint {
    colour: vec3<f32>,
    cloud: f32,
}
fn standing_tint(albedo: vec3<f32>, cover: f32, depth: f32, world: vec2<f32>) -> StandingTint {
    let lost = STANDING_ABSORPTION * cover * depth;
    let tint_place = u32(frame.hour.w);
    let density_place = u32(frame.indoor.y);
    if tint_place == 0u || density_place == 0u {
        return StandingTint(albedo * exp(-lost * (1.0 - albedo)), 0.0);
    }
    let at = world * TINT_MAP_SCALE + TINT_MAP_OFFSET;
    let water = textureSampleLevel(material_textures[tint_place], linear_clamp, at, 0.0).rgb;
    let density = textureSampleLevel(material_textures[density_place], linear_clamp, at, 0.0).r;
    let cloud = 1.0 - exp(-TINT_DENSITY_SCALE * density * cover * depth);
    let clouded = mix(albedo, water, cloud);
    let absorbed = STANDING_ABSORPTION * (1.0 - clouded);
    let through = exp(-absorbed * cover * depth);
    let scattered = cover * STANDING_SCATTERING * clouded * (1.0 - through) / max(vec3<f32>(2e-8), absorbed);
    return StandingTint(clouded * through + scattered, cloud);
}

// Standing water darkens what lies under it by Beer-Lambert over its
// depth (the water's level over the surface, at least 0.01): an
// absorption of 60 per channel, the value measured in the title's frame
// (its source is not known); a darker colour is absorbed the more. Taken
// on the title's path without its tint maps, which are not identified.
const STANDING_ABSORPTION: vec3<f32> = vec3<f32>(60.0);
const STANDING_DEPTH_FLOOR: f32 = 0.01;
// The water lobe: its reflectance and its roughness at full weight
// (grass's its own); a fully wet flat surface is a mirror.
const WATER_F0: f32 = 0.02;
const WATER_ROUGHNESS: f32 = 0.1;
const GRASS_WATER_ROUGHNESS: f32 = 0.3;

// The water layer a pixel takes: its weight (0 dry, 1 whole), its normal
// and roughness, and the albedo darkened under it.
struct WetLook {
    albedo: vec3<f32>,
    weight: f32,
    normal: vec3<f32>,
    roughness: f32,
    // The surface's own normal: flattened where turbid water stands over
    // it (`standing_tint`).
    ground_normal: vec3<f32>,
}

// Whether the pixel can be wet: the world's plain surfaces, batched
// props, the far terrain and grass, out of doors; not a vehicle, a glass,
// a decal, a character, nor what has a coat of its own.
// The far terrain and the ground shaders are weighed in dry weather
// too: their baked wetness wets them by itself.
fn wet_applies(f: u32, coat: f32, in: Varyings) -> bool {
    let program = flora_program();
    let terrain = program == FLORA_TERRAIN || program == FLORA_TERRAIN_TWO_LAYERS;
    let surface = (f == PLAIN || f == PROP) && (program == 0u || program == FLORA_TRUNK || terrain);
    let grass = program == FLORA_GRASS;
    let raining = frame.indoor.z > 0.0 || frame.indoor.w > 0.0;
    return (surface || grass) && (raining || terrain || is_ground()) && coat <= 0.0 && !has(31u) && !has_room() && in.colour.w < INDOORS - 0.5;
}

// What the terrain's wetness block (`ground_block_wet_number`) takes:
// the mask (a far terrain's mask map's blue, a ground's vertex colour's
// green), whether it shapes the puddles (the far terrain's always, a
// ground's by its switch), the baked wetness's scale, the rain's damp by
// slope, the up components the flat tests read (the rain puddles', the
// baked pools'), and the weight of the softer flat test.
struct GroundWet {
    mask: f32,
    puddle_mask: bool,
    baked_scale: f32,
    damp_slope: f32,
    up: f32,
    pool_up: f32,
    soft_weight: f32,
}

// The terrain's wetness block (traced in the far terrain's G-buffer
// program, the terrain note 1.8, and in `standard_ground`'s, the
// standard-variants note 2.2: the same block with its inputs differing):
// rain damp by slope, rain puddles on flat ground filled by the soak,
// and pools baked into the mask (wet even in dry weather). A puddle mask
// of 0 is never wet, an eighth to a quarter ordinary ground, above a
// quarter wet by itself.
fn ground_block_wet_number(g: GroundWet, rain: f32, soak: f32) -> f32 {
    let readiness = select(0.0, saturate(8.0 * (g.mask - 0.125)), g.puddle_mask);
    let baked = g.baked_scale * select(g.mask, saturate((g.mask - 0.25) / 0.75), g.puddle_mask);
    let damp_baked = saturate(1.2 * baked);
    let damp = DAMP_MAX * max(g.damp_slope * rain, damp_baked);
    let cover = select(1.0, select(1.0, saturate(8.0 * g.mask), g.mask <= 0.125), g.puddle_mask);
    let fill = saturate((soak - PUDDLE_FILL_FLOOR) / (1.0 - PUDDLE_FILL_FLOOR));
    let level = mix(fill * fill, sqrt(fill), readiness);
    let region = saturate(max(0.0, 2.0 * readiness - 1.0) * fill + 1.0);
    let flat_rain = max(saturate((g.up - FLAT_FULL) / (1.0 - FLAT_FULL)), g.soft_weight * saturate((g.up - FLAT_SOFT) / (1.0 - FLAT_SOFT)));
    let puddle_rain = level * region * flat_rain;
    let pooled = saturate(0.8 * saturate((baked - 0.595) / 0.405));
    let pool = mix(DAMP_MAX * damp_baked, pooled, pooled);
    let flat_pool = max(saturate((saturate(64.0 * g.pool_up - 63.0) - 0.79) * 4.7619), g.soft_weight * saturate((g.pool_up - FLAT_POOL) / (1.0 - FLAT_POOL)));
    let puddle_baked = flat_pool * pool;
    return saturate(max(saturate(damp * cover), min(cover, max(puddle_rain, puddle_baked))));
}

// Whether the part is a ground shader (`look::ground_wetness`: row 5's w,
// set where no four layers, height blend, translated program or plant
// program takes the row).
fn is_ground() -> bool {
    return flora_program() == 0u && !has(11u) && !has(16u) && !has(30u) && record.uber.threshold.w > 0.5;
}

// The pixel's wetness number (step 1): the far terrain's and the ground
// shaders' own block; grass a damp share of the rain (the title's fix-up
// of grass); every other surface `standard`'s rain damp by the slope of
// its vertex normal. `mask` is the packed map, `stream_green` the first
// colour stream's green.
fn wet_number(mask: vec4<f32>, stream_green: f32, vertex_up: f32, shaded_up: f32) -> f32 {
    let rain = saturate(frame.indoor.z);
    let soak = saturate(frame.indoor.w);
    let program = flora_program();
    let standard_damp = saturate((vertex_up - RAIN_SLOPE_FLOOR) / RAIN_SLOPE_SPAN);
    if program == FLORA_TERRAIN || program == FLORA_TERRAIN_TWO_LAYERS {
        let terrain = GroundWet(select(0.0, mask.b, has(6u)), true, 1.0, saturate(5.0 * shaded_up), shaded_up, shaded_up, FLAT_SOFT_WEIGHT);
        return ground_block_wet_number(terrain, rain, soak);
    }
    if is_ground() {
        // The softer flat test's weight falls with the surface's height
        // (the packed map's blue; the title adds an overlay term, not
        // read).
        let height = select(0.0, mask.b, has(6u));
        let values = record.uber.threshold;
        let ground = GroundWet(stream_green, values.x > 0.5, values.y, standard_damp, max(vertex_up, shaded_up), vertex_up, saturate(GROUND_SOFT_WEIGHT * (1.0 - height)));
        return ground_block_wet_number(ground, rain, soak);
    }
    if program == FLORA_GRASS {
        return DAMP_MAX * rain;
    }
    return DAMP_MAX * standard_damp * rain;
}

// The weathering of a pixel of wetness number `wet` (step 2): the albedo
// darkened by the damp where the surface is porous (porosity from its
// reflectance and roughness, not the material's), and the water layer:
// a film of the damp's weight, thicker where smooth, or where water
// stands a whole sheet whose normal turns up as it covers.
// `height` is the surface's (`weathering_height`), `facing` its normal's
// cosine to the eye.
fn wet_look(wet: f32, height: f32, facing: f32, world: vec3<f32>, albedo: vec3<f32>, f0: vec3<f32>, roughness: f32, normal: vec3<f32>) -> WetLook {
    var out = WetLook(albedo, 0.0, normal, roughness, normal);
    // The surface's height against the water, seen along the eye as the
    // weathering program reads it back.
    let surface = clamp(facing * height, -CAVITY_HEIGHT_LIMIT, CAVITY_HEIGHT_LIMIT);
    let boost = cavity_boost(surface, length(frame.eye.xyz - world));
    let damp = saturate(saturate((wet - WET_DRY_BELOW) / (DAMP_MAX - WET_DRY_BELOW)) * boost);
    let standing = saturate((wet - DAMP_MAX) / (1.0 - DAMP_MAX));
    let metal = saturate((max(f0.r, max(f0.g, f0.b)) - 0.04) / 0.04);
    let porosity = (1.0 - metal) * saturate((roughness - POROUS_ROUGHNESS.x) / (POROUS_ROUGHNESS.y - POROUS_ROUGHNESS.x));
    if porosity >= DARKEN_POROSITY_FLOOR {
        let luminance = dot(albedo, vec3<f32>(0.2125, 0.7154, 0.0721));
        let darkening = (DARKEN_LIGHT - DARKEN_DARK) * luminance + DARKEN_DARK;
        out.albedo = albedo * (1.0 - saturate(2.0 * damp) * porosity * (1.0 - darkening));
    }
    var layer = DAMP_MAX * saturate((damp - FILM_FROM) / (1.0 - FILM_FROM)) * mix(FILM_SMOOTH, FILM_POROUS, porosity);
    if standing > WET_DRY_BELOW {
        let threshold = STANDING_LEVEL_SCALE * (saturate((standing - STANDING_RISE.x) / (STANDING_RISE.y - STANDING_RISE.x)) - 0.5);
        let cover = saturate(10.0 * standing) * saturate((STANDING_EDGE - surface + threshold) / (2.0 * STANDING_EDGE)) * saturate(5.0 * (abs(normal.z) - 0.4));
        // The level over the surface.
        let depth = max(STANDING_DEPTH_FLOOR, threshold - surface);
        let tinted = standing_tint(out.albedo, cover, depth, world.xy);
        out.albedo = tinted.colour;
        out.ground_normal = normalize(mix(normal, vec3<f32>(0.0, 0.0, 1.0), tinted.cloud));
        layer = 1.0;
        out.normal = normalize(mix(normal, vec3<f32>(0.0, 0.0, 1.0), cover));
    }
    out.weight = select(0.0, saturate(layer / DAMP_MAX), layer > WET_DRY_BELOW);
    let full_and_flat = pow(out.normal.z, 10.0) * out.weight > 0.99;
    let water = select(select(WATER_ROUGHNESS, 0.0, full_and_flat), GRASS_WATER_ROUGHNESS, flora_program() == FLORA_GRASS);
    out.roughness = mix(roughness, water, out.weight * out.weight);
    return out;
}

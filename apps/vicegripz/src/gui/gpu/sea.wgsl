// The water quads' surface under the timecycle (`atmosphere.wgsl` comes
// before this file, `air.wgsl` and `wind.wgsl` before it): the weather's
// waves summed per pixel (`sea_wave`), faded with the depth toward the
// shore, and the light leaving the surface toward the eye: what lies
// under it, the scene reflected in it (marched on the screen against the
// depth buffer, the sky where the ray leaves the screen) and the glint of
// the sun or the moon.
//
// The title's water draws its reflection from a planar reflection pass
// and its waves from FFT cascades (the evaluator's feed 53, not ported);
// the screen-space march and the per-pixel sum stand in for both. The
// waves a pixel cannot resolve are not dropped but kept as the slope's
// variance, along the view and across it (water-shading 2c, the title's
// slope variance roll-off, stood in for): the reflection is gathered
// over the screen's vertical by the spread the variance along the view
// gives the mirrored rays, and the glint widened by it, so a far light's
// reflection draws out into a long vertical streak. Nothing is random per
// pixel (the view has no temporal resolve to smooth it).

// The reflection's march: its steps, the first step's length and its
// growth with the distance from the eye, how much each step is longer
// than the last (40 steps reach about 1.5 km), how far behind the depth
// buffer's surface a point may lie and still hit it (the step's length
// times this, plus a little), and the share of the screen at its edges
// over which a hit fades out.
const SEA_STEPS: u32 = 40u;
const SEA_FIRST_STEP: f32 = 0.05;
const SEA_FIRST_STEP_PER_METRE: f32 = 0.002;
const SEA_GROWTH: f32 = 1.25;
const SEA_THICKNESS_STEPS: f32 = 1.5;
const SEA_THICKNESS_BASE: f32 = 0.1;
const SEA_EDGE_FADE: f32 = 0.1;
// The surface's own roughness (a GGX alpha of 0.06 before, now half its
// square as each slope's variance) under the waves' slope variance.
const SEA_ROUGHNESS: f32 = 0.06;
// The reflection's vertical gather: taps either side of the mirrored
// point, how many spreads (standard deviations) the outermost reaches,
// and the most pixels a spread may span (beyond it the taps stand too far
// apart to join into a streak).
const SEA_STREAK_TAPS: i32 = 5;
const SEA_STREAK_REACH: f32 = 2.0;
const SEA_STREAK_MOST: f32 = 90.0;

// The water's surface at a pixel: its slope (the resolved waves) and the
// variance of the slope it does not resolve along the view and across it,
// with the view's way across the water.
struct SeaSurface {
    slope: vec2<f32>,
    variance: vec2<f32>,
    along: vec2<f32>,
}

// The surface at `p` seen along `view` by a pixel `footprint` metres
// across, over water `depth` metres deep: the frame's waves, each given
// what the depth leaves of its amplitude (the largest first: the waves
// die toward the shore), running by the wind's clock.
fn sea_surface(p: vec2<f32>, view: vec3<f32>, footprint: f32, depth: f32) -> SeaSurface {
    let seen = sea_footprint(view, footprint);
    var out: SeaSurface;
    out.slope = vec2<f32>(0.0);
    out.variance = vec2<f32>(0.0);
    out.along = seen.along;
    var left = depth * depth;
    let count = min(u32(air.sea.state.z), 64u);
    for (var k = 0u; k < count; k++) {
        let budget = sea_depth_budget(air.sea.waves[k].z, left);
        left = budget.y;
        let wave = sea_wave(air.sea.waves[k], budget.x, p, air.wind.noise2.w, seen);
        out.slope += wave.xy;
        out.variance += wave.zw;
    }
    return out;
}

// Where `point` falls on the screen: its pixel, how far it is from the
// screen's edge (1 well inside, falling to 0 at it), and whether it is on
// the screen and in front of the eye.
struct SeaOnScreen {
    pixel: vec2<i32>,
    edge: f32,
    inside: bool,
}

fn sea_on_screen(point: vec3<f32>) -> SeaOnScreen {
    var out: SeaOnScreen;
    let q = air.clip * vec4<f32>(point, 1.0);
    out.inside = q.w > 0.0;
    if !out.inside {
        return out;
    }
    let ndc = q.xy / q.w;
    let reach = max(abs(ndc.x), abs(ndc.y));
    out.inside = reach < 1.0;
    out.edge = clamp((1.0 - reach) / SEA_EDGE_FADE, 0.0, 1.0);
    out.pixel = vec2<i32>(vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * air.screen.xy);
    return out;
}

// How far `point` lies behind what the depth buffer holds at `pixel`
// along the eye's line (below 0 in front of it; nothing is hit where the
// pixel holds nothing).
fn sea_behind(point: vec3<f32>, pixel: vec2<i32>) -> f32 {
    let stored = textureLoad(depth, pixel, 0);
    if stored <= 0.0 {
        return -1e9;
    }
    let eye = air.eye.xyz;
    return distance(point, eye) - distance(world_at(vec2<f32>(pixel) + 0.5, stored), eye);
}

// What the ray from the water at `origin` along `ray` meets on the screen:
// its pixel and its distance from the eye, and the edge fade there (w 0
// where it meets nothing).
struct SeaHit {
    pixel: vec2<i32>,
    distance: f32,
    weight: f32,
}

fn sea_march(origin: vec3<f32>, ray: vec3<f32>) -> SeaHit {
    var out: SeaHit;
    out.weight = 0.0;
    var step = SEA_FIRST_STEP + SEA_FIRST_STEP_PER_METRE * distance(origin, air.eye.xyz);
    var along = step;
    for (var i = 0u; i < SEA_STEPS; i++) {
        let point = origin + ray * along;
        let seen = sea_on_screen(point);
        if !seen.inside {
            return out;
        }
        let gap = sea_behind(point, seen.pixel);
        if gap > 0.0 && gap < step * SEA_THICKNESS_STEPS + SEA_THICKNESS_BASE {
            out.pixel = seen.pixel;
            out.distance = distance(point, air.eye.xyz);
            out.weight = seen.edge;
            return out;
        }
        step *= SEA_GROWTH;
        along += step;
    }
    return out;
}

// What a reflected screen pixel `q` shows (exposed): the colour pass's
// light with the air in front of the mirrored point, or `sky` where
// nothing is drawn there.
fn sea_mirrored(q: vec2<i32>, air_there: Gathered, sky: vec3<f32>) -> vec3<f32> {
    if textureLoad(depth, q, 0) <= 0.0 {
        return sky;
    }
    let scene = textureLoad(colour, q, 0).rgb * air_there.through + air_there.light * exposure_state.exposure;
    return min(scene, vec3<f32>(60000.0));
}

// The light reflected by the surface along `ray` from `at` (exposed): the
// scene where the march meets it, with the air in front of it (the air
// from the eye to it, inferred close to that from the water), else the
// sky. The facets the pixel does not resolve mirror rays spread up and
// down about it by `spread` pixels (one standard deviation on the
// screen): the scene is gathered along the screen's vertical through the
// mirrored point under that Gaussian, so a bright light is drawn out into
// a streak (in steps where the spread is wide: a broken one).
fn sea_reflection(at: vec3<f32>, ray: vec3<f32>, spread: f32) -> vec3<f32> {
    let sky = min(sky_radiance(ray) * exposure_state.exposure, vec3<f32>(60000.0));
    let hit = sea_march(at, ray);
    if hit.weight <= 0.0 {
        return sky;
    }
    let air_there = upsampled(hit.pixel, hit.distance);
    let sigma = min(spread, SEA_STREAK_MOST);
    if sigma < 0.5 {
        return mix(sky, sea_mirrored(hit.pixel, air_there, sky), hit.weight);
    }
    let rows = i32(air.screen.y) - 1;
    let step = sigma * SEA_STREAK_REACH / f32(SEA_STREAK_TAPS);
    var total = vec3<f32>(0.0);
    var weights = 0.0;
    for (var t = -SEA_STREAK_TAPS; t <= SEA_STREAK_TAPS; t++) {
        let offset = f32(t) * step;
        let weight = exp(-0.5 * (offset / sigma) * (offset / sigma));
        let q = vec2<i32>(hit.pixel.x, clamp(hit.pixel.y + i32(round(offset)), 0, rows));
        total += sea_mirrored(q, air_there, sky) * weight;
        weights += weight;
    }
    return mix(sky, total / weights, hit.weight);
}

// How far the unresolved facets spread the mirrored rays up and down the
// screen (pixels, one standard deviation) at pixel `pixel` seen along
// `view`: a facet tilted by a slope s along the view turns the mirrored
// ray by about 2 s, the slope's spread is the square root of its variance
// along the view, and a pixel spans the angle between its view and the
// next row's.
fn sea_spread(surface: SeaSurface, view: vec3<f32>, pixel: vec2<f32>) -> f32 {
    let next_row = normalize(world_at(pixel + vec2<f32>(0.0, 1.0), 1.0) - air.eye.xyz);
    let pixel_angle = max(length(next_row - view), 1e-6);
    let slope = sqrt(surface.variance.x + 0.5 * SEA_ROUGHNESS * SEA_ROUGHNESS);
    return 2.0 * slope / pixel_angle;
}

// The glint of the light toward `toward` off the surface `surface` seen
// along `view`: the share of the unresolved facets turned to mirror the
// light into the eye, their slopes taken as Gaussian about the resolved
// slope with the variance along the view and across it (Cox and Munk's
// sun glitter; inferred: the title's glint lobe was not traced; a GGX
// lobe's long tail lit the whole sea), over the surface's own roughness.
// Longer along the view, a light's glint stretches toward the eye.
fn sea_glint(surface: SeaSurface, view: vec3<f32>, toward: vec3<f32>) -> f32 {
    let h = normalize(toward - view);
    if h.z <= 1e-3 || toward.z <= 0.0 {
        return 0.0;
    }
    let base = 0.5 * SEA_ROUGHNESS * SEA_ROUGHNESS;
    let spread = surface.variance + vec2<f32>(base);
    // The facet slope that mirrors the light, less the resolved slope.
    let needed = -h.xy / h.z - surface.slope;
    let across = vec2<f32>(-surface.along.y, surface.along.x);
    let along_part = dot(needed, surface.along);
    let across_part = dot(needed, across);
    let density = exp(-0.5 * (along_part * along_part / spread.x + across_part * across_part / spread.y)) / (2.0 * PI * sqrt(spread.x * spread.y));
    let cos_view = max(dot(-view, sea_normal(surface.slope, false)), 0.05);
    return density / (4.0 * pow(h.z, 4.0) * cos_view);
}

// The light leaving the water's surface toward the eye (exposed), at
// `at` for pixel `pixel`: what lies under it (`under`, exposed; seen
// through `path` metres of water, `depth` metres below the surface), the
// scene and the sky reflected and the glint, the reflection fading out
// over the shallows.
fn water_light(at: vec3<f32>, view: vec3<f32>, under: vec3<f32>, path: f32, depth: f32, footprint: f32, pixel: vec2<f32>) -> vec3<f32> {
    let exposure = exposure_state.exposure;
    let surface = sea_surface(at.xy, view, footprint, depth);
    let n = sea_normal(surface.slope, false);
    let cos_view = clamp(dot(-view, n), 0.0, 1.0);
    let fresnel = WATER_F0 + (1.0 - WATER_F0) * pow(1.0 - cos_view, 5.0);
    let direct = direct_light_at(air_point(at));
    let around = textureSampleLevel(irradiance, table_sampler, vec3<f32>(0.0, 0.0, 1.0), 0.0).rgb * PI;
    // What lies under was lit through the water too: from the light down
    // to it, then up to the surface along the view.
    let toward_light = normalize(mix(air.sun.xyz, air.moon.xyz, air.direct_tint.w));
    let down = exp(-WATER_ABSORPTION * min(depth, 50.0) / max(toward_light.z, 0.2));
    let through = exp(-WATER_ABSORPTION * path) * down;
    let lit_below = WATER_SCATTER * (direct * max(air.sun.z, 0.0) + around) / PI;
    let refracted = under * through + lit_below * exposure * (vec3<f32>(1.0) - through);
    // The mirror's ray off the resolved surface, kept above it.
    let r = reflect(view, n);
    let ray = normalize(vec3<f32>(r.xy, max(r.z, 0.01)));
    let glint = direct * sea_glint(surface, view, toward_light) * lit_by_direct(at) * exposure;
    let reflected = sea_reflection(at, ray, sea_spread(surface, view, pixel)) + min(glint, vec3<f32>(60000.0));
    let shore = smoothstep(0.0, SHALLOWS, depth);
    return mix(refracted, reflected, fresnel * shore);
}

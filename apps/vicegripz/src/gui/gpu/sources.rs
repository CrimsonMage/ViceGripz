//! The WGSL sources of the views' programs, each the files it joins, and
//! the list of them all ([`ALL`]). The `.wgsl` files are the source of
//! truth; this file says how they are joined.
//!
//! The app's build script (`build.rs`) compiles this same file: it parses
//! and validates every source in [`ALL`] into naga's IR and embeds the
//! pack in the binary, so the running viewer never parses WGSL
//! (`program_cache`). A new program's source goes here and into [`ALL`].
//! Only `concat!` and `include_str!`: nothing the build script lacks.

/// The scene's program: the models' joins the wind and the sea
/// (`wind.wgsl`) and the families (`scene.wgsl`),
/// the world's (`families/world.wgsl`), the props' (`families/props.wgsl`),
/// the plants' (`families/flora.wgsl`), the hair's (`families/hair.wgsl`),
/// the vehicles' and weapons' (`families/vehicle.wgsl`, their paint
/// records `families/vehicle_paint.wgsl`), the interiors'
/// rooms (`families/interior.wgsl`), the special looks' lobes
/// (`families/lobes.wgsl`), the characters' skin and garments
/// (`families/peds.wgsl`), rain on the world's surfaces
/// (`families/wet.wgsl`) and the ground tiles' terrain term
/// (`families/ground.wgsl`).
pub const SCENE_WGSL: &str = concat!(
    include_str!("scene.wgsl"),
    include_str!("wind.wgsl"),
    include_str!("rooms.wgsl"),
    include_str!("families/world.wgsl"),
    include_str!("families/props.wgsl"),
    include_str!("families/flora.wgsl"),
    include_str!("families/hair.wgsl"),
    include_str!("families/vehicle.wgsl"),
    include_str!("families/vehicle_paint.wgsl"),
    include_str!("families/interior.wgsl"),
    include_str!("families/lobes.wgsl"),
    include_str!("families/peds.wgsl"),
    include_str!("families/wet.wgsl"),
    include_str!("families/ground.wgsl"));
/// The scene's program with glass's and liquids' second blend source
/// (`families/transmit.wgsl`), made where the device blends by two.
pub const TRANSMIT_WGSL: &str = concat!(
    "enable dual_source_blending;\n",
    include_str!("scene.wgsl"),
    include_str!("wind.wgsl"),
    include_str!("rooms.wgsl"),
    include_str!("families/world.wgsl"),
    include_str!("families/props.wgsl"),
    include_str!("families/flora.wgsl"),
    include_str!("families/hair.wgsl"),
    include_str!("families/vehicle.wgsl"),
    include_str!("families/vehicle_paint.wgsl"),
    include_str!("families/interior.wgsl"),
    include_str!("families/lobes.wgsl"),
    include_str!("families/peds.wgsl"),
    include_str!("families/wet.wgsl"),
    include_str!("families/ground.wgsl"),
    include_str!("families/transmit.wgsl"));
/// The sun's shadows traced by rays (`raytrace.rs`), made where the
/// device has ray queries.
pub const RAYTRACE_WGSL: &str = include_str!("raytrace.wgsl");
pub const COMPOSITE_WGSL: &str = include_str!("composite.wgsl");
pub const MIPS_WGSL: &str = include_str!("mips.wgsl");
pub const IBL_WGSL: &str = include_str!("ibl.wgsl");
pub const SSAO_WGSL: &str = include_str!("ssao.wgsl");
/// The screen-space reflections (`reflect.rs`).
pub const REFLECT_WGSL: &str = include_str!("reflect.wgsl");
/// The tree imposters' atlases (`imposter.rs`).
pub const IMPOSTER_WGSL: &str = include_str!("imposter.wgsl");
/// The night's lit windows (`windows.rs`).
pub const WINDOWS_WGSL: &str = include_str!("windows.wgsl");
/// The temporal resolve (`temporal.rs`).
pub const TEMPORAL_WGSL: &str = include_str!("temporal.wgsl");

/// The timecycle's programs (`atmosphere.rs`), each after the shared air
/// and the wind and the sea it holds (`wind.wgsl`).
pub const SKY_WGSL: &str = concat!(include_str!("air.wgsl"), include_str!("wind.wgsl"), include_str!("sky.wgsl"));
pub const ATMOSPHERE_WGSL: &str = concat!(include_str!("air.wgsl"), include_str!("wind.wgsl"), include_str!("atmosphere.wgsl"), include_str!("sea.wgsl"));
pub const EXPOSURE_WGSL: &str = concat!(include_str!("air.wgsl"), include_str!("wind.wgsl"), include_str!("exposure.wgsl"));
pub const GRADE_WGSL: &str = concat!(include_str!("air.wgsl"), include_str!("wind.wgsl"), include_str!("grade.wgsl"));
pub const WATER_WGSL: &str = concat!(include_str!("air.wgsl"), include_str!("wind.wgsl"), include_str!("water.wgsl"));
/// The weather's clouds (`clouds.rs`), after the shared air.
pub const CLOUDS_WGSL: &str = concat!(include_str!("air.wgsl"), include_str!("wind.wgsl"), include_str!("clouds.wgsl"));
/// The particle sprites (`particles.rs`), after the shared air.
pub const PARTICLES_WGSL: &str = concat!(include_str!("air.wgsl"), include_str!("wind.wgsl"), include_str!("particles.wgsl"));

/// Every program's source, by a name for messages: what the build script
/// packs.
pub const ALL: &[(&str, &str)] = &[
    ("scene", SCENE_WGSL),
    ("transmit", TRANSMIT_WGSL),
    ("raytrace", RAYTRACE_WGSL),
    ("composite", COMPOSITE_WGSL),
    ("mips", MIPS_WGSL),
    ("ibl", IBL_WGSL),
    ("ssao", SSAO_WGSL),
    ("reflect", REFLECT_WGSL),
    ("imposter", IMPOSTER_WGSL),
    ("windows", WINDOWS_WGSL),
    ("temporal", TEMPORAL_WGSL),
    ("sky", SKY_WGSL),
    ("atmosphere", ATMOSPHERE_WGSL),
    ("exposure", EXPOSURE_WGSL),
    ("grade", GRADE_WGSL),
    ("water", WATER_WGSL),
    ("clouds", CLOUDS_WGSL),
    ("particles", PARTICLES_WGSL),
];

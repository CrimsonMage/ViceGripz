//! `vicegripz`: looks into the content files of a dump without the
//! title running. Reads the user's own files; writes only where `--out`
//! says, outside the repository.

mod catalogue;
mod census;
mod check;
mod clips;
mod collision;
mod effect_placements;
mod effects;
mod export;
mod gltf;
#[cfg(feature = "gui")]
mod gui;
mod items;
mod names;
#[cfg(feature = "gui")]
mod ocean;
// Parts of its interface (kinematic bodies, impulses, poses) wait for
// their callers, the vehicles and the dynamic props; the command line
// without the window uses only the collision report's part.
#[allow(dead_code)]
mod physics;
// The window's sprite renderer reads the points' fields; the command line
// (`effects --simulate`) only counts them.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
mod ptx;
mod rpf9;
mod show;
mod texture_cache;
mod types;
// The window's programs take the table's block; the command line only
// the wind at a point.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
mod wind_table;
mod world;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "vicegripz",
    version,
    about = "ViceGripz: view the content of an Xbox Series game dump: textures, models, the world, shader records, audio"
)]
struct Cli {
    /// The folder the indexes of archives are kept in (default:
    /// `vicegripz` under the user's cache folder), outside the
    /// repository.
    #[arg(long, global = true)]
    cache: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Read archive tables on demand and save placement overlays.
    Rpf9(rpf9::Arguments),
    /// Index the payloads of an archive, or of every archive under a
    /// folder, by what marks them (the table of contents is not read).
    /// Goes on where an earlier scan stopped.
    Scan { path: PathBuf },
    /// List the entries of a file with what is known of each: the
    /// textures of a texture database, the payloads a scan found in an
    /// archive (or its shader records, or the streams of an audio bank).
    List {
        file: PathBuf,
        /// Entries to print at most.
        #[arg(long)]
        limit: Option<usize>,
        /// Archive: only payloads of this kind (`xml`, `audio`, ...).
        #[arg(long)]
        kind: Option<String>,
        /// Archive: the streams of this audio bank (its number in `list`).
        #[arg(long)]
        streams: Option<String>,
        /// Archive: its shader records instead of its payloads.
        #[arg(long)]
        shaders: bool,
        /// Shader records: unpack each to tell its hardware stages.
        #[arg(long)]
        stages: bool,
        /// Search an archive of more than 2 GiB for shader records too
        /// (reads the whole file).
        #[arg(long)]
        search: bool,
    },
    /// The header of a file and a summary of what it holds.
    Info { file: PathBuf },
    /// Write one entry out: a texture as PNG, a payload of an archive as
    /// its unpacked bytes, a stream of an audio bank as WAV, a shader
    /// record as text.
    Export {
        file: PathBuf,
        /// Its number in `list`, a texture's id (16 hex digits), or for a
        /// shader record its name.
        entry: String,
        /// The file to write, outside the repository: `.png` for a
        /// texture, `.wav` for an audio stream, `.txt` for a shader
        /// record, `.obj` (points) or `.png` (three views) for the
        /// vertices of a memory image, any other name for a payload.
        #[arg(long)]
        out: PathBuf,
        /// Archive: the stream of the audio bank to write as WAV, or the
        /// vertex buffer of a memory image to write alone.
        #[arg(long)]
        stream: Option<usize>,
        /// Archive: `entry` is a shader record.
        #[arg(long)]
        shader: bool,
        /// Texture: the mip to write (0 is the largest; default: the
        /// largest that can be read).
        #[arg(long)]
        mip: Option<u32>,
        /// Texture: array slice, cube face or depth slice.
        #[arg(long, default_value_t = 0)]
        slice: u32,
        /// Texture: write alpha as opaque.
        #[arg(long)]
        opaque: bool,
        /// Texture: every readable mip in one picture.
        #[arg(long)]
        sheet: bool,
        /// Archive: the folder of the texture databases, to draw a
        /// model's picture with its textures.
        #[arg(long)]
        textures: Option<PathBuf>,
    },
    /// Count the files under a directory by kind, and what the texture
    /// databases hold.
    Stats { dir: PathBuf },
    /// Decode every BCPack-packed part of the texture databases under a
    /// dump's folder into the cache folder (`textures/` there), so the
    /// window never unpacks one; parts kept already are passed over. The
    /// window fills the same cache as it goes.
    CacheTextures {
        dir: PathBuf,
        /// Threads that decode side by side.
        #[arg(long, default_value_t = 4)]
        threads: usize,
    },
    /// Count what the memory images of a scanned archive are made of, by
    /// structure: block types (by hash), their sizes and pointers, buffer
    /// records, position-like numbers. Kept in the cache folder.
    Census {
        file: PathBuf,
        /// Read every Nth image.
        #[arg(long, default_value_t = 1)]
        every: usize,
        /// Plot the position-like triples of this block type (hex).
        #[arg(long)]
        positions: Option<String>,
        /// Where the plot goes (PNG, outside the repository).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Where the meshes of a scanned archive lie, seen from above: a dot
    /// per mesh box, and how far they spread.
    Footprints {
        file: PathBuf,
        #[arg(long, default_value_t = 1)]
        every: usize,
        /// The plot (PNG, outside the repository).
        #[arg(long)]
        out: PathBuf,
        /// Plot the position-like numbers inside the mesh images instead
        /// of the mesh boxes.
        #[arg(long)]
        inside: bool,
    },
    /// Count how often the ids of the textures under a folder occur in
    /// the memory images of a scanned archive.
    TextureRefs {
        file: PathBuf,
        /// The folder of the texture databases.
        #[arg(long)]
        textures: PathBuf,
        #[arg(long, default_value_t = 1)]
        every: usize,
    },
    /// Join the placements of a scanned archive's maps to the images that
    /// hold their models, keep the result in the cache folder (the pass
    /// can stop and go on), and say what share of placements find their
    /// model.
    World {
        file: PathBuf,
        /// Plot a dot per placement, from above (PNG, outside the
        /// repository).
        #[arg(long)]
        plot: Option<PathBuf>,
        /// Check the placing instead: every Nth map's stated extents
        /// against the boxes of its entities' models as placed.
        #[arg(long)]
        check_extents: Option<usize>,
    },
    /// Read the title's collision about a point into the physics world
    /// and tell what it costs (needs VG_RPF9_WORKSPACE).
    Collision {
        /// The dump's folder (its scanned archives).
        dir: PathBuf,
        /// The middle: x,y in the world's units.
        #[arg(long, allow_hyphen_values = true)]
        center: String,
        #[arg(long, default_value_t = 150.0)]
        radius: f32,
        /// Balls dropped on it to time a step.
        #[arg(long, default_value_t = 100)]
        balls: usize,
    },
    /// Draw the placements about a point with their models, in software.
    RenderRegion {
        file: PathBuf,
        /// The middle: x,y or x,y,z in the world's units.
        #[arg(long, allow_hyphen_values = true)]
        center: String,
        #[arg(long, default_value_t = 100.0)]
        radius: f32,
        /// The picture (PNG, outside the repository).
        #[arg(long)]
        out: PathBuf,
        /// The folder of the texture databases; without it the picture is
        /// grey.
        #[arg(long)]
        textures: Option<PathBuf>,
        /// Where to look from: turn,tilt in degrees (0,90 is from above
        /// with north up; default 30,35).
        #[arg(long, allow_hyphen_values = true)]
        view: Option<String>,
        /// From straight above, without perspective.
        #[arg(long)]
        top: bool,
        /// The picture's height in pixels (its width is half as much
        /// again).
        #[arg(long, default_value_t = 800)]
        size: u32,
        /// Triangles drawn at most, nearest placements first.
        #[arg(long, default_value_t = 6_000_000)]
        budget: u64,
        /// Levels of detail to draw (default 0,5: the finest).
        #[arg(long)]
        levels: Option<String>,
        /// Choose levels of detail as the files' distances say, seen from
        /// the eye: far things from their coarse models.
        #[arg(long)]
        lod: bool,
        /// Edges only.
        #[arg(long)]
        wire: bool,
        /// A folder of patch files: the placements are drawn as edited.
        #[arg(long)]
        patches: Option<PathBuf>,
        /// Draw nothing above this height (a cut through buildings that
        /// shows their insides).
        #[arg(long, allow_hyphen_values = true)]
        cut: Option<f32>,
    },
    /// Turn an archive's patch file into an overlay: the edited maps'
    /// pages packed again, each in the room of its old stream, as a
    /// list of (offset, bytes) to lay over the archive. The archive is
    /// never written; the overlay is checked by reading through it.
    ApplyPatches {
        file: PathBuf,
        /// The folder of the patch files.
        #[arg(long)]
        patches: PathBuf,
        /// The overlay file (outside the repository).
        #[arg(long)]
        out: PathBuf,
    },
    /// Write the placements about a point with their models as a glTF
    /// binary: a mesh per model, a node per placement, colour textures
    /// embedded.
    ExportRegion {
        /// An archive, or the dump's folder for the world of all.
        path: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        center: String,
        #[arg(long, default_value_t = 100.0)]
        radius: f32,
        /// The file (`.glb`, outside the repository).
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        textures: Option<PathBuf>,
        /// Triangles stored at most, nearest models first.
        #[arg(long, default_value_t = 4_000_000)]
        budget: u64,
        /// Levels of detail by distance from the middle.
        #[arg(long)]
        lod: bool,
        /// A folder of patch files: the placements are written as edited.
        #[arg(long)]
        patches: Option<PathBuf>,
    },
    /// The materials of a model image, and the textures of one of them
    /// side by side in parameter order.
    Materials {
        file: PathBuf,
        /// The item the image starts at.
        entry: usize,
        /// Which material's textures to draw.
        #[arg(long, default_value_t = 0)]
        material: usize,
        /// Where in the image's system segment the drawable starts (the
        /// low 32 bits of a model key, as the window's `pickat` prints
        /// it; `0x` for hexadecimal): for an image of several drawables.
        /// The first drawable by default.
        #[arg(long, value_parser = number_or_hex)]
        at: Option<usize>,
        /// The folder of the texture databases.
        #[arg(long)]
        textures: PathBuf,
        /// The sheet (PNG, outside the repository).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// The shaders the materials of a region's models name: per shader
    /// how many materials and textures, and a model and material that
    /// use it (for `materials`).
    RegionMaterials {
        path: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        center: String,
        #[arg(long, default_value_t = 60.0)]
        radius: f32,
    },
    /// Every model of the scanned archives under a folder by the
    /// category the Models view gives it, per archive, and why the
    /// unknown ones are (counts only).
    Catalogue { dir: PathBuf },
    /// Count what the structures of a scanned archive's model images
    /// give: geometries read, normals against faces, texture coordinates,
    /// materials and the textures they name.
    Models {
        file: PathBuf,
        #[arg(long, default_value_t = 1)]
        every: usize,
        /// The folder of the texture databases, to count the references
        /// they hold.
        #[arg(long)]
        textures: Option<PathBuf>,
    },
    /// Decode textures of a file or of every texture database under a
    /// directory, and streams of the audio banks a scan found in the
    /// archives, and count what fails, by format and reason.
    Check {
        path: PathBuf,
        /// Decode every Nth entry (a texture's every mip, first slice).
        #[arg(long, default_value_t = 1)]
        every: usize,
    },
    /// The types the page directories of scanned archives describe:
    /// how many directories describe each and how many records they
    /// hold, named where a public engine name asked for matches.
    Types {
        /// An archive, or the dump's folder.
        path: PathBuf,
        /// List the types no name asked for matches too.
        #[arg(long)]
        all: bool,
        /// Print the first records of the type with this hash (hex).
        #[arg(long)]
        dump: Option<String>,
    },
    /// Gather the names the plain payloads state (XML and text tokens,
    /// models' own names) into a dictionary of hashes, kept in the cache
    /// folder, and say how much of the world they name: scenario types,
    /// their activity groups, the interactables. Prints counts only.
    Names {
        /// An archive, or the dump's folder.
        path: PathBuf,
    },
    /// The particle effect library of a scanned `data.rpf`: per effect
    /// list its effect, emitter and particle rules, and the totals; or
    /// one effect's tree. Prints to the terminal only.
    Effects {
        /// The dump's `data.rpf`, scanned.
        file: PathBuf,
        /// An effect to print: its name, or its hash (8 hex digits).
        #[arg(long)]
        effect: Option<String>,
        /// The particle texture database (default
        /// `data/ttdb/vfx/ttdb_vfx.ttpf` beside the archive), to describe
        /// the textures an effect names.
        #[arg(long)]
        textures: Option<PathBuf>,
        /// With `--effect`: play it this many seconds on the CPU (`ptx`)
        /// and print its particles and points as it goes, and the time a
        /// step takes.
        #[arg(long)]
        simulate: Option<f32>,
    },
    /// The ambient particle effects a region of the world places: how
    /// many, the distinct effects with their counts, a few with their
    /// places. Prints to the terminal only.
    EffectPlacements {
        /// The world's archive (`levels.rpf`), scanned.
        file: PathBuf,
        /// The region: x,y,radius.
        #[arg(long, allow_hyphen_values = true)]
        world: String,
        /// The dump's `data.rpf`, scanned (default: beside `file`).
        #[arg(long)]
        data: Option<PathBuf>,
    },
    /// The clip dictionaries of an animation archive (listed once into
    /// the cache folder), and what a clip's animations hold. Prints to
    /// the terminal only.
    Clips {
        /// The animation archive (`anim.rpf`), scanned.
        file: PathBuf,
        /// Only dictionaries whose name contains this, with their clips.
        #[arg(long)]
        filter: Option<String>,
        /// A clip to look into: `<dictionary>/<clip>`.
        #[arg(long)]
        clip: Option<String>,
    },
    /// Draw a region offscreen with the title's own programs (decompiled
    /// into naga IR by 6StarWarrant's shader lab), into the title's
    /// G-buffer: an experiment apart from the WGSL renderer. Parts whose
    /// programs are not translated are skipped and counted.
    #[cfg(feature = "gui")]
    TitleRender {
        /// The dump's folder (its scanned archives, `shaders.rpf`).
        dir: PathBuf,
        /// The middle: x,y or x,y,z in the world's units.
        #[arg(long, allow_hyphen_values = true)]
        center: String,
        #[arg(long, default_value_t = 40.0)]
        radius: f32,
        /// Where to look from: turn,tilt in degrees (default 30,20), or
        /// `world` for the World view's own framing of the region, or
        /// `eye:x:y:z:turn:tilt` as the window's self-test step sets it.
        #[arg(long, allow_hyphen_values = true)]
        view: Option<String>,
        /// The colour target's picture (PNG, outside the repository); the
        /// G-buffer's targets go beside it.
        #[arg(long)]
        out: PathBuf,
        /// The picture's height in pixels (its width half as much again).
        #[arg(long, default_value_t = 720)]
        size: u32,
        /// The picture's width (default half as much again as its height).
        #[arg(long)]
        width: Option<u32>,
        /// Leave out pairs whose programs' names contain one of these
        /// (comma-separated; counted as skipped).
        #[arg(long)]
        skip: Option<String>,
        /// The shader lab's snapshot folder (`ir.pack`, `index.jsonl`);
        /// default `$VG_TITLE_PACK`.
        #[arg(long)]
        pack: Option<PathBuf>,
        /// Only these material shaders (comma-separated names).
        #[arg(long)]
        only: Option<String>,
        /// Textures at most this many texels a side.
        #[arg(long, default_value_t = 512)]
        texture_side: u32,
        /// Show a probe in the colour target: `coordinates` (the colour
        /// map's texture coordinates) or `texture` (the texture at the
        /// material's table place 0).
        #[arg(long)]
        probe: Option<String>,
        /// Also write `<stem>-overlay.png`: the colour target with each
        /// drawn part's points as ViceGripz decodes them, projected by the
        /// same camera (red), to check where the title's programs put them.
        #[arg(long)]
        overlay: bool,
        /// Feed zeros instead to the bindings of these feeds (comma-separated
        /// names as the report prints them: `WordTable`, `UvTransforms`,
        /// `Transforms`...), to tell an input from a translation fault.
        #[arg(long)]
        zero_feeds: Option<String>,
        /// Draw the largest draw of this mesh program (its key, 16 hex
        /// digits; `key:name` the largest of a model whose name holds
        /// `name`) again with its positions and outputs copied out, and set
        /// them beside ViceGripz's decode of the same points and streams
        /// (`<stem>-capture.txt`).
        #[arg(long)]
        capture: Option<String>,
    },
    /// Browse a dump in a window: its files, textures and shader records.
    #[cfg(feature = "gui")]
    Gui {
        /// The dump's folder (default: the one browsed last).
        dir: Option<PathBuf>,
        /// A file to open at once.
        #[arg(long)]
        open: Option<PathBuf>,
        /// An entry of that file to pick (its number in `list`).
        #[arg(long)]
        entry: Option<usize>,
        /// Show a texture database as thumbnails.
        #[arg(long)]
        thumbnails: bool,
        /// Show a texture by one channel as grey: r, g, b or a (else
        /// its colour).
        #[arg(long)]
        channel: Option<char>,
        /// Write a picture of the window here (outside the repository)
        /// once it has drawn, then close it: a self-test.
        #[arg(long)]
        screenshot: Option<PathBuf>,
        /// Show a region of the opened archive's world: x,y,radius.
        #[arg(long, allow_hyphen_values = true)]
        world: Option<String>,
        /// With `--world`, for the self-test: steps done once the region
        /// is loaded, in order, of `pick` (the placement in the middle
        /// of the view), `select2` (and the one beside it, as a click
        /// with Ctrl), `move` (the picked ones, up and turned), `gizmo`
        /// (the picked ones along x, as a drag of the gizmo's arrow),
        /// `scale`, `revert` (the first edit of the list), `save` and
        /// `load` (the patches, in the `--patches` folder), `lod` (levels of
        /// detail by distance, the default) and `finest` (the finest
        /// levels within the radius instead; each loads the region
        /// again), `fly`,
        /// `stream` (fly on past the region: levels of detail chosen
        /// again, far models dropped), `lists` (the places and the region's
        /// models shown), `wire`, `textured` and `flat` (the flat colours
        /// off and on), `flymap` (fly the whole map from the middle; with
        /// a radius of 0 in `--world` it starts at once), `forward:<m>`,
        /// `up:<m>`, `turn:<degrees>`, `tilt:<degrees>`,
        /// `teleport:x:y[:z]`, `hide:<category>`, `show:<category>`,
        /// `only:<category>` (point, door, ladder, timed, activity, set,
        /// interior, standin, terrain, dynamic, light, structure, prop),
        /// `hour:<h>` (only what exists then), `next:<category>` (fly
        /// to the nearest of it in the world and pick it), `pickpoint` (the
        /// scenario point nearest the middle of the view), the Map's
        /// `mapat:x:y`, `mapzoom:<m a point>`, `mappan:dx:dy`,
        /// `mapwheel:<n>`, `mapfit`, `mapclick:fx:fy`, `tab:map|region`,
        /// the minimap's `minimap:on|off|rotate|north|size:<pt>|span:<m>`
        /// and `minimapclick:fx:fy`, `compass:on|off`, `foldfiles`,
        /// `foldside`; separated by commas.
        #[arg(long)]
        smoke: Option<String>,
        /// A folder of patch files: read once the world is open, and
        /// where Save writes.
        #[arg(long)]
        patches: Option<PathBuf>,
        /// The look: sunset (the default), neon-night or ocean-dusk
        /// (else the one chosen last in the window).
        #[arg(long)]
        theme: Option<String>,
        /// The window's size in points, `WIDTHxHEIGHT` (default
        /// 1500x900).
        #[arg(long)]
        size: Option<String>,
    },
}

/// A window's size as typed: `WIDTHxHEIGHT`.
#[cfg(feature = "gui")]
fn window_size(text: &str) -> Result<[f32; 2]> {
    let (w, h) = text.split_once(['x', 'X']).ok_or_else(|| anyhow::anyhow!("--size takes WIDTHxHEIGHT"))?;
    let (w, h): (f32, f32) = (w.trim().parse()?, h.trim().parse()?);
    anyhow::ensure!(w >= 320.0 && h >= 240.0, "--size: at least 320x240");
    Ok([w, h])
}

/// `--capture`'s mesh program key and, after a colon, the part of a
/// model's name that picks the draw.
#[cfg(feature = "gui")]
fn capture_choice(text: &str) -> Result<(u64, Option<String>)> {
    let (key, model) = text.split_once(':').map_or((text, None), |(k, m)| (k, Some(m.to_owned())));
    let key = u64::from_str_radix(key, 16).map_err(|_| anyhow::anyhow!("--capture takes a mesh program's key, 16 hex digits, and optionally :<model name part>"))?;
    Ok((key, model))
}

/// A region as typed: x,y,radius.
fn region(text: &str) -> Result<[f32; 3]> {
    let parts: Vec<f32> = text
        .split(',')
        .map(|p| p.trim().parse())
        .collect::<Result<_, _>>()
        .map_err(|_| anyhow::anyhow!("--world takes x,y,radius"))?;
    <[f32; 3]>::try_from(parts).map_err(|_| anyhow::anyhow!("--world takes x,y,radius"))
}

/// Output cut off by the reader (`| head`) ends the program quietly.
fn quiet_on_closed_pipe() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if info.to_string().contains("Broken pipe") {
            std::process::exit(0);
        }
        usual(info);
    }));
}

fn main() -> Result<()> {
    quiet_on_closed_pipe();
    let cli = Cli::parse();
    let cache = || items::cache(cli.cache.as_deref());
    match cli.command {
        Command::Rpf9(args) => args.run(cli.cache.as_deref()),
        Command::Scan { path } => items::run_scan(&path, &cache()?),
        Command::Footprints {
            file,
            every,
            out,
            inside,
        } => {
            if inside {
                census::places_in_mesh_images(&file, &cache()?, every, &out)
            } else {
                census::footprints(&file, &cache()?, every, &out)
            }
        }
        Command::TextureRefs {
            file,
            textures,
            every,
        } => census::texture_refs(&file, &cache()?, &textures, every),
        Command::Census {
            file,
            every,
            positions,
            out,
        } => {
            let positions = positions
                .map(|hex| u32::from_str_radix(&hex, 16))
                .transpose()?;
            census::run(
                &file,
                &cache()?,
                &census::Options {
                    every,
                    positions,
                    out: out.as_deref(),
                },
            )
        }
        Command::List {
            file,
            limit,
            kind,
            streams,
            shaders,
            stages,
            search,
        } => show::list(
            &file,
            &show::ListOptions {
                limit: limit.unwrap_or(usize::MAX),
                kind,
                streams,
                shaders,
                stages,
                search,
                cache: cli.cache,
            },
        ),
        Command::Info { file } => show::info(&file, cli.cache.as_deref()),
        Command::Export {
            file,
            entry,
            out,
            stream,
            shader,
            mip,
            slice,
            opaque,
            sheet,
            textures,
        } => export::run(
            &file,
            &entry,
            &out,
            &export::Options {
                texture: export::TextureOptions {
                    mip,
                    slice,
                    opaque,
                    sheet,
                },
                stream,
                shader,
                cache: cli.cache,
                textures,
            },
        ),
        Command::World {
            file,
            plot,
            check_extents,
        } => match check_extents {
            Some(every) => world::check_extents(&file, &cache()?, every),
            None => world::run(&file, &cache()?, plot.as_deref()),
        },
        Command::RenderRegion {
            file,
            center,
            radius,
            out,
            textures,
            view,
            top,
            size,
            budget,
            levels,
            lod,
            wire,
            patches,
            cut,
        } => world::render_region(
            &file,
            &cache()?,
            &world::RegionOptions {
                centre: &center,
                radius,
                out: &out,
                textures: textures.as_deref(),
                view: view.as_deref(),
                top,
                size,
                budget,
                levels: levels.as_deref(),
                by_distance: lod,
                wire,
                patches: patches.as_deref(),
                cut,
            },
        ),
        Command::ApplyPatches { file, patches, out } => {
            world::apply_patches(&file, &cache()?, &patches, &out)
        }
        Command::ExportRegion {
            path,
            center,
            radius,
            out,
            textures,
            budget,
            lod,
            patches,
        } => world::export_region(
            &path,
            &cache()?,
            &world::RegionOptions {
                centre: &center,
                radius,
                out: &out,
                textures: textures.as_deref(),
                view: None,
                top: false,
                size: 0,
                budget,
                levels: None,
                by_distance: lod,
                wire: false,
                patches: patches.as_deref(),
                cut: None,
            },
        ),
        Command::RegionMaterials { path, center, radius } => {
            world::region_materials(&path, &cache()?, &center, radius)
        }
        Command::Materials {
            file,
            entry,
            material,
            at,
            textures,
            out,
        } => world::materials(&file, &cache()?, (entry, at), material, &textures, out.as_deref()),
        Command::Models {
            file,
            every,
            textures,
        } => world::models(&file, &cache()?, every, textures.as_deref()),
        Command::Stats { dir } => show::stats(&dir),
        Command::CacheTextures { dir, threads } => texture_cache::run(&dir, &cache()?, threads),
        Command::Catalogue { dir } => catalogue::run(&dir, &cache()?),
        Command::Types { path, all, dump } => {
            let dump = dump.map(|hex| u32::from_str_radix(&hex, 16)).transpose()?;
            types::run(&path, &cache()?, all, dump)
        }
        Command::Names { path } => names::run(&path, &cache()?),
        Command::Collision { dir, center, radius, balls } => {
            let centre: Vec<f32> = center.split(',').map(|v| v.trim().parse()).collect::<Result<_, _>>().map_err(|_| anyhow::anyhow!("--center takes x,y"))?;
            let [x, y] = centre[..] else { anyhow::bail!("--center takes x,y") };
            collision::run(&dir, &cache()?, [x, y], radius, balls)
        }
        Command::Effects { file, effect, textures, simulate } => effects::run(&file, &cache()?, effect.as_deref(), textures.as_deref(), simulate),
        Command::EffectPlacements { file, world, data } => effect_placements::run(&file, &cache()?, region(&world)?, data.as_deref()),
        Command::Clips { file, filter, clip } => clips::run(&file, &cache()?, filter.as_deref(), clip.as_deref()),
        Command::Check { path, every } => check::run(&path, every, &cache()?),
        #[cfg(feature = "gui")]
        Command::TitleRender { dir, center, radius, view, out, size, width, skip, pack, only, texture_side, probe, overlay, zero_feeds, capture } => {
            let pack = pack.or_else(|| std::env::var_os("VG_TITLE_PACK").map(PathBuf::from)).ok_or_else(|| anyhow::anyhow!("name the shader lab's snapshot with --pack or VG_TITLE_PACK"))?;
            gui::title_render::run(&gui::title_render::Options {
                dump: &dir,
                cache: &cache()?,
                centre: &center,
                radius,
                view: view.as_deref(),
                out: &out,
                size,
                pack: &pack,
                only: only.map(|o| o.split(',').map(|s| s.trim().to_owned()).collect()),
                skip: skip.map_or_else(Vec::new, |s| s.split(',').map(|w| w.trim().to_owned()).collect()),
                width,
                texture_side,
                probe: probe.map(|p| gui::title_render::probe(&p)).transpose()?,
                overlay,
                zero_feeds: zero_feeds.map_or_else(Vec::new, |s| s.split(',').map(|w| w.trim().to_owned()).collect()),
                capture: capture.map(|text| capture_choice(&text)).transpose()?,
            })
        }
        #[cfg(feature = "gui")]
        Command::Gui {
            dir,
            open,
            entry,
            thumbnails,
            channel,
            screenshot,
            world,
            smoke,
            patches,
            theme,
            size,
        } => gui::run(gui::Options {
            dir,
            cache: cache()?,
            open,
            entry,
            thumbnails,
            channel: match channel {
                Some(c) => gui::Channel::One("rgba".find(c.to_ascii_lowercase()).ok_or_else(|| anyhow::anyhow!("--channel takes r, g, b or a"))?),
                None => gui::Channel::Rgb,
            },
            screenshot,
            world: world.map(|text| region(&text)).transpose()?,
            smoke: smoke.map_or_else(Vec::new, |s| s.split(',').map(str::to_owned).collect()),
            patches,
            theme: theme.map(|t| t.replace('-', "")),
            size: size.map(|s| window_size(&s)).transpose()?,
        }),
    }
}

/// A number written in decimal, or in hexadecimal after `0x`.
fn number_or_hex(text: &str) -> Result<usize, std::num::ParseIntError> {
    match text.strip_prefix("0x") {
        Some(hex) => usize::from_str_radix(hex, 16),
        None => text.parse(),
    }
}

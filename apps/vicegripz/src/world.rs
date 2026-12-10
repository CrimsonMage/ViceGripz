//! `world`, `render-region` and `models`: the placements of an archive
//! joined to its models, a picture of a region, and counts of what the
//! models' structures give.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use vg_content::map::Mapped;
use vg_content::raster::Camera;
use vg_content::scan::Kind;
use vg_content::sources::Found;
use vg_content::textures::Library;
use vg_content::world::{self, FINEST, Opened, World};
use vg_content::{image, mesh, model, scene};

/// The world of `path` (an archive, or a folder of them), its indexes
/// built or gone on with where they are not whole.
pub(crate) fn open(path: &Path, cache: &Path) -> Result<Opened> {
    let mut last = std::time::Instant::now();
    let opened = world::open(cache, path, |file, done, items| {
        if last.elapsed().as_secs() >= 5 {
            last = std::time::Instant::now();
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            eprintln!("  {name}: {:.1}%", done as f64 * 100.0 / items.max(1) as f64);
        }
        true
    })?;
    for file in &opened.unscanned {
        eprintln!("  {}: not scanned to the end, left out", file.display());
    }
    if opened.archives.is_empty() {
        bail!("{}: no scanned archive with maps or models", path.display());
    }
    Ok(opened)
}

fn percent(part: u64, whole: u64) -> String {
    format!("{:.2}%", part as f64 * 100.0 / whole.max(1) as f64)
}

/// Builds the world index of an archive, or of every archive under a
/// folder, and says what it holds.
pub fn run(path: &Path, cache: &Path, plot: Option<&Path>) -> Result<()> {
    if let Some(out) = plot {
        vg_content::ensure_outside_repo(out)?;
    }
    let Opened { archives, world, .. } = open(path, cache)?;
    for (n, archive) in archives.iter().enumerate() {
        let of = |a: u8| usize::from(a) == n;
        println!(
            "{}: {} placements, {} models named",
            archive.path.display(),
            world.index.placements.iter().filter(|p| of(p.archive)).count(),
            world.index.models.iter().filter(|m| of(m.archive)).count()
        );
    }
    let c = &world.index.counts;
    println!(
        "maps {} with {} placements; directories with entities in a space of their own {} ({} entities, left out); {} archetypes defined",
        c.maps,
        world.index.placements.len(),
        c.other_directories,
        c.other_entities,
        world.index.archetypes.len()
    );
    println!(
        "images with models: {} drawables, {} fragments, {} dictionaries; {} models named; {} images of pages that are none; {} payloads unreadable",
        c.images[0],
        c.images[1],
        c.images[2],
        world.index.models.len(),
        c.other_images,
        c.unreadable
    );
    {
        use vg_content::marks::{ALWAYS, mark};
        let index = &world.index;
        let marked = |m: u16| index.placements.iter().filter(|p| p.marks & m != 0 || world.archetype(p.model).is_some_and(|a| a.marks & m != 0)).count();
        let timed_archetypes = index.archetypes.iter().filter(|a| a.hours != ALWAYS).count();
        let timed = index.placements.iter().filter(|p| world.archetype(p.model).is_some_and(|a| a.hours != ALWAYS)).count();
        println!(
            "marks: placements with a door {}, a ladder {}, scenario points of their own {}, a light {}, other extensions {}; of interiors' optional sets {}; time archetypes {} placed {} times; scenario points in the world {} ({} with time windows)",
            marked(mark::DOOR),
            marked(mark::LADDER),
            marked(mark::POINTS),
            marked(mark::LIGHT),
            marked(mark::PARTICLE | mark::EXPLOSION | mark::AUDIO | mark::WIND | mark::OTHER),
            marked(mark::SET),
            timed_archetypes,
            timed,
            index.points.len(),
            index.points.iter().filter(|p| p.hours != ALWAYS).count()
        );
    }
    let inner = &world.index.interiors;
    let ic = &inner.counts;
    println!(
        "interiors: {} defined in {} directories, {} placed by {} of the maps' {} instances; {} entities placed in the world through them; of the {} entities in directories without a map's root {} are listed by an interior ({}), {} are in interiors' directories and listed by none (optional sets), {} in {} groups (placed by nothing found); {} directories that describe entities or interiors did not load",
        inner.interiors,
        ic.directories,
        inner.used,
        inner.found,
        inner.instances,
        inner.entities,
        ic.listed + ic.unlisted + ic.grouped,
        ic.listed,
        percent(ic.listed, ic.listed + ic.unlisted + ic.grouped),
        ic.unlisted,
        ic.grouped,
        ic.groups,
        ic.unreadable
    );
    let line = |what: &str, levels: &[u8]| {
        let j = world.joined(levels);
        println!(
            "  {what:<26} {:>9} placements: {} name a model, {} exactly one; {:>7} distinct names: {} name a model, {} exactly one",
            j[0],
            percent(j[1], j[0]),
            percent(j[2], j[0]),
            j[3],
            percent(j[4], j[3]),
            percent(j[5], j[3])
        );
    };
    line("all levels of detail", &[]);
    line("the finest (0 and 5)", &FINEST);
    for level in 0..=6u8 {
        line(&format!("level {level}"), &[level]);
    }
    let (low, high) = world.extent();
    println!(
        "placements stand between ({:.0}, {:.0}) and ({:.0}, {:.0})",
        low[0], low[1], high[0], high[1]
    );
    if let Some(out) = plot {
        let overview = world::Overview::new(&world, 1400);
        crate::export::write_png(out, &overview.image)?;
        println!("a dot per placement, from above -> {}", out.display());
    }
    Ok(())
}

/// The box about the models of `placements` as `variant` places them;
/// `None` if a model is not known.
fn union(
    world: &World,
    placements: &[world::Placement],
    variant: fn(&world::Placement) -> world::Placement,
) -> Option<([f32; 3], [f32; 3])> {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in placements {
        let model = world.model(p.model)?;
        let placed = variant(p);
        for corner in 0..8 {
            let at: [f32; 3] = std::array::from_fn(|axis| {
                if corner >> axis & 1 == 0 {
                    model.low[axis]
                } else {
                    model.high[axis]
                }
            });
            let at = placed.place(at);
            for axis in 0..3 {
                low[axis] = low[axis].min(at[axis]);
                high[axis] = high[axis].max(at[axis]);
            }
        }
    }
    Some((low, high))
}

type Variant = fn(&world::Placement) -> world::Placement;

/// The three ways [`check_extents`] places a model.
const VARIANTS: [(&str, Variant); 3] = [
    ("the stored turn's inverse, scaled", |p| *p),
    ("the stored turn's inverse, not scaled", |p| world::Placement {
        scale: [1.0, 1.0],
        ..*p
    }),
    ("the stored turn as it is, scaled", |p| world::Placement {
        rotation: [-p.rotation[0], -p.rotation[1], -p.rotation[2], p.rotation[3]],
        ..*p
    }),
];

/// How a map's stated extents are met by the boxes of its entities'
/// models, placed three ways: as this reader places them (the stored
/// turn's inverse, scaled), the same without the scale, and with the
/// stored turn as it is. A check of the placing by the files' own
/// numbers.
pub fn check_extents(path: &Path, cache: &Path, every: usize) -> Result<()> {
    let Opened { archives, world, .. } = open(path, cache)?;
    let mut maps: Vec<(u8, u32)> = world.index.placements.iter().map(|p| (p.archive, p.item)).collect();
    maps.dedup();
    let (mut read, mut whole, mut turned) = (0u64, 0u64, 0u64);
    let mut met = [0u64; 3];
    let mut worst: [Vec<f32>; 3] = Default::default();
    for &(archive, item) in maps.iter().step_by(every.max(1)) {
        let archive = &archives[usize::from(archive)];
        let system = image::load_system(archive.file.bytes(), &archive.items, item as usize)?;
        let Some(map) = system.as_deref().and_then(world::placements) else {
            continue;
        };
        let Some((low, high)) = map.extents else {
            continue;
        };
        read += 1;
        if union(&world, &map.placements, VARIANTS[0].1).is_none() {
            continue;
        }
        whole += 1;
        // Only a map with a turned entity tells the ways apart.
        let is_turned = |p: &world::Placement| p.rotation[3].abs() < 0.999;
        if !map.placements.iter().any(is_turned) {
            continue;
        }
        turned += 1;
        for (n, (_, variant)) in VARIANTS.iter().enumerate() {
            let (l, h) = union(&world, &map.placements, *variant).unwrap_or_default();
            let error = (0..3)
                .map(|a| (l[a] - low[a]).abs().max((h[a] - high[a]).abs()))
                .fold(0f32, f32::max);
            met[n] += u64::from(error <= 0.05);
            worst[n].push(error);
        }
    }
    println!(
        "maps read {read} (every {every}); every entity's model known in {whole}; of those with a turned entity {turned}"
    );
    for (n, (name, _)) in VARIANTS.iter().enumerate() {
        worst[n].sort_by(f32::total_cmp);
        let median = worst[n].get(worst[n].len() / 2).copied().unwrap_or(0.0);
        println!(
            "  {name:<40} the models' boxes fill the stated extents to 5 cm in {} ({}); median of the largest error {median:.4}",
            met[n],
            percent(met[n], turned)
        );
    }
    Ok(())
}

pub struct RegionOptions<'a> {
    /// x, y and optionally z of the middle.
    pub centre: &'a str,
    pub radius: f32,
    pub out: &'a Path,
    /// The folder of the texture databases; none draws grey.
    pub textures: Option<&'a Path>,
    /// Turn and tilt of the view in degrees.
    pub view: Option<&'a str>,
    /// From straight above, without perspective.
    pub top: bool,
    pub size: u32,
    pub budget: u64,
    pub levels: Option<&'a str>,
    /// Levels of detail by the distance from the eye.
    pub by_distance: bool,
    pub wire: bool,
    /// A folder of patch files to apply to the placements first.
    pub patches: Option<&'a Path>,
    /// Nothing above this height is drawn.
    pub cut: Option<f32>,
}

pub(crate) fn numbers<T: std::str::FromStr>(text: &str, what: &str) -> Result<Vec<T>> {
    text.split(',')
        .map(|part| {
            part.trim()
                .parse()
                .map_err(|_| anyhow!("{what}: {part:?} is not a number"))
        })
        .collect()
}

/// The height the placements about a point stand at: the middle one's.
pub(crate) fn ground(world: &World, centre: [f32; 2], radius: f32) -> f32 {
    let mut heights: Vec<f32> = world
        .within(centre, radius)
        .iter()
        .map(|&p| world.index.placements[p as usize].position[2])
        .collect();
    heights.sort_by(f32::total_cmp);
    heights.get(heights.len() / 2).copied().unwrap_or(0.0)
}

fn camera(options: &RegionOptions, target: [f32; 3]) -> Result<Camera> {
    if options.top {
        return Ok(Camera::above(target, options.radius * 2.0));
    }
    let view: Vec<f32> = numbers(options.view.unwrap_or("30,35"), "--view")?;
    if view.len() != 2 {
        bail!("--view takes turn,tilt in degrees");
    }
    let distance = options.radius * 1.6;
    Ok(Camera::orbit(target, distance, view[0].to_radians(), view[1].to_radians()))
}

/// The world of `path` with the patches under `patches` applied.
pub(crate) fn open_patched(path: &Path, cache: &Path, patches: Option<&Path>) -> Result<(Vec<world::Archive>, World)> {
    let Opened { archives, mut world, .. } = open(path, cache)?;
    if let Some(dir) = patches {
        let patches = vg_content::patch::load(dir, &archives).map_err(|e| anyhow!(e))?;
        let (patched, found, lost) = vg_content::patch::apply(world, &patches);
        world = patched;
        println!("patches: {found} edits applied, {lost} name no placement");
    }
    Ok((archives, world))
}

/// Draws the placements about a point with their models, in software.
pub fn render_region(path: &Path, cache: &Path, options: &RegionOptions) -> Result<()> {
    vg_content::ensure_outside_repo(options.out)?;
    let centre: Vec<f32> = numbers(options.centre, "--center")?;
    if !(2..=3).contains(&centre.len()) {
        bail!("--center takes x,y or x,y,z");
    }
    let levels: Vec<u8> = match options.levels {
        Some(text) => numbers(text, "--levels")?,
        None => FINEST.to_vec(),
    };
    let (archives, world) = open_patched(path, cache, options.patches)?;
    let flat = [centre[0], centre[1]];
    let height = centre
        .get(2)
        .copied()
        .unwrap_or_else(|| ground(&world, flat, options.radius.min(500.0)));
    let target = [centre[0], centre[1], height];
    let camera = camera(options, target)?;
    // By distance, what is drawn is chosen as the eye sees it.
    let region = if options.by_distance {
        let reach = options.radius + camera.span.max(options.radius);
        scene::region(&world, camera.eye, reach * 2.0, scene::Rule::Distance)
    } else {
        scene::region(&world, target, options.radius, scene::Rule::Levels(&levels))
    };
    let library = match options.textures {
        Some(dir) => Some(Library::open(dir).with_context(|| dir.display().to_string())?.0.with_cache(cache)),
        None => None,
    };
    let started = std::time::Instant::now();
    let (picture, drawn) = scene::picture(
        &archives,
        &world,
        &region,
        &scene::Options {
            camera,
            width: options.size * 3 / 2,
            height: options.size,
            budget: options.budget,
            library: library.as_ref(),
            texture_side: 256,
            wire: options.wire,
            cut: options.cut,
        },
    );
    crate::export::write_png(options.out, &picture)?;
    println!(
        "about ({:.1}, {:.1}, {:.1}), radius {}: {} placements drawn of {} models ({} triangles, {} of {} parts textured with {} textures); not drawn: {} whose model no image names, {} of other levels of detail, {} over the budget of {} triangles, {} models that did not load; {:.1} s -> {}",
        target[0],
        target[1],
        target[2],
        options.radius,
        drawn.placements,
        drawn.models,
        drawn.triangles,
        drawn.textured_parts,
        drawn.parts,
        drawn.textures,
        drawn.unresolved,
        drawn.other_levels,
        drawn.over_budget,
        options.budget,
        drawn.failed,
        started.elapsed().as_secs_f32(),
        options.out.display()
    );
    Ok(())
}

/// A page as a zlib stream, packed as the archives' own pages are.
fn pack(page: &[u8]) -> Vec<u8> {
    let mut packer = libdeflater::Compressor::new(libdeflater::CompressionLvl::best());
    let mut out = vec![0u8; packer.zlib_compress_bound(page.len())];
    let length = packer.zlib_compress(page, &mut out).unwrap_or(0);
    out.truncate(length);
    out
}

/// A page as a zlib stream from the slower packer, which tries longer
/// for a shorter stream.
fn pack_harder(page: &[u8]) -> Vec<u8> {
    let options = zopfli::Options {
        iteration_count: std::num::NonZeroU64::new(60).unwrap_or(std::num::NonZeroU64::MIN),
        ..zopfli::Options::default()
    };
    let mut out = Vec::new();
    match zopfli::compress(options, zopfli::Format::Zlib, page, &mut out) {
        Ok(()) => out,
        // A stream that fits nowhere.
        Err(_) => vec![0; page.len() + 64],
    }
}

/// Turns an archive's patch into an overlay file (the pages of the
/// edited maps packed again, each in the room of its old stream), and
/// checks it by reading the archive through it. The archive is opened
/// for reading only.
pub fn apply_patches(file: &Path, cache: &Path, patches: &Path, out: &Path) -> Result<()> {
    use vg_content::patch::{self, Overlay, Patch};
    vg_content::ensure_outside_repo(out)?;
    let scanned = crate::items::index_of(cache, file)?;
    let mapped = Mapped::open(file)?;
    let bytes = mapped.bytes();
    let path = Patch::path(patches, file);
    let text = std::fs::read_to_string(&path).with_context(|| path.display().to_string())?;
    let found = Patch::parse(&text).map_err(|e| anyhow!("{}: {e}", path.display()))?;
    if !found.is_for(bytes) {
        bail!("{}: made for another file than this archive", path.display());
    }
    let mut maps: Vec<u32> = found.edits.keys().map(|k| k.0).collect();
    maps.dedup();
    let mut overlay = Overlay {
        size: bytes.len() as u64,
        header: patch::hash(&bytes[..bytes.len().min(64)]),
        pieces: Vec::new(),
    };
    let (mut written, mut refused) = (Vec::new(), 0);
    for &map in &maps {
        match patch::repack(bytes, &scanned.items, map as usize, &found, &pack, &pack_harder) {
            Ok(packed) => {
                println!(
                    "map at payload {map}: {} entities written, {} page(s) packed again ({} by the slower packer), {} byte(s) to spare; the packer gives the file's own stream for the page as it was: {}",
                    packed.entities,
                    packed.pages,
                    packed.harder,
                    packed.spare,
                    if packed.same_packer { "yes" } else { "NO" }
                );
                overlay.pieces.extend(packed.pieces);
                written.push(map);
            }
            Err(why) => {
                refused += 1;
                println!("map at payload {map}: not written in place: {why:?}");
            }
        }
    }
    std::fs::write(out, overlay.to_bytes()).with_context(|| out.display().to_string())?;
    // Read back through the overlay: a private copy of the archive with
    // the pieces laid over it, read by the same reader.
    let mut copy = vg_content::map::PrivateCopy::open(file)?;
    let kept = Overlay::from_bytes(&std::fs::read(out)?).ok_or_else(|| anyhow!("the overlay does not read back"))?;
    if !kept.lay_over(copy.bytes_mut()) {
        bail!("the overlay does not lie over this archive");
    }
    let mut as_edited = 0;
    for &map in &written {
        let before = image::load_system(bytes, &scanned.items, map as usize)?;
        let after = image::load_system(copy.bytes(), &scanned.items, map as usize)?;
        let expected = before.as_deref().and_then(|s| patch::edited(s, &found, map));
        as_edited += usize::from(expected.map(|e| e.0) == after);
    }
    let covered: u64 = kept.pieces.iter().map(|p| p.1.len() as u64).sum();
    let differing: u64 = kept
        .pieces
        .iter()
        .map(|(at, piece)| {
            let old = &bytes[*at as usize..*at as usize + piece.len()];
            old.iter().zip(piece).filter(|(a, b)| a != b).count() as u64
        })
        .sum();
    println!(
        "{} map(s) of {} written ({refused} refused): {} piece(s), {covered} bytes laid over the archive ({differing} of them differ from the file's) -> {}",
        written.len(),
        maps.len(),
        kept.pieces.len(),
        out.display()
    );
    println!(
        "read back through the overlay: {as_edited} of {} maps unpack to exactly their pages with the edits and nothing else changed; the archive itself was not written",
        written.len()
    );
    Ok(())
}

/// Textures are written into a `.glb` at this many texels a side at most.
const GLB_TEXTURE_SIDE: u32 = 512;

/// The colour textures of `models`' materials, and each decoded once.
fn colour_textures(
    models: &[scene::Loaded],
    library: Option<&Library>,
) -> (Vec<Vec<Option<u64>>>, std::collections::BTreeMap<u64, vg_content::pixels::Image>) {
    let mut images = std::collections::BTreeMap::new();
    let mut ids = Vec::new();
    for model in models {
        let colour = |m| scene::colour_texture(m, library?, model.own());
        let of_model: Vec<Option<u64>> = model.materials.iter().map(colour).collect();
        for id in of_model.iter().flatten() {
            if !images.contains_key(id)
                && let Some(Ok(image)) = library.map(|l| l.decode(*id, GLB_TEXTURE_SIDE))
            {
                images.insert(*id, image);
            }
        }
        ids.push(of_model);
    }
    (ids, images)
}

/// Writes one model as a `.glb`.
pub fn model_glb(model: &scene::Loaded, library: Option<&Library>, out: &Path) -> Result<()> {
    let (ids, images) = colour_textures(std::slice::from_ref(model), library);
    let models = [crate::gltf::Model {
        loaded: model,
        textures: &ids[0],
    }];
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let bytes = crate::gltf::glb(&models, &[(0, identity)], [0.0; 3], &images);
    std::fs::write(out, bytes).with_context(|| out.display().to_string())
}

/// Writes the placements about a point with their models as a `.glb`.
pub fn export_region(path: &Path, cache: &Path, options: &RegionOptions) -> Result<()> {
    vg_content::ensure_outside_repo(options.out)?;
    let centre: Vec<f32> = numbers(options.centre, "--center")?;
    if !(2..=3).contains(&centre.len()) {
        bail!("--center takes x,y or x,y,z");
    }
    let (archives, world) = open_patched(path, cache, options.patches)?;
    let flat = [centre[0], centre[1]];
    let height = centre
        .get(2)
        .copied()
        .unwrap_or_else(|| ground(&world, flat, options.radius.min(500.0)));
    let target = [centre[0], centre[1], height];
    let rule = if options.by_distance {
        scene::Rule::Distance
    } else {
        scene::Rule::Levels(&FINEST)
    };
    let region = scene::region(&world, target, options.radius, rule);
    // Models nearest first up to the budget; a model that does not load
    // or is over it stays an empty one, and its placements are left out.
    let mut triangles = 0u64;
    let mut models = Vec::new();
    for entry in &region.models {
        let loaded = scene::load(&archives, entry)
            .ok()
            .filter(|m| triangles + m.triangles() as u64 <= options.budget)
            .unwrap_or_default();
        triangles += loaded.triangles() as u64;
        models.push(loaded);
    }
    let library = match options.textures {
        Some(dir) => Some(Library::open(dir)?.0.with_cache(cache)),
        None => None,
    };
    let (ids, images) = colour_textures(&models, library.as_ref());
    let listed: Vec<crate::gltf::Model> = models
        .iter()
        .zip(&ids)
        .map(|(loaded, textures)| crate::gltf::Model { loaded, textures })
        .collect();
    let instances: Vec<(usize, [[f32; 4]; 3])> = region
        .instances
        .iter()
        .filter(|(slot, _)| !models[*slot as usize].parts.is_empty())
        .map(|&(slot, p)| (slot as usize, world.index.placements[p as usize].matrix()))
        .collect();
    let bytes = crate::gltf::glb(&listed, &instances, target, &images);
    std::fs::write(options.out, &bytes).with_context(|| options.out.display().to_string())?;
    println!(
        "about ({:.1}, {:.1}, {:.1}), radius {}: {} placements of {} models with a mesh ({triangles} triangles stored once per model), {} textures; {} B -> {}",
        target[0],
        target[1],
        target[2],
        options.radius,
        instances.len(),
        models.iter().filter(|m| !m.parts.is_empty()).count(),
        images.len(),
        bytes.len(),
        options.out.display()
    );
    Ok(())
}

/// Says what the materials of a model image are, and with `out` writes
/// the textures of material `number` side by side in parameter order
/// (a row of five, each fitted into 192 pixels; a slot the databases do
/// not hold stays dark).
/// The shaders the materials of the models about a point name.
pub fn region_materials(path: &Path, cache: &Path, centre: &str, radius: f32) -> Result<()> {
    let centre: Vec<f32> = numbers(centre, "--center")?;
    if centre.len() < 2 {
        bail!("--center takes x,y");
    }
    let Opened { archives, world, .. } = open(path, cache)?;
    let flat = [centre[0], centre[1]];
    let target = [flat[0], flat[1], ground(&world, flat, radius)];
    let region = scene::region(&world, target, radius, scene::Rule::Levels(&FINEST));
    // shader -> (materials, textures, geometries, an example: archive, item, material, model slot)
    let mut by_shader: std::collections::BTreeMap<u32, (usize, usize, usize, (u8, u32, usize, usize))> =
        std::collections::BTreeMap::new();
    for (slot, entry) in region.models.iter().enumerate() {
        let Ok(model) = scene::load(&archives, entry) else {
            continue;
        };
        for (n, material) in model.materials.iter().enumerate() {
            let uses = model.parts.iter().filter(|p| p.material == n).count();
            let row = by_shader.entry(material.shader).or_insert((0, 0, 0, (entry.archive, entry.item, n, slot)));
            row.0 += 1;
            row.1 = row.1.max(material.textures.len());
            row.2 += uses;
        }
    }
    let names: std::collections::HashMap<u32, String> = shader_names(path);
    println!("{} models about ({:.0}, {:.0}), radius {radius}", region.models.len(), flat[0], flat[1]);
    for (shader, (materials, textures, parts, (archive, item, n, slot))) in by_shader {
        let name = names.get(&shader).map_or("", String::as_str);
        let file = archives[usize::from(archive)].path.file_name().unwrap_or_default().to_string_lossy();
        // Where the example model is first placed, to fly to it.
        let at = region.instances.iter().find(|(s, _)| *s as usize == slot).map(|&(_, p)| world.index.placements[p as usize].matrix());
        let at = at.map_or_else(String::new, |m| format!(", placed at ({:.0}, {:.0}, {:.0})", m[0][3], m[1][3], m[2][3]));
        println!(
            "shader {shader:08x} {name:<28} {materials:>5} materials, up to {textures:>2} textures, {parts:>6} parts; e.g. {file} {item} --material {n}{at}"
        );
    }
    Ok(())
}

/// The names of the shader records under `path` by the hash a material
/// names its shader with (shown, never kept).
fn shader_names(path: &Path) -> std::collections::HashMap<u32, String> {
    vg_content::shaders::names(path)
}

/// Where the two sets of texture coordinates of a material's meshes
/// lie (a terrain's first set covers its tile once, the second repeats).
fn coordinates(image: &image::Image, number: usize) {
    let Some(loaded) = model::read(&image.system)
        .and_then(|found| scene::drawable(image, found.drawables.first()?.1.at))
    else {
        return;
    };
    let range = |uvs: &[[f32; 2]]| {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for uv in uvs {
            for a in 0..2 {
                lo[a] = lo[a].min(uv[a]);
                hi[a] = hi[a].max(uv[a]);
            }
        }
        format!("({:.3}, {:.3}) to ({:.3}, {:.3})", lo[0], lo[1], hi[0], hi[1])
    };
    let box_of = |points: &[[f32; 3]]| {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in points {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        format!("({:.1}, {:.1}, {:.1}) to ({:.1}, {:.1}, {:.1})", lo[0], lo[1], lo[2], hi[0], hi[1], hi[2])
    };
    for part in loaded.parts.iter().filter(|p| p.material == number) {
        let m = &part.mesh;
        println!(
            "  a part of {} corners within {} (its own space): first texture coordinates {}, second {}",
            m.points.len(),
            box_of(&m.points),
            range(&m.uvs),
            range(&m.uvs2)
        );
    }
}

/// Prints what a material's tint is read from: the textures the image
/// holds itself (tint palettes: id, size, mips, format), and the first
/// colour stream's byte 2 (the palette column) over material `number`'s
/// geometries of the finest level, with the texel each picks in row 0 of
/// every palette held (as `gpu/scene.wgsl`'s `palette_tint` reads it).
fn print_tint_inputs(image: &image::Image, drawable: &model::Drawable, number: usize) {
    let held = drawable.own_textures.map(|group| vg_content::dictionary::own_textures(&image.system, group)).unwrap_or_default();
    let palettes: Vec<(u64, vg_content::pixels::Image)> = held
        .iter()
        .filter_map(|(id, texture)| {
            println!("  held {id:016x}: {} {}x{}, {} mips", vg_content::pixels::format_name(texture.format), texture.width, texture.height, texture.mips);
            let row = vg_content::dictionary::in_image(texture, &image.graphics, *id)?.decode().ok()?;
            Some((*id, row))
        })
        .collect();
    let mut columns: std::collections::BTreeMap<u8, usize> = std::collections::BTreeMap::new();
    for geometry in drawable.finest().iter().filter(|g| g.material == number) {
        for colour in model::mesh(image, geometry).map(|mesh| mesh.colours).unwrap_or_default() {
            *columns.entry(colour[2]).or_default() += 1;
        }
    }
    for (column, count) in columns {
        let texels: Vec<String> = palettes
            .iter()
            .map(|(id, row)| {
                let at = usize::from(column) * 4;
                row.rgba.get(at..at + 4).map_or_else(|| format!("{id:016x}: past the row"), |t| format!("{id:016x}: {t:?}"))
            })
            .collect();
        println!("  column {column:>3} ({count} corners): row 0 {}", texels.join(", "));
    }
}

pub fn materials(
    file: &Path,
    cache: &Path,
    (entry, at): (usize, Option<usize>),
    number: usize,
    textures: &Path,
    out: Option<&Path>,
) -> Result<()> {
    const CELL: u32 = 192;
    let scanned = crate::items::index_of(cache, file)?;
    let mapped = Mapped::open(file)?;
    let image = image::load(mapped.bytes(), &scanned.items, entry)?;
    let drawable = match at {
        Some(at) => model::drawable(&image.system, at).ok_or_else(|| anyhow!("no drawable at {at:#x}"))?,
        None => model::read(&image.system).ok_or_else(|| anyhow!("no model in this image"))?.drawables.swap_remove(0).1,
    };
    let drawable = &drawable;
    let library = Library::open(textures)?.0.with_cache(cache);
    let families = vg_content::look::shader_families(&library);
    for (n, material) in drawable.materials.iter().enumerate() {
        let uses = drawable.finest().iter().filter(|g| g.material == n).count();
        let levels: Vec<usize> = (0..model::LEVELS).filter(|&l| drawable.levels[l].iter().any(|g| g.material == n)).collect();
        println!(
            "material {n}: shader {:08x} ({}, family {:?}), {} textures, {uses} geometries of the finest level, used in levels {levels:?}",
            material.shader,
            families.name(material.shader).unwrap_or("unnamed"),
            families.get(material.shader),
            material.textures.len()
        );
    }
    let material = drawable
        .materials
        .get(number)
        .ok_or_else(|| anyhow!("no material {number}"))?;
    coordinates(&image, number);
    for value in &material.values {
        let shown = &value.value[..usize::from(value.count).clamp(1, 4)];
        println!("  value {:08x} at +{:#x}: {shown:?}", value.parameter, value.offset);
    }
    print_tint_inputs(&image, drawable, number);
    let columns = 5u32;
    let rows = (material.textures.len() as u32).div_ceil(columns).max(1);
    let mut sheet = vg_content::pixels::Image {
        width: columns * CELL,
        height: rows * CELL,
        rgba: [30u8, 30, 30, 255].repeat((columns * rows * CELL * CELL) as usize),
    };
    for (slot, texture) in material.textures.iter().enumerate() {
        let key = library.key(texture, Some(file));
        let held = key.and_then(|key| library.info(key));
        let what = held.map_or_else(
            || "found nowhere".to_owned(),
            |e| {
                let name = vg_content::pixels::format_name(e.format);
                let place = if library.find(texture.id).is_some() { "database" } else { "dictionary" };
                format!("{name} {}x{} ({place})", e.width, e.height)
            },
        );
        println!("  slot {slot:>2}: parameter {:08x} id {:016x}  {what}", texture.parameter, texture.id);
        if let Some(name_hash) = texture.name_hash.filter(|_| library.find(texture.id).is_none()) {
            for (archive, info) in library.holders(name_hash, Some(file)) {
                let name = vg_content::pixels::format_name(info.format);
                println!("           named {name_hash:08x} in {}: {name} {}x{}", archive.display(), info.width, info.height);
            }
        }
        let Some(Ok(picture)) = key.map(|key| library.decode(key, CELL)) else {
            continue;
        };
        let (x0, y0) = (slot as u32 % columns * CELL, slot as u32 / columns * CELL);
        for y in 0..picture.height.min(CELL) {
            for x in 0..picture.width.min(CELL) {
                let from = ((y * picture.width + x) * 4) as usize;
                let to = (((y0 + y) * sheet.width + x0 + x) * 4) as usize;
                sheet.rgba[to..to + 3].copy_from_slice(&picture.rgba[from..from + 3]);
            }
        }
    }
    if let Some(out) = out {
        vg_content::ensure_outside_repo(out)?;
        crate::export::write_png(out, &sheet)?;
        println!("-> {}", out.display());
    }
    Ok(())
}

#[derive(Default)]
struct ModelCounts {
    images: u64,
    unreadable: u64,
    roots: [u64; 3],
    none: u64,
    drawables: u64,
    /// Geometries of the finest levels, and those whose buffers read.
    geometries: u64,
    read: u64,
    triangles: u64,
    /// Meshes with stored normals, with texture coordinates.
    with_normals: u64,
    with_uvs: u64,
    /// Triangles of meshes with stored normals: all, within 90 degrees
    /// of the face, within 30.
    agreement: [u64; 3],
    materials: u64,
    with_textures: u64,
    with_colour: u64,
    /// Texture references, those found (`vg_content::sources`), and of
    /// them those found in a dictionary of the model's own archive or
    /// of a shared one.
    references: u64,
    resolved: u64,
    in_own: u64,
    in_shared: u64,
    /// Geometries by the tags of their normal and texture coordinate
    /// streams.
    normal_tags: std::collections::BTreeMap<u8, u64>,
    uv_tags: std::collections::BTreeMap<u8, u64>,
    /// Geometries not read, by reason.
    refused: std::collections::BTreeMap<&'static str, u64>,
}

impl ModelCounts {
    fn materials(&mut self, drawable: &model::Drawable, library: Option<&Library>, own: &Path) {
        for material in &drawable.materials {
            self.materials += 1;
            self.with_textures += u64::from(!material.textures.is_empty());
            self.references += material.textures.len() as u64;
            let Some(library) = library else {
                continue;
            };
            for found in material.textures.iter().filter_map(|t| library.found(t, Some(own))) {
                self.resolved += 1;
                self.in_own += u64::from(found == Found::OwnDictionary);
                self.in_shared += u64::from(found == Found::SharedDictionary);
            }
            self.with_colour += u64::from(scene::colour_texture(material, library, Some(own)).is_some());
        }
    }

    fn geometry(&mut self, image: &image::Image, geometry: &model::Geometry) {
        self.geometries += 1;
        let words = geometry.vertices;
        let block = image
            .graphics
            .get(words.offset..words.offset + words.count * 4)
            .and_then(|bytes| mesh::Block::read(bytes).ok());
        if let Some(block) = block {
            *self.normal_tags.entry(block.tag(mesh::slot::NORMAL)).or_default() += 1;
            *self.uv_tags.entry(block.tag(mesh::slot::UV)).or_default() += 1;
        }
        let Some(read) = model::mesh(image, geometry) else {
            let why = model::refusal(image, geometry).unwrap_or("read");
            *self.refused.entry(why).or_default() += 1;
            return;
        };
        self.read += 1;
        self.triangles += read.triangles.len() as u64;
        self.with_uvs += u64::from(!read.uvs.is_empty());
        if read.stored_normals {
            self.with_normals += 1;
            let agreement = mesh::normal_agreement(&read);
            for (sum, n) in self.agreement.iter_mut().zip(agreement) {
                *sum += n;
            }
        }
    }

    fn image(&mut self, image: &image::Image, library: Option<&Library>, own: &Path) {
        self.images += 1;
        let Some(found) = model::read(&image.system) else {
            self.none += 1;
            return;
        };
        self.roots[match found.root {
            model::Root::Drawable => 0,
            model::Root::Fragment => 1,
            model::Root::Dictionary => 2,
        }] += 1;
        for (_, drawable) in &found.drawables {
            self.drawables += 1;
            self.materials(drawable, library, own);
            for geometry in drawable.finest() {
                self.geometry(image, geometry);
            }
        }
    }

    fn print(&self, every: usize, with_library: bool) {
        let c = self;
        println!(
            "images of pages {} (every {every}; {} unreadable): {} drawables, {} fragments, {} dictionaries, {} none of them",
            c.images, c.unreadable, c.roots[0], c.roots[1], c.roots[2], c.none
        );
        println!(
            "drawables {}; geometries of their finest level {}, read {} ({}), {} triangles",
            c.drawables,
            c.geometries,
            c.read,
            percent(c.read, c.geometries),
            c.triangles
        );
        println!(
            "  with stored normals {} ({}), with texture coordinates {} ({})",
            c.with_normals,
            percent(c.with_normals, c.read),
            c.with_uvs,
            percent(c.with_uvs, c.read)
        );
        println!(
            "  stored normals against the faces, per triangle: {} within 90 degrees, {} within 30 (of {})",
            percent(c.agreement[1], c.agreement[0]),
            percent(c.agreement[2], c.agreement[0]),
            c.agreement[0]
        );
        let tags = |m: &std::collections::BTreeMap<u8, u64>| {
            m.iter()
                .map(|(tag, n)| format!("{tag:#04x}: {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        println!("  not read, by reason: {:?}", c.refused);
        println!("  normal stream tags: {}", tags(&c.normal_tags));
        println!("  texture coordinate stream tags: {}", tags(&c.uv_tags));
        println!(
            "materials {}: {} with textures ({}); texture references {}",
            c.materials,
            c.with_textures,
            percent(c.with_textures, c.materials),
            c.references
        );
        if with_library {
            println!(
                "  references found: {} ({}; in the databases {}, in the archive's own dictionaries {}, in the shared ones {}); materials with a colour texture (the first stored in sRGB): {} ({})",
                c.resolved,
                percent(c.resolved, c.references),
                c.resolved - c.in_own - c.in_shared,
                c.in_own,
                c.in_shared,
                c.with_colour,
                percent(c.with_colour, c.materials)
            );
        }
    }
}

/// Counts what the structures of every `every`th model image give.
pub fn models(file: &Path, cache: &Path, every: usize, textures: Option<&Path>) -> Result<()> {
    let scanned = crate::items::index_of(cache, file)?;
    let mapped = Mapped::open(file)?;
    let library = match textures {
        Some(dir) => Some(Library::open(dir)?.0.with_cache(cache)),
        None => None,
    };
    let starts: Vec<usize> = (0..scanned.items.len())
        .filter(|&i| scanned.items[i].kind == Kind::Pages)
        .step_by(every.max(1))
        .collect();
    let mut c = ModelCounts::default();
    for (n, &at) in starts.iter().enumerate() {
        if n % 2000 == 1999 {
            eprintln!("  {} of {} images", n + 1, starts.len());
        }
        match image::load(mapped.bytes(), &scanned.items, at) {
            Ok(image) => c.image(&image, library.as_ref(), file),
            Err(_) => c.unreadable += 1,
        }
    }
    c.print(every, library.is_some());
    Ok(())
}

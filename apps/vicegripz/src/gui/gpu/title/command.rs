//! `title-render`: a region of the world drawn offscreen by the title's
//! own programs into its G-buffer, with what it took and what it could
//! not draw.
//!
//! Each part's material shader is followed to its G-buffer pair
//! (`programs.rs`); a pair both of whose programs the pack holds is drawn,
//! any other part is **skipped and counted**, never drawn another way, so
//! the picture shows what the translated programs cover.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use eframe::egui_wgpu::wgpu;
use vg_content::model::CUTOUT_BUCKET;
use vg_content::raster::Camera;
use vg_content::scene::{self, RawModel};
use vg_content::shaders::{Program, ShaderFile, ShaderPrograms};
use vg_content::textures::Library;

use super::draw::{self, Targets};
use super::index;
use super::pack::Pack;
use super::pipeline::{self, PairKey, PairPipeline};
use super::resources::Shared;
use super::upload;
use crate::gui::gpu::program_cache::ProgramCache;

/// What `title-render` is asked.
pub struct Options<'a> {
    /// The dump's folder (its scanned archives, `shaders.rpf`, the texture
    /// databases).
    pub dump: &'a Path,
    pub cache: &'a Path,
    /// x,y or x,y,z.
    pub centre: &'a str,
    pub radius: f32,
    /// turn,tilt in degrees.
    pub view: Option<&'a str>,
    /// The picture of the colour target (PNG); the G-buffer's targets go
    /// beside it as `<stem>-gbuffer.png`.
    pub out: &'a Path,
    /// The picture's height (its width half as much again).
    pub size: u32,
    /// The folder of the shader lab's snapshot (`ir.pack`, `index.jsonl`).
    pub pack: &'a Path,
    /// Draw only the material shaders named here (all where `None`).
    pub only: Option<HashSet<String>>,
    /// Leave out pairs a program of which has one of these in its name
    /// (counted as skipped): those that do not end on the GPU when fed
    /// zeros.
    pub skip: Vec<String>,
    /// The picture's width (else half as much again as its height).
    pub width: Option<u32>,
    /// Textures are uploaded at most this many texels a side.
    pub texture_side: u32,
    /// The colour target shows a probe instead (`probe.rs`).
    pub probe: Option<super::probe::Probe>,
}

/// What a part's shader came to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Drawn,
    /// Left out by `--only`.
    NotAsked,
    /// The material names a shader no description gives.
    NoShader,
    /// The shader lists no G-buffer pair.
    NoPair,
    /// A program of the pair is not in the pack (not translated).
    NotTranslated(String),
    /// No translated mesh program's outputs meet the pixel program's
    /// inputs.
    NoMeeting,
    /// The pair's pipeline was not made.
    Failed(String),
    /// Left out by `--skip`.
    Skipped,
}

/// Counts for the report: materials (parts) and triangles by outcome and
/// shader.
#[derive(Default)]
struct Coverage {
    by: BTreeMap<(Outcome, String), (u64, u64)>,
}

impl Coverage {
    fn add(&mut self, outcome: Outcome, shader: &str, triangles: u64, placements: u64) {
        let entry = self.by.entry((outcome, shader.to_owned())).or_default();
        entry.0 += 1;
        entry.1 += triangles * placements;
    }

    fn print(&self) {
        let mut totals: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        for ((outcome, _), (parts, triangles)) in &self.by {
            let name = format!("{outcome:?}");
            let kind = name.split('(').next().unwrap_or("").to_owned();
            let t = totals.entry(kind).or_default();
            t.0 += parts;
            t.1 += triangles;
        }
        let all: (u64, u64) = totals.values().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        println!("coverage (parts of placed models, triangles drawn x placements):");
        for (kind, (parts, triangles)) in &totals {
            println!("  {kind:<14} {parts:>7} parts ({:5.1}%)  {triangles:>11} triangles ({:5.1}%)", 100.0 * *parts as f64 / all.0.max(1) as f64, 100.0 * *triangles as f64 / all.1.max(1) as f64);
        }
        println!("by shader (outcome, shader: parts, triangles):");
        for ((outcome, shader), (parts, triangles)) in &self.by {
            println!("  {outcome:?} {shader}: {parts}, {triangles}");
        }
    }
}

/// The shader file's programs, the material shaders' lists and the keys
/// computed so far.
struct Shaders {
    file: ShaderFile,
    programs: Vec<Program>,
    by_hash: HashMap<u32, ShaderPrograms>,
    keys: HashMap<usize, Option<u64>>,
    /// Whether a pair's programs meet, as found.
    meets: HashMap<PairKey, bool>,
}

impl Shaders {
    fn open(dump: &Path) -> Result<Shaders> {
        let path = dump.join("shaders.rpf");
        let file = ShaderFile::open(&path).with_context(|| path.display().to_string())?;
        let programs = file.programs();
        let by_hash = file.shader_programs(&programs);
        Ok(Shaders { file, programs, by_hash, keys: HashMap::new(), meets: HashMap::new() })
    }

    fn key(&mut self, record: usize) -> Option<u64> {
        let (file, programs) = (&self.file, &self.programs);
        *self.keys.entry(record).or_insert_with(|| programs.get(record).and_then(|p| file.key(p).ok()))
    }

    /// The G-buffer pair of shader `hash` and its name, or why there is
    /// none.
    fn pair(&mut self, hash: u32, cut_out: bool, pack: &Pack) -> (String, Result<PairKey, Outcome>) {
        let Some(shader) = self.by_hash.get(&hash) else {
            return (format!("{hash:08x}"), Err(Outcome::NoShader));
        };
        let name = shader.name.clone();
        let Some((meshes, pixel)) = super::programs::gbuffer_pair(shader, cut_out).map(|(m, p)| (m.into_iter().cloned().collect::<Vec<_>>(), p.clone())) else {
            return (name, Err(Outcome::NoPair));
        };
        let Some(pixel_key) = self.key(pixel.record).filter(|&k| pack.stage(k, 0).is_some()) else {
            return (name, Err(Outcome::NotTranslated(pixel.name.unwrap_or_default())));
        };
        let mut untranslated = None;
        for mesh in &meshes {
            let Some(mesh_key) = self.key(mesh.record).filter(|&k| pack.stage(k, 0).is_some()) else {
                untranslated.get_or_insert_with(|| mesh.name.clone().unwrap_or_default());
                continue;
            };
            let pair = PairKey { mesh: (mesh_key, 0), pixel: (pixel_key, 0) };
            if *self.meets.entry(pair).or_insert_with(|| meets(pack, pair)) {
                return (name, Ok(pair));
            }
        }
        (name, Err(untranslated.map_or(Outcome::NoMeeting, Outcome::NotTranslated)))
    }
}

impl Shaders {
    /// Whether a program of `pair` has one of `words` in its name.
    fn skipped(&self, pair: PairKey, words: &[String]) -> bool {
        let named = |key: u64| self.keys.iter().find(|(_, k)| **k == Some(key)).and_then(|(r, _)| self.programs.get(*r)).and_then(|p| p.name.as_deref()).unwrap_or("");
        let (mesh, pixel) = (named(pair.mesh.0), named(pair.pixel.0));
        words.iter().any(|w| mesh.contains(w.as_str()) || pixel.contains(w.as_str()))
    }
}

/// Whether the pair's programs meet (`interface::meet`).
fn meets(pack: &Pack, pair: PairKey) -> bool {
    let (Ok(mut mesh), Ok(pixel)) = (pack.module(pair.mesh.0, pair.mesh.1), pack.module(pair.pixel.0, pair.pixel.1)) else { return false };
    super::interface::meet(&mut mesh, &pixel).is_ok()
}

/// A part chosen to draw, before upload.
struct Chosen {
    model: usize,
    part: usize,
    pair: PairKey,
}

fn parse_camera(options: &Options, world: &vg_content::world::World) -> Result<Camera> {
    let centre: Vec<f32> = crate::world::numbers(options.centre, "--center")?;
    if !(2..=3).contains(&centre.len()) {
        bail!("--center takes x,y or x,y,z");
    }
    let height = centre.get(2).copied().unwrap_or_else(|| crate::world::ground(world, [centre[0], centre[1]], options.radius.min(500.0)));
    let target = [centre[0], centre[1], height];
    if options.view == Some("world") {
        // As the World view frames a region (`view3d::look_at`).
        let (turn, tilt) = crate::gui::view3d::LOOK_AT_TURN_TILT;
        return Ok(Camera::orbit(target, options.radius.min(2000.0) * crate::gui::view3d::REGION_DISTANCE_PER_RADIUS, turn, tilt));
    }
    let view: Vec<f32> = crate::world::numbers(options.view.unwrap_or("30,20"), "--view")?;
    if view.len() != 2 {
        bail!("--view takes turn,tilt in degrees");
    }
    Ok(Camera::orbit(target, options.radius * 1.6, view[0].to_radians(), view[1].to_radians()))
}

/// The probe a command line names.
pub fn probe(name: &str) -> Result<super::probe::Probe> {
    super::probe::Probe::named(name).ok_or_else(|| anyhow!("--probe takes coordinates or texture"))
}

/// Draws a region by the title's programs; see the module's comment.
pub fn run(options: &Options) -> Result<()> {
    vg_content::ensure_outside_repo(options.out)?;
    let started = Instant::now();
    let (archives, world) = crate::world::open_patched(options.dump, options.cache, None)?;
    let camera = parse_camera(options, &world)?;
    println!("camera: eye {:.2?}, looking at {:.2?}, {:.3} rad from top to bottom", camera.eye, camera.target, camera.angle);
    let region = scene::region(&world, camera.target, options.radius, scene::Rule::Levels(&vg_content::world::FINEST));
    let library = Library::open(options.dump).with_context(|| options.dump.display().to_string())?.0.with_cache(options.cache);
    // The snapshot named (a link to one): said in the report, so that a
    // picture can be told which snapshot made it.
    let snapshot = std::fs::canonicalize(options.pack).unwrap_or_else(|_| options.pack.to_path_buf());
    let pack = Pack::open(&snapshot.join("ir.pack")).map_err(|e| anyhow!(e))?;
    let mut shaders = Shaders::open(options.dump)?;
    println!("snapshot: {}", snapshot.display());
    println!("pack: {} programs; shader file: {} records, {} material shaders; world opened in {:.1} s", pack.len(), shaders.programs.len(), shaders.by_hash.len(), started.elapsed().as_secs_f32());

    // The models and the parts to draw.
    let mut models: Vec<Option<RawModel>> = Vec::with_capacity(region.models.len());
    for entry in &region.models {
        models.push(scene::load_raw(&archives, entry).ok().filter(|m| !scene::named_lights_only(m.name.as_deref())));
    }
    let mut placements_of = vec![0u64; models.len()];
    for &(slot, _) in &region.instances {
        placements_of[slot as usize] += 1;
    }
    let mut coverage = Coverage::default();
    let mut chosen = Vec::new();
    for (m, model) in models.iter().enumerate() {
        let Some(model) = model else { continue };
        for (p, part) in model.parts.iter().enumerate() {
            let Some(material) = model.materials.get(part.material) else { continue };
            let (name, pair) = shaders.pair(material.shader, material.bucket == CUTOUT_BUCKET, &pack);
            let pair = match (&options.only, pair) {
                (Some(only), _) if !only.contains(&name) => Err(Outcome::NotAsked),
                (_, Ok(p)) if shaders.skipped(p, &options.skip) => Err(Outcome::Skipped),
                (_, pair) => pair,
            };
            match pair {
                Ok(pair) => chosen.push((Chosen { model: m, part: p, pair }, name)),
                Err(outcome) => coverage.add(outcome, &name, u64::from(part.triangles), placements_of[m]),
            }
        }
    }

    // The pairs' records and pipelines.
    let pairs_wanted: HashSet<PairKey> = chosen.iter().map(|(c, _)| c.pair).collect();
    let keys: HashSet<u64> = pairs_wanted.iter().flat_map(|p| [p.mesh.0, p.pixel.0]).collect();
    let t = Instant::now();
    // The IR run's own record of its bindings where the snapshot has one,
    // else the index.
    let meta = ["meta.jsonl", "index.jsonl"].iter().map(|f| snapshot.join(f)).find(|p| p.exists()).unwrap_or_else(|| snapshot.join("index.jsonl"));
    let records = index::read(&meta, &keys).map_err(|e| anyhow!(e))?;
    println!("records: {} read from {} in {:.2} s", records.len(), meta.display(), t.elapsed().as_secs_f32());
    let (adapter, device, queue) = super::device::offscreen().map_err(|e| anyhow!(e))?;
    let mut shared = Shared::new(&device, &queue);
    // The driver's pipeline cache, kept in the cache folder
    // (`VG_PIPELINE_CACHE=off` for cold timings).
    let programs = ProgramCache::open(&device, &adapter.get_info(), Some(&options.cache.join("gpu-title")), started);
    let (pairs, failed) = make_pipelines(&device, &programs, &pack, &records, &pairs_wanted, &mut shared, options.probe);
    report_pairs(&pairs, &failed, &records);

    // Upload and draw.
    let mut chosen_ok = Vec::new();
    for (c, name) in chosen {
        let part = &models[c.model].as_ref().map(|m| &m.parts[c.part]);
        let triangles = part.map_or(0, |p| u64::from(p.triangles));
        match failed.get(&c.pair) {
            Some(why) => coverage.add(Outcome::Failed(why.chars().take(80).collect()), &name, triangles, placements_of[c.model]),
            None => {
                coverage.add(Outcome::Drawn, &name, triangles, placements_of[c.model]);
                chosen_ok.push(c);
            }
        }
    }
    let size = [options.width.unwrap_or(options.size * 3 / 2), options.size];
    geometry_check(&models, &chosen_ok);
    let t = Instant::now();
    let placed: Vec<(usize, [[f32; 4]; 3])> = region.instances.iter().map(|&(slot, p)| (slot as usize, world.index.placements[p as usize].matrix())).collect();
    let chosen_parts: Vec<(usize, usize, PairKey)> = chosen_ok.iter().map(|c| (c.model, c.part, c.pair)).collect();
    let mut uploader = upload::Uploader::new(&device, &queue, &library, options.texture_side);
    let scene = uploader.scene(&models, &chosen_parts, &placed, &camera, size[0] as f32 / size[1] as f32);
    uploader.textures_seen.print();
    let texture_bytes: u64 = scene.textures.values().map(|u| u.bytes).sum();
    println!("upload: {} parts, {} materials, {} textures ({} MiB), {} draws in {:.2} s", scene.parts.len(), scene.materials.len(), scene.textures.len(), texture_bytes >> 20, scene.draws.len(), t.elapsed().as_secs_f32());
    let locations: Vec<u32> = (0..pipeline::GBUFFER.len() as u32).collect();
    let targets = Targets::new(&device, size, &locations);
    let t = Instant::now();
    let triangles = draw_pairs(&device, &queue, &pairs, &shared, &scene, &targets, &records)?;
    println!("drawn: {} draws, {triangles} triangles, in {:.2} s (bind groups, encoding and the GPU, a submission per pair)", scene.draws.len(), t.elapsed().as_secs_f32());
    write_targets(&device, &queue, &targets, options.out)?;
    coverage.print();
    if let Some(writer) = programs.persist() {
        let _ = writer.join();
    }
    println!("memory: {}; {:.1} s in all", resident(), started.elapsed().as_secs_f32());
    Ok(())
}

/// Checks each drawn part's triangles as the title draws them (its group's
/// head) against those ViceGripz's own decode of the group gives (what
/// the WGSL renderer draws), and whether ViceGripz would draw the part at
/// all (its references within the vertex block). Prints the totals and
/// the parts that differ.
fn geometry_check(models: &[Option<RawModel>], chosen: &[Chosen]) {
    let (mut head, mut decoded, mut refused, mut differ) = (0u64, 0u64, 0usize, Vec::new());
    for c in chosen {
        let Some(model) = &models[c.model] else { continue };
        let part = &model.parts[c.part];
        let ours = vg_content::mesh::group(&part.meshlet_group);
        let count = vg_content::mesh::Block::read(&part.vertex_block).map(|b| b.count()).unwrap_or(0);
        head += u64::from(part.triangles);
        match ours {
            Some((triangles, largest)) if (largest as usize) < count => {
                decoded += triangles.len() as u64;
                if triangles.len() != part.triangles as usize {
                    differ.push(format!("{:?} part {}: head {} decoded {}", model.name, c.part, part.triangles, triangles.len()));
                }
            }
            _ => {
                refused += 1;
                differ.push(format!("{:?} part {}: head {} triangles, ViceGripz's decode refuses it", model.name, c.part, part.triangles));
            }
        }
    }
    println!("geometry: {} parts; triangles by the groups' heads {head}, by ViceGripz's decode {decoded}; {refused} parts its decode refuses; {} differ", chosen.len(), differ.len());
    for line in differ.iter().take(20) {
        println!("  {line}");
    }
}

/// How long one pair's draws may take on the GPU before the run stops: a
/// translated program fed zeros where the title feeds data can loop
/// without end.
const PAIR_TIMEOUT: Duration = Duration::from_secs(10);

/// Draws each pair's draws in a submission of its own, waiting for each
/// with a time limit so that a program that never ends is named, not
/// waited for.
fn draw_pairs(device: &wgpu::Device, queue: &wgpu::Queue, pairs: &HashMap<PairKey, PairPipeline>, shared: &Shared, scene: &draw::Scene, targets: &Targets, records: &HashMap<(u64, u32), index::Program>) -> Result<u64> {
    let mut order: Vec<PairKey> = Vec::new();
    for d in &scene.draws {
        let pair = scene.parts[d.part].pair;
        if pairs.contains_key(&pair) && !order.contains(&pair) {
            order.push(pair);
        }
    }
    let name = |key: (u64, u32)| records.get(&key).map_or_else(|| format!("{:016x}", key.0), |r| r.name.clone());
    let mut triangles = 0;
    let groups = draw::bind_groups(device, pairs, shared, scene);
    for (k, &pair) in order.iter().enumerate() {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut encoder = device.create_command_encoder(&Default::default());
        triangles += draw::encode(&mut encoder, pairs, &groups, scene, targets, &draw::PassOptions { only: Some(pair), clear: k == 0, timestamps: None });
        eprintln!("drawing pair {}/{}: {} + {}", k + 1, order.len(), name(pair.mesh), name(pair.pixel));
        let started = Instant::now();
        let submission = queue.submit([encoder.finish()]);
        let waited = device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(PAIR_TIMEOUT) });
        if waited.is_err() || started.elapsed() >= PAIR_TIMEOUT {
            bail!("the pair {} + {} did not finish on the GPU within {:?}: stopped", name(pair.mesh), name(pair.pixel), PAIR_TIMEOUT);
        }
        if let Some(error) = super::device::block_on(scope.pop()) {
            bail!("drawing {} + {}: {error}", name(pair.mesh), name(pair.pixel));
        }
    }
    Ok(triangles)
}

/// Makes every pair's pipeline; the pipelines and why the others failed.
fn make_pipelines(device: &wgpu::Device, programs: &ProgramCache, pack: &Pack, records: &HashMap<(u64, u32), index::Program>, wanted: &HashSet<PairKey>, shared: &mut Shared, probe: Option<super::probe::Probe>) -> (HashMap<PairKey, PairPipeline>, HashMap<PairKey, String>) {
    let mut pairs = HashMap::new();
    let mut failed = HashMap::new();
    for &pair in wanted {
        match pipeline::make(device, programs, pack, records, pair, probe) {
            Ok(made) => {
                for b in &made.bound {
                    if let super::emulate::Feed::Sampler { words } = b.feed {
                        shared.sampler(device, words, matches!(b.slot.shape, super::bindings::Shape::Sampler { comparison: true }));
                    }
                }
                pairs.insert(pair, made);
            }
            Err(why) => {
                failed.insert(pair, why);
            }
        }
    }
    (pairs, failed)
}

/// Prints what each pair cost and how each of its bindings is fed.
fn report_pairs(pairs: &HashMap<PairKey, PairPipeline>, failed: &HashMap<PairKey, String>, records: &HashMap<(u64, u32), index::Program>) {
    let name = |key: (u64, u32)| records.get(&key).map_or_else(|| format!("{:016x}", key.0), |r| r.name.clone());
    let mut total = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    for (key, pair) in pairs {
        let t = pair.timing;
        total = (total.0 + t.deserialise, total.1 + t.modules, total.2 + t.pipeline);
        println!("pair {} + {}: deserialise {:.1} ms, modules {:.1} ms, pipeline {:.1} ms", name(key.mesh), name(key.pixel), t.deserialise.as_secs_f64() * 1e3, t.modules.as_secs_f64() * 1e3, t.pipeline.as_secs_f64() * 1e3);
        for b in &pair.bound {
            let record = records.get(if b.stage == super::emulate::Stage::Mesh { &key.mesh } else { &key.pixel }).and_then(|r| r.binding(b.own_binding));
            let what = record.map_or_else(|| "view_info".to_owned(), |r| format!("{}{} space {} stride {} ({})", r.class, r.register.map_or("-".into(), |v| v.to_string()), r.space.map_or("-".into(), |v| v.to_string()), r.stride, r.key_text));
            println!("  {} {}/{}: {what} -> {:?}{}", draw::stage_name(b.stage), b.slot.group, b.own_binding, b.feed, if b.feed.untraced() { " (untraced)" } else { "" });
        }
    }
    for (key, why) in failed {
        println!("pair {} + {}: not made: {why}", name(key.mesh), name(key.pixel));
    }
    println!("pipelines: {} made, {} failed; deserialise {:.1} ms, modules {:.1} ms, pipelines {:.1} ms in all", pairs.len(), failed.len(), total.0.as_secs_f64() * 1e3, total.1.as_secs_f64() * 1e3, total.2.as_secs_f64() * 1e3);
}

/// Writes the colour target at `out` and every target side by side at
/// `<stem>-gbuffer.png`.
fn write_targets(device: &wgpu::Device, queue: &wgpu::Queue, targets: &Targets, out: &Path) -> Result<()> {
    let mut pictures = Vec::new();
    for (location, texture) in &targets.colour {
        pictures.push((*location, draw::read_back(device, queue, texture).map_err(|e| anyhow!(e))?));
    }
    if let Some((_, first)) = pictures.first() {
        crate::export::write_png(out, first)?;
    }
    let sheet = sheet(&pictures.iter().map(|(_, p)| p).collect::<Vec<_>>());
    let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("title");
    let path: PathBuf = out.with_file_name(format!("{stem}-gbuffer.png"));
    crate::export::write_png(&path, &sheet)?;
    println!("pictures: {} (target 0), {} (targets {:?})", out.display(), path.display(), targets.colour.iter().map(|(l, _)| *l).collect::<Vec<_>>());
    Ok(())
}

/// Pictures of one size side by side, three to a row, each at half size.
fn sheet(pictures: &[&vg_content::pixels::Image]) -> vg_content::pixels::Image {
    let Some(first) = pictures.first() else {
        return vg_content::pixels::Image { width: 1, height: 1, rgba: vec![0; 4] };
    };
    let (w, h) = (first.width / 2, first.height / 2);
    let columns = pictures.len().min(3) as u32;
    let rows = (pictures.len() as u32).div_ceil(3);
    let mut out = vg_content::pixels::Image { width: w * columns, height: h * rows, rgba: vec![0; (w * columns * h * rows * 4) as usize] };
    for (k, picture) in pictures.iter().enumerate() {
        let (ox, oy) = ((k as u32 % 3) * w, (k as u32 / 3) * h);
        for y in 0..h {
            for x in 0..w {
                let from = (((2 * y) * picture.width + 2 * x) * 4) as usize;
                let to = (((oy + y) * out.width + ox + x) * 4) as usize;
                out.rgba[to..to + 4].copy_from_slice(&picture.rgba[from..from + 4]);
            }
        }
    }
    out
}

/// The process's peak and current resident memory, as the kernel states
/// them.
fn resident() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| status.lines().find(|l| l.starts_with(name)).map_or("?".into(), |l| l[name.len()..].trim().to_owned());
    format!("peak resident {}, resident {}", field("VmHWM:"), field("VmRSS:"))
}

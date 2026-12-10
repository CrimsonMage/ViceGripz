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
use vg_content::raster::Camera;
use vg_content::scene::{self, RawModel};
use vg_content::textures::Library;

use super::draw::{self, Targets};
use super::index;
use super::catalogue::Catalogue;
use super::fallback::{self, Reason};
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
    /// Write the points overlay too (`overlay`).
    pub overlay: bool,
    /// Feeds whose bindings are fed zeros instead (a diagnostic).
    pub zero_feeds: Vec<String>,
    /// The mesh program (its key) whose largest draw (of a model whose
    /// name holds the text, if given) has its positions and outputs
    /// captured and set beside ViceGripz's decode (`capture_run.rs`).
    pub capture: Option<(u64, Option<String>)>,
}

/// Counts for the report: parts and triangles by outcome (drawn, not
/// asked for, or a fallback's reason) and shader.
#[derive(Default)]
struct Coverage {
    by: BTreeMap<(String, String), (u64, u64)>,
}

impl Coverage {
    fn add(&mut self, outcome: &str, shader: &str, triangles: u64, placements: u64) {
        let entry = self.by.entry((outcome.to_owned(), shader.to_owned())).or_default();
        entry.0 += 1;
        entry.1 += triangles * placements;
    }

    fn print(&self) {
        let mut totals: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        for ((outcome, _), (parts, triangles)) in &self.by {
            let t = totals.entry(outcome).or_default();
            t.0 += parts;
            t.1 += triangles;
        }
        let all: (u64, u64) = totals.values().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        println!("coverage (parts of placed models, triangles drawn x placements):");
        for (kind, (parts, triangles)) in &totals {
            println!("  {kind:<18} {parts:>7} parts ({:5.1}%)  {triangles:>11} triangles ({:5.1}%)", 100.0 * *parts as f64 / all.0.max(1) as f64, 100.0 * *triangles as f64 / all.1.max(1) as f64);
        }
        println!("by shader (outcome, shader: parts, triangles):");
        for ((outcome, shader), (parts, triangles)) in &self.by {
            println!("  {outcome} {shader}: {parts}, {triangles}");
        }
    }
}

/// A reason's name as the fallback log writes it.
fn reason_name(reason: Reason) -> String {
    serde_json::to_value(reason).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// Where a model's placements are, for the fallback log: the first few
/// with its name, and the box about them all.
fn use_of(model: Option<&RawModel>, placements: &[u32], world: &vg_content::world::World, triangles: u64) -> fallback::Use {
    let archetype = model.and_then(|m| m.name.clone()).unwrap_or_default();
    let position = |p: u32| {
        let m = world.index.placements[p as usize].matrix();
        [m[0][3], m[1][3], m[2][3]]
    };
    let samples = placements.iter().take(fallback::MAX_SAMPLES).map(|&p| fallback::Sample { archetype: archetype.clone(), placement: Some(p), position: position(p) }).collect();
    let bounds = placements.iter().map(|&p| position(p)).fold(None, |b: Option<[[f32; 3]; 2]>, q| Some(b.map_or([q, q], |b| [std::array::from_fn(|i| b[0][i].min(q[i])), std::array::from_fn(|i| b[1][i].max(q[i]))])));
    fallback::Use { triangles, draws: placements.len() as u64, samples, bounds }
}


/// A part chosen to draw, before upload.
struct Chosen {
    model: usize,
    part: usize,
    pair: PairKey,
}

/// The region's middle: `--center` x,y,z, or x,y on the ground.
fn parse_centre(options: &Options, world: &vg_content::world::World) -> Result<[f32; 3]> {
    let centre: Vec<f32> = crate::world::numbers(options.centre, "--center")?;
    if !(2..=3).contains(&centre.len()) {
        bail!("--center takes x,y or x,y,z");
    }
    let height = centre.get(2).copied().unwrap_or_else(|| crate::world::ground(world, [centre[0], centre[1]], options.radius.min(500.0)));
    Ok([centre[0], centre[1], height])
}

fn parse_camera(options: &Options, target: [f32; 3]) -> Result<Camera> {
    if let Some(eye) = options.view.and_then(|v| v.strip_prefix("eye:")) {
        return fly_camera(eye);
    }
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

/// A flight's camera as the window's self-test step `eye:x:y:z:turn:tilt`
/// sets it (turn from north, tilt down, in degrees; `view3d::View3d::camera`
/// in a flight), so the two pictures can be compared.
fn fly_camera(eye: &str) -> Result<Camera> {
    let v: Vec<f32> = eye.split(':').map(str::parse).collect::<Result<_, _>>().map_err(|_| anyhow!("--view eye:x:y:z:turn:tilt takes numbers"))?;
    let [x, y, z, turn, tilt] = v[..] else {
        bail!("--view eye:x:y:z:turn:tilt takes five numbers");
    };
    let (turn, tilt) = (turn.to_radians(), tilt.to_radians().clamp(-1.55, 1.55));
    let forward = [turn.sin() * tilt.cos(), turn.cos() * tilt.cos(), -tilt.sin()];
    let eye = [x, y, z];
    Ok(Camera { eye, target: std::array::from_fn(|i| eye[i] + forward[i]), near: 0.1, far: 20_000.0, ..Camera::orbit(eye, 1.0, turn, tilt) })
}

/// The probe a command line names.
pub fn probe(name: &str) -> Result<super::probe::Probe> {
    super::probe::Probe::named(name).ok_or_else(|| anyhow!("--probe takes coordinates, texture or input:<location>"))
}

/// Draws a region by the title's programs; see the module's comment.
pub fn run(options: &Options) -> Result<()> {
    vg_content::ensure_outside_repo(options.out)?;
    let started = Instant::now();
    let (archives, world) = crate::world::open_patched(options.dump, options.cache, None)?;
    let centre = parse_centre(options, &world)?;
    let camera = parse_camera(options, centre)?;
    println!("camera: eye {:.2?}, looking at {:.2?}, {:.3} rad from top to bottom", camera.eye, camera.target, camera.angle);
    let region = scene::region(&world, centre, options.radius, scene::Rule::Levels(&vg_content::world::FINEST));
    let library = Library::open(options.dump).with_context(|| options.dump.display().to_string())?.0.with_cache(options.cache);
    // The snapshot named (a link to one): said in the report, so that a
    // picture can be told which snapshot made it.
    let mut catalogue = Catalogue::open(options.dump, options.pack).map_err(|e| anyhow!(e))?;
    let mut log = fallback::Log::new(&catalogue.snapshot_name);
    println!("snapshot: {}", catalogue.snapshot.display());
    let (records_in_file, described) = catalogue.sizes();
    println!("pack: {} programs; shader file: {records_in_file} records, {described} material shaders; world opened in {:.1} s", catalogue.pack.len(), started.elapsed().as_secs_f32());

    // The models and the parts to draw.
    let mut models: Vec<Option<RawModel>> = Vec::with_capacity(region.models.len());
    for entry in &region.models {
        models.push(scene::load_raw(&archives, entry).ok().filter(|m| !scene::named_lights_only(m.name.as_deref())));
    }
    let mut placements_of: Vec<Vec<u32>> = vec![Vec::new(); models.len()];
    for &(slot, p) in &region.instances {
        placements_of[slot as usize].push(p);
    }
    let loaded = Loaded { models, placements_of, world: &world };
    let mut coverage = Coverage::default();
    let chosen = choose(&loaded, &mut catalogue, options, &mut coverage, &mut log);
    let models = &loaded.models;

    // The pairs' records and pipelines.
    let pairs_wanted: HashSet<PairKey> = chosen.iter().map(|(c, _)| c.pair).collect();
    let t = Instant::now();
    catalogue.read_records(&pairs_wanted).map_err(|e| anyhow!(e))?;
    println!("records: {} read from {} in {:.2} s", catalogue.records.len(), catalogue.meta().display(), t.elapsed().as_secs_f32());
    let (adapter, device, queue) = super::device::offscreen().map_err(|e| anyhow!(e))?;
    let mut shared = Shared::new(&device, &queue);
    // The driver's pipeline cache, kept in the cache folder
    // (`VG_PIPELINE_CACHE=off` for cold timings).
    let programs = ProgramCache::open(&device, &adapter.get_info(), Some(&options.cache.join("gpu-title")), started);
    let (mut pairs, failed) = make_pipelines(&device, &programs, &catalogue, &pairs_wanted, &mut shared, pipeline::Instruments { probe: options.probe, capture: false });
    for b in pairs.values_mut().flat_map(|p| p.bound.iter_mut()) {
        // The transforms keep theirs: their layout takes an offset a draw.
        if b.feed != super::emulate::Feed::Transforms && options.zero_feeds.contains(&format!("{:?}", b.feed)) {
            b.feed = super::emulate::Feed::Zero;
        }
    }
    report_pairs(&pairs, &failed, &catalogue.records);

    // Upload and draw.
    let chosen_ok = keep_made(chosen, (&pairs, &failed), &loaded, &catalogue, &mut coverage, &mut log);
    let size = [options.width.unwrap_or(options.size * 3 / 2), options.size];
    let chosen_parts: Vec<(usize, usize, PairKey)> = chosen_ok.iter().map(|(c, _)| (c.model, c.part, c.pair)).collect();
    geometry_check(models, &chosen_parts);
    let t = Instant::now();
    let placed: Vec<(usize, [[f32; 4]; 3], u8)> = region.instances.iter().map(|&(slot, p)| (slot as usize, world.index.placements[p as usize].matrix(), world.index.placements[p as usize].tint)).collect();
    let mut uploader = upload::Uploader::new(&device, &queue, &library, options.texture_side);
    let scene = uploader.scene(models, &chosen_parts, &placed, &camera, size[0] as f32 / size[1] as f32);
    uploader.textures_seen.print();
    write_parts(models, &chosen_ok, &uploader.described, &catalogue, options.out)?;
    let texture_bytes: u64 = scene.textures.values().map(|u| u.bytes).sum();
    println!("upload: {} parts, {} materials, {} textures ({} MiB), {} draws in {:.2} s", scene.parts.len(), scene.materials.len(), scene.textures.len(), texture_bytes >> 20, scene.draws.len(), t.elapsed().as_secs_f32());
    let locations: Vec<u32> = (0..pipeline::GBUFFER.len() as u32).collect();
    let targets = Targets::new(&device, size, &locations);
    let t = Instant::now();
    let drawn = draw_pairs(&device, &queue, &pairs, &shared, &scene, &targets, &catalogue.records);
    log_timings(&drawn, &chosen_ok, &loaded, &catalogue, &mut log);
    finish_log(&log, options.cache);
    if let Err((pair, _)) = &drawn {
        // Refused by the next run, here and in the window.
        let name = |key: &(u64, u32)| catalogue.records.get(key).map_or_else(|| "?".to_owned(), |r| r.name.clone());
        fallback::add_hung(options.cache, &catalogue.snapshot_name, (pair.mesh, pair.pixel), [&name(&pair.mesh), &name(&pair.pixel)]);
    }
    let (triangles, _) = drawn.map_err(|(_, why)| anyhow!(why))?;
    println!("drawn: {} draws, {triangles} triangles, in {:.2} s (bind groups, encoding and the GPU, a submission per pair)", scene.draws.len(), t.elapsed().as_secs_f32());
    let colour = write_targets(&device, &queue, &targets, options.out)?;
    if options.overlay {
        overlay(colour, models, &chosen_parts, &placed, &camera, options.out)?;
    }
    if let Some((mesh, model)) = &options.capture {
        let run = super::capture_run::Run { device: &device, queue: &queue, programs: &programs, catalogue: &catalogue, scene: &scene, targets: &targets, models, camera: &camera, aspect: size[0] as f32 / size[1] as f32, out: options.out };
        super::capture_run::run(&run, &mut shared, (*mesh, model.as_deref())).map_err(|e| anyhow!(e))?;
    }
    coverage.print();
    if let Some(writer) = programs.persist() {
        let _ = writer.join();
    }
    println!("memory: {}; {:.1} s in all", resident(), started.elapsed().as_secs_f32());
    Ok(())
}

/// The region's models as raw geometry (`None` where one does not read),
/// each one's placements, and the world they are in.
struct Loaded<'a> {
    models: Vec<Option<RawModel>>,
    placements_of: Vec<Vec<u32>>,
    world: &'a vg_content::world::World,
}

impl Loaded<'_> {
    /// Part `part` of model `model` where it is used, for the fallback log.
    fn use_of(&self, model: usize, part: usize) -> fallback::Use {
        let raw = self.models[model].as_ref();
        let triangles = raw.map_or(0, |m| u64::from(m.parts[part].triangles));
        use_of(raw, &self.placements_of[model], self.world, triangles)
    }
}

/// Each part's pair, or its fallback counted and logged (`--only` and
/// `--skip` applied).
fn choose(loaded: &Loaded, catalogue: &mut Catalogue, options: &Options, coverage: &mut Coverage, log: &mut fallback::Log) -> Vec<(Chosen, String)> {
    let hung = fallback::Hung::read(&fallback::hung_path(options.cache, &catalogue.snapshot_name));
    let wrong = fallback::Wrong::read(options.cache, &catalogue.snapshot_name);
    let mut chosen = Vec::new();
    for (m, model) in loaded.models.iter().enumerate() {
        let Some(model) = model else { continue };
        let count = loaded.placements_of[m].len() as u64;
        for (p, part) in model.parts.iter().enumerate() {
            let Some(material) = model.materials.get(part.material) else { continue };
            let name = catalogue.shader_name(material.shader);
            if options.only.as_ref().is_some_and(|only| !only.contains(&name)) {
                coverage.add("not-asked", &name, u64::from(part.triangles), count);
                continue;
            }
            let outcome = catalogue.pair(material.shader, material.bucket).and_then(|pair| refusal(catalogue, (&hung, &wrong), &options.skip, &name, pair));
            match outcome {
                Ok(pair) => chosen.push((Chosen { model: m, part: p, pair }, name)),
                Err(fall) => {
                    coverage.add(&reason_name(fall.reason), &name, u64::from(part.triangles), count);
                    log.add(&fall, loaded.use_of(m, p));
                }
            }
        }
    }
    chosen
}

/// `pair` of material shader `name`, or why it is refused before its
/// pipeline: a mesh program found to draw wrong, a pair (or its mesh
/// program) that hung, or `--skip`.
fn refusal(catalogue: &Catalogue, (hung, wrong): (&fallback::Hung, &fallback::Wrong), skip: &[String], name: &str, pair: PairKey) -> Result<PairKey, fallback::Fallback> {
    let fall = |reason: Reason, error: Option<String>| fallback::Fallback { shader: name.to_owned(), reason, programs: catalogue.pair_ids(pair), detail: Box::new(fallback::Detail { error, ..Default::default() }) };
    if let Some(why) = wrong.refuses_pair(&catalogue.program_name(pair.mesh.0), &catalogue.program_name(pair.pixel.0)) {
        return Err(fall(Reason::Mismatch, Some(format!("the pair draws wrong here: {why}"))));
    }
    if let Some(why) = hung.refuses((pair.mesh, pair.pixel)) {
        return Err(fall(Reason::GpuTimeLimit, Some(why.into())));
    }
    if catalogue.skipped(pair, skip) {
        return Err(fall(Reason::Skipped, None));
    }
    Ok(pair)
}

/// The chosen parts whose pair's pipeline was made; the others counted
/// and logged.
fn keep_made(chosen: Vec<(Chosen, String)>, (pairs, failed): (&HashMap<PairKey, PairPipeline>, &HashMap<PairKey, pipeline::Refused>), loaded: &Loaded, catalogue: &Catalogue, coverage: &mut Coverage, log: &mut fallback::Log) -> Vec<(Chosen, String)> {
    let mut kept = Vec::new();
    for (c, name) in chosen {
        let use_ = loaded.use_of(c.model, c.part);
        let triangles = use_.triangles;
        match failed.get(&c.pair) {
            Some(why) => {
                coverage.add(&reason_name(why.reason), &name, triangles, use_.draws);
                log.add(&catalogue.refused(&name, c.pair, why), use_);
            }
            None => {
                coverage.add("drawn", &name, triangles, use_.draws);
                log.drawn(&use_);
                let flags = pipeline::stale_flags(&catalogue.records, c.pair);
                if !flags.is_empty() {
                    let mut note = pipeline::Refused::new(Reason::StaleFlag, "drawn; the pixel program's FLAGGED label is stale".into());
                    note.detail.approximations = flags;
                    log.add(&catalogue.refused(&name, c.pair, &note), use_.clone());
                }
                if let Some(note) = pairs.get(&c.pair).and_then(descriptor_note) {
                    log.add(&catalogue.refused(&name, c.pair, &note), use_);
                }
                kept.push((c, name));
            }
        }
    }
    kept
}

/// The note of a drawn pair whose programs read descriptor words with
/// untraced bits (`descriptors.rs`).
pub fn descriptor_note(pair: &PairPipeline) -> Option<pipeline::Refused> {
    (!pair.descriptor_reads.is_empty()).then(|| {
        let mut note = pipeline::Refused::new(Reason::DescriptorWords, "drawn; descriptor words read with untraced bits (written as 0)".into());
        note.detail.approximations = pair.descriptor_reads.clone();
        note
    })
}

/// Logs the slow pairs' parts, and those of a pair that did not finish.
fn log_timings(drawn: &Result<(u64, HashMap<PairKey, fallback::Timing>), (PairKey, String)>, chosen: &[(Chosen, String)], loaded: &Loaded, catalogue: &Catalogue, log: &mut fallback::Log) {
    let refused = |c: &Chosen| -> Option<pipeline::Refused> {
        match drawn {
            Ok((_, timings)) => timings.get(&c.pair).filter(|t| t.median_us > SLOW_DRAW_US).map(|timing| {
                let mut slow = pipeline::Refused::new(Reason::Slow, format!("{:.0} us a draw", timing.median_us));
                slow.detail.timing = Some(*timing);
                slow
            }),
            // The run stops after: the device is lost to it.
            Err((pair, why)) => (c.pair == *pair).then(|| {
                let mut limit = pipeline::Refused::new(Reason::GpuTimeLimit, why.clone());
                limit.detail.error = Some(why.clone());
                limit
            }),
        }
    };
    for (c, name) in chosen {
        if let Some(why) = refused(c) {
            log.add(&catalogue.refused(name, c.pair, &why), loaded.use_of(c.model, c.part));
        }
    }
}

/// Writes the fallback log and says where, with its summary.
fn finish_log(log: &fallback::Log, cache: &Path) {
    match log.write(cache) {
        Ok(path) => eprintln!("title fallbacks: {} ({})", log.summary(), path.display()),
        Err(e) => eprintln!("title fallbacks: {} (not written: {e})", log.summary()),
    }
}

/// Checks each drawn part's triangles as the title draws them (its group's
/// head) against those ViceGripz's own decode of the group gives (what
/// the WGSL renderer draws), and whether ViceGripz would draw the part at
/// all (its references within the vertex block). Prints the totals and
/// the parts that differ.
fn geometry_check(models: &[Option<RawModel>], chosen: &[(usize, usize, PairKey)]) {
    let (mut head, mut decoded, mut refused, mut differ) = (0u64, 0u64, 0usize, Vec::new());
    for &(m, p, _) in chosen {
        let Some(model) = &models[m] else { continue };
        let part = &model.parts[p];
        let ours = vg_content::mesh::group(&part.meshlet_group);
        let count = vg_content::mesh::Block::read(&part.vertex_block).map(|b| b.count()).unwrap_or(0);
        head += u64::from(part.triangles);
        match ours {
            Some((triangles, largest)) if (largest as usize) < count => {
                decoded += triangles.len() as u64;
                if triangles.len() != part.triangles as usize {
                    differ.push(format!("{:?} part {p}: head {} decoded {}", model.name, part.triangles, triangles.len()));
                }
            }
            _ => {
                refused += 1;
                differ.push(format!("{:?} part {p}: head {} triangles, ViceGripz's decode refuses it", model.name, part.triangles));
            }
        }
    }
    println!("geometry: {} parts; triangles by the groups' heads {head}, by ViceGripz's decode {decoded}; {refused} parts its decode refuses; {} differ", chosen.len(), differ.len());
    for line in differ.iter().take(20) {
        println!("  {line}");
    }
    print_position_tags(models, chosen);
}

/// The vertex blocks' position tags (word 0's low byte: packed steps
/// or three floats) by mesh program, for telling the blocks a mesh
/// program is given apart.
fn print_position_tags(models: &[Option<RawModel>], chosen: &[(usize, usize, PairKey)]) {
    let mut tags: BTreeMap<(u64, u8), usize> = BTreeMap::new();
    for &(m, p, pair) in chosen {
        let Some(block) = models[m].as_ref().map(|model| &model.parts[p].vertex_block) else { continue };
        let tag = block.first().copied().unwrap_or(0);
        *tags.entry((pair.mesh.0, tag)).or_default() += 1;
    }
    let listed: Vec<String> = tags.iter().map(|((mesh, tag), parts)| format!("{mesh:016x} tag {tag:#04x}: {parts}")).collect();
    println!("position tags by mesh program: {}", listed.join(", "));
}

/// How long one pair's draws may take on the GPU before the run stops: a
/// translated program fed zeros where the title feeds data can loop
/// without end.
const PAIR_TIMEOUT: Duration = Duration::from_secs(4);

/// A pair's draws that take longer than this each on the GPU are logged
/// as slow.
const SLOW_DRAW_US: f64 = 2000.0;

/// The two words of a loop report (after its pair's draws finished).
fn read_report(device: &wgpu::Device, queue: &wgpu::Queue, report: &wgpu::Buffer) -> Option<[u32; 2]> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor { label: Some("title loop report read"), size: draw::LOOP_REPORT_BYTES, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(report, 0, &staging, 0, draw::LOOP_REPORT_BYTES);
    queue.submit([encoder.finish()]);
    staging.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(PAIR_TIMEOUT) }).ok()?;
    let bytes = staging.slice(..).get_mapped_range().ok()?;
    Some([u32::from_le_bytes(bytes[0..4].try_into().ok()?), u32::from_le_bytes(bytes[4..8].try_into().ok()?)])
}

/// Draws each pair's draws in a submission of its own, waiting for each
/// with a time limit so that a program that never ends is named, not
/// waited for (each pair's time
/// a draw into `timings`: the submission's wall time over its draws, an
/// upper bound of the GPU's mean, not a median).
fn draw_pairs(device: &wgpu::Device, queue: &wgpu::Queue, pairs: &HashMap<PairKey, PairPipeline>, shared: &Shared, scene: &draw::Scene, targets: &Targets, records: &HashMap<(u64, u32), index::Program>) -> Result<(u64, HashMap<PairKey, fallback::Timing>), (PairKey, String)> {
    let mut timings = HashMap::new();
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
        triangles += draw::encode(&mut encoder, pairs, &groups, scene, targets, &draw::PassOptions { only: Some(pair), one_draw: None, clear: k == 0, timestamps: None });
        eprintln!("drawing pair {}/{}: {} + {}", k + 1, order.len(), name(pair.mesh), name(pair.pixel));
        let started = Instant::now();
        let submission = queue.submit([encoder.finish()]);
        let waited = device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(PAIR_TIMEOUT) });
        if waited.is_err() || started.elapsed() >= PAIR_TIMEOUT {
            return Err((pair, format!("the pair {} + {} did not finish on the GPU within {:?}: stopped", name(pair.mesh), name(pair.pixel), PAIR_TIMEOUT)));
        }
        if let Some(error) = super::device::block_on(scope.pop()) {
            return Err((pair, format!("drawing {} + {}: {error}", name(pair.mesh), name(pair.pixel))));
        }
        if let Some(words) = groups.get(&pair).and_then(|g| g.report.as_ref()).and_then(|r| read_report(device, queue, r)) {
            println!("loop report {} + {}: header offset + 1 = {}, capped hits = {}", name(pair.mesh), name(pair.pixel), words[0], words[1]);
        }
        let draws = scene.draws.iter().filter(|d| scene.parts[d.part].pair == pair).count() as u64;
        timings.insert(pair, fallback::Timing { median_us: started.elapsed().as_secs_f64() * 1e6 / draws.max(1) as f64, draws });
    }
    if let Some(repeats) = std::env::var("VG_TITLE_TIME_PAIRS").ok().and_then(|n| n.parse::<usize>().ok()) {
        time_pairs(device, queue, (pairs, &groups), scene, targets, &order, repeats, &name);
    }
    Ok((triangles, timings))
}

/// A diagnostic (`VG_TITLE_TIME_PAIRS=n`): each pair's draws submitted
/// again `n` times, the median of each submission's wall time to done
/// printed (the encoding outside it; a compute form's dispatches inside).
#[allow(clippy::too_many_arguments)]
fn time_pairs(device: &wgpu::Device, queue: &wgpu::Queue, (pairs, groups): (&HashMap<PairKey, PairPipeline>, &HashMap<PairKey, draw::Groups>), scene: &draw::Scene, targets: &Targets, order: &[PairKey], repeats: usize, name: &dyn Fn((u64, u32)) -> String) {
    for &pair in order {
        let mut times: Vec<f64> = (0..repeats.max(1))
            .map(|_| {
                let mut encoder = device.create_command_encoder(&Default::default());
                draw::encode(&mut encoder, pairs, groups, scene, targets, &draw::PassOptions { only: Some(pair), one_draw: None, clear: false, timestamps: None });
                let started = Instant::now();
                let submission = queue.submit([encoder.finish()]);
                let _ = device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(PAIR_TIMEOUT) });
                started.elapsed().as_secs_f64() * 1e6
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let form = if pairs.get(&pair).is_some_and(|p| p.compute.is_some()) { "compute form" } else { "mesh form" };
        let draws = scene.draws.iter().filter(|d| scene.parts[d.part].pair == pair).count();
        println!("pair time: {} + {} ({form}): median {:.0} us, min {:.0} us over {} submissions of {draws} draws", name(pair.mesh), name(pair.pixel), times[times.len() / 2], times[0], times.len());
    }
}

/// Makes every pair's pipeline; the pipelines and why the others failed.
fn make_pipelines(device: &wgpu::Device, programs: &ProgramCache, catalogue: &Catalogue, wanted: &HashSet<PairKey>, shared: &mut Shared, instruments: pipeline::Instruments) -> (HashMap<PairKey, PairPipeline>, HashMap<PairKey, pipeline::Refused>) {
    let mut pairs = HashMap::new();
    let mut failed = HashMap::new();
    for &pair in wanted {
        match pipeline::make(device, programs, &catalogue.pack, &catalogue.records, (pair, catalogue.blend(&pair)), instruments) {
            Ok(made) => {
                shared.prepare(device, &made.bound);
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
fn report_pairs(pairs: &HashMap<PairKey, PairPipeline>, failed: &HashMap<PairKey, pipeline::Refused>, records: &HashMap<(u64, u32), index::Program>) {
    let name = |key: (u64, u32)| records.get(&key).map_or_else(|| format!("{:016x}", key.0), |r| r.name.clone());
    let mut total = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    for (key, pair) in pairs {
        let t = pair.timing;
        total = (total.0 + t.deserialise, total.1 + t.modules, total.2 + t.pipeline);
        println!("pair {} + {} ({:016x} + {:016x}): deserialise {:.1} ms, modules {:.1} ms, pipeline {:.1} ms; mesh output {} bytes, {} components a vertex, workgroup memory {} + {} staged bytes", name(key.mesh), name(key.pixel), key.mesh.0, key.pixel.0, t.deserialise.as_secs_f64() * 1e3, t.modules.as_secs_f64() * 1e3, t.pipeline.as_secs_f64() * 1e3, pair.budget.output_bytes, pair.budget.vertex_components, pair.budget.workgroup_bytes, pair.budget.staged_output_bytes);
        for b in &pair.bound {
            let record = records.get(if b.stage == super::emulate::Stage::Mesh { &key.mesh } else { &key.pixel }).and_then(|r| r.binding(b.own_binding));
            let what = record.map_or_else(|| "view_info".to_owned(), |r| format!("{}{} space {} stride {} ({})", r.class, r.register.map_or("-".into(), |v| v.to_string()), r.space.map_or("-".into(), |v| v.to_string()), r.stride, r.key_text));
            let count = b.slot.count.map_or_else(String::new, |n| format!(" x{n}"));
            println!("  {} {}/{}{count}: {what} -> {:?}{}", draw::stage_name(b.stage), b.slot.group, b.own_binding, b.feed, if b.feed.untraced() { " (untraced)" } else { "" });
        }
        for read in &pair.descriptor_reads {
            println!("  descriptor read: {read}");
        }
    }
    for (key, why) in failed {
        println!("pair {} + {}: not made: {}", name(key.mesh), name(key.pixel), why.message);
    }
    println!("pipelines: {} made, {} failed; deserialise {:.1} ms, modules {:.1} ms, pipelines {:.1} ms in all", pairs.len(), failed.len(), total.0.as_secs_f64() * 1e3, total.1.as_secs_f64() * 1e3, total.2.as_secs_f64() * 1e3);
}

/// Writes the colour target at `out` and every target side by side at
/// `<stem>-gbuffer.png`.
fn write_targets(device: &wgpu::Device, queue: &wgpu::Queue, targets: &Targets, out: &Path) -> Result<vg_content::pixels::Image> {
    let mut pictures = Vec::new();
    // The bridge's room target is not the title's (and not a picture).
    for (location, texture) in targets.colour.iter().filter(|(l, _)| *l != super::room::ROOM_TARGET) {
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
    pictures.into_iter().next().map(|(_, p)| p).ok_or_else(|| anyhow!("no colour target"))
}

/// Writes `<stem>-parts.txt`: each drawn part's model, number, material
/// shader, pair and textures by table place (to find a surface's inputs).
fn write_parts(models: &[Option<RawModel>], chosen: &[(Chosen, String)], described: &HashMap<(usize, usize), String>, catalogue: &Catalogue, out: &Path) -> Result<()> {
    let mut text = String::from("model part shader mesh pixel keys textures(place=key)\n");
    let mut listed: BTreeMap<String, String> = BTreeMap::new();
    for (c, shader) in chosen {
        if let Some(model) = &models[c.model]
            && let Some((vertex, pixel)) = catalogue.listed_names(model.materials[model.parts[c.part].material].shader)
        {
            listed.entry(shader.clone()).or_insert_with(|| format!("# {shader}: vertex/mesh {}; pixel {}\n", vertex.join(" "), pixel.join(" ")));
        }
        let Some(model) = &models[c.model] else { continue };
        let material = model.parts[c.part].material;
        let textures = described.get(&(c.model, material)).map_or("", String::as_str);
        text.push_str(&format!("{} {} {shader} {} {} {:016x}+{:016x} {textures}\n", model.name.as_deref().unwrap_or("?"), c.part, catalogue.program_name(c.pair.mesh.0), catalogue.program_name(c.pair.pixel.0), c.pair.mesh.0, c.pair.pixel.0));
    }
    text.extend(listed.into_values());
    let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("title");
    std::fs::write(out.with_file_name(format!("{stem}-parts.txt")), text)?;
    Ok(())
}

/// Writes `<stem>-overlay.png`: `colour` with the points of the drawn
/// parts as ViceGripz decodes them (`mesh::Block::points`), placed and
/// projected by `camera`, in red: where the title's mesh programs put the
/// same points, the red lies on the drawn surfaces.
fn overlay(mut colour: vg_content::pixels::Image, models: &[Option<RawModel>], chosen: &[(usize, usize, PairKey)], placed: &[(usize, [[f32; 4]; 3], u8)], camera: &Camera, out: &Path) -> Result<()> {
    let (width, height) = (colour.width as usize, colour.height as usize);
    let aspect = width as f32 / height as f32;
    let mut points_of: HashMap<usize, Vec<[f32; 3]>> = HashMap::new();
    for &(m, p, _) in chosen {
        let Some(model) = &models[m] else { continue };
        if let Ok(block) = vg_content::mesh::Block::read(&model.parts[p].vertex_block) {
            points_of.entry(m).or_default().extend(block.points());
        }
    }
    for (m, matrix, _) in placed {
        for point in points_of.get(m).into_iter().flatten() {
            let world: [f32; 3] = std::array::from_fn(|r| matrix[r][0] * point[0] + matrix[r][1] * point[1] + matrix[r][2] * point[2] + matrix[r][3]);
            let Some(seen) = camera.project(world, aspect) else { continue };
            let x = ((seen[0] * 0.5 + 0.5) * width as f32) as isize;
            let y = ((0.5 - seen[1] * 0.5) * height as f32) as isize;
            if (0..width as isize).contains(&x) && (0..height as isize).contains(&y) {
                let at = (y as usize * width + x as usize) * 4;
                colour.rgba[at..at + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
    }
    let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("title");
    let path = out.with_file_name(format!("{stem}-overlay.png"));
    crate::export::write_png(&path, &colour)?;
    println!("overlay: {}", path.display());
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

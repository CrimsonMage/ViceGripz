//! A mesh pipeline from a pair of the title's own programs: the mesh
//! program and the G-buffer pixel program of a material shader, both from
//! the IR pack, their interface made to meet (`interface.rs`), their
//! bindings laid out side by side (`bindings.rs`) and each fed what
//! `emulate.rs` says.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use eframe::egui_wgpu::wgpu;

use super::bindings::{self, PIXEL_BINDINGS, Shape, Slot};
use super::emulate::{self, Feed, Stage};
use super::fallback::{self, Reason};
use vg_game::shader_states::BlendState;

use super::index;
use super::interface;
use super::pack::Pack;
use crate::gui::gpu::program_cache::ProgramCache;

/// The G-buffer's targets by the pixel program's output location: the
/// formats 6StarWarrant saw the title's G-buffer pass use (`world-frame.md`,
/// pass 6): colour in sRGB, three plain targets, the velocity in half
/// floats, a sixth plain target.
pub const GBUFFER: [wgpu::TextureFormat; 7] = [
    wgpu::TextureFormat::Rgba8UnormSrgb,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rg16Float,
    wgpu::TextureFormat::Rgba8Unorm,
    // The bridge's room (`room.rs`), not the title's.
    wgpu::TextureFormat::R32Float,
];
/// The depth buffer: 32-bit floats, reversed (1 the near plane).
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// One binding of the pair, what it is fed and its layout.
#[derive(Debug, Clone)]
pub struct Bound {
    pub stage: Stage,
    pub slot: Slot,
    pub feed: Feed,
    /// The stride the lab records for it (what `view_info` holds).
    pub stride: u32,
    /// Its binding number as the program states it (before the pixel
    /// program's are moved up).
    pub own_binding: u32,
    /// Where it arrives on the console, as far as a descriptor table
    /// names it (`descriptors.rs` writes its words there).
    pub arrives: Arrives,
    /// The words of a table this path builds from the program's record
    /// ([`Feed::ChoiceViewInfo`]'s strides); empty for the rest.
    pub words: Vec<u32>,
}

/// Where a binding's descriptor sits on the console, for the descriptor
/// tables (contract 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Arrives {
    /// In the table whose pointer is in user-data register `ud`, `offset`
    /// bytes in.
    Table { ud: u32, offset: u32 },
    /// In the heap whose base is in user-data register `ud`.
    Heap { ud: u32 },
    /// The descriptor words of the table or heap at `ud` themselves.
    Words { ud: u32, heap: bool },
    /// Elsewhere (root constants, root views, the program's own words).
    #[default]
    Elsewhere,
}

impl Arrives {
    fn of(binding: &index::Binding) -> Arrives {
        if let Some(table) = binding.descriptor_table {
            return Arrives::Words { ud: table.ud, heap: table.heap };
        }
        match binding.source() {
            index::Source::Table { ud, offset } => Arrives::Table { ud, offset },
            index::Source::Heap { ud } => Arrives::Heap { ud },
            _ => Arrives::Elsewhere,
        }
    }
}

/// The mesh output memory every Vulkan device has (the least
/// `maxMeshOutputMemorySize` allows; NVIDIA's).
const MESH_OUTPUT_BYTES: u32 = 32 << 10;
/// The scalar outputs a vertex may have (`maxMeshOutputComponents`, the
/// least allowed; NVIDIA's).
const MESH_OUTPUT_COMPONENTS: u32 = 128;
/// The workgroup memory a mesh program may have
/// (`maxMeshSharedMemorySize`, the least allowed; NVIDIA's).
const MESH_SHARED_BYTES: u32 = 28 << 10;
/// Workgroup plus mesh output memory a mesh program may have on this GPU
/// before co-resident workgroups race (measured by 6StarWarrant's lab).
const MESH_POOL_BYTES: u32 = 48 << 10;

/// Why a mesh program is over a budget every device has, if it is: wgpu
/// does not check these, and a program over them is drawn wrong.
fn over_budget(budget: &super::prune::Budget) -> Option<String> {
    if budget.vertex_components > MESH_OUTPUT_COMPONENTS {
        return Some(format!("a vertex has {} output components, over the {MESH_OUTPUT_COMPONENTS} every device has (maxMeshOutputComponents)", budget.vertex_components));
    }
    let shared = budget.workgroup_bytes + budget.staged_output_bytes;
    if shared > MESH_SHARED_BYTES {
        return Some(format!("its workgroup memory is {shared} bytes ({} of its own, {} of mesh output naga stages there), over the {MESH_SHARED_BYTES} every device has (maxMeshSharedMemorySize)", budget.workgroup_bytes, budget.staged_output_bytes));
    }
    // Workgroup and output memory share one per-SM pool on this GPU: the
    // lab measured MST_DS_TerrainTransform (25,120 + 24,576 bytes) racing at
    // 72+ groups while under each limit alone (6SW, lab master 18080ce).
    if shared + budget.output_bytes > MESH_POOL_BYTES {
        return Some(format!("its workgroup memory ({shared} bytes) and mesh output ({} bytes) together are over the {MESH_POOL_BYTES} the lab measured on this GPU", budget.output_bytes));
    }
    (budget.output_bytes > MESH_OUTPUT_BYTES).then(|| format!("the mesh output takes {} bytes (vertices and primitives at 32-granularity), over the {MESH_OUTPUT_BYTES} every device has (maxMeshOutputMemorySize)", budget.output_bytes))
}

/// A pair's pipeline and how to bind it.
pub struct PairPipeline {
    pub pipeline: wgpu::RenderPipeline,
    /// What its mesh program asks of the per-workgroup budgets, after
    /// the unread outputs went (`prune.rs`).
    pub budget: super::prune::Budget,
    pub layouts: Vec<wgpu::BindGroupLayout>,
    pub bound: Vec<Bound>,
    pub timing: Timing,
    /// The descriptor words its programs read whose bits this path does
    /// not trace (`descriptors::untraced_reads`), for the log's notes.
    pub descriptor_reads: Vec<String>,
    /// The mesh program's compute form, where the linked mesh program is
    /// over a budget (`computeform.rs`): `pipeline` is then the pull
    /// vertex program with the pixel program, `bound` and `layouts` theirs.
    pub compute: Option<ComputeForm>,
}

/// A pair's compute form: the compute program, its bindings and layouts
/// (the mesh program's, with the dump), the dump's bytes a workgroup and
/// the triangles a workgroup's records hold.
pub struct ComputeForm {
    pub pipeline: wgpu::ComputePipeline,
    pub bound: Vec<Bound>,
    pub layouts: Vec<wgpu::BindGroupLayout>,
    pub stride_bytes: u64,
    pub primitives: u32,
    /// The device's storage offset alignment (a dump region's granularity).
    pub alignment: u64,
}

/// One side of a pair's bindings: what the bind groups are made of.
#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub bound: &'a [Bound],
    pub layouts: &'a [wgpu::BindGroupLayout],
}

impl Side<'_> {
    /// The dynamic offsets of a draw's group 0: the draw's slot for each
    /// of the slot's views.
    pub fn offsets(&self, slot: u32) -> Vec<u32> {
        vec![slot; self.bound.iter().filter(|b| b.slot.group == 0 && b.feed.per_draw()).count()]
    }
}

impl ComputeForm {
    pub fn side(&self) -> Side<'_> {
        Side { bound: &self.bound, layouts: &self.layouts }
    }

    /// The dump bytes a draw of `meshlets` workgroups writes, at the
    /// device's storage offset alignment.
    pub fn region(&self, meshlets: u32) -> u64 {
        (u64::from(meshlets.max(1)) * self.stride_bytes).next_multiple_of(self.alignment.max(1))
    }
}

/// What is written at `element` of the descriptor table `binding` of a
/// program whose bindings are `bound` (own binding numbers).
fn kind_at(bound: &[Bound], binding: u32, element: super::descriptors::Element) -> super::descriptors::Kind {
    use super::descriptors::{ENTRY_WORDS, Element, Kind};
    let Some(Arrives::Words { ud, heap }) = bound.iter().find(|b| b.own_binding == binding && b.slot.group == 0).map(|b| b.arrives) else { return Kind::Nothing };
    let table_entry = |e: u32| bound.iter().filter(|b| b.slot.count.is_none()).find(|b| matches!(b.arrives, Arrives::Table { ud: u, offset } if u == ud && offset / 4 == e - e % ENTRY_WORDS as u32)).map_or(Kind::Nothing, |b| Kind::of(b.slot.shape));
    let heap_kind = || {
        let shapes: Vec<Kind> = bound.iter().filter(|b| b.slot.count.is_some() && b.arrives == Arrives::Heap { ud }).map(|b| Kind::of(b.slot.shape)).collect();
        [Kind::Image, Kind::Buffer, Kind::Sampler].into_iter().find(|k| shapes.contains(k)).unwrap_or(Kind::Nothing)
    };
    match (heap, element) {
        (false, Element::Table(e)) => table_entry(e),
        (true, _) => heap_kind(),
        _ => Kind::Nothing,
    }
}

/// What making a pair cost.
#[derive(Debug, Clone, Copy, Default)]
pub struct Timing {
    pub deserialise: Duration,
    pub modules: Duration,
    pub pipeline: Duration,
}

/// The pair's programs by (key, native program), and where it is drawn
/// blended (a decal), the hash of the material shader whose declared
/// blend state it takes (`Catalogue::blend`); `None` for the opaque
/// G-buffer state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PairKey {
    pub mesh: (u64, u32),
    pub pixel: (u64, u32),
    pub blend: Option<u32>,
}

/// The pixel program's output locations.
fn fragment_outputs(module: &naga::Module) -> Vec<u32> {
    let mut out = Vec::new();
    for entry in module.entry_points.iter().filter(|e| e.stage == naga::ShaderStage::Fragment) {
        let Some(result) = &entry.function.result else { continue };
        match (&result.binding, &module.types[result.ty].inner) {
            (Some(naga::Binding::Location { location, .. }), _) => out.push(*location),
            (None, naga::TypeInner::Struct { members, .. }) => out.extend(members.iter().filter_map(|m| match m.binding {
                Some(naga::Binding::Location { location, .. }) => Some(location),
                _ => None,
            })),
            _ => {}
        }
    }
    out.sort_unstable();
    out
}

/// The bindings of one program with their feeds.
fn bound_of(stage: Stage, module: &naga::Module, record: &index::Program, moved: u32, code_words: Option<&[u32]>) -> Result<Vec<Bound>, String> {
    let heads = if stage == Stage::Mesh { emulate::masked_heads(module) } else { Vec::new() };
    let mut out = Vec::new();
    for slot in bindings::slots(module)? {
        let own_binding = slot.binding - moved;
        // The lab lists bindings of groups 0 and 2 by number; group 1 is
        // `view_info`, which it does not list, but for the choice strides
        // (from its 0a0a63e packs, with their group).
        let recorded = match slot.group {
            0 | 2 => record.binding(own_binding),
            1 => record.group_one_binding(own_binding),
            _ => None,
        };
        // A compute form's dump, moved to a group of its own.
        let feed = if slot.group == super::computeform::DUMP_GROUP { Feed::Dump } else { emulate::feed(stage, &Slot { binding: own_binding, ..slot }, recorded, record.labels(slot.group, own_binding), &heads) };
        let words = match feed {
            Feed::ChoiceViewInfo => record.choice_strides(),
            Feed::CodeWords => code_words.ok_or("its code words (the lab's code.pack) are not in the pack")?.to_vec(),
            _ => Vec::new(),
        };
        out.push(Bound { stage, slot, feed, stride: recorded.map_or(0, |b| b.stride), own_binding, arrives: recorded.map_or(Arrives::Elsewhere, Arrives::of), words });
    }
    Ok(out)
}

/// Why a pair's pipeline was not made: the reason for the fallback log,
/// a line for the report, and the detail 6StarWarrant acts on.
#[derive(Debug, Clone)]
pub struct Refused {
    pub reason: Reason,
    pub message: String,
    pub detail: Box<fallback::Detail>,
}

impl Refused {
    pub fn new(reason: Reason, message: String) -> Refused {
        Refused { reason, message, detail: Box::default() }
    }

    /// wgpu's or naga's error, kept whole.
    pub fn error(message: String) -> Refused {
        Refused { reason: Reason::PipelineError, detail: Box::new(fallback::Detail { error: Some(message.clone()), ..Default::default() }), message }
    }
}

impl From<String> for Refused {
    fn from(message: String) -> Refused {
        Refused::error(message)
    }
}

/// The lab's approximation that rebuilds a descriptor's fields from
/// texture or buffer queries: where it stands for a loop's counter the
/// loop's exit test never changes (6StarWarrant: the foliage pixel
/// program's 3x3x3 loop). Such a program is not drawn where a loop's exit
/// test depends on a query (`loop_exit_reads_query`) until the lab's fixed
/// pack.
pub const REBUILT_DESCRIPTOR: &str = "descriptor fields rebuilt from texture or buffer queries";

/// Why a program is not drawn, if it is not: the lab flags it as wrong at
/// NVIDIA's 32-lane subgroups, or it may loop for ever (`REBUILT_DESCRIPTOR`).
fn refusal(record: &index::Program, module: &naga::Module) -> Option<Refused> {
    let flags = flagged(record);
    // A pixel program's label is stale (6StarWarrant, from r5g-137c12c:
    // pixel programs' cross-lane uses are proven width-safe): drawn, the
    // label noted (`stale_flags`).
    if let Some(flag) = flags.first().filter(|_| record.stage != "Ps") {
        let mut refused = Refused::new(Reason::Flagged, format!("{} flagged by the lab ({})", record.name, flag.chars().take(60).collect::<String>()));
        refused.detail.approximations = flags;
        return Some(refused);
    }
    // The lab's own finding where its record has it, else ours.
    if let Some(headers) = &record.invariant_loop_exits {
        return (!headers.is_empty()).then(|| {
            let mut refused = Refused::new(Reason::LoopRisk, format!("{} has loops whose exit never changes (the lab's invariant_loop_exits at {headers:?})", record.name));
            refused.detail.error = Some(format!("invariant_loop_exits {headers:?}"));
            refused
        });
    }
    (record.approximations.contains_key(REBUILT_DESCRIPTOR) && loop_exit_reads_query(module)).then(|| {
        let mut refused = Refused::new(Reason::LoopRisk, format!("{} has a loop whose exit reads only a size query, and rebuilt descriptor fields (may never end)", record.name));
        refused.detail.approximations = vec![REBUILT_DESCRIPTOR.to_owned()];
        refused
    })
}

/// The lab's `FLAGGED` approximation keys of a program.
fn flagged(record: &index::Program) -> Vec<String> {
    record.approximations.keys().filter(|k| k.starts_with("FLAGGED")).cloned().collect()
}

/// The stale `FLAGGED` labels of a pair's pixel program, drawn all the
/// same, for the log's notes.
pub fn stale_flags(records: &HashMap<(u64, u32), index::Program>, pair: PairKey) -> Vec<String> {
    records.get(&pair.pixel).filter(|r| r.stage == "Ps").map(flagged).unwrap_or_default()
}

/// Whether a loop of any function of `module` leaves by a test that
/// depends on a texture's or buffer's size query and on nothing that
/// changes from one turn to the next (6StarWarrant's signature of the
/// hang): no local variable stored in the loop, no load from memory, no
/// atomic, subgroup or call result. `i < arrayLength(buf)` or a loop to
/// `textureNumLevels` also reads its counter, and is drawn.
pub fn loop_exit_reads_query(module: &naga::Module) -> bool {
    let functions = module.functions.iter().map(|(_, f)| f).chain(module.entry_points.iter().map(|e| &e.function));
    functions.into_iter().any(|f| {
        exits(&f.body, None).iter().any(|&(condition, turn)| {
            let mut found = Found::default();
            trace(f, condition, &stored_in(f, turn), &mut found);
            found.query && !found.carried
        })
    })
}

/// A loop's body and continuing block: what one turn runs.
type Turn<'a> = (&'a naga::Block, &'a naga::Block);

/// The conditions a loop is left by in `block`, each with its loop's
/// turn: each loop's `break if` and the condition of an `if` whose branch
/// breaks straight out (`turn`: `block` is in that loop).
fn exits<'a>(block: &'a naga::Block, turn: Option<Turn<'a>>) -> Vec<(naga::Handle<naga::Expression>, Turn<'a>)> {
    let breaks = |b: &naga::Block| b.iter().any(|s| matches!(s, naga::Statement::Break));
    let mut out = Vec::new();
    for statement in block.iter() {
        match statement {
            naga::Statement::Loop { body, continuing, break_if } => {
                let own = (body, continuing);
                out.extend(exits(body, Some(own)));
                out.extend(exits(continuing, Some(own)));
                out.extend(break_if.map(|c| (c, own)));
            }
            naga::Statement::If { condition, accept, reject } => {
                if let Some(turn) = turn.filter(|_| breaks(accept) || breaks(reject)) {
                    out.push((*condition, turn));
                }
                out.extend(exits(accept, turn));
                out.extend(exits(reject, turn));
            }
            naga::Statement::Block(inner) => out.extend(exits(inner, turn)),
            naga::Statement::Switch { cases, .. } => cases.iter().for_each(|case| out.extend(exits(&case.body, None))),
            _ => {}
        }
    }
    out
}

/// What an exit test was found to depend on.
#[derive(Default)]
struct Found {
    query: bool,
    carried: bool,
}

/// The local variable (or global) a pointer is a part of.
fn root(function: &naga::Function, mut pointer: naga::Handle<naga::Expression>) -> naga::Handle<naga::Expression> {
    while let naga::Expression::Access { base, .. } | naga::Expression::AccessIndex { base, .. } = function.expressions[pointer] {
        pointer = base;
    }
    pointer
}

/// The local variables stored to in one turn of a loop.
fn stored_in(function: &naga::Function, (body, continuing): Turn) -> Vec<naga::Handle<naga::LocalVariable>> {
    let mut out = Vec::new();
    for (pointer, _) in stores(function, body).into_iter().chain(stores(function, continuing)) {
        if let naga::Expression::LocalVariable(v) = function.expressions[pointer] {
            out.push(v);
        }
    }
    out
}

/// Every store in `block`: the stored-to variable's root and the value.
fn stores(function: &naga::Function, block: &naga::Block) -> Vec<(naga::Handle<naga::Expression>, naga::Handle<naga::Expression>)> {
    let mut out = Vec::new();
    for statement in block.iter() {
        match statement {
            naga::Statement::Store { pointer, value } => out.push((root(function, *pointer), *value)),
            naga::Statement::Block(b) => out.extend(stores(function, b)),
            naga::Statement::If { accept, reject, .. } => {
                out.extend(stores(function, accept));
                out.extend(stores(function, reject));
            }
            naga::Statement::Loop { body, continuing, .. } => {
                out.extend(stores(function, body));
                out.extend(stores(function, continuing));
            }
            naga::Statement::Switch { cases, .. } => cases.iter().for_each(|c| out.extend(stores(function, &c.body))),
            _ => {}
        }
    }
    out
}

/// Follows `expression`'s operands (and, for a local variable stored only
/// outside the loop, the values stored to it), noting a size query and
/// anything that changes from turn to turn (`changing`: the variables the
/// loop stores to).
fn trace(function: &naga::Function, expression: naga::Handle<naga::Expression>, changing: &[naga::Handle<naga::LocalVariable>], found: &mut Found) {
    let mut seen = Vec::new();
    let mut work = vec![expression];
    while let Some(e) = work.pop() {
        if seen.contains(&e) {
            continue;
        }
        seen.push(e);
        work.extend(operands(function, e, changing, found));
    }
}

/// The operands of `e` to follow; notes what `e` itself is.
fn operands(function: &naga::Function, e: naga::Handle<naga::Expression>, changing: &[naga::Handle<naga::LocalVariable>], found: &mut Found) -> Vec<naga::Handle<naga::Expression>> {
    use naga::Expression as E;
    match function.expressions[e] {
        E::ImageQuery { .. } | E::ArrayLength(_) => {
            found.query = true;
            Vec::new()
        }
        E::AtomicResult { .. } | E::SubgroupBallotResult | E::SubgroupOperationResult { .. } | E::CallResult(_) | E::WorkGroupUniformLoadResult { .. } | E::ImageLoad { .. } | E::ImageSample { .. } => {
            found.carried = true;
            Vec::new()
        }
        E::Load { pointer } => match function.expressions[root(function, pointer)] {
            E::LocalVariable(v) if changing.contains(&v) => {
                found.carried = true;
                Vec::new()
            }
            E::LocalVariable(_) => {
                let at = root(function, pointer);
                let mut values: Vec<_> = stores(function, &function.body).into_iter().filter(|(r, _)| *r == at).map(|(_, v)| v).collect();
                values.push(pointer);
                values
            }
            // A load from memory may change from turn to turn.
            _ => {
                found.carried = true;
                Vec::new()
            }
        },
        E::Binary { left, right, .. } => vec![left, right],
        E::Unary { expr, .. } | E::As { expr, .. } => vec![expr],
        E::Select { condition, accept, reject } => vec![condition, accept, reject],
        E::Math { arg, arg1, arg2, arg3, .. } => [Some(arg), arg1, arg2, arg3].into_iter().flatten().collect(),
        E::Access { base, index } => vec![base, index],
        E::AccessIndex { base, .. } => vec![base],
        E::Swizzle { vector, .. } => vec![vector],
        E::Splat { value, .. } => vec![value],
        E::Relational { argument, .. } => vec![argument],
        E::Compose { ref components, .. } => components.clone(),
        _ => Vec::new(),
    }
}

/// Diagnostic changes to a pair's programs.
#[derive(Debug, Clone, Copy, Default)]
pub struct Instruments {
    /// The pixel program shows this probe (`probe.rs`).
    pub probe: Option<super::probe::Probe>,
    /// The mesh program copies its positions out (`capture.rs`).
    pub capture: bool,
}

/// Links a pair's programs, all in one place (to be swapped for the
/// lab's pair linker when it lands): the mesh program's stores made to
/// meet what the pixel program reads, the outputs it never reads taken
/// out, and the pair refused where the mesh program is still over a
/// budget every device has. The mesh program's budget after.
fn link(mesh: &mut naga::Module, pixel: &mut naga::Module, pixel_record: &index::Program) -> Result<(super::prune::Budget, Option<String>), Refused> {
    // Packs from the lab's 6405009 on name every output and input with the
    // signature registers it carries: linked by semantic, both modules
    // rewritten (the pixel locations renumbered densely). From 6fb441d
    // they name each pixel input's form (`in{L}` dwords, `inh{L}` halves)
    // and the lab's linker unpacks, prunes and sizes by number.
    let semantic = super::linksem::link_pair(mesh, pixel).map_err(|e| Refused::new(Reason::PairingFailed, e))?;
    let linked = match semantic {
        Some((linked, renumbered, report)) => {
            *pixel = renumbered;
            Some((linked, report))
        }
        None if lab_linked(mesh, pixel) => Some(super::link::link(mesh, pixel).map_err(|e| Refused::new(Reason::PairingFailed, e))?),
        None => None,
    };
    if let Some((linked, report)) = linked {
        *mesh = linked;
        // wgpu's inter-stage checks, before a pipeline is made of it.
        let errors = super::link::interface_errors(mesh, pixel).map_err(|e| Refused::new(Reason::PairingFailed, e))?;
        if !errors.is_empty() {
            return Err(Refused::new(Reason::PairingFailed, format!("the linked pair does not meet: {}", errors.join("; "))));
        }
        drop_outputs(mesh, pixel)?;
        let budget = super::prune::budget(mesh).map_err(|e| Refused::new(Reason::PairingFailed, e))?;
        // The lab counts every workgroup variable, the staged mesh output
        // among them: the same sum as ours.
        if report.workgroup_bytes != budget.workgroup_bytes + budget.staged_output_bytes {
            eprintln!("title: the lab's linker counts {} workgroup bytes, ViceGripz {} + {} staged", report.workgroup_bytes, budget.workgroup_bytes, budget.staged_output_bytes);
        }
        if report.workgroup_bytes > MESH_SHARED_BYTES {
            let why = format!("its linked workgroup memory is {} bytes (the lab's linker), over the {MESH_SHARED_BYTES} every device has (maxMeshSharedMemorySize)", report.workgroup_bytes);
            return Ok((budget, Some(why)));
        }
        return Ok((budget, over_budget(&budget)));
    }
    // Round 5 packs read an f16 attribute's halves from the location's own
    // components (contract 10); older ones low halves at L, high at L + 16.
    let halves = if pixel_record.approximations.contains_key(index::F16_IN_COMPONENTS) { interface::Halves::Components } else { interface::Halves::HighAt16 };
    interface::meet(mesh, pixel, halves).map_err(|e| Refused::new(Reason::PairingFailed, e))?;
    // Outputs no pixel program reads go: the mesh output's memory has a
    // limit, and a program over it is drawn wrong (`prune.rs`).
    super::prune::drop_unread(mesh, &interface::fragment_inputs(pixel)).map_err(|e| Refused::new(Reason::PairingFailed, e))?;
    drop_outputs(mesh, pixel)?;
    let budget = super::prune::budget(mesh).map_err(|e| Refused::new(Reason::PairingFailed, e))?;
    Ok((budget, over_budget(&budget)))
}

/// Refuses a pair whose pixel program reads a location past the device's
/// inter-stage variables (the device asks for the adapter's own limit,
/// often above wgpu's default 16; a few semantic links need more).
fn inter_stage_fits(device: &wgpu::Device, pixel: &naga::Module) -> Result<(), Refused> {
    let limit = device.limits().max_inter_stage_shader_variables;
    let highest = super::link::inputs(pixel).map_err(|e| Refused::new(Reason::PairingFailed, e))?.iter().map(|(l, _)| *l).max();
    match highest {
        Some(l) if l >= limit => Err(Refused::new(Reason::PairingFailed, format!("the linked pixel program reads location {l}, past the device's {limit} inter-stage variables (max_inter_stage_shader_variables)"))),
        _ => Ok(()),
    }
}

/// A diagnostic (`VG_TITLE_DROP_OUTPUTS=n`): the `n` highest locations
/// taken out of both programs, to bring a mesh program under a budget.
fn drop_outputs(mesh: &mut naga::Module, pixel: &mut naga::Module) -> Result<(), Refused> {
    if let Some(count) = std::env::var("VG_TITLE_DROP_OUTPUTS").ok().and_then(|n| n.parse().ok()) {
        let dropped = super::prune::drop_highest(mesh, pixel, count).map_err(|e| Refused::new(Reason::PairingFailed, e))?;
        eprintln!("diagnostic: locations {dropped:?} dropped from both programs");
    }
    Ok(())
}

/// Whether a pair names its interface's forms as the lab's linker reads
/// them: some pixel input read as halves (`inh{L}`), and every mesh
/// output named by its form (`p{n}`, `h{n}`).
pub fn lab_linked(mesh: &naga::Module, pixel: &naga::Module) -> bool {
    let halves = super::link::inputs(pixel).is_ok_and(|inputs| inputs.iter().any(|(_, name)| name.starts_with("inh")));
    let named = super::link::outputs(mesh).is_ok_and(|outputs| outputs.iter().all(|(n, name)| *name == format!("p{n}") || *name == format!("h{n}")));
    halves && named
}

/// Makes the pipeline of `pair`: the programs out of `pack`, their
/// records out of `records`, changed as `instruments` asks.
pub fn make(device: &wgpu::Device, programs: &ProgramCache, pack: &Pack, records: &HashMap<(u64, u32), index::Program>, (pair, blend): (PairKey, Option<BlendState>), instruments: Instruments) -> Result<PairPipeline, Refused> {
    let mut timing = Timing::default();
    let started = Instant::now();
    let mut mesh = pack.module(pair.mesh.0, pair.mesh.1)?;
    let mut pixel = pack.module(pair.pixel.0, pair.pixel.1)?;
    timing.deserialise = started.elapsed();
    let mesh_record = records.get(&pair.mesh).ok_or_else(|| Refused::new(Reason::Untranslated, "the mesh program is not in the index".into()))?;
    let pixel_record = records.get(&pair.pixel).ok_or_else(|| Refused::new(Reason::Untranslated, "the pixel program is not in the index".into()))?;
    // The lab flags a program whose translation is known to be wrong
    // where the subgroup is narrower than the console's 64 lanes (NVIDIA's
    // 32): not drawn, counted.
    for (record, module) in [(mesh_record, &mesh), (pixel_record, &pixel)] {
        if let Some(why) = refusal(record, module) {
            return Err(why);
        }
    }
    // The compute form's pull program is linked from the modules as read.
    let unlinked = mesh_record.compute_program.is_some().then(|| (mesh.clone(), pixel.clone()));
    let (budget, over) = link(&mut mesh, &mut pixel, pixel_record)?;
    inter_stage_fits(device, &pixel)?;
    // Still over a budget once linked: the lab's compute form, where it
    // made one, else refused (contract 10).
    let compute = match (over, unlinked) {
        (None, _) => None,
        (Some(why), None) => return Err(Refused::error(why)),
        (Some(why), Some((unlinked, unlinked_pixel))) => Some(super::computeform::Prepared::new(pack, mesh_record, pair.mesh, &unlinked, &unlinked_pixel).map_err(|e| Refused::error(format!("{why}; its compute form: {e}")))?),
    };
    if compute.is_some() && pair.blend.is_some() {
        return Err(Refused::error("a blended (decal) pair's compute form is not drawn in the decal pass".into()));
    }
    if compute.is_some() && instruments.capture {
        return Err(Refused::error("capture: a compute form's positions are in its dump, not captured".into()));
    }
    bindings::shrink_heaps(&mut mesh);
    bindings::shrink_heaps(&mut pixel);
    if let Some(probe) = instruments.probe {
        super::probe::apply(&mut pixel, probe)?;
    }
    if instruments.capture {
        super::capture::instrument(&mut mesh).map_err(|e| Refused::error(format!("capture: {e}")))?;
    }
    // The bridge's room (`room.rs`): a pixel program that cannot take it
    // is drawn all the same and lit as outdoors (its room target not
    // written), never refused for it.
    if let Err(why) = super::room::add_output(&mut pixel) {
        eprintln!("title: {} lit as outdoors (no room output: {why})", pixel_record.name);
    }
    bindings::renumber(&mut pixel, PIXEL_BINDINGS);
    let outputs = fragment_outputs(&pixel);
    if outputs.iter().any(|&l| l as usize >= GBUFFER.len()) {
        return Err(Refused::error(format!("the pixel program writes location {:?}, past the G-buffer's targets", outputs.last())));
    }
    // A compute form is a pack entry of its own, its code words with it.
    let mesh_program = mesh_record.compute_program.filter(|_| compute.is_some()).unwrap_or(pair.mesh.1);
    let (mesh_code, pixel_code) = (pack.code_words(pair.mesh.0, mesh_program), pack.code_words(pair.pixel.0, pair.pixel.1));
    let mut bound = bound_of(Stage::Mesh, compute.as_ref().map_or(&mesh, |c| &c.compute), mesh_record, 0, mesh_code.as_deref())?;
    let pixel_bound = bound_of(Stage::Pixel, &pixel, pixel_record, PIXEL_BINDINGS, pixel_code.as_deref())?;
    // The lab's own record of the bits each program observes where it has
    // one; else a scan of the module's reads (conservative: later shifts
    // are not followed).
    let mut descriptor_reads = match &mesh_record.desc_reads {
        Some(reads) => super::descriptors::untraced_lab_reads("mesh", reads),
        None => super::descriptors::untraced_reads("mesh", &super::descriptors::reads(&mesh), |b, e| kind_at(&bound, b, e)),
    };
    descriptor_reads.extend(match &pixel_record.desc_reads {
        Some(reads) => super::descriptors::untraced_lab_reads("pixel", reads),
        None => {
            // The pixel program's reads, by its bindings as moved up.
            let pixel_reads: Vec<super::descriptors::Read> = super::descriptors::reads(&pixel).into_iter().map(|r| super::descriptors::Read { binding: r.binding - PIXEL_BINDINGS, ..r }).collect();
            super::descriptors::untraced_reads("pixel", &pixel_reads, |b, e| kind_at(&pixel_bound, b, e))
        }
    });
    bound.extend(pixel_bound);
    // An image's memory as a buffer (the lab's contract 6) is not bound
    // yet: never run such a program on anything else.
    if let Some((record, memory)) = [mesh_record, pixel_record].iter().find_map(|r| r.bindings.iter().find(|b| b.image_memory.is_some()).map(|b| (*r, b))) {
        let what = "an image's memory as a buffer";
        let mut refused = Refused::new(Reason::BindingUnresolved, format!("{} binds {what} at {} (not bound yet)", record.name, memory.binding));
        refused.detail.binding = Some(fallback::BindingMiss {
            class: memory.class.clone(),
            register: memory.register,
            space: memory.space,
            kind: memory.kind.clone(),
            stride: memory.stride,
            key: memory.key_text.clone(),
            had: format!("nothing ({what} not bound yet)"),
        });
        return Err(refused);
    }
    // The palette record is bound inside the draw's slot.
    let alignment = device.limits().min_storage_buffer_offset_alignment as usize;
    if bound.iter().any(|b| b.feed == Feed::TintRows) && !super::camera::TINT_RECORD.is_multiple_of(alignment) {
        return Err(Refused::new(Reason::BindingUnresolved, format!("the palette record's place in a draw's slot does not meet the device's storage offset alignment {alignment}")));
    }
    // A storage texture is written outside the G-buffer (a side effect
    // the title's other passes read); not emulated, so not drawn.
    // A storage texture other than a 2-D one of a mapped format is not
    // emulated (a 2-D one is a write-only side output, bound to a scratch:
    // 6StarWarrant, `PS_TexturedDeferred_62941270`).
    if let Some(b) = bound.iter().find(|b| matches!(b.slot.shape, Shape::StorageTexture { dimension, format, .. } if dimension != wgpu::TextureViewDimension::D2 || format.is_none())) {
        let record = if b.stage == Stage::Mesh { mesh_record } else { pixel_record };
        let mut refused = Refused::new(Reason::BindingUnresolved, format!("a storage texture at {}/{} (not emulated)", b.slot.group, b.own_binding));
        refused.detail.binding = record.binding(b.own_binding).map(|m| fallback::BindingMiss {
            class: m.class.clone(),
            register: m.register,
            space: m.space,
            kind: m.kind.clone(),
            stride: m.stride,
            key: m.key_text.clone(),
            had: "nothing (storage textures are not emulated)".into(),
        });
        return Err(refused);
    }
    if let Some(prepared) = compute {
        return super::computeform::make(device, programs, prepared, bound, pixel, &outputs, (budget, timing, descriptor_reads));
    }
    let layouts = layouts(device, &bound, wgpu::ShaderStages::MESH);
    let started = Instant::now();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mesh_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("title mesh"), source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(mesh)) });
    let pixel_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("title pixel"), source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(pixel)) });
    if let Some(error) = super::device::block_on(scope.pop()) {
        return Err(Refused::error(format!("module: {error}")));
    }
    timing.modules = started.elapsed();
    let started = Instant::now();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let layout_refs: Vec<Option<&wgpu::BindGroupLayout>> = layouts.iter().map(Some).collect();
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("title pair"), bind_group_layouts: &layout_refs, immediate_size: 0 });
    let targets = super::blend::targets(&GBUFFER, &outputs, blend.as_ref()).map_err(Refused::error)?;
    let pipeline = programs.mesh(device, &wgpu::MeshPipelineDescriptor {
        label: Some("title pair"),
        layout: Some(&pipeline_layout),
        task: None,
        mesh: wgpu::MeshState { module: &mesh_module, entry_point: Some("main"), compilation_options: Default::default() },
        // The title's rasteriser state is not read: no culling (a face is
        // drawn whichever way it turns).
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        depth_stencil: Some(pair_depth_state(blend.is_some())),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState { module: &pixel_module, entry_point: Some("main"), compilation_options: Default::default(), targets: &targets }),
        multiview: None,
        cache: programs.cache(),
    });
    if let Some(error) = super::device::block_on(scope.pop()) {
        return Err(Refused::error(format!("pipeline: {error}")));
    }
    timing.pipeline = started.elapsed();
    Ok(PairPipeline { pipeline, budget, layouts, bound, timing, descriptor_reads, compute: None })
}

/// Every pair draws into all the G-buffer's targets (one pass), writing
/// those its pixel program has outputs for (`outputs`).
pub fn gbuffer_targets(outputs: &[u32]) -> Vec<Option<wgpu::ColorTargetState>> {
    (0..GBUFFER.len() as u32).map(|l| Some(wgpu::ColorTargetState { format: GBUFFER[l as usize], blend: None, write_mask: if outputs.contains(&l) { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() } })).collect()
}

/// The depth test every opaque pair draws with: reversed depth, written.
pub fn depth_state() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::Greater), stencil: Default::default(), bias: Default::default() }
}

/// The depth test of a pair: a decal's (`blended`) or an opaque part's.
fn pair_depth_state(blended: bool) -> wgpu::DepthStencilState {
    if blended { decal_depth_state() } else { depth_state() }
}

/// The depth test of a decal's pass, as the title's code sets it: drawn
/// where it is as near as the surface under it or nearer, not written, no
/// bias (a decal lies on the surface it marks).
fn decal_depth_state() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState { depth_write_enabled: Some(false), depth_compare: Some(wgpu::CompareFunction::GreaterEqual), ..depth_state() }
}

/// The pair's bind group layouts, groups 0 to 2 (and a compute form's
/// dump group), the mesh program's bindings seen by `mesh_stage` (a
/// compute form's: compute).
pub fn layouts(device: &wgpu::Device, bound: &[Bound], mesh_stage: wgpu::ShaderStages) -> Vec<wgpu::BindGroupLayout> {
    let groups = bound.iter().map(|b| b.slot.group + 1).max().unwrap_or(0).max(3);
    (0..groups)
        .map(|group| {
            let entries: Vec<wgpu::BindGroupLayoutEntry> = bound
                .iter()
                .filter(|b| b.slot.group == group)
                .map(|b| {
                    let visibility = match b.stage {
                        Stage::Mesh => mesh_stage,
                        Stage::Pixel => wgpu::ShaderStages::FRAGMENT,
                        Stage::Vertex => wgpu::ShaderStages::VERTEX,
                    };
                    bindings::layout_entry(&b.slot, visibility, b.feed.per_draw() || b.feed == Feed::Dump)
                })
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("title group"), entries: &entries })
        })
        .collect()
}

impl PairPipeline {
    /// The bindings the render pipeline's bind groups are made of.
    pub fn side(&self) -> Side<'_> {
        Side { bound: &self.bound, layouts: &self.layouts }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(approximations: &[&str]) -> index::Program {
        let mut program: index::Program = serde_json::from_str(r#"{"key":"00000000000000ab","program":0,"name":"PS_x","stage":"Ps","ok":true,"approximations":{},"bindings":[]}"#).unwrap();
        program.approximations = approximations.iter().map(|a| (a.to_string(), 1)).collect();
        program
    }

    /// The hang's shape: the exit compares two things that never change.
    const QUERY_LOOP: &str = "@group(0) @binding(0) var t: texture_2d<f32>; @fragment fn main() -> @location(0) vec4<f32> { var n = 0u; let size = textureDimensions(t).x; loop { if size < 4u { break; } n += 1u; } return vec4<f32>(f32(n)); }";
    /// A legitimate loop to a texture's size: its counter changes.
    const COUNTED_QUERY_LOOP: &str = "@group(0) @binding(0) var t: texture_2d<f32>; @fragment fn main() -> @location(0) vec4<f32> { var n = 0u; let size = textureNumLevels(t); for (var i = 0u; i < size; i++) { n += i; } return vec4<f32>(f32(n)); }";
    const PLAIN_LOOP: &str = "@fragment fn main() -> @location(0) vec4<f32> { var n = 0; for (var i = 0; i < 3; i++) { if i > 1 { n += i; } } return vec4<f32>(f32(n)); }";
    const STRAIGHT: &str = "@group(0) @binding(0) var t: texture_2d<f32>; @fragment fn main() -> @location(0) vec4<f32> { return vec4<f32>(f32(textureDimensions(t).x)); }";

    #[test]
    fn budgets_refuse_what_races() {
        let budget = |workgroup_bytes, staged_output_bytes, output_bytes| super::super::prune::Budget { workgroup_bytes, staged_output_bytes, vertex_components: 36, output_bytes };
        // The commonest pair fits every rule.
        assert!(over_budget(&budget(528, 20496, 20480)).is_none());
        // 4dbafe93: the staged output over the workgroup limit.
        assert!(over_budget(&budget(528, 28688, 28672)).is_some());
        // Terrain (6SW's measure): under each limit, over the pool.
        assert!(over_budget(&budget(25120, 0, 24576)).is_some_and(|why| why.contains("together")));
    }

    #[test]
    fn a_loop_left_by_a_query_with_rebuilt_descriptors_is_refused() {
        let parse = |text: &str| naga::front::wgsl::parse_str(text).unwrap();
        let (query, plain, straight) = (parse(QUERY_LOOP), parse(PLAIN_LOOP), parse(STRAIGHT));
        assert!(loop_exit_reads_query(&query));
        assert!(!loop_exit_reads_query(&parse(COUNTED_QUERY_LOOP)));
        assert!(!loop_exit_reads_query(&plain) && !loop_exit_reads_query(&straight));
        assert!(refusal(&record(&[REBUILT_DESCRIPTOR]), &query).is_some());
        assert!(refusal(&record(&[REBUILT_DESCRIPTOR]), &plain).is_none());
        assert!(refusal(&record(&["float mode register writes ignored"]), &query).is_none());
        // A pixel program's label is stale and drawn; another stage's refused.
        assert!(refusal(&record(&["FLAGGED: cross-lane op"]), &straight).is_none());
        let mut mesh = record(&["FLAGGED: cross-lane op"]);
        mesh.stage = "Ms".into();
        assert!(refusal(&mesh, &straight).is_some_and(|r| r.reason == Reason::Flagged));
        // The lab's own finding, where its record has one, decides.
        let mut found = record(&[REBUILT_DESCRIPTOR]);
        found.invariant_loop_exits = Some(vec![]);
        assert!(refusal(&found, &query).is_none());
        found.invariant_loop_exits = Some(vec![0x1a0]);
        assert!(refusal(&found, &plain).is_some_and(|r| r.reason == Reason::LoopRisk));
    }
}

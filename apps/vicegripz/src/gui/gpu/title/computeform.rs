//! The compute form of a mesh program (the shader lab's contract 10, from
//! its 8dfe7cf packs): for a mesh program still over a budget after the
//! pair is linked, the lab ships a second translation of the same body as
//! a compute program (pack entry `program + 0x100`) whose exports go to a
//! dump buffer instead of naga's staged mesh output, and the pair is drawn
//! by dispatching it with the mesh draw's group counts, then drawing
//! `groups * primitives` triangles with a **pull vertex program** that
//! reads them back. The pixel program runs unchanged.
//!
//! The dump layout and the pull vertex program follow the lab's
//! `meshcompute.rs` at 8dfe7cf (the user's own code; its pull program is
//! built there with the lab's own WGSL builder, so it is built here as
//! naga IR from the same layout and the linker's plan, until the lab's
//! naga-only builder lands):
//!
//! - workgroup `w` owns `stride` words from `w * stride`, with
//!   `vs = 4 + 4 * locations`;
//! - vertex `v` (< `mv`) at `v * vs`: the position, then each location in
//!   ascending order, four f32 words each;
//! - primitive `p` (< `mp`) at `mv * vs + p * 4`: three vertex indices and a
//!   cull word (1 culled);
//! - then the vertex count and the primitive count;
//! - `stride = mv * vs + mp * 4 + 2`.

use std::time::Instant;

use eframe::egui_wgpu::wgpu;
use std::collections::HashMap;

use naga::{AddressSpace, Arena, ArraySize, BinaryOperator, Binding, Block, BuiltIn, EntryPoint, Expression, Function, FunctionArgument, FunctionResult, GlobalVariable, Handle, Interpolation, Literal, MathFunction, Module, ResourceBinding, Sampling, Scalar, ScalarKind, ShaderStage, Span, Statement, StorageAccess, StructMember, Type, TypeInner, VectorSize};

use super::bindings::{Shape, Slot};
use super::emulate::{Feed, Stage};
use super::fallback::Reason;
use super::index;
use super::link::Action;
use super::pack::Pack;
use super::pipeline::{self, Arrives, Bound, ComputeForm, PairPipeline, Refused};
use crate::gui::gpu::program_cache::ProgramCache;

/// The bind group of a compute form's dump, in the compute program (moved
/// there from the lab's `dump_binding`) and the pull vertex program alike:
/// one small group a pair, bound at the draw's region.
pub const DUMP_GROUP: u32 = 3;

/// The dump layout of one mesh program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpLayout {
    /// Vertices and primitives a workgroup may emit.
    pub vertices: u32,
    pub primitives: u32,
    /// Output locations, in dump order.
    pub locations: Vec<u32>,
}

impl DumpLayout {
    /// The layout of a mesh module (from its entry's output types; the
    /// lab's `layout_of`).
    pub fn of(mesh: &Module) -> Option<DumpLayout> {
        let entry = mesh.entry_points.iter().find(|e| e.stage == ShaderStage::Mesh)?;
        let info = entry.mesh_info.as_ref()?;
        let TypeInner::Struct { members, .. } = &mesh.types[info.vertex_output_type].inner else { return None };
        let locations = members.iter().filter_map(|m| match m.binding {
            Some(Binding::Location { location, .. }) => Some(location),
            _ => None,
        });
        Some(DumpLayout { vertices: info.max_vertices, primitives: info.max_primitives, locations: locations.collect() })
    }

    /// Words of one vertex record.
    pub fn vertex_words(&self) -> u32 {
        4 + 4 * self.locations.len() as u32
    }

    /// Where the primitive records start.
    fn primitive_base(&self) -> u32 {
        self.vertices * self.vertex_words()
    }

    /// Where the two counts are.
    fn count_base(&self) -> u32 {
        self.primitive_base() + self.primitives * 4
    }

    /// Words a workgroup owns.
    pub fn stride_words(&self) -> u32 {
        self.count_base() + 2
    }
}

/// The pixel program's interpolation and sampling of each input
/// location, which the pull program's outputs must state alike.
pub fn input_qualifiers(pixel: &Module) -> HashMap<u32, (Option<Interpolation>, Option<Sampling>)> {
    let mut out = HashMap::new();
    let Some(entry) = pixel.entry_points.iter().find(|e| e.stage == ShaderStage::Fragment) else { return out };
    let mut bindings: Vec<&Binding> = Vec::new();
    for argument in &entry.function.arguments {
        match (&argument.binding, &pixel.types[argument.ty].inner) {
            (Some(binding), _) => bindings.push(binding),
            (None, TypeInner::Struct { members, .. }) => bindings.extend(members.iter().filter_map(|m| m.binding.as_ref())),
            _ => {}
        }
    }
    for binding in bindings {
        if let Binding::Location { location, interpolation, sampling, .. } = *binding {
            out.insert(location, (interpolation, sampling));
        }
    }
    out
}

/// The pull program's function body under construction: an expression
/// arena and the statements, each non-constant expression emitted as it
/// is added (an interim builder until the lab's naga-only one lands).
struct Body {
    expressions: Arena<Expression>,
    statements: Block,
    float4: Handle<Type>,
    dump: Handle<Expression>,
}

impl Body {
    fn add(&mut self, expression: Expression) -> Handle<Expression> {
        let emitted = !expression.needs_pre_emit();
        let handle = self.expressions.append(expression, Span::UNDEFINED);
        if emitted {
            self.statements.push(Statement::Emit(naga::Range::new_from_bounds(handle, handle)), Span::UNDEFINED);
        }
        handle
    }

    fn uint(&mut self, value: u32) -> Handle<Expression> {
        self.add(Expression::Literal(Literal::U32(value)))
    }

    fn binary(&mut self, op: BinaryOperator, left: Handle<Expression>, right: Handle<Expression>) -> Handle<Expression> {
        self.add(Expression::Binary { op, left, right })
    }

    /// `left op value` for a constant `value`.
    fn with(&mut self, op: BinaryOperator, left: Handle<Expression>, value: u32) -> Handle<Expression> {
        let right = self.uint(value);
        self.binary(op, left, right)
    }

    fn math(&mut self, fun: MathFunction, arg: Handle<Expression>, arg1: Option<Handle<Expression>>) -> Handle<Expression> {
        self.add(Expression::Math { fun, arg, arg1, arg2: None, arg3: None })
    }

    /// The dump's word at `index` plus `offset`.
    fn word(&mut self, index: Handle<Expression>, offset: u32) -> Handle<Expression> {
        let index = if offset == 0 { index } else { self.with(BinaryOperator::Add, index, offset) };
        let pointer = self.add(Expression::Access { base: self.dump, index });
        self.add(Expression::Load { pointer })
    }

    /// Four dump words from `base + at` as the bits of a `vec4<f32>`.
    fn record(&mut self, base: Handle<Expression>, at: u32) -> Handle<Expression> {
        let components = (0..4).map(|k| {
            let word = self.word(base, at + k);
            self.add(Expression::As { expr: word, kind: ScalarKind::Float, convert: None })
        }).collect();
        self.add(Expression::Compose { ty: self.float4, components })
    }

    /// Two dump words from `base + at` as four halves (`unpack2x16float`).
    fn halves(&mut self, base: Handle<Expression>, at: u32) -> Handle<Expression> {
        let components = (0..2).map(|k| {
            let word = self.word(base, at + k);
            self.math(MathFunction::Unpack2x16float, word, None)
        }).collect();
        self.add(Expression::Compose { ty: self.float4, components })
    }
}

/// The pull vertex program for a linked pair, built as naga IR (the lab's
/// `pull_vs_linked` at 8dfe7cf, ported): vertex `3 t + c` is corner `c`
/// of primitive `t % mp` of workgroup `t / mp` of the draw (its dump bound
/// at `DUMP_GROUP`, binding 0); a culled primitive, one at or past the
/// primitive count, or one naming a vertex at or past the vertex count
/// puts all three corners at one point. `plan` (the linker's, one action
/// per dump location) prunes and unpacks exactly as the linked mesh form
/// does, and each output takes the pixel program's qualifiers, so both
/// forms present the same pixel inputs.
pub fn pull_module(layout: &DumpLayout, qualifiers: &HashMap<u32, (Option<Interpolation>, Option<Sampling>)>, plan: &[(u32, Action)]) -> Result<Module, String> {
    let mut module = Module::default();
    let scalar = |scalar: Scalar| Type { name: None, inner: TypeInner::Scalar(scalar) };
    let uint = module.types.insert(scalar(Scalar::U32), Span::UNDEFINED);
    let float4 = module.types.insert(Type { name: None, inner: TypeInner::Vector { size: VectorSize::Quad, scalar: Scalar::F32 } }, Span::UNDEFINED);
    let words = module.types.insert(Type { name: None, inner: TypeInner::Array { base: uint, size: ArraySize::Dynamic, stride: 4 } }, Span::UNDEFINED);
    let dump_global = module.global_variables.append(
        GlobalVariable { name: Some("mesh_dump".into()), space: AddressSpace::Storage { access: StorageAccess::LOAD }, binding: Some(ResourceBinding { group: DUMP_GROUP, binding: 0 }), ty: words, init: None, memory_decorations: Default::default() },
        Span::UNDEFINED,
    );
    let mut expressions = Arena::new();
    let dump = expressions.append(Expression::GlobalVariable(dump_global), Span::UNDEFINED);
    let mut body = Body { expressions, statements: Block::new(), float4, dump };
    let vertex_index = body.add(Expression::FunctionArgument(0));
    let (mv, mp, vs) = (layout.vertices, layout.primitives, layout.vertex_words());
    // Which workgroup, primitive and corner the vertex is.
    let tri = body.with(BinaryOperator::Divide, vertex_index, 3);
    let tri3 = body.with(BinaryOperator::Multiply, tri, 3);
    let corner = body.binary(BinaryOperator::Subtract, vertex_index, tri3);
    let group = body.with(BinaryOperator::Divide, tri, mp);
    let group_mp = body.with(BinaryOperator::Multiply, group, mp);
    let primitive = body.binary(BinaryOperator::Subtract, tri, group_mp);
    let group_base = body.with(BinaryOperator::Multiply, group, layout.stride_words());
    let primitive4 = body.with(BinaryOperator::Multiply, primitive, 4);
    let primitives_base = body.with(BinaryOperator::Add, group_base, layout.primitive_base());
    let primitive_base = body.binary(BinaryOperator::Add, primitives_base, primitive4);
    let corners: Vec<Handle<Expression>> = (0..3).map(|k| body.word(primitive_base, k)).collect();
    // Skipped: culled, past the primitive count, or naming a vertex past the vertex count.
    let written = body.word(group_base, layout.count_base());
    let mv_value = body.uint(mv);
    let vertex_count = body.math(MathFunction::Min, written, Some(mv_value));
    let primitive_count = body.word(group_base, layout.count_base() + 1);
    let cull = body.word(primitive_base, 3);
    let culled = body.with(BinaryOperator::NotEqual, cull, 0);
    let past = body.binary(BinaryOperator::GreaterEqual, primitive, primitive_count);
    let highest12 = body.math(MathFunction::Max, corners[1], Some(corners[2]));
    let highest = body.math(MathFunction::Max, corners[0], Some(highest12));
    let outside = body.binary(BinaryOperator::GreaterEqual, highest, vertex_count);
    let culled_or_past = body.binary(BinaryOperator::LogicalOr, culled, past);
    let skip = body.binary(BinaryOperator::LogicalOr, culled_or_past, outside);
    // The corner's vertex record.
    let is_second = body.with(BinaryOperator::Equal, corner, 1);
    let is_first = body.with(BinaryOperator::Equal, corner, 0);
    let second_or_third = body.add(Expression::Select { condition: is_second, accept: corners[1], reject: corners[2] });
    let vertex = body.add(Expression::Select { condition: is_first, accept: corners[0], reject: second_or_third });
    let last = body.uint(mv.max(1) - 1);
    let clamped = body.math(MathFunction::Min, vertex, Some(last));
    let vertex_offset = body.with(BinaryOperator::Multiply, clamped, vs);
    let vertex_base = body.binary(BinaryOperator::Add, group_base, vertex_offset);
    let position = body.record(vertex_base, 0);
    let one_point = {
        let (zero, one) = (body.add(Expression::Literal(Literal::F32(0.0))), body.add(Expression::Literal(Literal::F32(1.0))));
        body.add(Expression::Compose { ty: float4, components: vec![zero, zero, zero, one] })
    };
    let position = body.add(Expression::Select { condition: skip, accept: one_point, reject: position });
    // The outputs, as the plan says.
    let member = |name: String, binding: Binding, at: u32| StructMember { name: Some(name), ty: float4, binding: Some(binding), offset: 16 * at };
    let location = |location: u32, qualifiers: &HashMap<u32, (Option<Interpolation>, Option<Sampling>)>| {
        let (interpolation, sampling) = qualifiers.get(&location).copied().unwrap_or((Some(Interpolation::Perspective), Some(Sampling::Center)));
        Binding::Location { location, interpolation, sampling, blend_src: None, per_primitive: false }
    };
    let mut members = vec![member("pos".into(), Binding::BuiltIn(BuiltIn::Position { invariant: false }), 0)];
    let mut values = vec![position];
    for (k, &loc) in layout.locations.iter().enumerate() {
        let at = 4 + 4 * k as u32;
        match plan.get(k).map_or(Action::Keep, |a| a.1) {
            Action::Keep => {
                members.push(member(format!("p{loc}"), location(loc, qualifiers), members.len() as u32));
                values.push(body.record(vertex_base, at));
            }
            Action::Prune => {}
            Action::Unpack { lo, hi } => {
                if lo {
                    members.push(member(format!("h{loc}"), location(loc, qualifiers), members.len() as u32));
                    values.push(body.halves(vertex_base, at));
                }
                if hi {
                    members.push(member(format!("h{}", loc + 16), location(loc + 16, qualifiers), members.len() as u32));
                    values.push(body.halves(vertex_base, at + 2));
                }
            }
        }
    }
    let span = 16 * members.len() as u32;
    let out = module.types.insert(Type { name: Some("PullOut".into()), inner: TypeInner::Struct { members, span } }, Span::UNDEFINED);
    let result = body.add(Expression::Compose { ty: out, components: values });
    body.statements.push(Statement::Return { value: Some(result) }, Span::UNDEFINED);
    let function = Function {
        name: Some("main".into()),
        arguments: vec![FunctionArgument { name: Some("vertex_index".into()), ty: uint, binding: Some(Binding::BuiltIn(BuiltIn::VertexIndex)) }],
        result: Some(FunctionResult { ty: out, binding: None }),
        expressions: body.expressions,
        body: body.statements,
        ..Default::default()
    };
    module.entry_points.push(EntryPoint { name: "main".into(), stage: ShaderStage::Vertex, early_depth_test: None, workgroup_size: [0; 3], workgroup_size_overrides: None, function, mesh_info: None, task_payload: None, incoming_ray_payload: None });
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).map_err(|e| format!("pull program: {e:?}"))?;
    Ok(module)
}

/// A pair's compute form, its programs read and checked: the compute
/// program, the pull vertex program and the dump layout.
pub struct Prepared {
    pub compute: Module,
    pull: Module,
    layout: DumpLayout,
}

impl Prepared {
    /// The compute form of the mesh program `mesh` (its record and its
    /// module before linking) for the pixel program `pixel`: the dump
    /// layout read off the mesh program and checked against the lab's
    /// record, the linker's plan for the pull vertex program.
    pub fn new(pack: &Pack, record: &index::Program, mesh: (u64, u32), unlinked: &Module, pixel: &Module) -> Result<Prepared, String> {
        let program = record.compute_program.ok_or("no compute form")?;
        let mut compute = pack.module(mesh.0, program)?;
        super::bindings::shrink_heaps(&mut compute);
        let dump = record.dump_binding.ok_or("no dump binding in the lab's record")?;
        let global = compute.global_variables.iter_mut().find(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == dump.group && b.binding == dump.binding)).ok_or("the compute form has no global at the dump binding")?;
        global.1.binding = Some(naga::ResourceBinding { group: DUMP_GROUP, binding: 0 });
        let layout = DumpLayout::of(unlinked).ok_or("the mesh program's outputs are not a vertex struct")?;
        if record.dump_locations.as_ref().is_some_and(|l| *l != layout.locations) || record.mesh_max.is_some_and(|m| m != [layout.vertices, layout.primitives]) || record.dump_stride_words.is_some_and(|w| w != layout.stride_words()) {
            return Err(format!("the dump layout read off the mesh program ({layout:?}, {} words) is not the lab's record", layout.stride_words()));
        }
        let plan = super::link::plan(&super::link::outputs(unlinked)?, pixel)?;
        let pull = pull_module(&layout, &input_qualifiers(pixel), &plan)?;
        Ok(Prepared { compute, pull, layout })
    }
}

/// The pull program's binding of the dump.
fn pull_dump() -> Bound {
    Bound { stage: Stage::Vertex, slot: Slot { group: DUMP_GROUP, binding: 0, shape: Shape::Buffer { writable: false }, count: None }, feed: Feed::Dump, stride: 0, own_binding: 0, arrives: Arrives::Elsewhere }
}

/// Makes a compute form's pipelines: the compute program with the mesh
/// program's bindings (`bound`'s mesh side), the pull vertex program with
/// the pixel program (its side and the dump). `made` carries what the
/// pair's making found so far.
pub fn make(device: &wgpu::Device, programs: &ProgramCache, prepared: Prepared, bound: Vec<Bound>, pixel: Module, outputs: &[u32], made: (super::prune::Budget, pipeline::Timing, Vec<String>)) -> Result<PairPipeline, Refused> {
    let (budget, mut timing, descriptor_reads) = made;
    let (mesh_side, pixel_side): (Vec<Bound>, Vec<Bound>) = bound.into_iter().partition(|b| b.stage == Stage::Mesh);
    if !mesh_side.iter().any(|b| b.feed == Feed::Dump) {
        return Err(Refused::new(Reason::BindingUnresolved, "the compute form's dump binding is not where the lab's record puts it".into()));
    }
    let render_side: Vec<Bound> = std::iter::once(pull_dump()).chain(pixel_side).collect();
    let compute_layouts = pipeline::layouts(device, &mesh_side, wgpu::ShaderStages::COMPUTE);
    let render_layouts = pipeline::layouts(device, &render_side, wgpu::ShaderStages::COMPUTE);
    let started = Instant::now();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = |label: &'static str, module: Module| device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)) });
    let (compute_module, pull_module, pixel_module) = (module("title compute form", prepared.compute), module("title pull", prepared.pull), module("title pixel", pixel));
    if let Some(error) = super::device::block_on(scope.pop()) {
        return Err(Refused::error(format!("module: {error}")));
    }
    timing.modules = started.elapsed();
    let started = Instant::now();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline_layout = |layouts: &[wgpu::BindGroupLayout]| {
        let refs: Vec<Option<&wgpu::BindGroupLayout>> = layouts.iter().map(Some).collect();
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("title pair"), bind_group_layouts: &refs, immediate_size: 0 })
    };
    let compute = programs.compute(device, &wgpu::ComputePipelineDescriptor { label: Some("title compute form"), layout: Some(&pipeline_layout(&compute_layouts)), module: &compute_module, entry_point: None, compilation_options: Default::default(), cache: programs.cache() });
    let targets = pipeline::gbuffer_targets(outputs);
    let render = programs.render(device, &wgpu::RenderPipelineDescriptor {
        label: Some("title pull"),
        layout: Some(&pipeline_layout(&render_layouts)),
        vertex: wgpu::VertexState { module: &pull_module, entry_point: Some("main"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        depth_stencil: Some(pipeline::depth_state()),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState { module: &pixel_module, entry_point: Some("main"), compilation_options: Default::default(), targets: &targets }),
        multiview_mask: None,
        cache: programs.cache(),
    });
    if let Some(error) = super::device::block_on(scope.pop()) {
        return Err(Refused::error(format!("pipeline: {error}")));
    }
    timing.pipeline = started.elapsed();
    let form = ComputeForm { pipeline: compute, bound: mesh_side, layouts: compute_layouts, stride_bytes: 4 * u64::from(prepared.layout.stride_words()), primitives: prepared.layout.primitives };
    Ok(PairPipeline { pipeline: render, budget, layouts: render_layouts, bound: render_side, timing, descriptor_reads, compute: Some(form) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_matches_the_labs_accounting() {
        // MS_VS_Transform_4dbafe93's shape: 128 vertices and primitives,
        // 13 locations.
        let layout = DumpLayout { vertices: 128, primitives: 128, locations: (0..13).collect() };
        assert_eq!(layout.vertex_words(), 56);
        assert_eq!(layout.stride_words(), 128 * 56 + 128 * 4 + 2);
    }

    #[test]
    fn the_pull_program_unpacks_and_prunes_as_planned() {
        let layout = DumpLayout { vertices: 64, primitives: 32, locations: vec![0, 1, 2] };
        let plan = [(0, Action::Keep), (1, Action::Prune), (2, Action::Unpack { lo: true, hi: true })];
        let qualifiers = HashMap::from([(0, (Some(Interpolation::Flat), None))]);
        let module = pull_module(&layout, &qualifiers, &plan).unwrap();
        let entry = &module.entry_points[0];
        let TypeInner::Struct { members, .. } = &module.types[entry.function.result.as_ref().unwrap().ty].inner else { panic!("no struct") };
        let locations: Vec<(u32, bool)> = members
            .iter()
            .filter_map(|m| match m.binding {
                Some(Binding::Location { location, interpolation, .. }) => Some((location, interpolation == Some(Interpolation::Flat))),
                _ => None,
            })
            .collect();
        assert_eq!(locations, [(0, true), (2, false), (18, false)]);
    }
}

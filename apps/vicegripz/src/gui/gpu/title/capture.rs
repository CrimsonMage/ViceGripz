//! A diagnostic: a mesh program changed in its IR so that each vertex
//! position and each output at a location it writes is also written to a
//! buffer of its own (group 1, [`CAPTURE_BINDING`]), a row per output of
//! each vertex ([`row_of`]), to set what a translated mesh program puts
//! out beside what ViceGripz decodes from the same vertex block
//! (`title-render --capture`).

use naga::{AddressSpace, BinaryOperator, Binding, BuiltIn, Expression, Handle, Literal, Module, Span, Statement, TypeInner};

/// The binding (group 1) of the captured positions.
pub const CAPTURE_BINDING: u32 = 7;
/// Rows of the capture a workgroup (a meshlet) has: more than a meshlet's
/// vertices.
pub const VERTICES_PER_GROUP: u32 = 256;
/// Workgroups the capture has room for.
pub const CAPTURE_GROUPS: u32 = 256;
/// Rows a vertex has: its position, then its outputs at locations 0 up
/// to `SLOTS_PER_VERTEX - 2` (higher ones are not copied).
pub const SLOTS_PER_VERTEX: u32 = 48;
/// Bytes of the capture: a `vec4<f32>` a row (an integer output's words
/// as they are, its bits read as floats; a shorter one padded with 0).
pub const CAPTURE_BYTES: u64 = (VERTICES_PER_GROUP * CAPTURE_GROUPS * SLOTS_PER_VERTEX * 16) as u64;

/// The capture's row of `slot` (0 the position, 1 + L location L) of
/// vertex `vertex` of workgroup `group`.
pub fn row_of(group: u32, vertex: u32, slot: u32) -> usize {
    ((group * VERTICES_PER_GROUP + vertex) * SLOTS_PER_VERTEX + slot) as usize
}

/// Where the program writes its vertices, and what the copies need.
struct Site {
    output: Handle<naga::GlobalVariable>,
    vertices: u32,
    /// Per member of the vertex output: its capture slot and type, for
    /// the position and the outputs at locations that fit.
    slots: Vec<Option<(u32, Handle<naga::Type>)>>,
    position: u32,
    /// `vec4<f32>`, the capture's row.
    row_type: Handle<naga::Type>,
    capture: Handle<naga::GlobalVariable>,
    workgroup: u32,
}

/// Adds the capture to `module`'s mesh entry point; the number of
/// position stores copied (stores of the outputs at locations are copied
/// too, not counted).
pub fn instrument(module: &mut Module) -> Result<usize, String> {
    let entry_index = module.entry_points.iter().position(|e| e.mesh_info.is_some()).ok_or("not a mesh program")?;
    let info = module.entry_points[entry_index].mesh_info.as_ref().ok_or("not a mesh program")?;
    let (vertex, output) = (info.vertex_output_type, info.output_variable);
    let TypeInner::Struct { members, .. } = &module.types[vertex].inner else { return Err("the vertex output is not a struct".into()) };
    let position = members.iter().position(|m| matches!(m.binding, Some(Binding::BuiltIn(BuiltIn::Position { .. })))).ok_or("no position output")?;
    let vector = members[position].ty;
    let slots = members
        .iter()
        .map(|m| match m.binding {
            Some(Binding::BuiltIn(BuiltIn::Position { .. })) => Some((0, m.ty)),
            Some(Binding::Location { location, .. }) if location + 1 < SLOTS_PER_VERTEX => Some((location + 1, m.ty)),
            _ => None,
        })
        .collect();
    let vertices = super::interface::vertices_member(&module.types, &module.global_variables[output].ty, vertex)?;
    let workgroup = module.entry_points[entry_index].function.arguments.iter().position(|a| a.binding == Some(Binding::BuiltIn(BuiltIn::WorkGroupId))).ok_or("no workgroup id argument")?;
    let array = module.types.insert(naga::Type { name: None, inner: TypeInner::Array { base: vector, size: naga::ArraySize::Dynamic, stride: 16 } }, Span::UNDEFINED);
    let capture = module.global_variables.append(
        naga::GlobalVariable {
            name: Some("captured_outputs".into()),
            space: AddressSpace::Storage { access: naga::StorageAccess::LOAD | naga::StorageAccess::STORE },
            binding: Some(naga::ResourceBinding { group: 1, binding: CAPTURE_BINDING }),
            ty: array,
            init: None,
            memory_decorations: Default::default(),
        },
        Span::UNDEFINED,
    );
    let site = Site { output, vertices, slots, position: position as u32, row_type: vector, capture, workgroup: workgroup as u32 };
    let function = &mut module.entry_points[entry_index].function;
    let body = std::mem::take(&mut function.body);
    let mut count = 0;
    function.body = rewrite(&ModuleTypes(&module.types), &mut function.expressions, body, &site, &mut count);
    Ok(count)
}

impl Site {
    /// The vertex number of a store's pointer `output.vertices[i].member`
    /// (or one component of it, `.member[c]`), the member and the
    /// component, for a member the capture copies.
    fn vertex_index(&self, expressions: &mut naga::Arena<Expression>, pointer: Handle<Expression>) -> Option<(Handle<Expression>, u32, Option<u32>)> {
        if let Some((vertex, member)) = self.member_store(expressions, pointer) {
            return Some((vertex, member, None));
        }
        let Expression::AccessIndex { base, index: component } = expressions[pointer] else { return None };
        let (vertex, member) = self.member_store(expressions, base)?;
        Some((vertex, member, Some(component)))
    }

    /// The vertex number and member of a pointer `output.vertices[i].member`.
    fn member_store(&self, expressions: &mut naga::Arena<Expression>, pointer: Handle<Expression>) -> Option<(Handle<Expression>, u32)> {
        let Expression::AccessIndex { base: element, index } = expressions[pointer] else { return None };
        self.slots.get(index as usize).copied().flatten()?;
        let (array, vertex) = match expressions[element] {
            Expression::Access { base, index } => (base, VertexIndex::Expression(index)),
            Expression::AccessIndex { base, index } => (base, VertexIndex::Constant(index)),
            _ => return None,
        };
        let Expression::AccessIndex { base: global, index: member } = expressions[array] else { return None };
        if member != self.vertices || !matches!(expressions[global], Expression::GlobalVariable(g) if g == self.output) {
            return None;
        }
        let vertex = match vertex {
            VertexIndex::Expression(e) => e,
            VertexIndex::Constant(k) => expressions.append(Expression::Literal(Literal::U32(k)), Span::UNDEFINED),
        };
        Some((vertex, index))
    }
}

/// A vertex's number in a store: an expression or a constant.
enum VertexIndex {
    Expression(Handle<Expression>),
    Constant(u32),
}

/// `block` with a copy into the capture after each position store.
fn rewrite(module: &ModuleTypes, expressions: &mut naga::Arena<Expression>, block: naga::Block, site: &Site, count: &mut usize) -> naga::Block {
    let mut out = naga::Block::new();
    for (statement, span) in block.span_into_iter() {
        match statement {
            Statement::Store { pointer, value } => {
                out.push(Statement::Store { pointer, value }, span);
                if let Some((vertex, member, component)) = site.vertex_index(expressions, pointer) {
                    *count += usize::from(member == site.position && component.is_none());
                    for (s, sp) in copy(module, expressions, site, (vertex, member, component), value, span) {
                        out.push(s, sp);
                    }
                }
            }
            Statement::Block(b) => out.push(Statement::Block(rewrite(module, expressions, b, site, count)), span),
            Statement::If { condition, accept, reject } => out.push(Statement::If { condition, accept: rewrite(module, expressions, accept, site, count), reject: rewrite(module, expressions, reject, site, count) }, span),
            Statement::Loop { body, continuing, break_if } => out.push(Statement::Loop { body: rewrite(module, expressions, body, site, count), continuing: rewrite(module, expressions, continuing, site, count), break_if }, span),
            Statement::Switch { selector, cases } => out.push(Statement::Switch { selector, cases: cases.into_iter().map(|c| naga::SwitchCase { body: rewrite(module, expressions, c.body, site, count), ..c }).collect() }, span),
            other => out.push(other, span),
        }
    }
    out
}

/// The module's types, read while a function's expressions change.
struct ModuleTypes<'a>(&'a naga::UniqueArena<naga::Type>);

/// The statements that store `value` (of vertex output `member`, or of
/// its `component`) at the capture's row for `vertex` of this workgroup,
/// as a `vec4<f32>` (or that component of it).
fn copy(types: &ModuleTypes, expressions: &mut naga::Arena<Expression>, site: &Site, (vertex, member, component): (Handle<Expression>, u32, Option<u32>), value: Handle<Expression>, span: Span) -> Vec<(Statement, Span)> {
    let Some((slot, ty)) = site.slots[member as usize] else { return Vec::new() };
    let Some((size, scalar)) = shape(&types.0[ty].inner) else { return Vec::new() };
    // Arguments, globals and literals are never emitted.
    let workgroup = expressions.append(Expression::FunctionArgument(site.workgroup), span);
    let capture = expressions.append(Expression::GlobalVariable(site.capture), span);
    let rows = expressions.append(Expression::Literal(Literal::U32(VERTICES_PER_GROUP)), span);
    let slots = expressions.append(Expression::Literal(Literal::U32(SLOTS_PER_VERTEX)), span);
    let slot = expressions.append(Expression::Literal(Literal::U32(slot)), span);
    let zero = expressions.append(Expression::Literal(Literal::F32(0.0)), span);
    let first = expressions.len();
    let group = expressions.append(Expression::AccessIndex { base: workgroup, index: 0 }, span);
    let base = expressions.append(Expression::Binary { op: BinaryOperator::Multiply, left: group, right: rows }, span);
    let row = expressions.append(Expression::Binary { op: BinaryOperator::Add, left: base, right: vertex }, span);
    let scaled = expressions.append(Expression::Binary { op: BinaryOperator::Multiply, left: row, right: slots }, span);
    let row = expressions.append(Expression::Binary { op: BinaryOperator::Add, left: scaled, right: slot }, span);
    let pointer = expressions.append(Expression::Access { base: capture, index: row }, span);
    let (pointer, value) = match component {
        Some(component) => (expressions.append(Expression::AccessIndex { base: pointer, index: component }, span), as_float(expressions, value, scalar, span)),
        None => (pointer, as_row(expressions, site.row_type, (value, size, scalar), zero, span)),
    };
    vec![(Statement::Emit(expressions.range_from(first)), span), (Statement::Store { pointer, value }, span)]
}

/// The components and scalar of an output's type (`None` for one the
/// capture cannot copy).
fn shape(inner: &TypeInner) -> Option<(u32, naga::Scalar)> {
    let (size, scalar) = match *inner {
        TypeInner::Scalar(scalar) => (1, scalar),
        TypeInner::Vector { size, scalar } => (size as u32, scalar),
        _ => return None,
    };
    matches!(scalar.kind, naga::ScalarKind::Float | naga::ScalarKind::Uint | naga::ScalarKind::Sint).then_some((size, scalar))
}

/// `value` (a scalar or vector of `scalar`) as 32-bit floats: floats
/// widened, integers' bits as they are.
fn as_float(expressions: &mut naga::Arena<Expression>, value: Handle<Expression>, scalar: naga::Scalar, span: Span) -> Handle<Expression> {
    match (scalar.kind, scalar.width) {
        (naga::ScalarKind::Float, 4) => value,
        (naga::ScalarKind::Float, _) => expressions.append(Expression::As { expr: value, kind: naga::ScalarKind::Float, convert: Some(4) }, span),
        _ => expressions.append(Expression::As { expr: value, kind: naga::ScalarKind::Float, convert: None }, span),
    }
}

/// `value` as a `vec4<f32>`: floats widened to 32 bits, integers' bits
/// as they are, missing components 0.
fn as_row(expressions: &mut naga::Arena<Expression>, row_type: Handle<naga::Type>, (value, size, scalar): (Handle<Expression>, u32, naga::Scalar), zero: Handle<Expression>, span: Span) -> Handle<Expression> {
    let floats = as_float(expressions, value, scalar, span);
    if size == 4 {
        return floats;
    }
    let mut components: Vec<Handle<Expression>> = if size == 1 { vec![floats] } else { (0..size).map(|k| expressions.append(Expression::AccessIndex { base: floats, index: k }, span)).collect() };
    components.resize(4, zero);
    expressions.append(Expression::Compose { ty: row_type, components }, span)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESH: &str = r#"
enable wgpu_mesh_shader;
struct MsVertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) p0: vec4<f32>,
    @location(1) @interpolate(flat) p1: u32,
    @location(2) p2: vec2<f32>,
}
struct MsPrimitive {
    @builtin(triangle_indices) indices: vec3<u32>,
}
struct MsOutput {
    @builtin(vertices) vertices: array<MsVertex, 3>,
    @builtin(primitives) primitives: array<MsPrimitive, 1>,
    @builtin(vertex_count) vertex_count: u32,
    @builtin(primitive_count) primitive_count: u32,
}
var<workgroup> mesh_output: MsOutput;
@mesh(mesh_output) @workgroup_size(3, 1, 1)
fn main(@builtin(workgroup_id) group_id: vec3<u32>, @builtin(local_invocation_index) local_index: u32) {
    mesh_output.vertex_count = 3u;
    mesh_output.primitive_count = 1u;
    mesh_output.vertices[local_index].pos = vec4<f32>(f32(group_id.x), 0.0, 0.0, 1.0);
    mesh_output.vertices[local_index].p0 = vec4<f32>(1.0);
    mesh_output.vertices[local_index].p1 = 7u;
    mesh_output.vertices[local_index].p2 = vec2<f32>(0.5, 0.25);
    mesh_output.vertices[local_index].p2.y = 0.75;
    if (local_index == 0u) {
        mesh_output.primitives[0].indices = vec3<u32>(0u, 1u, 2u);
        mesh_output.vertices[0].pos = vec4<f32>(1.0);
    }
}
"#;

    #[test]
    fn rows_are_per_vertex_and_slot() {
        assert_eq!(row_of(0, 0, 0), 0);
        assert_eq!(row_of(0, 1, 2), SLOTS_PER_VERTEX as usize + 2);
        assert_eq!(row_of(1, 0, 0), (VERTICES_PER_GROUP * SLOTS_PER_VERTEX) as usize);
    }

    #[test]
    fn each_position_and_output_store_is_copied_and_the_program_stays_valid() {
        let mut mesh = naga::front::wgsl::parse_str(MESH).unwrap();
        let stores = |m: &Module| format!("{:?}", m.entry_points[0].function.body).matches("Store {").count();
        let before = stores(&mesh);
        assert_eq!(instrument(&mut mesh).unwrap(), 2);
        // Two positions, one each of the three outputs at locations, and
        // one component store.
        assert_eq!(stores(&mesh), before + 6);
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&mesh).unwrap();
        assert!(mesh.global_variables.iter().any(|(_, g)| g.binding == Some(naga::ResourceBinding { group: 1, binding: CAPTURE_BINDING })));
    }
}

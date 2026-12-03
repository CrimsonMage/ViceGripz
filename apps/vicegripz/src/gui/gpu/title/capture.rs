//! A diagnostic: a mesh program changed in its IR so that each vertex
//! position it writes is also written to a buffer of its own (group 1,
//! [`CAPTURE_BINDING`]) at `workgroup * VERTICES_PER_GROUP + vertex`,
//! to set what a translated mesh program puts out beside what ViceGripz
//! decodes from the same vertex block (`title-render --capture`).

use naga::{AddressSpace, BinaryOperator, Binding, BuiltIn, Expression, Handle, Literal, Module, Span, Statement, TypeInner};

/// The binding (group 1) of the captured positions.
pub const CAPTURE_BINDING: u32 = 7;
/// Rows of the capture a workgroup (a meshlet) has: more than a meshlet's
/// vertices.
pub const VERTICES_PER_GROUP: u32 = 256;
/// Workgroups the capture has room for.
pub const CAPTURE_GROUPS: u32 = 4096;
/// Bytes of the capture: a `vec4<f32>` a row.
pub const CAPTURE_BYTES: u64 = (VERTICES_PER_GROUP * CAPTURE_GROUPS * 16) as u64;

/// Where the program writes positions, and what the copies need.
struct Site {
    output: Handle<naga::GlobalVariable>,
    vertices: u32,
    position: u32,
    capture: Handle<naga::GlobalVariable>,
    workgroup: u32,
}

/// Adds the capture to `module`'s mesh entry point; the number of
/// position stores copied.
pub fn instrument(module: &mut Module) -> Result<usize, String> {
    let entry_index = module.entry_points.iter().position(|e| e.mesh_info.is_some()).ok_or("not a mesh program")?;
    let info = module.entry_points[entry_index].mesh_info.as_ref().ok_or("not a mesh program")?;
    let (vertex, output) = (info.vertex_output_type, info.output_variable);
    let TypeInner::Struct { members, .. } = &module.types[vertex].inner else { return Err("the vertex output is not a struct".into()) };
    let position = members.iter().position(|m| matches!(m.binding, Some(Binding::BuiltIn(BuiltIn::Position { .. })))).ok_or("no position output")?;
    let vector = members[position].ty;
    let vertices = super::interface::vertices_member(&module.types, &module.global_variables[output].ty, vertex)?;
    let workgroup = module.entry_points[entry_index].function.arguments.iter().position(|a| a.binding == Some(Binding::BuiltIn(BuiltIn::WorkGroupId))).ok_or("no workgroup id argument")?;
    let array = module.types.insert(naga::Type { name: None, inner: TypeInner::Array { base: vector, size: naga::ArraySize::Dynamic, stride: 16 } }, Span::UNDEFINED);
    let capture = module.global_variables.append(
        naga::GlobalVariable {
            name: Some("captured_positions".into()),
            space: AddressSpace::Storage { access: naga::StorageAccess::LOAD | naga::StorageAccess::STORE },
            binding: Some(naga::ResourceBinding { group: 1, binding: CAPTURE_BINDING }),
            ty: array,
            init: None,
            memory_decorations: Default::default(),
        },
        Span::UNDEFINED,
    );
    let site = Site { output, vertices, position: position as u32, capture, workgroup: workgroup as u32 };
    let function = &mut module.entry_points[entry_index].function;
    let body = std::mem::take(&mut function.body);
    let mut count = 0;
    function.body = rewrite(&mut function.expressions, body, &site, &mut count);
    Ok(count)
}

impl Site {
    /// The vertex number of a store's pointer `output.vertices[i].position`.
    fn vertex_index(&self, expressions: &mut naga::Arena<Expression>, pointer: Handle<Expression>) -> Option<Handle<Expression>> {
        let Expression::AccessIndex { base: element, index } = expressions[pointer] else { return None };
        if index != self.position {
            return None;
        }
        let (array, vertex) = match expressions[element] {
            Expression::Access { base, index } => (base, VertexIndex::Expression(index)),
            Expression::AccessIndex { base, index } => (base, VertexIndex::Constant(index)),
            _ => return None,
        };
        let Expression::AccessIndex { base: global, index: member } = expressions[array] else { return None };
        if member != self.vertices || !matches!(expressions[global], Expression::GlobalVariable(g) if g == self.output) {
            return None;
        }
        Some(match vertex {
            VertexIndex::Expression(e) => e,
            VertexIndex::Constant(k) => expressions.append(Expression::Literal(Literal::U32(k)), Span::UNDEFINED),
        })
    }
}

/// A vertex's number in a store: an expression or a constant.
enum VertexIndex {
    Expression(Handle<Expression>),
    Constant(u32),
}

/// `block` with a copy into the capture after each position store.
fn rewrite(expressions: &mut naga::Arena<Expression>, block: naga::Block, site: &Site, count: &mut usize) -> naga::Block {
    let mut out = naga::Block::new();
    for (statement, span) in block.span_into_iter() {
        match statement {
            Statement::Store { pointer, value } => {
                out.push(Statement::Store { pointer, value }, span);
                if let Some(vertex) = site.vertex_index(expressions, pointer) {
                    *count += 1;
                    for (s, sp) in copy(expressions, site, vertex, value, span) {
                        out.push(s, sp);
                    }
                }
            }
            Statement::Block(b) => out.push(Statement::Block(rewrite(expressions, b, site, count)), span),
            Statement::If { condition, accept, reject } => out.push(Statement::If { condition, accept: rewrite(expressions, accept, site, count), reject: rewrite(expressions, reject, site, count) }, span),
            Statement::Loop { body, continuing, break_if } => out.push(Statement::Loop { body: rewrite(expressions, body, site, count), continuing: rewrite(expressions, continuing, site, count), break_if }, span),
            Statement::Switch { selector, cases } => out.push(Statement::Switch { selector, cases: cases.into_iter().map(|c| naga::SwitchCase { body: rewrite(expressions, c.body, site, count), ..c }).collect() }, span),
            other => out.push(other, span),
        }
    }
    out
}

/// The statements that store `value` at the capture's row for `vertex`
/// of this workgroup.
fn copy(expressions: &mut naga::Arena<Expression>, site: &Site, vertex: Handle<Expression>, value: Handle<Expression>, span: Span) -> Vec<(Statement, Span)> {
    // Arguments, globals and literals are never emitted.
    let workgroup = expressions.append(Expression::FunctionArgument(site.workgroup), span);
    let capture = expressions.append(Expression::GlobalVariable(site.capture), span);
    let rows = expressions.append(Expression::Literal(Literal::U32(VERTICES_PER_GROUP)), span);
    let first = expressions.len();
    let group = expressions.append(Expression::AccessIndex { base: workgroup, index: 0 }, span);
    let base = expressions.append(Expression::Binary { op: BinaryOperator::Multiply, left: group, right: rows }, span);
    let row = expressions.append(Expression::Binary { op: BinaryOperator::Add, left: base, right: vertex }, span);
    let pointer = expressions.append(Expression::Access { base: capture, index: row }, span);
    vec![(Statement::Emit(expressions.range_from(first)), span), (Statement::Store { pointer, value }, span)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESH: &str = r#"
enable wgpu_mesh_shader;
struct MsVertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) p0: vec4<f32>,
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
    if (local_index == 0u) {
        mesh_output.primitives[0].indices = vec3<u32>(0u, 1u, 2u);
        mesh_output.vertices[0].pos = vec4<f32>(1.0);
    }
}
"#;

    #[test]
    fn each_position_store_is_copied_and_the_program_stays_valid() {
        let mut mesh = naga::front::wgsl::parse_str(MESH).unwrap();
        assert_eq!(instrument(&mut mesh).unwrap(), 2);
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&mesh).unwrap();
        assert!(mesh.global_variables.iter().any(|(_, g)| g.binding == Some(naga::ResourceBinding { group: 1, binding: CAPTURE_BINDING })));
    }
}

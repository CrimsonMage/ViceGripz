//! A translated mesh program's vertex outputs that its pixel program
//! never reads, taken out in the IR.
//!
//! The lab's mesh programs write every interpolant the console's vertex
//! export had; the half-float split (`interface.rs`) adds one more for
//! each packed one. The mesh output's memory has a limit (Vulkan's
//! `maxMeshOutputMemorySize`, 32 KiB on NVIDIA: the vertex outputs'
//! bytes for 128 vertices and the primitives'), and a program over it
//! is drawn wrong: measured with `title-render --capture` on
//! `MS_VS_Transform_4dbafe93` (16 vec4 outputs a vertex after the split),
//! whole workgroups put out the vertices of the meshlet 36 further on (the
//! GPU's 36 multiprocessors), differently from run to run. An output no
//! pixel program reads changes nothing drawn, so it goes: its member, the
//! stores to it, and the expressions that name it.

use std::collections::HashSet;

use naga::{Binding, Expression, Handle, Literal, Module, Statement, TypeInner};

/// What the pruning did, for the run's report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pruned {
    /// Locations taken out.
    pub locations: Vec<u32>,
    /// The vertex outputs' bytes for 128 vertices, after.
    pub vertex_bytes: u32,
}

/// Takes out of `mesh` the vertex outputs at locations `pixel_inputs`
/// does not hold (built-ins stay).
pub fn drop_unread(mesh: &mut Module, pixel_inputs: &[u32]) -> Result<Pruned, String> {
    let info = mesh.entry_points.iter().find_map(|e| e.mesh_info.as_ref()).ok_or("not a mesh program")?;
    let (vertex, output) = (info.vertex_output_type, info.output_variable);
    let TypeInner::Struct { members, .. } = mesh.types[vertex].inner.clone() else { return Err("the vertex output is not a struct".into()) };
    let unread = |m: &naga::StructMember| matches!(m.binding, Some(Binding::Location { location, .. }) if !pixel_inputs.contains(&location));
    let dropped: HashSet<u32> = members.iter().enumerate().filter(|(_, m)| unread(m)).map(|(k, _)| k as u32).collect();
    let mut pruned = Pruned { locations: members.iter().filter(|m| unread(m)).filter_map(|m| m.binding.as_ref().map(location_of)).collect(), vertex_bytes: 0 };
    if dropped.is_empty() {
        pruned.vertex_bytes = vertex_bytes(mesh, vertex);
        return Ok(pruned);
    }
    // The new member numbers of those kept.
    let renumbered: Vec<Option<u32>> = {
        let mut next = 0;
        (0..members.len() as u32)
            .map(|k| {
                (!dropped.contains(&k)).then(|| {
                    next += 1;
                    next - 1
                })
            })
            .collect()
    };
    let vertices = super::interface::vertices_member(&mesh.types, &mesh.global_variables[output].ty, vertex)?;
    let entry = mesh.entry_points.iter_mut().find(|e| e.mesh_info.is_some()).ok_or("no mesh entry point")?;
    let function = &mut entry.function;
    let gone = renumber(&mut function.expressions, output, vertices, &renumbered)?;
    let body = std::mem::take(&mut function.body);
    function.body = without(body, &gone);
    let kept: Vec<naga::StructMember> = members.into_iter().enumerate().filter(|(k, _)| !dropped.contains(&(*k as u32))).map(|(_, m)| m).collect();
    restruct(mesh, vertex, kept)?;
    super::interface::relayout(mesh, vertex, output)?;
    pruned.vertex_bytes = vertex_bytes(mesh, vertex);
    Ok(pruned)
}

/// What a mesh program asks of the GPU's per-workgroup budgets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Budget {
    /// Bytes of its workgroup variables other than the mesh output.
    pub workgroup_bytes: u32,
    /// Bytes of its mesh output variable as naga lays it out: naga keeps
    /// a mesh program's outputs in workgroup memory and copies them out at
    /// the end, so they count against the workgroup memory too (6SW).
    pub staged_output_bytes: u32,
    /// Scalar components of one vertex's outputs (built-ins included).
    pub vertex_components: u32,
    /// Bytes of its outputs for its vertices and primitives, each count
    /// rounded up to 32 (the granularity NVIDIA states).
    pub output_bytes: u32,
}

/// The budget `mesh` asks for.
pub fn budget(mesh: &Module) -> Result<Budget, String> {
    let info = mesh.entry_points.iter().find_map(|e| e.mesh_info.as_ref()).ok_or("not a mesh program")?;
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(mesh.to_ctx()).map_err(|e| e.to_string())?;
    let workgroup_bytes = mesh.global_variables.iter().filter(|(h, g)| g.space == naga::AddressSpace::WorkGroup && *h != info.output_variable).map(|(_, g)| layouter[g.ty].size).sum();
    let staged_output_bytes = layouter[mesh.global_variables[info.output_variable].ty].size;
    let components = |ty: Handle<naga::Type>| match &mesh.types[ty].inner {
        TypeInner::Struct { members, .. } => members.iter().map(|m| match mesh.types[m.ty].inner {
            TypeInner::Vector { size, .. } => size as u32,
            _ => 1,
        }).sum(),
        _ => 0,
    };
    let round = |n: u32| n.div_ceil(32) * 32;
    let vertex_components = components(info.vertex_output_type);
    let output_bytes = 4 * (vertex_components * round(info.max_vertices) + components(info.primitive_output_type) * round(info.max_primitives));
    Ok(Budget { workgroup_bytes, staged_output_bytes, vertex_components, output_bytes })
}

fn location_of(binding: &Binding) -> u32 {
    match binding {
        Binding::Location { location, .. } => *location,
        Binding::BuiltIn(_) => u32::MAX,
    }
}

/// The vertex struct's bytes for 128 vertices.
fn vertex_bytes(mesh: &Module, vertex: Handle<naga::Type>) -> u32 {
    match &mesh.types[vertex].inner {
        TypeInner::Struct { span, .. } => span * 128,
        _ => 0,
    }
}

/// The member a vertex-output access names: `output.vertices[i].<m>`.
fn member_of(expressions: &naga::Arena<Expression>, expression: Handle<Expression>, output: Handle<naga::GlobalVariable>, vertices: u32) -> Option<u32> {
    let Expression::AccessIndex { base: element, index } = expressions[expression] else { return None };
    let (Expression::Access { base: array, .. } | Expression::AccessIndex { base: array, .. }) = expressions[element] else { return None };
    let Expression::AccessIndex { base: global, index: member } = expressions[array] else { return None };
    (member == vertices && matches!(expressions[global], Expression::GlobalVariable(g) if g == output)).then_some(index)
}

/// Gives each access to a kept member its new number and turns each
/// access to a dropped one into a literal (no longer emitted or stored
/// through); the latter returned. Fails where a dropped output is read.
fn renumber(expressions: &mut naga::Arena<Expression>, output: Handle<naga::GlobalVariable>, vertices: u32, renumbered: &[Option<u32>]) -> Result<HashSet<Handle<Expression>>, String> {
    let accesses: Vec<(Handle<Expression>, u32)> = expressions.iter().filter_map(|(h, _)| member_of(expressions, h, output, vertices).map(|m| (h, m))).collect();
    let gone: HashSet<Handle<Expression>> = accesses.iter().filter(|(_, m)| renumbered.get(*m as usize).copied().flatten().is_none()).map(|(h, _)| *h).collect();
    if expressions.iter().any(|(_, e)| matches!(e, Expression::Load { pointer } if gone.contains(pointer))) {
        return Err("a dropped output is read back".into());
    }
    for (handle, member) in accesses {
        match renumbered.get(member as usize).copied().flatten() {
            Some(new) => {
                if let Expression::AccessIndex { index, .. } = &mut expressions[handle] {
                    *index = new;
                }
            }
            None => expressions[handle] = Expression::Literal(Literal::F32(0.0)),
        }
    }
    Ok(gone)
}

/// `block` without the stores through `gone`, and with `gone` left out of
/// its emitted ranges.
fn without(block: naga::Block, gone: &HashSet<Handle<Expression>>) -> naga::Block {
    let mut out = naga::Block::new();
    for (statement, span) in block.span_into_iter() {
        match statement {
            Statement::Store { pointer, .. } if gone.contains(&pointer) => {}
            Statement::Emit(range) => {
                // A range split around the handles taken out.
                let mut start: Option<Handle<Expression>> = None;
                let mut last: Option<Handle<Expression>> = None;
                for handle in range.clone() {
                    if gone.contains(&handle) {
                        if let (Some(s), Some(l)) = (start.take(), last) {
                            out.push(Statement::Emit(naga::Range::new_from_bounds(s, l)), span);
                        }
                    } else {
                        start.get_or_insert(handle);
                        last = Some(handle);
                    }
                }
                if let (Some(s), Some(l)) = (start, last) {
                    out.push(Statement::Emit(naga::Range::new_from_bounds(s, l)), span);
                }
            }
            Statement::Block(b) => out.push(Statement::Block(without(b, gone)), span),
            Statement::If { condition, accept, reject } => out.push(Statement::If { condition, accept: without(accept, gone), reject: without(reject, gone) }, span),
            Statement::Loop { body, continuing, break_if } => out.push(Statement::Loop { body: without(body, gone), continuing: without(continuing, gone), break_if }, span),
            Statement::Switch { selector, cases } => out.push(Statement::Switch { selector, cases: cases.into_iter().map(|c| naga::SwitchCase { body: without(c.body, gone), ..c }).collect() }, span),
            other => out.push(other, span),
        }
    }
    out
}

/// Puts the vertex struct's kept members in place, laid out again.
fn restruct(mesh: &mut Module, vertex: Handle<naga::Type>, kept: Vec<naga::StructMember>) -> Result<(), String> {
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(mesh.to_ctx()).map_err(|e| e.to_string())?;
    let mut members = kept;
    let mut end = 0u32;
    let mut largest = naga::proc::Alignment::ONE;
    for member in &mut members {
        let layout = &layouter[member.ty];
        member.offset = layout.alignment.round_up(end);
        end = member.offset + layout.size;
        if layout.alignment.round_up(1) > largest.round_up(1) {
            largest = layout.alignment;
        }
    }
    let name = mesh.types[vertex].name.clone();
    let new = naga::Type { name, inner: TypeInner::Struct { members, span: largest.round_up(end) } };
    if mesh.types[vertex] != new {
        mesh.types.replace(vertex, new);
    }
    Ok(())
}

/// A diagnostic (`VG_TITLE_DROP_OUTPUTS=<n>`, never a fix): the `n`
/// highest locations a pair passes taken out of both programs, the mesh
/// program's stores (as [`drop_unread`]) and the pixel program's inputs
/// (read as zeros instead), to see whether a smaller mesh output changes
/// what a mesh program draws.
pub fn drop_highest(mesh: &mut Module, pixel: &mut Module, count: usize) -> Result<Vec<u32>, String> {
    let mut inputs = super::interface::fragment_inputs(pixel);
    let dropped: Vec<u32> = inputs.split_off(inputs.len().saturating_sub(count));
    drop_unread(mesh, &inputs)?;
    drop_inputs(pixel, &dropped)?;
    Ok(dropped)
}

/// `pixel`'s inputs at `locations` taken out of its entry point's
/// arguments, each read as zeros.
fn drop_inputs(pixel: &mut Module, locations: &[u32]) -> Result<(), String> {
    let entry = pixel.entry_points.iter_mut().find(|e| e.stage == naga::ShaderStage::Fragment).ok_or("no pixel entry point")?;
    let function = &mut entry.function;
    let gone: Vec<(u32, Handle<naga::Type>)> = function.arguments.iter().enumerate().filter(|(_, a)| matches!(a.binding, Some(Binding::Location { location, .. }) if locations.contains(&location))).map(|(k, a)| (k as u32, a.ty)).collect();
    let new_index = |old: u32| old - gone.iter().filter(|(g, _)| *g < old).count() as u32;
    for (_, expression) in function.expressions.iter_mut() {
        if let Expression::FunctionArgument(index) = *expression {
            *expression = match gone.iter().find(|(g, _)| *g == index) {
                Some((_, ty)) => Expression::ZeroValue(*ty),
                None => Expression::FunctionArgument(new_index(index)),
            };
        }
    }
    let mut index = 0u32;
    function.arguments.retain(|_| {
        let keep = !gone.iter().any(|(g, _)| *g == index);
        index += 1;
        keep
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESH: &str = r#"
enable wgpu_mesh_shader;
struct MsVertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) p0: vec4<f32>,
    @location(1) p1: vec4<f32>,
    @location(2) p2: vec4<f32>,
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
fn main(@builtin(local_invocation_index) local_index: u32) {
    mesh_output.vertex_count = 3u;
    mesh_output.primitive_count = 1u;
    mesh_output.vertices[local_index].pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    mesh_output.vertices[local_index].p0 = vec4<f32>(1.0);
    mesh_output.vertices[local_index].p1 = vec4<f32>(2.0);
    mesh_output.vertices[local_index].p2 = vec4<f32>(3.0);
    if (local_index == 0u) {
        mesh_output.primitives[0].indices = vec3<u32>(0u, 1u, 2u);
    }
}
"#;

    #[test]
    fn unread_outputs_go_and_the_program_stays_valid() {
        let mut mesh = naga::front::wgsl::parse_str(MESH).unwrap();
        let pruned = drop_unread(&mut mesh, &[0, 2]).unwrap();
        assert_eq!(pruned.locations, [1]);
        assert_eq!(super::super::interface::mesh_outputs(&mesh), [0, 2]);
        // Three vec4 outputs a vertex are left.
        assert_eq!(pruned.vertex_bytes, 3 * 16 * 128);
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&mesh).unwrap();
        // Nothing to take out.
        assert!(drop_unread(&mut mesh, &[0, 2]).unwrap().locations.is_empty());
        // Three vec4 a vertex (12 components), three vertices rounded to
        // 32; one primitive of three indices rounded to 32.
        let budget = budget(&mesh).unwrap();
        assert_eq!((budget.vertex_components, budget.output_bytes, budget.workgroup_bytes), (12, 4 * (12 * 32 + 3 * 32), 0));
        // Three vertices of 48 bytes, a primitive of 16, two counts, the
        // whole rounded to its 16-byte alignment.
        assert_eq!(budget.staged_output_bytes, (3 * 48 + 16 + 8u32).next_multiple_of(16));
    }
}

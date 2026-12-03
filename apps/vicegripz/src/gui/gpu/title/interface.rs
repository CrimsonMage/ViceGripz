//! The interface between a translated mesh program and a translated
//! pixel program, made to meet in the IR before either becomes a module.
//!
//! The console passes some interpolants as **pairs of half floats packed
//! into one 32-bit word** per component. The pixel side interpolates each
//! half on its own. The shader lab writes the two sides differently (its
//! README, "Approximations"):
//!
//! - a pixel program reads such an attribute's **low halves at location
//!   L** and its **high halves at location L + 16**, each as a float
//!   vector;
//! - a mesh program writes the packed words to location L as they are
//!   (their bits in a float vector).
//!
//! So for every location L + 16 the pixel program reads, the mesh
//! program's store to its L output is split here: the low halves
//! (`unpack2x16float(...).x` of each component) go to L, the high halves
//! to a new output at L + 16, with L's interpolation. That is what the
//! hardware's half-float interpolation gives each half. Which locations
//! are packed is told by the pixel side alone (it is the only one that
//! states it); a packed attribute whose high halves the pixel program
//! never reads is not seen (an untraced risk, listed in the notes).
//!
//! The lab's round 5 packs read the halves otherwise (its contract 10,
//! [`Halves::Components`]): half h of dword c at component 2c + h of L
//! for dwords 0 and 1, of L + 16 for dwords 2 and 3; the split then
//! writes them so.

use naga::{Binding, Expression, Handle, MathFunction, Module, ScalarKind, Span, Statement, Type, TypeInner};

/// The lab's distance between a packed attribute's low and high halves.
pub const HIGH_HALVES: u32 = 16;

/// The location bindings a module's fragment entry point reads.
fn fragment_bindings(module: &Module) -> Vec<Binding> {
    let mut out = Vec::new();
    for entry in module.entry_points.iter().filter(|e| e.stage == naga::ShaderStage::Fragment) {
        for argument in &entry.function.arguments {
            match (&argument.binding, &module.types[argument.ty].inner) {
                (Some(binding @ Binding::Location { .. }), _) => out.push(binding.clone()),
                (None, TypeInner::Struct { members, .. }) => out.extend(members.iter().filter_map(|m| m.binding.clone().filter(|b| matches!(b, Binding::Location { .. })))),
                _ => {}
            }
        }
    }
    out
}

fn location_of(binding: &Binding) -> u32 {
    match binding {
        Binding::Location { location, .. } => *location,
        Binding::BuiltIn(_) => u32::MAX,
    }
}

/// The locations a module's fragment entry point reads.
pub fn fragment_inputs(module: &Module) -> Vec<u32> {
    let mut out: Vec<u32> = fragment_bindings(module).iter().map(location_of).collect();
    out.sort_unstable();
    out
}

/// Where a pixel program reads the halves of a packed attribute at L.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halves {
    /// The lab's first convention: the low halves at L, the high halves
    /// at L + 16, component by component.
    HighAt16,
    /// Its round 5 convention (contract 10): half h of dword c at
    /// component 2c + h of L for dwords 0 and 1, of L + 16 for dwords 2
    /// and 3. A mesh program that writes the packed dwords themselves
    /// (`MS_VS_TransformD`'s location 2) is unpacked so: a WORKAROUND
    /// until the lab's mesh side writes the halves as contract 10 says
    /// (reported to 6StarWarrant; then no split is needed).
    Components,
}

/// Makes `mesh` meet `pixel`: its packed outputs split in the layout
/// `halves` says ([`split_packed`]), then each output the pixel program
/// reads given the interpolation the pixel program asks for (the pixel
/// side decides how it interpolates; the lab's mesh programs state
/// perspective for all).
pub fn meet(mesh: &mut Module, pixel: &Module, halves: Halves) -> Result<Split, String> {
    let inputs = fragment_inputs(pixel);
    let split = split_packed(mesh, &inputs, halves)?;
    match_interpolation(mesh, pixel)?;
    Ok(split)
}

/// Gives each mesh output the pixel program reads the interpolation the
/// pixel program asks for (the pixel side decides how it interpolates;
/// the lab's mesh programs state perspective for all). Older packs only:
/// the lab's linker does this itself.
pub fn match_interpolation(mesh: &mut Module, pixel: &Module) -> Result<(), String> {
    let wanted = fragment_bindings(pixel);
    let (vertex, _) = mesh_types(mesh)?;
    let mut ty = mesh.types[vertex].clone();
    if let TypeInner::Struct { members, .. } = &mut ty.inner {
        for member in members.iter_mut() {
            let Some(Binding::Location { location, interpolation, sampling, .. }) = &mut member.binding else { continue };
            if let Some(Binding::Location { interpolation: asked, sampling: asked_sampling, .. }) = wanted.iter().find(|b| location_of(b) == *location) {
                (*interpolation, *sampling) = (*asked, *asked_sampling);
            }
        }
    }
    replace(&mut mesh.types, vertex, ty);
    Ok(())
}

/// The locations a mesh module's vertex outputs carry.
pub fn mesh_outputs(module: &Module) -> Vec<u32> {
    let Some(info) = module.entry_points.iter().find_map(|e| e.mesh_info.as_ref()) else {
        return Vec::new();
    };
    let mut out: Vec<u32> = match &module.types[info.vertex_output_type].inner {
        TypeInner::Struct { members, .. } => members.iter().filter_map(|m| match m.binding {
            Some(Binding::Location { location, .. }) => Some(location),
            _ => None,
        }).collect(),
        _ => Vec::new(),
    };
    out.sort_unstable();
    out
}

/// What the split did, for the run's report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Split {
    /// Locations split into low halves (L) and high halves (L + 16).
    pub locations: Vec<u32>,
    /// Stores rewritten.
    pub stores: usize,
}

/// Splits the packed outputs of `mesh` that `pixel_inputs` read as
/// halves; fails where the two would still not meet (a location the pixel
/// side reads that the mesh side does not write).
pub fn split_packed(mesh: &mut Module, pixel_inputs: &[u32], halves: Halves) -> Result<Split, String> {
    let written = mesh_outputs(mesh);
    let mut split = Split::default();
    for &high in pixel_inputs.iter().filter(|&&l| l >= HIGH_HALVES && !written.contains(&l)) {
        let low = high - HIGH_HALVES;
        if !written.contains(&low) {
            return Err(format!("the pixel program reads location {high}, the mesh program writes neither it nor {low}"));
        }
        split.stores += split_one(mesh, low, halves)?;
        split.locations.push(low);
    }
    let written = mesh_outputs(mesh);
    if let Some(missing) = pixel_inputs.iter().find(|l| !written.contains(l)) {
        return Err(format!("the pixel program reads location {missing}, which the mesh program does not write"));
    }
    Ok(split)
}

/// The mesh output's types: the vertex struct and the variable holding
/// the outputs.
fn mesh_types(module: &Module) -> Result<(Handle<Type>, Handle<naga::GlobalVariable>), String> {
    let info = module.entry_points.iter().find_map(|e| e.mesh_info.as_ref()).ok_or("not a mesh program")?;
    Ok((info.vertex_output_type, info.output_variable))
}

/// Adds the high-halves output for `low` and rewrites the stores to it;
/// the number of stores rewritten.
fn split_one(module: &mut Module, low: u32, halves: Halves) -> Result<usize, String> {
    let (vertex, output) = mesh_types(module)?;
    let (source, new_member) = add_high_member(module, vertex, low)?;
    relayout(module, vertex, output)?;
    let vector = member_type(module, vertex, source)?;
    let entry = module.entry_points.iter_mut().find(|e| e.mesh_info.is_some()).ok_or("no mesh entry point")?;
    let vertices = vertices_member(&module.types, &module.global_variables[output].ty, vertex)?;
    let context = StoreSite { output, vertices, source, new_member, vector, halves };
    let body = std::mem::take(&mut entry.function.body);
    let mut count = 0;
    entry.function.body = rewrite_block(&mut entry.function.expressions, body, &context, &mut count);
    Ok(count)
}

fn member_type(module: &Module, ty: Handle<Type>, member: u32) -> Result<Handle<Type>, String> {
    match &module.types[ty].inner {
        TypeInner::Struct { members, .. } => members.get(member as usize).map(|m| m.ty).ok_or_else(|| "no such member".to_owned()),
        _ => Err("the vertex output is not a struct".into()),
    }
}

/// Adds a member at `low + 16` beside the one at `low`; (the source
/// member's number, the new member's number).
fn add_high_member(module: &mut Module, vertex: Handle<Type>, low: u32) -> Result<(u32, u32), String> {
    let ty = module.types[vertex].clone();
    let TypeInner::Struct { mut members, span } = ty.inner else {
        return Err("the vertex output is not a struct".into());
    };
    let source = members
        .iter()
        .position(|m| matches!(m.binding, Some(Binding::Location { location, .. }) if location == low))
        .ok_or_else(|| format!("no vertex output at location {low}"))?;
    let Some(Binding::Location { interpolation, sampling, .. }) = members[source].binding else {
        return Err("not a location".into());
    };
    let member_ty = members[source].ty;
    // A vector of four floats: sixteen bytes, aligned to sixteen.
    let offset = naga::proc::Alignment::SIXTEEN.round_up(span);
    members.push(naga::StructMember {
        name: Some(format!("high_halves_{low}")),
        ty: member_ty,
        binding: Some(Binding::Location { location: low + HIGH_HALVES, interpolation, sampling, blend_src: None, per_primitive: false }),
        offset,
    });
    let new_member = (members.len() - 1) as u32;
    replace(&mut module.types, vertex, Type { name: ty.name, inner: TypeInner::Struct { members, span: offset + 16 } });
    Ok((source as u32, new_member))
}

/// Makes the arrays of the vertex struct and the output struct holding
/// them agree with the struct's new size.
pub(super) fn relayout(module: &mut Module, vertex: Handle<Type>, output: Handle<naga::GlobalVariable>) -> Result<(), String> {
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(module.to_ctx()).map_err(|e| e.to_string())?;
    let stride = layouter[vertex].to_stride();
    let arrays: Vec<Handle<Type>> = module.types.iter().filter(|(_, t)| matches!(t.inner, TypeInner::Array { base, .. } if base == vertex)).map(|(h, _)| h).collect();
    for array in arrays {
        let mut ty = module.types[array].clone();
        if let TypeInner::Array { stride: s, .. } = &mut ty.inner {
            *s = stride;
        }
        replace(&mut module.types, array, ty);
    }
    // The layouter only adds types it has not seen: start it again.
    layouter.clear();
    layouter.update(module.to_ctx()).map_err(|e| e.to_string())?;
    let holder = module.global_variables[output].ty;
    let mut ty = module.types[holder].clone();
    if let TypeInner::Struct { members, span } = &mut ty.inner {
        let mut end = 0u32;
        let mut largest = naga::proc::Alignment::ONE;
        for member in members.iter_mut() {
            let layout = &layouter[member.ty];
            member.offset = layout.alignment.round_up(end);
            end = member.offset + layout.size;
            if layout.alignment.round_up(1) > largest.round_up(1) {
                largest = layout.alignment;
            }
        }
        *span = largest.round_up(end);
    }
    replace(&mut module.types, holder, ty);
    Ok(())
}

/// Puts `new` in place of the type `old`, unless it is that type already
/// (the arena refuses a value it holds).
fn replace(types: &mut naga::UniqueArena<Type>, old: Handle<Type>, new: Type) {
    if types[old] != new {
        types.replace(old, new);
    }
}

/// The number of the output struct's member that is the array of
/// vertices.
pub(super) fn vertices_member(types: &naga::UniqueArena<Type>, holder: &Handle<Type>, vertex: Handle<Type>) -> Result<u32, String> {
    match &types[*holder].inner {
        TypeInner::Struct { members, .. } => members
            .iter()
            .position(|m| matches!(types[m.ty].inner, TypeInner::Array { base, .. } if base == vertex))
            .map(|i| i as u32)
            .ok_or_else(|| "no array of vertices in the mesh output".into()),
        _ => Err("the mesh output is not a struct".into()),
    }
}

/// What identifies a store to the packed output, and where its halves go.
struct StoreSite {
    output: Handle<naga::GlobalVariable>,
    vertices: u32,
    source: u32,
    new_member: u32,
    vector: Handle<Type>,
    halves: Halves,
}

impl StoreSite {
    /// The vertex a store's pointer names, where the pointer is
    /// `output.vertices[i].<source>`.
    fn vertex_of(&self, expressions: &naga::Arena<Expression>, pointer: Handle<Expression>) -> Option<Handle<Expression>> {
        let Expression::AccessIndex { base: element, index } = expressions[pointer] else {
            return None;
        };
        if index != self.source {
            return None;
        }
        let array = match expressions[element] {
            Expression::Access { base, .. } | Expression::AccessIndex { base, .. } => base,
            _ => return None,
        };
        let Expression::AccessIndex { base: global, index: member } = expressions[array] else {
            return None;
        };
        (member == self.vertices && matches!(expressions[global], Expression::GlobalVariable(g) if g == self.output)).then_some(element)
    }
}

/// `block` with each store to the packed output split in two.
fn rewrite_block(expressions: &mut naga::Arena<Expression>, block: naga::Block, site: &StoreSite, count: &mut usize) -> naga::Block {
    let mut out = naga::Block::new();
    for (statement, span) in block.span_into_iter() {
        match statement {
            Statement::Store { pointer, value } => match site.vertex_of(expressions, pointer) {
                Some(element) => {
                    *count += 1;
                    for (s, sp) in split_store(expressions, site, element, pointer, value, span) {
                        out.push(s, sp);
                    }
                }
                None => out.push(Statement::Store { pointer, value }, span),
            },
            other => out.push(rewrite_nested(expressions, other, site, count), span),
        }
    }
    out
}

/// A statement with the blocks it holds rewritten.
fn rewrite_nested(expressions: &mut naga::Arena<Expression>, statement: Statement, site: &StoreSite, count: &mut usize) -> Statement {
    match statement {
        Statement::Block(b) => Statement::Block(rewrite_block(expressions, b, site, count)),
        Statement::If { condition, accept, reject } => Statement::If {
            condition,
            accept: rewrite_block(expressions, accept, site, count),
            reject: rewrite_block(expressions, reject, site, count),
        },
        Statement::Loop { body, continuing, break_if } => Statement::Loop {
            body: rewrite_block(expressions, body, site, count),
            continuing: rewrite_block(expressions, continuing, site, count),
            break_if,
        },
        Statement::Switch { selector, cases } => Statement::Switch {
            selector,
            cases: cases.into_iter().map(|c| naga::SwitchCase { body: rewrite_block(expressions, c.body, site, count), ..c }).collect(),
        },
        other => other,
    }
}

/// The statements that store `value`'s low halves through `pointer` and
/// its high halves into the new member of `element`.
fn split_store(expressions: &mut naga::Arena<Expression>, site: &StoreSite, element: Handle<Expression>, pointer: Handle<Expression>, value: Handle<Expression>, span: Span) -> Vec<(Statement, Span)> {
    let first = expressions.len();
    let mut lows = Vec::with_capacity(4);
    let mut highs = Vec::with_capacity(4);
    for component in 0..4 {
        let float = expressions.append(Expression::AccessIndex { base: value, index: component }, span);
        let bits = expressions.append(Expression::As { expr: float, kind: ScalarKind::Uint, convert: None }, span);
        let halves = expressions.append(Expression::Math { fun: MathFunction::Unpack2x16float, arg: bits, arg1: None, arg2: None, arg3: None }, span);
        lows.push(expressions.append(Expression::AccessIndex { base: halves, index: 0 }, span));
        highs.push(expressions.append(Expression::AccessIndex { base: halves, index: 1 }, span));
    }
    // Contract 10: dwords 0-1's halves are L's four components, dwords
    // 2-3's those of L + 16.
    let (lows, highs) = match site.halves {
        Halves::HighAt16 => (lows, highs),
        Halves::Components => (vec![lows[0], highs[0], lows[1], highs[1]], vec![lows[2], highs[2], lows[3], highs[3]]),
    };
    let low = expressions.append(Expression::Compose { ty: site.vector, components: lows }, span);
    let high = expressions.append(Expression::Compose { ty: site.vector, components: highs }, span);
    let high_pointer = expressions.append(Expression::AccessIndex { base: element, index: site.new_member }, span);
    let emitted = expressions.range_from(first);
    vec![
        (Statement::Emit(emitted), span),
        (Statement::Store { pointer, value: low }, span),
        (Statement::Store { pointer: high_pointer, value: high }, span),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mesh program that writes packed halves to location 1, as the lab
    /// writes them, and a pixel program that reads them at 1 and 17.
    const MESH: &str = r#"
enable wgpu_mesh_shader;
struct MsVertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) p0: vec4<f32>,
    @location(1) p1: vec4<f32>,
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
    if (local_index == 0u) {
        mesh_output.primitives[0].indices = vec3<u32>(0u, 1u, 2u);
    }
    let packed = pack2x16float(vec2<f32>(0.25, 4.0));
    mesh_output.vertices[local_index].p1 = vec4<f32>(bitcast<f32>(packed), bitcast<f32>(packed), 0.0, 0.0);
}
"#;

    const PIXEL: &str = r#"
@fragment
fn main(@location(0) @interpolate(flat) in0: vec4<f32>, @location(1) in1: vec4<f32>, @location(17) in17: vec4<f32>) -> @location(0) vec4<f32> {
    return in0 + in1 + in17;
}
"#;

    fn validate(module: &Module) -> Result<(), String> {
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(module).map(|_| ()).map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn packed_halves_are_split_so_the_pair_meets() {
        let mut mesh = naga::front::wgsl::parse_str(MESH).unwrap();
        let pixel = naga::front::wgsl::parse_str(PIXEL).unwrap();
        let inputs = fragment_inputs(&pixel);
        assert_eq!(inputs, [0, 1, 17]);
        assert_eq!(mesh_outputs(&mesh), [0, 1]);
        assert!(meet(&mut mesh.clone(), &pixel, Halves::Components).is_ok());
        let split = meet(&mut mesh, &pixel, Halves::HighAt16).unwrap();
        assert_eq!(split, Split { locations: vec![1], stores: 1 });
        assert_eq!(mesh_outputs(&mesh), [0, 1, 17]);
        // The pixel program's flat input made the mesh output flat.
        let (vertex, _) = mesh_types(&mesh).unwrap();
        let TypeInner::Struct { members, .. } = &mesh.types[vertex].inner else { panic!("a struct") };
        assert!(members.iter().any(|m| matches!(m.binding, Some(Binding::Location { location: 0, interpolation: Some(naga::Interpolation::Flat), .. }))));
        validate(&mesh).unwrap();
    }

    #[test]
    fn a_location_neither_side_has_is_refused() {
        let mut mesh = naga::front::wgsl::parse_str(MESH).unwrap();
        assert!(split_packed(&mut mesh, &[0, 5], Halves::HighAt16).is_err());
        assert!(split_packed(&mut mesh, &[0, 20], Halves::HighAt16).is_err());
    }
}

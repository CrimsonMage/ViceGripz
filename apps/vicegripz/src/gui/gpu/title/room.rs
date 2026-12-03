//! The bridge's per-pixel room: a translated pixel program changed in its
//! IR to write one more target ([`ROOM_TARGET`]), the drawn placement's
//! packed palette row and room (`view3d::palette_row`: the row plus 256
//! times one more than its room where it stands indoors), read from the
//! draw's slot. The bridge's lighting (`title_light.wgsl`) takes from it
//! whether a pixel is indoors and in which room, as the WGSL families
//! take it from their instance. Goes with the bridge, when the title's
//! own lighting replaces it.

use naga::{AddressSpace, Binding, Expression, Handle, Literal, Module, Span, Statement, TypeInner};

/// The G-buffer target the room is written to.
pub const ROOM_TARGET: u32 = 6;
/// The binding (group 0, the program's own numbering) of the draw's slot
/// record the room is read from.
pub const ROOM_RECORD_BINDING: u32 = 60;
/// The word of the slot's palette record that holds the packed room.
pub const ROOM_WORD: u32 = 1;

/// Adds the room output to `pixel`'s fragment entry point; leaves it as
/// it was where it cannot.
pub fn add_output(pixel: &mut Module) -> Result<(), String> {
    let mut changed = pixel.clone();
    add_to(&mut changed)?;
    *pixel = changed;
    Ok(())
}

fn add_to(pixel: &mut Module) -> Result<(), String> {
    let entry_index = pixel.entry_points.iter().position(|e| e.stage == naga::ShaderStage::Fragment).ok_or("no pixel entry point")?;
    let result_type = pixel.entry_points[entry_index].function.result.as_ref().map(|r| r.ty).ok_or("no output")?;
    let float = pixel.types.insert(naga::Type { name: None, inner: TypeInner::Scalar(naga::Scalar::F32) }, Span::UNDEFINED);
    let TypeInner::Struct { mut members, span } = pixel.types[result_type].inner.clone() else { return Err("the output is not a struct".into()) };
    if members.iter().any(|m| matches!(m.binding, Some(Binding::Location { location, .. }) if location == ROOM_TARGET)) {
        return Err(format!("the pixel program writes location {ROOM_TARGET} already"));
    }
    if pixel.global_variables.iter().any(|(_, g)| g.binding.is_some_and(|b| b.group == 0 && b.binding == ROOM_RECORD_BINDING)) {
        return Err(format!("the pixel program binds {ROOM_RECORD_BINDING} already"));
    }
    if members.iter().any(|m| m.binding.is_none()) {
        return Err("the output has a member without a binding".into());
    }
    let offset = span.next_multiple_of(4);
    members.push(naga::StructMember { name: Some("draw_room".into()), ty: float, binding: Some(Binding::Location { location: ROOM_TARGET, interpolation: None, sampling: None, blend_src: None, per_primitive: false }), offset });
    // A new type after the float it holds (naga wants a type's parts
    // before it), the entry point's result from now on.
    let name = pixel.types[result_type].name.clone().map(|n| n + "_with_room");
    let with_room = pixel.types.insert(naga::Type { name, inner: TypeInner::Struct { members, span: (offset + 4).next_multiple_of(16) } }, Span::UNDEFINED);
    if let Some(result) = pixel.entry_points[entry_index].function.result.as_mut() {
        result.ty = with_room;
    }
    let array = pixel.types.insert(naga::Type { name: None, inner: TypeInner::Array { base: float, size: naga::ArraySize::Dynamic, stride: 4 } }, Span::UNDEFINED);
    let record = pixel.global_variables.append(
        naga::GlobalVariable {
            name: Some("draw_room_record".into()),
            space: AddressSpace::Storage { access: naga::StorageAccess::LOAD },
            binding: Some(naga::ResourceBinding { group: 0, binding: ROOM_RECORD_BINDING }),
            ty: array,
            init: None,
            memory_decorations: Default::default(),
        },
        Span::UNDEFINED,
    );
    let function = &mut pixel.entry_points[entry_index].function;
    let body = std::mem::take(&mut function.body);
    function.body = rewrite(&mut function.expressions, body, record, with_room)?;
    Ok(())
}

/// `block` with the room added to each returned output.
fn rewrite(expressions: &mut naga::Arena<Expression>, block: naga::Block, record: Handle<naga::GlobalVariable>, with_room: Handle<naga::Type>) -> Result<naga::Block, String> {
    let mut out = naga::Block::new();
    for (statement, span) in block.span_into_iter() {
        let rewritten = match statement {
            Statement::Return { value: Some(value) } => {
                let Expression::Compose { mut components, .. } = expressions[value].clone() else { return Err("a return that is not a composed output".into()) };
                let global = expressions.append(Expression::GlobalVariable(record), span);
                let word = expressions.append(Expression::Literal(Literal::U32(ROOM_WORD)), span);
                let first = expressions.len();
                let pointer = expressions.append(Expression::Access { base: global, index: word }, span);
                components.push(expressions.append(Expression::Load { pointer }, span));
                let replaced = expressions.append(Expression::Compose { ty: with_room, components }, span);
                out.push(Statement::Emit(expressions.range_from(first)), span);
                Statement::Return { value: Some(replaced) }
            }
            Statement::Block(b) => Statement::Block(rewrite(expressions, b, record, with_room)?),
            Statement::If { condition, accept, reject } => Statement::If { condition, accept: rewrite(expressions, accept, record, with_room)?, reject: rewrite(expressions, reject, record, with_room)? },
            Statement::Loop { body, continuing, break_if } => Statement::Loop { body: rewrite(expressions, body, record, with_room)?, continuing, break_if },
            Statement::Switch { selector, cases } => Statement::Switch { selector, cases: cases.into_iter().map(|c| rewrite(expressions, c.body, record, with_room).map(|body| naga::SwitchCase { body, ..c })).collect::<Result<_, _>>()? },
            other => other,
        };
        out.push(rewritten, span);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIXEL: &str = r#"
struct Out {
    @location(0) colour: vec4<f32>,
    @location(1) normal: vec4<f32>,
}
@fragment
fn main(@location(0) in0: vec4<f32>) -> Out {
    if (in0.x > 0.5) {
        return Out(in0, in0);
    }
    return Out(vec4<f32>(1.0), in0);
}
"#;

    #[test]
    fn the_room_is_written_and_the_program_stays_valid() {
        let mut pixel = naga::front::wgsl::parse_str(PIXEL).unwrap();
        add_output(&mut pixel).unwrap();
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&pixel).unwrap();
        let entry = &pixel.entry_points[0];
        let TypeInner::Struct { members, .. } = &pixel.types[entry.function.result.as_ref().unwrap().ty].inner else { panic!("a struct") };
        assert!(matches!(members.last().unwrap().binding, Some(Binding::Location { location: ROOM_TARGET, .. })));
        assert!(add_output(&mut pixel).is_err());
    }
}

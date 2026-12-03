//! Probes: a pixel program changed in its IR so that its first output
//! (the G-buffer's colour target) shows one of its own inputs, to check
//! the emulation link by link.
//!
//! - [`Probe::Coordinates`]: the texture coordinates of the program's
//!   first sample from a descriptor heap (the material's colour map),
//!   as `(fract(u), fract(v), 0)`: smooth gradients across a surface
//!   where the coordinates arrive.
//! - [`Probe::FirstTexture`]: that sample's texture at heap element 0
//!   (the texture at the material's table place 0) at those coordinates.
//! - [`Probe::Input`]: the program's input at a location as it arrives
//!   (`MS_VS_TransformD` writes the tint palette's texel at location 0).
//!
//! The rewrite finds the sample, rebuilds its coordinates from the entry
//! point's arguments (the program's inputs) and its sampler from the
//! heap it indexes, and returns a copy of the output struct with the
//! probe's colour first.

use naga::{Expression, Handle, Literal, MathFunction, Module, Span, Statement, TypeInner};

/// What a probe shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    Coordinates,
    FirstTexture,
    /// The input at this location, its first four components.
    Input(u32),
}

impl Probe {
    /// The probe a command line names (`coordinates`, `texture`,
    /// `input:<location>`).
    pub fn named(name: &str) -> Option<Probe> {
        match name {
            "coordinates" | "uv" => Some(Probe::Coordinates),
            "texture" => Some(Probe::FirstTexture),
            _ => name.strip_prefix("input:").and_then(|l| l.parse().ok()).map(Probe::Input),
        }
    }
}

/// The first heap sample's parts: the input argument and components of
/// its coordinates, its coordinates' type, its sampler heap and element.
struct HeapSample {
    image_heap: Handle<naga::GlobalVariable>,
    argument: u32,
    components: [u32; 2],
    coordinate_type: Handle<naga::Type>,
    sampler_heap: Handle<naga::GlobalVariable>,
    sampler_element: u32,
}

/// The global and element of an `Access`/`AccessIndex` of a global by a
/// constant.
fn element_of(expressions: &naga::Arena<Expression>, expression: Handle<Expression>) -> Option<(Handle<naga::GlobalVariable>, u32)> {
    let (base, index) = match expressions[expression] {
        Expression::AccessIndex { base, index } => (base, index),
        Expression::Access { base, index } => match expressions[index] {
            Expression::Literal(Literal::U32(i)) => (base, i),
            Expression::Literal(Literal::I32(i)) => (base, i as u32),
            _ => return None,
        },
        _ => return None,
    };
    match expressions[base] {
        Expression::GlobalVariable(g) => Some((g, index)),
        _ => None,
    }
}

/// The global an `Access`/`AccessIndex` indexes, by any index.
fn indexed_global(expressions: &naga::Arena<Expression>, expression: Handle<Expression>) -> Option<Handle<naga::GlobalVariable>> {
    let (Expression::AccessIndex { base, .. } | Expression::Access { base, .. }) = expressions[expression] else { return None };
    match expressions[base] {
        Expression::GlobalVariable(g) => Some(g),
        _ => None,
    }
}

/// The input argument and its two components that make a coordinate:
/// `vec2(argN.a, argN.b)` or `argN.ab`.
fn input_pair(expressions: &naga::Arena<Expression>, coordinate: Handle<Expression>) -> Result<(u32, [u32; 2]), String> {
    match expressions[coordinate] {
        Expression::Compose { ref components, .. } => {
            let [first, second] = components[..] else { return Err("the sample's coordinates are not two".into()) };
            let ((a, u), (b, v)) = (input_component(expressions, first).ok_or("u is not an input")?, input_component(expressions, second).ok_or("v is not an input")?);
            if a != b {
                return Err("u and v come from two inputs".into());
            }
            Ok((a, [u, v]))
        }
        Expression::Swizzle { size: naga::VectorSize::Bi, vector, pattern } => match expressions[vector] {
            Expression::FunctionArgument(a) => Ok((a, [pattern[0] as u32, pattern[1] as u32])),
            _ => Err("the swizzled coordinates are not an input".into()),
        },
        _ => Err("the sample's coordinates are not made of an input".into()),
    }
}

/// The argument and component an expression takes (`argN.c`).
fn input_component(expressions: &naga::Arena<Expression>, expression: Handle<Expression>) -> Option<(u32, u32)> {
    let Expression::AccessIndex { base, index } = expressions[expression] else { return None };
    match expressions[base] {
        Expression::FunctionArgument(a) => Some((a, index)),
        _ => None,
    }
}

/// The module's `vec2<f32>` type.
fn vec2_type(module: &Module) -> Option<Handle<naga::Type>> {
    module.types.iter().find(|(_, t)| matches!(t.inner, TypeInner::Vector { size: naga::VectorSize::Bi, scalar } if scalar == naga::Scalar::F32)).map(|(h, _)| h)
}

fn first_heap_sample(module: &Module, function: &naga::Function) -> Result<HeapSample, String> {
    let e = &function.expressions;
    for (_, expression) in e.iter() {
        let Expression::ImageSample { image, sampler, coordinate, array_index: None, .. } = *expression else { continue };
        let Some(image_heap) = indexed_global(e, image) else { continue };
        if !matches!(module.types[module.global_variables[image_heap].ty].inner, TypeInner::BindingArray { .. }) {
            continue;
        }
        let (sampler_heap, sampler_element) = element_of(e, sampler).ok_or("the sample's sampler is not a heap element")?;
        let (argument, components) = input_pair(e, coordinate)?;
        let coordinate_type = vec2_type(module).ok_or("no vec2<f32> type in the module")?;
        return Ok(HeapSample { image_heap, argument, components, coordinate_type, sampler_heap, sampler_element });
    }
    Err("no sample from a heap".into())
}

/// Changes `pixel` so that its first output shows `probe`; says what it
/// shows.
pub fn apply(pixel: &mut Module, probe: Probe) -> Result<String, String> {
    let entry_index = pixel.entry_points.iter().position(|e| e.stage == naga::ShaderStage::Fragment).ok_or("no pixel entry point")?;
    let result_type = pixel.entry_points[entry_index].function.result.as_ref().map(|r| r.ty).ok_or("no output")?;
    let TypeInner::Struct { members, .. } = &pixel.types[result_type].inner else { return Err("the output is not a struct".into()) };
    let colour_type = members.first().map(|m| m.ty).ok_or("no first output")?;
    if let Probe::Input(location) = probe {
        let input = input_at(pixel, entry_index, location)?;
        let function = &mut pixel.entry_points[entry_index].function;
        let body = std::mem::take(&mut function.body);
        function.body = rewrite(&mut function.expressions, body, &mut |e| input_colour(e, &input, colour_type));
        return Ok(format!("{probe:?}: argument {} ({} components)", input.argument, input.components));
    }
    let sample = first_heap_sample(pixel, &pixel.entry_points[entry_index].function)?;
    let function = &mut pixel.entry_points[entry_index].function;
    let body = std::mem::take(&mut function.body);
    function.body = rewrite(&mut function.expressions, body, &mut |e| colour(e, &sample, colour_type, probe));
    Ok(format!("{probe:?}: input {} components {:?}, heap element 0", sample.argument, sample.components))
}

/// An input of the entry point: its argument and how many float
/// components it has.
struct Input {
    argument: u32,
    components: u32,
}

/// The entry point's input at `location` (a float scalar or vector).
fn input_at(pixel: &Module, entry_index: usize, location: u32) -> Result<Input, String> {
    let arguments = &pixel.entry_points[entry_index].function.arguments;
    let (argument, found) = arguments.iter().enumerate().find(|(_, a)| matches!(a.binding, Some(naga::Binding::Location { location: l, .. }) if l == location)).ok_or_else(|| format!("no input at location {location}"))?;
    let components = match pixel.types[found.ty].inner {
        TypeInner::Scalar(scalar) if scalar == naga::Scalar::F32 => 1,
        TypeInner::Vector { size, scalar } if scalar == naga::Scalar::F32 => size as u32,
        _ => return Err(format!("the input at location {location} is not float")),
    };
    Ok(Input { argument: argument as u32, components })
}

/// The input's value as the colour (missing components 0, alpha 1).
fn input_colour(expressions: &mut naga::Arena<Expression>, input: &Input, colour_type: Handle<naga::Type>) -> (Handle<Expression>, usize) {
    let span = Span::UNDEFINED;
    // Arguments and literals are never emitted: only what follows them.
    let argument = expressions.append(Expression::FunctionArgument(input.argument), span);
    let zero = expressions.append(Expression::Literal(Literal::F32(0.0)), span);
    let one = expressions.append(Expression::Literal(Literal::F32(1.0)), span);
    let first = expressions.len();
    let component = |expressions: &mut naga::Arena<Expression>, index: u32| match input.components {
        1 if index == 0 => argument,
        n if index < n => expressions.append(Expression::AccessIndex { base: argument, index }, span),
        _ if index == 3 => one,
        _ => zero,
    };
    let components: Vec<Handle<Expression>> = (0..4).map(|i| component(expressions, i)).collect();
    let value = expressions.append(Expression::Compose { ty: colour_type, components }, span);
    (value, first)
}

/// The probe's colour, its expressions appended; the first expression
/// that needs emitting.
fn colour(expressions: &mut naga::Arena<Expression>, sample: &HeapSample, colour_type: Handle<naga::Type>, probe: Probe) -> (Handle<Expression>, usize) {
    let span = Span::UNDEFINED;
    let argument = expressions.append(Expression::FunctionArgument(sample.argument), span);
    let zero = expressions.append(Expression::Literal(Literal::F32(0.0)), span);
    let one = expressions.append(Expression::Literal(Literal::F32(1.0)), span);
    let image_heap = expressions.append(Expression::GlobalVariable(sample.image_heap), span);
    let sampler_heap = expressions.append(Expression::GlobalVariable(sample.sampler_heap), span);
    let first = expressions.len();
    let u = expressions.append(Expression::AccessIndex { base: argument, index: sample.components[0] }, span);
    let v = expressions.append(Expression::AccessIndex { base: argument, index: sample.components[1] }, span);
    let value = match probe {
        Probe::Coordinates => {
            let fu = expressions.append(Expression::Math { fun: MathFunction::Fract, arg: u, arg1: None, arg2: None, arg3: None }, span);
            let fv = expressions.append(Expression::Math { fun: MathFunction::Fract, arg: v, arg1: None, arg2: None, arg3: None }, span);
            expressions.append(Expression::Compose { ty: colour_type, components: vec![fu, fv, zero, one] }, span)
        }
        Probe::FirstTexture | Probe::Input(_) => {
            let coordinate = expressions.append(Expression::Compose { ty: sample.coordinate_type, components: vec![u, v] }, span);
            let image = expressions.append(Expression::AccessIndex { base: image_heap, index: 0 }, span);
            let sampler = expressions.append(Expression::AccessIndex { base: sampler_heap, index: sample.sampler_element }, span);
            expressions.append(
                Expression::ImageSample { image, sampler, gather: None, coordinate, array_index: None, offset: None, level: naga::SampleLevel::Auto, depth_ref: None, clamp_to_edge: false },
                span,
            )
        }
    };
    (value, first)
}

/// The probe's colour made in an arena: the value and the first
/// expression that needs emitting.
type MakeColour<'a> = dyn FnMut(&mut naga::Arena<Expression>) -> (Handle<Expression>, usize) + 'a;

/// `block` with each return's first output replaced by the probe's.
fn rewrite(expressions: &mut naga::Arena<Expression>, block: naga::Block, make: &mut MakeColour) -> naga::Block {
    let mut out = naga::Block::new();
    for (statement, span) in block.span_into_iter() {
        match statement {
            Statement::Return { value: Some(value) } => {
                let Expression::Compose { ty, components } = expressions[value].clone() else {
                    out.push(Statement::Return { value: Some(value) }, span);
                    continue;
                };
                let (colour, first) = make(expressions);
                let mut components = components;
                components[0] = colour;
                let replaced = expressions.append(Expression::Compose { ty, components }, span);
                out.push(Statement::Emit(expressions.range_from(first)), span);
                out.push(Statement::Return { value: Some(replaced) }, span);
            }
            Statement::Block(b) => out.push(Statement::Block(rewrite(expressions, b, make)), span),
            Statement::If { condition, accept, reject } => out.push(
                Statement::If { condition, accept: rewrite(expressions, accept, make), reject: rewrite(expressions, reject, make) },
                span,
            ),
            Statement::Loop { body, continuing, break_if } => out.push(Statement::Loop { body: rewrite(expressions, body, make), continuing, break_if }, span),
            other => out.push(other, span),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pixel program shaped as the lab writes them: inputs as arguments,
    /// a struct of outputs returned.
    const PIXEL: &str = r#"
struct Out {
    @location(0) colour: vec4<f32>,
    @location(1) normal: vec4<f32>,
}
@fragment
fn main(@location(0) in0: vec4<f32>, @location(3) in3: vec2<f32>) -> Out {
    if (in0.x > 0.5) {
        return Out(vec4<f32>(in3, 0.0, 1.0), in0);
    }
    return Out(in0, in0);
}
"#;

    fn validate(module: &Module) -> Result<(), String> {
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(module).map(|_| ()).map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn an_input_probe_leaves_a_valid_program() {
        for location in [0, 3] {
            let mut pixel = naga::front::wgsl::parse_str(PIXEL).unwrap();
            apply(&mut pixel, Probe::Input(location)).unwrap();
            validate(&pixel).unwrap();
        }
        let mut pixel = naga::front::wgsl::parse_str(PIXEL).unwrap();
        assert!(apply(&mut pixel, Probe::Input(5)).is_err());
        assert_eq!(Probe::named("input:2"), Some(Probe::Input(2)));
    }
}

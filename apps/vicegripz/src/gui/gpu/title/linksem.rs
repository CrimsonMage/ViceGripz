//! Copied from 6StarWarrant's shader lab (the user's own code), `crates/lab/src/linksem.rs`
//! at commit 0a0a63e of its `gaps` branch (unchanged since 0d8043e), naga 30 only. Kept as the lab wrote it so it
//! can be compared with the lab's copy; ViceGripz's changes are marked `ViceGripz:`.
//!
//! Semantic pair linking (README, contract 10). Self-contained apart from
//! `link.rs`; depends on naga only.
//!
//! The console links a pixel program to its vertex or mesh program by
//! signature semantic, not by number: the driver points each pixel
//! attribute at the vertex-side parameter holding the same signature
//! elements. The lab's packs name every vertex-side output and pixel input
//! with the signature registers it carries (`sigmap::annotate`):
//! `p3___HTEXCOORD_1_7___HTEXCOORD_4_15` is parameter 3 holding an f16 pair
//! (TEXCOORD1.xyz in dwords 0-1, TEXCOORD4.xyzw in dwords 2-3);
//! `inh17___HTEXCOORD_4_15` is the pixel side reading TEXCOORD4's halves.
//! Register token: `F` or `H` (f32 or f16 data), then elements joined by
//! `__`, each `{semantic}_{index}_{mask}`.
//!
//! Where each element component lives:
//! - vertex side: `h{n}` (a compressed export of one f16 register): component
//!   c is the f32 value of half c; `p{n}` with two f16 registers: register
//!   A's component c in half c%2 of dword c/2, register B's in dword 2 +
//!   c/2; `p{n}` with one f16 register: halves in dwords 0-1 the same way;
//!   `p{n}` with an f32 register: component c is dword c.
//! - pixel side: component c of the input (an f32, or one half as an f32)
//!   is component c of its register's element.
//!
//! The plan gives each pixel input component its source (an output
//! component, or a half of an output dword), or none: an input no element
//! of the vertex side carries reads 0.0 (the console's default attribute
//! value). Each linked output takes the pixel input's interpolation and
//! sampling. `link_pair` also renumbers the pixel locations densely from 0,
//! in both modules, so a pair fits wgpu's default 16 inter-stage locations
//! whenever the pixel program reads at most 16.

use super::link::{LinkReport, input_bindings, outputs};
use naga::{Binding, Expression, Handle, MathFunction, Module, ScalarKind, Span, Statement, Type, TypeInner};
use std::collections::HashMap;

/// Where one pixel input component comes from: output `member` (index in
/// `link::outputs` order), component `c`, or half `high` of dword `dword`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Src {
    Comp { member: usize, c: u32 },
    Half { member: usize, dword: u32, high: bool },
}

impl Src {
    pub fn member(self) -> usize {
        match self {
            Src::Comp { member, .. } | Src::Half { member, .. } => member,
        }
    }
}

/// One linked output: the pixel input at `ps_location`, written at
/// `location`, with its qualifiers and four component sources.
#[derive(Clone, Debug, PartialEq)]
pub struct Out {
    pub ps_location: u32,
    pub location: u32,
    pub binding: Binding,
    pub comps: [Option<Src>; 4],
}

type Reg = (bool, Vec<(String, u32, u8)>);

/// The registers named after `___` in a linkage name (None: not annotated).
pub fn regs_of(name: &str) -> Option<Vec<Reg>> {
    let mut parts = name.split("___");
    parts.next()?;
    let regs: Vec<Reg> = parts
        .map(|r| {
            let f16 = r.starts_with('H');
            let els = r.get(1..).unwrap_or("").split("__").filter(|e| !e.is_empty()).filter_map(|e| {
                let mut f = e.rsplitn(3, '_');
                let mask = f.next()?.parse().ok()?;
                let index = f.next()?.parse().ok()?;
                Some((f.next()?.to_string(), index, mask))
            });
            (f16, els.collect())
        })
        .collect();
    (!regs.is_empty()).then_some(regs)
}

/// The semantic plan for vertex-side `outs` (`link::outputs`) and pixel
/// module `ps`; `None` when neither side is annotated (an old pack). With `dense`,
/// linked locations are the pixel locations renumbered from 0 in order.
pub fn plan(outs: &[(u32, String)], ps: &Module, dense: bool) -> Result<Option<Vec<Out>>, String> {
    let ins = input_bindings(ps)?;
    // An old pack (no names on either side): not semantic.
    if !outs.iter().any(|o| regs_of(&o.1).is_some()) && !ins.iter().any(|i| regs_of(&i.1).is_some()) {
        return Ok(None);
    }
    // ViceGripz: the vertex side's elements and each input's components
    // split out (below).
    let have = supplied(outs);
    let mut locs: Vec<u32> = ins.iter().map(|i| i.0).collect();
    locs.sort_unstable();
    locs.dedup();
    let mut out = Vec::new();
    for (l, name, b) in ins {
        let Some(regs) = regs_of(&name) else { return Err(format!("pixel input {name} at location {l}: not in the program's attribute table")) };
        let (_, els) = regs.into_iter().next().ok_or("pixel input without a register")?;
        let comps = components(&els, &have);
        let location = if dense { locs.iter().position(|x| *x == l).expect("location") as u32 } else { l };
        out.push(Out { ps_location: l, location, binding: with_location(&b, location), comps });
    }
    Ok(Some(out))
}

// ViceGripz: `supplied` and `components` split out of `plan` for the
// repository's complexity limit (the same statements, in the same order).

/// Where each signature element component lives on the vertex side:
/// (semantic, index, component) to its source, the first output carrying
/// it.
fn supplied(outs: &[(u32, String)]) -> HashMap<(String, u32, u32), Src> {
    let mut have: HashMap<(String, u32, u32), Src> = HashMap::new();
    for (k, (_, name)) in outs.iter().enumerate() {
        // An output without a name carries no element (a dummy export).
        let Some(regs) = regs_of(name) else { continue };
        let compressed = name.starts_with('h');
        for (r, (f16, els)) in regs.iter().enumerate() {
            for (sem, idx, mask) in els {
                for c in 0..4u32 {
                    if mask >> c & 1 == 0 {
                        continue;
                    }
                    let src = if compressed || !*f16 {
                        Src::Comp { member: k, c }
                    } else {
                        Src::Half { member: k, dword: 2 * r as u32 + c / 2, high: c % 2 == 1 }
                    };
                    have.entry((sem.clone(), *idx, c)).or_insert(src);
                }
            }
        }
    }
    have
}

/// A pixel input's four components' sources, from the elements `els` of
/// its register.
fn components(els: &[(String, u32, u8)], have: &HashMap<(String, u32, u32), Src>) -> [Option<Src>; 4] {
    let mut comps = [None; 4];
    for (c, slot) in comps.iter_mut().enumerate() {
        if let Some((sem, idx, _)) = els.iter().find(|e| e.2 >> c & 1 == 1) {
            *slot = have.get(&(sem.clone(), *idx, c as u32)).copied();
        }
    }
    comps
}

fn with_location(b: &Binding, l: u32) -> Binding {
    let mut b = b.clone();
    if let Binding::Location { location, .. } = &mut b {
        *location = l;
    }
    b
}

/// The pixel module with its input locations renumbered densely (the
/// mapping of `plan(.., dense: true)`).
pub fn renumber_ps(ps: &Module) -> Result<Module, String> {
    let mut m = ps.clone();
    let ins = input_bindings(ps)?;
    let mut locs: Vec<u32> = ins.iter().map(|i| i.0).collect();
    locs.sort_unstable();
    locs.dedup();
    let map = |l: u32| locs.iter().position(|x| *x == l).expect("location") as u32;
    let ep = m.entry_points.iter_mut().find(|e| e.stage == naga::ShaderStage::Fragment).ok_or("no fragment entry point")?;
    let mut structs = Vec::new();
    for a in ep.function.arguments.iter_mut() {
        match &mut a.binding {
            Some(Binding::Location { location, .. }) => *location = map(*location),
            None => structs.push(a.ty),
            _ => {}
        }
    }
    for ty in structs {
        let TypeInner::Struct { members, span } = m.types[ty].inner.clone() else { continue };
        let members = members.into_iter().map(|mut mm| {
            if let Some(Binding::Location { location, .. }) = &mut mm.binding {
                *location = map(*location);
            }
            mm
        }).collect();
        let t = Type { name: m.types[ty].name.clone(), inner: TypeInner::Struct { members, span } };
        if m.types.get(&t).is_none() {
            m.types.replace(ty, t);
        }
    }
    Ok(m)
}

/// Fills the report from a plan: linked locations, outputs no input uses,
/// outputs read through halves.
fn report_of(outs: &[(u32, String)], plan: &[Out], r: &mut LinkReport) {
    r.kept = plan.iter().map(|o| o.location).collect();
    let used = |k: usize| plan.iter().any(|o| o.comps.iter().flatten().any(|s| s.member() == k));
    r.pruned = outs.iter().enumerate().filter(|(k, _)| !used(*k)).map(|(_, o)| o.0).collect();
    r.unpacked = outs.iter().enumerate().filter(|(k, _)| plan.iter().any(|o| o.comps.iter().flatten().any(|s| matches!(s, Src::Half { member, .. } if member == k)))).map(|(_, o)| o.0).collect();
    r.relocated = plan.iter().map(|o| (o.ps_location, o.location)).collect();
}

/// Appends `e` to `f` and returns its handle.
fn add(f: &mut naga::Function, e: Expression) -> Handle<Expression> {
    f.expressions.append(e, Span::UNDEFINED)
}

/// The f32 value of `src` from the old member's value `v`.
fn value(f: &mut naga::Function, v: Handle<Expression>, src: Src) -> Handle<Expression> {
    match src {
        Src::Comp { c, .. } => add(f, Expression::AccessIndex { base: v, index: c }),
        Src::Half { dword, high, .. } => {
            let d = add(f, Expression::AccessIndex { base: v, index: dword });
            let u = add(f, Expression::As { expr: d, kind: ScalarKind::Uint, convert: None });
            let h = add(f, Expression::Math { fun: MathFunction::Unpack2x16float, arg: u, arg1: None, arg2: None, arg3: None });
            add(f, Expression::AccessIndex { base: h, index: u32::from(high) })
        }
    }
}

/// The new vertex struct members: the old non-location members (the
/// position) first, then one vec4<f32> per planned output.
fn members(old: &[naga::StructMember], plan: &[Out], vec4f: Handle<Type>) -> (Vec<naga::StructMember>, Vec<usize>) {
    let mut out: Vec<naga::StructMember> = Vec::new();
    let mut old_keep = Vec::new();
    for (i, mm) in old.iter().enumerate() {
        if !matches!(mm.binding, Some(Binding::Location { .. })) {
            let mut m = mm.clone();
            m.offset = 16 * out.len() as u32;
            out.push(m);
            old_keep.push(i);
        }
    }
    for o in plan {
        out.push(naga::StructMember { name: Some(format!("l{}", o.location)), ty: vec4f, binding: Some(o.binding.clone()), offset: 16 * out.len() as u32 });
    }
    (out, old_keep)
}

/// Links a vertex module by semantic plan `plan` (from `plan`).
pub fn link_vertex(vs: &Module, plan: &[Out]) -> Result<(Module, LinkReport), String> {
    let mut m = vs.clone();
    let ep = m.entry_points.iter().position(|e| e.stage == naga::ShaderStage::Vertex).ok_or("no vertex entry point")?;
    let vty = m.entry_points[ep].function.result.as_ref().ok_or("vertex entry point without a result")?.ty;
    let TypeInner::Struct { members: old, .. } = m.types[vty].inner.clone() else { return Err("vertex output is not a struct".into()) };
    let outs = outputs(vs)?;
    // Old member index of each output (location members in order).
    let loc_members: Vec<u32> = old.iter().enumerate().filter(|(_, mm)| matches!(mm.binding, Some(Binding::Location { .. }))).map(|(i, _)| i as u32).collect();
    let vec4f = m.types.insert(Type { name: None, inner: TypeInner::Vector { size: naga::VectorSize::Quad, scalar: naga::Scalar::F32 } }, Span::UNDEFINED);
    let (new, keep) = members(&old, plan, vec4f);
    let span = 16 * new.len() as u32;
    let name = m.types[vty].name.clone().map(|n| format!("{n}Linked"));
    let nty = m.types.insert(Type { name, inner: TypeInner::Struct { members: new, span } }, Span::UNDEFINED);
    let f = &mut m.entry_points[ep].function;
    f.result.as_mut().expect("result").ty = nty;
    let mut body = std::mem::take(&mut f.body);
    returns(f, &mut body, &|f, v| {
        let mut comps: Vec<Handle<Expression>> = keep.iter().map(|&i| add(f, Expression::AccessIndex { base: v, index: i as u32 })).collect();
        for o in plan {
            let c: Vec<Handle<Expression>> = o.comps.iter().map(|s| match s {
                Some(s) => {
                    let mv = add(f, Expression::AccessIndex { base: v, index: loc_members[s.member()] });
                    value(f, mv, *s)
                }
                None => add(f, Expression::Literal(naga::Literal::F32(0.0))),
            }).collect();
            comps.push(add(f, Expression::Compose { ty: vec4f, components: c }));
        }
        add(f, Expression::Compose { ty: nty, components: comps })
    });
    f.body = body;
    let mut r = LinkReport::default();
    report_of(&outs, plan, &mut r);
    Ok((m, r))
}

/// Rewrites every `Return { value }` to return `build(value)`.
fn returns(f: &mut naga::Function, block: &mut naga::Block, build: &dyn Fn(&mut naga::Function, Handle<Expression>) -> Handle<Expression>) {
    for s in block.iter_mut() {
        match s {
            Statement::Block(b) => returns(f, b, build),
            Statement::If { accept, reject, .. } => {
                returns(f, accept, build);
                returns(f, reject, build);
            }
            Statement::Switch { cases, .. } => cases.iter_mut().for_each(|c| returns(f, &mut c.body, build)),
            Statement::Loop { body, continuing, .. } => {
                returns(f, body, build);
                returns(f, continuing, build);
            }
            Statement::Return { value: Some(v) } => {
                let v = *v;
                let first = f.expressions.len();
                let r = build(f, v);
                // Literals need no emit; emit the rest in runs.
                let mut out = naga::Block::new();
                emit_runs(f, first, &mut out);
                out.push(Statement::Return { value: Some(r) }, Span::UNDEFINED);
                *s = Statement::Block(out);
            }
            _ => {}
        }
    }
}

/// Emits the non-literal expressions appended since `first` in runs.
fn emit_runs(f: &naga::Function, first: usize, block: &mut naga::Block) {
    let mut run: Option<(Handle<Expression>, Handle<Expression>)> = None;
    for (h, e) in f.expressions.iter().skip(first) {
        if e.needs_pre_emit() {
            if let Some((a, b)) = run.take() {
                block.push(Statement::Emit(naga::Range::new_from_bounds(a, b)), Span::UNDEFINED);
            }
        } else {
            run = Some(run.map_or((h, h), |(a, _)| (a, h)));
        }
    }
    if let Some((a, b)) = run {
        block.push(Statement::Emit(naga::Range::new_from_bounds(a, b)), Span::UNDEFINED);
    }
}

/// Links a mesh module by semantic plan `plan`: every store to an old
/// output member becomes component stores into the linked outputs that
/// take components from it, and a store of the position also stores 0.0
/// to components no element supplies.
pub fn link_mesh(ms: &Module, plan: &[Out]) -> Result<(Module, LinkReport), String> {
    let mut m = ms.clone();
    let ep = m.entry_points.iter().position(|e| e.stage == naga::ShaderStage::Mesh).ok_or("no mesh entry point")?;
    let info = m.entry_points[ep].mesh_info.clone().ok_or("mesh entry point without mesh info")?;
    let vty = info.vertex_output_type;
    let TypeInner::Struct { members: old, .. } = m.types[vty].inner.clone() else { return Err("vertex output is not a struct".into()) };
    let outs = outputs(ms)?;
    let loc_members: Vec<usize> = old.iter().enumerate().filter(|(_, mm)| matches!(mm.binding, Some(Binding::Location { .. }))).map(|(i, _)| i).collect();
    let vec4f = m.types.insert(Type { name: None, inner: TypeInner::Vector { size: naga::VectorSize::Quad, scalar: naga::Scalar::F32 } }, Span::UNDEFINED);
    let (new, keep) = members(&old, plan, vec4f);
    let pos_old = old.iter().position(|mm| matches!(mm.binding, Some(Binding::BuiltIn(naga::BuiltIn::Position { .. })))).ok_or("no position output")?;
    let pos_new = keep.iter().position(|&i| i == pos_old).expect("position kept") as u32;
    let first_out = keep.len() as u32;
    super::link::rewrite_types(&mut m, vty, new)?;
    let gv = info.output_variable;
    let vertices = match &m.types[m.global_variables[gv].ty].inner {
        TypeInner::Struct { members, .. } => members.iter().position(|mm| mm.binding == Some(Binding::BuiltIn(naga::BuiltIn::Vertices))).ok_or("mesh output without a vertex array")? as u32,
        _ => return Err("mesh output is not a struct".into()),
    };
    let mut funcs: Vec<&mut naga::Function> = m.functions.iter_mut().map(|(_, f)| f).collect();
    for e in m.entry_points.iter_mut() {
        funcs.push(&mut e.function);
    }
    for f in funcs {
        // Member accesses: old index -> (vertex pointer, old member).
        let handles: Vec<Handle<Expression>> = f.expressions.iter().map(|(h, _)| h).collect();
        let mut access: HashMap<Handle<Expression>, (Handle<Expression>, usize)> = HashMap::new();
        for h in handles {
            if let Some((base, i)) = super::link::vertex_member(f, gv, vertices, h) {
                access.insert(h, (base, i as usize));
                let ni = keep.iter().position(|&k| k == i as usize).map_or(pos_new, |p| p as u32);
                if let Expression::AccessIndex { index, .. } = &mut f.expressions[h] {
                    *index = ni;
                }
            }
        }
        let mut body = std::mem::take(&mut f.body);
        stores(f, &mut body, &access, &loc_members, plan, pos_old, first_out);
        f.body = body;
    }
    let mut r = LinkReport::default();
    report_of(&outs, plan, &mut r);
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(m.to_ctx()).map_err(|e| format!("layout: {e:?}"))?;
    r.workgroup_bytes = m.global_variables.iter().filter(|(_, g)| g.space == naga::AddressSpace::WorkGroup).map(|(_, g)| layouter[g.ty].size).sum();
    let c32 = |x: u32| x.div_ceil(32) * 32;
    r.mesh_output_bytes = c32(info.max_vertices) * 16 * (1 + plan.len() as u32) + c32(info.max_primitives) * 16;
    Ok((m, r))
}

fn stores(f: &mut naga::Function, block: &mut naga::Block, access: &HashMap<Handle<Expression>, (Handle<Expression>, usize)>, loc_members: &[usize], plan: &[Out], pos_old: usize, first_out: u32) {
    for s in block.iter_mut() {
        match s {
            Statement::Block(b) => stores(f, b, access, loc_members, plan, pos_old, first_out),
            Statement::If { accept, reject, .. } => {
                stores(f, accept, access, loc_members, plan, pos_old, first_out);
                stores(f, reject, access, loc_members, plan, pos_old, first_out);
            }
            Statement::Switch { cases, .. } => cases.iter_mut().for_each(|c| stores(f, &mut c.body, access, loc_members, plan, pos_old, first_out)),
            Statement::Loop { body, continuing, .. } => {
                stores(f, body, access, loc_members, plan, pos_old, first_out);
                stores(f, continuing, access, loc_members, plan, pos_old, first_out);
            }
            Statement::Store { pointer, value: v } => {
                let Some(&(vbase, old)) = access.get(pointer) else { continue };
                let first = f.expressions.len();
                // ViceGripz: the stores' targets split out (below).
                let Some(targets) = store_targets(f, (*pointer, *v), (vbase, old), loc_members, plan, (pos_old, first_out)) else { continue };
                let mut out = naga::Block::new();
                emit_runs(f, first, &mut out);
                for (p, x) in targets {
                    out.push(Statement::Store { pointer: p, value: x }, Span::UNDEFINED);
                }
                *s = Statement::Block(out);
            }
            _ => {}
        }
    }
}

// ViceGripz: `store_targets`, `position_targets` and `member_targets`
// split out of `stores` for the repository's complexity limit (the same
// statements, in the same order).

/// The stores that replace a store of `v` to vertex-output member `old`
/// of `vbase`; `None` where the member is no linked output.
fn store_targets(f: &mut naga::Function, (pointer, v): (Handle<Expression>, Handle<Expression>), (vbase, old): (Handle<Expression>, usize), loc_members: &[usize], plan: &[Out], (pos_old, first_out): (usize, u32)) -> Option<Vec<(Handle<Expression>, Handle<Expression>)>> {
    if old == pos_old {
        return Some(position_targets(f, (pointer, v), vbase, plan, first_out));
    }
    let k = loc_members.iter().position(|&i| i == old)?;
    Some(member_targets(f, v, (vbase, k), plan, first_out))
}

/// Position: kept as is; default components get 0.0.
fn position_targets(f: &mut naga::Function, (pointer, v): (Handle<Expression>, Handle<Expression>), vbase: Handle<Expression>, plan: &[Out], first_out: u32) -> Vec<(Handle<Expression>, Handle<Expression>)> {
    let mut targets: Vec<(Handle<Expression>, Handle<Expression>)> = Vec::new();
    let (p, keep_store) = (pointer, v);
    targets.push((p, keep_store));
    for (j, o) in plan.iter().enumerate() {
        for (c, src) in o.comps.iter().enumerate() {
            if src.is_none() {
                let mp = add(f, Expression::AccessIndex { base: vbase, index: first_out + j as u32 });
                let cp = add(f, Expression::AccessIndex { base: mp, index: c as u32 });
                let z = add(f, Expression::Literal(naga::Literal::F32(0.0)));
                targets.push((cp, z));
            }
        }
    }
    targets
}

/// The linked components taken from output member `k`'s stored value `v`.
fn member_targets(f: &mut naga::Function, v: Handle<Expression>, (vbase, k): (Handle<Expression>, usize), plan: &[Out], first_out: u32) -> Vec<(Handle<Expression>, Handle<Expression>)> {
    let mut targets: Vec<(Handle<Expression>, Handle<Expression>)> = Vec::new();
    for (j, o) in plan.iter().enumerate() {
        for (c, src) in o.comps.iter().enumerate() {
            if let Some(src) = src.filter(|s| s.member() == k) {
                let mp = add(f, Expression::AccessIndex { base: vbase, index: first_out + j as u32 });
                let cp = add(f, Expression::AccessIndex { base: mp, index: c as u32 });
                let x = value(f, v, src);
                targets.push((cp, x));
            }
        }
    }
    targets
}

/// Links a pair by semantic: the linked vertex-side module, the pixel
/// module renumbered densely, and the report; `None` when either side is
/// not annotated.
pub fn link_pair(vs: &Module, ps: &Module) -> Result<Option<(Module, Module, LinkReport)>, String> {
    let outs = outputs(vs)?;
    let Some(p) = plan(&outs, ps, true)? else { return Ok(None) };
    let mesh = vs.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Mesh);
    let (v, r) = if mesh { link_mesh(vs, &p)? } else { link_vertex(vs, &p)? };
    Ok(Some((v, renumber_ps(ps)?, r)))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_by_semantic_with_halves_and_defaults() {
        let vs = naga::front::wgsl::parse_str("
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) p0___FCOLOR_0_15: vec4<f32>, @location(1) p1___FCOLOR_1_15: vec4<f32>, @location(2) p2___HTEXCOORD_1_7___HTEXCOORD_4_15: vec4<f32> }
@vertex fn main() -> VsOut {
    let a = bitcast<f32>(pack2x16float(vec2<f32>(1.0, 2.0)));
    let b = bitcast<f32>(pack2x16float(vec2<f32>(5.0, 6.0)));
    return VsOut(vec4<f32>(0.0), vec4<f32>(9.0), vec4<f32>(1.0, 2.0, 3.0, 4.0), vec4<f32>(a, a, b, b));
}").expect("vs");
        let ps = naga::front::wgsl::parse_str("
@fragment fn main(@location(0) in0___FCOLOR_1_15: vec4<f32>, @location(3) @interpolate(flat) inh3___HTEXCOORD_1_7: vec4<f32>, @location(19) inh19___HTEXCOORD_4_15: vec4<f32>, @location(5) in5___FTEXCOORD_9_15: vec4<f32>) -> @location(0) vec4<f32> {
    return in0___FCOLOR_1_15 + inh3___HTEXCOORD_1_7 + inh19___HTEXCOORD_4_15 + in5___FTEXCOORD_9_15;
}").expect("ps");
        let outs = outputs(&vs).expect("outputs");
        let p = plan(&outs, &ps, true).expect("plan").expect("semantic");
        // COLOR1 comes from p1 (not p0, the same location number).
        assert_eq!(p[0].comps[0], Some(Src::Comp { member: 1, c: 0 }));
        assert_eq!(p[1].comps[2], Some(Src::Half { member: 2, dword: 1, high: false }));
        assert_eq!(p[1].comps[3], None);
        assert_eq!(p[2].comps[3], Some(Src::Half { member: 2, dword: 3, high: true }));
        assert!(p[3].comps.iter().all(Option::is_none));
        let (v, ps2, r) = link_pair(&vs, &ps).expect("link").expect("semantic");
        for m in [&v, &ps2] {
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(m).expect("validates");
        }
        assert_eq!(super::super::link::interface_errors(&v, &ps2).expect("checks"), Vec::<String>::new());
        assert_eq!(r.relocated, vec![(0, 0), (3, 1), (19, 3), (5, 2)]);
        assert_eq!(r.pruned, vec![0]);
    }
}

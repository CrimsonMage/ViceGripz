//! Copied from 6StarWarrant's shader lab (the user's own code), `crates/lab/src/link.rs`
//! at commit 0a0a63e of its `gaps` branch (unchanged since 0d8043e), naga 30 only. Kept as the lab wrote it so it
//! can be compared with the lab's copy; ViceGripz's changes are marked `ViceGripz:`.
//!
//! Pair linker: fits a mesh or vertex program's outputs to the pixel
//! program it is drawn with (README, contract 10). Self-contained; depends on naga only,
//! so 6SW and ViceGripz can copy it and call it at pipeline creation (the
//! result depends on the two modules only and can be cached by their keys).
//!
//! Why per pair: a parameter of 16-bit halves leaves the console's vertex
//! side in one of two forms, a compressed export (`exp … compr`, four
//! halves in dwords 0-1) or four plain dwords holding packed halves (the
//! program packed them itself, `v_cvt_pkrtz` / `v_pack_b32_f16`). A pixel
//! program reads a parameter either as f32 dwords or as f16 halves, and only
//! the pair says which. The lab's modules name the forms:
//! - mesh vertex output member, or vertex shader result member, `p{n}` at
//!   location n: four dwords as written (an f32 per dword, packed halves as
//!   their bits);
//!   `h{n}`: a compressed export, already unpacked to four halves (dwords
//!   0-1);
//! - pixel input `in{L}`: read as f32 dwords; `inh{L}`: read as halves,
//!   the halves of dwords 0-1 of parameter L at components 2c+h of
//!   location L, those of dwords 2-3 of parameter L-16 at location L.
//!
//! `link` rewrites the mesh module's stores (or the vertex shader's
//! returned value): a `p{n}` the pixel program reads as halves is unpacked
//! (dwords 0-1 to location n, dwords 2-3 to location n + 16 when read),
//! locations read as f32 are kept, and outputs the pixel program never reads
//! are pruned, which lowers the mesh output and workgroup memory. Each kept
//! or added location takes the pixel input's interpolation and sampling
//! (wgpu requires them to match; a flat input reads the provoking vertex on
//! both sides). The report gives the linked sizes.

use naga::{AddressSpace, Binding, Expression, Handle, MathFunction, Module, ScalarKind, Span, Statement, Type, TypeInner};

/// What `link` did, and the linked mesh program's memory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkReport {
    /// Locations kept as written.
    pub kept: Vec<u32>,
    /// Output locations no pixel input reads (removed).
    pub pruned: Vec<u32>,
    /// Parameters whose packed dwords were unpacked to halves.
    pub unpacked: Vec<u32>,
    /// Locations added for the halves of dwords 2-3 (n + 16).
    pub added: Vec<u32>,
    /// Mesh output memory by Vulkan's accounting (16 bytes per location,
    /// position one location, the cull flag one per-primitive location,
    /// counts rounded up to 32).
    pub mesh_output_bytes: u32,
    /// Workgroup memory of the linked module (outputs included).
    pub workgroup_bytes: u32,
    /// Semantic linking: (pixel location, linked location) per pixel input.
    pub relocated: Vec<(u32, u32)>,
}

enum Plan {
    Keep(u32),
    Prune,
    /// Member index for dwords 0-1's halves and for dwords 2-3's halves.
    Unpack(Option<u32>, Option<u32>),
}

/// The pixel program's input locations, names (`in{L}`, `inh{L}`) and
/// bindings.
pub fn input_bindings(ps: &Module) -> Result<Vec<(u32, String, Binding)>, String> {
    let ep = ps.entry_points.iter().find(|e| e.stage == naga::ShaderStage::Fragment).ok_or("no fragment entry point")?;
    let mut out = Vec::new();
    for a in &ep.function.arguments {
        match (&a.binding, &ps.types[a.ty].inner) {
            (Some(b @ Binding::Location { location, .. }), _) => out.push((*location, a.name.clone().unwrap_or_default(), b.clone())),
            (None, TypeInner::Struct { members, .. }) => {
                for m in members {
                    if let Some(b @ Binding::Location { location, .. }) = &m.binding {
                        out.push((*location, m.name.clone().unwrap_or_default(), b.clone()));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The pixel program's input locations and their names (`in{L}`, `inh{L}`).
pub fn inputs(ps: &Module) -> Result<Vec<(u32, String)>, String> {
    Ok(input_bindings(ps)?.into_iter().map(|(l, n, _)| (l, n)).collect())
}

/// The vertex-side struct of a mesh module (its vertex output type) or a
/// vertex module (its entry point's result type), and its stage.
fn vertex_struct(m: &Module) -> Result<(naga::ShaderStage, Handle<Type>), String> {
    if let Some(ep) = m.entry_points.iter().find(|e| e.stage == naga::ShaderStage::Mesh) {
        let info = ep.mesh_info.as_ref().ok_or("mesh entry point without mesh info")?;
        return Ok((naga::ShaderStage::Mesh, info.vertex_output_type));
    }
    let ep = m.entry_points.iter().find(|e| e.stage == naga::ShaderStage::Vertex).ok_or("no mesh or vertex entry point")?;
    let r = ep.function.result.as_ref().ok_or("vertex entry point without a result")?;
    Ok((naga::ShaderStage::Vertex, r.ty))
}

/// The mesh or vertex program's output locations and their names (`p{n}`,
/// `h{n}`).
pub fn outputs(m: &Module) -> Result<Vec<(u32, String)>, String> {
    let (_, ty) = vertex_struct(m)?;
    let TypeInner::Struct { members, .. } = &m.types[ty].inner else { return Err("vertex output is not a struct".into()) };
    Ok(members.iter().filter_map(|mm| match mm.binding {
        Some(Binding::Location { location, .. }) => Some((location, mm.name.clone().unwrap_or_default())),
        _ => None,
    }).collect())
}

/// The inter-stage checks wgpu makes at pipeline creation, on a vertex-side
/// module (mesh or vertex) and a pixel module: every pixel input location
/// is written, with the same interpolation and sampling and type. Empty
/// when the pair can form a pipeline.
pub fn interface_errors(vs: &Module, ps: &Module) -> Result<Vec<String>, String> {
    let (_, ty) = vertex_struct(vs)?;
    let TypeInner::Struct { members, .. } = &vs.types[ty].inner else { return Err("vertex output is not a struct".into()) };
    let ep = ps.entry_points.iter().find(|e| e.stage == naga::ShaderStage::Fragment).ok_or("no fragment entry point")?;
    let mut tys = Vec::new();
    for a in &ep.function.arguments {
        match (&a.binding, &ps.types[a.ty].inner) {
            (Some(b @ Binding::Location { .. }), _) => tys.push((b.clone(), a.ty)),
            (None, TypeInner::Struct { members, .. }) => tys.extend(members.iter().filter_map(|m| m.binding.clone().filter(|b| matches!(b, Binding::Location { .. })).map(|b| (b, m.ty)))),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (b, t) in tys {
        let Binding::Location { location, interpolation, sampling, .. } = b else { continue };
        let Some(m) = members.iter().find(|m| matches!(m.binding, Some(Binding::Location { location: l, .. }) if l == location)) else {
            out.push(format!("location {location} not written"));
            continue;
        };
        let Some(Binding::Location { interpolation: i, sampling: s, .. }) = m.binding else { continue };
        if i != interpolation || s != sampling {
            out.push(format!("location {location}: interpolation {i:?}/{s:?} against the pixel input's {interpolation:?}/{sampling:?}"));
        }
        if vs.types[m.ty].inner != ps.types[t].inner {
            out.push(format!("location {location}: type differs"));
        }
    }
    Ok(out)
}

/// What the linker does with one output location (also for the compute
/// form's pull vertex shader, so both forms present the same inputs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Kept as written.
    Keep,
    /// Not read by the pixel program.
    Prune,
    /// Four dwords of packed halves: halves of dwords 0-1 to the same
    /// location (`lo`), of dwords 2-3 to location + 16 (`hi`).
    Unpack { lo: bool, hi: bool },
}

/// The action per output location (`outputs`: location and member name,
/// `p{n}` dwords or `h{n}` compressed halves) for pixel module `ps`.
/// Fails when the pixel program reads a location the outputs cannot supply
/// in the form it reads.
pub fn plan(outputs: &[(u32, String)], ps: &Module) -> Result<Vec<(u32, Action)>, String> {
    let ins = inputs(ps)?;
    let halves = |l: u32| ins.iter().any(|(loc, n)| *loc == l && n.starts_with("inh"));
    let dwords = |l: u32| ins.iter().any(|(loc, n)| *loc == l && !n.starts_with("inh"));
    let mut out = Vec::new();
    for (n, name) in outputs {
        let n = *n;
        let packed = name.starts_with('h');
        out.push((n, action_of(n, packed, (halves(n), halves(n + 16), dwords(n)))?));
    }
    check_written(outputs, &ins)?;
    Ok(out)
}

// ViceGripz: `action_of` and `check_written` split out of `plan` for the
// repository's complexity limit (the same statements, in the same order).

/// The action for output location `n` (`packed`: a compressed export),
/// read as halves of dwords 0-1, of dwords 2-3, and as f32 dwords.
fn action_of(n: u32, packed: bool, (lo, hi, f): (bool, bool, bool)) -> Result<Action, String> {
    if f && (lo || packed) {
        return Err(format!("location {n}: read as f32 dwords, but {}", if packed { "the mesh program exports compressed halves" } else { "also read as halves" }));
    }
    if packed && hi {
        return Err(format!("location {}: halves of dwords 2-3 of a compressed export (which has none)", n + 16));
    }
    Ok(if f || (packed && lo) {
        Action::Keep
    } else if lo || hi {
        Action::Unpack { lo, hi }
    } else {
        Action::Prune
    })
}

/// Fails when a pixel input is not written in any form.
fn check_written(outputs: &[(u32, String)], ins: &[(u32, String)]) -> Result<(), String> {
    let written: Vec<u32> = outputs.iter().map(|o| o.0).collect();
    for (l, name) in ins {
        let ok = if name.starts_with("inh") { written.contains(l) || (*l >= 16 && written.contains(&(l - 16))) } else { written.contains(l) };
        if !ok {
            return Err(format!("the pixel program reads location {l}, which the mesh or vertex program does not write"));
        }
    }
    Ok(())
}

/// Links mesh or vertex module `ms` to pixel module `ps`: the linked module
/// and the report. Fails when the pixel program reads a location the
/// vertex side cannot supply in the form it reads.
pub fn link(ms: &Module, ps: &Module) -> Result<(Module, LinkReport), String> {
    // Packs with signature names link by semantic (`linksem.rs`), at the
    // pixel program's own locations.
    if let Some(p) = super::linksem::plan(&outputs(ms)?, ps, false)? {
        return match vertex_struct(ms)?.0 {
            naga::ShaderStage::Mesh => super::linksem::link_mesh(ms, &p),
            _ => super::linksem::link_vertex(ms, &p),
        };
    }
    match vertex_struct(ms)?.0 {
        naga::ShaderStage::Mesh => link_mesh(ms, ps),
        _ => link_vertex(ms, ps),
    }
}

/// The linked member list of vertex struct `members` for pixel module
/// `ps`, the plan per old member and the report's location lists.
fn relayout(members: &[naga::StructMember], vec4f: Handle<Type>, ps: &Module, report: &mut LinkReport) -> Result<(Vec<naga::StructMember>, Vec<Plan>), String> {
    if members.iter().any(|mm| mm.ty != vec4f) {
        return Err("vertex output member other than vec4<f32>".into());
    }
    if !members.iter().any(|mm| matches!(mm.binding, Some(Binding::BuiltIn(naga::BuiltIn::Position { .. })))) {
        return Err("no position output".into());
    }
    let ins = input_bindings(ps)?;
    let mut new_members: Vec<naga::StructMember> = Vec::new();
    let mut plans: Vec<Plan> = Vec::new();
    // A member under a new name, at location `loc` if given, with the pixel
    // input's interpolation and sampling at its location.
    let add = |new_members: &mut Vec<naga::StructMember>, from: &naga::StructMember, name: String, loc: Option<u32>| -> u32 {
        let mut mm = from.clone();
        mm.name = Some(name);
        if let Some(Binding::Location { location, interpolation, sampling, .. }) = mm.binding.as_mut() {
            if let Some(l) = loc {
                *location = l;
            }
            if let Some((_, _, Binding::Location { interpolation: i, sampling: s, .. })) = ins.iter().find(|(l, _, _)| l == location) {
                *interpolation = *i;
                *sampling = *s;
            }
        }
        mm.offset = 16 * new_members.len() as u32;
        new_members.push(mm);
        new_members.len() as u32 - 1
    };
    let outs: Vec<(u32, String)> = members.iter().filter_map(|mm| match mm.binding {
        Some(Binding::Location { location, .. }) => Some((location, mm.name.clone().unwrap_or_default())),
        _ => None,
    }).collect();
    let actions = plan(&outs, ps)?;
    let mut k = 0;
    for mm in members {
        let Some(Binding::Location { location: n, .. }) = mm.binding else {
            plans.push(Plan::Keep(add(&mut new_members, mm, mm.name.clone().unwrap_or_default(), None)));
            continue;
        };
        let name = mm.name.clone().unwrap_or_default();
        let action = actions[k].1;
        k += 1;
        let plan = match action {
            Action::Keep => {
                report.kept.push(n);
                Plan::Keep(add(&mut new_members, mm, name, None))
            }
            Action::Unpack { lo, hi } => {
                report.unpacked.push(n);
                let a = lo.then(|| add(&mut new_members, mm, format!("h{n}"), None));
                let b = hi.then(|| add(&mut new_members, mm, format!("h{}", n + 16), Some(n + 16)));
                if hi {
                    report.added.push(n + 16);
                }
                Plan::Unpack(a, b)
            }
            Action::Prune => {
                report.pruned.push(n);
                Plan::Prune
            }
        };
        plans.push(plan);
    }
    Ok((new_members, plans))
}

fn vec4f(m: &mut Module) -> Handle<Type> {
    m.types.insert(Type { name: None, inner: TypeInner::Vector { size: naga::VectorSize::Quad, scalar: naga::Scalar::F32 } }, Span::UNDEFINED)
}

fn link_mesh(ms: &Module, ps: &Module) -> Result<(Module, LinkReport), String> {
    let mut m = ms.clone();
    let ep = m.entry_points.iter().position(|e| e.stage == naga::ShaderStage::Mesh).ok_or("no mesh entry point")?;
    let info = m.entry_points[ep].mesh_info.clone().ok_or("mesh entry point without mesh info")?;
    let vty = info.vertex_output_type;
    let TypeInner::Struct { members, .. } = m.types[vty].inner.clone() else { return Err("vertex output is not a struct".into()) };
    let vec4f = vec4f(&mut m);
    let mut report = LinkReport::default();
    let (new_members, plans) = relayout(&members, vec4f, ps, &mut report)?;
    let pos = members.iter().position(|mm| matches!(mm.binding, Some(Binding::BuiltIn(naga::BuiltIn::Position { .. })))).expect("position") as u32;
    let new_pos = match plans[pos as usize] {
        Plan::Keep(i) => i,
        _ => unreachable!("position kept"),
    };
    if new_members != members {
        rewrite_types(&mut m, vty, new_members)?;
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
            rewrite_function(f, gv, vertices, &plans, new_pos, vec4f);
        }
    }
    // Sizes.
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(m.to_ctx()).map_err(|e| format!("layout: {e:?}"))?;
    report.workgroup_bytes = m.global_variables.iter().filter(|(_, g)| g.space == AddressSpace::WorkGroup).map(|(_, g)| layouter[g.ty].size).sum();
    let params = match &m.types[vty].inner {
        TypeInner::Struct { members, .. } => members.iter().filter(|mm| matches!(mm.binding, Some(Binding::Location { .. }))).count() as u32,
        _ => 0,
    };
    let c32 = |x: u32| x.div_ceil(32) * 32;
    report.mesh_output_bytes = c32(info.max_vertices) * 16 * (1 + params) + c32(info.max_primitives) * 16;
    Ok((m, report))
}

/// The vertex shader form: the entry point returns a new struct built from
/// the old returned value (`AccessIndex` per kept member, unpacked halves
/// per unpacked one); the old struct type stays in the arena unused.
/// Mesh output and workgroup bytes are 0.
fn link_vertex(vs: &Module, ps: &Module) -> Result<(Module, LinkReport), String> {
    let mut m = vs.clone();
    let ep = m.entry_points.iter().position(|e| e.stage == naga::ShaderStage::Vertex).ok_or("no vertex entry point")?;
    let vty = m.entry_points[ep].function.result.as_ref().ok_or("vertex entry point without a result")?.ty;
    let TypeInner::Struct { members, .. } = m.types[vty].inner.clone() else { return Err("vertex output is not a struct".into()) };
    let vec4f = vec4f(&mut m);
    let mut report = LinkReport::default();
    let (new_members, plans) = relayout(&members, vec4f, ps, &mut report)?;
    if new_members == members {
        return Ok((m, report));
    }
    let span = 16 * new_members.len() as u32;
    let name = m.types[vty].name.clone().map(|n| format!("{n}Linked"));
    let nty = m.types.insert(Type { name, inner: TypeInner::Struct { members: new_members, span } }, Span::UNDEFINED);
    let f = &mut m.entry_points[ep].function;
    f.result.as_mut().expect("result").ty = nty;
    let mut body = std::mem::take(&mut f.body);
    rewrite_returns(f, &mut body, &plans, nty, vec4f);
    f.body = body;
    Ok((m, report))
}

/// `Return { value: v }` -> `Return { value: Linked(v.kept…, unpacked…) }`.
fn rewrite_returns(f: &mut naga::Function, block: &mut naga::Block, plans: &[Plan], nty: Handle<Type>, vec4f: Handle<Type>) {
    for s in block.iter_mut() {
        match s {
            Statement::Block(b) => rewrite_returns(f, b, plans, nty, vec4f),
            Statement::If { accept, reject, .. } => {
                rewrite_returns(f, accept, plans, nty, vec4f);
                rewrite_returns(f, reject, plans, nty, vec4f);
            }
            Statement::Switch { cases, .. } => {
                for c in cases.iter_mut() {
                    rewrite_returns(f, &mut c.body, plans, nty, vec4f);
                }
            }
            Statement::Loop { body, continuing, .. } => {
                rewrite_returns(f, body, plans, nty, vec4f);
                rewrite_returns(f, continuing, plans, nty, vec4f);
            }
            Statement::Return { value: Some(v) } => {
                let v = *v;
                let first = f.expressions.len();
                let mut new = |e: Expression| f.expressions.append(e, Span::UNDEFINED);
                // New members in order: (new index, expression).
                let mut comps: Vec<(u32, Handle<Expression>)> = Vec::new();
                for (i, p) in plans.iter().enumerate() {
                    let member = |new: &mut dyn FnMut(Expression) -> Handle<Expression>| new(Expression::AccessIndex { base: v, index: i as u32 });
                    match *p {
                        Plan::Keep(k) => comps.push((k, member(&mut new))),
                        Plan::Prune => {}
                        Plan::Unpack(a, b) => {
                            let x = member(&mut new);
                            let mut halves = |c: u32| {
                                let mut half = |c: u32| {
                                    let d = new(Expression::AccessIndex { base: x, index: c });
                                    let u = new(Expression::As { expr: d, kind: ScalarKind::Uint, convert: None });
                                    new(Expression::Math { fun: MathFunction::Unpack2x16float, arg: u, arg1: None, arg2: None, arg3: None })
                                };
                                let (p, q) = (half(c), half(c + 1));
                                new(Expression::Compose { ty: vec4f, components: vec![p, q] })
                            };
                            if let Some(a) = a {
                                comps.push((a, halves(0)));
                            }
                            if let Some(b) = b {
                                comps.push((b, halves(2)));
                            }
                        }
                    }
                }
                comps.sort_by_key(|c| c.0);
                let r = new(Expression::Compose { ty: nty, components: comps.into_iter().map(|c| c.1).collect() });
                let h0 = f.expressions.iter().nth(first).map(|(h, _)| h).expect("first");
                let mut out = naga::Block::new();
                out.push(Statement::Emit(naga::Range::new_from_bounds(h0, r)), Span::UNDEFINED);
                out.push(Statement::Return { value: Some(r) }, Span::UNDEFINED);
                *s = Statement::Block(out);
            }
            _ => {}
        }
    }
}

/// Replaces the vertex struct (same handle) and the types laid out around
/// it: arrays of it (stride) and structs holding those (offsets, span).
pub fn rewrite_types(m: &mut Module, vty: Handle<Type>, members: Vec<naga::StructMember>) -> Result<(), String> {
    let old = m.types[vty].clone();
    let span = 16 * members.len() as u32;
    let t = Type { name: old.name.clone(), inner: TypeInner::Struct { members, span } };
    if m.types.get(&t).is_some() {
        return Err("linked vertex struct already in the module".into());
    }
    m.types.replace(vty, t);
    let handles: Vec<Handle<Type>> = m.types.iter().map(|(h, _)| h).collect();
    let mut arrays = Vec::new();
    for &h in &handles {
        if let TypeInner::Array { base, size, .. } = m.types[h].inner
            && base == vty
        {
            let t = Type { name: m.types[h].name.clone(), inner: TypeInner::Array { base, size, stride: span } };
            arrays.push(h);
            if m.types[h] == t {
                continue;
            }
            if m.types.get(&t).is_some() {
                return Err("linked vertex array already in the module".into());
            }
            m.types.replace(h, t);
        }
    }
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(m.to_ctx()).map_err(|e| format!("layout: {e:?}"))?;
    for &h in &handles {
        let TypeInner::Struct { members, .. } = m.types[h].inner.clone() else { continue };
        if !members.iter().any(|mm| arrays.contains(&mm.ty)) {
            continue;
        }
        let (mut at, mut align) = (0u32, 1u32);
        let mut out = members.clone();
        for mm in out.iter_mut() {
            let l = &layouter[mm.ty];
            let a = l.alignment * 1u32;
            at = at.div_ceil(a) * a;
            mm.offset = at;
            at += l.size;
            align = align.max(a);
        }
        let span = at.div_ceil(align) * align;
        let t = Type { name: m.types[h].name.clone(), inner: TypeInner::Struct { members: out, span } };
        if m.types[h] == t {
            continue;
        }
        if m.types.get(&t).is_some() {
            return Err("linked output struct already in the module".into());
        }
        m.types.replace(h, t);
    }
    Ok(())
}

/// The member index if `e` is `output.vertices[i].member` of global `gv`
/// (`vertices`: the index of the vertex array in the output struct; the
/// primitive array's `indices` and `cull` members are left alone).
pub fn vertex_member(f: &naga::Function, gv: Handle<naga::GlobalVariable>, vertices: u32, e: Handle<Expression>) -> Option<(Handle<Expression>, u32)> {
    let Expression::AccessIndex { base, index } = f.expressions[e] else { return None };
    let b2 = match f.expressions[base] {
        Expression::Access { base, .. } | Expression::AccessIndex { base, .. } => base,
        _ => return None,
    };
    let Expression::AccessIndex { base: g, index: array } = f.expressions[b2] else { return None };
    (array == vertices && matches!(f.expressions[g], Expression::GlobalVariable(h) if h == gv)).then_some((base, index))
}

fn rewrite_function(f: &mut naga::Function, gv: Handle<naga::GlobalVariable>, vertices: u32, plans: &[Plan], pos: u32, vec4f: Handle<Type>) {
    // Member accesses first: their index in the new struct (pruned ones
    // point at the position, unused once their stores are gone).
    let handles: Vec<Handle<Expression>> = f.expressions.iter().map(|(h, _)| h).collect();
    let mut old_index = std::collections::HashMap::new();
    for h in handles {
        if let Some((_, i)) = vertex_member(f, gv, vertices, h) {
            old_index.insert(h, i);
            let ni = match plans.get(i as usize) {
                Some(Plan::Keep(k)) => *k,
                Some(Plan::Unpack(Some(a), _)) => *a,
                _ => pos,
            };
            if let Expression::AccessIndex { index, .. } = &mut f.expressions[h] {
                *index = ni;
            }
        }
    }
    let mut body = std::mem::take(&mut f.body);
    rewrite_block(f, &mut body, &old_index, plans, vec4f);
    f.body = body;
}

fn rewrite_block(f: &mut naga::Function, block: &mut naga::Block, old_index: &std::collections::HashMap<Handle<Expression>, u32>, plans: &[Plan], vec4f: Handle<Type>) {
    for s in block.iter_mut() {
        match s {
            Statement::Block(b) => rewrite_block(f, b, old_index, plans, vec4f),
            Statement::If { accept, reject, .. } => {
                rewrite_block(f, accept, old_index, plans, vec4f);
                rewrite_block(f, reject, old_index, plans, vec4f);
            }
            Statement::Switch { cases, .. } => {
                for c in cases.iter_mut() {
                    rewrite_block(f, &mut c.body, old_index, plans, vec4f);
                }
            }
            Statement::Loop { body, continuing, .. } => {
                rewrite_block(f, body, old_index, plans, vec4f);
                rewrite_block(f, continuing, old_index, plans, vec4f);
            }
            Statement::Store { pointer, value } => {
                let Some(&i) = old_index.get(pointer) else { continue };
                match plans.get(i as usize) {
                    Some(Plan::Prune) => *s = Statement::Block(naga::Block::new()),
                    Some(Plan::Unpack(a, b)) => {
                        if let Some(out) = unpack_store(f, (*pointer, *value), (*a, *b), vec4f) {
                            *s = Statement::Block(out);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

// ViceGripz: split out of `rewrite_block` for the repository's complexity
// limit (the same statements).

/// The statements that store an unpacked parameter: `(ptr, v)` the
/// original store, `(a, b)` the members for dwords 0-1's and 2-3's halves.
fn unpack_store(f: &mut naga::Function, (ptr, v): (Handle<Expression>, Handle<Expression>), (a, b): (Option<u32>, Option<u32>), vec4f: Handle<Type>) -> Option<naga::Block> {
    let Expression::AccessIndex { base, .. } = f.expressions[ptr] else { return None };
    let mut out = naga::Block::new();
    let first = f.expressions.len();
    let mut new = |e: Expression| f.expressions.append(e, Span::UNDEFINED);
    let half = |new: &mut dyn FnMut(Expression) -> Handle<Expression>, c: u32| {
        let x = new(Expression::AccessIndex { base: v, index: c });
        let u = new(Expression::As { expr: x, kind: ScalarKind::Uint, convert: None });
        new(Expression::Math { fun: MathFunction::Unpack2x16float, arg: u, arg1: None, arg2: None, arg3: None })
    };
    let mut stores = Vec::new();
    if a.is_some() {
        let (p, q) = (half(&mut new, 0), half(&mut new, 1));
        let c = new(Expression::Compose { ty: vec4f, components: vec![p, q] });
        stores.push((ptr, c));
    }
    if let Some(bi) = b {
        let (p, q) = (half(&mut new, 2), half(&mut new, 3));
        let c = new(Expression::Compose { ty: vec4f, components: vec![p, q] });
        let hp = new(Expression::AccessIndex { base, index: bi });
        stores.push((hp, c));
    }
    let last = f.expressions.len();
    if last > first {
        let h0 = f.expressions.iter().nth(first).map(|(h, _)| h).expect("first");
        let h1 = f.expressions.iter().nth(last - 1).map(|(h, _)| h).expect("last");
        out.push(Statement::Emit(naga::Range::new_from_bounds(h0, h1)), Span::UNDEFINED);
    }
    for (p, c) in stores {
        out.push(Statement::Store { pointer: p, value: c }, Span::UNDEFINED);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Module {
        naga::front::wgsl::parse_str(src).expect("wgsl")
    }

    fn validate(m: &Module) {
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(m).expect("linked module validates");
    }

    const VS: &str = "
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) p0: vec4<f32>, @location(1) h1: vec4<f32>, @location(2) p2: vec4<f32>, @location(3) p3: vec4<f32> }
@vertex fn main(@builtin(vertex_index) vi: u32) -> VsOut {
    var out_p0: vec4<f32>; var out_h1: vec4<f32>; var out_p2: vec4<f32>; var out_p3: vec4<f32>;
    out_p0 = vec4<f32>(f32(vi)); out_h1 = vec4<f32>(1.0, 2.0, 3.0, 4.0);
    out_p2 = vec4<f32>(bitcast<f32>(pack2x16float(vec2<f32>(5.0, 6.0))), bitcast<f32>(pack2x16float(vec2<f32>(7.0, 8.0))), bitcast<f32>(pack2x16float(vec2<f32>(9.0, 10.0))), bitcast<f32>(pack2x16float(vec2<f32>(11.0, 12.0))));
    out_p3 = vec4<f32>(0.5);
    if (vi == 7u) { return VsOut(vec4<f32>(0.0), out_p0, out_h1, out_p2, out_p3); }
    return VsOut(vec4<f32>(1.0), out_p0, out_h1, out_p2, out_p3);
}";

    const PS: &str = "
@fragment fn main(@location(0) @interpolate(flat) in0: vec4<f32>, @location(1) inh1: vec4<f32>, @location(2) inh2: vec4<f32>, @location(18) @interpolate(linear, centroid) inh18: vec4<f32>) -> @location(0) vec4<f32> {
    return in0 + inh1 + inh2 + inh18;
}";

    #[test]
    fn vertex_pair_links() {
        let (vs, ps) = (parse(VS), parse(PS));
        assert!(!interface_errors(&vs, &ps).expect("checks").is_empty());
        let (linked, r) = link(&vs, &ps).expect("links");
        validate(&linked);
        assert_eq!((r.kept, r.pruned, r.unpacked, r.added), (vec![0, 1], vec![3], vec![2], vec![18]));
        assert_eq!(interface_errors(&linked, &ps).expect("checks"), Vec::<String>::new());
        assert_eq!(outputs(&linked).expect("outputs"), vec![(0, "p0".into()), (1, "h1".into()), (2, "h2".into()), (18, "h18".into())]);
        // The pixel side's qualifiers, on kept and added locations.
        let (_, ty) = vertex_struct(&linked).expect("struct");
        let TypeInner::Struct { members, .. } = &linked.types[ty].inner else { panic!("struct") };
        let q: Vec<_> = members.iter().filter_map(|m| match m.binding {
            Some(Binding::Location { location, interpolation, sampling, .. }) => Some((location, interpolation, sampling)),
            _ => None,
        }).collect();
        assert_eq!(q[0].1, Some(naga::Interpolation::Flat));
        assert_eq!(q[3], (18, Some(naga::Interpolation::Linear), Some(naga::Sampling::Centroid)));
        // A pixel program reading a compressed export as f32 fails.
        let bad = parse("@fragment fn main(@location(1) in1: vec4<f32>) -> @location(0) vec4<f32> { return in1; }");
        assert!(link(&vs, &bad).is_err());
    }

}

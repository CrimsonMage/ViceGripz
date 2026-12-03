//! Copied from 6StarWarrant's shader lab (the user's own code), `crates/lab/src/pullvs.rs`
//! at commit 0a0a63e of its `gaps` branch (unchanged since 0d8043e), naga 30 only. Kept as the lab wrote it so it
//! can be compared with the lab's copy; ViceGripz's changes are marked `ViceGripz:`.
//!
//! The pull vertex shader of the compute form (README, contract 10), built
//! directly as a naga module. Self-contained: depends on naga and `link.rs`
//! only (no WGSL text), so 6SW and ViceGripz can copy the two files.
//!
//! A mesh program over the device's mesh limits runs as a compute shader
//! that writes, per workgroup, a dump record of `stride` u32 words at
//! group 0, binding 0 (`mesh_dump`):
//! - `mv` vertex records of `4 + 4 * locations.len()` words: the position
//!   (four f32 bit patterns), then four words per parameter location in
//!   `locations` order;
//! - `mp` primitive records of four words: three vertex indices and a cull
//!   flag (non-zero: culled);
//! - the vertex count and the primitive count.
//!
//! This vertex shader draws it with a non-indexed `draw(3 * groups * mp)`:
//! vertex `3 t + c` is corner `c` of primitive `t % mp` of workgroup
//! `t / mp`. A primitive that is culled, at or past the primitive count, or
//! names a vertex at or past the vertex count gets the same position at all
//! three corners (no fragments).
//!
//! Outputs: the position, then per location the linker's action (`link::plan`
//! on the mesh module's outputs and the pixel module): kept as written
//! (`p{n}`, or `h{n}` for a compressed export), pruned, or unpacked to halves
//! (`h{n}` from dwords 0-1, `h{n+16}` at location n + 16 from dwords 2-3), so
//! the compute form presents the same pixel inputs as the linked mesh form.
//! Every location takes the pixel input's interpolation and sampling (flat,
//! linear, perspective; center, centroid, sample), as wgpu requires; with
//! no pixel module, perspective and center.

use super::link::{self, Action};
use naga::{AddressSpace, ArraySize, Binding, BinaryOperator, BuiltIn, Expression, Function, FunctionArgument, FunctionResult, GlobalVariable, Handle, Interpolation, Literal, MathFunction, Module, ResourceBinding, Sampling, Scalar, ScalarKind, Span, Statement, StorageAccess, StructMember, Type, TypeInner, VectorSize};

/// The dump layout of one mesh program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Maximum vertices and primitives per workgroup.
    pub mv: u32,
    pub mp: u32,
    /// Parameter locations, in dump order.
    pub locations: Vec<u32>,
    /// Locations exported compressed (mesh output member `h{n}`).
    pub packed: Vec<u32>,
}

impl Layout {
    /// The layout of a mesh module (its vertex output struct and limits).
    pub fn of(module: &Module) -> Option<Layout> {
        let e = module.entry_points.iter().find(|e| e.stage == naga::ShaderStage::Mesh)?;
        let info = e.mesh_info.as_ref()?;
        let TypeInner::Struct { members, .. } = &module.types[info.vertex_output_type].inner else { return None };
        let loc = |m: &StructMember| match m.binding {
            Some(Binding::Location { location, .. }) => Some(location),
            _ => None,
        };
        let locations = members.iter().filter_map(loc).collect();
        let packed = members.iter().filter(|m| m.name.as_deref().is_some_and(|n| n.starts_with('h'))).filter_map(loc).collect();
        Some(Layout { mv: info.max_vertices, mp: info.max_primitives, locations, packed })
    }
    /// Words per vertex record.
    pub fn vs(&self) -> u32 {
        4 + 4 * self.locations.len() as u32
    }
    /// Offset of the primitive records.
    pub fn pbase(&self) -> u32 {
        self.mv * self.vs()
    }
    /// Offset of the two counts.
    pub fn cbase(&self) -> u32 {
        self.pbase() + self.mp * 4
    }
    /// Words per workgroup.
    pub fn stride(&self) -> u32 {
        self.cbase() + 2
    }
    /// The outputs as `link::plan` takes them (`p{n}` / `h{n}`).
    pub fn outputs(&self) -> Vec<(u32, String)> {
        self.locations.iter().map(|l| (*l, format!("{}{l}", if self.packed.contains(l) { "h" } else { "p" }))).collect()
    }
}

/// Appends expressions and emits the non-constant ones in ranges.
struct B<'a> {
    f: &'a mut Function,
    open: Option<Handle<Expression>>,
}

impl B<'_> {
    fn e(&mut self, e: Expression) -> Handle<Expression> {
        let pre = e.needs_pre_emit();
        if pre {
            self.flush();
        }
        let h = self.f.expressions.append(e, Span::UNDEFINED);
        if !pre && self.open.is_none() {
            self.open = Some(h);
        }
        h
    }
    fn flush(&mut self) {
        if let Some(first) = self.open.take() {
            let last = self.f.expressions.iter().last().map(|(h, _)| h).expect("expression");
            self.f.body.push(Statement::Emit(naga::Range::new_from_bounds(first, last)), Span::UNDEFINED);
        }
    }
    fn u(&mut self, v: u32) -> Handle<Expression> {
        self.e(Expression::Literal(Literal::U32(v)))
    }
    fn bin(&mut self, op: BinaryOperator, a: Handle<Expression>, b: Handle<Expression>) -> Handle<Expression> {
        self.e(Expression::Binary { op, left: a, right: b })
    }
    fn math(&mut self, fun: MathFunction, a: Handle<Expression>, b: Option<Handle<Expression>>) -> Handle<Expression> {
        self.e(Expression::Math { fun, arg: a, arg1: b, arg2: None, arg3: None })
    }
    fn select(&mut self, cond: Handle<Expression>, accept: Handle<Expression>, reject: Handle<Expression>) -> Handle<Expression> {
        self.e(Expression::Select { condition: cond, accept, reject })
    }
}

/// The pull vertex shader for `lay`: `plan` from `link::plan(&lay.outputs(),
/// ps)` (None: every location kept), qualifiers from pixel module `ps`.
/// Validated before it is returned.
pub fn build(lay: &Layout, plan: Option<&[(u32, Action)]>, ps: Option<&Module>) -> Result<Module, String> {
    build_with(lay, plan, ps, None)
}

/// The pull vertex shader for a semantic plan (`linksem::plan` on
/// `lay.outputs()`-ordered mesh outputs): output j at `sem[j].location`,
/// each component from its dump word or half, 0.0 where none.
pub fn build_semantic(lay: &Layout, sem: &[super::linksem::Out]) -> Result<Module, String> {
    build_with(lay, None, None, Some(sem))
}

/// One output's value: four f32 words, two words of halves, or per
/// component a word (f32 bits), a half of a word, or 0.0.
enum Source {
    F32(u32),
    Halves(u32),
    Comps([Option<(u32, Option<bool>)>; 4]),
}

fn build_with(lay: &Layout, plan: Option<&[(u32, Action)]>, ps: Option<&Module>, sem: Option<&[super::linksem::Out]>) -> Result<Module, String> {
    if lay.mv == 0 || lay.mp == 0 {
        return Err("empty dump layout".into());
    }
    let ins = match ps {
        Some(p) => link::input_bindings(p)?,
        None => Vec::new(),
    };
    let quals = |l: u32| -> (Option<Interpolation>, Option<Sampling>) {
        match ins.iter().find(|(loc, _, _)| *loc == l) {
            Some((_, _, Binding::Location { interpolation, sampling, .. })) => (*interpolation, *sampling),
            _ => (Some(Interpolation::Perspective), Some(Sampling::Center)),
        }
    };
    let action = |k: usize| plan.and_then(|p| p.get(k)).map_or(Action::Keep, |a| a.1);
    let mut m = Module::default();
    let ty = |m: &mut Module, inner: TypeInner| m.types.insert(Type { name: None, inner }, Span::UNDEFINED);
    let (u32s, f32s) = (Scalar::U32, Scalar::F32);
    let t_u32 = ty(&mut m, TypeInner::Scalar(u32s));
    let t_vec4 = ty(&mut m, TypeInner::Vector { size: VectorSize::Quad, scalar: f32s });
    let t_arr = ty(&mut m, TypeInner::Array { base: t_u32, size: ArraySize::Dynamic, stride: 4 });
    // ViceGripz: the members and the record values split out (below).
    let (members, sources) = output_members(lay, &action, &quals, sem, t_vec4);
    let span = 16 * members.len() as u32;
    let t_out = m.types.insert(Type { name: Some("PullOut".into()), inner: TypeInner::Struct { members, span } }, Span::UNDEFINED);
    let dump = m.global_variables.append(
        GlobalVariable { name: Some("mesh_dump".into()), space: AddressSpace::Storage { access: StorageAccess::LOAD }, binding: Some(ResourceBinding { group: 0, binding: 0 }), ty: t_arr, init: None, memory_decorations: Default::default() },
        Span::UNDEFINED,
    );
    let mut f = Function { name: Some("main".into()), ..Default::default() };
    f.arguments.push(FunctionArgument { name: Some("vertex_index".into()), ty: t_u32, binding: Some(Binding::BuiltIn(BuiltIn::VertexIndex)) });
    f.result = Some(FunctionResult { ty: t_out, binding: None });
    let mut b = B { f: &mut f, open: None };
    use BinaryOperator as O;
    let g_dump = b.e(Expression::GlobalVariable(dump));
    let word = |b: &mut B, i: Handle<Expression>| {
        let p = b.e(Expression::Access { base: g_dump, index: i });
        b.e(Expression::Load { pointer: p })
    };
    let vi = b.e(Expression::FunctionArgument(0));
    let (c3, c4, c1, c2) = (b.u(3), b.u(4), b.u(1), b.u(2));
    let (cmp, cstride, cpbase, ccbase, cmv, clast, cvs) = (b.u(lay.mp), b.u(lay.stride()), b.u(lay.pbase()), b.u(lay.cbase()), b.u(lay.mv), b.u(lay.mv - 1), b.u(lay.vs()));
    let (c0,) = (b.u(0),);
    let tri = b.bin(O::Divide, vi, c3);
    let t3 = b.bin(O::Multiply, tri, c3);
    let corner = b.bin(O::Subtract, vi, t3);
    let g = b.bin(O::Divide, tri, cmp);
    let gm = b.bin(O::Multiply, g, cmp);
    let p = b.bin(O::Subtract, tri, gm);
    let db = b.bin(O::Multiply, g, cstride);
    let p4 = b.bin(O::Multiply, p, c4);
    let dbp = b.bin(O::Add, db, cpbase);
    let pb = b.bin(O::Add, dbp, p4);
    let i0 = word(&mut b, pb);
    let pb1 = b.bin(O::Add, pb, c1);
    let i1 = word(&mut b, pb1);
    let pb2 = b.bin(O::Add, pb, c2);
    let i2 = word(&mut b, pb2);
    let cb = b.bin(O::Add, db, ccbase);
    let vc = word(&mut b, cb);
    let vcount = b.math(MathFunction::Min, vc, Some(cmv));
    let cb1 = b.bin(O::Add, cb, c1);
    let pcount = word(&mut b, cb1);
    let pb3 = b.bin(O::Add, pb, c3);
    let cull = word(&mut b, pb3);
    let culled = b.bin(O::NotEqual, cull, c0);
    let past = b.bin(O::GreaterEqual, p, pcount);
    let m12 = b.math(MathFunction::Max, i1, Some(i2));
    let m012 = b.math(MathFunction::Max, i0, Some(m12));
    let bad = b.bin(O::GreaterEqual, m012, vcount);
    let s1 = b.bin(O::LogicalOr, culled, past);
    let skip = b.bin(O::LogicalOr, s1, bad);
    let is1 = b.bin(O::Equal, corner, c1);
    let is0 = b.bin(O::Equal, corner, c0);
    let v12 = b.select(is1, i1, i2);
    let vsel = b.select(is0, i0, v12);
    let vmin = b.math(MathFunction::Min, vsel, Some(clast));
    let vmul = b.bin(O::Multiply, vmin, cvs);
    let vb = b.bin(O::Add, db, vmul);
    let at = |b: &mut B, w: u32| {
        let c = b.u(w);
        let i = b.bin(O::Add, vb, c);
        word(b, i)
    };
    let mut comps = Vec::new();
    for (k, src) in sources.iter().enumerate() {
        let v = source_value(&mut b, &at, src, t_vec4);
        if k == 0 {
            // The position: a degenerate point for skipped primitives.
            let (z, one) = (b.e(Expression::Literal(Literal::F32(0.0))), b.e(Expression::Literal(Literal::F32(1.0))));
            let still = b.e(Expression::Compose { ty: t_vec4, components: vec![z, z, z, one] });
            comps.push(b.select(skip, still, v));
        } else {
            comps.push(v);
        }
    }
    let r = b.e(Expression::Compose { ty: t_out, components: comps });
    b.flush();
    f.body.push(Statement::Return { value: Some(r) }, Span::UNDEFINED);
    m.entry_points.push(naga::EntryPoint { name: "main".into(), stage: naga::ShaderStage::Vertex, early_depth_test: None, workgroup_size: [0; 3], workgroup_size_overrides: None, function: f, mesh_info: None, task_payload: None, incoming_ray_payload: None });
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&m).map_err(|e| format!("pull VS: {e:?}"))?;
    Ok(m)
}

// ViceGripz: `output_members` and `source_value` split out of `build_with`
// for the repository's complexity limit (the same statements, in the same
// order; `member`'s unused `mut` dropped).

/// The output members (the position first) and, per member, where its
/// value comes from in the vertex record.
fn output_members(lay: &Layout, action: &dyn Fn(usize) -> Action, quals: &dyn Fn(u32) -> (Option<Interpolation>, Option<Sampling>), sem: Option<&[super::linksem::Out]>, t_vec4: Handle<Type>) -> (Vec<StructMember>, Vec<Source>) {
    // Output members, and per member where its value comes from: (word
    // offset in the vertex record, unpacked halves).
    let mut members = vec![StructMember { name: Some("pos".into()), ty: t_vec4, binding: Some(Binding::BuiltIn(BuiltIn::Position { invariant: false })), offset: 0 }];
    let mut sources: Vec<Source> = vec![Source::F32(0)];
    let member = |members: &mut Vec<StructMember>, name: String, loc: u32| {
        let (interpolation, sampling) = quals(loc);
        let offset = 16 * members.len() as u32;
        members.push(StructMember { name: Some(name), ty: t_vec4, binding: Some(Binding::Location { location: loc, interpolation, sampling, blend_src: None, per_primitive: false }), offset });
    };
    for o in sem.unwrap_or(&[]) {
        let offset = 16 * members.len() as u32;
        members.push(StructMember { name: Some(format!("l{}", o.location)), ty: t_vec4, binding: Some(o.binding.clone()), offset });
        sources.push(Source::Comps(o.comps.map(|c| c.map(|c| match c {
            super::linksem::Src::Comp { member, c } => (4 + 4 * member as u32 + c, None),
            super::linksem::Src::Half { member, dword, high } => (4 + 4 * member as u32 + dword, Some(high)),
        }))));
    }
    for (k, loc) in lay.locations.iter().enumerate() {
        if sem.is_some() {
            break;
        }
        let at = 4 + 4 * k as u32;
        match action(k) {
            Action::Keep => {
                member(&mut members, format!("{}{loc}", if lay.packed.contains(loc) { "h" } else { "p" }), *loc);
                sources.push(Source::F32(at));
            }
            Action::Prune => {}
            Action::Unpack { lo, hi } => {
                if lo {
                    member(&mut members, format!("h{loc}"), *loc);
                    sources.push(Source::Halves(at));
                }
                if hi {
                    member(&mut members, format!("h{}", loc + 16), loc + 16);
                    sources.push(Source::Halves(at + 2));
                }
            }
        }
    }
    (members, sources)
}

/// One output's value from the vertex record (`at` reads a word of it).
fn source_value(b: &mut B<'_>, at: &dyn Fn(&mut B, u32) -> Handle<Expression>, src: &Source, t_vec4: Handle<Type>) -> Handle<Expression> {
    match *src {
        Source::Halves(w) => {
            let mut hv = Vec::new();
            for d in 0..2 {
                let x = at(b, w + d);
                hv.push(b.math(MathFunction::Unpack2x16float, x, None));
            }
            b.e(Expression::Compose { ty: t_vec4, components: hv })
        }
        Source::F32(w) => {
            let mut fv = Vec::new();
            for d in 0..4 {
                let x = at(b, w + d);
                fv.push(b.e(Expression::As { expr: x, kind: ScalarKind::Float, convert: None }));
            }
            b.e(Expression::Compose { ty: t_vec4, components: fv })
        }
        Source::Comps(cs) => {
            let mut fv = Vec::new();
            for c in cs {
                fv.push(match c {
                    Some((w, None)) => {
                        let x = at(b, w);
                        b.e(Expression::As { expr: x, kind: ScalarKind::Float, convert: None })
                    }
                    Some((w, Some(high))) => {
                        let x = at(b, w);
                        let h = b.math(MathFunction::Unpack2x16float, x, None);
                        b.e(Expression::AccessIndex { base: h, index: u32::from(high) })
                    }
                    None => b.e(Expression::Literal(Literal::F32(0.0))),
                });
            }
            b.e(Expression::Compose { ty: t_vec4, components: fv })
        }
    }
}

/// Links the compute form of mesh module `ms` to pixel module `ps`: the
/// pull vertex shader under the linker's plan, with the pixel side's
/// qualifiers.
pub fn build_linked(ms: &Module, ps: &Module) -> Result<Module, String> {
    let lay = Layout::of(ms).ok_or("no mesh entry point")?;
    // Packs with signature names: by semantic, at the pixel locations
    // (`link::link`); see `build_linked_pair` for the renumbered form.
    if let Some(sem) = super::linksem::plan(&link::outputs(ms)?, ps, false)? {
        return build_semantic(&lay, &sem);
    }
    let plan = link::plan(&lay.outputs(), ps)?;
    build(&lay, Some(&plan), Some(ps))
}

/// The pull vertex shader matching `linksem::link_pair` (dense locations).
pub fn build_linked_pair(ms: &Module, ps: &Module) -> Result<Module, String> {
    let lay = Layout::of(ms).ok_or("no mesh entry point")?;
    let sem = super::linksem::plan(&link::outputs(ms)?, ps, true)?.ok_or("modules without signature names")?;
    build_semantic(&lay, &sem)
}

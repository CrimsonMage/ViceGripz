//! What each binding of a translated program is fed, and why: the
//! emulation of the title's root signature and descriptor tables.
//!
//! The console hands a program its resources through user-data registers
//! (root constants, root views, descriptor table pointers); the shader
//! lab records for each binding where it arrives (`index.rs`, [`Source`]),
//! its D3D class, register, space and stride. The table offsets differ
//! from program to program (the title's root signatures differ), so a
//! binding is recognised by what it is, in this order (each rule's
//! evidence in the notes, `notes-title.md`):
//!
//! | rule | fed |
//! | --- | --- |
//! | the root constants (`c`) | [`Feed::UserData`]: zeros: `user_data[14]` (the draw's material record's byte offset in the pool) 0, `user_data[13]` (bit 28: an instance list) 0 |
//! | a root view (`r`) of the mesh program | [`Feed::VertexBlock`]: the archive's vertex block (6StarWarrant, `world-frame.md`) |
//! | a mesh program's buffer whose word 0 it masks with `0x1ffff` | [`Feed::MeshletGroup`]: the archive's meshlet group (its head counts the meshlets in those bits, `mesh.rs`) |
//! | `b0` space 1 | [`Feed::Camera`]: the 480-byte camera (6StarWarrant, `camera.md`) |
//! | `b4` space 2 | [`Feed::Material`]: the material's constants, rebuilt from its value parameters by offset |
//! | a view of 288-byte records in space 1 in the draw's table (`ud` 9, at an offset each root signature puts elsewhere) | [`Feed::Material`]: the same constants read as a structured buffer (6StarWarrant: the decal programs take their alpha's scale and power from it) |
//! | a binding the lab's roles (`roles.rs`, packs from `meta_version` 2) name placement records: this frame's, 64 bytes laid out as turn columns; the last frame's, 64 bytes (the same array a frame older, whatever layout the lab states) | [`Feed::Placements`]: the placement's record as the archive's instance lists hold it (`camera::placement_record`, read off `MS_VS_TransformD`'s batched form); this frame's records laid out otherwise: [`Feed::Zero`] |
//! | a binding the roles name an instance list (whatever size of record it indexes) | [`Feed::InstanceList`]: every word `0xFFFF0000`, record 0 at full cross-fade and distance fade (6StarWarrant: the culling writes `record \| crossfade << 16 \| distance fade << 24`; this path draws one placement a draw) |
//! | a binding the roles name one placement's pair of matrices | [`Feed::Transforms`] (below) |
//! | in packs without roles: `t244` or `t245` space 1, 64-byte records; `t246` space 1, 4-byte words | [`Feed::Placements`]; [`Feed::InstanceList`] (the registers of `prop_batch`'s batched program, where they were read; other batched programs put them elsewhere) |
//! | a view of 64-byte records in space 1 | [`Feed::Transforms`]: two row-vector matrices, this frame's and the last, model to camera-relative world (read off `MS_VS_TransformD`) |
//! | the raw view at `Table { ud: 8, offset: 2752 }` (the shared table's slot 86) | [`Feed::MaterialRecord`]: the title's material pool, here the draw's material's record alone: a heap index a table place (low 27 bits), ended by a zero word (6StarWarrant, from its captures) |
//! | the 96-byte records at `Table { ud: 8, offset: 1536 }` | [`Feed::UvTransforms`]: identity coordinate transforms (**inferred**) |
//! | a mesh program's 8-byte records at `Table { ud: 8, offset: 2336 }` | [`Feed::TintRows`]: the placement's palette row (`tintValue`; the record's word 0 as a float picks the tint palette's row, read off `MS_VS_TransformD`) |
//! | any other buffer | [`Feed::Zero`]: zeros (**untraced**) |
//! | a texture in a table | [`Feed::BlankTexture`] (**untraced**) |
//! | a sampler stated in the program | [`Feed::Sampler`]: its four words decoded (RDNA 2 ISA, "Image Sampler Definition") |
//! | a heap of textures | [`Feed::MaterialTextures`]: element `k` the texture at the material's table place `k` |
//! | a heap of samplers | [`Feed::DefaultSamplers`]: every element one trilinear, wrapping sampler (**untraced**) |
//! | a heap of buffers | [`Feed::Zero`] in every element (**untraced**) |
//! | the heap remap table (`HeapRemap`, the lab's contract 11) | [`Feed::HeapRemap`]: each title heap slot this path fills its own element (the material's heap indices are already this path's elements), 0 at every other slot |
//! | the heap buffers' strides (`HeapViewInfo`, contract 11 from 0a0a63e) | [`Feed::HeapViewInfo`]: 0 for every compact slot (each heap buffer element bound is the zero buffer, not structured) |
//! | the choice arrays' option strides (`ChoiceViewInfo`, group 1) | [`Feed::ChoiceViewInfo`]: per option the stride of the table view it names, as the program records that view (0 where it does not) |
//! | a binding the roles name the program's code words (`meta_version` 3) | [`Feed::CodeWords`]: the program's own constant tables, out of `code.pack` (a pair whose words the pack lacks is refused) |
//! | a descriptor table's words (the lab's contract 9) | [`Feed::DescriptorTable`]: the T#, V# and S# words of what is bound at each table offset and heap element (`descriptors.rs`) |

use naga::{BinaryOperator, Expression, Literal, Module};

use super::bindings::{Shape, Slot};
use super::index::{Binding, Labels, Source};
use super::roles::{Kind, RECORD_BYTES};

/// Bytes of the zeros fed to an untraced buffer: past the largest
/// constant index the translated programs read (a robust read past a
/// buffer's end gives zero or a clamped element in any case).
pub const ZERO_BYTES: u64 = 64 << 10;

/// What a binding is fed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    UserData,
    VertexBlock,
    MeshletGroup,
    Camera,
    Material,
    Transforms,
    /// The placement's batch record, in its draw's slot.
    Placements,
    /// A batch's instance list: one placement at full fade.
    InstanceList,
    /// The placement's palette record, in its draw's slot.
    TintRows,
    MaterialRecord,
    UvTransforms,
    ViewInfo,
    /// The lab's loop-cap diagnostic (`LAB_LOOP_CAP` snapshots): word 0
    /// the capped loop's header offset + 1, word 1 its capped hits.
    LoopReport,
    /// The positions a mesh program writes, copied (`capture.rs`).
    Capture,
    Zero,
    BlankTexture,
    Sampler { words: [u32; 4] },
    MaterialTextures,
    DefaultSamplers,
    /// The console's descriptor words of a table or heap (contract 9),
    /// built for what this path binds there (`descriptors.rs`).
    DescriptorTable,
    /// The lab's heap remap table (contract 11): per title heap slot, the
    /// element of the heap arrays bound there (`resources::heap_remap`).
    HeapRemap,
    /// The structured strides of the heap's buffers per compact slot
    /// (contract 11 from 0a0a63e, `heap_view_info`): all 0, as every heap
    /// buffer element this path binds is the zero buffer, not structured
    /// (`resources::Shared::heap_view_info`).
    HeapViewInfo,
    /// The strides of a descriptor-choice array's options (contract 11
    /// from 0a0a63e, `choice_view_info`, group 1):
    /// `index::Program::choice_strides`, in the bound's `words`.
    ChoiceViewInfo,
    /// The program's own constant tables, out of the pack's `code.pack`
    /// (`roles.rs`, `Kind::CodeWords`), in the bound's `words`.
    CodeWords,
    /// A compute form's dump (`computeform.rs`), in a group of its own
    /// (`computeform::DUMP_GROUP`): the draw's region of the dump buffer,
    /// written by the compute program and read by the pull vertex program.
    Dump,
}

impl Feed {
    /// Whether the feed is a view of the draw's slot, bound at a dynamic
    /// offset per draw.
    pub fn per_draw(self) -> bool {
        matches!(self, Feed::Transforms | Feed::Placements | Feed::TintRows)
    }

    /// Whether the feed is a guess or nothing at all (listed as such in
    /// the run's report).
    pub fn untraced(self) -> bool {
        matches!(self, Feed::UvTransforms | Feed::Zero | Feed::BlankTexture | Feed::DefaultSamplers)
    }
}

/// Where the title's material pool arrives (a raw view in the shared
/// table, slot 86): a draw's material record at `user_data[14]`.
const MATERIAL_POOL: Source = Source::Table { ud: 8, offset: 2752 };
/// Where the coordinate transforms' table arrives.
const UV_TRANSFORMS: Source = Source::Table { ud: 8, offset: 1536 };
/// The registers of a batched prop's placements (this frame's, the
/// last's) and its instance list in `prop_batch`'s batched program
/// (6StarWarrant's ground placement trace), for packs without roles.
const BATCH_PLACEMENTS: u32 = 244;
const BATCH_PLACEMENTS_LAST: u32 = 245;
const BATCH_INSTANCES: u32 = 246;
/// The user-data register of the draw's own table.
const DRAW_TABLE: u32 = 9;
/// The stride of a view of the material's constants.
const MATERIAL_STRIDE: u32 = super::resources::MATERIAL_BYTES as u32;
/// Where a mesh program's palette records arrive.
const TINT_ROWS: Source = Source::Table { ud: 8, offset: 2336 };

/// The binding (group 1) of the lab's loop report, where a program
/// declares one.
pub const LOOP_REPORT_BINDING: u32 = 1;

/// The stage a binding belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The mesh program, or its compute form.
    Mesh,
    Pixel,
    /// A compute form's pull vertex program (`computeform.rs`).
    Vertex,
}

/// The binding numbers of the storage buffers `module` reads word 0 of
/// and masks with `0x1ffff`: what a mesh program does with its meshlet
/// group's head (the meshlet count is its low 17 bits).
pub fn masked_heads(module: &Module) -> Vec<u32> {
    let mut out = Vec::new();
    // A compute form keeps the mesh body in a function of its own.
    let functions = module.entry_points.iter().map(|e| &e.function).chain(module.functions.iter().map(|(_, f)| f));
    for function in functions {
        let expressions = &function.expressions;
        for (_, expression) in expressions.iter() {
            let Expression::Binary { op: BinaryOperator::And, left, right } = *expression else { continue };
            let (load, mask) = match (&expressions[left], &expressions[right]) {
                (_, Expression::Literal(Literal::U32(m))) => (left, *m),
                (Expression::Literal(Literal::U32(m)), _) => (right, *m),
                _ => continue,
            };
            if mask != 0x1_ffff {
                continue;
            }
            if let Some(binding) = word_zero_of(module, expressions, load) {
                out.push(binding);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The binding whose word 0 `expression` loads, if it is such a load.
fn word_zero_of(module: &Module, expressions: &naga::Arena<Expression>, expression: naga::Handle<Expression>) -> Option<u32> {
    let Expression::Load { pointer } = expressions[expression] else { return None };
    let base = match expressions[pointer] {
        Expression::AccessIndex { base, index: 0 } => base,
        Expression::Access { base, index } if matches!(expressions[index], Expression::Literal(Literal::U32(0) | Literal::I32(0))) => base,
        _ => return None,
    };
    let Expression::GlobalVariable(global) = expressions[base] else { return None };
    module.global_variables[global].binding.as_ref().map(|b| b.binding)
}

/// What the binding `slot` of a program of `stage` is fed, given the
/// lab's record of it (`None` where the lab lists none: `view_info`), how
/// its bindings are told apart and the bindings that hold a meshlet
/// group's head.
pub fn feed(stage: Stage, slot: &Slot, recorded: Option<&Binding>, labels: Labels, meshlet_heads: &[u32]) -> Feed {
    if slot.count.is_some() {
        // A heap is indexed by the material's words; any other array is
        // the lab's choice between two table views met at a merge.
        let heap = recorded.is_none_or(|b| matches!(b.source(), Source::Heap { .. }));
        return match slot.shape {
            Shape::Texture { .. } if heap => Feed::MaterialTextures,
            Shape::Texture { .. } | Shape::StorageTexture { .. } => Feed::BlankTexture,
            Shape::Sampler { .. } => Feed::DefaultSamplers,
            Shape::Buffer { .. } => Feed::Zero,
        };
    }
    if matches!(labels, Labels::Role(Some(role)) if role.role == Kind::CodeWords) {
        return Feed::CodeWords;
    }
    let Some(binding) = recorded else {
        return match (slot.group, slot.binding, slot.shape) {
            (1, LOOP_REPORT_BINDING, Shape::Buffer { writable: true }) => Feed::LoopReport,
            (1, super::capture::CAPTURE_BINDING, Shape::Buffer { writable: true }) => Feed::Capture,
            (0, super::room::ROOM_RECORD_BINDING, Shape::Buffer { writable: false }) => Feed::TintRows,
            (1, _, _) => Feed::ViewInfo,
            _ => Feed::Zero,
        };
    };
    if binding.descriptor_table.is_some() {
        return Feed::DescriptorTable;
    }
    match slot.shape {
        Shape::Buffer { .. } => placement_feed(labels).unwrap_or_else(|| buffer_feed(stage, slot, binding, labels, meshlet_heads)),
        Shape::Sampler { .. } => match binding.source() {
            Source::Sampler { words } => Feed::Sampler { words },
            _ => Feed::DefaultSamplers,
        },
        Shape::Texture { .. } | Shape::StorageTexture { .. } => Feed::BlankTexture,
    }
}

/// The feed of a binding the lab's roles name a placement buffer.
fn placement_feed(labels: Labels) -> Option<Feed> {
    let Labels::Role(Some(role)) = labels else { return None };
    match role.role {
        Kind::RecordsCurrent if role.records_as_written() => Some(Feed::Placements),
        // The last frame's records are the same array a frame older (the
        // title copies it whole), so laid out as this frame's even where
        // the program only differences them (the lab's layout `unknown`).
        Kind::RecordsPrevious if role.stride == Some(RECORD_BYTES) => Some(Feed::Placements),
        // Records this path does not write as the program reads them.
        Kind::RecordsCurrent | Kind::RecordsPrevious => Some(Feed::Zero),
        // Record 0 at full fade, whatever size of record the list indexes.
        Kind::InstanceList => Some(Feed::InstanceList),
        Kind::SinglePlacementPair => Some(Feed::Transforms),
        _ => None,
    }
}

fn buffer_feed(stage: Stage, slot: &Slot, binding: &Binding, labels: Labels, meshlet_heads: &[u32]) -> Feed {
    let space = binding.space.unwrap_or(u32::MAX);
    let by_register = labels == Labels::Registers;
    match (binding.class.as_str(), binding.register, space, binding.stride) {
        // The lab's loop report, named by its key in packs that list it.
        _ if binding.key_text == "LoopReport" => Feed::LoopReport,
        _ if binding.key_text == "HeapRemap" => Feed::HeapRemap,
        _ if binding.key_text == "HeapViewInfo" => Feed::HeapViewInfo,
        _ if binding.key_text == "ChoiceViewInfo" => Feed::ChoiceViewInfo,
        ("c", ..) => Feed::UserData,
        ("r", ..) if stage == Stage::Mesh => Feed::VertexBlock,
        _ if stage == Stage::Mesh && meshlet_heads.contains(&slot.binding) => Feed::MeshletGroup,
        ("b", Some(0), 1, _) => Feed::Camera,
        ("b", Some(4), 2, _) => Feed::Material,
        ("t", _, 1, MATERIAL_STRIDE) if matches!(binding.source(), Source::Table { ud: DRAW_TABLE, .. }) => Feed::Material,
        ("t", Some(BATCH_PLACEMENTS | BATCH_PLACEMENTS_LAST), 1, 64) if by_register => Feed::Placements,
        ("t", Some(BATCH_INSTANCES), 1, 4) if by_register => Feed::InstanceList,
        ("t", _, 1, 64) => Feed::Transforms,
        ("t", _, 0, 1) if binding.source() == MATERIAL_POOL => Feed::MaterialRecord,
        ("t", _, 0, 96) if binding.source() == UV_TRANSFORMS => Feed::UvTransforms,
        ("t", _, 0, 8) if stage == Stage::Mesh && binding.source() == TINT_ROWS => Feed::TintRows,
        _ => Feed::Zero,
    }
}

/// A sampler as the console's four sampler words state it (RDNA 2 ISA,
/// table "Image Sampler Definition"): clamp modes in bits 0-8, the
/// comparison in bits 12-14, the largest anisotropy in bits 9-11, the
/// magnification, minification and mip filters in bits 84-85, 86-87 and
/// 90-91, the border colour's type in bits 126-127.
pub fn sampler_descriptor(words: [u32; 4], comparison: bool) -> eframe::egui_wgpu::wgpu::SamplerDescriptor<'static> {
    use eframe::egui_wgpu::wgpu::{AddressMode, CompareFunction, FilterMode, MipmapFilterMode, SamplerBorderColor};
    let address = |mode: u32| match mode {
        0 => AddressMode::Repeat,
        1 | 3 | 5 | 7 => AddressMode::MirrorRepeat,
        6 => AddressMode::ClampToBorder,
        _ => AddressMode::ClampToEdge,
    };
    let filter = |f: u32| if f == 0 || f == 2 { FilterMode::Nearest } else { FilterMode::Linear };
    let compare = [CompareFunction::Never, CompareFunction::Less, CompareFunction::Equal, CompareFunction::LessEqual, CompareFunction::Greater, CompareFunction::NotEqual, CompareFunction::GreaterEqual, CompareFunction::Always];
    // The ISA lists the border types as opaque black, transparent black,
    // white, a pointer (taken in that order).
    let border = match words[3] >> 30 {
        0 => SamplerBorderColor::OpaqueBlack,
        1 => SamplerBorderColor::TransparentBlack,
        _ => SamplerBorderColor::OpaqueWhite,
    };
    let (mag, min, mip) = (filter((words[2] >> 20) & 3), filter((words[2] >> 22) & 3), (words[2] >> 26) & 3);
    let linear_all = mag == FilterMode::Linear && min == FilterMode::Linear && mip == 2;
    eframe::egui_wgpu::wgpu::SamplerDescriptor {
        label: Some("title sampler"),
        address_mode_u: address(words[0] & 7),
        address_mode_v: address((words[0] >> 3) & 7),
        address_mode_w: address((words[0] >> 6) & 7),
        mag_filter: mag,
        min_filter: min,
        mipmap_filter: if mip == 2 { MipmapFilterMode::Linear } else { MipmapFilterMode::Nearest },
        compare: comparison.then(|| compare[((words[0] >> 12) & 7) as usize]),
        anisotropy_clamp: if linear_all { 1 << ((words[0] >> 9) & 7).min(4) } else { 1 },
        border_color: (address(words[0] & 7) == AddressMode::ClampToBorder).then_some(border),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui_wgpu::wgpu;

    fn recorded(class: &str, register: Option<u32>, space: Option<u32>, stride: u32, key: &str) -> Binding {
        Binding { binding: 0, class: class.into(), register, space, kind: "Buffer".into(), stride, written: false, key_text: key.into(), group: None, view_info_base: None, image_memory: None, descriptor_table: None }
    }

    fn buffer(binding: u32) -> Slot {
        Slot { group: 0, binding, shape: Shape::Buffer { writable: false }, count: None }
    }

    #[test]
    fn bindings_are_fed_by_what_they_are() {
        let feed_of = |stage, b: &Binding, heads: &[u32]| feed(stage, &buffer(3), Some(b), Labels::Registers, heads);
        assert_eq!(feed_of(Stage::Mesh, &recorded("c", None, None, 0, "UserData"), &[]), Feed::UserData);
        assert_eq!(feed_of(Stage::Mesh, &recorded("r", None, None, 0, "Root { ud: 11 }"), &[]), Feed::VertexBlock);
        assert_eq!(feed_of(Stage::Mesh, &recorded("t", Some(73), Some(1), 1, "Table { ud: 9, offset: 64 }"), &[3]), Feed::MeshletGroup);
        assert_eq!(feed_of(Stage::Pixel, &recorded("b", Some(0), Some(1), 0, "Table { ud: 9, offset: 160 }"), &[]), Feed::Camera);
        assert_eq!(feed_of(Stage::Pixel, &recorded("b", Some(4), Some(2), 0, "Table { ud: 10, offset: 0 }"), &[]), Feed::Material);
        assert_eq!(feed_of(Stage::Pixel, &recorded("t", Some(22), Some(1), 288, "Table { ud: 9, offset: 96 }"), &[]), Feed::Material);
        assert_eq!(feed_of(Stage::Pixel, &recorded("t", Some(22), Some(1), 288, "Table { ud: 5, offset: 320 }"), &[]), Feed::Zero);
        assert_eq!(feed_of(Stage::Mesh, &recorded("t", Some(7), Some(1), 64, "Table { ud: 9, offset: 128 }"), &[]), Feed::Transforms);
        assert_eq!(feed_of(Stage::Mesh, &recorded("t", Some(244), Some(1), 64, "Table { ud: 9, offset: 96 }"), &[]), Feed::Placements);
        assert_eq!(feed_of(Stage::Mesh, &recorded("t", Some(245), Some(1), 64, "Table { ud: 9, offset: 32 }"), &[]), Feed::Placements);
        assert_eq!(feed_of(Stage::Mesh, &recorded("t", Some(246), Some(1), 4, "Table { ud: 9, offset: 192 }"), &[]), Feed::InstanceList);
        assert_eq!(feed_of(Stage::Pixel, &recorded("t", Some(24), Some(0), 1, "Table { ud: 8, offset: 2752 }"), &[]), Feed::MaterialRecord);
        assert_eq!(feed_of(Stage::Mesh, &recorded("t", Some(69), Some(0), 8, "Table { ud: 8, offset: 2336 }"), &[]), Feed::TintRows);
        assert_eq!(feed_of(Stage::Pixel, &recorded("h", None, None, 4, "HeapRemap"), &[]), Feed::HeapRemap);
        assert_eq!(feed_of(Stage::Pixel, &recorded("h", None, None, 4, "HeapViewInfo"), &[]), Feed::HeapViewInfo);
        assert_eq!(feed_of(Stage::Pixel, &recorded("h", None, None, 4, "ChoiceViewInfo"), &[]), Feed::ChoiceViewInfo);
        assert_eq!(feed_of(Stage::Pixel, &recorded("t", Some(24), Some(0), 1, "Table { ud: 8, offset: 64 }"), &[]), Feed::Zero);
        assert_eq!(feed_of(Stage::Pixel, &recorded("t", Some(17), Some(0), 2044, "Table { ud: 8, offset: 1600 }"), &[]), Feed::Zero);
        // The pixel program's views are never the mesh's geometry.
        assert_eq!(feed_of(Stage::Pixel, &recorded("t", Some(73), Some(1), 1, "Table { ud: 9, offset: 64 }"), &[3]), Feed::Zero);
        let heap = Slot { group: 2, binding: 10, shape: Shape::Texture { dimension: wgpu::TextureViewDimension::D2, depth: false, integer: false, multisampled: false }, count: Some(256) };
        assert_eq!(feed(Stage::Pixel, &heap, None, Labels::Registers, &[]), Feed::MaterialTextures);
        assert_eq!(feed(Stage::Mesh, &Slot { group: 1, ..buffer(0) }, None, Labels::Registers, &[]), Feed::ViewInfo);
        let report = Slot { group: 1, binding: LOOP_REPORT_BINDING, shape: Shape::Buffer { writable: true }, count: None };
        assert_eq!(feed(Stage::Pixel, &report, None, Labels::Registers, &[]), Feed::LoopReport);
        // Packs that list the report name it by its key, wherever it sits.
        assert_eq!(feed_of(Stage::Mesh, &recorded("u", Some(0), Some(1), 0, "LoopReport"), &[]), Feed::LoopReport);
    }

    #[test]
    fn roles_decide_placements_whatever_the_register() {
        let role = |text: &str| serde_json::from_str::<super::super::roles::Role>(text).unwrap();
        let current = role(r#"{"group":0,"binding":9,"role":"records_current","stride":64,"layout":"turn_columns_translation_w"}"#);
        let unknown = role(r#"{"group":0,"binding":9,"role":"records_current","stride":64,"layout":"unknown"}"#);
        let previous = role(r#"{"group":0,"binding":10,"role":"records_previous","stride":64,"layout":"unknown"}"#);
        let list = role(r#"{"group":0,"binding":8,"role":"instance_list","multiplier":16}"#);
        let pair = role(r#"{"group":0,"binding":5,"role":"single_placement_pair","stride":128}"#);
        let other = role(r#"{"group":0,"binding":3,"role":"other"}"#);
        let records = recorded("t", Some(250), Some(1), 64, "Table { ud: 9, offset: 96 }");
        let feed_of = |b: &Binding, r| feed(Stage::Mesh, &buffer(3), Some(b), Labels::Role(r), &[]);
        assert_eq!(feed_of(&records, Some(&current)), Feed::Placements);
        assert_eq!(feed_of(&records, Some(&unknown)), Feed::Zero);
        assert_eq!(feed_of(&records, Some(&previous)), Feed::Placements);
        assert_eq!(feed_of(&recorded("t", Some(252), Some(1), 4, "Table { ud: 9, offset: 192 }"), Some(&list)), Feed::InstanceList);
        assert_eq!(feed_of(&recorded("t", Some(7), Some(1), 128, "Table { ud: 9, offset: 128 }"), Some(&pair)), Feed::Transforms);
        let code = role(r#"{"group":1,"binding":3,"role":"code_words"}"#);
        assert_eq!(feed(Stage::Pixel, &Slot { group: 1, ..buffer(3) }, None, Labels::Role(Some(&code)), &[]), Feed::CodeWords);
        // With roles, prop_batch's registers alone name nothing.
        assert_eq!(feed_of(&recorded("t", Some(246), Some(1), 4, "Table { ud: 9, offset: 192 }"), Some(&other)), Feed::Zero);
        assert_eq!(feed_of(&recorded("t", Some(246), Some(1), 4, "Table { ud: 9, offset: 192 }"), None), Feed::Zero);
    }

    #[test]
    fn sampler_words_are_decoded() {
        // Clamp to border in x and y, clamp in z, bilinear with linear
        // mips, a white border; the second compares less-or-equal.
        let plain = sampler_descriptor([182, 12582912, 407896064, 2147483648], false);
        assert_eq!((plain.address_mode_u, plain.address_mode_v, plain.address_mode_w), (wgpu::AddressMode::ClampToBorder, wgpu::AddressMode::ClampToBorder, wgpu::AddressMode::ClampToEdge));
        assert_eq!((plain.mag_filter, plain.min_filter, plain.mipmap_filter), (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Linear));
        assert_eq!((plain.compare, plain.border_color), (None, Some(wgpu::SamplerBorderColor::OpaqueWhite)));
        let shadow = sampler_descriptor([12470, 12582912, 407896064, 2147483648], true);
        assert_eq!(shadow.compare, Some(wgpu::CompareFunction::LessEqual));
    }
}

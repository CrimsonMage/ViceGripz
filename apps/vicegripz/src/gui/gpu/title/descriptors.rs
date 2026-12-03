//! The console's descriptor words for what the emulation binds (the
//! shader lab's runtime contract 9): a program that reads a descriptor's
//! fields as numbers reads them from a `desc_tableN` buffer, word `w` of
//! the descriptor at table byte offset `o` as element `o / 4 + w`, word
//! `w` of heap entry `i` as element `i * 8 + w`.
//!
//! The words are built for exactly the resource bound at each table
//! offset and heap element, in the layouts of AMD's RDNA 2 ISA reference:
//! table 37 "Buffer Resource Descriptor" (V#), table 45 "Image Resource
//! Definition" (T#), table 46 "Image Sampler Definition" (S#), with the
//! format codes of table 47 (the same codes the lab's `imgfmt` decodes).
//! The lab already takes a T#'s width, height and mip range and a V#'s
//! record count from the bound view's queries; every other bit a program
//! reads is these words.
//!
//! **Untraced** (written as 0, listed by [`UNTRACED_IMAGE`],
//! [`UNTRACED_BUFFER`]): the base addresses (our resources have no guest
//! address), a T#'s tiling (SW mode) and its compression and metadata
//! words (6, 7), a V#'s data format and out-of-bounds mode, and the
//! stride of a raw view (0, the record count then in bytes).

use eframe::egui_wgpu::wgpu;
use naga::{BinaryOperator, Expression, Literal, Module};

/// Words of one descriptor heap entry (32 bytes).
pub const ENTRY_WORDS: usize = 8;

/// The ISA's code (table 47) of a texture format the emulation binds, if
/// it has one.
pub fn format_code(format: wgpu::TextureFormat) -> Option<u32> {
    use wgpu::TextureFormat as F;
    // A flat table of the formats this path uploads or blanks with.
    Some(match format {
        F::R8Unorm => 1,
        F::R16Float => 13,
        F::Rg8Unorm => 14,
        F::R32Uint => 20,
        F::R32Sint => 21,
        F::R32Float | F::Depth32Float => 22,
        F::Rg16Float => 29,
        F::Rgba8Unorm | F::Bgra8Unorm => 56,
        F::Rg32Float => 64,
        F::Rgba16Float => 71,
        F::Rgba32Uint => 75,
        F::Rgba32Float => 77,
        F::Rgba8UnormSrgb | F::Bgra8UnormSrgb => 130,
        _ => return None,
    })
}

/// A T#'s `type` (bits 127:124) for a view dimension.
fn image_type(dimension: wgpu::TextureViewDimension) -> u32 {
    match dimension {
        wgpu::TextureViewDimension::D1 => 8,
        wgpu::TextureViewDimension::D2 => 9,
        wgpu::TextureViewDimension::D3 => 10,
        wgpu::TextureViewDimension::Cube | wgpu::TextureViewDimension::CubeArray => 11,
        wgpu::TextureViewDimension::D2Array => 13,
    }
}

/// `dst_sel` x, y, z, w = R, G, B, A (codes 4 to 7): a view that keeps
/// its channels (a format's missing channels then read 0, alpha 1).
const IDENTITY_SELECT: u32 = 4 | (5 << 3) | (6 << 6) | (7 << 9);

/// What a T# describes of a bound view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageFacts {
    pub format: wgpu::TextureFormat,
    pub width: u32,
    pub height: u32,
    /// Depth of a 3-D texture or layers of an array (1 otherwise).
    pub layers: u32,
    pub levels: u32,
    pub dimension: wgpu::TextureViewDimension,
}

impl ImageFacts {
    /// The facts of `view`, bound as `dimension` (the whole texture,
    /// from its first level: how this path makes its views).
    pub fn of(view: &wgpu::TextureView, dimension: wgpu::TextureViewDimension) -> ImageFacts {
        let texture = view.texture();
        ImageFacts { format: texture.format(), width: texture.width(), height: texture.height(), layers: texture.depth_or_array_layers(), levels: texture.mip_level_count(), dimension }
    }
}

/// The T# of a view (table 45): format, size, channel selects, mip range,
/// type; for the 256-bit form the depth or last layer and the resource's
/// mip count. Base address, tiling and compression words are 0
/// (untraced).
pub fn image_words(facts: &ImageFacts) -> [u32; ENTRY_WORDS] {
    let width = facts.width.max(1) - 1;
    let height = if facts.dimension == wgpu::TextureViewDimension::D1 { 0 } else { facts.height.max(1) - 1 };
    let last_level = facts.levels.max(1) - 1;
    let format = format_code(facts.format).unwrap_or(0);
    let mut words = [0u32; ENTRY_WORDS];
    // Word 1: format [60:52], width-1's low two bits [63:62].
    words[1] = ((format & 0x1ff) << 20) | ((width & 3) << 30);
    // Word 2: the rest of width-1 [77:64], height-1 [93:78], resource level [95] = 1.
    words[2] = ((width >> 2) & 0x3fff) | ((height & 0xffff) << 14) | (1 << 31);
    // Word 3: dst_sel [107:96], base level 0 [111:108], last level [115:112], type [127:124].
    words[3] = IDENTITY_SELECT | ((last_level & 15) << 16) | (image_type(facts.dimension) << 28);
    // Word 4: depth-1 or the last layer [140:128] (base array 0).
    words[4] = (facts.layers.max(1) - 1) & 0x1fff;
    // Word 5: the resource's mip count-1 ("max mip" [167:164]).
    words[5] = (last_level & 15) << 4;
    words
}

/// The V# of a buffer view of `bytes` bytes and records of `stride`
/// bytes (table 37); a stride of 1 or 0 is a raw view, its stride field 0
/// and its record count in bytes (untraced choice). Base address 0.
pub fn buffer_words(bytes: u64, stride: u32) -> [u32; ENTRY_WORDS] {
    let stride = if stride > 1 { stride.min(0x3fff) } else { 0 };
    let records = if stride > 0 { bytes / u64::from(stride) } else { bytes };
    let mut words = [0u32; ENTRY_WORDS];
    // Word 1: stride [61:48].
    words[1] = stride << 16;
    words[2] = records.min(u64::from(u32::MAX)) as u32;
    // Word 3: dst_sel [107:96], resource level [120] = 1, type 0; the
    // format [114:108] 0 (untraced: what the title's views hold there is
    // not known, and no value is guessed).
    words[3] = IDENTITY_SELECT | (1 << 24);
    words
}

/// The S# of a sampler (table 46): the inverse of
/// `emulate::sampler_descriptor` for the fields wgpu states.
pub fn sampler_words(sampler: &wgpu::SamplerDescriptor) -> [u32; ENTRY_WORDS] {
    let clamp = |mode: wgpu::AddressMode| match mode {
        wgpu::AddressMode::Repeat => 0,
        wgpu::AddressMode::MirrorRepeat => 1,
        wgpu::AddressMode::ClampToEdge => 2,
        wgpu::AddressMode::ClampToBorder => 6,
    };
    let compare = |function: wgpu::CompareFunction| match function {
        wgpu::CompareFunction::Never => 0,
        wgpu::CompareFunction::Less => 1,
        wgpu::CompareFunction::Equal => 2,
        wgpu::CompareFunction::LessEqual => 3,
        wgpu::CompareFunction::Greater => 4,
        wgpu::CompareFunction::NotEqual => 5,
        wgpu::CompareFunction::GreaterEqual => 6,
        wgpu::CompareFunction::Always => 7,
    };
    let anisotropic = sampler.anisotropy_clamp > 1;
    let ratio = 31 - u32::from(sampler.anisotropy_clamp.max(1)).leading_zeros();
    // 0 point, 1 bilinear, 3 anisotropic linear.
    let filter = |f: wgpu::FilterMode| match (f, anisotropic) {
        (wgpu::FilterMode::Nearest, _) => 0,
        (wgpu::FilterMode::Linear, false) => 1,
        (wgpu::FilterMode::Linear, true) => 3,
    };
    let mip = match sampler.mipmap_filter {
        wgpu::MipmapFilterMode::Nearest => 1,
        wgpu::MipmapFilterMode::Linear => 2,
    };
    // u4.8 fixed point, clamped to the field.
    let lod = |v: f32| ((v.max(0.0) * 256.0) as u32).min(0xfff);
    let border = match sampler.border_color {
        Some(wgpu::SamplerBorderColor::TransparentBlack) => 1,
        Some(wgpu::SamplerBorderColor::OpaqueWhite) => 2,
        _ => 0,
    };
    let mut words = [0u32; ENTRY_WORDS];
    words[0] = clamp(sampler.address_mode_u) | (clamp(sampler.address_mode_v) << 3) | (clamp(sampler.address_mode_w) << 6) | (ratio.min(4) << 9) | (sampler.compare.map_or(0, compare) << 12);
    words[1] = lod(sampler.lod_min_clamp) | (lod(sampler.lod_max_clamp) << 12);
    words[2] = (filter(sampler.mag_filter) << 20) | (filter(sampler.min_filter) << 22) | (mip << 26);
    words[3] = border << 30;
    words
}

/// The bits of each T# word written as 0 for want of a source: base
/// address (word 0, word 1 [7:0]), SW mode (word 3 [24:20]), and words
/// 6 and 7 (perf modulation, cache policy, compression, metadata).
pub const UNTRACED_IMAGE: [u32; ENTRY_WORDS] = [u32::MAX, 0xff, 0, 0x01f0_0000, 0, 0, u32::MAX, u32::MAX];
/// The bits of each V# word written as 0 or guessed: base address (word
/// 0, word 1 [15:0]), swizzle (word 1 [31:30]), and in word 3 the format,
/// index stride, add-tid and out-of-bounds mode.
pub const UNTRACED_BUFFER: [u32; ENTRY_WORDS] = [u32::MAX, 0xc000_ffff, 0, 0x30e7_f000, 0, 0, 0, 0];

/// What a descriptor word read names: an element of a table, or a word of
/// a heap entry chosen at run time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Element {
    Table(u32),
    HeapWord(u32),
    /// An index of another shape (none seen).
    Unknown,
}

/// One read of a `desc_tableN` buffer: what it names and the bits of the
/// loaded word the program keeps (`u32::MAX` where the whole word flows on).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Read {
    pub binding: u32,
    pub element: Element,
    pub kept: u32,
}

fn literal(expression: &Expression) -> Option<u32> {
    match *expression {
        Expression::Literal(Literal::U32(v)) => Some(v),
        Expression::Literal(Literal::I32(v)) => u32::try_from(v).ok(),
        _ => None,
    }
}

/// The element a pointer into a descriptor table names.
fn element(expressions: &naga::Arena<Expression>, pointer: &Expression) -> Element {
    match *pointer {
        Expression::AccessIndex { index, .. } => Element::Table(index),
        Expression::Access { index, .. } => match expressions[index] {
            ref e if literal(e).is_some() => Element::Table(literal(e).unwrap_or(0)),
            Expression::Binary { op: BinaryOperator::Add, left, right } => literal(&expressions[right]).or_else(|| literal(&expressions[left])).map_or(Element::Unknown, Element::HeapWord),
            _ => Element::Unknown,
        },
        _ => Element::Unknown,
    }
}

/// The bits of `load` its users keep: the union of the masks it is
/// and-ed with, or every bit where any other expression takes it.
fn kept_bits(expressions: &naga::Arena<Expression>, load: naga::Handle<Expression>) -> u32 {
    let mut kept = 0u32;
    for (_, user) in expressions.iter() {
        let operands: Vec<naga::Handle<Expression>> = match *user {
            Expression::Binary { op: BinaryOperator::And, left, right } if left == load || right == load => {
                let other = if left == load { right } else { left };
                kept |= literal(&expressions[other]).unwrap_or(u32::MAX);
                continue;
            }
            Expression::Binary { left, right, .. } => vec![left, right],
            Expression::Unary { expr, .. } | Expression::As { expr, .. } | Expression::Splat { value: expr, .. } => vec![expr],
            Expression::Math { arg, arg1, arg2, arg3, .. } => [Some(arg), arg1, arg2, arg3].into_iter().flatten().collect(),
            Expression::Select { condition, accept, reject } => vec![condition, accept, reject],
            Expression::Compose { ref components, .. } => components.clone(),
            Expression::Access { index, .. } => vec![index],
            _ => continue,
        };
        if operands.contains(&load) {
            kept = u32::MAX;
        }
    }
    // A load stored to a variable or passed on whole.
    if kept == 0 { u32::MAX } else { kept }
}

/// Every read `module` makes of its descriptor-table buffers (globals
/// named `desc_table*`), by binding.
pub fn reads(module: &Module) -> Vec<Read> {
    let tables: Vec<(naga::Handle<naga::GlobalVariable>, u32)> = module
        .global_variables
        .iter()
        .filter(|(_, g)| g.name.as_deref().is_some_and(|n| n.starts_with("desc_table")))
        .filter_map(|(h, g)| g.binding.as_ref().map(|b| (h, b.binding)))
        .collect();
    let mut out = Vec::new();
    if tables.is_empty() {
        return out;
    }
    let functions = module.functions.iter().map(|(_, f)| f).chain(module.entry_points.iter().map(|e| &e.function));
    for function in functions {
        let expressions = &function.expressions;
        for (handle, expression) in expressions.iter() {
            let Expression::Load { pointer } = *expression else { continue };
            let (Expression::Access { base, .. } | Expression::AccessIndex { base, .. }) = expressions[pointer] else { continue };
            let Expression::GlobalVariable(global) = expressions[base] else { continue };
            let Some(&(_, binding)) = tables.iter().find(|(g, _)| *g == global) else { continue };
            out.push(Read { binding, element: element(expressions, &expressions[pointer]), kept: kept_bits(expressions, handle) });
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The kind of descriptor written at an entry, for its untraced bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Buffer,
    Sampler,
    /// Nothing is bound there: the words are 0.
    Nothing,
}

impl Kind {
    /// The kind of descriptor a binding of `shape` gets.
    pub fn of(shape: super::bindings::Shape) -> Kind {
        use super::bindings::Shape;
        match shape {
            Shape::Texture { .. } | Shape::StorageTexture { .. } => Kind::Image,
            Shape::Buffer { .. } => Kind::Buffer,
            Shape::Sampler { .. } => Kind::Sampler,
        }
    }

    /// The names of the untraced fields among `bits` of word `word`.
    fn fields(self, word: usize, bits: u32) -> String {
        let table: &[(usize, u32, &str)] = match self {
            Kind::Image => &[(0, u32::MAX, "base address"), (1, 0xff, "base address"), (3, 0x01f0_0000, "SW mode"), (6, u32::MAX, "perf, cache, compression"), (7, u32::MAX, "metadata address")],
            Kind::Buffer => &[(0, u32::MAX, "base address"), (1, 0xffff, "base address"), (1, 0xc000_0000, "swizzle"), (3, 0x7_f000, "format"), (3, 0x00e0_0000, "index stride, add tid"), (3, 0x3000_0000, "out-of-bounds select")],
            Kind::Sampler => &[],
            Kind::Nothing => &[(usize::MAX, 0, "nothing bound: zeros")],
        };
        let names: Vec<&str> = table.iter().filter(|(w, mask, _)| (*w == word % ENTRY_WORDS && mask & bits != 0) || *w == usize::MAX).map(|(_, _, name)| *name).collect();
        names.join(", ")
    }

    fn untraced(self, word: usize) -> u32 {
        match self {
            Kind::Image => UNTRACED_IMAGE[word % ENTRY_WORDS],
            Kind::Buffer => UNTRACED_BUFFER[word % ENTRY_WORDS],
            Kind::Sampler => 0,
            Kind::Nothing => u32::MAX,
        }
    }
}

/// The reads of `reads` that keep bits this path does not trace, as
/// lines for the fallback log: `kind_at(binding, element)` says what is
/// written at an element (for a heap word, any element of that word).
pub fn untraced_reads(stage: &str, reads: &[Read], kind_at: impl Fn(u32, Element) -> Kind) -> Vec<String> {
    let mut out = Vec::new();
    for read in reads {
        let kind = kind_at(read.binding, read.element);
        let word = match read.element {
            Element::Table(e) | Element::HeapWord(e) => e as usize,
            Element::Unknown => {
                out.push(format!("{stage} desc_table{} at a run-time index of another shape", read.binding));
                continue;
            }
        };
        let untraced = read.kept & kind.untraced(word);
        if untraced != 0 {
            let place = match read.element {
                Element::Table(e) => format!("element {e} (offset {}, word {})", 4 * (e as usize - word % ENTRY_WORDS), word % ENTRY_WORDS),
                _ => format!("heap word {word}"),
            };
            out.push(format!("{stage} desc_table{} {place} of a {kind:?}: untraced bits {untraced:#010x} kept ({})", read.binding, kind.fields(word, untraced)));
        }
    }
    out
}

/// The lab's reads (`desc_reads`) served by the descriptor table whose
/// observed bits this path does not trace, as lines for the fallback log.
pub fn untraced_lab_reads(stage: &str, reads: &[super::index::DescRead]) -> Vec<String> {
    let mut out = Vec::new();
    for read in reads.iter().filter(|r| r.served == "desc_table") {
        let kind = match read.descriptor.as_str() {
            "T#" => Kind::Image,
            "V#" => Kind::Buffer,
            _ => Kind::Nothing,
        };
        let word = read.word as usize;
        let untraced = read.table_mask() & kind.untraced(word);
        if untraced != 0 {
            out.push(format!("{stage} {} word {word} at {}: untraced bits {untraced:#010x} observed ({}; the lab: {})", read.descriptor, read.source, kind.fields(word, untraced), read.table_fields.join(", ")));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// A descriptor table's words, built entry by entry.
#[derive(Debug, Default)]
pub struct Table {
    words: Vec<u32>,
}

impl Table {
    /// Writes `entry`'s words at word `at` (growing the table).
    pub fn put(&mut self, at: usize, entry: &[u32; ENTRY_WORDS]) {
        if self.words.len() < at + ENTRY_WORDS {
            self.words.resize(at + ENTRY_WORDS, 0);
        }
        self.words[at..at + ENTRY_WORDS].copy_from_slice(entry);
    }

    /// The table's bytes (at least one entry).
    pub fn bytes(&self) -> Vec<u8> {
        let mut bytes: Vec<u8> = self.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        bytes.resize(bytes.len().max(4 * ENTRY_WORDS), 0);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_descriptor_holds_its_fields_where_the_isa_puts_them() {
        let facts = ImageFacts { format: wgpu::TextureFormat::Rgba8UnormSrgb, width: 1024, height: 512, layers: 1, levels: 11, dimension: wgpu::TextureViewDimension::D2 };
        let words = image_words(&facts);
        // The lab's reading (sem.rs desc_word_expr): width-1 in word 1
        // [31:30] and word 2 [11:0], height-1 in word 2 [27:14], last level
        // in word 3 [19:16]; format in word 1 [28:20] (imgmem.rs).
        assert_eq!(((words[1] >> 30) & 3) | ((words[2] & 0xfff) << 2), 1023);
        assert_eq!((words[2] >> 14) & 0x3fff, 511);
        assert_eq!((words[3] >> 16) & 15, 10);
        assert_eq!((words[1] >> 20) & 0x1ff, 130);
        assert_eq!((words[3] >> 12) & 15, 0, "base level");
        assert_eq!(words[3] >> 28, 9, "2-D");
        assert_eq!(words[3] & 0xfff, IDENTITY_SELECT);
        assert_eq!(words[2] >> 31, 1, "resource level");
    }

    #[test]
    fn a_buffer_descriptor_counts_records() {
        let words = buffer_words(68 * 10, 68);
        assert_eq!(((words[1] >> 16) & 0x3fff, words[2]), (68, 10));
        let raw = buffer_words(4096, 1);
        assert_eq!(((raw[1] >> 16) & 0x3fff, raw[2]), (0, 4096));
        assert_eq!(raw[3] >> 30, 0, "a buffer's type");
    }

    #[test]
    fn sampler_words_survive_the_decoder() {
        let words = [182, 12582912, 407896064, 2147483648];
        let decoded = super::super::emulate::sampler_descriptor(words, false);
        let again = sampler_words(&decoded);
        let back = super::super::emulate::sampler_descriptor([again[0], again[1], again[2], again[3]], false);
        assert_eq!((back.address_mode_u, back.address_mode_v, back.address_mode_w), (decoded.address_mode_u, decoded.address_mode_v, decoded.address_mode_w));
        assert_eq!((back.mag_filter, back.min_filter, back.mipmap_filter, back.border_color), (decoded.mag_filter, decoded.min_filter, decoded.mipmap_filter, decoded.border_color));
    }

    #[test]
    fn reads_name_their_words_and_kept_bits() {
        let source = "@group(0) @binding(3) var<storage> desc_table3: array<u32>; @group(0) @binding(4) var<storage> idx: array<u32>; @fragment fn main() -> @location(0) vec4<f32> { let i = idx[0]; let a = desc_table3[i * 8u + 1u] & 0x3fffffffu; let b = desc_table3[83u]; return vec4<f32>(f32(a), f32(b), 0.0, 1.0); }";
        let module = naga::front::wgsl::parse_str(source).unwrap();
        let found = reads(&module);
        assert!(found.contains(&Read { binding: 3, element: Element::HeapWord(1), kept: 0x3fff_ffff }), "{found:?}");
        assert!(found.contains(&Read { binding: 3, element: Element::Table(83), kept: u32::MAX }), "{found:?}");
    }
}

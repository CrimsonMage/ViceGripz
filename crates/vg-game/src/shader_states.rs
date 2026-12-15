//! What a material shader's description says beyond its program lists
//! ([`crate::sgd5::ShaderBlock`]): the blend state it declares and its
//! techniques, each a list of passes that pair a vertex (or mesh) program
//! with a pixel program.
//!
//! After a description's pixel programs' list (at
//! [`ShaderBlock::states`]) come, little-endian:
//!
//! | bytes | what |
//! | --- | --- |
//! | 4 lists | four more program lists, each a u32 count and that many u32 numbers |
//! | 72 | a state record (not read here) |
//! | 8 | not known |
//! | list of 16 | rasterizer states: a u32 count, 16 bytes each (not read here) |
//! | list of 24 | depth and stencil states: a u32 count, 24 bytes each (not read here) |
//! | list of 68 | blend states: a u32 count, 68 bytes each (below) |
//! | list of 36 | samplers: a u32 count, 36 bytes each (not read here) |
//! | list of 4 | techniques: a u32 count, 4 bytes each (below) |
//! | list of 24 | passes, the techniques' in their order: a u32 count, 24 bytes each (below) |
//! | ... | parameters and resources (not read here) |
//! | 4 + n | the names: a u32 size, then that many bytes of NUL-ended names, the first byte a NUL |
//!
//! A blend state is 4 bytes (byte 0 alpha to coverage, byte 1 a blend per
//! target, two bytes not known), then per render target 8 bytes: whether it
//! blends, the colour's source factor, destination factor and operation,
//! the alpha's source factor, destination factor and operation, and the
//! write mask (bits red, green, blue, alpha), the factors and operations
//! numbered as Direct3D 12 numbers its blend factors (zero 1, one 2, ...
//! 19) and operations (add 1 ... max 5).
//!
//! A technique is a u16 whose low 15 bits are its name's offset among the
//! names, a byte not known and its pass count. A pass starts with the
//! number of its vertex program and of its pixel program in the
//! description's lists, one byte each, counted from 1 (0: none); bytes 6,
//! 7 and 8 name its rasterizer, depth and stencil, and blend states in
//! the description's lists, counted from 1 (0: none, the title's code
//! setting it); its other bytes are not read.
//!
//! The parameters between the passes and the names are not decoded, so
//! the names are found as the first size-led run of NUL-ended names in
//! which every technique's name starts. Most descriptions read so; some
//! (water, the ray-tracing and tool shaders) are laid out otherwise and
//! read as [`Declared::Unread`] with no techniques. A shader that declares
//! no blend state is drawn with the state the title's code sets for its
//! pass.

use crate::sgd5::ShaderBlock;

/// Render targets a blend state describes.
pub const TARGETS: usize = 8;

/// Bytes of the state record, and of the bytes not known after it, before
/// the state lists.
const STATE_RECORD: usize = 72 + 8;

/// Bytes of one rasterizer state, depth and stencil state, blend state,
/// sampler, technique and pass.
const RASTERIZER: usize = 16;
const DEPTH_STENCIL: usize = 24;
const BLEND: usize = 4 + 8 * TARGETS;
const SAMPLER: usize = 36;
const TECHNIQUE: usize = 4;
const PASS: usize = 24;

/// Program numbers a further list holds at most, and entries a state or
/// technique list holds at most (more is a layout this reader does not
/// know).
const MOST_LISTED: u32 = 4096;
const MOST_STATES: u32 = 64;
const MOST_TECHNIQUES: u32 = 400;

/// How far past the passes the names are looked for, and how long they
/// may be.
const MOST_NAMES_DISTANCE: usize = 1 << 17;
const MOST_NAMES_BYTES: u32 = 1 << 16;

/// The highest blend factor and operation numbers.
const LAST_FACTOR: u8 = 19;
const LAST_OPERATION: u8 = 5;

/// One render target's blend, numbered as Direct3D 12 numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetBlend {
    pub enabled: bool,
    pub source: u8,
    pub destination: u8,
    pub operation: u8,
    pub source_alpha: u8,
    pub destination_alpha: u8,
    pub operation_alpha: u8,
    /// Bits 0-3: red, green, blue, alpha written.
    pub write_mask: u8,
}

/// A declared blend state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlendState {
    pub alpha_to_coverage: bool,
    pub independent: bool,
    pub targets: [TargetBlend; TARGETS],
}

/// What a description says of its blend state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Declared {
    /// It declares none.
    None,
    Blend(BlendState),
    /// Its bytes are not laid out as this reader knows, or it declares
    /// several (which pass takes which is not read).
    Unread,
}

/// One pass of a technique: its programs' places in the description's
/// lists ([`ShaderBlock::vertex`], [`ShaderBlock::pixel`]), counted from 0,
/// and the blend state it names (`None`: none, the title's code sets it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pass {
    pub vertex: Option<usize>,
    pub pixel: Option<usize>,
    pub blend: Option<BlendState>,
}

/// The byte of a pass naming its blend state.
const PASS_BLEND: usize = 8;

/// A technique: a way the title draws with the shader (into the G-buffer,
/// a shadow map, a mirror, ...), by name, and its passes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Technique {
    pub name: String,
    pub passes: Vec<Pass>,
}

/// What a description says of its states and techniques.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    pub blend: Declared,
    /// Empty where the description is not laid out as this reader knows.
    pub techniques: Vec<Technique>,
}

/// What `block`, a description in `file`, says of its states and
/// techniques.
pub fn describe(file: &[u8], block: &ShaderBlock) -> Described {
    read_described(file, block.states, (block.vertex.len(), block.pixel.len())).unwrap_or(Described { blend: Declared::Unread, techniques: Vec::new() })
}

/// The blend state `block`, a description in `file`, declares.
pub fn declared_blend(file: &[u8], block: &ShaderBlock) -> Declared {
    describe(file, block).blend
}

/// Reads little-endian numbers and counted lists from a position on.
struct Reader<'a> {
    file: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> Option<u32> {
        let value = read_u32(self.file, self.at)?;
        self.at += 4;
        Some(value)
    }

    /// A u32 count of at most `most` entries of `size` bytes: the entries'
    /// bytes, the reader moved past them.
    fn list(&mut self, size: usize, most: u32) -> Option<&[u8]> {
        let count = self.u32()?;
        if count > most {
            return None;
        }
        let start = self.at;
        self.at += size * count as usize;
        self.file.get(start..self.at)
    }
}

/// The description's states and techniques from `states` on, its lists
/// holding `listed` (vertex, pixel) programs.
fn read_described(file: &[u8], states: usize, listed: (usize, usize)) -> Option<Described> {
    let mut reader = Reader { file, at: states };
    for _ in 0..4 {
        reader.list(4, MOST_LISTED)?;
    }
    reader.at += STATE_RECORD;
    reader.list(RASTERIZER, MOST_STATES)?;
    reader.list(DEPTH_STENCIL, MOST_STATES)?;
    let blends: Vec<BlendState> = reader.list(BLEND, MOST_STATES)?.chunks_exact(BLEND).map(blend_state).collect::<Option<_>>()?;
    let blend = declared(&blends);
    reader.list(SAMPLER, MOST_STATES)?;
    let techniques = reader.list(TECHNIQUE, MOST_TECHNIQUES)?;
    let heads: Vec<(u16, usize)> = techniques.chunks_exact(TECHNIQUE).map(|t| (u16::from_le_bytes([t[0], t[1]]) & 0x7fff, usize::from(t[3]))).collect();
    let passes = reader.list(PASS, MOST_TECHNIQUES * 8)?;
    if passes.len() / PASS != heads.iter().map(|&(_, count)| count).sum::<usize>() {
        return None;
    }
    let passes: Vec<Pass> = passes.chunks_exact(PASS).map(|p| pass(p, listed, &blends)).collect::<Option<_>>()?;
    let offsets: Vec<u16> = heads.iter().map(|&(offset, _)| offset).collect();
    let names = find_names(file, reader.at, &offsets)?;
    let mut rest = passes.into_iter();
    let techniques = heads.iter().zip(names).map(|(&(_, count), name)| Technique { name, passes: rest.by_ref().take(count).collect() }).collect();
    Some(Described { blend, techniques })
}

/// A pass's programs and blend state, if their numbers are within the lists.
fn pass(record: &[u8], (vertex, pixel): (usize, usize), blends: &[BlendState]) -> Option<Pass> {
    let place = |number: u8, listed: usize| -> Option<Option<usize>> {
        match usize::from(number) {
            0 => Some(None),
            n if n <= listed => Some(Some(n - 1)),
            _ => None,
        }
    };
    let blend = place(record[PASS_BLEND], blends.len())?.map(|n| blends[n]);
    Some(Pass { vertex: place(record[0], vertex)?, pixel: place(record[1], pixel)?, blend })
}

/// The techniques' names: from the first size-led run of names past
/// `from` in which each of `offsets` starts a name.
fn find_names(file: &[u8], from: usize, offsets: &[u16]) -> Option<Vec<String>> {
    let last = (from + MOST_NAMES_DISTANCE).min(file.len().saturating_sub(4));
    (from..last).find_map(|at| names_at(file, at, offsets))
}

/// The names at `offsets` in a run of names whose u32 size is at `at`,
/// if it is one: the run starts with a NUL and ends with one, and every
/// offset starts a name of letters, digits and `_` after a NUL.
fn names_at(file: &[u8], at: usize, offsets: &[u16]) -> Option<Vec<String>> {
    let size = read_u32(file, at)?;
    let highest = offsets.iter().copied().max()?;
    if size <= u32::from(highest) || size > MOST_NAMES_BYTES {
        return None;
    }
    let run = file.get(at + 4..at + 4 + size as usize)?;
    if run.first() != Some(&0) || run.last() != Some(&0) {
        return None;
    }
    offsets.iter().map(|&offset| name_in(run, usize::from(offset))).collect()
}

/// The name starting at `offset` in `run`, if one starts there.
fn name_in(run: &[u8], offset: usize) -> Option<String> {
    if offset == 0 || run[offset - 1] != 0 {
        return None;
    }
    let length = run[offset..].iter().position(|&b| b == 0)?;
    let name = &run[offset..offset + length];
    let identifier = !name.is_empty() && name.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_');
    identifier.then(|| String::from_utf8_lossy(name).into_owned())
}

/// What the description's blend states say as one: none, one, or several
/// (unread: which pass takes which is in the passes).
fn declared(blends: &[BlendState]) -> Declared {
    match blends {
        [] => Declared::None,
        [one] => Declared::Blend(*one),
        _ => Declared::Unread,
    }
}

/// One blend state's bytes, if each is in range.
fn blend_state(state: &[u8]) -> Option<BlendState> {
    let targets: Vec<TargetBlend> = state[4..BLEND].chunks_exact(8).map(target_blend).collect::<Option<_>>()?;
    Some(BlendState { alpha_to_coverage: state[0] != 0, independent: state[1] != 0, targets: targets.try_into().ok()? })
}

/// One target's 8 bytes, if each is in range.
fn target_blend(record: &[u8]) -> Option<TargetBlend> {
    let factor = |b: u8| (1..=LAST_FACTOR).contains(&b).then_some(b);
    let operation = |b: u8| (1..=LAST_OPERATION).contains(&b).then_some(b);
    let enabled = match record[0] {
        0 => false,
        1 => true,
        _ => return None,
    };
    (record[7] <= 0xf).then_some(())?;
    Some(TargetBlend {
        enabled,
        source: factor(record[1])?,
        destination: factor(record[2])?,
        operation: operation(record[3])?,
        source_alpha: factor(record[4])?,
        destination_alpha: factor(record[5])?,
        operation_alpha: operation(record[6])?,
        write_mask: record[7],
    })
}

fn read_u32(file: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A target that does not blend and writes everything.
    const OPAQUE: TargetBlend = TargetBlend { enabled: false, source: 2, destination: 1, operation: 1, source_alpha: 2, destination_alpha: 1, operation_alpha: 1, write_mask: 0xf };

    fn push_words(bytes: &mut Vec<u8>, words: &[u32]) {
        for word in words {
            bytes.extend(word.to_le_bytes());
        }
    }

    /// A description's bytes from its states on: one further list of one
    /// program, three empty, the state record, one rasterizer state, no
    /// depth state, then `blend` (count and states), one sampler, two
    /// techniques ("depth" with one pass, "deferred_drawmeshlets" with
    /// one), their passes, bytes not read, and the names.
    fn states(blend: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_words(&mut bytes, &[1, 7, 0, 0, 0]);
        bytes.extend([0x11u8; STATE_RECORD]);
        push_words(&mut bytes, &[1]);
        bytes.extend([3u8; RASTERIZER]);
        push_words(&mut bytes, &[0]);
        bytes.extend(blend);
        push_words(&mut bytes, &[1]);
        bytes.extend([0x55u8; SAMPLER]);
        // The names below put "depth" at 1, "deferred_drawmeshlets" at 7
        // (the second flagged 0x8000).
        push_words(&mut bytes, &[2]);
        bytes.extend([1, 0, 0, 1, 7, 0x80, 0, 1]);
        push_words(&mut bytes, &[2]);
        let mut depth = [0u8; PASS];
        depth[0] = 1;
        let mut deferred = [0u8; PASS];
        deferred[..2].copy_from_slice(&[2, 3]);
        bytes.extend(depth);
        bytes.extend(deferred);
        bytes.extend([0xceu8, 4, 0, 0, 9, 9, 9, 9]);
        let names = b"\0depth\0deferred_drawmeshlets\0";
        push_words(&mut bytes, &[names.len() as u32]);
        bytes.extend(names);
        bytes
    }

    /// One blend state: target 0 blending, the rest opaque.
    fn one_blend() -> Vec<u8> {
        let mut blend = Vec::new();
        push_words(&mut blend, &[1]);
        blend.extend([0, 1, 0, 0]);
        blend.extend([1, 5, 6, 1, 2, 2, 1, 7]);
        for _ in 1..TARGETS {
            blend.extend([0, 2, 1, 1, 2, 1, 1, 0xf]);
        }
        blend
    }

    #[test]
    fn a_shader_without_a_blend_state_declares_none() {
        let described = read_described(&states(&0u32.to_le_bytes()), 0, (4, 4)).unwrap();
        assert_eq!(described.blend, Declared::None);
    }

    #[test]
    fn a_declared_blend_state_reads_per_target() {
        let Some(Described { blend: Declared::Blend(state), .. }) = read_described(&states(&one_blend()), 0, (4, 4)) else { panic!("no blend state read") };
        assert!(state.independent && !state.alpha_to_coverage);
        assert_eq!(state.targets[0], TargetBlend { enabled: true, source: 5, destination: 6, operation: 1, source_alpha: 2, destination_alpha: 2, operation_alpha: 1, write_mask: 7 });
        assert_eq!(state.targets[7], OPAQUE);
    }

    #[test]
    fn several_blend_states_are_unread_but_the_techniques_read() {
        let mut blend = one_blend();
        blend[0] = 2;
        blend.extend_from_slice(&one_blend()[4..]);
        let described = read_described(&states(&blend), 0, (4, 4)).unwrap();
        assert_eq!(described.blend, Declared::Unread);
        assert_eq!(described.techniques.len(), 2);
    }

    #[test]
    fn techniques_name_their_passes_programs() {
        let described = read_described(&states(&0u32.to_le_bytes()), 0, (4, 4)).unwrap();
        let names: Vec<&str> = described.techniques.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["depth", "deferred_drawmeshlets"]);
        assert_eq!(described.techniques[0].passes, [Pass { vertex: Some(0), pixel: None, blend: None }]);
        assert_eq!(described.techniques[1].passes, [Pass { vertex: Some(1), pixel: Some(2), blend: None }]);
    }

    #[test]
    fn a_pass_names_its_own_blend_state() {
        let mut bytes = states(&one_blend());
        // The deferred pass (the second) names blend state 1.
        let deferred = bytes.windows(2).position(|w| w == [2, 3]).unwrap();
        bytes[deferred + PASS_BLEND] = 1;
        let described = read_described(&bytes, 0, (4, 4)).unwrap();
        assert_eq!(described.techniques[0].passes[0].blend, None);
        let Declared::Blend(state) = described.blend else { panic!("one blend state declared") };
        assert_eq!(described.techniques[1].passes[0].blend, Some(state));
        // A pass naming a blend state past the list: not this layout.
        bytes[deferred + PASS_BLEND] = 2;
        assert_eq!(read_described(&bytes, 0, (4, 4)), None);
    }

    #[test]
    fn a_pass_past_the_lists_is_not_a_technique_table() {
        assert_eq!(read_described(&states(&0u32.to_le_bytes()), 0, (4, 2)), None);
    }

    #[test]
    fn bytes_out_of_range_are_not_a_blend_state() {
        let mut blend = 1u32.to_le_bytes().to_vec();
        blend.extend([0, 1, 0, 0]);
        for _ in 0..TARGETS {
            blend.extend([0, 2, 1, 9, 2, 1, 1, 0xf]);
        }
        assert_eq!(read_described(&states(&blend), 0, (4, 4)), None);
        assert_eq!(read_described(&states(&99u32.to_le_bytes()), 0, (4, 4)), None);
        assert_eq!(read_described(&[0u8; 8], 0, (4, 4)), None);
    }
}

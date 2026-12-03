//! The blend state a material shader's description declares
//! ([`crate::sgd5::ShaderBlock`]).
//!
//! After a description's pixel programs' list (at
//! [`ShaderBlock::states`]) come, little-endian:
//!
//! | bytes | what |
//! | --- | --- |
//! | 4 lists | four more program lists, each a u32 count and that many u32 numbers |
//! | 72 | a state record (not read here) |
//! | 16 | a second state record (not read here) |
//! | 4 | how many blend states the shader declares: 0 or 1 |
//! | 4 | with one: byte 0 alpha to coverage, byte 1 a blend per target, two bytes not known |
//! | 8 x 8 | with one: per render target, 8 bytes (below) |
//!
//! A render target's 8 bytes are, in order, whether it blends, the colour's
//! source factor, destination factor and operation, the alpha's source
//! factor, destination factor and operation, and the write mask (bits red,
//! green, blue, alpha), the factors and operations numbered as Direct3D 12
//! numbers its blend factors (zero 1, one 2, ... 19) and operations (add
//! 1 ... max 5). The parameters follow.
//!
//! Most descriptions are laid out so; some (with other state records)
//! are not, and read as [`Declared::Unread`]. A shader that declares
//! none is drawn with the state the title's code sets for its pass.

use crate::sgd5::ShaderBlock;

/// Render targets a blend state describes.
pub const TARGETS: usize = 8;

/// Bytes of the two state records before the blend states.
const STATE_RECORDS: usize = 72 + 16;

/// Program numbers a further list holds at most (more is a layout this
/// reader does not know).
const MOST_LISTED: u32 = 4096;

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
    /// Its bytes are not laid out as this reader knows.
    Unread,
}

/// The blend state `block`, a description in `file`, declares.
pub fn declared_blend(file: &[u8], block: &ShaderBlock) -> Declared {
    read_blend(file, block.states).unwrap_or(Declared::Unread)
}

fn read_blend(file: &[u8], states: usize) -> Option<Declared> {
    let mut at = states;
    for _ in 0..4 {
        let count = read_u32(file, at)?;
        if count > MOST_LISTED {
            return None;
        }
        at += 4 + 4 * count as usize;
    }
    at += STATE_RECORDS;
    match read_u32(file, at)? {
        0 => Some(Declared::None),
        1 => {
            let flags = file.get(at + 4..at + 8)?;
            let records = file.get(at + 8..at + 8 + 8 * TARGETS)?;
            let targets: Vec<TargetBlend> = records.chunks_exact(8).map(target_blend).collect::<Option<_>>()?;
            Some(Declared::Blend(BlendState { alpha_to_coverage: flags[0] != 0, independent: flags[1] != 0, targets: targets.try_into().ok()? }))
        }
        _ => None,
    }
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

    /// A description's bytes from its states on: one further list of one
    /// program, three empty, the state records, then `blend`.
    fn states(blend: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for word in [1u32, 7, 0, 0, 0] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend([0x11u8; STATE_RECORDS]);
        bytes.extend(blend);
        bytes.extend(3u32.to_le_bytes());
        bytes
    }

    #[test]
    fn a_shader_without_a_blend_state_declares_none() {
        assert_eq!(read_blend(&states(&0u32.to_le_bytes()), 0), Some(Declared::None));
    }

    #[test]
    fn a_declared_blend_state_reads_per_target() {
        let mut blend = 1u32.to_le_bytes().to_vec();
        blend.extend([0, 1, 0, 0]);
        blend.extend([1, 5, 6, 1, 2, 2, 1, 7]);
        for _ in 1..TARGETS {
            blend.extend([0, 2, 1, 1, 2, 1, 1, 0xf]);
        }
        let Some(Declared::Blend(state)) = read_blend(&states(&blend), 0) else { panic!("no blend state read") };
        assert!(state.independent && !state.alpha_to_coverage);
        assert_eq!(state.targets[0], TargetBlend { enabled: true, source: 5, destination: 6, operation: 1, source_alpha: 2, destination_alpha: 2, operation_alpha: 1, write_mask: 7 });
        assert_eq!(state.targets[7], OPAQUE);
    }

    #[test]
    fn bytes_out_of_range_are_not_a_blend_state() {
        let mut blend = 1u32.to_le_bytes().to_vec();
        blend.extend([0, 1, 0, 0]);
        for _ in 0..TARGETS {
            blend.extend([0, 2, 1, 9, 2, 1, 1, 0xf]);
        }
        assert_eq!(read_blend(&states(&blend), 0), None);
        assert_eq!(read_blend(&states(&5u32.to_le_bytes()), 0), None);
        assert_eq!(read_blend(&[0u8; 8], 0), None);
    }
}

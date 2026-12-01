//! GFX10 machine code (AMD RDNA 2): [`decode`] splits a program into
//! instructions, [`Instruction::text`] writes one in AMD's assembler
//! syntax (`v_fma_f32 v0, v4, 2.0, -1.0`).
//!
//! Opcode names and operands come from AMD's machine-readable ISA
//! specification ([`isa`]); the encodings' bit layouts from its ISA
//! reference guide ([`layout`]).

mod flow;
mod isa;
mod layout;
mod memory;
mod operand;
mod scalar;
mod text;
mod vector;

use crate::ShaderError::{self, Malformed};

/// An instruction encoding (microcode format).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Encoding {
    /// Scalar ALU, one source.
    Sop1,
    /// Scalar ALU, two sources.
    Sop2,
    /// Scalar ALU with a 16-bit constant.
    Sopk,
    /// Scalar compare.
    Sopc,
    /// Scalar program control.
    Sopp,
    /// Scalar memory.
    Smem,
    /// Vector ALU, one source.
    Vop1,
    /// Vector ALU, two sources.
    Vop2,
    /// Vector compare.
    Vopc,
    /// Vector ALU, up to three sources with modifiers.
    Vop3,
    /// Packed 16-bit vector ALU.
    Vop3p,
    /// Attribute interpolation.
    Vintrp,
    /// Local and global data share.
    Ds,
    /// Untyped buffer memory.
    Mubuf,
    /// Typed buffer memory.
    Mtbuf,
    /// Image memory.
    Mimg,
    /// Export from the shader.
    Exp,
    /// Flat memory.
    Flat,
    /// Global memory (flat encoding).
    Global,
    /// Scratch memory (flat encoding).
    Scratch,
}

/// One decoded instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    /// Byte offset in the program.
    pub offset: usize,
    /// Its encoding.
    pub encoding: Encoding,
    /// Its opcode within the encoding.
    pub opcode: u16,
    /// All its dwords: the fixed part, then any lane-control, address or
    /// literal dwords.
    pub words: Vec<u32>,
}

impl Instruction {
    /// The opcode's name, if AMD's specification defines it.
    pub fn name(&self) -> Option<&'static str> {
        isa::lookup(self.encoding, self.opcode).map(|o| o.name)
    }

    /// The instruction in assembler syntax, for a wave of 64 lanes or 32
    /// (lane masks are register pairs or single registers). An opcode the
    /// specification does not define is written `<Encoding 0x..>`.
    pub fn text(&self, wave64: bool) -> String {
        match isa::lookup(self.encoding, self.opcode) {
            Some(opcode) => text::write(self, opcode, wave64),
            None => format!("<{:?} {:#x}>", self.encoding, self.opcode),
        }
    }
}

/// Splits `code` into instructions: those control can reach from the
/// first one, following branches and falling through everything that does
/// not end the program or jump away, in offset order. Padding and data
/// between and after the program's pieces (`s_code_end`, alignment
/// `s_nop`s after a branch, code only an indirect jump reaches) are left
/// out. Fails on code that is not whole dwords, or a reachable instruction
/// cut off by the end or that no encoding starts.
pub fn decode(code: &[u8]) -> Result<Vec<Instruction>, ShaderError> {
    if !code.len().is_multiple_of(4) {
        return Err(Malformed("code is not a whole number of dwords"));
    }
    let words: Vec<u32> = code
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    let mut found = std::collections::BTreeMap::new();
    let mut pending = vec![0];
    while let Some(at) = pending.pop() {
        if at >= words.len() || found.contains_key(&at) {
            continue;
        }
        let Some(instruction) = instruction_at(&words, at)? else {
            continue;
        };
        pending.extend(flow::successors(&words, &instruction, at));
        found.insert(at, instruction);
    }
    Ok(found.into_values().collect())
}

/// The instruction starting at dword `at`; none for `s_code_end`, the
/// padding after a program.
fn instruction_at(words: &[u32], at: usize) -> Result<Option<Instruction>, ShaderError> {
    let first = words[at];
    let encoding = layout::encoding(first)
        .ok_or(Malformed("no instruction encoding starts with this dword"))?;
    let second = words.get(at + 1).copied().unwrap_or(0);
    let opcode = layout::opcode(encoding, first, second);
    if flow::is_code_end(encoding, opcode) {
        return Ok(None);
    }
    let count = layout::dwords(encoding, first, second, isa::lookup(encoding, opcode));
    let instruction = words
        .get(at..at + count)
        .ok_or(Malformed("instruction cut off by the end of the code"))?;
    Ok(Some(Instruction {
        offset: 4 * at,
        encoding,
        opcode,
        words: instruction.to_vec(),
    }))
}

#[cfg(test)]
mod tests;

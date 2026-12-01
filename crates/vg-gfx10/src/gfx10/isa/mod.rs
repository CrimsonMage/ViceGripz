//! The instruction set as data: for each encoding, its opcodes with their
//! names and explicit operands. The tables (`scalar`, `vector`, `vop3`,
//! `memory`) are generated from AMD's machine-readable ISA specification;
//! this module holds the types they are written in and the lookup.
//!
//! The specification's notice, for the generated tables:
//!
//! Copyright (c) 2026 Advanced Micro Devices, Inc., or its affiliates.
//!
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including
//! without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to
//! permit persons to whom the Software is furnished to do so, subject to
//! the following conditions:
//!
//! The above copyright notice and this permission notice shall be included
//! in all copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
//! OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
//! MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
//! IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
//! CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
//! TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
//! SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

mod memory;
mod scalar;
mod vector;
mod vop3;

use super::Encoding;

/// Where an operand's value sits in the instruction: the field names of
/// AMD's specification (each encoding places them at its own bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    Vdst,
    Sdst,
    Src0,
    Src1,
    Src2,
    Vsrc0,
    Vsrc1,
    Vsrc2,
    Vsrc3,
    Vsrc,
    Ssrc0,
    Ssrc1,
    Simm16,
    Literal,
    Sdata,
    Sbase,
    Soffset,
    Attr,
    Addr,
    Data,
    Data0,
    Data1,
    Vdata,
    Vaddr,
    Srsrc,
    Ssamp,
    Saddr,
    Tgt,
    /// No field: the operand is fixed (`vcc`, `exec`) but written.
    Implied,
}

/// What an operand's value means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A VGPR number.
    Vgpr,
    /// An operand code: SGPR, special register, constant, literal or VGPR.
    Register,
    /// An operand code naming a lane mask: as wide as the wave.
    LaneMask,
    /// `vcc`, as wide as the wave.
    Vcc,
    /// `exec`, as wide as the wave.
    Exec,
    /// A 16-bit immediate.
    Imm16,
    /// A branch offset in dwords from the next instruction.
    Label,
    /// A hardware register, offset and size (`s_getreg`, `s_setreg`).
    Hwreg,
    /// The counters `s_waitcnt` waits for.
    Waitcnt,
    /// A message, operation and stream (`s_sendmsg`).
    Sendmsg,
    /// A 32-bit constant in the literal dword.
    Imm32,
    /// An interpolated attribute and channel.
    Attribute,
    /// An interpolation parameter (`p10`, `p20`, `p0`).
    InterpParam,
    /// An export target.
    ExportTarget,
}

/// One operand of an opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Operand {
    pub field: Field,
    pub kind: Kind,
    /// Its size in bits as the specification gives it (lane masks as 64).
    pub bits: u16,
}

impl Operand {
    /// The registers it covers, at least one.
    pub fn dwords(&self) -> u16 {
        self.bits.div_ceil(32).max(1)
    }
}

/// An opcode of an encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Opcode {
    pub code: u16,
    pub name: &'static str,
    pub operands: &'static [Operand],
}

impl Opcode {
    /// Whether the opcode always takes a literal dword (`v_madak_f32`,
    /// `s_setreg_imm32_b32`).
    pub fn takes_literal(&self) -> bool {
        self.operands.iter().any(|o| o.field == Field::Literal)
    }
}

/// The tables' way of writing an operand.
pub(crate) const fn op(field: Field, kind: Kind, bits: u16) -> Operand {
    Operand { field, kind, bits }
}

/// The tables' way of writing an opcode.
pub(crate) const fn opcode(code: u16, name: &'static str, operands: &'static [Operand]) -> Opcode {
    Opcode {
        code,
        name,
        operands,
    }
}

/// The table of `encoding`.
fn table(encoding: Encoding) -> &'static [Opcode] {
    // One table per encoding.
    match encoding {
        Encoding::Sop1 => scalar::SOP1,
        Encoding::Sop2 => scalar::SOP2,
        Encoding::Sopk => scalar::SOPK,
        Encoding::Sopc => scalar::SOPC,
        Encoding::Sopp => scalar::SOPP,
        Encoding::Smem => scalar::SMEM,
        Encoding::Vop1 => vector::VOP1,
        Encoding::Vop2 => vector::VOP2,
        Encoding::Vopc => vector::VOPC,
        Encoding::Vop3 => vop3::VOP3,
        Encoding::Vop3p => vector::VOP3P,
        Encoding::Vintrp => vector::VINTRP,
        Encoding::Ds => memory::DS,
        Encoding::Mubuf => memory::MUBUF,
        Encoding::Mtbuf => memory::MTBUF,
        Encoding::Mimg => memory::MIMG,
        Encoding::Exp => memory::EXP,
        Encoding::Flat => memory::FLAT,
        Encoding::Global => memory::GLOBAL,
        Encoding::Scratch => memory::SCRATCH,
    }
}

/// The opcode `code` of `encoding`, if the specification defines it.
pub(crate) fn lookup(encoding: Encoding, code: u16) -> Option<&'static Opcode> {
    let table = table(encoding);
    table
        .binary_search_by_key(&code, |o| o.code)
        .ok()
        .map(|index| &table[index])
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Encoding; 20] = [
        Encoding::Sop1,
        Encoding::Sop2,
        Encoding::Sopk,
        Encoding::Sopc,
        Encoding::Sopp,
        Encoding::Smem,
        Encoding::Vop1,
        Encoding::Vop2,
        Encoding::Vopc,
        Encoding::Vop3,
        Encoding::Vop3p,
        Encoding::Vintrp,
        Encoding::Ds,
        Encoding::Mubuf,
        Encoding::Mtbuf,
        Encoding::Mimg,
        Encoding::Exp,
        Encoding::Flat,
        Encoding::Global,
        Encoding::Scratch,
    ];

    /// The lookup bisects: every table must be sorted, without repeats.
    #[test]
    fn tables_are_sorted_by_opcode() {
        for encoding in ALL {
            let codes: Vec<u16> = table(encoding).iter().map(|o| o.code).collect();
            assert!(codes.windows(2).all(|w| w[0] < w[1]), "{encoding:?}");
            assert!(!codes.is_empty(), "{encoding:?}");
        }
    }

    #[test]
    fn looks_up_opcodes() {
        assert_eq!(lookup(Encoding::Sopp, 1).map(|o| o.name), Some("s_endpgm"));
        assert_eq!(
            lookup(Encoding::Vop2, 33).map(|o| o.name),
            Some("v_madak_f32")
        );
        assert!(lookup(Encoding::Vop2, 33).is_some_and(Opcode::takes_literal));
        assert!(lookup(Encoding::Vop3, 0x3FF).is_none());
    }
}

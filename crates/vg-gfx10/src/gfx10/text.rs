//! Writing an instruction as text: a view over its fields, the text of one
//! operand as the opcode table describes it, and the dispatch to each
//! encoding family's own rules ([`super::scalar`], [`super::vector`],
//! [`super::memory`]).
//!
//! The syntax is AMD's assembler syntax: the mnemonic, the operands
//! separated by `, `, then modifiers separated by spaces.

use super::isa::{Field, Kind, Opcode, Operand};
use super::layout::{self, DPP8, DPP8_FI, DPP16, SDWA};
use super::{Encoding, Instruction, memory, operand, scalar, vector};

/// An instruction with its opcode's description, for one wave size.
pub(super) struct View<'a> {
    pub instruction: &'a Instruction,
    pub opcode: &'static Opcode,
    pub wave64: bool,
}

impl View<'_> {
    /// The value of `field`, 0 where the encoding has none.
    pub fn field(&self, field: Field) -> u32 {
        layout::field(self.instruction.encoding, field, &self.instruction.words).unwrap_or(0)
    }

    /// `width` bits of dword `word` from bit `shift` (0 past the end).
    pub fn bits(&self, word: usize, shift: u32, width: u32) -> u32 {
        self.instruction
            .words
            .get(word)
            .map_or(0, |&w| layout::bits(w, shift, width))
    }

    /// Bit `bit` of dword `word`.
    pub fn bit(&self, word: usize, bit: u32) -> bool {
        self.bits(word, bit, 1) == 1
    }

    /// The registers of a lane mask: two in a wave of 64, else one.
    pub fn mask_dwords(&self) -> u16 {
        if self.wave64 { 2 } else { 1 }
    }

    /// The extra dword of lane controls a VOP1, VOP2 or VOPC instruction
    /// takes in place of its first source, if it has one: SDWA, DPP16 or DPP8.
    pub fn lane_controls(&self) -> Option<u16> {
        let alu = matches!(
            self.instruction.encoding,
            Encoding::Vop1 | Encoding::Vop2 | Encoding::Vopc
        );
        let code = self.bits(0, 0, 9) as u16;
        (alu && matches!(code, SDWA | DPP16 | DPP8 | DPP8_FI)).then_some(code)
    }

    /// The literal dword of a scalar or vector ALU instruction, if it has one.
    pub fn literal(&self) -> Option<u32> {
        let fixed = match self.instruction.encoding {
            Encoding::Sop1 | Encoding::Sop2 | Encoding::Sopk | Encoding::Sopc | Encoding::Sopp => 1,
            Encoding::Vop1 | Encoding::Vop2 | Encoding::Vopc => {
                1 + usize::from(self.lane_controls().is_some())
            }
            Encoding::Vop3 | Encoding::Vop3p => 2,
            _ => return None,
        };
        let words = &self.instruction.words;
        (words.len() > fixed).then(|| words[words.len() - 1])
    }

    /// The text of `operand` as the opcode table describes it.
    pub fn operand(&self, operand: &Operand) -> String {
        let value = self.field(operand.field);
        // One arm per kind of operand value.
        match operand.kind {
            Kind::Vgpr => operand::vgpr(value as u16, operand.dwords()),
            Kind::Register => operand::source(value as u16, operand.dwords(), self.literal()),
            Kind::LaneMask => operand::source(value as u16, self.mask_dwords(), self.literal()),
            Kind::Vcc => operand::source(VCC, self.mask_dwords(), None),
            Kind::Exec => operand::source(EXEC, self.mask_dwords(), None),
            Kind::Imm16 => format!("0x{value:04x}"),
            Kind::Label => label(self.instruction.offset, value as u16),
            Kind::Hwreg => hwreg(value),
            Kind::Waitcnt => waitcnt(value),
            Kind::Sendmsg => sendmsg(value),
            Kind::Imm32 => operand::literal(self.literal().unwrap_or(0)),
            Kind::Attribute => self.attribute(value),
            Kind::InterpParam => interp_param(value),
            Kind::ExportTarget => export_target(value),
        }
    }

    /// An attribute and channel, `attr3.y`. VINTRP's field has the channel
    /// in bits 0-1 and the attribute above; VOP3's source field the
    /// attribute in bits 0-5 and the channel in 6-7.
    fn attribute(&self, value: u32) -> String {
        let (attribute, channel) = match self.instruction.encoding {
            Encoding::Vintrp => (value >> 2, value & 3),
            _ => (value & 0x3F, (value >> 6) & 3),
        };
        format!("attr{attribute}.{}", ["x", "y", "z", "w"][channel as usize])
    }

    /// Every operand of the opcode, written as the table describes it.
    pub fn operands(&self) -> Vec<String> {
        self.opcode
            .operands
            .iter()
            .map(|o| self.operand(o))
            .collect()
    }
}

/// Operand codes of `vcc` and `exec` (their low halves).
const VCC: u16 = 106;
const EXEC: u16 = 126;

/// The instruction as text.
pub(super) fn write(instruction: &Instruction, opcode: &'static Opcode, wave64: bool) -> String {
    let view = View {
        instruction,
        opcode,
        wave64,
    };
    // One writer per encoding family.
    match instruction.encoding {
        Encoding::Sop1 | Encoding::Sop2 | Encoding::Sopk | Encoding::Sopc | Encoding::Sopp => {
            scalar::sop(&view)
        }
        Encoding::Smem => scalar::smem(&view),
        Encoding::Vop1
        | Encoding::Vop2
        | Encoding::Vopc
        | Encoding::Vop3
        | Encoding::Vop3p
        | Encoding::Vintrp => vector::write(&view),
        Encoding::Ds => memory::ds(&view),
        Encoding::Mubuf | Encoding::Mtbuf => memory::buffer(&view),
        Encoding::Mimg => memory::image(&view),
        Encoding::Exp => memory::export(&view),
        Encoding::Flat | Encoding::Global | Encoding::Scratch => memory::flat(&view),
    }
}

/// `name operand, operand modifier modifier`.
pub(super) fn join(name: &str, operands: &[String], modifiers: &[String]) -> String {
    let mut out = name.to_owned();
    if !operands.is_empty() {
        out.push(' ');
        out.push_str(&operands.join(", "));
    }
    for modifier in modifiers {
        out.push(' ');
        out.push_str(modifier);
    }
    out
}

/// Appends the modifier `name` when `set`.
pub(super) fn flag(modifiers: &mut Vec<String>, set: bool, name: &str) {
    if set {
        modifiers.push(name.to_owned());
    }
}

/// A branch target: the byte offset `dwords` (signed) after the next
/// instruction, which is 4 bytes after a branch's `offset`.
fn label(offset: usize, dwords: u16) -> String {
    let target = offset as i64 + 4 + 4 * i64::from(dwords as i16);
    format!("label_{target:04X}")
}

/// `hwreg(HW_REG_MODE, 2, 2)`: register, first bit and bit count; the
/// last two only when they are not the whole register.
fn hwreg(value: u32) -> String {
    let id = value & 0x3F;
    let (offset, size) = ((value >> 6) & 0x1F, ((value >> 11) & 0x1F) + 1);
    let name = hwreg_name(id).map_or_else(|| id.to_string(), str::to_owned);
    if offset == 0 && size == 32 {
        format!("hwreg({name})")
    } else {
        format!("hwreg({name}, {offset}, {size})")
    }
}

/// The hardware registers of AMD's RDNA 2 specification (`OPR_HWREG`).
fn hwreg_name(id: u32) -> Option<&'static str> {
    // A flat table of the specification's values.
    Some(match id {
        1 => "HW_REG_MODE",
        2 => "HW_REG_STATUS",
        3 => "HW_REG_TRAPSTS",
        5 => "HW_REG_GPR_ALLOC",
        6 => "HW_REG_LDS_ALLOC",
        7 => "HW_REG_IB_STS",
        8 => "HW_REG_PC_LO",
        9 => "HW_REG_PC_HI",
        10 => "HW_REG_INST_DW0",
        13 => "HW_REG_IB_DBG1",
        14 => "HW_REG_FLUSH_IB",
        15 => "HW_REG_SH_MEM_BASES",
        16 => "HW_REG_SHADER_TBA_LO",
        17 => "HW_REG_SHADER_TBA_HI",
        18 => "HW_REG_SHADER_TMA_LO",
        19 => "HW_REG_SHADER_TMA_HI",
        20 => "HW_REG_SHADER_FLAT_SCRATCH_LO",
        21 => "HW_REG_SHADER_FLAT_SCRATCH_HI",
        23 => "HW_REG_HW_ID1",
        24 => "HW_REG_HW_ID2",
        25 => "HW_REG_POPS_PACKER",
        26 => "HW_REG_SCHED_MODE",
        27 => "HW_REG_VGPR_OFFSET",
        28 => "HW_REG_IB_STS2",
        29 => "HW_REG_SHADER_CYCLES",
        _ => return None,
    })
}

/// The counters `s_waitcnt` waits for, those below their maximum:
/// `vmcnt(0) & lgkmcnt(2)`; the raw value when it waits for all three or
/// none.
fn waitcnt(value: u32) -> String {
    let vm = (value & 0xF) | ((value >> 14) & 3) << 4;
    let exp = (value >> 4) & 7;
    let lgkm = (value >> 8) & 0x3F;
    let counters = [
        ("vmcnt", vm, 0x3F),
        ("expcnt", exp, 7),
        ("lgkmcnt", lgkm, 0x3F),
    ];
    let waits: Vec<String> = counters
        .iter()
        .filter(|(_, count, max)| count != max)
        .map(|(name, count, _)| format!("{name}({count})"))
        .collect();
    if waits.is_empty() || waits.len() == counters.len() {
        format!("0x{value:04x}")
    } else {
        waits.join(" & ")
    }
}

/// The geometry-shader messages, whose stream matters only with an operation.
const MSG_GS: u32 = 2;
const MSG_GS_DONE: u32 = 3;

/// `sendmsg(MSG_GS, GS_OP_EMIT, 0)`: message, operation and stream (no
/// stream for a geometry message without an operation).
fn sendmsg(value: u32) -> String {
    let message = value & 0xF;
    let name = message_name(message).map_or_else(|| message.to_string(), str::to_owned);
    let operation = (value >> 4) & 3;
    let operation_name =
        ["GS_OP_NOP", "GS_OP_CUT", "GS_OP_EMIT", "GS_OP_EMIT_CUT"][operation as usize];
    if matches!(message, MSG_GS | MSG_GS_DONE) && operation == 0 {
        return format!("sendmsg({name}, {operation_name})");
    }
    format!("sendmsg({name}, {operation_name}, {})", (value >> 8) & 3)
}

/// The messages of AMD's RDNA 2 specification (`OPR_SENDMSG`).
fn message_name(message: u32) -> Option<&'static str> {
    // A flat table of the specification's values.
    Some(match message {
        1 => "MSG_INTERRUPT",
        2 => "MSG_GS",
        3 => "MSG_GS_DONE",
        4 => "MSG_SAVEWAVE",
        5 => "MSG_STALL_WAVE_GEN",
        6 => "MSG_HALT_WAVES",
        7 => "MSG_ORDERED_PS_DONE",
        9 => "MSG_GS_ALLOC_REQ",
        10 => "MSG_GET_DOORBELL",
        11 => "MSG_GET_DDID",
        15 => "MSG_SYSMSG",
        _ => return None,
    })
}

/// An interpolation parameter.
fn interp_param(value: u32) -> String {
    match value {
        0 => "p10".to_owned(),
        1 => "p20".to_owned(),
        2 => "p0".to_owned(),
        other => format!("p{other}?"),
    }
}

/// An export target (`OPR_TGT`).
pub(super) fn export_target(value: u32) -> String {
    match value {
        0..=7 => format!("mrt{value}"),
        8 => "mrtz".to_owned(),
        9 => "null".to_owned(),
        12..=16 => format!("pos{}", value - 12),
        20 => "prim".to_owned(),
        32..=63 => format!("param{}", value - 32),
        other => format!("invalid_target_{other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_count_from_the_next_instruction() {
        assert_eq!(label(0x2FC, 2), "label_0308");
        assert_eq!(label(0x900, (-7i16) as u16), "label_08E8");
        assert_eq!(label(0x1_0000, 3), "label_10010");
    }

    #[test]
    fn hardware_registers() {
        assert_eq!(hwreg(20 | 31 << 11), "hwreg(HW_REG_SHADER_FLAT_SCRATCH_LO)");
        assert_eq!(hwreg(1 | 2 << 6 | 1 << 11), "hwreg(HW_REG_MODE, 2, 2)");
        assert_eq!(hwreg(4 | 31 << 11), "hwreg(4)");
    }

    #[test]
    fn wait_counters() {
        assert_eq!(waitcnt(0x3F70), "vmcnt(0)");
        assert_eq!(waitcnt(0xC07F), "lgkmcnt(0)");
        assert_eq!(waitcnt(0xFF0F), "expcnt(0)");
        assert_eq!(waitcnt(0x3F12), "vmcnt(2) & expcnt(1)");
        assert_eq!(waitcnt(0), "0x0000");
        assert_eq!(waitcnt(0xFF7F), "0xff7f");
    }

    #[test]
    fn messages_attributes_and_targets() {
        assert_eq!(sendmsg(0x22), "sendmsg(MSG_GS, GS_OP_EMIT, 0)");
        assert_eq!(sendmsg(0x09), "sendmsg(MSG_GS_ALLOC_REQ, GS_OP_NOP, 0)");
        assert_eq!(sendmsg(0x10E), "sendmsg(14, GS_OP_NOP, 1)");
        assert_eq!(sendmsg(0x03), "sendmsg(MSG_GS_DONE, GS_OP_NOP)");
        assert_eq!(interp_param(2), "p0");
        assert_eq!(export_target(12), "pos0");
        assert_eq!(export_target(33), "param1");
        assert_eq!(export_target(8), "mrtz");
    }
}

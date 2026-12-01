//! Text of vector ALU instructions: VOP1, VOP2 and VOPC (plain, or with an
//! SDWA or DPP dword), VOP3 with its source modifiers, packed VOP3P and
//! interpolation.
//!
//! Modifiers are written as AMD's assembler does: `-x` negated, `abs(x)`
//! absolute, `sext(x)` sign-extended; output modifiers `mul:2`, `mul:4`,
//! `div:2` and `clamp`; SDWA selects (`src0_sel:WORD_1`) where they are not
//! the whole dword.

use super::Encoding;
use super::isa::{Field, Kind, Operand};
use super::layout::{DPP16, SDWA};
use super::operand;
use super::text::{View, flag, join};

/// The SDWA select of a whole dword, and the destination's default
/// "unused bits" setting (pad with zeros).
const SELECT_DWORD: u32 = 6;
const UNUSED_PAD: u32 = 0;

/// Any vector ALU instruction.
pub(super) fn write(view: &View) -> String {
    match (view.instruction.encoding, view.lane_controls()) {
        (Encoding::Vop3, _) => vop3(view),
        (Encoding::Vop3p, _) => vop3p(view),
        (_, Some(SDWA)) => sdwa(view),
        (_, Some(DPP16)) => dpp16(view),
        (_, Some(_)) => dpp8(view),
        _ => join(view.opcode.name, &view.operands(), &[]),
    }
}

/// The index of a source field (0, 1, 2), if `field` is one.
fn source_index(field: Field) -> Option<u32> {
    match field {
        Field::Src0 => Some(0),
        Field::Src1 => Some(1),
        Field::Src2 => Some(2),
        _ => None,
    }
}

/// `text` with negation and absolute value applied.
fn with_modifiers(text: String, negate: bool, absolute: bool) -> String {
    let text = if absolute {
        format!("abs({text})")
    } else {
        text
    };
    if negate { format!("-{text}") } else { text }
}

/// The output modifiers: a multiply or divide, then clamp.
fn output_modifiers(omod: u32, clamp: bool) -> Vec<String> {
    let mut out = Vec::new();
    match omod {
        1 => out.push("mul:2".to_owned()),
        2 => out.push("mul:4".to_owned()),
        3 => out.push("div:2".to_owned()),
        _ => {}
    }
    flag(&mut out, clamp, "clamp");
    out
}

/// The lane permutes, whose op_sel bits are fetch-inactive and bound control.
const PERMLANE_OPCODES: [u16; 2] = [0x377, 0x378];

/// VOP3: sources with their abs, neg and op_sel bits (`sel_hi(x)`: the
/// high half of a 16-bit source); interpolation's `high`; output
/// modifiers. An opcode without operands (`v_nop`) is its name alone,
/// whatever its other bits hold.
fn vop3(view: &View) -> String {
    if view.opcode.operands.is_empty() {
        return view.opcode.name.to_owned();
    }
    let permlane = PERMLANE_OPCODES.contains(&view.instruction.opcode);
    let operands: Vec<String> = view
        .opcode
        .operands
        .iter()
        .map(|o| vop3_operand(view, o, permlane))
        .collect();
    let mut modifiers = Vec::new();
    let high = view
        .opcode
        .operands
        .iter()
        .any(|o| o.kind == Kind::Attribute && view.field(o.field) & 0x100 != 0);
    flag(&mut modifiers, high, "high");
    flag(&mut modifiers, permlane && view.bit(0, 11), "fi:1");
    flag(&mut modifiers, permlane && view.bit(0, 12), "bound_ctrl:1");
    modifiers.extend(output_modifiers(view.bits(1, 27, 2), view.bit(0, 15)));
    join(view.opcode.name, &operands, &modifiers)
}

/// One VOP3 operand. VOP3b (a scalar destination in place of the abs and
/// op_sel bits) has no abs or op_sel; the lane permutes' op_sel bits are
/// not selects.
fn vop3_operand(view: &View, operand: &Operand, permlane: bool) -> String {
    let text = view.operand(operand);
    let Some(index) = source_index(operand.field) else {
        return text;
    };
    if operand.kind == Kind::Attribute {
        return text;
    }
    let vop3b = view.opcode.operands.iter().any(|o| o.field == Field::Sdst);
    let high_half = !vop3b && !permlane && view.bit(0, 11 + index);
    let text = if high_half {
        format!("sel_hi({text})")
    } else {
        text
    };
    with_modifiers(
        text,
        view.bit(1, 29 + index),
        !vop3b && view.bit(0, 8 + index),
    )
}

/// The mixed-precision multiply-adds, whose op_sel_hi says "16-bit" and
/// whose neg_hi means absolute value.
const MIX_OPCODES: [u16; 3] = [32, 33, 34];

/// VOP3P: each source's halves as op_sel and op_sel_hi pick them, with
/// neg and neg_hi; clamp.
fn vop3p(view: &View) -> String {
    let mix = MIX_OPCODES.contains(&view.instruction.opcode);
    let operands: Vec<String> = view
        .opcode
        .operands
        .iter()
        .map(|operand| match source_index(operand.field) {
            Some(index) => packed_source(view, view.operand(operand), index, mix),
            None => view.operand(operand),
        })
        .collect();
    let mut modifiers = Vec::new();
    flag(&mut modifiers, view.bit(0, 15), "clamp");
    join(view.opcode.name, &operands, &modifiers)
}

/// One VOP3P source with its half selects and negations: a packed
/// source's negations inside its selects (`sel_lo(-v1)`), a mixed-precision
/// source's outside (`-sel_lo(s1)`).
fn packed_source(view: &View, text: String, index: u32, mix: bool) -> String {
    let low_from_high = view.bit(0, 11 + index);
    let high_from_high = match index {
        2 => view.bit(0, 14),
        _ => view.bit(1, 27 + index),
    };
    let negate = view.bit(1, 29 + index);
    let negate_high = view.bit(0, 8 + index);
    if mix {
        let selected = match (high_from_high, low_from_high) {
            (false, _) => text,
            (true, false) => format!("sel_lo({text})"),
            (true, true) => format!("sel_hi({text})"),
        };
        return with_modifiers(selected, negate, negate_high);
    }
    let text = match (negate, negate_high) {
        (true, true) => format!("-{text}"),
        (true, false) => format!("neg_lo({text})"),
        (false, true) => format!("neg_hi({text})"),
        (false, false) => text,
    };
    match (low_from_high, high_from_high) {
        (false, true) => text,
        (false, false) => format!("sel_lo({text})"),
        (true, true) => format!("sel_hi({text})"),
        (true, false) => format!("sel_hi_lo({text})"),
    }
}

/// The names of SDWA selects.
fn select(value: u32) -> &'static str {
    [
        "BYTE_0", "BYTE_1", "BYTE_2", "BYTE_3", "WORD_0", "WORD_1", "DWORD", "invalid",
    ][(value & 7) as usize]
}

/// VOP1, VOP2 or VOPC with an SDWA dword: sources from the SDWA dword (a
/// VGPR, or an SGPR where S0/S1 say so) with sext, neg and abs; a compare's
/// destination from SDST where SD says so; selects that are not the whole
/// dword.
fn sdwa(view: &View) -> String {
    let operands: Vec<String> = view
        .opcode
        .operands
        .iter()
        .map(|o| sdwa_operand(view, o))
        .collect();
    let mut modifiers = Vec::new();
    if view.instruction.encoding != Encoding::Vopc {
        modifiers.extend(output_modifiers(view.bits(1, 14, 2), view.bit(1, 13)));
        if view.bits(1, 8, 3) != SELECT_DWORD {
            modifiers.push(format!("dst_sel:{}", select(view.bits(1, 8, 3))));
        }
        if view.bits(1, 11, 2) != UNUSED_PAD {
            let unused = ["UNUSED_PAD", "UNUSED_SEXT", "UNUSED_PRESERVE", "invalid"]
                [view.bits(1, 11, 2) as usize];
            modifiers.push(format!("dst_unused:{unused}"));
        }
    }
    if view.bits(1, 16, 3) != SELECT_DWORD {
        modifiers.push(format!("src0_sel:{}", select(view.bits(1, 16, 3))));
    }
    if view.instruction.encoding != Encoding::Vop1 && view.bits(1, 24, 3) != SELECT_DWORD {
        modifiers.push(format!("src1_sel:{}", select(view.bits(1, 24, 3))));
    }
    join(view.opcode.name, &operands, &modifiers)
}

/// One operand of an SDWA instruction.
fn sdwa_operand(view: &View, operand: &Operand) -> String {
    match (operand.field, operand.kind) {
        (Field::Src0, _) => sdwa_source(view, view.bits(1, 0, 8), 23, 16),
        (Field::Vsrc1, _) => sdwa_source(view, view.bits(0, 9, 8), 31, 24),
        (Field::Implied, Kind::Vcc)
            if view.instruction.encoding == Encoding::Vopc && view.bit(1, 15) =>
        {
            operand::source(view.bits(1, 8, 7) as u16, view.mask_dwords(), None)
        }
        _ => view.operand(operand),
    }
}

/// An SDWA source: `register` is a VGPR, or an SGPR code when the bit
/// `scalar_bit` of the SDWA dword is set; its modifiers follow its select.
fn sdwa_source(view: &View, register: u32, scalar_bit: u32, select_shift: u32) -> String {
    let text = if view.bit(1, scalar_bit) {
        operand::source(register as u16, 1, None)
    } else {
        operand::vgpr(register as u16, 1)
    };
    let text = if view.bit(1, select_shift + 3) {
        format!("sext({text})")
    } else {
        text
    };
    with_modifiers(
        text,
        view.bit(1, select_shift + 4),
        view.bit(1, select_shift + 5),
    )
}

/// VOP1 or VOP2 with a DPP16 dword: the first source from it with neg and
/// abs, then the lane pattern, the row and bank masks where they leave
/// lanes out, `bound_ctrl:1` (out-of-row lanes read 0) and `fi:1`.
fn dpp16(view: &View) -> String {
    let operands: Vec<String> = view
        .opcode
        .operands
        .iter()
        .map(|o| match o.field {
            Field::Src0 => with_modifiers(
                operand::vgpr(view.bits(1, 0, 8) as u16, o.dwords()),
                view.bit(1, 20),
                view.bit(1, 21),
            ),
            Field::Vsrc1 => with_modifiers(view.operand(o), view.bit(1, 22), view.bit(1, 23)),
            _ => view.operand(o),
        })
        .collect();
    let mut modifiers = vec![dpp_control(view.bits(1, 8, 9))];
    let (row_mask, bank_mask) = (view.bits(1, 28, 4), view.bits(1, 24, 4));
    if row_mask != 0xF {
        modifiers.push(format!("row_mask:0x{row_mask:x}"));
    }
    if bank_mask != 0xF {
        modifiers.push(format!("bank_mask:0x{bank_mask:x}"));
    }
    flag(&mut modifiers, view.bit(1, 19), "bound_ctrl:1");
    flag(&mut modifiers, view.bit(1, 18), "fi:1");
    join(view.opcode.name, &operands, &modifiers)
}

/// A DPP16 lane pattern (AMD's DPP_CTRL enumeration).
fn dpp_control(control: u32) -> String {
    let low = control & 0xF;
    match control {
        0x000..=0x0FF => {
            let lanes: Vec<String> = (0..4)
                .map(|i| ((control >> (2 * i)) & 3).to_string())
                .collect();
            format!("quad_perm:[{}]", lanes.join(","))
        }
        0x101..=0x10F => format!("row_shl:{low}"),
        0x111..=0x11F => format!("row_shr:{low}"),
        0x121..=0x12F => format!("row_ror:{low}"),
        0x140 => "row_mirror".to_owned(),
        0x141 => "row_half_mirror".to_owned(),
        0x150..=0x15F => format!("row_share:{low}"),
        0x160..=0x16F => format!("row_xmask:{low}"),
        other => format!("dpp_ctrl:0x{other:x}"),
    }
}

/// VOP1 or VOP2 with a DPP8 dword: the first source from it, then each
/// lane's source within its group of eight.
fn dpp8(view: &View) -> String {
    let operands: Vec<String> = view
        .opcode
        .operands
        .iter()
        .map(|o| match o.field {
            Field::Src0 => operand::vgpr(view.bits(1, 0, 8) as u16, o.dwords()),
            _ => view.operand(o),
        })
        .collect();
    let lanes: Vec<String> = (0..8)
        .map(|i| view.bits(1, 8 + 3 * i, 3).to_string())
        .collect();
    let mut modifiers = vec![format!("dpp8:[{}]", lanes.join(","))];
    flag(
        &mut modifiers,
        view.bits(0, 0, 9) == u32::from(super::layout::DPP8_FI),
        "fi:1",
    );
    join(view.opcode.name, &operands, &modifiers)
}

//! Text of scalar instructions: the SOP encodings, whose operands the
//! opcode table describes fully, and scalar memory loads.

use super::isa::Field;
use super::operand;
use super::text::{View, flag, join};

/// SOP1, SOP2, SOPK, SOPC and SOPP: the operands as the table lists them.
pub(super) fn sop(view: &View) -> String {
    join(view.opcode.name, &view.operands(), &[])
}

/// The SOFFSET code that means "no register offset".
const NULL: u32 = 125;

/// SMEM: data and base registers, then the offset: the immediate (as six
/// hex digits), the offset register, or both; `null` when there is neither.
pub(super) fn smem(view: &View) -> String {
    let mut operands = Vec::new();
    for operand in view.opcode.operands {
        match operand.field {
            Field::Soffset => operands.push(offset(view)),
            _ => operands.push(view.operand(operand)),
        }
    }
    let mut modifiers = Vec::new();
    flag(&mut modifiers, view.bit(0, 16), "glc");
    flag(&mut modifiers, view.bit(0, 14), "dlc");
    join(view.opcode.name, &operands, &modifiers)
}

/// The SMEM offset operand.
fn offset(view: &View) -> String {
    let register = view.field(Field::Soffset);
    let immediate = view.bits(1, 0, 21);
    match (register, immediate) {
        (NULL, 0) => "null".to_owned(),
        (NULL, _) => format!("0x{immediate:06x}"),
        (_, 0) => operand::source(register as u16, 1, None),
        _ => format!(
            "{} offset:0x{immediate:06x}",
            operand::source(register as u16, 1, None)
        ),
    }
}

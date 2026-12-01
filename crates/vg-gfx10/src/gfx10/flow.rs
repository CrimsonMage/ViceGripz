//! Where control goes after an instruction: the next one, a branch target,
//! both, or nowhere (the end of the program, a jump to an address only
//! known at run time). The branches and their semantics are those of AMD's
//! RDNA 2 ISA reference ("Program Flow Control").
//!
//! A jump too far for a branch's 16-bit offset is compiled as
//! `s_getpc_b64 s[n:n+1]`, `s_add_u32 sn, sn, lit` (or `s_sub_u32`),
//! `s_addc_u32 sn+1, sn+1, 0` (or `s_subb_u32`), `s_setpc_b64 s[n:n+1]`
//! (`s_swappc_b64` for a call); its target is worked out from those four.

use super::layout::bits;
use super::{Encoding, Instruction};

/// SOPP opcodes that end the program: `s_endpgm`, `s_endpgm_saved`,
/// `s_endpgm_ordered_ps_done`.
const ENDS: [u16; 3] = [1, 27, 30];
/// SOPP `s_branch`.
const BRANCH: u16 = 2;
/// SOPP conditional branches: on SCC, VCC and EXEC, and the debugger's.
const CONDITIONAL: [u16; 10] = [4, 5, 6, 7, 8, 9, 23, 24, 25, 26];
/// SOPP `s_code_end`.
const CODE_END: u16 = 31;
/// SOP1 `s_getpc_b64`, `s_setpc_b64` (a jump to an address in SGPRs) and
/// `s_swappc_b64` (a call).
const GET_PC: u32 = 31;
const SET_PC: u16 = 32;
const SWAP_PC: u16 = 33;
/// SOP2 `s_add_u32`, `s_sub_u32`, `s_addc_u32`, `s_subb_u32`.
const ADD: u32 = 0;
const SUB: u32 = 1;
const ADD_CARRY: u32 = 4;
const SUB_BORROW: u32 = 5;
/// Source codes of the literal and of the constant 0.
const LITERAL: u32 = 255;
const ZERO: u32 = 128;

/// Whether this is `s_code_end`, the padding after a program.
pub(super) fn is_code_end(encoding: Encoding, opcode: u16) -> bool {
    encoding == Encoding::Sopp && opcode == CODE_END
}

/// The dword offsets control can go to after `instruction`, which starts
/// at dword `at` of `words`.
pub(super) fn successors(words: &[u32], instruction: &Instruction, at: usize) -> Vec<usize> {
    let next = at + instruction.words.len();
    match (instruction.encoding, instruction.opcode) {
        (Encoding::Sopp, op) if ENDS.contains(&op) => Vec::new(),
        (Encoding::Sopp, BRANCH) => target(instruction, next).into_iter().collect(),
        (Encoding::Sopp, op) if CONDITIONAL.contains(&op) => target(instruction, next)
            .into_iter()
            .chain([next])
            .collect(),
        (Encoding::Sop1, SET_PC) => long_jump_target(words, at).into_iter().collect(),
        (Encoding::Sop1, SWAP_PC) => long_jump_target(words, at)
            .into_iter()
            .chain([next])
            .collect(),
        _ => vec![next],
    }
}

/// The target of the long jump whose `s_setpc_b64` or `s_swappc_b64` is at
/// dword `at`, if the four instructions before it compute one.
fn long_jump_target(words: &[u32], at: usize) -> Option<usize> {
    let start = at.checked_sub(4)?;
    let [get_pc, add, literal, carry, set_pc] = *words.get(start..=at)? else {
        return None;
    };
    let pair = bits(set_pc, 0, 8);
    let sop1 = |word: u32, op: u32, sdst: u32| {
        word >> 23 == 0x17D && bits(word, 8, 8) == op && bits(word, 16, 7) == sdst
    };
    let sop2 = |word: u32, op: u32, register: u32, source: u32| {
        word >> 30 == 0b10
            && bits(word, 23, 7) == op
            && bits(word, 16, 7) == register
            && bits(word, 0, 8) == register
            && bits(word, 8, 8) == source
    };
    if !sop1(get_pc, GET_PC, pair) {
        return None;
    }
    // the program counter s_getpc_b64 reads is that of the next instruction
    let base = start as i64 + 1;
    let distance = i64::from(literal) / 4;
    let target = if sop2(add, ADD, pair, LITERAL) && sop2(carry, ADD_CARRY, pair + 1, ZERO) {
        base + distance
    } else if sop2(add, SUB, pair, LITERAL) && sop2(carry, SUB_BORROW, pair + 1, ZERO) {
        base - distance
    } else {
        return None;
    };
    usize::try_from(target).ok()
}

/// A branch's target: its signed 16-bit offset in dwords from the next
/// instruction; none before the start of the code.
fn target(instruction: &Instruction, next: usize) -> Option<usize> {
    let offset = i64::from(instruction.words[0] as u16 as i16);
    usize::try_from(next as i64 + offset).ok()
}

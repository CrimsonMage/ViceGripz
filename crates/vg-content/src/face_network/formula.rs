//! The formula program of a compute scheme: how the title turns a head's
//! scheme slots (its face controls and named float parameters) into the
//! face graph's input features (the evaluator's feed, *Formula input,
//! complete*, C1-C4).
//!
//! The program is the `.#cgc` of the scheme's own compute graph (packs
//! nested archive 40, named as the scheme; that graph holds one op, type
//! 0x4e, the Formula), run by the title's `CS_FormulaOperation`
//! interpreter. Layout, as offsets into the `.#cgc`'s graphics segment
//! (which starts at file 0xb0), READ from the interpreter:
//!
//! - [`CONSTANTS`]: the half-float constants;
//! - [`PROGRAM`]: the program, a stream of 16-bit units. Units 0-3 are
//!   the counts of inputs, constants and sections and a fourth number
//!   (12 in every program seen; kept, meaning not known); unit
//!   [`SECTION_TABLE`] + k is section k's start in units from the
//!   program's.
//! - A section is an entry count, then its entries: a 16-bit marker each;
//!   0 is an empty step (one unit), anything else an instruction at the
//!   next multiple of [`ALIGN`] units after the marker. An instruction is
//!   byte-packed: the opcode (a byte), the destination (16 bits), the lane
//!   count (16 bits), then per lane its operands, 16 bits each (none, one
//!   or two by opcode; a store's lane is an output index and a value).
//!   The walk goes on at the first unit past the instruction's last byte.
//!
//! Execution (READ): all sections run together, entry j of every section
//! being one step, with a barrier between steps; lane i of an instruction
//! writes the value at `destination + 4 * i` ([`LANE_STRIDE`]). Values
//! are one half-float array: the inputs from 0, the constants from the
//! inputs' count rounded up to 4, the temporaries after the constants
//! (rounded up to 4). Every program surveyed writes each temporary before
//! it reads it under this schedule, and each output once (MEASURED by the
//! evaluator on the 16 programs of archive 40), so within a step the order
//! does not matter; [`Formula::run`] runs steps in order and sections in
//! order within one.

use super::half;

/// Where the constants lie in the graphics segment.
pub const CONSTANTS: usize = 0x00;
/// Where the program starts in the graphics segment.
pub const PROGRAM: usize = 0x50;
/// The program's unit holding section 0's start; the others follow.
pub const SECTION_TABLE: usize = 8;
/// Instructions start at multiples of this many units.
pub const ALIGN: usize = 8;
/// Lane i of an instruction writes this many values past lane i - 1.
pub const LANE_STRIDE: usize = 4;
/// The instruction header's bytes: opcode, destination, lane count.
const HEADER_BYTES: usize = 5;
/// More sections, lanes or values than any program could hold: a file
/// that states them does not read.
const MOST_SECTIONS: usize = 1024;

/// What an instruction does (READ: the interpreter's opcode compare
/// chain). Arithmetic results are rounded to a half float.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// 1: no operands, no store (a no-op or a sync); in none of the
    /// programs surveyed.
    Sync,
    /// 2: per lane, output[index] = value.
    Store,
    Add,
    Sub,
    Mul,
    /// a × (1 / b), the reciprocal rounded first.
    Div,
    Abs,
    Neg,
    Min,
    Max,
    /// The trigonometry reduces its argument to turns (× 1 / 2π, then
    /// the fraction) before it is taken.
    Sin,
    Cos,
    /// sin × (1 / cos).
    Tan,
    /// Of the argument's size (inferred; in none of the programs).
    Sqrt,
}

impl Op {
    /// The op of an opcode byte; `None` for one the interpreter lacks.
    pub fn of(opcode: u8) -> Option<Op> {
        // A flat table: one opcode, one op.
        Some(match opcode {
            1 => Op::Sync,
            2 => Op::Store,
            3 => Op::Add,
            4 => Op::Sub,
            5 => Op::Mul,
            6 => Op::Div,
            7 => Op::Abs,
            8 => Op::Neg,
            9 => Op::Min,
            10 => Op::Max,
            11 => Op::Sin,
            12 => Op::Cos,
            13 => Op::Tan,
            14 => Op::Sqrt,
            _ => return None,
        })
    }

    /// The 16-bit operands of one lane (READ: the interpreter's arity
    /// table; a store's are its output index and its value).
    pub fn operands(self) -> usize {
        match self {
            Op::Sync => 0,
            Op::Abs | Op::Neg | Op::Sin | Op::Cos | Op::Tan | Op::Sqrt => 1,
            Op::Store | Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Min | Op::Max => 2,
        }
    }
}

/// One instruction as stored, with where it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub section: u16,
    /// Its entry index in its section: the step it runs at.
    pub step: u16,
    pub opcode: u8,
    pub op: Op,
    /// The first value lane 0 writes (a store's: unused, as stored).
    pub destination: u16,
    /// Each lane's operands (as many as the op takes; the rest 0).
    pub lanes: Vec<[u16; 2]>,
}

/// How the formula computes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arithmetic {
    /// Every input, constant and result a half float, as the title.
    Half,
    /// Single precision throughout (for comparison).
    Single,
}

/// A formula program read.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    /// The program's four header units as stored: inputs, constants,
    /// sections, and the fourth (12; not known).
    pub header: [u16; 4],
    pub constants: Vec<f32>,
    /// Instructions in the order they run: by step, then by section.
    pub program: Vec<Instruction>,
    /// One past the highest output index stored.
    pub outputs: usize,
}

fn unit(program: &[u8], index: usize) -> Option<u16> {
    let at = index.checked_mul(2)?;
    Some(u16::from_le_bytes(
        program.get(at..at + 2)?.try_into().ok()?,
    ))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

impl Formula {
    /// The formula in a `.#cgc`'s graphics segment; `None` if it does not
    /// read as one (an unknown opcode, a section past the end).
    pub fn read(graphics: &[u8]) -> Option<Formula> {
        let program = graphics.get(PROGRAM..)?;
        let header: [u16; 4] = [
            unit(program, 0)?,
            unit(program, 1)?,
            unit(program, 2)?,
            unit(program, 3)?,
        ];
        let sections = usize::from(header[2]);
        if sections == 0 || sections > MOST_SECTIONS {
            return None;
        }
        let constants = half::read_many(graphics, CONSTANTS, usize::from(header[1]))?;
        let mut instructions = Vec::new();
        for section in 0..sections {
            let start = usize::from(unit(program, SECTION_TABLE + section)?);
            read_section(program, section as u16, start, &mut instructions)?;
        }
        instructions.sort_by_key(|i| (i.step, i.section));
        let outputs = instructions
            .iter()
            .filter(|i| i.op == Op::Store)
            .flat_map(|i| i.lanes.iter().map(|l| usize::from(l[0]) + 1))
            .max()
            .unwrap_or(0);
        Some(Formula {
            header,
            constants,
            program: instructions,
            outputs,
        })
    }

    /// The inputs the program reads (its slots).
    pub fn inputs(&self) -> usize {
        usize::from(self.header[0])
    }

    /// Where the constants start in the value array: after the inputs,
    /// rounded up to 4.
    fn constant_base(&self) -> usize {
        self.inputs().next_multiple_of(4)
    }

    /// Where the temporaries start: after the constants, rounded up to 4.
    fn temporary_base(&self) -> usize {
        self.constant_base() + usize::from(self.header[1]).next_multiple_of(4)
    }

    /// The outputs for the inputs `slots` (missing ones 0): every
    /// instruction in its step, results rounded as `arithmetic` says.
    pub fn run(&self, slots: &[f32], arithmetic: Arithmetic) -> Vec<f32> {
        let rounded = |v: f32| {
            if arithmetic == Arithmetic::Half {
                half::round(v)
            } else {
                v
            }
        };
        let reach = self
            .program
            .iter()
            .map(|i| usize::from(i.destination) + LANE_STRIDE * i.lanes.len())
            .max()
            .unwrap_or(0);
        let (constant_base, temporary_base) = (self.constant_base(), self.temporary_base());
        let mut values = vec![0.0f32; reach.max(temporary_base) + 1];
        for (k, slot) in slots.iter().take(self.inputs()).enumerate() {
            values[k] = rounded(*slot);
        }
        for (k, c) in self.constants.iter().enumerate() {
            values[constant_base + k] = *c;
        }
        let mut out = vec![0.0f32; self.outputs];
        for instruction in &self.program {
            for (lane, operands) in instruction.lanes.iter().enumerate() {
                let read = |v: u16| values.get(usize::from(v)).copied().unwrap_or(0.0);
                if instruction.op == Op::Store {
                    out[usize::from(operands[0])] = read(operands[1]);
                    continue;
                }
                let Some(result) = apply(
                    instruction.op,
                    read(operands[0]),
                    read(operands[1]),
                    arithmetic,
                ) else {
                    continue;
                };
                let at = usize::from(instruction.destination) + LANE_STRIDE * lane;
                if let Some(v) = values.get_mut(at) {
                    *v = result;
                }
            }
        }
        out
    }
}

/// Reads the entries of the section starting at unit `start` of
/// `program` into `out`.
fn read_section(
    program: &[u8],
    section: u16,
    start: usize,
    out: &mut Vec<Instruction>,
) -> Option<()> {
    let entries = unit(program, start)?;
    let mut position = start + 1;
    for step in 0..entries {
        if unit(program, position)? == 0 {
            position += 1;
            continue;
        }
        let at = (position + 1).next_multiple_of(ALIGN);
        let (instruction, bytes) = read_instruction(program, 2 * at, section, step)?;
        out.push(instruction);
        position = at + bytes.div_ceil(2);
    }
    Some(())
}

/// The instruction at byte `at` of `program` and its length in bytes.
fn read_instruction(
    program: &[u8],
    at: usize,
    section: u16,
    step: u16,
) -> Option<(Instruction, usize)> {
    let opcode = *program.get(at)?;
    let op = Op::of(opcode)?;
    let destination = u16_at(program, at + 1)?;
    let count = usize::from(u16_at(program, at + 3)?);
    let width = op.operands();
    let mut lanes = Vec::with_capacity(count);
    for lane in 0..count {
        let first = at + HEADER_BYTES + 2 * width * lane;
        let mut operands = [0u16; 2];
        for (k, operand) in operands.iter_mut().enumerate().take(width) {
            *operand = u16_at(program, first + 2 * k)?;
        }
        lanes.push(operands);
    }
    Some((
        Instruction {
            section,
            step,
            opcode,
            op,
            destination,
            lanes,
        },
        HEADER_BYTES + 2 * width * count,
    ))
}

/// One lane's result of `op` on `a` (and `b`); `None` for the ops that
/// store nothing.
fn apply(op: Op, a: f32, b: f32, arithmetic: Arithmetic) -> Option<f32> {
    let rounded = |v: f32| {
        if arithmetic == Arithmetic::Half {
            half::round(v)
        } else {
            v
        }
    };
    let turns = |v: f32| {
        let t = rounded(v * rounded(std::f32::consts::FRAC_1_PI * 0.5));
        t - t.floor()
    };
    let value = match op {
        Op::Sync | Op::Store => return None,
        Op::Add => a + b,
        Op::Sub => a - b,
        Op::Mul => a * b,
        Op::Div => a * rounded(1.0 / b),
        Op::Abs => a.abs(),
        Op::Neg => -a,
        Op::Min => a.min(b),
        Op::Max => a.max(b),
        Op::Sin => (std::f32::consts::TAU * turns(a)).sin(),
        Op::Cos => (std::f32::consts::TAU * turns(a)).cos(),
        Op::Tan => {
            let angle = std::f32::consts::TAU * turns(a);
            rounded(angle.sin()) * rounded(1.0 / rounded(angle.cos()))
        }
        Op::Sqrt => a.abs().sqrt(),
    };
    Some(rounded(value))
}

/// Writes formula programs for tests: constants, then sections of
/// instructions in the stored layout.
#[cfg(test)]
pub(super) mod synthetic {
    use super::*;

    /// One instruction to write: its opcode, destination and lanes.
    pub struct Write {
        pub opcode: u8,
        pub destination: u16,
        pub lanes: Vec<[u16; 2]>,
    }

    /// A graphics segment holding `constants` and a program of `inputs`
    /// inputs whose sections are `sections`, each a list of steps (`None`
    /// an empty step).
    pub fn graphics(inputs: u16, constants: &[f32], sections: &[Vec<Option<Write>>]) -> Vec<u8> {
        let mut units: Vec<u16> = vec![
            inputs,
            constants.len() as u16,
            sections.len() as u16,
            12,
            0,
            0,
            0,
            0,
        ];
        units.resize(SECTION_TABLE + sections.len(), 0);
        for (k, steps) in sections.iter().enumerate() {
            units[SECTION_TABLE + k] = units.len() as u16;
            units.push(steps.len() as u16);
            for step in steps {
                let Some(write) = step else {
                    units.push(0);
                    continue;
                };
                units.push(1);
                let at = units.len().next_multiple_of(ALIGN);
                units.resize(at, 0);
                let width = Op::of(write.opcode).unwrap().operands();
                let mut bytes = vec![write.opcode];
                bytes.extend_from_slice(&write.destination.to_le_bytes());
                bytes.extend_from_slice(&(write.lanes.len() as u16).to_le_bytes());
                for lane in &write.lanes {
                    for operand in lane.iter().take(width) {
                        bytes.extend_from_slice(&operand.to_le_bytes());
                    }
                }
                bytes.resize(bytes.len().next_multiple_of(2), 0);
                units.extend(
                    bytes
                        .chunks_exact(2)
                        .map(|b| u16::from_le_bytes([b[0], b[1]])),
                );
            }
        }
        let mut out = vec![0u8; PROGRAM];
        for (k, c) in constants.iter().enumerate() {
            out[CONSTANTS + 2 * k..CONSTANTS + 2 * k + 2]
                .copy_from_slice(&half::to_bits(*c).to_le_bytes());
        }
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::synthetic::{Write, graphics};
    use super::*;

    /// Inputs 0-3; constants from 4 (2.0, 0.5); temporaries from 8.
    fn program() -> Vec<u8> {
        let sections = vec![
            vec![
                // Step 0: t8 = s0 * c4 (2.0), t12 = s1 * c4.
                Some(Write {
                    opcode: 5,
                    destination: 8,
                    lanes: vec![[0, 4], [1, 4]],
                }),
                // Step 1: empty.
                None,
                // Step 2: out[1] = t20 (section 1's step 1), out[0] = t8.
                Some(Write {
                    opcode: 2,
                    destination: 0xffff,
                    lanes: vec![[1, 20], [0, 8]],
                }),
            ],
            vec![
                // Step 0: t16 = -s2.
                Some(Write {
                    opcode: 8,
                    destination: 16,
                    lanes: vec![[2, 0]],
                }),
                // Step 1: t20 = max(t16, c5) (0.5).
                Some(Write {
                    opcode: 10,
                    destination: 20,
                    lanes: vec![[16, 5]],
                }),
                // Step 2: out[2] = t12 (section 0's step 0, lane 1).
                Some(Write {
                    opcode: 2,
                    destination: 0xffff,
                    lanes: vec![[2, 12]],
                }),
            ],
        ];
        graphics(4, &[2.0, 0.5], &sections)
    }

    #[test]
    fn a_program_reads_and_runs_step_by_step() {
        let formula = Formula::read(&program()).expect("reads");
        assert_eq!(formula.header, [4, 2, 2, 12]);
        assert_eq!(formula.constants, vec![2.0, 0.5]);
        assert_eq!(formula.outputs, 3);
        // By step, then section.
        let order: Vec<(u16, u16)> = formula
            .program
            .iter()
            .map(|i| (i.step, i.section))
            .collect();
        assert_eq!(order, vec![(0, 0), (0, 1), (1, 1), (2, 0), (2, 1)]);
        let out = formula.run(&[0.25, 1.5, -3.0], Arithmetic::Half);
        assert_eq!(out, vec![0.5, 3.0, 3.0]);
        // A negated small input: max(-s2, 0.5) takes the constant.
        let out = formula.run(&[0.0, 0.0, 0.25], Arithmetic::Single);
        assert_eq!(out[1], 0.5);
    }

    #[test]
    fn half_arithmetic_rounds_every_result() {
        // t4 = s0 + s1: 1 + 2^-12 is no half; it rounds to 1.
        let sections = vec![vec![
            Some(Write {
                opcode: 3,
                destination: 4,
                lanes: vec![[0, 1]],
            }),
            Some(Write {
                opcode: 2,
                destination: 0,
                lanes: vec![[0, 4]],
            }),
        ]];
        let formula = Formula::read(&graphics(2, &[], &sections)).unwrap();
        assert_eq!(
            formula.run(&[1.0, 2f32.powi(-12)], Arithmetic::Half),
            vec![1.0]
        );
        assert_eq!(
            formula.run(&[1.0, 2f32.powi(-12)], Arithmetic::Single),
            vec![1.0 + 2f32.powi(-12)]
        );
    }

    #[test]
    fn trigonometry_reduces_to_turns() {
        // sin(2π · 1.25 - π/2): the title's oscillator form.
        assert!(
            (apply(
                Op::Sin,
                std::f32::consts::FRAC_PI_2 * 5.0,
                0.0,
                Arithmetic::Single
            )
            .unwrap()
                - 1.0)
                .abs()
                < 1e-5
        );
        assert!(
            (apply(Op::Cos, -std::f32::consts::TAU, 0.0, Arithmetic::Single).unwrap() - 1.0).abs()
                < 1e-5
        );
        assert_eq!(
            apply(Op::Div, 3.0, 0.0, Arithmetic::Half),
            Some(f32::INFINITY)
        );
        assert_eq!(apply(Op::Store, 1.0, 1.0, Arithmetic::Half), None);
    }

    #[test]
    fn an_unknown_opcode_does_not_read() {
        let mut bytes = program();
        // Section 0's first instruction is at the first multiple of 8
        // units after its marker; its opcode byte made unknown.
        let start = usize::from(u16::from_le_bytes([
            bytes[PROGRAM + 2 * SECTION_TABLE],
            bytes[PROGRAM + 2 * SECTION_TABLE + 1],
        ]));
        let at = PROGRAM + 2 * (start + 2).next_multiple_of(ALIGN);
        bytes[at] = 45;
        assert!(Formula::read(&bytes).is_none());
    }
}

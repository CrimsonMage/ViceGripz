//! An FSSM payload: the console's description of a set of programs, an
//! image of the compiler's structures with offsets in place of pointers.
//! Layout as observed (offsets from the body at +0x10; an offset of
//! `0xdeadbeef_deadbeef` is a null pointer):
//!
//! ```text
//! +0x00  "FSSM" u8 1 u8 1 u16 0, u32 body size, u32 0
//! body
//! +0x08  12 u64 offsets: the program of each hardware stage, by slot:
//!        0 LS, 1 HS, 2 ES, 3 GS, 4 VS, 5 PS, 8 MS, 11 CS
//! program
//! +0x00  u64 code offset, u64 code size
//! +0x14  bit 5: the wave has 32 lanes (else 64)
//! +0x28  u64 offset of the root parameters, u64 offset of the used ranges
//! +0x38  u32 root parameter count, u32 used range count
//! +0x50  u16 VGPRs per lane
//! root parameter, 20 B: u32 root type, u32 table offset (dwords),
//!        u32 user-data SGPRs, u32 base register, u8 user-data dword,
//!        u8 root slot, u16 0
//! used range, 20 B: u8 resource type, u8 root type, u16 0, u32 table
//!        offset (dwords), u32 lower bound, u32 stride, u8 descriptor
//!        dwords, u8 user-data dword, u8 root slot, u8 0
//! ```

use super::{HwStage, NativeProgram, ResourceType, RootParam, RootType, UsedResource, bytes, le32};
use crate::ShaderError::{self, Malformed};

const MAGIC: &[u8; 4] = b"FSSM";
const BODY: usize = 0x10;
const NULL: u64 = 0xdead_beef_dead_beef;
const STAGE_SLOTS: usize = 12;
const SLOTS_AT: usize = 0x08;
const CODE_AT: usize = 0x00;
const FLAGS_AT: usize = 0x14;
const WAVE32: u8 = 1 << 5;
const LAYOUT_AT: usize = 0x28;
const COUNTS_AT: usize = 0x38;
const VGPRS_AT: usize = 0x50;
const PROGRAM: usize = 0x58;
const RECORD: usize = 20;

/// The programs of an inflated FSSM payload, in stage-slot order.
pub(super) fn programs(payload: &[u8]) -> Result<Vec<NativeProgram>, ShaderError> {
    if !payload.starts_with(MAGIC) {
        return Err(Malformed("XBCH payload is not FSSM"));
    }
    let body = payload
        .get(BODY..)
        .ok_or(Malformed("FSSM payload without a body"))?;
    let mut out = Vec::new();
    for slot in 0..STAGE_SLOTS {
        let offset = u64_at(body, SLOTS_AT + 8 * slot)?;
        if offset != NULL {
            out.push(program(body, stage(slot)?, offset)?);
        }
    }
    Ok(out)
}

/// The hardware stage of a stage slot.
fn stage(slot: usize) -> Result<HwStage, ShaderError> {
    Ok(match slot {
        0 => HwStage::Ls,
        1 => HwStage::Hs,
        2 => HwStage::Es,
        3 => HwStage::Gs,
        4 => HwStage::Vs,
        5 => HwStage::Ps,
        8 => HwStage::Ms,
        11 => HwStage::Cs,
        _ => return Err(Malformed("FSSM program in an unknown stage slot")),
    })
}

/// The program described at `offset` of the body.
fn program(body: &[u8], stage: HwStage, offset: u64) -> Result<NativeProgram, ShaderError> {
    let program =
        bytes(body, offset, PROGRAM as u64).ok_or(Malformed("FSSM program outside the payload"))?;
    let code = bytes(
        body,
        u64_at(program, CODE_AT)?,
        u64_at(program, CODE_AT + 8)?,
    )
    .ok_or(Malformed("FSSM code outside the payload"))?;
    let layout_count = le32(program, COUNTS_AT) as usize;
    let used_count = le32(program, COUNTS_AT + 4) as usize;
    let layout = records(body, u64_at(program, LAYOUT_AT)?, layout_count)?;
    let used = records(body, u64_at(program, LAYOUT_AT + 8)?, used_count)?;
    Ok(NativeProgram {
        stage,
        wave64: program[FLAGS_AT] & WAVE32 == 0,
        vgprs: u16::from_le_bytes([program[VGPRS_AT], program[VGPRS_AT + 1]]),
        layout: layout.iter().map(root_param).collect(),
        used: used.iter().map(used_range).collect(),
        code: code.to_vec(),
    })
}

/// `count` records of 20 bytes at `offset` of the body (none if `count` is 0,
/// whatever the offset).
fn records(body: &[u8], offset: u64, count: usize) -> Result<&[[u8; RECORD]], ShaderError> {
    if count == 0 {
        return Ok(&[]);
    }
    let table = bytes(body, offset, (RECORD * count) as u64)
        .ok_or(Malformed("FSSM table outside the payload"))?;
    Ok(table.as_chunks::<RECORD>().0)
}

fn root_param(record: &[u8; RECORD]) -> RootParam {
    RootParam {
        root: RootType::from_raw(le32(record, 0)),
        table_offset_dwords: le32(record, 4),
        sgprs: le32(record, 8),
        base_register: le32(record, 12),
        user_data: record[16],
        slot: record[17],
    }
}

fn used_range(record: &[u8; RECORD]) -> UsedResource {
    UsedResource {
        kind: ResourceType::from_raw(record[0]),
        root: RootType::from_raw(record[1].into()),
        table_offset_dwords: le32(record, 4),
        lower_bound: le32(record, 8),
        stride: le32(record, 12),
        dwords: record[16],
        user_data: record[17],
        slot: record[18],
    }
}

fn u64_at(bytes: &[u8], at: usize) -> Result<u64, ShaderError> {
    let word = bytes.get(at..at + 8).ok_or(Malformed("truncated FSSM"))?;
    Ok(u64::from_le_bytes(word.try_into().expect("eight bytes")))
}

/// Builders of synthetic payloads (test code; no shipped program's bytes).
#[cfg(test)]
pub(crate) mod build {
    use super::*;

    /// A program for a payload: its stage slot, wave, VGPRs, root
    /// parameter and used-range records, and code.
    pub(crate) struct Program<'a> {
        pub slot: usize,
        pub wave32: bool,
        pub vgprs: u16,
        pub layout: &'a [[u8; RECORD]],
        pub used: &'a [[u8; RECORD]],
        pub code: &'a [u8],
    }

    /// A root parameter record.
    pub(crate) fn root_record(
        root: u32,
        table_offset: u32,
        sgprs: u32,
        base: u32,
        user_data: u8,
        slot: u8,
    ) -> [u8; RECORD] {
        let mut out = [0; RECORD];
        for (at, word) in [(0, root), (4, table_offset), (8, sgprs), (12, base)] {
            out[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        out[16] = user_data;
        out[17] = slot;
        out
    }

    /// A used range: (resource type, root type, table offset, lower
    /// bound, stride, descriptor dwords, user-data dword, root slot).
    pub(crate) type Used = (u8, u8, u32, u32, u32, u8, u8, u8);

    /// A used-range record.
    pub(crate) fn used_record(used: Used) -> [u8; RECORD] {
        let (kind, root, table_offset, lower_bound, stride, dwords, user_data, slot) = used;
        let mut out = [0; RECORD];
        out[0] = kind;
        out[1] = root;
        for (at, word) in [(4, table_offset), (8, lower_bound), (12, stride)] {
            out[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        out[16..19].copy_from_slice(&[dwords, user_data, slot]);
        out
    }

    /// An FSSM payload of `programs`, unused pointers null as the title's are.
    pub(crate) fn payload(programs: &[Program]) -> Vec<u8> {
        let mut body = vec![0u8; SLOTS_AT + 8 * STAGE_SLOTS];
        body[..8].copy_from_slice(&6u64.to_le_bytes());
        for slot in 0..STAGE_SLOTS {
            body[SLOTS_AT + 8 * slot..][..8].copy_from_slice(&NULL.to_le_bytes());
        }
        for p in programs {
            let at = body.len();
            body[SLOTS_AT + 8 * p.slot..][..8].copy_from_slice(&(at as u64).to_le_bytes());
            body.resize(at + PROGRAM, 0);
            let code_at = body.len();
            body.extend_from_slice(p.code);
            let layout_at = body.len();
            body.extend(p.layout.iter().flatten());
            let used_at = body.len();
            body.extend(p.used.iter().flatten());
            let program = &mut body[at..at + PROGRAM];
            program[..8].copy_from_slice(&(code_at as u64).to_le_bytes());
            program[8..16].copy_from_slice(&(p.code.len() as u64).to_le_bytes());
            program[FLAGS_AT] = if p.wave32 { WAVE32 | 1 } else { 1 };
            program[LAYOUT_AT..LAYOUT_AT + 8].copy_from_slice(&(layout_at as u64).to_le_bytes());
            program[LAYOUT_AT + 8..LAYOUT_AT + 16].copy_from_slice(&(used_at as u64).to_le_bytes());
            program[COUNTS_AT..COUNTS_AT + 4]
                .copy_from_slice(&(p.layout.len() as u32).to_le_bytes());
            program[COUNTS_AT + 4..COUNTS_AT + 8]
                .copy_from_slice(&(p.used.len() as u32).to_le_bytes());
            program[VGPRS_AT..VGPRS_AT + 2].copy_from_slice(&p.vgprs.to_le_bytes());
        }
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&[1, 1, 0, 0]);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&body);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::build::*;
    use super::*;

    const CODE: [u8; 8] = [0, 0, 0x81, 0xBF, 0, 0, 0x9F, 0xBF];

    fn pixel_program<'a>(layout: &'a [[u8; RECORD]], used: &'a [[u8; RECORD]]) -> Program<'a> {
        Program {
            slot: 5,
            wave32: true,
            vgprs: 24,
            layout,
            used,
            code: &CODE,
        }
    }

    #[test]
    fn reads_a_program_and_its_records() {
        let layout = [
            root_record(4, 0, 0, 7, 0, 3),
            root_record(3, 152, 1, 29, 8, 0),
        ];
        let used = [
            used_record((0, 3, 24, 6, 64, 4, 9, 1)),
            used_record((2, 0, 0, 0, 0, 2, 4, 2)),
        ];
        let found = programs(&payload(&[pixel_program(&layout, &used)])).expect("programs");
        assert_eq!(found.len(), 1);
        let p = &found[0];
        assert_eq!(
            (p.stage, p.wave64, p.vgprs, p.code.as_slice()),
            (HwStage::Ps, false, 24, CODE.as_slice())
        );
        assert_eq!(
            p.layout,
            [
                RootParam {
                    root: RootType::ImmediateSampler,
                    table_offset_dwords: 0,
                    sgprs: 0,
                    base_register: 7,
                    user_data: 0,
                    slot: 3
                },
                RootParam {
                    root: RootType::Table,
                    table_offset_dwords: 152,
                    sgprs: 1,
                    base_register: 29,
                    user_data: 8,
                    slot: 0
                },
            ]
        );
        assert_eq!(
            p.used[0],
            UsedResource {
                kind: ResourceType::Srv,
                root: RootType::Table,
                table_offset_dwords: 24,
                lower_bound: 6,
                stride: 64,
                dwords: 4,
                user_data: 9,
                slot: 1
            }
        );
        assert_eq!(
            (p.used[1].kind, p.used[1].root),
            (ResourceType::Cbv, RootType::Constants)
        );
    }

    #[test]
    fn each_stage_slot_gives_its_stage() {
        let slots = [
            (0, HwStage::Ls),
            (1, HwStage::Hs),
            (2, HwStage::Es),
            (3, HwStage::Gs),
            (4, HwStage::Vs),
            (5, HwStage::Ps),
            (8, HwStage::Ms),
            (11, HwStage::Cs),
        ];
        for (slot, expected) in slots {
            let program = Program {
                slot,
                wave32: false,
                vgprs: 256,
                layout: &[],
                used: &[],
                code: &CODE,
            };
            let found = programs(&payload(&[program])).expect("programs");
            assert_eq!(
                (found[0].stage, found[0].wave64, found[0].vgprs),
                (expected, true, 256)
            );
        }
        let unknown = Program {
            slot: 6,
            wave32: false,
            vgprs: 8,
            layout: &[],
            used: &[],
            code: &CODE,
        };
        assert_eq!(
            programs(&payload(&[unknown])),
            Err(Malformed("FSSM program in an unknown stage slot"))
        );
        assert_eq!(programs(&payload(&[])), Ok(Vec::new()));
    }

    #[test]
    fn rejects_offsets_outside_the_payload() {
        let layout = [root_record(3, 0, 1, 0, 8, 0)];
        let good = payload(&[pixel_program(&layout, &[])]);
        let program_at = BODY + u64_at(&good[BODY..], SLOTS_AT + 8 * 5).unwrap() as usize;
        let broken = |at: usize, value: u64| {
            let mut bytes = good.clone();
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
            programs(&bytes).unwrap_err()
        };
        assert_eq!(
            broken(BODY + SLOTS_AT + 8 * 5, 1 << 20),
            Malformed("FSSM program outside the payload")
        );
        assert_eq!(
            broken(program_at + 8, 1 << 20),
            Malformed("FSSM code outside the payload")
        );
        assert_eq!(
            broken(program_at + LAYOUT_AT, 1 << 20),
            Malformed("FSSM table outside the payload")
        );
        assert_eq!(
            programs(b"FSSX"),
            Err(Malformed("XBCH payload is not FSSM"))
        );
        assert_eq!(
            programs(&good[..BODY + 16]),
            Err(Malformed("truncated FSSM"))
        );
    }
}

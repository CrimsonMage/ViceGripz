//! Decoding and writing hand-assembled instructions: each built field by
//! field from the microcode formats of AMD's RDNA 2 ISA reference (no
//! shipped program's code).

use super::*;

/// Operand codes used below.
const VCC: u32 = 106;
const NULL: u32 = 125;
const EXEC: u32 = 126;
const ZERO: u32 = 128;
const ONE_POINT_ZERO: u32 = 242;
const LITERAL: u32 = 255;

/// A VGPR as a 9-bit source code.
const fn v(n: u32) -> u32 {
    256 + n
}

fn sop1(op: u32, sdst: u32, ssrc0: u32) -> u32 {
    0x17D << 23 | sdst << 16 | op << 8 | ssrc0
}

fn sop2(op: u32, sdst: u32, ssrc0: u32, ssrc1: u32) -> u32 {
    0b10 << 30 | op << 23 | sdst << 16 | ssrc1 << 8 | ssrc0
}

fn sopk(op: u32, sdst: u32, simm16: u32) -> u32 {
    0xB << 28 | op << 23 | sdst << 16 | simm16
}

fn sopc(op: u32, ssrc0: u32, ssrc1: u32) -> u32 {
    0x17E << 23 | op << 16 | ssrc1 << 8 | ssrc0
}

fn sopp(op: u32, simm16: u32) -> u32 {
    0x17F << 23 | op << 16 | simm16
}

fn smem(op: u32, sdata: u32, sbase: u32, offset: u32, soffset: u32) -> [u32; 2] {
    [
        0x3D << 26 | op << 18 | sdata << 6 | (sbase / 2),
        soffset << 25 | offset,
    ]
}

fn vop1(op: u32, vdst: u32, src0: u32) -> u32 {
    0x3F << 25 | vdst << 17 | op << 9 | src0
}

fn vop2(op: u32, vdst: u32, src0: u32, vsrc1: u32) -> u32 {
    op << 25 | vdst << 17 | vsrc1 << 9 | src0
}

fn vopc(op: u32, src0: u32, vsrc1: u32) -> u32 {
    0x3E << 25 | op << 17 | vsrc1 << 9 | src0
}

/// VOP3 output modifiers: omod and clamp.
#[derive(Default)]
struct Output {
    omod: u32,
    clamp: bool,
}

/// VOP3 with `abs` and `neg` masks over the sources.
fn vop3(op: u32, vdst: u32, sources: [u32; 3], abs: u32, neg: u32, output: Output) -> [u32; 2] {
    let first = 0x35 << 26 | op << 16 | u32::from(output.clamp) << 15 | abs << 8 | vdst;
    [
        first,
        neg << 29 | output.omod << 27 | sources[2] << 18 | sources[1] << 9 | sources[0],
    ]
}

/// VOP3P half selects and negations, as masks over the sources.
struct Halves {
    op_sel: u32,
    op_sel_hi: u32,
    neg: u32,
    neg_hi: u32,
}

fn vop3p(op: u32, vdst: u32, sources: [u32; 3], halves: Halves) -> [u32; 2] {
    let first = 0x33 << 26
        | op << 16
        | (halves.op_sel_hi >> 2 & 1) << 14
        | halves.op_sel << 11
        | halves.neg_hi << 8
        | vdst;
    [
        first,
        halves.neg << 29
            | (halves.op_sel_hi & 3) << 27
            | sources[2] << 18
            | sources[1] << 9
            | sources[0],
    ]
}

/// DS: offsets, then the registers (address, data 0, data 1, destination).
fn ds(op: u32, offsets: [u32; 2], registers: [u32; 4]) -> [u32; 2] {
    let [addr, data0, data1, vdst] = registers;
    [
        0x36 << 26 | op << 18 | offsets[1] << 8 | offsets[0],
        vdst << 24 | data1 << 16 | data0 << 8 | addr,
    ]
}

/// MUBUF with `flags` (bits 12 and up of the first dword: offen, idxen,
/// glc, dlc, lds) and the registers (address, data, resource, offset).
fn mubuf(op: u32, offset: u32, flags: u32, registers: [u32; 4]) -> [u32; 2] {
    let [vaddr, vdata, srsrc, soffset] = registers;
    [
        0x38 << 26 | op << 18 | flags << 12 | offset,
        soffset << 24 | (srsrc / 4) << 16 | vdata << 8 | vaddr,
    ]
}

/// MIMG without extra address dwords: the registers (address, data,
/// resource, sampler).
fn mimg(op: u32, dmask: u32, dim: u32, unorm: bool, registers: [u32; 4]) -> [u32; 2] {
    let [vaddr, vdata, srsrc, ssamp] = registers;
    let first = 0x3C << 26 | op << 18 | u32::from(unorm) << 12 | dmask << 8 | dim << 3;
    [
        first,
        (ssamp / 4) << 21 | (srsrc / 4) << 16 | vdata << 8 | vaddr,
    ]
}

fn export(target: u32, enabled: u32, done: bool, compressed: bool, sources: [u32; 4]) -> [u32; 2] {
    let first =
        0x3E << 26 | u32::from(done) << 11 | u32::from(compressed) << 10 | target << 4 | enabled;
    [
        first,
        sources[3] << 24 | sources[2] << 16 | sources[1] << 8 | sources[0],
    ]
}

/// GLOBAL (SEG 2) with a 12-bit offset: the registers (address, data,
/// scalar base, destination).
fn global(op: u32, offset: i32, registers: [u32; 4]) -> [u32; 2] {
    let [addr, data, saddr, vdst] = registers;
    [
        0x37 << 26 | op << 18 | 2 << 14 | (offset as u32 & 0xFFF),
        vdst << 24 | saddr << 16 | data << 8 | addr,
    ]
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The instructions of `words` as text.
fn text(words: &[u32], wave64: bool) -> Vec<String> {
    decode(&bytes(words))
        .expect("decodes")
        .iter()
        .map(|i| i.text(wave64))
        .collect()
}

/// The single instruction of `words` as text.
fn one(words: &[u32], wave64: bool) -> String {
    let lines = text(words, wave64);
    assert_eq!(lines.len(), 1, "{lines:?}");
    lines[0].clone()
}

#[test]
fn splits_a_program_into_instructions() {
    let words = [
        sop2(0, 60, 60, LITERAL),
        0x1654,
        sopp(12, 0x3F70),
        sopp(1, 0),
    ];
    let decoded = decode(&bytes(&words)).expect("decodes");
    let layout: Vec<_> = decoded
        .iter()
        .map(|i| (i.offset, i.encoding, i.opcode, i.words.len()))
        .collect();
    assert_eq!(
        layout,
        [
            (0, Encoding::Sop2, 0, 2),
            (8, Encoding::Sopp, 12, 1),
            (12, Encoding::Sopp, 1, 1)
        ]
    );
    assert_eq!(decoded[2].name(), Some("s_endpgm"));
}

/// Only what control reaches is listed: not the padding and data after the
/// program, nor what a branch jumps over.
#[test]
fn follows_control_flow() {
    let padded = [sopp(1, 0), sopp(31, 0), sopp(31, 0), 0x30 << 26];
    assert_eq!(text(&padded, true), ["s_endpgm"]);
    let offsets = |words: &[u32]| {
        decode(&bytes(words))
            .expect("decodes")
            .iter()
            .map(|i| i.offset)
            .collect::<Vec<_>>()
    };
    // a branch over alignment padding
    assert_eq!(
        offsets(&[sopp(2, 2), sopp(0, 0), sopp(0, 0), sopp(1, 0)]),
        [0, 12]
    );
    // a conditional branch: both ways
    assert_eq!(
        offsets(&[sopp(4, 1), sopp(1, 0), sopp(0, 0), sopp(1, 0)]),
        [0, 4, 8, 12]
    );
    // a loop back, then the end; the jump to a computed address ends the flow
    assert_eq!(
        offsets(&[sopp(0, 0), sopp(5, 0xFFFE), sop1(32, 0, 0), sopp(1, 0)]),
        [0, 4, 8]
    );
    // a long jump forward over a dword of data: to 4 + 20 = 24
    let long_jump = [
        sop1(31, 6, 0),
        sop2(0, 6, 6, LITERAL),
        20,
        sop2(4, 7, 7, ZERO),
        sop1(32, 0, 6),
        0x30 << 26,
        sopp(1, 0),
    ];
    assert_eq!(offsets(&long_jump), [0, 4, 12, 16, 24]);
    // a long call back to a subroutine (16 - 12 = 4), then on after the call
    let long_call = [
        sopp(2, 2),
        sopp(0, 0),
        sop1(32, 0, 6),
        sop1(31, 6, 0),
        sop2(1, 6, 6, LITERAL),
        12,
        sop2(5, 7, 7, ZERO),
        sop1(33, 6, 6),
        sopp(1, 0),
    ];
    assert_eq!(offsets(&long_call), [0, 4, 8, 12, 16, 24, 28, 32]);
}

#[test]
fn refuses_code_that_does_not_split() {
    assert_eq!(
        decode(&[0, 0, 0x81]),
        Err(Malformed("code is not a whole number of dwords"))
    );
    let cut = vop3(0x10B, 0, [v(0), v(1), v(2)], 0, 0, Output::default())[0].to_le_bytes();
    assert_eq!(
        decode(&cut),
        Err(Malformed("instruction cut off by the end of the code"))
    );
    assert_eq!(
        decode(&(0x30u32 << 26).to_le_bytes()),
        Err(Malformed("no instruction encoding starts with this dword"))
    );
    assert_eq!(decode(&[]), Ok(Vec::new()));
}

#[test]
fn unknown_opcodes_are_written_by_number() {
    let decoded =
        decode(&bytes(&vop3(0x3FF, 0, [0; 3], 0, 0, Output::default()))).expect("decodes");
    assert_eq!(decoded[0].name(), None);
    assert_eq!(decoded[0].text(true), "<Vop3 0x3ff>");
}

#[test]
fn scalar_alu() {
    assert_eq!(one(&[sop1(3, 2, 193)], true), "s_mov_b32 s2, -1");
    assert_eq!(one(&[sop1(4, 0, EXEC)], true), "s_mov_b64 s[0:1], exec");
    assert_eq!(one(&[sop1(31, 60, 0)], true), "s_getpc_b64 s[60:61]");
    assert_eq!(one(&[sop1(60, 3, 0)], false), "s_and_saveexec_b32 s3, s0");
    assert_eq!(
        one(&[sop2(0, 60, 60, LITERAL), 0x1654], true),
        "s_add_u32 s60, s60, lit(0x00001654)"
    );
    assert_eq!(
        one(&[sop2(15, 4, 2, VCC)], true),
        "s_and_b64 s[4:5], s[2:3], vcc"
    );
    assert_eq!(one(&[sopc(6, 0, ZERO + 1)], true), "s_cmp_eq_u32 s0, 1");
    assert_eq!(one(&[sopk(0, 56, 0x92)], true), "s_movk_i32 s56, 0x0092");
    assert_eq!(
        one(&[sopk(19, 1, 25 | 2 << 11)], true),
        "s_setreg_b32 hwreg(HW_REG_POPS_PACKER, 0, 3), s1"
    );
    assert_eq!(
        one(&[sopk(21, 0, 1 | 2 << 6 | 1 << 11), 3], true),
        "s_setreg_imm32_b32 hwreg(HW_REG_MODE, 2, 2), lit(0x00000003)"
    );
}

#[test]
fn program_control() {
    assert_eq!(one(&[sopp(1, 0)], true), "s_endpgm");
    assert_eq!(one(&[sopp(0, 0)], true), "s_nop 0x0000");
    assert_eq!(
        text(&[sopp(0, 0), sopp(2, 2)], true)[1],
        "s_branch label_0010"
    );
    assert_eq!(
        one(&[sopp(12, 0x0071)], true),
        "s_waitcnt vmcnt(1) & lgkmcnt(0)"
    );
    assert_eq!(
        one(&[sopp(16, 0x22)], true),
        "s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)"
    );
}

#[test]
fn scalar_memory() {
    assert_eq!(
        one(&smem(8, 4, 0, 0, NULL), true),
        "s_buffer_load_dword s4, s[0:3], null"
    );
    assert_eq!(
        one(&smem(2, 24, 28, 0xE0, NULL), true),
        "s_load_dwordx4 s[24:27], s[28:29], 0x0000e0"
    );
    assert_eq!(
        one(&smem(9, 2, 56, 0, 2), true),
        "s_buffer_load_dwordx2 s[2:3], s[56:59], s2"
    );
}

#[test]
fn vector_alu() {
    assert_eq!(
        one(&[vop1(1, 4, ONE_POINT_ZERO)], true),
        "v_mov_b32 v4, 1.0"
    );
    assert_eq!(one(&[vop1(2, 2, v(5))], true), "v_readfirstlane_b32 s2, v5");
    assert_eq!(
        one(&[vop2(1, 30, v(3), 2)], true),
        "v_cndmask_b32 v30, v3, v2, vcc"
    );
    assert_eq!(
        one(&[vop2(40, 21, 17, 21)], false),
        "v_add_co_ci_u32 v21, vcc_lo, s17, v21, vcc_lo"
    );
    assert_eq!(
        one(&[vop2(45, 18, v(17), 35), 0x3E38_76E2], true),
        "v_fmaak_f32 v18, v17, v35, lit(0x3e3876e2)"
    );
    assert_eq!(
        one(&[vopc(0xC2, ZERO + 1, 1)], true),
        "v_cmp_eq_u32 vcc, 1, v1"
    );
    assert_eq!(
        one(&[vopc(0xD2, ZERO, 59)], false),
        "v_cmpx_eq_u32 exec_lo, 0, v59"
    );
}

#[test]
fn vop3_modifiers() {
    let plain = Output::default;
    assert_eq!(
        one(&vop3(0x14B, 0, [v(4), 244, 243], 0, 0, plain()), true),
        "v_fma_f32 v0, v4, 2.0, -1.0"
    );
    assert_eq!(
        one(
            &vop3(
                0x103,
                6,
                [v(18), 28, 0],
                0,
                0,
                Output {
                    omod: 3,
                    clamp: false
                }
            ),
            true
        ),
        "v_add_f32 v6, v18, s28 div:2"
    );
    assert_eq!(
        one(
            &vop3(0x104, 38, [ONE_POINT_ZERO, v(25), 0], 2, 0, plain()),
            true
        ),
        "v_sub_f32 v38, 1.0, abs(v25)"
    );
    assert_eq!(
        one(
            &vop3(
                0x110,
                25,
                [v(58), v(58), 0],
                0,
                0,
                Output {
                    omod: 0,
                    clamp: true
                }
            ),
            true
        ),
        "v_max_f32 v25, v58, v58 clamp"
    );
    assert_eq!(
        one(&vop3(0x101, 11, [v(7), v(7), VCC], 0, 2, plain()), true),
        "v_cndmask_b32 v11, v7, -v7, vcc"
    );
    assert_eq!(
        one(&vop3(0x101, 4, [v(11), v(4), 2], 0, 0, plain()), false),
        "v_cndmask_b32 v4, v11, v4, s2"
    );
    assert_eq!(
        one(&vop3(0xC2, 2, [ZERO + 1, v(127), 0], 0, 0, plain()), true),
        "v_cmp_eq_u32 s[2:3], 1, v127"
    );
    assert_eq!(
        one(&vop3(0x360, 2, [v(0), ZERO + 32, 0], 0, 0, plain()), true),
        "v_readlane_b32 s2, v0, 32"
    );
    let [first, second] = vop3(0x30F, 20, [v(20), 16, 0], 0, 0, plain());
    assert_eq!(
        one(&[first | VCC << 8, second], true),
        "v_add_co_u32 v20, vcc, v20, s16"
    );
    let [first, second] = vop3(0x36D, 10, [v(30), v(10), LITERAL], 0, 0, plain());
    assert_eq!(
        one(&[first, second, 7], true),
        "v_add3_u32 v10, v30, v10, lit(0x00000007)"
    );
    // an opcode without operands ignores the rest of its bits
    let [first, second] = vop3(
        0x180,
        0x55,
        [1, 2, LITERAL],
        7,
        7,
        Output {
            omod: 1,
            clamp: true,
        },
    );
    assert_eq!(one(&[first, second, 9], true), "v_nop");
}

#[test]
fn packed_and_mixed_precision() {
    // fma_mix: op_sel_hi says 16-bit, op_sel picks the half
    let mix = vop3p(
        0x20,
        29,
        [74, v(13), v(27)],
        Halves {
            op_sel: 0b001,
            op_sel_hi: 0b001,
            neg: 0,
            neg_hi: 0,
        },
    );
    assert_eq!(one(&mix, true), "v_fma_mix_f32 v29, sel_hi(s74), v13, v27");
    let packed = vop3p(
        0x0E,
        11,
        [v(13), v(38), v(11)],
        Halves {
            op_sel: 0,
            op_sel_hi: 0b101,
            neg: 0,
            neg_hi: 0,
        },
    );
    assert_eq!(
        one(&packed, true),
        "v_pk_fma_f16 v11, v13, sel_lo(v38), v11"
    );
    let negated = vop3p(
        0x0F,
        13,
        [v(13), v(11), 0],
        Halves {
            op_sel: 0,
            op_sel_hi: 0b011,
            neg: 0b010,
            neg_hi: 0b010,
        },
    );
    assert_eq!(one(&negated, true), "v_pk_add_f16 v13, v13, -v11");
}

#[test]
fn sdwa() {
    let selects = 6 << 24 | 5 << 16 | 6 << 8;
    assert_eq!(
        one(&[vop1(6, 3, 0xF9), selects | 3], true),
        "v_cvt_f32_u32 v3, v3 src0_sel:WORD_1"
    );
    // a compare with a scalar second source and destination (SDST in place
    // of the destination select)
    let compare = 1 << 31 | 6 << 24 | 5 << 16 | 1 << 15 | 4 << 8 | 2;
    assert_eq!(
        one(&[vopc(0xAA, 0xF9, 56), compare], true),
        "v_cmp_eq_u16 s[4:5], v2, s56 src0_sel:WORD_1"
    );
}

#[test]
fn interpolation() {
    let p1 = 0x32 << 26 | 2 << 18 | 1 << 8;
    assert_eq!(one(&[p1], true), "v_interp_p1_f32 v2, v0, attr0.y");
    let mov = 0x32 << 26 | 15 << 18 | 2 << 16 | (8 << 2) << 8 | 2;
    assert_eq!(one(&[mov], true), "v_interp_mov_f32 v15, p0, attr8.x");
    let high = vop3(0x342, 6, [0x100 | 1, v(0), 0], 0, 0, Output::default());
    assert_eq!(one(&high, true), "v_interp_p1ll_f16 v6, v0, attr1.x high");
}

#[test]
fn local_data_share() {
    assert_eq!(
        one(&ds(13, [0x88, 0x10], [5, 19, 0, 0]), true),
        "ds_write_b32 v5, v19 offset:4232"
    );
    assert_eq!(
        one(&ds(55, [2, 3], [8, 0, 0, 13]), true),
        "ds_read2_b32 v[13:14], v8 offset0:2 offset1:3"
    );
    assert_eq!(
        one(&ds(78, [0, 1], [15, 5, 16, 0]), true),
        "ds_write2_b64 v15, v[5:6], v[16:17] offset1:1"
    );
}

#[test]
fn buffers() {
    let idxen = 0b10;
    assert_eq!(
        one(&mubuf(12, 0, idxen, [3, 12, 4, ZERO]), true),
        "buffer_load_dword v12, v3, s[4:7], 0 idxen"
    );
    assert_eq!(
        one(&mubuf(14, 16, idxen, [20, 13, 20, ZERO]), true),
        "buffer_load_dwordx4 v[13:16], v20, s[20:23], 0 idxen offset:16"
    );
    assert_eq!(
        one(&mubuf(12, 0, 0b11, [27, 6, 4, ZERO]), true),
        "buffer_load_dword v6, v[27:28], s[4:7], 0 idxen offen"
    );
    assert_eq!(
        one(&mubuf(49, 0, 0, [0, 2, 12, 20]), true),
        "buffer_atomic_cmpswap v[2:3], v0, s[12:15], s20"
    );
}

#[test]
fn images() {
    let sample = mimg(32, 7, 1, false, [2, 4, 0, 28]);
    assert_eq!(
        one(&sample, true),
        "image_sample v[4:6], v[2:3], s[0:7], s[28:31] dmask:0x7 dim:SQ_RSRC_IMG_2D"
    );
    let load = mimg(0, 2, 1, true, [20, 20, 0, 0]);
    assert_eq!(
        one(&load, true),
        "image_load v20, v[20:21], s[0:7] dmask:0x2 dim:SQ_RSRC_IMG_2D unorm"
    );
    // one NSA dword: the address registers are listed
    let [first, second] = mimg(32, 7, 1, false, [12, 7, 0, 28]);
    assert_eq!(
        one(&[first | 1 << 1, second, 3], true),
        "image_sample v[7:9], [v12,v3], s[0:7], s[28:31] dmask:0x7 dim:SQ_RSRC_IMG_2D"
    );
}

#[test]
fn exports_and_global_memory() {
    assert_eq!(
        one(&export(12, 0xF, true, false, [0, 1, 2, 3]), true),
        "exp pos0, v0, v1, v2, v3 done"
    );
    assert_eq!(
        one(&export(0, 0xF, false, true, [0, 1, 0, 0]), true),
        "exp mrt0, v0, v0, v1, v1 compr"
    );
    assert_eq!(
        one(&export(32, 0b0011, false, false, [4, 5, 0, 0]), true),
        "exp param0, v4, v5, off, off"
    );
    assert_eq!(
        one(&global(12, 0, [20, 0, NULL, 7]), true),
        "global_load_dword v7, v[20:21], null"
    );
    assert_eq!(
        one(&global(15, 64, [67, 0, NULL, 58]), true),
        "global_load_dwordx3 v[58:60], v[67:68], null inst_offset:64"
    );
    assert_eq!(
        one(&global(12, -8, [3, 0, 10, 1]), true),
        "global_load_dword v1, v3, s[10:11] inst_offset:-8"
    );
}

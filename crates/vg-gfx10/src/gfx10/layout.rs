//! Where things sit in an instruction: which encoding a first dword is,
//! its opcode, how many dwords the instruction takes, and the bits of each
//! operand field. Bit positions are those of AMD's RDNA 2 ISA reference
//! ("Microcode formats").

use super::Encoding;
use super::isa::{Field, Opcode};
use super::operand::LITERAL;

/// Source codes that stand for an extra dword of lane controls (VOP1,
/// VOP2, VOPC): SDWA, DPP16, and DPP8 (with and without fetch-inactive).
pub(super) const SDWA: u16 = 0xF9;
pub(super) const DPP16: u16 = 0xFA;
pub(super) const DPP8: u16 = 0xE9;
pub(super) const DPP8_FI: u16 = 0xEA;

/// The encoding of the instruction whose first dword is `word`.
pub(super) fn encoding(word: u32) -> Option<Encoding> {
    // Formats are told apart by their top bits, longest prefixes first.
    match word >> 23 {
        0x17D => return Some(Encoding::Sop1),
        0x17E => return Some(Encoding::Sopc),
        0x17F => return Some(Encoding::Sopp),
        _ => {}
    }
    match word >> 25 {
        0x3F => return Some(Encoding::Vop1),
        0x3E => return Some(Encoding::Vopc),
        _ => {}
    }
    match word >> 26 {
        0x32 => return Some(Encoding::Vintrp),
        0x33 => return Some(Encoding::Vop3p),
        0x35 => return Some(Encoding::Vop3),
        0x36 => return Some(Encoding::Ds),
        0x37 => return flat_segment(word),
        0x38 => return Some(Encoding::Mubuf),
        0x3A => return Some(Encoding::Mtbuf),
        0x3C => return Some(Encoding::Mimg),
        0x3D => return Some(Encoding::Smem),
        0x3E => return Some(Encoding::Exp),
        _ => {}
    }
    match word >> 28 {
        0xB => Some(Encoding::Sopk),
        _ if word >> 30 == 0b10 => Some(Encoding::Sop2),
        _ if word >> 31 == 0 => Some(Encoding::Vop2),
        _ => None,
    }
}

/// FLAT, GLOBAL or SCRATCH, by the SEG field.
fn flat_segment(word: u32) -> Option<Encoding> {
    match (word >> 14) & 3 {
        0 => Some(Encoding::Flat),
        1 => Some(Encoding::Scratch),
        2 => Some(Encoding::Global),
        _ => None,
    }
}

/// The opcode of an instruction of `encoding` with dwords `first` and
/// `second` (0 past the end). MTBUF and MIMG keep the opcode's top bit
/// apart from the rest (OPM).
pub(super) fn opcode(encoding: Encoding, first: u32, second: u32) -> u16 {
    let top = match encoding {
        Encoding::Mtbuf => bits(second, 21, 1) << 3,
        Encoding::Mimg => bits(first, 0, 1) << 7,
        _ => 0,
    };
    (top | opcode_field(encoding, first)) as u16
}

/// The opcode field of `encoding` in the first dword.
fn opcode_field(encoding: Encoding, word: u32) -> u32 {
    // A flat table of where each format keeps its opcode.
    let (shift, width) = match encoding {
        Encoding::Sop1 => (8, 8),
        Encoding::Sopc | Encoding::Sopp => (16, 7),
        Encoding::Sopk => (23, 5),
        Encoding::Sop2 => (23, 7),
        Encoding::Smem | Encoding::Ds => (18, 8),
        Encoding::Vop1 => (9, 8),
        Encoding::Vopc => (17, 8),
        Encoding::Vop2 => (25, 6),
        Encoding::Vintrp => (16, 2),
        Encoding::Vop3 => (16, 10),
        Encoding::Vop3p => (16, 7),
        Encoding::Mubuf => (18, 8),
        Encoding::Mimg | Encoding::Flat | Encoding::Global | Encoding::Scratch => (18, 7),
        Encoding::Mtbuf => (16, 3),
        Encoding::Exp => (0, 0),
    };
    bits(word, shift, width)
}

/// Dwords of the instruction's fixed part.
fn base_dwords(encoding: Encoding) -> usize {
    match encoding {
        Encoding::Sop1 | Encoding::Sop2 | Encoding::Sopk | Encoding::Sopc | Encoding::Sopp => 1,
        Encoding::Vop1 | Encoding::Vop2 | Encoding::Vopc | Encoding::Vintrp => 1,
        _ => 2,
    }
}

/// Dwords the instruction takes, given its first dword and the next one
/// (0 past the end), and its opcode if known.
pub(super) fn dwords(
    encoding: Encoding,
    first: u32,
    second: u32,
    opcode: Option<&Opcode>,
) -> usize {
    let base = base_dwords(encoding);
    let sources: &[u32] = match encoding {
        Encoding::Sop1 => &[bits(first, 0, 8)],
        Encoding::Sop2 | Encoding::Sopc => &[bits(first, 0, 8), bits(first, 8, 8)],
        Encoding::Vop1 | Encoding::Vop2 | Encoding::Vopc => &[bits(first, 0, 9)],
        Encoding::Vop3 | Encoding::Vop3p => {
            &[bits(second, 0, 9), bits(second, 9, 9), bits(second, 18, 9)]
        }
        Encoding::Mimg => return base + bits(first, 1, 2) as usize,
        _ => &[],
    };
    let lane_controls = matches!(encoding, Encoding::Vop1 | Encoding::Vop2 | Encoding::Vopc)
        && matches!(bits(first, 0, 9) as u16, SDWA | DPP16 | DPP8 | DPP8_FI);
    let literal = sources.iter().any(|&s| s == u32::from(LITERAL))
        || opcode.is_some_and(Opcode::takes_literal);
    base + usize::from(lane_controls) + usize::from(literal)
}

/// The value of `field` in `words` for `encoding`, scaled to a register
/// or operand code; `None` if the encoding has no such field.
pub(super) fn field(encoding: Encoding, field: Field, words: &[u32]) -> Option<u32> {
    let (word, shift, width) = position(encoding, field)?;
    let value = bits(*words.get(word)?, shift, width);
    Some(match (encoding, field) {
        // Resources are named in SGPR quads, the scalar base in pairs.
        (_, Field::Srsrc | Field::Ssamp) => value * 4,
        (Encoding::Smem, Field::Sbase) => value * 2,
        _ => value,
    })
}

/// (dword, shift, width) of `field` in `encoding`.
fn position(encoding: Encoding, field: Field) -> Option<(usize, u32, u32)> {
    use Encoding as E;
    use Field as F;
    // A flat table of AMD's microcode formats.
    Some(match (encoding, field) {
        (E::Sop1 | E::Sop2 | E::Sopk, F::Sdst) => (0, 16, 7),
        (E::Sop1 | E::Sop2 | E::Sopc, F::Ssrc0) => (0, 0, 8),
        (E::Sop2 | E::Sopc, F::Ssrc1) => (0, 8, 8),
        (E::Sopk | E::Sopp, F::Simm16) => (0, 0, 16),
        (E::Smem, F::Sbase) => (0, 0, 6),
        (E::Smem, F::Sdata) => (0, 6, 7),
        (E::Smem, F::Soffset) => (1, 25, 7),
        (E::Vop1 | E::Vop2, F::Vdst) => (0, 17, 8),
        (E::Vop1 | E::Vop2 | E::Vopc, F::Src0) => (0, 0, 9),
        (E::Vop2 | E::Vopc, F::Vsrc1) => (0, 9, 8),
        (E::Vop3 | E::Vop3p, F::Vdst) => (0, 0, 8),
        (E::Vop3, F::Sdst) => (0, 8, 7),
        (E::Vop3 | E::Vop3p, F::Src0) => (1, 0, 9),
        (E::Vop3 | E::Vop3p, F::Src1) => (1, 9, 9),
        (E::Vop3 | E::Vop3p, F::Src2) => (1, 18, 9),
        (E::Vintrp, F::Vsrc) => (0, 0, 8),
        (E::Vintrp, F::Attr) => (0, 8, 8),
        (E::Vintrp, F::Vdst) => (0, 18, 8),
        (E::Ds, F::Addr) => (1, 0, 8),
        (E::Ds, F::Data0) => (1, 8, 8),
        (E::Ds, F::Data1) => (1, 16, 8),
        (E::Ds, F::Vdst) => (1, 24, 8),
        (E::Mubuf | E::Mtbuf | E::Mimg, F::Vaddr) => (1, 0, 8),
        (E::Mubuf | E::Mtbuf | E::Mimg, F::Vdata) => (1, 8, 8),
        (E::Mubuf | E::Mtbuf | E::Mimg, F::Srsrc) => (1, 16, 5),
        (E::Mubuf | E::Mtbuf, F::Soffset) => (1, 24, 8),
        (E::Mimg, F::Ssamp) => (1, 21, 5),
        (E::Exp, F::Tgt) => (0, 4, 6),
        (E::Exp, F::Vsrc0) => (1, 0, 8),
        (E::Exp, F::Vsrc1) => (1, 8, 8),
        (E::Exp, F::Vsrc2) => (1, 16, 8),
        (E::Exp, F::Vsrc3) => (1, 24, 8),
        (E::Flat | E::Global | E::Scratch, F::Addr) => (1, 0, 8),
        (E::Flat | E::Global | E::Scratch, F::Data) => (1, 8, 8),
        (E::Flat | E::Global | E::Scratch, F::Saddr) => (1, 16, 7),
        (E::Flat | E::Global | E::Scratch, F::Vdst) => (1, 24, 8),
        _ => return None,
    })
}

/// `width` bits of `word` from bit `shift`.
pub(super) fn bits(word: u32, shift: u32, width: u32) -> u32 {
    if width == 0 {
        0
    } else {
        (word >> shift) & (u32::MAX >> (32 - width))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_encodings_apart() {
        let cases = [
            (0xBE80_0000, Encoding::Sop1),
            (0xBF00_0000, Encoding::Sopc),
            (0xBF80_0000, Encoding::Sopp),
            (0xB000_0000, Encoding::Sopk),
            (0x8000_0000, Encoding::Sop2),
            (0x7E00_0000, Encoding::Vop1),
            (0x7C00_0000, Encoding::Vopc),
            (0x0200_0000, Encoding::Vop2),
            (0xC800_0000, Encoding::Vintrp),
            (0xCC00_0000, Encoding::Vop3p),
            (0xD400_0000, Encoding::Vop3),
            (0xD800_0000, Encoding::Ds),
            (0xDC00_0000, Encoding::Flat),
            (0xDC00_4000, Encoding::Scratch),
            (0xDC00_8000, Encoding::Global),
            (0xE000_0000, Encoding::Mubuf),
            (0xE800_0000, Encoding::Mtbuf),
            (0xF000_0000, Encoding::Mimg),
            (0xF400_0000, Encoding::Smem),
            (0xF800_0000, Encoding::Exp),
        ];
        for (word, expected) in cases {
            assert_eq!(encoding(word), Some(expected), "{word:#x}");
        }
        assert_eq!(encoding(0xC000_0000), None);
        assert_eq!(encoding(0xDC00_C000), None);
    }

    #[test]
    fn counts_literals_lane_controls_and_address_dwords() {
        assert_eq!(dwords(Encoding::Sop2, 0x8000_00FF, 0, None), 2);
        assert_eq!(dwords(Encoding::Sop2, 0x8000_0000, 0, None), 1);
        assert_eq!(dwords(Encoding::Vop1, 0x7E00_00F9, 0, None), 2);
        assert_eq!(dwords(Encoding::Vop2, 0x0200_00FF, 0, None), 2);
        assert_eq!(dwords(Encoding::Vop3, 0xD400_0000, 255 << 18, None), 3);
        assert_eq!(dwords(Encoding::Vop3, 0xD400_0000, 0, None), 2);
        assert_eq!(dwords(Encoding::Mimg, 0xF000_0004, 0, None), 4);
        assert_eq!(dwords(Encoding::Smem, 0xF400_0000, 0, None), 2);
    }

    #[test]
    fn joins_split_opcodes() {
        assert_eq!(opcode(Encoding::Mubuf, 0xE200_0000, 0), 128);
        assert_eq!(opcode(Encoding::Mtbuf, 0xE800_0000, 1 << 21), 8);
        assert_eq!(opcode(Encoding::Mimg, 0xF000_0001 | 0x67 << 18, 0), 231);
    }

    #[test]
    fn scales_resource_and_base_fields() {
        assert_eq!(field(Encoding::Smem, Field::Sbase, &[3, 0]), Some(6));
        assert_eq!(field(Encoding::Mubuf, Field::Srsrc, &[0, 2 << 16]), Some(8));
        assert_eq!(field(Encoding::Mubuf, Field::Ssamp, &[0, 0]), None);
        assert_eq!(field(Encoding::Vop3, Field::Src2, &[0]), None);
    }
}

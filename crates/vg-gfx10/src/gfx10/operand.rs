//! Operand codes as text: the 9-bit source encoding every scalar and vector
//! ALU operand shares (SGPRs, special registers, inline constants, the
//! literal, VGPRs at 256 and up), and register ranges.
//!
//! Codes and names follow AMD's RDNA 2 ISA reference ("Scalar ALU
//! operands", "Vector ALU operands").

/// The highest SGPR a program can name.
const LAST_SGPR: u16 = 105;
const VCC_LO: u16 = 106;
const VCC_HI: u16 = 107;
const FIRST_TTMP: u16 = 108;
const LAST_TTMP: u16 = 123;
const M0: u16 = 124;
const NULL: u16 = 125;
const EXEC_LO: u16 = 126;
const EXEC_HI: u16 = 127;
const ZERO: u16 = 128;
const LAST_POSITIVE: u16 = 192;
const LAST_NEGATIVE: u16 = 208;
/// The literal: the dword after the instruction holds the value.
pub(super) const LITERAL: u16 = 255;
const FIRST_VGPR: u16 = 256;

/// `count` registers starting at `first` with prefix `prefix`: `v3`, `s[4:7]`.
pub(super) fn range(prefix: &str, first: u16, count: u16) -> String {
    match count {
        0 | 1 => format!("{prefix}{first}"),
        _ => format!("{prefix}[{first}:{}]", first + count - 1),
    }
}

/// A VGPR range.
pub(super) fn vgpr(first: u16, count: u16) -> String {
    range("v", first, count)
}

/// The literal dword as written: `lit(0x3f800000)`.
pub(super) fn literal(value: u32) -> String {
    format!("lit(0x{value:08x})")
}

/// Operand `code` covering `dwords` registers; `literal` is the dword that
/// follows the instruction, if any.
pub(super) fn source(code: u16, dwords: u16, literal_value: Option<u32>) -> String {
    // The encoding's ranges of codes, in order.
    match code {
        0..=LAST_SGPR => range("s", code, dwords),
        VCC_LO => pair("vcc", dwords),
        VCC_HI => "vcc_hi".to_owned(),
        FIRST_TTMP..=LAST_TTMP => range("ttmp", code - FIRST_TTMP, dwords),
        M0 => "m0".to_owned(),
        NULL => "null".to_owned(),
        EXEC_LO => pair("exec", dwords),
        EXEC_HI => "exec_hi".to_owned(),
        ZERO..=LAST_POSITIVE => (code - ZERO).to_string(),
        193..=LAST_NEGATIVE => format!("-{}", code - LAST_POSITIVE),
        LITERAL => literal_value.map_or_else(|| "lit(?)".to_owned(), literal),
        FIRST_VGPR.. => vgpr(code - FIRST_VGPR, dwords),
        _ => special(code),
    }
}

/// `vcc` or `exec` as a pair, else its low half.
fn pair(name: &str, dwords: u16) -> String {
    if dwords >= 2 {
        name.to_owned()
    } else {
        format!("{name}_lo")
    }
}

/// Codes 209 to 254: float constants and read-only registers.
fn special(code: u16) -> String {
    // A flat table of the encoding's fixed codes.
    let name = match code {
        235 => "src_shared_base",
        236 => "src_shared_limit",
        237 => "src_private_base",
        238 => "src_private_limit",
        239 => "src_pops_exiting_wave_id",
        240 => "0.5",
        241 => "-0.5",
        242 => "1.0",
        243 => "-1.0",
        244 => "2.0",
        245 => "-2.0",
        246 => "4.0",
        247 => "-4.0",
        248 => "0.15915494",
        251 => "src_vccz",
        252 => "src_execz",
        253 => "src_scc",
        254 => "src_lds_direct",
        _ => return format!("src_{code}"),
    };
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_and_ranges() {
        assert_eq!(source(5, 1, None), "s5");
        assert_eq!(source(4, 2, None), "s[4:5]");
        assert_eq!(source(8, 4, None), "s[8:11]");
        assert_eq!(source(VCC_LO, 2, None), "vcc");
        assert_eq!(source(VCC_LO, 1, None), "vcc_lo");
        assert_eq!(source(EXEC_LO, 2, None), "exec");
        assert_eq!(source(EXEC_LO, 1, None), "exec_lo");
        assert_eq!(source(EXEC_HI, 1, None), "exec_hi");
        assert_eq!(source(M0, 1, None), "m0");
        assert_eq!(source(NULL, 1, None), "null");
        assert_eq!(source(FIRST_TTMP + 2, 2, None), "ttmp[2:3]");
        assert_eq!(source(FIRST_VGPR + 7, 1, None), "v7");
        assert_eq!(source(FIRST_VGPR + 20, 2, None), "v[20:21]");
    }

    #[test]
    fn constants_and_the_literal() {
        assert_eq!(source(ZERO, 1, None), "0");
        assert_eq!(source(ZERO + 64, 1, None), "64");
        assert_eq!(source(193, 1, None), "-1");
        assert_eq!(source(208, 1, None), "-16");
        assert_eq!(source(242, 1, None), "1.0");
        assert_eq!(source(245, 2, None), "-2.0");
        assert_eq!(source(253, 1, None), "src_scc");
        assert_eq!(source(LITERAL, 1, Some(0x3F80_0000)), "lit(0x3f800000)");
        assert_eq!(source(LITERAL, 1, None), "lit(?)");
        assert_eq!(source(220, 1, None), "src_220");
    }
}

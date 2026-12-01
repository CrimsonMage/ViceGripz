//! Text of memory and export instructions: LDS/GDS (DS), buffers (MUBUF,
//! MTBUF), images (MIMG), exports, and flat, global and scratch memory.
//!
//! Register counts the opcode table cannot know are worked out from the
//! instruction: a buffer's address VGPRs from OFFEN and IDXEN, an image's
//! data VGPRs from DMASK, D16 and TFE, its address VGPRs from the opcode
//! and DIM (AMD's RDNA 2 ISA reference, "Image Opcodes with/without a
//! Sampler"), a global access's address from whether it has an SGPR base.

use super::isa::{Field, Kind, Operand};
use super::operand;
use super::text::{View, export_target, flag, join};

/// The SADDR code of "no scalar base".
const NULL: u32 = 125;

/// DS: address and data VGPRs as the table lists them; one 16-bit offset,
/// or two 8-bit ones for the two-address opcodes; `gds`.
pub(super) fn ds(view: &View) -> String {
    let name = view.opcode.name;
    let (offset0, offset1) = (view.bits(0, 0, 8), view.bits(0, 8, 8));
    let mut modifiers = Vec::new();
    if ["read2", "write2", "wrxchg2"]
        .iter()
        .any(|two| name.contains(two))
    {
        if offset0 != 0 {
            modifiers.push(format!("offset0:{offset0}"));
        }
        if offset1 != 0 {
            modifiers.push(format!("offset1:{offset1}"));
        }
    } else if offset0 | offset1 << 8 != 0 {
        modifiers.push(format!("offset:{}", offset0 | offset1 << 8));
    }
    flag(&mut modifiers, view.bit(0, 17), "gds");
    join(name, &view.operands(), &modifiers)
}

/// MUBUF and MTBUF: data, address (one VGPR, two with both OFFEN and
/// IDXEN), resource, offset register; then `idxen`, `offen`, the immediate
/// offset, the format and the cache bits.
pub(super) fn buffer(view: &View) -> String {
    let (offen, idxen) = (view.bit(0, 12), view.bit(0, 13));
    let tfe = view.bit(1, 23);
    let operands: Vec<String> = view
        .opcode
        .operands
        .iter()
        .map(|o| match o.field {
            Field::Vdata => {
                operand::vgpr(view.field(Field::Vdata) as u16, o.dwords() + u16::from(tfe))
            }
            Field::Vaddr => operand::vgpr(
                view.field(Field::Vaddr) as u16,
                if offen && idxen { 2 } else { 1 },
            ),
            _ => view.operand(o),
        })
        .collect();
    let mut modifiers = Vec::new();
    flag(&mut modifiers, idxen, "idxen");
    flag(&mut modifiers, offen, "offen");
    if view.bits(0, 0, 12) != 0 {
        modifiers.push(format!("offset:{}", view.bits(0, 0, 12)));
    }
    if view.instruction.encoding == super::Encoding::Mtbuf {
        modifiers.push(format!("format:[{}]", buffer_format(view.bits(0, 19, 7))));
    }
    flag(&mut modifiers, view.bit(0, 14), "glc");
    flag(&mut modifiers, view.bit(1, 22), "slc");
    flag(&mut modifiers, view.bit(0, 15), "dlc");
    flag(
        &mut modifiers,
        view.instruction.encoding == super::Encoding::Mubuf && view.bit(0, 16),
        "lds",
    );
    flag(&mut modifiers, tfe, "tfe");
    join(view.opcode.name, &operands, &modifiers)
}

/// The data formats of buffers (AMD's RDNA 2 ISA reference, "Buffer and
/// Image Data Formats"), as `BUF_FMT_8_8_8_8_UNORM`.
fn buffer_format(format: u32) -> String {
    // A flat table of the reference's numbered formats.
    let name = match format {
        0 => "INVALID",
        1 => "8_UNORM",
        2 => "8_SNORM",
        3 => "8_USCALED",
        4 => "8_SSCALED",
        5 => "8_UINT",
        6 => "8_SINT",
        7 => "16_UNORM",
        8 => "16_SNORM",
        9 => "16_USCALED",
        10 => "16_SSCALED",
        11 => "16_UINT",
        12 => "16_SINT",
        13 => "16_FLOAT",
        14 => "8_8_UNORM",
        15 => "8_8_SNORM",
        16 => "8_8_USCALED",
        17 => "8_8_SSCALED",
        18 => "8_8_UINT",
        19 => "8_8_SINT",
        20 => "32_UINT",
        21 => "32_SINT",
        22 => "32_FLOAT",
        23 => "16_16_UNORM",
        24 => "16_16_SNORM",
        25 => "16_16_USCALED",
        26 => "16_16_SSCALED",
        27 => "16_16_UINT",
        28 => "16_16_SINT",
        29 => "16_16_FLOAT",
        36 => "10_11_11_FLOAT",
        43 => "11_11_10_FLOAT",
        44 => "10_10_10_2_UNORM",
        45 => "10_10_10_2_SNORM",
        48 => "10_10_10_2_UINT",
        49 => "10_10_10_2_SINT",
        50 => "2_10_10_10_UNORM",
        51 => "2_10_10_10_SNORM",
        52 => "2_10_10_10_USCALED",
        53 => "2_10_10_10_SSCALED",
        54 => "2_10_10_10_UINT",
        55 => "2_10_10_10_SINT",
        56 => "8_8_8_8_UNORM",
        57 => "8_8_8_8_SNORM",
        58 => "8_8_8_8_USCALED",
        59 => "8_8_8_8_SSCALED",
        60 => "8_8_8_8_UINT",
        61 => "8_8_8_8_SINT",
        62 => "32_32_UINT",
        63 => "32_32_SINT",
        64 => "32_32_FLOAT",
        65 => "16_16_16_16_UNORM",
        66 => "16_16_16_16_SNORM",
        67 => "16_16_16_16_USCALED",
        68 => "16_16_16_16_SSCALED",
        69 => "16_16_16_16_UINT",
        70 => "16_16_16_16_SINT",
        71 => "16_16_16_16_FLOAT",
        72 => "32_32_32_UINT",
        73 => "32_32_32_SINT",
        74 => "32_32_32_FLOAT",
        75 => "32_32_32_32_UINT",
        76 => "32_32_32_32_SINT",
        77 => "32_32_32_32_FLOAT",
        other => return other.to_string(),
    };
    format!("BUF_FMT_{name}")
}

/// MIMG: data, address (a range, or a list when the address dwords are
/// not contiguous), resource and sampler; then the mask, dimension and flags.
pub(super) fn image(view: &View) -> String {
    let a16 = view.bit(1, 30);
    let dim = view.bits(0, 3, 3);
    let operands: Vec<String> = view
        .opcode
        .operands
        .iter()
        .map(|o| match o.field {
            Field::Vdata => operand::vgpr(view.field(Field::Vdata) as u16, image_data_dwords(view)),
            Field::Vaddr => image_address(view, address_dwords(view.opcode.name, dim, a16)),
            Field::Srsrc => operand::source(
                view.field(Field::Srsrc) as u16,
                if view.bit(0, 15) { 4 } else { 8 },
                None,
            ),
            _ => view.operand(o),
        })
        .collect();
    let mut modifiers = Vec::new();
    let dmask = view.bits(0, 8, 4);
    if dmask != 1 {
        modifiers.push(format!("dmask:0x{dmask:x}"));
    }
    modifiers.push(format!("dim:SQ_RSRC_IMG_{}", DIMENSIONS[dim as usize]));
    for (word, bit, name) in [
        (0, 15, "r128"),
        (0, 12, "unorm"),
        (0, 7, "dlc"),
        (0, 13, "glc"),
        (0, 25, "slc"),
        (1, 30, "a16"),
        (0, 16, "tfe"),
        (0, 17, "lwe"),
        (1, 31, "d16"),
    ] {
        flag(&mut modifiers, view.bit(word, bit), name);
    }
    join(view.opcode.name, &operands, &modifiers)
}

/// The DIM field's surfaces.
const DIMENSIONS: [&str; 8] = [
    "1D",
    "2D",
    "3D",
    "CUBE",
    "1D_ARRAY",
    "2D_ARRAY",
    "2D_MSAA",
    "2D_MSAA_ARRAY",
];

/// Data VGPRs: four for a gather, else one per DMASK bit; halved (rounded
/// up) with D16; one more with TFE or LWE.
fn image_data_dwords(view: &View) -> u16 {
    let components = if view.opcode.name.starts_with("image_gather4") {
        4
    } else {
        view.bits(0, 8, 4).count_ones().max(1)
    };
    let dwords = if view.bit(1, 31) {
        components.div_ceil(2)
    } else {
        components
    };
    dwords as u16 + u16::from(view.bit(0, 16) || view.bit(0, 17))
}

/// The address operand: `v[2:3]`, or with NSA dwords `[v12,v3]`.
fn image_address(view: &View, count: u16) -> String {
    let first = view.field(Field::Vaddr);
    if view.instruction.words.len() <= 2 {
        return operand::vgpr(first as u16, count);
    }
    let extra = view.instruction.words[2..]
        .iter()
        .flat_map(|w| w.to_le_bytes());
    let registers: Vec<String> = std::iter::once(first as u8)
        .chain(extra)
        .take(usize::from(count))
        .map(|r| format!("v{r}"))
        .collect();
    format!("[{}]", registers.join(","))
}

/// Address dwords of image opcode `name` on surface `dim`: offset, bias,
/// z-compare, derivatives, then the coordinates with any LOD, clamp or mip
/// level; with A16 the 16-bit components pack two to a dword.
fn address_dwords(name: &str, dim: u32, a16: bool) -> u16 {
    if let Some(bvh) = bvh_address_dwords(name, a16) {
        return bvh;
    }
    if name == "image_get_resinfo" {
        return 1;
    }
    let coordinates: u16 = [1, 2, 3, 3, 2, 3, 3, 4][dim as usize];
    let derivatives = [2, 4, 6, 4, 2, 4, 4, 4][dim as usize];
    let suffixes: Vec<&str> = name.split('_').skip(2).collect();
    let has = |suffix: &str| suffixes.contains(&suffix);
    let extras = ["o", "b", "c"].iter().filter(|s| has(s)).count() as u16;
    let body = coordinates + u16::from(has("l") || has("cl") || has("mip"));
    let gradients: u16 = if has("d") || has("cd") {
        derivatives
    } else {
        0
    };
    if a16 {
        extras + gradients.div_ceil(2) + body.div_ceil(2)
    } else {
        extras + gradients + body
    }
}

/// The ray-tracing opcodes' fixed address dwords.
fn bvh_address_dwords(name: &str, a16: bool) -> Option<u16> {
    match name {
        "image_bvh_intersect_ray" => Some(if a16 { 8 } else { 11 }),
        "image_bvh64_intersect_ray" => Some(if a16 { 9 } else { 12 }),
        _ => None,
    }
}

/// Export: target, then a source per channel (`off` where EN leaves the
/// channel out; compressed, two channels share each of the first two
/// sources); `done`, `compr`, `vm`.
pub(super) fn export(view: &View) -> String {
    let enabled = view.bits(0, 0, 4);
    let compressed = view.bit(0, 10);
    let sources = [Field::Vsrc0, Field::Vsrc1, Field::Vsrc2, Field::Vsrc3];
    let mut operands = vec![export_target(view.field(Field::Tgt))];
    for channel in 0..4 {
        let source = if compressed {
            sources[channel / 2]
        } else {
            sources[channel]
        };
        let on = enabled & (1 << channel) != 0;
        operands.push(if on {
            operand::vgpr(view.field(source) as u16, 1)
        } else {
            "off".to_owned()
        });
    }
    let mut modifiers = Vec::new();
    flag(&mut modifiers, view.bit(0, 11), "done");
    flag(&mut modifiers, compressed, "compr");
    flag(&mut modifiers, view.bit(0, 12), "vm");
    join(view.opcode.name, &operands, &modifiers)
}

/// FLAT, GLOBAL and SCRATCH: data and address VGPRs, the scalar base
/// (`null` for none); the signed immediate offset and cache bits.
pub(super) fn flat(view: &View) -> String {
    let base = view.field(Field::Saddr);
    let operands: Vec<String> = view
        .opcode
        .operands
        .iter()
        .map(|o| flat_operand(view, o, base))
        .collect();
    let mut modifiers = Vec::new();
    let offset = (view.bits(0, 0, 12) << 20) as i32 >> 20;
    if offset != 0 {
        modifiers.push(format!("inst_offset:{offset}"));
    }
    flag(&mut modifiers, view.bit(0, 16), "glc");
    flag(&mut modifiers, view.bit(0, 17), "slc");
    flag(&mut modifiers, view.bit(0, 12), "dlc");
    flag(&mut modifiers, view.bit(0, 13), "lds");
    join(view.opcode.name, &operands, &modifiers)
}

/// One operand of a flat-family instruction: a global address is 64 bits
/// without a scalar base and a 32-bit offset with one.
fn flat_operand(view: &View, o: &Operand, base: u32) -> String {
    match (o.field, o.kind) {
        (Field::Addr, Kind::Vgpr)
            if view.instruction.encoding == super::Encoding::Global && base != NULL =>
        {
            operand::vgpr(view.field(Field::Addr) as u16, 1)
        }
        (Field::Saddr, _) if base == NULL => "null".to_owned(),
        _ => view.operand(o),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_address_dwords_by_opcode_and_dimension() {
        let (d1, d2, d3, cube, array2) = (0, 1, 2, 3, 5);
        assert_eq!(address_dwords("image_sample", d2, false), 2);
        assert_eq!(address_dwords("image_sample_b", d2, false), 3);
        assert_eq!(address_dwords("image_sample_c_lz", d2, false), 3);
        assert_eq!(address_dwords("image_sample_d", d2, false), 6);
        assert_eq!(address_dwords("image_sample_d_cl", cube, false), 8);
        assert_eq!(address_dwords("image_sample_l", d3, false), 4);
        assert_eq!(address_dwords("image_gather4_l_o", d2, false), 4);
        assert_eq!(address_dwords("image_load", array2, false), 3);
        assert_eq!(address_dwords("image_load_mip", d1, false), 2);
        assert_eq!(address_dwords("image_get_resinfo", d3, false), 1);
        assert_eq!(address_dwords("image_bvh64_intersect_ray", d1, false), 12);
        assert_eq!(address_dwords("image_sample_d", d2, true), 3);
    }

    #[test]
    fn buffer_formats() {
        assert_eq!(buffer_format(56), "BUF_FMT_8_8_8_8_UNORM");
        assert_eq!(buffer_format(24), "BUF_FMT_16_16_SNORM");
        assert_eq!(buffer_format(31), "31");
    }
}

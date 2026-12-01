//! The programs the console's GPU runs, read from a container's code part:
//! for each, the hardware stage, the wave size, the VGPRs it allocates,
//! where its root parameters and the resources it reads arrive, and its
//! machine code.
//!
//! The title's own containers carry them in the `DXIL` part, deflated
//! ([`dxil`] finds the payloads, [`fssm`] reads one); containers that
//! AMD's compiler made carry an `FSPX` payload in an `ACCC` part
//! ([`fspx`]).

mod dxil;
mod fspx;
mod fssm;

use crate::ShaderError;

/// The hardware stage a program runs in, as AMD's GPUs name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HwStage {
    /// Local shader: a vertex shader feeding tessellation.
    Ls,
    /// Hull shader.
    Hs,
    /// Export shader: a vertex or domain shader feeding a geometry shader.
    Es,
    /// Geometry shader.
    Gs,
    /// Vertex shader feeding the rasterizer.
    Vs,
    /// Pixel shader.
    Ps,
    /// Mesh shader.
    Ms,
    /// Compute shader.
    Cs,
}

/// One program and what it needs to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeProgram {
    /// The stage it runs in.
    pub stage: HwStage,
    /// 64 lanes per wave, else 32.
    pub wave64: bool,
    /// Vector registers allocated per lane.
    pub vgprs: u16,
    /// The root signature's parameters, as they arrive in the program.
    pub layout: Vec<RootParam>,
    /// The descriptor ranges the code reads.
    pub used: Vec<UsedResource>,
    /// The machine code (GFX10 instructions, see [`crate::gfx10`]).
    pub code: Vec<u8>,
}

/// How a root parameter (or a range a program reads) is bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RootType {
    /// Root constants: their values in user data.
    Constants,
    /// A root descriptor: a buffer's address in user data.
    Descriptor,
    /// A descriptor table: its address in user data.
    Table,
    /// A static sampler: its words are in the code.
    ImmediateSampler,
    /// Bindless access to the resource heap.
    ResourceHeap,
    /// Bindless access to the sampler heap.
    SamplerHeap,
    /// A value not seen in the title's data.
    Other(u32),
}

impl RootType {
    /// The type a container's records write as a number.
    pub fn from_raw(raw: u32) -> RootType {
        match raw {
            0 => RootType::Constants,
            1 => RootType::Descriptor,
            3 => RootType::Table,
            4 => RootType::ImmediateSampler,
            5 => RootType::ResourceHeap,
            6 => RootType::SamplerHeap,
            other => RootType::Other(other),
        }
    }
}

/// A root signature parameter and where the program finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RootParam {
    /// How it is bound.
    pub root: RootType,
    /// For a table's range: its offset in the table, in dwords.
    pub table_offset_dwords: u32,
    /// The user-data SGPRs it takes.
    pub sgprs: u32,
    /// The first shader register (`t`, `s`, `b`, `u` number) it binds.
    pub base_register: u32,
    /// The first user-data dword it arrives in.
    pub user_data: u8,
    /// Its index in the root signature.
    pub slot: u8,
}

/// The kind of view a descriptor range holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceType {
    /// Shader resource views (textures, read-only buffers).
    Srv,
    /// Samplers.
    Sampler,
    /// Constant buffers.
    Cbv,
    /// Unordered access views.
    Uav,
    /// A value not seen in the title's data.
    Other(u8),
}

impl ResourceType {
    /// The kind a container's records write as a number.
    pub fn from_raw(raw: u8) -> ResourceType {
        match raw {
            0 => ResourceType::Srv,
            1 => ResourceType::Sampler,
            2 => ResourceType::Cbv,
            3 => ResourceType::Uav,
            other => ResourceType::Other(other),
        }
    }
}

/// A descriptor range the code reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsedResource {
    /// What the range holds.
    pub kind: ResourceType,
    /// How it is bound.
    pub root: RootType,
    /// Its offset in its table, in dwords.
    pub table_offset_dwords: u32,
    /// Its first shader register.
    pub lower_bound: u32,
    /// The bytes between elements of a structured buffer (0 if none).
    pub stride: u32,
    /// The size of one descriptor in dwords.
    pub dwords: u8,
    /// The user-data dword its table or descriptor arrives in.
    pub user_data: u8,
    /// The root signature slot it belongs to.
    pub slot: u8,
}

/// The programs in a container's code part ([`crate::Container::code_part`]).
pub fn native_programs(part: &[u8]) -> Result<Vec<NativeProgram>, ShaderError> {
    if part.starts_with(fspx::MAGIC) {
        return Ok(vec![fspx::program(part)?]);
    }
    let mut programs = Vec::new();
    for payload in dxil::payloads(part)? {
        programs.extend(fssm::programs(&payload)?);
    }
    Ok(programs)
}

/// The `size` bytes at `offset` of `bytes`, if they lie inside it.
pub(crate) fn bytes(bytes: &[u8], offset: u64, size: u64) -> Option<&[u8]> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(usize::try_from(size).ok()?)?;
    bytes.get(start..end)
}

/// The little-endian `u32` at `at` of a record the caller has sized.
pub(crate) fn le32(record: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::fssm::build::{Program, payload, root_record};
    use super::*;
    use crate::dxbc::{Container, FourCC, build as container};

    /// A vertex shader that may feed a geometry shader is two payloads: the
    /// export-shader program and the plain vertex-shader one.
    #[test]
    fn a_dxil_part_gives_the_programs_of_every_payload() {
        let layout = [root_record(3, 0, 1, 14, 8, 0)];
        let es = payload(&[Program {
            slot: 2,
            wave32: false,
            vgprs: 18,
            layout: &layout,
            used: &[],
            code: &[1, 2, 3, 4],
        }]);
        let vs = payload(&[Program {
            slot: 4,
            wave32: false,
            vgprs: 10,
            layout: &layout,
            used: &[],
            code: &[5, 6, 7, 8],
        }]);
        let bytes = container(&[
            (FourCC::SFI0, &[0; 8]),
            (FourCC::DXIL, &super::dxil::build::part(&[&es, &vs])),
            (FourCC::HASH, &[0; 20]),
        ]);
        let parsed = Container::parse(&bytes).expect("container");
        let programs =
            native_programs(parsed.code_part().expect("code part").data).expect("programs");
        let summary: Vec<_> = programs
            .iter()
            .map(|p| (p.stage, p.vgprs, p.code.clone(), p.layout.len()))
            .collect();
        assert_eq!(
            summary,
            [
                (HwStage::Es, 18, vec![1, 2, 3, 4], 1),
                (HwStage::Vs, 10, vec![5, 6, 7, 8], 1)
            ]
        );
    }

    #[test]
    fn raw_types_map_to_their_names() {
        assert_eq!(RootType::from_raw(5), RootType::ResourceHeap);
        assert_eq!(RootType::from_raw(6), RootType::SamplerHeap);
        assert_eq!(RootType::from_raw(2), RootType::Other(2));
        assert_eq!(ResourceType::from_raw(3), ResourceType::Uav);
        assert_eq!(ResourceType::from_raw(9), ResourceType::Other(9));
    }

    #[test]
    fn a_part_that_is_neither_kind_is_refused() {
        assert!(native_programs(b"not a program at all, just bytes").is_err());
        assert!(native_programs(&[]).is_err());
    }
}

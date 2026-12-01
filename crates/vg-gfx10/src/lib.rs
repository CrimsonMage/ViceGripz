//! The console's shader containers, read for viewing.
//!
//! A shader record unpacks to a DXBC container ([`dxbc`]). Where a PC
//! container carries DXIL, the console's carries the programs its GPU runs:
//! RDNA 2 machine code with the stage it runs in, its register budget and
//! where its root parameters and resources arrive ([`native`]). [`gfx10`]
//! splits that code into instructions and writes each as text in AMD's
//! assembler syntax.
//!
//! Bytes in, structures and text out: nothing here reads files, executes
//! or translates a shader.

pub mod dxbc;
pub mod gfx10;
pub mod native;

pub use dxbc::{Container, FourCC, Part};
pub use native::{
    HwStage, NativeProgram, ResourceType, RootParam, RootType, UsedResource, native_programs,
};

/// Why a container, a program or its code could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShaderError {
    /// The bytes are not laid out as the format says.
    #[error("malformed shader data: {0}")]
    Malformed(&'static str),
}

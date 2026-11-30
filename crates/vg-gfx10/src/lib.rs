//! The console's shader containers, read as far as the shader-record view
//! needs: a container's native RDNA2 (GFX10) programs, their stages and
//! resources, and their machine code decoded and printed as text.
//!
//! An Xbox Series shader is a standard DXBC container ([`dxbc`]). Its `DXIL`
//! part may carry Xbox additions around the LLVM bitcode: an `XDAT` table
//! indexing blobs, among them the zlib-packed GFX10 programs ([`native`]).
//! A container of another compiler has its GFX10 code in an `ACCC` part
//! instead (`native/fspx.rs`). The code is decoded by [`gfx10`].
//!
//! Taken from the shader translator of Vulkan-Victory (`victory-shader`),
//! without the translation: only the container reader and the decoder.

pub mod dxbc;
pub mod gfx10;
pub mod native;

pub use dxbc::{Container, FourCC, Part, containers};
pub use native::{
    HwStage, NativeProgram, ResourceType, RootParam, RootType, UsedResource, native_programs,
};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ShaderError {
    #[error("not a DXBC container")]
    NotDxbc,
    #[error("malformed shader: {0}")]
    Malformed(&'static str),
    #[error("GFX10 code at {offset:#x}: {reason}")]
    Isa { offset: usize, reason: &'static str },
}

//! Everything specific to the title's files: its archives ([`rpf`]), its
//! streamed texture databases ([`ttpf`]), its audio banks ([`adat`]), its
//! shader records ([`sgd5`]), the states their descriptions declare
//! ([`shader_states`]), its plain structured payloads ([`pso`]) and its
//! binary XML data files ([`rbf`]).
//! Pure: bytes in, structures out, no I/O. What may and may not be stored
//! in this repository is in CONTRIBUTING.md.

pub mod adat;
pub mod pso;
pub mod rbf;
pub mod rpf;
pub mod sgd5;
pub mod shader_states;
pub mod ttpf;

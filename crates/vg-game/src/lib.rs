//! Everything specific to the title's files: its archives ([`rpf`]), its
//! streamed texture databases ([`ttpf`]), its audio banks ([`adat`]) and its
//! shader records ([`sgd5`]). Pure: bytes in, structures out, no I/O. What
//! may and may not be stored in this repository is in CONTRIBUTING.md.

pub mod adat;
pub mod rpf;
pub mod sgd5;
pub mod ttpf;

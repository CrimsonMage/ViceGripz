//! Formats of the console platform rather than of one title, so any Xbox
//! Series title's files use them.
//!
//! Every module is pure: it takes bytes and gives bytes or structures, and
//! reads no files. [`texture`] lays out the GPU's tiled textures and copies
//! mips to and from linear rows; [`bcpack`] unpacks BCPack streams of BC
//! blocks; [`xma`] decodes XMA2 audio.

pub mod bcpack;
pub mod texture;
pub mod xma;

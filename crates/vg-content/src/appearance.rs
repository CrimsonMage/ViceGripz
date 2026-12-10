//! A character's appearance as the title assembles it: the model's
//! outfits, the bag of properties an outfit gives, and the appearance
//! library those properties name (skin tone, skin layers, eyes, the
//! hair's bedding and colour). The evaluator's feeds 57 and 64
//! (`characters-bodies`, "the character -> appearance join") are the
//! source; READ against inferred is marked where each reader says it.
//!
//! - [`catalogue`]: model infos, choices, outfits and items, from the
//!   packs' plain payloads and page directories;
//! - [`bag`]: an outfit walked into its bag;
//! - [`library`]: the appearance library (a plain payload of the data
//!   archive);
//! - [`worn`]: a bag joined to the library;
//! - [`records`]: the record access both kinds of file share.

pub mod bag;
pub mod catalogue;
pub mod library;
pub mod records;
pub mod worn;

pub use bag::Bag;
pub use catalogue::Catalogue;
pub use library::Library;
pub use worn::{Appearance, Offered, StateTextures};

#[cfg(test)]
mod tests;

//! Reads the content files of a dump for viewing, without the title
//! running: the streamed texture databases ([`textures`]), the shader
//! archive ([`shaders`]) and what is plain of the archives ([`archive`]).
//! Format knowledge lives in `vg-formats`, `vg-game` and
//! `vg-gfx10`; this crate adds the file access (read-only mappings,
//! so a multi-GB file is never read whole) and turns entries into pixels
//! and text. Nothing here writes game data; where exports go is the
//! caller's concern, checked by [`ensure_outside_repo`] ([`policy`]).

pub mod activity;
pub mod aliases;
pub mod appearance;
pub mod anim;
pub mod assembly;
pub mod archive;
pub mod audio;
pub mod bc;
pub mod bounds;
pub mod branches;
pub mod bcpack_tables;
pub mod bccache;
pub mod cachekey;
pub mod catalogue;
pub mod category;
pub mod compose;
pub mod collision;
pub mod cube;
pub mod dictionary;
pub mod effects;
pub mod dress;
pub mod face;
pub mod face_network;
pub mod fragment;
pub mod gather;
pub mod grass;
pub mod groom;
pub mod ground_tiles;
pub mod hair;
pub mod hair_lighting;
pub mod image;
pub mod instanced;
pub mod interior;
pub mod lights;
pub mod lod;
pub mod look;
pub mod map;
pub mod marks;
pub mod mesh;
pub mod migrate;
pub mod model;
pub mod names;
pub mod patch;
pub mod physdata;
pub mod pixels;
pub mod policy;
pub mod people;
pub mod pso;
pub mod pose;
pub mod raster;
pub mod rigid;
pub mod roads;
pub mod rpf9;
pub mod rooms;
pub mod scan;
pub mod scenario_info;
pub mod sealed;
pub mod scene;
pub mod schema;
pub mod shaders;
pub mod skeleton;
pub mod sources;
pub mod speech;
pub mod stats;
#[cfg(any(test, feature = "synthetic"))]
pub mod synthetic;
pub mod textures;
pub mod timecycle;
pub mod usable;
pub mod vehicle_colours;
pub mod vehicles;
pub mod water;
pub mod wardrobe;
pub mod windows;
pub mod world;

use std::path::Path;

pub use policy::{PolicyError, ensure_outside_repo};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("texture database: {0}")]
    Ttpf(#[from] vg_game::ttpf::Error),
    #[error("archive: {0}")]
    Rpf(#[from] vg_game::rpf::Error),
    #[error("audio bank: {0}")]
    Adat(#[from] vg_game::adat::Error),
    #[error("texture layout: {0:?}")]
    Layout(vg_formats::texture::Error),
    #[error("BCPack: {0}")]
    BcPack(#[from] vg_formats::bcpack::Error),
    #[error("{0}")]
    Unsupported(String),
    #[error("corrupt data: {0}")]
    Corrupt(&'static str),
}

/// What a file of the dump is, by its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// `RDS5`: a streamed texture database.
    Textures,
    /// `RPF9`: an archive.
    Archive,
    Other,
}

impl Kind {
    pub fn of(start: &[u8]) -> Kind {
        match start.get(..4) {
            Some(m) if m == vg_game::ttpf::MAGIC => Kind::Textures,
            Some(m) if m == vg_game::rpf::MAGIC => Kind::Archive,
            _ => Kind::Other,
        }
    }

    /// Reads the first bytes of `path`.
    pub fn of_file(path: &Path) -> std::io::Result<Kind> {
        use std::io::Read;
        let mut start = [0u8; 4];
        let n = std::fs::File::open(path)?.read(&mut start)?;
        Ok(Kind::of(&start[..n]))
    }
}

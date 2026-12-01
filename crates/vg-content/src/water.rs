//! The water: the level's water quads, as the title keeps them in one
//! plain `PSIN` payload of the world archive (`pso.rs`) whose root is a
//! `WaterData` with an array `WaterQuads` of `WaterQuad`.
//!
//! A `WaterQuad` (44 bytes) is a rectangle of the world seen from above,
//! `minX`, `minY`, `maxX`, `maxY` in whole metres (signed 16-bit), with
//! the height of its surface `z`, a `Type`, a transparency per corner
//! (`a1` to `a4`) and the switches `IsInvisible`, `HasLimitedDepth` and
//! `NoStencil`; the rest of its members are not named here.
//!
//! Measured on a dump: one such payload, 2,629 quads. The title's ocean
//! itself is a simulation (`OceanSimPresets`, control maps), the quads
//! say where water is and at which height.

use std::path::{Path, PathBuf};

use crate::pso::Pso;
use crate::schema::kind;

/// One quad of water.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    /// Its corners seen from above, in metres.
    pub min: [f32; 2],
    pub max: [f32; 2],
    /// The height of its surface.
    pub height: f32,
    /// Its `Type` (the kinds are not named here).
    pub kind: u8,
    /// The transparency of its corners (`a1` to `a4`).
    pub alpha: [u8; 4],
    pub invisible: bool,
    pub limited_depth: bool,
    pub no_stencil: bool,
}

impl Quad {
    /// Whether it covers `point`, seen from above.
    pub fn covers(&self, point: [f32; 2]) -> bool {
        (self.min[0]..=self.max[0]).contains(&point[0]) && (self.min[1]..=self.max[1]).contains(&point[1])
    }

    /// How far it is from `point`, seen from above.
    pub fn distance_from(&self, point: [f32; 2]) -> f32 {
        let dx = (self.min[0] - point[0]).max(point[0] - self.max[0]).max(0.0);
        let dy = (self.min[1] - point[1]).max(point[1] - self.max[1]).max(0.0);
        (dx * dx + dy * dy).sqrt()
    }
}

/// The level's water.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Water {
    pub quads: Vec<Quad>,
    /// Where they were read from: the archive and its payload's number.
    pub source: Option<(PathBuf, usize)>,
}

impl Water {
    /// The quads that come within `radius` of `centre`, seen from above.
    pub fn near(&self, centre: [f32; 2], radius: f32) -> impl Iterator<Item = &Quad> {
        self.quads.iter().filter(move |q| q.distance_from(centre) <= radius)
    }

    /// The height of the water at `point`: the highest visible quad that
    /// covers it.
    pub fn height_at(&self, point: [f32; 2]) -> Option<f32> {
        self.quads.iter().filter(|q| !q.invisible && q.covers(point)).map(|q| q.height).reduce(f32::max)
    }
}

/// The water quads of a `PSIN` payload; `None` if it holds none.
pub fn quads_in(bytes: &[u8]) -> Option<Vec<Quad>> {
    let pso = Pso::read(bytes)?;
    let quad = pso.struct_named("WaterQuad")?;
    let at = |name: &str, k: u8| quad.offset(name, k);
    let (min_x, min_y, max_x, max_y) = (at("minX", kind::I16)?, at("minY", kind::I16)?, at("maxX", kind::I16)?, at("maxY", kind::I16)?);
    let height = at("z", kind::F32)?;
    let kind_at = at("Type", kind::U8);
    let alpha = ["a1", "a2", "a3", "a4"].map(|n| at(n, kind::U8));
    let switch = |n: &str| at(n, BOOL);
    let (invisible, limited, stencil) = (switch("IsInvisible"), switch("HasLimitedDepth"), switch("NoStencil"));
    let size = quad.size as usize;
    if size == 0 {
        return None;
    }
    let mut out = Vec::new();
    for block in pso.blocks_of("WaterQuad") {
        for r in block.chunks_exact(size) {
            let short = |o: usize| f32::from(i16::from_le_bytes([r[o], r[o + 1]]));
            let byte = |o: Option<usize>| o.and_then(|o| r.get(o).copied()).unwrap_or(0);
            out.push(Quad {
                min: [short(min_x), short(min_y)],
                max: [short(max_x), short(max_y)],
                height: f32::from_le_bytes(r[height..height + 4].try_into().ok()?),
                kind: byte(kind_at),
                alpha: alpha.map(byte),
                invisible: byte(invisible) != 0,
                limited_depth: byte(limited) != 0,
                no_stencil: byte(stencil) != 0,
            });
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The type byte of a boolean member.
const BOOL: u8 = 0x01;

/// The water of the archives `archives` (each its path, bytes and
/// payloads): the first plain `PSIN` payload that holds water quads. The
/// search reads every such payload (seconds for the world archive's
/// 6,982), so which payload it was is kept under `cache` beside the
/// archive's scan index and read from there next time.
pub fn find<'a>(cache: &Path, archives: impl IntoIterator<Item = (&'a Path, &'a [u8], &'a [crate::scan::Item])>) -> Water {
    let archives: Vec<_> = archives.into_iter().collect();
    for &(path, bytes, items) in &archives {
        if let Some(at) = kept(cache, path, items.len())
            && let Some(quads) = items.get(at).and_then(|item| crate::scan::read(bytes, item, usize::MAX).ok()).and_then(|d| quads_in(&d))
        {
            return Water { quads, source: Some((path.to_path_buf(), at)) };
        }
    }
    for &(path, bytes, items) in &archives {
        for (at, item) in items.iter().enumerate() {
            if &item.head[..4] != b"PSIN" {
                continue;
            }
            let Ok(data) = crate::scan::read(bytes, item, usize::MAX) else {
                continue;
            };
            if let Some(quads) = quads_in(&data) {
                keep(cache, path, items.len(), at);
                return Water { quads, source: Some((path.to_path_buf(), at)) };
            }
        }
    }
    Water::default()
}

const MAGIC: &[u8; 8] = b"VVWATER1";

/// The archive's size and time of change, which a kept note must match.
fn stamp(archive: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(archive).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some((meta.len(), modified))
}

/// The payload of `archive` (of `items` payloads) a search found its
/// water in, if one kept it for this very file.
fn kept(cache: &Path, archive: &Path, items: usize) -> Option<usize> {
    let bytes = std::fs::read(crate::cachekey::archive_file(cache, archive, "water")).ok()?;
    let word = |n: usize| Some(u64::from_le_bytes(bytes.get(8 + 8 * n..16 + 8 * n)?.try_into().ok()?));
    let (size, modified) = stamp(archive)?;
    (bytes.get(..8) == Some(&MAGIC[..]) && word(0)? == size && word(1)? == modified && word(2)? == items as u64).then_some(word(3)? as usize)
}

/// Keeps which payload of `archive` holds its water (nothing kept if the
/// cache cannot be written: the next search reads the payloads again).
fn keep(cache: &Path, archive: &Path, items: usize, at: usize) {
    let Some((size, modified)) = stamp(archive) else { return };
    let mut out = MAGIC.to_vec();
    for word in [size, modified, items as u64, at as u64] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    let _ = std::fs::create_dir_all(cache).and_then(|()| std::fs::write(crate::cachekey::archive_file(cache, archive, "water"), out));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pso::synthetic;

    fn quad(min: [i16; 2], max: [i16; 2], z: f32, invisible: bool) -> Vec<u8> {
        let mut r = vec![0u8; 44];
        for (k, v) in [min[0], min[1], max[0], max[1]].iter().enumerate() {
            r[2 * k..2 * k + 2].copy_from_slice(&v.to_le_bytes());
        }
        r[8..12].copy_from_slice(&[10, 20, 30, 40]);
        r[24..28].copy_from_slice(&z.to_le_bytes());
        r[28] = 2;
        r[40] = u8::from(invisible);
        r
    }

    #[test]
    fn water_quads_are_read_with_their_heights() {
        let members: &[(&str, u32, u8)] = &[("minX", 0, kind::I16), ("minY", 2, kind::I16), ("maxX", 4, kind::I16), ("maxY", 6, kind::I16), ("a1", 8, kind::U8), ("a2", 9, kind::U8), ("a3", 10, kind::U8), ("a4", 11, kind::U8), ("z", 24, kind::F32), ("Type", 28, kind::U8), ("IsInvisible", 40, BOOL)];
        let quads = [quad([-100, 0], [100, 50], 0.0, false), quad([0, 0], [20, 20], 28.5, false), quad([0, 0], [10, 10], 40.0, true)].concat();
        let bytes = synthetic(&[("WaterQuad", 44, members), ("WaterData", 16, &[])], &[("WaterQuad", quads), ("WaterData", vec![0; 16])]);
        let found = quads_in(&bytes).unwrap();
        assert_eq!(found.len(), 3);
        assert_eq!((found[1].min, found[1].max, found[1].height, found[1].kind, found[1].alpha), ([0.0, 0.0], [20.0, 20.0], 28.5, 2, [10, 20, 30, 40]));
        let water = Water { quads: found, source: None };
        assert_eq!(water.height_at([5.0, 5.0]), Some(28.5), "the invisible quad does not count");
        assert_eq!(water.height_at([-50.0, 10.0]), Some(0.0));
        assert_eq!(water.height_at([500.0, 10.0]), None);
        assert_eq!(water.near([300.0, 0.0], 150.0).count(), 0);
        assert_eq!(water.near([150.0, 0.0], 60.0).count(), 1);
        assert!(quads_in(&synthetic(&[], &[])).is_none());
    }

    #[test]
    fn the_payload_holding_the_water_is_found_and_kept() {
        let members: &[(&str, u32, u8)] = &[("minX", 0, kind::I16), ("minY", 2, kind::I16), ("maxX", 4, kind::I16), ("maxY", 6, kind::I16), ("z", 24, kind::F32)];
        let water = synthetic(&[("WaterQuad", 44, members)], &[("WaterQuad", quad([0, 0], [10, 10], 1.5, false))]);
        let other = synthetic(&[("Thing", 4, &[])], &[("Thing", vec![0; 4])]);
        let mut bytes = other.clone();
        let item = |offset: usize, data: &[u8]| crate::scan::Item {
            offset: offset as u64,
            size: data.len() as u64,
            unpacked: data.len() as u64,
            count: 0,
            kind: crate::scan::Kind::Tagged,
            packed: false,
            head: data[..8].try_into().unwrap(),
        };
        let items = vec![item(0, &other), item(bytes.len(), &water)];
        bytes.extend_from_slice(&water);
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.rpf");
        std::fs::write(&archive, &bytes).unwrap();
        let cache = dir.path().join("cache");
        let found = find(&cache, [(archive.as_path(), bytes.as_slice(), items.as_slice())]);
        assert_eq!((found.quads.len(), found.source.clone().map(|s| s.1)), (1, Some(1)));
        assert_eq!(kept(&cache, &archive, items.len()), Some(1));
        // The kept note is used, and a note of another list is not.
        assert_eq!(find(&cache, [(archive.as_path(), bytes.as_slice(), items.as_slice())]), found);
        assert_eq!(kept(&cache, &archive, 3), None);
    }

}

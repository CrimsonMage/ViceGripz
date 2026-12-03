//! A model's geometry as the title's own mesh programs read it: each
//! geometry's vertex block and meshlet group, the image's bytes as they
//! are, for a renderer that runs the title's programs.

use std::path::{Path, PathBuf};

use super::{own_textures, scope_held};
use crate::world::{Archive, ModelEntry};
use crate::{Error, image, model};
use crate::model::Material;

/// One geometry of a model as the title's mesh programs read it: its
/// vertex block and its meshlet group, the bytes as the image stores
/// them (`mesh.rs` says what they hold).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RawPart {
    pub vertex_block: Vec<u8>,
    pub meshlet_group: Vec<u8>,
    pub material: usize,
    /// Its meshlets and triangles, as the group's head counts them.
    pub meshlets: u32,
    pub triangles: u32,
}

/// A model's finest level as raw geometry ([`RawPart`]), with what
/// [`Loaded`] says of its materials and textures.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RawModel {
    pub parts: Vec<RawPart>,
    pub materials: Vec<Material>,
    /// Geometries whose buffers are not in the image or whose group does
    /// not read.
    pub unread: usize,
    pub archive: Option<PathBuf>,
    pub in_image: Vec<crate::dictionary::InImage>,
    /// The name it states in its image, if any (shown, never kept).
    pub name: Option<String>,
}

impl RawModel {
    /// The archive it was read from, as the texture lookup takes it.
    pub fn own(&self) -> Option<&Path> {
        self.archive.as_deref()
    }
}

/// The drawable at `at` as raw geometry, as the world's main view draws
/// it: its finest level without the parts kept for other passes (as
/// [`drawable_in_view`]).
pub fn drawable_raw(image: &image::Image, at: usize) -> Option<RawModel> {
    let drawable = model::drawable(&image.system, at)?;
    let level = drawable.finest_level().unwrap_or(0);
    let name = model::drawable_name(&image.system, at);
    let mut in_image = own_textures(image, &drawable);
    let mut materials = drawable.materials.clone();
    if let Some(model) = name.as_deref().map(crate::schema::hash) {
        scope_held(&mut in_image, &mut materials, model);
    }
    let mut out = RawModel { materials, in_image, name, ..RawModel::default() };
    let geometries = drawable.levels.get(level).map_or(&[][..], Vec::as_slice);
    for geometry in geometries.iter().filter(|g| drawable.in_main_view(level, g.part)) {
        match raw_part(image, geometry) {
            Some(part) => out.parts.push(part),
            None => out.unread += 1,
        }
    }
    Some(out)
}

/// The raw buffers of `geometry`, where its group's head reads.
fn raw_part(image: &image::Image, geometry: &model::Geometry) -> Option<RawPart> {
    let bytes = |w: model::Words| image.graphics.get(w.offset..w.offset.checked_add(w.count.checked_mul(4)?)?);
    let vertex_block = bytes(geometry.vertices)?.to_vec();
    let meshlet_group = bytes(geometry.triangles)?.to_vec();
    let word = |n: usize| meshlet_group.get(4 * n..4 * n + 4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
    let head = word(0)?;
    (head >> 31 == 1).then_some(())?;
    let triangles = word(1)?;
    Some(RawPart { meshlets: head & 0x1_ffff, triangles, material: geometry.material, vertex_block, meshlet_group })
}

/// The model `entry` names as raw geometry ([`drawable_raw`]).
pub fn load_raw(archives: &[Archive], entry: &ModelEntry) -> Result<RawModel, Error> {
    let archive = archives
        .get(usize::from(entry.archive))
        .ok_or_else(|| Error::Unsupported("a model of an archive that is not open".into()))?;
    let image = image::load(archive.file.bytes(), &archive.items, entry.item as usize)?;
    let raw = drawable_raw(&image, entry.at as usize).ok_or_else(|| Error::Unsupported("no drawable where the index says".into()))?;
    Ok(RawModel { archive: Some(archive.path.clone()), ..raw })
}

/// The model `entry` names both ways from one read of its image: as
/// [`super::load`] gives it, and as raw geometry whose parts stand one
/// for one with its parts (a part whose raw buffers do not read is an
/// empty [`RawPart`], no meshlets), so that a renderer can draw some
/// parts one way and the rest the other.
pub fn load_with_raw(archives: &[Archive], entry: &ModelEntry) -> Result<(super::Loaded, RawModel), Error> {
    let archive = archives
        .get(usize::from(entry.archive))
        .ok_or_else(|| Error::Unsupported("a model of an archive that is not open".into()))?;
    let image = image::load(archive.file.bytes(), &archive.items, entry.item as usize)?;
    let (loaded, raw) = drawable_both(&image, entry.at as usize).ok_or_else(|| Error::Unsupported("no drawable where the index says".into()))?;
    Ok((super::Loaded { archive: Some(archive.path.clone()), ..loaded }, RawModel { archive: Some(archive.path.clone()), ..raw }))
}

/// The drawable at `at` both ways ([`load_with_raw`]).
pub fn drawable_both(image: &image::Image, at: usize) -> Option<(super::Loaded, RawModel)> {
    let drawable = model::drawable(&image.system, at)?;
    let level = drawable.finest_level().unwrap_or(0);
    // What `drawable_in_view` gives, its parts added here with the raw
    // ones beside them.
    let mut loaded = super::loaded_parts(image, &drawable, level, |_| false);
    let mut raw = RawModel { materials: loaded.materials.clone(), in_image: loaded.in_image.clone(), name: loaded.name.clone(), ..RawModel::default() };
    let geometries = drawable.levels.get(level).map_or(&[][..], Vec::as_slice);
    for geometry in geometries.iter().filter(|g| drawable.in_main_view(level, g.part)) {
        let Some(mesh) = model::mesh(image, geometry) else {
            loaded.unread += 1;
            continue;
        };
        loaded.parts.push(super::Part { mesh, material: geometry.material });
        raw.parts.push(raw_part(image, geometry).unwrap_or_else(|| {
            raw.unread += 1;
            RawPart { material: geometry.material, ..RawPart::default() }
        }));
    }
    Some((loaded, raw))

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_geometry_is_the_images_own_bytes() {
        use crate::mesh::tests::{block_with, group_bytes};
        let mut b = crate::model::synthetic::Builder::default();
        let root = b.reserve(0xb0);
        let material = b.material(0x2222, &[(0xAAAA, 0x55, None)]);
        let block = block_with(&[[0, 0, 0], [8, 0, 0], [0, 8, 0]], 2, &[[0.0, 0.0, 1.0]; 3], &[[0.0, 0.0]; 3]);
        let group = group_bytes(&[(&[0, 1, 2], &[[0, 1, 2]])]);
        b.drawable(root, "raw.#dr", &[material], &[&[(block.clone(), group.clone(), 0u16)]]);
        let image = b.finish();
        let raw = drawable_raw(&image, root).unwrap();
        assert_eq!(raw.unread, 0);
        assert_eq!(raw.parts.len(), 1);
        let part = &raw.parts[0];
        assert!(part.vertex_block.starts_with(&block));
        assert!(part.meshlet_group.starts_with(&group));
        assert_eq!((part.meshlets, part.triangles, part.material), (1, 1, 0));
        assert_eq!(raw.materials[0].places, [0]);
        // Both ways at once: the parts stand one for one.
        let (loaded, both) = drawable_both(&image, root).unwrap();
        assert_eq!(loaded.parts.len(), both.parts.len());
        assert_eq!(both.parts[0], raw.parts[0]);
        assert_eq!(loaded.parts[0].material, both.parts[0].material);
    }
}

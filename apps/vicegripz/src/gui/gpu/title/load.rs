//! The World view's title path, on a loading thread: the shader lab's
//! snapshot and the dump's shader file opened once (`Source`), and each
//! model the region loads made ready to draw by the title's programs
//! (`TitleModel`): every part's raw geometry beside its WGSL part, its
//! material's constants and textures by table place, and its G-buffer
//! pair or the fallback that says why it has none.

use std::path::Path;
use std::sync::Mutex;

use vg_content::model::CUTOUT_BUCKET;
use vg_content::pixels::Image;
use vg_content::scene::RawModel;
use vg_content::textures::Library;

use super::catalogue::Catalogue;
use super::fallback::Fallback;
use super::index;
use super::pipeline::PairKey;
use super::resources;

/// The snapshot and the shader file, shared by the loading threads.
pub struct Source {
    catalogue: Mutex<Catalogue>,
    /// The snapshot's folder name, for the fallback log.
    pub snapshot_name: String,
}

/// One part as the title path takes it: its geometry, its material and
/// its pair, or why the title's programs do not draw it.
pub struct TitlePart {
    /// Its material's shader, by name.
    pub shader: String,
    pub vertex_block: Vec<u8>,
    pub meshlet_group: Vec<u8>,
    pub meshlets: u32,
    pub triangles: u32,
    pub material: usize,
    pub outcome: Result<PairKey, Box<Fallback>>,
}

/// One material: its constants buffer's bytes, the texture at each table
/// place (its id and whether it is stored as sRGB), and the picture of
/// its tint palette (place 2), whose texels the mesh program reads by
/// number (a one-dimensional view).
pub struct TitleMaterial {
    pub constants: Vec<u8>,
    pub textures: Vec<Option<(u64, bool)>>,
    pub palette: Option<Image>,
}

/// A model made ready for the title path.
pub struct TitleModel {
    pub name: Option<String>,
    pub parts: Vec<TitlePart>,
    pub materials: Vec<TitleMaterial>,
    /// The lab's records of the programs of its pairs.
    pub records: Vec<((u64, u32), index::Program)>,
}

/// The table place of a material's tint palette.
const PALETTE_PLACE: usize = 2;
/// A tint palette's texels are read one by one; palettes are a row of a
/// few thousand texels, decoded whole (a texture of more texels at its
/// place is not a palette, and has no row).
const PALETTE_SIDE: u32 = 16_384;

impl Source {
    /// Opens the snapshot `pack` and the dump's shader file.
    pub fn open(dump: &Path, pack: &Path) -> Result<Source, String> {
        let catalogue = Catalogue::open(dump, pack)?;
        let snapshot_name = catalogue.snapshot_name.clone();
        Ok(Source { catalogue: Mutex::new(catalogue), snapshot_name })
    }

    /// Runs `f` with the catalogue (the pack's programs for the
    /// pipelines).
    pub fn with<T>(&self, f: impl FnOnce(&mut Catalogue) -> T) -> Option<T> {
        self.catalogue.lock().ok().map(|mut c| f(&mut c))
    }

    /// `raw`, whose parts stand one for one with the WGSL model's, made
    /// ready: pairs found, records read, textures named, palettes decoded.
    pub fn prepare(&self, raw: RawModel, library: Option<&Library>) -> TitleModel {
        let Ok(mut catalogue) = self.catalogue.lock() else {
            return TitleModel { name: raw.name, parts: Vec::new(), materials: Vec::new(), records: Vec::new() };
        };
        let mut pairs = std::collections::HashSet::new();
        let parts = raw
            .parts
            .into_iter()
            .map(|part| {
                let shader = raw.materials.get(part.material).map(|m| catalogue.shader_name(m.shader)).unwrap_or_default();
                let outcome = match raw.materials.get(part.material) {
                    _ if part.meshlets == 0 => Err(Box::new(Fallback { shader: shader.clone(), reason: super::fallback::Reason::PairingFailed, programs: Vec::new(), detail: Box::new(super::fallback::Detail { error: Some("the part's raw buffers do not read".into()), ..Default::default() }) })),
                    Some(material) => catalogue.pair(material.shader, material.bucket == CUTOUT_BUCKET).map_err(Box::new),
                    None => Err(Box::new(Fallback { shader: shader.clone(), reason: super::fallback::Reason::NoShader, programs: Vec::new(), detail: Box::default() })),
                };
                if let Ok(pair) = outcome {
                    pairs.insert(pair);
                }
                TitlePart { shader, vertex_block: part.vertex_block, meshlet_group: part.meshlet_group, meshlets: part.meshlets, triangles: part.triangles, material: part.material, outcome }
            })
            .collect();
        if let Err(e) = catalogue.read_records(&pairs) {
            eprintln!("title: records not read: {e}");
        }
        let records = pairs.iter().flat_map(|p| [p.mesh, p.pixel]).filter_map(|k| catalogue.records.get(&k).map(|r| (k, r.clone()))).collect();
        drop(catalogue);
        if let Some(library) = library {
            library.adopt(&raw.in_image);
        }
        let materials = raw.materials.iter().map(|m| material(m, raw.archive.as_deref(), library)).collect();
        TitleModel { name: raw.name, parts, materials, records }
    }
}

/// A material's constants, its textures by table place and its palette.
fn material(material: &vg_content::model::Material, own: Option<&Path>, library: Option<&Library>) -> TitleMaterial {
    let mut textures = vec![None; resources::HEAP];
    let mut palette = None;
    for (reference, &place) in material.textures.iter().zip(&material.places) {
        let Some(library) = library else { break };
        let Some(id) = library.key(reference, own) else { continue };
        let info = library.info(id);
        let srgb = info.as_ref().is_some_and(|i| vg_content::textures::is_srgb(i.format));
        if let Some(slot) = textures.get_mut(usize::from(place)) {
            *slot = Some((id, srgb));
        }
        // Only a palette's few texels: place 2 of other shaders may be a
        // picture of millions.
        let texels = info.as_ref().map_or(u64::MAX, |i| u64::from(i.width) * u64::from(i.height));
        if usize::from(place) == PALETTE_PLACE && texels <= u64::from(PALETTE_SIDE) {
            palette = library.decode(id, PALETTE_SIDE).ok();
        }
    }
    TitleMaterial { constants: resources::material_constants(material), textures, palette }
}

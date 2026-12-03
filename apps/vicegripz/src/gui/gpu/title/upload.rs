//! A region's chosen parts on the GPU: each part's raw geometry, each
//! material's constants and textures (by table place), and a draw per
//! part and placement.

use std::collections::HashMap;

use eframe::egui_wgpu::wgpu;
use vg_content::raster::Camera;
use vg_content::scene::RawModel;
use vg_content::textures::Library;

use super::draw::{self, Draw, Material, Part, Scene};
use super::pipeline::PairKey;
use super::resources::{self, Uploaded};

/// Textures of at most this many texels are uploaded whole (`load.rs`'s
/// palette rule).
const WHOLE_TEXELS: u32 = 16_384;

/// Uploads what a scene draws, each material and texture once.
pub struct Uploader<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    library: &'a Library,
    texture_side: u32,
    widest_row: u32,
    textures: HashMap<u64, Uploaded>,
    materials: Vec<Material>,
    /// (model, its material's number) to the material uploaded.
    material_of: HashMap<(usize, usize), usize>,
    /// What became of the materials' textures, for the report.
    pub textures_seen: TextureReport,
    /// Each uploaded material's textures by place, a line for the parts
    /// list: (model, its material's number) to `place=key(state)` words.
    pub described: HashMap<(usize, usize), String>,
}

/// What became of the materials' textures: by table place, how many were
/// uploaded, found nowhere (no key) or found but not decoded, and the
/// mean colour of the uploaded ones (to tell real pictures from blanks).
#[derive(Default)]
pub struct TextureReport {
    /// place -> (uploaded, not found, not decoded, sum of mean colours)
    pub by_place: std::collections::BTreeMap<u8, (u32, u32, u32, [f64; 3])>,
    /// Some ids found nowhere, for the report.
    pub missing: Vec<u64>,
}

impl TextureReport {
    pub fn print(&self) {
        println!("textures by table place (uploaded / not found / not decoded; mean colour of the uploaded):");
        for (place, (up, missing, broken, sum)) in &self.by_place {
            let n = f64::from((*up).max(1));
            println!("  place {place}: {up} / {missing} / {broken}; mean rgb {:.0} {:.0} {:.0}", sum[0] / n, sum[1] / n, sum[2] / n);
        }
        if !self.missing.is_empty() {
            println!("  some ids found nowhere: {}", self.missing.iter().take(12).map(|id| format!("{id:016x}")).collect::<Vec<_>>().join(" "));
        }
    }
}

/// The mean colour of an RGBA8 picture.
fn mean_colour(image: &vg_content::pixels::Image) -> [f64; 3] {
    let n = (image.rgba.len() / 4).max(1) as f64;
    let mut sum = [0f64; 3];
    for texel in image.rgba.chunks(4) {
        for c in 0..3 {
            sum[c] += f64::from(texel[c]);
        }
    }
    sum.map(|v| v / n)
}

impl<'a> Uploader<'a> {
    pub fn new(device: &'a wgpu::Device, queue: &'a wgpu::Queue, library: &'a Library, texture_side: u32) -> Uploader<'a> {
        Uploader { device, queue, library, texture_side, widest_row: device.limits().max_texture_dimension_1d, textures: HashMap::new(), materials: Vec::new(), material_of: HashMap::new(), textures_seen: TextureReport::default(), described: HashMap::new() }
    }

    /// Uploads texture `key` unless it is up already; its mean colour
    /// when it is up, `None` when it does not decode.
    fn texture(&mut self, key: u64) -> Option<[f64; 3]> {
        if let Some(up) = self.textures.get(&key) {
            return Some(up.mean);
        }
        // A texture of few texels (a tint palette: a row the mesh program
        // reads texel by texel, its shape told by its width) is decoded
        // whole, whatever the side asked.
        let info = self.library.info(key);
        let small = info.as_ref().is_some_and(|i| u64::from(i.width) * u64::from(i.height) <= u64::from(WHOLE_TEXELS));
        let image = self.library.decode(key, if small { WHOLE_TEXELS } else { self.texture_side }).ok()?;
        let srgb = info.is_some_and(|i| vg_content::textures::is_srgb(i.format));
        let mean = mean_colour(&image);
        let mut uploaded = resources::upload(self.device, self.queue, &image, srgb, self.widest_row);
        uploaded.mean = mean;
        self.textures.insert(key, uploaded);
        Some(mean)
    }

    /// The number of material `number` of `model` (the `index`th model),
    /// uploading it the first time.
    fn material(&mut self, index: usize, model: &RawModel, number: usize) -> usize {
        if let Some(&uploaded) = self.material_of.get(&(index, number)) {
            return uploaded;
        }
        let material = &model.materials[number];
        let mut by_place: Vec<Option<u64>> = vec![None; resources::HEAP];
        let mut words = Vec::new();
        for (reference, &place) in material.textures.iter().zip(&material.places) {
            let found = self.library.key(reference, model.own());
            let mean = found.and_then(|k| self.texture(k));
            words.push(match (found, mean) {
                (Some(k), Some(m)) => format!("{place}={k:016x}(rgb {:.0} {:.0} {:.0})", m[0], m[1], m[2]),
                (Some(k), None) => format!("{place}={k:016x}(not decoded)"),
                (None, _) => format!("{place}=id {:016x}(not found)", reference.id),
            });
            let seen = self.textures_seen.by_place.entry(place).or_default();
            match (found, mean) {
                (Some(_), Some(m)) => {
                    seen.0 += 1;
                    (0..3).for_each(|c| seen.3[c] += m[c]);
                }
                (None, _) => {
                    seen.1 += 1;
                    self.textures_seen.missing.push(reference.id);
                }
                (Some(_), None) => seen.2 += 1,
            }
            if let Some(slot) = by_place.get_mut(usize::from(place)) {
                *slot = found.filter(|_| mean.is_some());
            }
        }
        self.described.insert((index, number), words.join(" "));
        let record = resources::buffer(self.device, "title material record", &resources::material_record(&by_place));
        self.materials.push(Material { constants: resources::buffer(self.device, "title material", &resources::material_constants(material)), record, textures: by_place });
        self.material_of.insert((index, number), self.materials.len() - 1);
        self.materials.len() - 1
    }

    /// The scene of the `chosen` parts (model, part, pair) of `models`
    /// at the `placed` placements (model, matrix, palette row), seen by
    /// `camera` at `aspect`.
    pub fn scene(&mut self, models: &[Option<RawModel>], chosen: &[(usize, usize, PairKey)], placed: &[(usize, [[f32; 4]; 3], u8)], camera: &Camera, aspect: f32) -> Scene {
        let mut parts = Vec::new();
        let mut parts_of: HashMap<usize, Vec<usize>> = HashMap::new();
        for &(index, number, pair) in chosen {
            let Some(model) = &models[index] else { continue };
            self.library.adopt(&model.in_image);
            let raw = &model.parts[number];
            let material = self.material(index, model, raw.material);
            parts.push(Part {
                pair,
                origin: (index, number),
                vertex_block: resources::buffer(self.device, "title vertex block", &raw.vertex_block),
                meshlet_group: resources::buffer(self.device, "title meshlet group", &raw.meshlet_group),
                meshlets: raw.meshlets,
                triangles: raw.triangles,
                material,
            });
            parts_of.entry(index).or_default().push(parts.len() - 1);
        }
        let mut placements = Vec::new();
        let mut draws = Vec::new();
        for (model, matrix, tint_row) in placed {
            let Some(list) = parts_of.get(model) else { continue };
            let slot = placements.len() as u32;
            placements.push((*matrix, *tint_row));
            draws.extend(list.iter().map(|&part| Draw { part, slot }));
        }
        draws.sort_by_key(|d| (parts[d.part].pair.mesh, parts[d.part].pair.pixel, parts[d.part].material, d.part));
        let (camera_buffer, transforms) = draw::frame_buffers(self.device, camera, aspect, &placements);
        Scene { parts, materials: std::mem::take(&mut self.materials), textures: std::mem::take(&mut self.textures), draws, placements, transforms, camera: camera_buffer }
    }
}

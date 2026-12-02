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
}

impl<'a> Uploader<'a> {
    pub fn new(device: &'a wgpu::Device, queue: &'a wgpu::Queue, library: &'a Library, texture_side: u32) -> Uploader<'a> {
        Uploader { device, queue, library, texture_side, widest_row: device.limits().max_texture_dimension_1d, textures: HashMap::new(), materials: Vec::new(), material_of: HashMap::new() }
    }

    /// Uploads texture `key` unless it is up already; whether it is up.
    fn texture(&mut self, key: u64) -> bool {
        if self.textures.contains_key(&key) {
            return true;
        }
        let Ok(image) = self.library.decode(key, self.texture_side) else { return false };
        let srgb = self.library.info(key).is_some_and(|i| vg_content::textures::is_srgb(i.format));
        self.textures.insert(key, resources::upload(self.device, self.queue, &image, srgb, self.widest_row));
        true
    }

    /// The number of material `number` of `model` (the `index`th model),
    /// uploading it the first time.
    fn material(&mut self, index: usize, model: &RawModel, number: usize) -> usize {
        if let Some(&uploaded) = self.material_of.get(&(index, number)) {
            return uploaded;
        }
        let material = &model.materials[number];
        let mut by_place: Vec<Option<u64>> = vec![None; resources::HEAP];
        for (reference, &place) in material.textures.iter().zip(&material.places) {
            let key = self.library.key(reference, model.own()).filter(|&k| self.texture(k));
            if let Some(slot) = by_place.get_mut(usize::from(place)) {
                *slot = key;
            }
        }
        self.materials.push(Material { constants: resources::buffer(self.device, "title material", &resources::material_constants(material)), textures: by_place });
        self.material_of.insert((index, number), self.materials.len() - 1);
        self.materials.len() - 1
    }

    /// The scene of the `chosen` parts (model, part, pair) of `models`
    /// at the `placed` placements (model, matrix), seen by `camera` at
    /// `aspect`.
    pub fn scene(&mut self, models: &[Option<RawModel>], chosen: &[(usize, usize, PairKey)], placed: &[(usize, [[f32; 4]; 3])], camera: &Camera, aspect: f32) -> Scene {
        let mut parts = Vec::new();
        let mut parts_of: HashMap<usize, Vec<usize>> = HashMap::new();
        for &(index, number, pair) in chosen {
            let Some(model) = &models[index] else { continue };
            self.library.adopt(&model.in_image);
            let raw = &model.parts[number];
            let material = self.material(index, model, raw.material);
            parts.push(Part {
                pair,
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
        for (model, matrix) in placed {
            let Some(list) = parts_of.get(model) else { continue };
            let slot = placements.len() as u32;
            placements.push(*matrix);
            draws.extend(list.iter().map(|&part| Draw { part, slot }));
        }
        draws.sort_by_key(|d| (parts[d.part].pair.mesh, parts[d.part].pair.pixel, parts[d.part].material, d.part));
        let (camera_buffer, transforms) = draw::frame_buffers(self.device, camera, aspect, &placements);
        Scene { parts, materials: std::mem::take(&mut self.materials), textures: std::mem::take(&mut self.textures), draws, transforms, camera: camera_buffer }
    }
}

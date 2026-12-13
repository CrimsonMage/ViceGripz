//! Cube maps on the GPU (an interior's room, `vg_content::cube`): taken
//! whole as pixels (`view_textures::CUBE_SIDE` a side at most, every mip
//! below it), uploaded under the same per-frame budget as flat textures
//! and counted in the textures' bytes, and named by a material's record
//! among the texture table's cube maps (`materials.rs`), a one-texel cube
//! where a part has none. They are kept with the flat textures by id but never bound in a
//! flat slot.

use eframe::egui_wgpu::wgpu;
use vg_content::cube::Cube;

use super::upload::{self, PlainCube};
use super::{Gpu, GpuTexture};

impl Gpu {
    /// Gives cube `id` to be uploaded at a coming frame.
    pub fn add_cube(&mut self, id: u64, cube: Cube) {
        self.waiting_cubes.push((id, cube));
    }

    /// Uploads waiting cubes while `budget` (bytes) and the frame's
    /// upload time since `started` last, as the flat textures' uploads do.
    pub(super) fn upload_cubes(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, budget: &mut isize, started: std::time::Instant) {
        while *budget > 0 && started.elapsed() < super::UPLOAD_TIME && !self.waiting_cubes.is_empty() {
            let (id, cube) = self.waiting_cubes.remove(0);
            let plain = PlainCube { size: cube.size, levels: cube.levels.iter().map(|faces| std::array::from_fn(|k| &faces[k].rgba[..])).collect() };
            *budget -= plain.bytes() as isize;
            let Some(uploaded) = upload::create_cube(device, queue, &plain) else {
                continue;
            };
            let bytes = uploaded.bytes as usize;
            crate::gui::frames::uploaded(bytes);
            self.texture_bytes += bytes;
            if let Some(old) = self.textures.insert(id, GpuTexture { view: uploaded.view, srgb: uploaded.srgb, bytes, stream: None, cube: true }) {
                self.texture_bytes -= old.bytes;
                self.materials.clear();
            }
        }
    }
}

/// The cube textures a part binds, by the ids of those on the GPU that
/// are cubes: 0 where it names none, or one not there (or not a cube),
/// which binds the one-texel cube.
pub fn bound_cubes(cubes: [Option<u64>; 2], is_cube: impl Fn(u64) -> bool) -> [u64; 2] {
    cubes.map(|id| id.filter(|&id| is_cube(id)).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_flat_cube_binds_the_fallback() {
        let on_gpu = |id: u64| id == 7;
        assert_eq!(bound_cubes([Some(7), None], on_gpu), [7, 0]);
        // Named but not on the GPU, or on it as a flat texture.
        assert_eq!(bound_cubes([Some(8), Some(9)], on_gpu), [0, 0]);
    }
}

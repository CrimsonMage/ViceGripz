//! The hair lighting's four tables on the GPU, as the title keeps them in
//! the dump (`vg_content::hair_lighting`): the longitudinal and azimuthal
//! lobes, the fibre's surface (Fresnel terms and path) and the
//! scattering's colour, uploaded as stored (half floats) and read by
//! `families/hair.wgsl` as the title's hair lighting reads them. Where
//! the dump has no such tables the stand-ins are one texel each: lobes
//! spread evenly, the fibre's Fresnel term at normal incidence and its
//! diameter as the path, no colour from the scattering.

use eframe::egui_wgpu::wgpu;
use wgpu::util::DeviceExt as _;

use vg_content::hair_lighting::{HairTables as Found, Table};

/// The four tables' views (frame bindings 12 to 15).
pub struct HairTables {
    pub longitudinal: wgpu::TextureView,
    pub azimuthal: wgpu::TextureView,
    pub surface: wgpu::TextureView,
    pub scattering: wgpu::TextureView,
}

impl HairTables {
    /// The dump's tables, or the stand-ins where `found` is `None`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, found: Option<&Found>) -> HairTables {
        let found = found.cloned().unwrap_or_else(stand_ins);
        HairTables {
            longitudinal: upload(device, queue, "hair longitudinal", &found.longitudinal, wgpu::TextureDimension::D3),
            azimuthal: upload(device, queue, "hair azimuthal", &found.azimuthal, wgpu::TextureDimension::D3),
            surface: upload(device, queue, "hair surface", &found.surface, wgpu::TextureDimension::D2),
            scattering: upload(device, queue, "hair scattering", &found.scattering, wgpu::TextureDimension::D3),
        }
    }
}

fn upload(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, table: &Table, dimension: wgpu::TextureDimension) -> wgpu::TextureView {
    let format = if table.format == 54 { wgpu::TextureFormat::R16Float } else { wgpu::TextureFormat::Rgba16Float };
    device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: table.size[0], height: table.size[1], depth_or_array_layers: table.size[2] },
                mip_level_count: 1,
                sample_count: 1,
                dimension,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &table.texels,
        )
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// A table of one texel of `values` (half floats).
fn one_texel(values: &[f32], format: u32) -> Table {
    Table { size: [1, 1, 1], format, texels: values.iter().flat_map(|&v| super::half_bits(v).to_le_bytes()).collect() }
}

/// The stand-ins: longitudinal lobes of 1/2 (even over the sine of the
/// eye's angle), azimuthal of 1/2π (even about the strand), the Fresnel
/// term of index 1.55 at normal incidence and a path of the fibre's
/// diameter (2), the scattering's colour 1.
fn stand_ins() -> Found {
    let even = 0.5 / std::f32::consts::PI;
    Found {
        longitudinal: one_texel(&[0.5; 4], 10),
        azimuthal: one_texel(&[even; 4], 10),
        surface: one_texel(&[0.0465, 0.0465, 0.0465, 2.0], 10),
        scattering: one_texel(&[1.0], 54),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stand_ins_are_one_texel_of_their_format() {
        let found = stand_ins();
        for table in [&found.longitudinal, &found.azimuthal, &found.surface] {
            assert_eq!((table.size, table.texels.len()), ([1, 1, 1], 8));
        }
        assert_eq!(found.scattering.texels, super::super::half_bits(1.0).to_le_bytes());
    }
}

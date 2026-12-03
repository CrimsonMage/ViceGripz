//! The GPU resources the emulated bindings are made of: what every draw
//! shares (zeros, the root constants, the word table, the identity
//! coordinate transforms, blank textures, samplers) and what a material
//! brings (its constants and its textures by table place).

use std::collections::HashMap;

use eframe::egui_wgpu::wgpu;
use vg_content::model::Material;
use wgpu::util::DeviceExt as _;

use super::bindings::Shape;
use super::emulate::{self, ZERO_BYTES};

/// Elements of a descriptor heap (the lab's `binding_array<…, 256>`).
pub const HEAP: usize = 256;
/// Bytes of a material's constants at least (the size of the 288-byte
/// constant buffer 6StarWarrant saw bound at `b4` space 2).
pub const MATERIAL_BYTES: usize = 288;
/// Root constants a program may read (`user_data[i]`).
const USER_DATA_WORDS: usize = 64;
/// An instance-list word for record 0 at full cross-fade and distance
/// fade (`record | crossfade << 16 | distance fade << 24`).
const FULL_FADE: u32 = 0xffff_0000;
/// Records of the coordinate transform table filled (it is indexed by a
/// batch's record and the material's selector, both small).
const UV_TRANSFORMS: usize = 64;

/// The texel a texture the material does not have, or a table texture
/// nothing is known of, reads (**untraced**: a mid grey, which is also a
/// flat normal and a middling roughness).
const BLANK: [u8; 4] = [128, 128, 128, 255];
/// The blank 1-D texture: a row of white texels as long as a tint
/// palette's (what a mesh program reads a material's tint from, by a
/// texel number). A material without a palette then tints by white
/// (**untraced**: what the title binds there is not known; a one-texel
/// blank read past its end gave black and blackened those materials).
const BLANK_ROW: u32 = 4096;

fn storage(device: &wgpu::Device, label: &str, contents: &[u8]) -> wgpu::Buffer {
    let mut bytes = contents.to_vec();
    bytes.resize(bytes.len().max(16).next_multiple_of(4), 0);
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &bytes, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST })
}

/// A storage buffer of `contents` (padded to whole words).
pub fn buffer(device: &wgpu::Device, label: &str, contents: &[u8]) -> wgpu::Buffer {
    storage(device, label, contents)
}

fn words(values: impl IntoIterator<Item = u32>) -> Vec<u8> {
    values.into_iter().flat_map(u32::to_le_bytes).collect()
}

/// The heap element a material record names for a table place without a
/// texture (a blank; element 0 is never named: a zero word ends a record).
pub const RECORD_BLANK: u32 = super::bindings::HEAP_TEXTURES - 1;

/// A material's record in the title's material pool, as its programs read
/// it at `user_data[14]`: for each table place up to its last texture's,
/// the heap index of that texture (element place + 1 of the heaps,
/// `draw::heap_views`; [`RECORD_BLANK`] where it has none), then a zero
/// word that ends the record (6StarWarrant: the list ends at its first
/// zero word).
pub fn material_record(places: &[Option<u64>]) -> Vec<u8> {
    let last = places.iter().take(RECORD_BLANK as usize - 1).rposition(Option::is_some);
    let indices = (0..last.map_or(0, |l| l + 1)).map(|place| if places[place].is_some() { place as u32 + 1 } else { RECORD_BLANK });
    words(indices.chain([0]))
}

/// Slots of the title's shader-visible resource heap: what the lab's heap
/// remap table is indexed by (contract 11; 6StarWarrant's log of the
/// title's heap creation).
pub const TITLE_HEAP_SLOTS: usize = 1_245_184;

/// The heap remap table (the lab's contract 11): a program reads heap
/// element `table[slot]` for the title heap slot it computes. This path
/// writes its material's heap indices itself, every one under
/// [`super::bindings::HEAP_TEXTURES`] and each already the element bound
/// there (`material_record`, `draw::heap_views`), so those slots map to
/// themselves and every other slot to element 0.
pub fn heap_remap() -> impl Iterator<Item = u32> {
    (0..TITLE_HEAP_SLOTS as u32).map(|slot| if slot < super::bindings::HEAP_TEXTURES { slot } else { 0 })
}

/// The compact slots of the heap arrays (the lab's `heap_elements`,
/// 65,536 in its packs): the words of the heap buffers' strides.
pub const HEAP_ELEMENTS: usize = 65_536;

/// What every draw shares.
pub struct Shared {
    pub zeros: wgpu::Buffer,
    /// The heap remap table (`heap_remap`).
    pub heap_remap: wgpu::Buffer,
    /// The heap buffers' structured strides per compact slot (contract 11
    /// from 0a0a63e): [`HEAP_ELEMENTS`] zeros, as each heap buffer element
    /// this path binds is the zero buffer, which has no structure.
    pub heap_view_info: wgpu::Buffer,
    pub user_data: wgpu::Buffer,
    pub uv_transforms: wgpu::Buffer,
    /// A batch's instance list (`emulate::Feed::InstanceList`): every word
    /// `0xFFFF0000`, record 0 at full fade, as many as the zeros.
    pub instance_list: wgpu::Buffer,
    blanks: HashMap<(wgpu::TextureViewDimension, bool), wgpu::TextureView>,
    samplers: HashMap<([u32; 4], bool), wgpu::Sampler>,
    /// Scratch storage textures by format: what a program's write-only
    /// side output is bound to (`scratch`).
    scratch: HashMap<wgpu::TextureFormat, wgpu::TextureView>,
    pub default_sampler: wgpu::Sampler,
    pub default_comparison: wgpu::Sampler,
}

impl Shared {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Shared {
        // The coordinate transforms: each record a row for u at +0 and one
        // for v at +48 (twelve bytes a row: the factors of u and v, then
        // the offset), every selector the identity.
        let mut uv = vec![0f32; UV_TRANSFORMS * 24];
        for record in uv.chunks_mut(24) {
            for selector in 0..4 {
                record[3 * selector] = 1.0;
                record[12 + 3 * selector + 1] = 1.0;
            }
        }
        let uv_bytes: Vec<u8> = uv.iter().flat_map(|f| f.to_le_bytes()).collect();
        let mut blanks = HashMap::new();
        for dimension in [wgpu::TextureViewDimension::D1, wgpu::TextureViewDimension::D2, wgpu::TextureViewDimension::D2Array, wgpu::TextureViewDimension::D3, wgpu::TextureViewDimension::Cube, wgpu::TextureViewDimension::CubeArray] {
            blanks.insert((dimension, false), blank(device, queue, dimension, false));
            if !matches!(dimension, wgpu::TextureViewDimension::D1 | wgpu::TextureViewDimension::D3) {
                blanks.insert((dimension, true), blank(device, queue, dimension, true));
            }
        }
        Shared {
            zeros: storage(device, "title zeros", &vec![0u8; ZERO_BYTES as usize]),
            heap_remap: storage(device, "title heap remap", &words(heap_remap())),
            heap_view_info: storage(device, "title heap view info", &vec![0u8; 4 * HEAP_ELEMENTS]),
            user_data: storage(device, "title root constants", &vec![0u8; 4 * USER_DATA_WORDS]),
            uv_transforms: storage(device, "title uv transforms", &uv_bytes),
            instance_list: storage(device, "title instance list", &words(vec![FULL_FADE; ZERO_BYTES as usize / 4])),
            blanks,
            samplers: HashMap::new(),
            scratch: HashMap::new(),
            default_sampler: device.create_sampler(&default_sampler(false)),
            default_comparison: device.create_sampler(&default_sampler(true)),
        }
    }

    /// The blank texture of a dimension (a depth texture where `depth`).
    pub fn blank(&self, dimension: wgpu::TextureViewDimension, depth: bool) -> &wgpu::TextureView {
        self.blanks.get(&(dimension, depth)).or_else(|| self.blanks.get(&(dimension, false))).unwrap_or(&self.blanks[&(wgpu::TextureViewDimension::D2, false)])
    }

    /// Makes what `bound` takes that is made once: its samplers and its
    /// scratch storage textures.
    pub fn prepare(&mut self, device: &wgpu::Device, bound: &[super::pipeline::Bound]) {
        for b in bound {
            match (b.feed, b.slot.shape) {
                (emulate::Feed::Sampler { words }, Shape::Sampler { comparison }) => {
                    self.sampler(device, words, comparison);
                }
                (_, Shape::StorageTexture { format: Some(format), .. }) => {
                    self.scratch.entry(format).or_insert_with(|| scratch_texture(device, format));
                }
                _ => {}
            }
        }
    }

    /// The scratch storage texture of `format` (`prepare` made it).
    pub fn scratch(&self, format: Option<wgpu::TextureFormat>) -> &wgpu::TextureView {
        format.and_then(|f| self.scratch.get(&f)).or_else(|| self.scratch.values().next()).expect("a pair with a storage texture is prepared first (`Shared::prepare`)")
    }

    /// The sampler of the console's four words.
    pub fn sampler(&mut self, device: &wgpu::Device, words: [u32; 4], comparison: bool) -> &wgpu::Sampler {
        self.samplers.entry((words, comparison)).or_insert_with(|| device.create_sampler(&emulate::sampler_descriptor(words, comparison)))
    }

    /// The sampler of the console's words, made before.
    pub fn made_sampler(&self, words: [u32; 4], comparison: bool) -> &wgpu::Sampler {
        self.samplers.get(&(words, comparison)).unwrap_or(if comparison { &self.default_comparison } else { &self.default_sampler })
    }
}

/// The sampler of every heap element (**untraced**: trilinear, wrapping,
/// anisotropy 8), and the comparison sampler (less-or-equal).
pub fn default_sampler(comparison: bool) -> wgpu::SamplerDescriptor<'static> {
    if comparison {
        return wgpu::SamplerDescriptor { label: Some("title comparison"), compare: Some(wgpu::CompareFunction::LessEqual), ..Default::default() };
    }
    wgpu::SamplerDescriptor {
        label: Some("title heap sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: 8,
        ..Default::default()
    }
}

/// A one-texel texture of `dimension` holding [`BLANK`] (a depth of 0
/// where `depth`: the far plane, the title's depth being reversed; a 1-D
/// one a row of white, [`BLANK_ROW`]).
/// A scratch storage texture (256 by 256): a side output nothing reads;
/// kept so it could be read later.
fn scratch_texture(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("title scratch storage"),
        size: wgpu::Extent3d { width: 256, height: 256, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn blank(device: &wgpu::Device, queue: &wgpu::Queue, dimension: wgpu::TextureViewDimension, depth: bool) -> wgpu::TextureView {
    let layers = match dimension {
        wgpu::TextureViewDimension::Cube | wgpu::TextureViewDimension::CubeArray => 6,
        _ => 1,
    };
    let texture_dimension = match dimension {
        wgpu::TextureViewDimension::D1 => wgpu::TextureDimension::D1,
        wgpu::TextureViewDimension::D3 => wgpu::TextureDimension::D3,
        _ => wgpu::TextureDimension::D2,
    };
    // A new texture reads zero: the depth one needs no writing.
    let format = if depth { wgpu::TextureFormat::Depth32Float } else { wgpu::TextureFormat::Rgba8Unorm };
    let row = texture_dimension == wgpu::TextureDimension::D1;
    let width = if row { BLANK_ROW } else { 1 };
    let texels: Vec<u8> = if row { vec![255; 4 * BLANK_ROW as usize] } else { BLANK.to_vec() };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("title blank"),
        size: wgpu::Extent3d { width, height: 1, depth_or_array_layers: layers },
        mip_level_count: 1,
        sample_count: 1,
        dimension: texture_dimension,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    if !depth {
        for layer in 0..layers {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d { x: 0, y: 0, z: layer }, aspect: wgpu::TextureAspect::All },
                &texels,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * width), rows_per_image: Some(1) },
                wgpu::Extent3d { width, height: 1, depth_or_array_layers: 1 },
            );
        }
    }
    texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(dimension), ..Default::default() })
}

/// A material's constants as the title's `b4` buffer holds them: each
/// value parameter at its offset (the rest zero).
pub fn material_constants(material: &Material) -> Vec<u8> {
    let end = material.values.iter().map(|v| usize::from(v.offset) + 4 * usize::from(v.count)).max().unwrap_or(0);
    let mut bytes = vec![0u8; end.max(MATERIAL_BYTES).next_multiple_of(16)];
    for value in &material.values {
        for (i, f) in value.value.iter().enumerate().take(usize::from(value.count)) {
            let at = usize::from(value.offset) + 4 * i;
            bytes[at..at + 4].copy_from_slice(&f.to_le_bytes());
        }
    }
    bytes
}

/// A texture of the title, uploaded: its view as a 2-D texture, as an
/// array of one layer, and (where it fits) its texels in a row as a 1-D
/// texture (what a mesh program's tint palette lookup reads).
pub struct Uploaded {
    pub plain: wgpu::TextureView,
    pub layered: wgpu::TextureView,
    pub row: Option<wgpu::TextureView>,
    pub bytes: u64,
    /// The picture's mean colour (for the report).
    pub mean: [f64; 3],
}

/// Uploads `image` (sRGB where `srgb`) with a full chain of mips made on
/// the CPU (a box filter), and its 1-D form where it fits `widest_row`.
pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, image: &vg_content::pixels::Image, srgb: bool, widest_row: u32) -> Uploaded {
    let format = if srgb { wgpu::TextureFormat::Rgba8UnormSrgb } else { wgpu::TextureFormat::Rgba8Unorm };
    let mips = mip_chain(image);
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("title texture"),
            size: wgpu::Extent3d { width: image.width, height: image.height, depth_or_array_layers: 1 },
            mip_level_count: mips.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &mips.concat(),
    );
    let texels = image.width * image.height;
    let row = row(device, queue, image, srgb, widest_row);
    Uploaded {
        plain: texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2), ..Default::default() }),
        layered: texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() }),
        row,
        bytes: mips.iter().map(|m| m.len() as u64).sum::<u64>() + u64::from(texels) * 4,
        mean: [0.0; 3],
    }
}

/// `image`'s texels as one row (a one-dimensional texture), where they fit
/// `widest_row`: what a mesh program reads a tint palette by.
pub fn row(device: &wgpu::Device, queue: &wgpu::Queue, image: &vg_content::pixels::Image, srgb: bool, widest_row: u32) -> Option<wgpu::TextureView> {
    let texels = image.width * image.height;
    (texels <= widest_row && texels > 0).then(|| {
        let format = if srgb { wgpu::TextureFormat::Rgba8UnormSrgb } else { wgpu::TextureFormat::Rgba8Unorm };
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("title texture row"),
                size: wgpu::Extent3d { width: texels, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D1,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &image.rgba,
        );
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    })
}

/// The mips of an RGBA8 image, the first the image itself, each half the
/// last (a box of up to four texels), down to one texel.
fn mip_chain(image: &vg_content::pixels::Image) -> Vec<Vec<u8>> {
    let mut out = vec![image.rgba.clone()];
    let (mut width, mut height) = (image.width as usize, image.height as usize);
    while width > 1 || height > 1 {
        let (w, h) = ((width / 2).max(1), (height / 2).max(1));
        let last = out.last().map(Vec::as_slice).unwrap_or_default();
        let mut next = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let mut sum = 0u32;
                    let mut n = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (sx, sy) = ((2 * x + dx).min(width - 1), (2 * y + dy).min(height - 1));
                        sum += u32::from(last[(sy * width + sx) * 4 + c]);
                        n += 1;
                    }
                    next[(y * w + x) * 4 + c] = (sum / n) as u8;
                }
            }
        }
        out.push(next);
        (width, height) = (w, h);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_materials_constants_sit_at_their_offsets() {
        let value = |offset: u16, count: u8, value: [f32; 4]| vg_content::model::Value { parameter: 1, offset, count, value };
        let material = Material { values: vec![value(8, 1, [-1.0, 0.0, 0.0, 0.0]), value(16, 3, [0.5, 0.25, 2.0, 9.0])], ..Material::default() };
        let bytes = material_constants(&material);
        assert_eq!(bytes.len(), MATERIAL_BYTES);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(0), float(8), float(16), float(20), float(24), float(28)), (0.0, -1.0, 0.5, 0.25, 2.0, 0.0));
    }

    #[test]
    fn a_material_record_names_its_places_and_ends_with_zero() {
        let words = |bytes: Vec<u8>| bytes.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect::<Vec<u32>>();
        assert_eq!(words(material_record(&[Some(9), None, Some(7), None])), [1, RECORD_BLANK, 3, 0]);
        let remap: Vec<u32> = heap_remap().collect();
        assert_eq!((remap.len(), remap[3], remap[RECORD_BLANK as usize], remap[super::super::bindings::HEAP_TEXTURES as usize]), (TITLE_HEAP_SLOTS, 3, RECORD_BLANK, 0));
        // Without textures: the end alone.
        assert_eq!(words(material_record(&[None, None])), [0]);
    }

    #[test]
    fn mips_go_down_to_one_texel() {
        let image = vg_content::pixels::Image { width: 4, height: 2, rgba: (0..32).map(|i| (i * 8) as u8).collect() };
        let mips = mip_chain(&image);
        assert_eq!(mips.iter().map(Vec::len).collect::<Vec<_>>(), [32, 8, 4]);
        // The first texel of mip 1 is the mean of texels (0,0), (1,0), (0,1), (1,1).
        assert_eq!(mips[1][0], ((32 + 128 + 160) / 4) as u8);
    }
}

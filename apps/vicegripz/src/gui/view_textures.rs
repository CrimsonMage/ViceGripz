//! Textures read for the 3D views. Where the device takes block-
//! compressed textures and a texture's format is one the GPU samples as
//! the pixel path shows it, the texture is read as plain mips
//! (`vg_content::bc`) and uploaded as it is (`gpu/upload.rs`): the GPU
//! decodes the blocks when it samples, and the title's own mips are
//! drawn. Otherwise it is read as pixels (`pixels::to_rgba`) as before,
//! its smaller mips made on the GPU.
//!
//! A view with a streamer (`streamer.rs`) reads only a texture's base
//! (its smallest mips, one part of the database) at first; its larger
//! mips are read as the GPU asks for them (`gpu/stream.rs`). A view
//! without one reads every mip up to its side at once. Several textures
//! are read side by side ([`decode_all`]).
//!
//! A cube (an interior's room, `vg_content::cube`) is read as the six
//! faces of each mip of at most [`CUBE_SIDE`] texels a side, as pixels,
//! whatever slot names it, and goes to the GPU as a cube.
//!
//! The formats sent as they are: BC1, BC2, BC3, BC7 (plain and sRGB),
//! unsigned BC5 and RGBA8. The pixel path shows BC4 as grey, signed BC4
//! and BC5 moved into 0..1 and BC6H clamped to 0..1, where the GPU gives
//! red alone, -1..1 and unclamped floats: those stay pixels, so nothing
//! drawn changes colour.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use vg_content::bc::BcMip;
use vg_content::pixels::Image;
use vg_content::textures::Library;
use vg_game::ttpf::Shape;

use super::gpu::Gpu;
use super::gpu::upload::{PlainFormat, PlainMip, PlainTexture};
use super::streamer::Streamer;
use super::world::Data;

/// Whether the device takes block-compressed textures: set once the
/// window's device is made ([`set_native`]); without a device (the
/// tests) textures are read as pixels.
static NATIVE: AtomicBool = AtomicBool::new(false);

/// Says whether the window's device takes block-compressed textures.
/// `VG_TEXTURES=rgba` reads every texture as pixels, as before plain
/// mips were uploaded (to compare).
pub fn set_native(device_takes_blocks: bool) {
    let forced_pixels = std::env::var("VG_TEXTURES").is_ok_and(|v| v == "rgba");
    NATIVE.store(device_takes_blocks && !forced_pixels, Ordering::Relaxed);
}

/// Threads one read of several textures takes at most.
pub const DECODE_THREADS: usize = 4;

/// A texture read for a view.
#[derive(Clone)]
pub enum Decoded {
    /// Pixels, its smaller mips to be made on the GPU.
    Rgba(Image),
    /// Plain mips (some of them); with `streams` the larger ones can be
    /// asked for.
    Plain { texture: PlainTexture, streams: bool },
    /// A cube's faces, mip by mip.
    Cube(vg_content::cube::Cube),
}

/// Texels a side of the largest mip of a cube read: a cube is six
/// pictures read as pixels, so it is read smaller than a flat texture (a
/// 128 cube with its mips takes half a MiB on the GPU; at 256, a region's
/// interiors, a cube or two each, took most of the world's texture budget)
/// and not streamed. A room seen through a window takes no more.
pub const CUBE_SIDE: u32 = 128;
/// The same for a cube of light (an interior's lamps, not sRGB): a soft
/// glow, read smaller still.
pub const LIGHT_CUBE_SIDE: u32 = 32;

impl Decoded {
    /// Bytes read.
    pub fn bytes(&self) -> usize {
        match self {
            Decoded::Rgba(image) => image.rgba.len(),
            Decoded::Plain { texture, .. } => texture.mips.iter().map(|m| m.bytes.len()).sum(),
            Decoded::Cube(cube) => cube.bytes(),
        }
    }

    /// Bytes it takes on the GPU (all its mips): for plain mips the
    /// chain from the largest given, as the GPU's budget may leave out
    /// what is larger.
    pub fn gpu_bytes(&self) -> usize {
        match self {
            Decoded::Rgba(image) => image.rgba.len() * 4 / 3,
            Decoded::Plain { texture, .. } => {
                let top = texture.mips.iter().map(|m| m.level).min().unwrap_or(0);
                super::gpu::upload::chain_bytes(texture.format, texture.width >> top, texture.height >> top, texture.levels - top) as usize
            }
            Decoded::Cube(cube) => cube.bytes(),
        }
    }

    /// Hands it to `gpu` as texture `id`.
    pub fn give(self, gpu: &mut Gpu, id: u64) {
        match self {
            Decoded::Rgba(image) => gpu.add_texture(id, image),
            Decoded::Plain { texture, streams } => gpu.add_plain(id, texture, streams),
            Decoded::Cube(cube) => gpu.add_cube(id, cube),
        }
    }
}

/// The upload format of a DXGI format sent as it is (this module's
/// list), its sRGB form being a view of the plain one.
pub fn plain_format(dxgi: u32) -> Option<PlainFormat> {
    match dxgi {
        71 | 72 => Some(PlainFormat::Bc1),
        74 | 75 => Some(PlainFormat::Bc2),
        77 | 78 => Some(PlainFormat::Bc3),
        83 => Some(PlainFormat::Bc5 { signed: false }),
        98 | 99 => Some(PlainFormat::Bc7),
        28 | 29 => Some(PlainFormat::Rgba8),
        _ => None,
    }
}

fn plain_mip(mip: BcMip) -> PlainMip {
    PlainMip { level: mip.level, width: mip.width, height: mip.height, row_bytes: mip.row_bytes, rows: mip.rows, bytes: mip.bytes }
}

/// How much of a texture is read now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The base alone; the larger mips are streamed.
    Base,
    /// Every mip of at most `side` texels a side.
    Side(u32),
}

/// Texture `id` (an id or a dictionary key) read for a view: as plain
/// mips where they can be uploaded as they are (as far as `reach` says),
/// else as pixels of at most `side` texels a side.
pub fn decode(library: &Library, id: u64, side: u32, reach: Reach) -> Option<Decoded> {
    if library.is_cube(id) {
        let light = library.info(id).is_some_and(|info| !vg_content::textures::is_srgb(info.format));
        let most = if light { LIGHT_CUBE_SIDE } else { CUBE_SIDE };
        return library.decode_cube(id, side.min(most)).ok().map(Decoded::Cube);
    }
    if NATIVE.load(Ordering::Relaxed)
        && let Some(plain) = decode_plain(library, id, reach)
    {
        return Some(plain);
    }
    library.decode(id, side).ok().map(Decoded::Rgba)
}

/// A tint palette's strip read whole (its mip 0; a smaller mip is no
/// palette, so it is never streamed), folded into its grid where its
/// width is not a multiple of 8 or is past the device's limit
/// (`gpu::palette_grid`); a strip of rows of 256 that fits is kept as it
/// is. One past the device's limit is noted on stderr.
fn palette_strip(id: u64, library: &Library, mip: BcMip, entries: u32, rows: u32) -> Option<PlainTexture> {
    let width = mip.width;
    let (width, height) = if width & 7 == 0 && width <= super::gpu::LARGEST_SIDE { (width, 1) } else { (entries, rows) };
    let bytes = mip.bytes.get(..(entries * rows * 4) as usize)?.to_vec();
    if mip.width > super::gpu::LARGEST_SIDE {
        let file = library.find(id).map(|(file, _)| file.path().display().to_string()).unwrap_or_default();
        eprintln!("texture {id:016x} ({file}): a tint palette {} wide folded into {rows} rows of {entries}", mip.width);
    }
    let mip = PlainMip { level: 0, width, height, row_bytes: width * 4, rows: height, bytes };
    Some(PlainTexture { format: PlainFormat::Rgba8, width, height, levels: 1, mips: vec![mip] })
}

/// The title's microdetail atlas, read once (a later call gives the same):
/// the 2D array its standard programs read the detail of (traced: a layer
/// picked by a number, its red, green and blue read), found as the
/// largest whole array whose format has a blue channel: the title binds
/// the one of 512 by 512 in 32 layers (measured in every standard-like
/// draw of its frames: the evaluator's feed 41); before, the one of 64
/// layers of 256 was taken, smoother and brighter. None where there is
/// none.
pub fn detail_atlas(library: &Library) -> Option<Arc<super::gpu::DetailAtlas>> {
    static ATLAS: std::sync::OnceLock<Option<Arc<super::gpu::DetailAtlas>>> = std::sync::OnceLock::new();
    ATLAS.get_or_init(|| read_atlas(library).map(Arc::new)).clone()
}

fn read_atlas(library: &Library) -> Option<super::gpu::DetailAtlas> {
    let two_channels = |format: u32| matches!(vg_content::pixels::format_name(format).get(..3), Some("BC4" | "BC5"));
    let (file, entry) = library
        .files()
        .iter()
        .flat_map(|file| file.entries().iter().map(move |e| (file, e)))
        .filter(|(file, e)| e.shape == Shape::Array && e.depth >= 16 && !two_channels(e.format) && file.plan(e).is_ok_and(|p| p.complete))
        .max_by_key(|(_, e)| (e.width, e.depth))?;
    let mut levels = Vec::new();
    for mip in 0..entry.mips() {
        let mut texels = Vec::new();
        for slice in 0..entry.depth {
            texels.extend_from_slice(&file.decode(entry, mip, slice).ok()?.rgba);
        }
        levels.push(texels);
    }
    eprintln!("detail atlas: texture {:016x}, {}x{}, {} layers, {} levels", entry.id, entry.width, entry.height, entry.depth, levels.len());
    Some(super::gpu::DetailAtlas { width: entry.width, height: entry.height, layers: entry.depth, levels })
}

/// The title's stars texture (`stars` in a shared dictionary, by the hash
/// of its name), every level read once (a later call gives the same):
/// the sky's night layer reads it (`atmosphere.wgsl`). None where the
/// dump has none.
pub fn stars(library: &Library) -> Option<Arc<super::gpu::SkyTexture>> {
    static STARS: std::sync::OnceLock<Option<Arc<super::gpu::SkyTexture>>> = std::sync::OnceLock::new();
    STARS.get_or_init(|| read_named(library, "stars").map(Arc::new)).clone()
}

/// The title's cloud textures (by the hash of their names, in a shared
/// dictionary), read once (a later call gives the same): the noise volume
/// (`cloud_volume`), the height profiles (`cloud_map_lut`) and every
/// cloud map texture beside them (named `cloudmap_` in that dictionary:
/// the weathers name theirs, `Weather::cloud_maps`). None where the dump
/// lacks the noise or the profiles.
pub fn clouds(library: &Library) -> Option<Arc<super::gpu::clouds::CloudTextures>> {
    static CLOUDS: std::sync::OnceLock<Option<Arc<super::gpu::clouds::CloudTextures>>> = std::sync::OnceLock::new();
    CLOUDS.get_or_init(|| read_clouds(library).map(Arc::new)).clone()
}

/// The standing water's tint maps (the evaluator's wet-textures note 0:
/// bound by the title's weathering program from the shared `graphics`
/// dictionary): the water's colour (`environmenttintmap`) and its
/// turbidity in the red (`environmenttintdata`), over the whole map.
const WEATHER_MAPS: [&str; 2] = ["environmenttintmap", "environmenttintdata"];

/// The largest side the tint maps are read at (both are smaller).
pub const WEATHER_MAP_SIDE: u32 = 2048;

/// The tint maps' texture keys, where the dump has both.
pub fn weather_map_keys(library: &Library) -> Option<[u64; 2]> {
    let key_of = |name: &str| library.key(&vg_content::model::TextureRef { parameter: 0, id: 0, name_hash: Some(vg_content::schema::hash_lower(name)) }, None);
    Some([key_of(WEATHER_MAPS[0])?, key_of(WEATHER_MAPS[1])?])
}

fn read_clouds(library: &Library) -> Option<super::gpu::clouds::CloudTextures> {
    let key_of = |name: &str| library.key(&vg_content::model::TextureRef { parameter: 0, id: 0, name_hash: Some(vg_content::schema::hash_lower(name)) }, None);
    let noise_key = key_of("cloud_volume")?;
    let mut noise = Vec::new();
    let mut noise_side = 0;
    for mip in 0..3 {
        let Ok(level) = library.decode_volume(noise_key, mip) else {
            break;
        };
        if mip == 0 {
            noise_side = level.width;
        }
        noise.push(level.rgba);
    }
    if noise.is_empty() {
        return None;
    }
    let profile = read_named(library, "cloud_map_lut")?;
    let profile_key = key_of("cloud_map_lut")?;
    let mut maps = std::collections::HashMap::new();
    for (name, key) in library.beside(profile_key).ok()? {
        let name = name.to_lowercase();
        if !name.starts_with("cloudmap_") {
            continue;
        }
        if let Ok(image) = library.decode(key, u32::MAX) {
            maps.insert(name, super::gpu::SkyTexture { width: image.width, height: image.height, levels: vec![image.rgba] });
        }
    }
    eprintln!("clouds: noise {noise_side}³ ({} levels), profiles {}x{}, {} cloud maps", noise.len(), profile.width, profile.height, maps.len());
    Some(super::gpu::clouds::CloudTextures { noise_side, noise, profile, maps })
}

fn read_named(library: &Library, name: &str) -> Option<super::gpu::SkyTexture> {
    let reference = vg_content::model::TextureRef { parameter: 0, id: 0, name_hash: Some(vg_content::schema::hash_lower(name)) };
    let key = library.key(&reference, None)?;
    let top = library.decode(key, u32::MAX).ok()?;
    let (width, height) = (top.width, top.height);
    let mut levels = vec![top.rgba];
    while levels.len() < 16 && (width >> levels.len()) >= 1 && (height >> levels.len()) >= 1 {
        let side = (width >> levels.len()).max(height >> levels.len());
        let image = library.decode(key, side).ok()?;
        if image.width != width >> levels.len() || image.height != height >> levels.len() {
            break;
        }
        levels.push(image.rgba);
    }
    eprintln!("sky: texture {name}, {width}x{height}, {} levels", levels.len());
    Some(super::gpu::SkyTexture { width, height, levels })
}

/// The upload format of a particle texture's DXGI format: the formats
/// sent as they are ([`plain_format`]) and BC4 and BC6H, which the sprite
/// renderer reads as the GPU gives them (red alone; unclamped floats).
fn sprite_format(dxgi: u32) -> Option<PlainFormat> {
    match dxgi {
        80 => Some(PlainFormat::Bc4 { signed: false }),
        81 => Some(PlainFormat::Bc4 { signed: true }),
        95 => Some(PlainFormat::Bc6h { signed: false }),
        96 => Some(PlainFormat::Bc6h { signed: true }),
        other => plain_format(other),
    }
}

/// A particle texture (`gpu/particles.rs`) read whole up to `side` texels
/// a side: as plain mips where the device takes them (BC4 and BC6H too),
/// else as pixels.
pub fn decode_sprite(library: &Library, id: u64, side: u32) -> Option<Decoded> {
    if NATIVE.load(Ordering::Relaxed)
        && let Some(layout) = library.bc_layout(id)
        && let Some(format) = sprite_format(layout.format)
        && let Some(plain) = plain_mips(library, id, &layout, format, Reach::Side(side))
    {
        return Some(plain);
    }
    library.decode(id, side).ok().map(Decoded::Rgba)
}

fn decode_plain(library: &Library, id: u64, reach: Reach) -> Option<Decoded> {
    let layout = library.bc_layout(id)?;
    let format = plain_format(layout.format)?;
    plain_mips(library, id, &layout, format, reach)
}

/// Texture `id`'s mips as `format`, as far as `reach` says (a tint
/// palette's strip whole).
fn plain_mips(library: &Library, id: u64, layout: &vg_content::bc::BcLayout, format: PlainFormat, reach: Reach) -> Option<Decoded> {
    let side = format.unit_side();
    if !layout.width.is_multiple_of(side) || !layout.height.is_multiple_of(side) {
        return None;
    }
    if format == PlainFormat::Rgba8
        && let Some((entries, rows)) = super::gpu::palette_grid(layout.width, layout.height)
    {
        let part = layout.part_holding(0)?;
        let mip = library.decode_bc(id, part).ok()?.mips.into_iter().find(|m| m.level == 0)?;
        return palette_strip(id, library, mip, entries, rows).map(|texture| Decoded::Plain { texture, streams: false });
    }
    // The parts run from the base (the smallest mips) to mip 0's.
    let (parts, top, streams) = match reach {
        Reach::Base => (0..1, 0, layout.parts.len() > 1),
        Reach::Side(most) => {
            let readable = layout.first_level()..layout.levels;
            let top = vg_content::sources::mip_for_side(layout.width, layout.height, readable, most);
            (0..layout.part_holding(top)? + 1, top, false)
        }
    };
    let mut mips = Vec::new();
    for part in parts {
        mips.extend(library.decode_bc(id, part).ok()?.mips.into_iter().filter(|m| m.level >= top).map(plain_mip));
    }
    let texture = PlainTexture { format, width: layout.width, height: layout.height, levels: layout.levels, mips };
    Some(Decoded::Plain { texture, streams })
}

/// The mips of `levels` of texture `id` as plain mips, for a streamer:
/// the parts that hold them, each unpacked alone.
pub fn fetch(library: &Library, id: u64, levels: Range<u32>) -> Result<Vec<PlainMip>, String> {
    let layout = library.bc_layout(id).ok_or("no plain mips")?;
    let mut parts: Vec<usize> = levels.clone().filter_map(|level| layout.part_holding(level)).collect();
    parts.dedup();
    let mut out = Vec::new();
    for part in parts {
        let mips = library.decode_bc(id, part).map_err(|e| e.to_string())?.mips;
        out.extend(mips.into_iter().filter(|m| levels.contains(&m.level)).map(plain_mip));
    }
    Ok(out)
}

/// A streamer (`streamer.rs`) reading the larger mips of the textures
/// of `data`'s library.
pub fn streamer(data: Arc<Data>, ctx: &eframe::egui::Context) -> Streamer {
    let fetch = move |id: u64, levels: Range<u32>| match data.library.as_ref() {
        Some(library) => fetch(library, id, levels),
        None => Err("no texture library".to_owned()),
    };
    Streamer::new(Arc::new(fetch), ctx)
}

/// `read` of each of `ids` on up to [`DECODE_THREADS`] threads: those that
/// read, in the order of `ids`.
pub fn decode_all(ids: &[u64], read: impl Fn(u64) -> Option<Decoded> + Sync) -> Vec<(u64, Decoded)> {
    let threads = DECODE_THREADS.min(ids.len());
    if threads <= 1 {
        return ids.iter().filter_map(|&id| Some((id, read(id)?))).collect();
    }
    let next = AtomicUsize::new(0);
    let mut found: Vec<(usize, u64, Decoded)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&id) = ids.get(at) else {
                            break mine;
                        };
                        if let Some(decoded) = read(id) {
                            mine.push((at, id, decoded));
                        }
                    }
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    found.sort_by_key(|(at, ..)| *at);
    found.into_iter().map(|(_, id, decoded)| (id, decoded)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_and_normal_formats_are_sent_as_they_are_and_the_rest_as_pixels() {
        assert_eq!(plain_format(72), Some(PlainFormat::Bc1));
        assert_eq!(plain_format(99), Some(PlainFormat::Bc7));
        assert_eq!(plain_format(83), Some(PlainFormat::Bc5 { signed: false }));
        // Grey BC4, signed BC5, BC6H and BGRA stay pixels.
        for dxgi in [80, 81, 84, 95, 96, 87] {
            assert_eq!(plain_format(dxgi), None, "{dxgi}");
        }
    }

    #[test]
    fn several_reads_come_back_in_order() {
        let ids: Vec<u64> = (0..20).collect();
        let read = |id: u64| (!id.is_multiple_of(3)).then(|| Decoded::Rgba(Image { width: 1, height: 1, rgba: vec![id as u8; 4] }));
        let found = decode_all(&ids, read);
        let order: Vec<u64> = found.iter().map(|(id, _)| *id).collect();
        assert_eq!(order, ids.iter().copied().filter(|id| !id.is_multiple_of(3)).collect::<Vec<_>>());
        assert!(found.iter().all(|(id, d)| d.bytes() == 4 && matches!(d, Decoded::Rgba(i) if i.rgba[0] == *id as u8)));
    }
}

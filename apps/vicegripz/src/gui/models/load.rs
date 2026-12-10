//! Reading a model for the Models view: every part of its image (a
//! dictionary's entries; a drawable's or a fragment's one drawable), each
//! level of detail of each, every geometry as its own model on the GPU
//! (so it can be hidden), the materials with their textures, and the
//! skeleton.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use vg_content::model::{self, LEVELS, Root};
use vg_content::scene::{Loaded, Part};
use vg_content::skeleton::Skeleton;
use vg_content::textures::{Library, is_srgb};

use super::super::gpu::CpuModel;
use super::super::view_textures::{self, Decoded, Reach};
use super::super::world::Data;

/// A texture a material names.
#[derive(Debug, Clone)]
pub struct Texture {
    /// The hash of the parameter's name.
    pub parameter: u32,
    pub id: u64,
    /// Its database and its number there, if a database holds it.
    pub file: Option<(PathBuf, usize)>,
    pub size: Option<(u32, u32)>,
    pub srgb: bool,
}

#[derive(Debug, Clone)]
pub struct Material {
    pub shader: u32,
    pub textures: Vec<Texture>,
}

/// One geometry of a level of detail.
#[derive(Debug, Clone, Copy)]
pub struct Sub {
    /// Its key on the GPU.
    pub key: u64,
    pub material: usize,
    pub triangles: usize,
    pub low: [f32; 3],
    pub high: [f32; 3],
}

/// A drawable of the image.
pub struct Piece {
    pub name: Option<String>,
    /// The hash it is known (and placed) by.
    pub hash: u32,
    pub at: usize,
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub levels: [Vec<Sub>; LEVELS],
    /// Geometries of each level whose buffers did not read.
    pub unread: [usize; LEVELS],
    pub materials: Vec<Material>,
    pub skeleton: Option<Skeleton>,
}

/// A model read for showing.
pub struct Shown {
    pub model: u32,
    pub root: Root,
    pub pieces: Vec<Piece>,
    /// The piece the model picked is.
    pub chosen: usize,
    pub gpu: Vec<(u64, CpuModel)>,
    pub textures: Vec<(u64, Decoded)>,
}

/// Textures read as pixels are read at this many texels a side at most
/// (those uploaded as they are start with their base and stream the
/// rest), and this many bytes of them in all.
const SIDE: u32 = 512;
const TEXTURE_BYTES: usize = 256 << 20;

/// A geometry's key: its piece, level and number.
pub fn key(piece: usize, level: usize, sub: usize) -> u64 {
    (piece as u64) << 40 | (level as u64) << 32 | sub as u64
}

fn texture(library: Option<&Library>, parameter: u32, id: u64) -> Texture {
    let found = library.and_then(|l| l.find(id));
    Texture {
        parameter,
        id,
        file: found.and_then(|(f, _)| Some((f.path().to_path_buf(), f.entries().iter().position(|e| e.id == id)?))),
        size: found.map(|(_, e)| (e.width, e.height)),
        srgb: found.is_some_and(|(_, e)| is_srgb(e.format)),
    }
}

fn piece(image: &vg_content::image::Image, library: Option<&Library>, archive: &std::path::Path, n: usize, (hash, d): (u32, &model::Drawable), gpu: &mut Vec<(u64, CpuModel)>, ids: &mut Vec<u64>) -> Piece {
    let mut out = Piece {
        name: model::drawable_name(&image.system, d.at),
        hash,
        at: d.at,
        low: d.low,
        high: d.high,
        levels: Default::default(),
        unread: [0; LEVELS],
        materials: d
            .materials
            .iter()
            .map(|m| Material {
                shader: m.shader,
                textures: m.textures.iter().map(|t| texture(library, t.parameter, t.id)).collect(),
            })
            .collect(),
        skeleton: vg_content::skeleton::read(&image.system, d.at),
    };
    for (level, geometries) in d.levels.iter().enumerate() {
        for (k, geometry) in geometries.iter().enumerate() {
            let Some(mesh) = model::mesh(image, geometry) else {
                out.unread[level] += 1;
                continue;
            };
            let (low, high) = mesh.bounds();
            let loaded = Loaded {
                parts: vec![Part { mesh, material: geometry.material }],
                materials: d.materials.clone(),
                archive: Some(archive.to_path_buf()),
                ..Loaded::default()
            };
            let looks = vg_content::scene::part_looks(&loaded, library);
            ids.extend(looks.iter().flat_map(vg_content::look::Look::ids));
            let key = key(n, level, k);
            out.levels[level].push(Sub { key, material: geometry.material, triangles: loaded.triangles(), low, high });
            gpu.push((key, CpuModel::new(&loaded, &looks)));
        }
    }
    out
}

/// Reads the model `model` (its number in the world's list) of `data`.
pub fn read(data: &Data, model: u32) -> Result<Shown, String> {
    let entry = data.world.index.models.get(model as usize).ok_or("no such model")?;
    let archive = data.archives.get(usize::from(entry.archive)).ok_or("its archive is not open")?;
    let image = vg_content::image::load(archive.file.bytes(), &archive.items, entry.item as usize).map_err(|e| e.to_string())?;
    let found = model::read(&image.system).ok_or("its image has no model at the root")?;
    let library = data.library.as_ref();
    let (mut gpu, mut ids) = (Vec::new(), Vec::new());
    let pieces: Vec<Piece> = found
        .drawables
        .iter()
        .enumerate()
        .map(|(n, (hash, d))| piece(&image, library, &archive.path, n, (*hash, d), &mut gpu, &mut ids))
        .collect();
    let mut pieces = pieces;
    if found.root == Root::Fragment
        && let Some(first) = pieces.first_mut()
    {
        first.name = first.name.take().or_else(|| model::drawable_name(&image.system, 0));
    }
    let chosen = pieces.iter().position(|p| p.at == entry.at as usize).unwrap_or(0);
    ids.sort_unstable();
    ids.dedup();
    let decoded = library.map(|l| view_textures::decode_all(&ids, |id| view_textures::decode(l, id, SIDE, Reach::Base))).unwrap_or_default();
    let mut bytes = 0;
    let textures = decoded
        .into_iter()
        .take_while(|(_, d)| {
            let room = bytes < TEXTURE_BYTES;
            bytes += d.bytes();
            room
        })
        .collect();
    Ok(Shown { model, root: found.root, pieces, chosen, gpu, textures })
}

/// A model being read on a thread of its own.
pub struct Reading {
    pub result: Receiver<Result<Shown, String>>,
}

pub fn start(data: Arc<Data>, model: u32, ctx: &egui::Context) -> Reading {
    let (send, result) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = send.send(read(&data, model));
        ctx.request_repaint();
    });
    Reading { result }
}

/// What is exported: the pieces (all, or one) at a level of detail.
pub struct Export {
    pub model: u32,
    pub piece: Option<usize>,
    pub level: usize,
    pub out: PathBuf,
}

/// The pieces asked for at the level asked for as one model.
fn merged(data: &Data, job: &Export) -> Result<Loaded, String> {
    let entry = data.world.index.models.get(job.model as usize).ok_or("no such model")?;
    let archive = data.archives.get(usize::from(entry.archive)).ok_or("its archive is not open")?;
    let image = vg_content::image::load(archive.file.bytes(), &archive.items, entry.item as usize).map_err(|e| e.to_string())?;
    let found = model::read(&image.system).ok_or("its image has no model at the root")?;
    let mut out = Loaded { archive: Some(archive.path.clone()), ..Loaded::default() };
    for (n, (_, d)) in found.drawables.iter().enumerate() {
        if job.piece.is_some_and(|p| p != n) {
            continue;
        }
        let Some(loaded) = vg_content::scene::drawable_level(&image, d.at, Some(job.level)) else {
            continue;
        };
        let base = out.materials.len();
        out.parts.extend(loaded.parts.into_iter().map(|p| Part { material: p.material + base, ..p }));
        out.materials.extend(loaded.materials);
        out.name = out.name.or(loaded.name);
    }
    if out.parts.is_empty() {
        return Err("nothing of that level reads".into());
    }
    Ok(out)
}

/// Writes a model as `.glb` or `.obj` by the ending of the file asked
/// for, on a thread of its own; the line to show comes back.
pub fn export(data: Arc<Data>, job: Export, ctx: &egui::Context) -> Receiver<String> {
    let (send, result) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let written = merged(&data, &job).and_then(|loaded| {
            let glb = job.out.extension().is_some_and(|e| e == "glb");
            if glb {
                crate::world::model_glb(&loaded, data.library.as_ref(), &job.out).map_err(|e| format!("{e:#}"))?;
            } else {
                let text = vg_content::scene::obj(&loaded, data.library.as_ref());
                std::fs::write(&job.out, text).map_err(|e| format!("{}: {e}", job.out.display()))?;
            }
            Ok(format!("{} triangles written to {}", crate::gui::kit::thousands(loaded.triangles() as u64), job.out.display()))
        });
        let _ = send.send(written.unwrap_or_else(|e| format!("Not written: {e}")));
        ctx.request_repaint();
    });
    result
}

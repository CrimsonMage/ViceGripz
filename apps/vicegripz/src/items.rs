//! `scan`, and `list` and `export` for what a scan found in an archive.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use vg_content::map::Mapped;
use vg_content::scan::{self, Index, Item, Kind};
use vg_content::{audio, migrate, stats};

/// The folder indexes are kept in: the one named, else the default.
pub fn cache(named: Option<&Path>) -> Result<PathBuf> {
    let dir = match named {
        Some(dir) => dir.to_path_buf(),
        None => {
            let dir = scan::default_cache()
                .ok_or_else(|| anyhow!("no cache folder known: pass --cache"))?;
            vg_content::ensure_outside_repo(&dir)?;
            adopt_old_cache(&dir);
            dir
        }
    };
    vg_content::ensure_outside_repo(&dir)?;
    Ok(dir)
}

/// On the first run, the indexes of the viewer this one was split from
/// (`vg_content::migrate`), so the dump is not scanned again.
fn adopt_old_cache(dir: &Path) {
    let Some(old) = migrate::old_cache(dir) else {
        return;
    };
    match migrate::adopt_old_cache(dir, &old) {
        Ok(Some(c)) => eprintln!(
            "first run: copied {} files ({} MiB) of indexes from {} into {}{}",
            c.files,
            c.bytes >> 20,
            c.from.display(),
            dir.display(),
            if c.skipped > 0 {
                format!(" ({} of an older format left)", c.skipped)
            } else {
                String::new()
            }
        ),
        Ok(None) => {}
        Err(e) => eprintln!("first run: could not copy the indexes of {}: {e}", old.display()),
    }
}

fn scan_file(cache: &Path, file: &Path) -> Result<Index> {
    let mapped = Mapped::open(file)?;
    let total = mapped.bytes().len() as u64;
    let name = file.display().to_string();
    let mut last = std::time::Instant::now();
    let index = scan::scan(cache, file, mapped.bytes(), &mut |done, items| {
        if last.elapsed().as_secs() >= 5 {
            last = std::time::Instant::now();
            eprintln!(
                "  {name}: {:.1}% ({items} items)",
                done as f64 * 100.0 / total.max(1) as f64
            );
        }
        true
    })?;
    Ok(index)
}

fn summary(index: &Index) -> BTreeMap<Kind, (u64, u64, u64)> {
    let mut kinds: BTreeMap<Kind, (u64, u64, u64)> = BTreeMap::new();
    for item in &index.items {
        let k = kinds.entry(item.kind).or_default();
        *k = (k.0 + 1, k.1 + item.size, k.2 + item.unpacked);
    }
    kinds
}

pub(crate) fn print_summary(index: &Index) {
    println!(
        "  {} items{}",
        index.items.len(),
        if index.complete() {
            String::new()
        } else {
            format!(
                " so far (scanned to {:#x} of {:#x})",
                index.resume, index.file_size
            )
        }
    );
    for (kind, (count, size, unpacked)) in summary(index) {
        println!(
            "    {:<10} {count:>9}, {size:>14} B in the file, {unpacked:>15} B unpacked",
            kind.name()
        );
    }
}

/// Indexes an archive, or every archive under a folder.
pub fn run_scan(path: &Path, cache: &Path) -> Result<()> {
    let files = if path.is_dir() {
        stats::files(path)?
    } else {
        vec![path.to_path_buf()]
    };
    for file in files {
        if vg_content::Kind::of_file(&file)? != vg_content::Kind::Archive {
            continue;
        }
        println!("{}", file.display());
        match scan_file(cache, &file) {
            Ok(index) => print_summary(&index),
            Err(e) => println!("  {e:#}"),
        }
    }
    println!("indexes are kept in {}", cache.display());
    Ok(())
}

/// The index kept for `file`; archives up to the search limit are scanned
/// on the spot if they have none.
pub(crate) fn index_of(cache: &Path, file: &Path) -> Result<Index> {
    if let Some(index) = scan::load(cache, file)? {
        return Ok(index);
    }
    if std::fs::metadata(file)?.len() > vg_content::shaders::SEARCH_LIMIT {
        bail!(
            "{}: not scanned yet; run `vicegripz scan` on it first",
            file.display()
        );
    }
    scan_file(cache, file)
}

fn detail(item: &Item) -> String {
    match item.kind {
        Kind::AudioBank => format!("{} streams", item.count),
        Kind::Video => format!("{} frames", item.count),
        Kind::Tagged => item.head_text(),
        _ if item.packed => format!("{} zlib streams, starts {}", item.count, item.head_text()),
        _ => format!("starts {}", item.head_text()),
    }
}

pub(crate) fn item_line(index: usize, item: &Item) -> String {
    format!(
        "{index:>8}  {:#014x}  {:>12}  {:>12}  {:<9} {}",
        item.offset,
        item.size,
        item.unpacked,
        item.kind.name(),
        detail(item)
    )
}

pub fn list(file: &Path, cache: &Path, limit: usize, kind: Option<&str>) -> Result<()> {
    let wanted = match kind {
        Some(name) => Some(
            Kind::ALL
                .into_iter()
                .find(|k| k.name() == name)
                .ok_or_else(|| {
                    anyhow!(
                        "no kind {name:?}: one of {}",
                        Kind::ALL.map(Kind::name).join(", ")
                    )
                })?,
        ),
        None => None,
    };
    let index = index_of(cache, file)?;
    println!("   index  offset          bytes in file      unpacked  kind      what");
    let mut shown = 0;
    let matching = index
        .items
        .iter()
        .enumerate()
        .filter(|(_, i)| wanted.is_none_or(|k| i.kind == k));
    for (n, item) in matching {
        shown += 1;
        if shown <= limit {
            println!("{}", item_line(n, item));
        }
    }
    if shown > limit {
        println!("... {} more", shown - limit);
    }
    if !index.complete() {
        println!("(the scan is not complete: `vicegripz scan` goes on with it)");
    }
    Ok(())
}

fn item_of(index: &Index, entry: &str) -> Result<Item> {
    let n: usize = entry
        .parse()
        .map_err(|_| anyhow!("no item {entry:?}: give its number in `list`"))?;
    index
        .items
        .get(n)
        .copied()
        .ok_or_else(|| anyhow!("no item {n}: the index has {}", index.items.len()))
}

pub fn list_streams(file: &Path, cache: &Path, entry: &str) -> Result<()> {
    let item = item_of(&index_of(cache, file)?, entry)?;
    if item.kind != Kind::AudioBank {
        bail!("item {entry} is {}, not an audio bank", item.kind.name());
    }
    let mapped = Mapped::open(file)?;
    let bank = mapped
        .range(item.offset, item.size)
        .ok_or_else(|| anyhow!("the bank lies outside the file"))?;
    println!("  stream  id        seconds  rate   channels  codec  data bytes  face clip");
    let streams = audio::streams(bank)?;
    for (n, s) in streams.iter().enumerate() {
        let format = s.format.map_or_else(
            || "(no format)".to_owned(),
            |f| {
                format!(
                    "{:>8.2}  {:>5}  {:>8}  {:>5}",
                    s.seconds().unwrap_or(0.0),
                    f.rate,
                    f.channels,
                    f.codec
                )
            },
        );
        let note = s
            .unreadable()
            .map(|why| format!("  ({why})"))
            .unwrap_or_default();
        println!(
            "{n:>8}  {:08x}  {format}  {:>10}  {}{note}",
            s.id,
            s.data.map_or(0, |d| d.size),
            face_clip_cell(bank, s)
        );
    }
    let spoken = streams.iter().filter(|s| s.face.is_some()).count();
    if spoken > 0 {
        println!("{spoken} of {} streams carry a face clip (`docs/vicegripz.md`, *Faces that talk*)", streams.len());
    }
    Ok(())
}

/// What a stream's face clip is, for its line in `list --streams`: its
/// length, its controls and frames a second, the line's name; `-` for
/// none.
fn face_clip_cell(bank: &[u8], stream: &audio::Stream) -> String {
    if stream.face.is_none() {
        return "-".into();
    }
    match vg_content::speech::face_clip(bank, stream) {
        Some(clip) => format!(
            "{:.2} s ({:+.2} s on the sound), {} controls at {:.0}/s, {}",
            clip.seconds(),
            f64::from(clip.seconds()) - stream.seconds().unwrap_or(0.0),
            clip.facial_tracks(),
            clip.frames_per_second(),
            clip.line
        ),
        None => "(does not read)".into(),
    }
}

/// Writes an item's bytes unpacked, or with `stream` one stream of an
/// audio bank as WAV.
pub fn export(
    file: &Path,
    cache: &Path,
    entry: &str,
    stream: Option<usize>,
    out: &Path,
    textures: Option<&Path>,
) -> Result<()> {
    let item = item_of(&index_of(cache, file)?, entry)?;
    let mapped = Mapped::open(file)?;
    let extension = out.extension().and_then(|e| e.to_str());
    let is_wav = extension == Some("wav");
    if matches!(item.kind, Kind::Pages | Kind::Directory)
        && matches!(extension, Some("obj" | "png" | "glb"))
    {
        return export_mesh(file, cache, entry, stream, out, textures);
    }
    let bytes = match (item.kind, stream) {
        (Kind::AudioBank, Some(n)) if is_wav => {
            let bank = mapped
                .range(item.offset, item.size)
                .ok_or_else(|| anyhow!("the bank lies outside the file"))?;
            let streams = audio::streams(bank)?;
            let s = streams
                .get(n)
                .ok_or_else(|| anyhow!("no stream {n}: the bank has {}", streams.len()))?;
            let sound = audio::decode(bank, s)?;
            println!(
                "stream {n} ({:08x}): {:.2} s, {} Hz, {} channels (the format says {:.2} s)",
                s.id,
                sound.seconds(),
                sound.rate,
                sound.channels,
                s.seconds().unwrap_or(0.0)
            );
            sound.wav()
        }
        (_, Some(_)) | (_, None) if is_wav => {
            bail!("a .wav is written of one stream of an audio bank: name the item and --stream")
        }
        _ => scan::read(mapped.bytes(), &item, usize::MAX)?,
    };
    let mut to =
        std::fs::File::create(out).with_context(|| format!("creating {}", out.display()))?;
    to.write_all(&bytes)?;
    println!("{}", item_line(entry.parse().unwrap_or(0), &item));
    println!("{} B -> {}", bytes.len(), out.display());
    Ok(())
}

/// Writes the model of the memory image that starts at an item: as an
/// OBJ, or as a picture from a fixed direction (textured if the texture
/// databases' folder is named). A dictionary's models are numbered:
/// `only` picks one. An image whose root is no model gives the meshes
/// its buffers pair up to.
fn export_mesh(
    file: &Path,
    cache: &Path,
    entry: &str,
    only: Option<usize>,
    out: &Path,
    textures: Option<&Path>,
) -> Result<()> {
    use vg_content::{mesh, model, scene};
    let index = index_of(cache, file)?;
    let at: usize = entry.parse()?;
    let mapped = Mapped::open(file)?;
    let image = vg_content::image::load(mapped.bytes(), &index.items, at)?;
    let library = match textures {
        Some(dir) => Some(vg_content::textures::Library::open(dir)?.0.with_cache(cache)),
        None => None,
    };
    let is_png = out.extension().and_then(|e| e.to_str()) == Some("png");
    let loaded = match model::read(&image.system) {
        Some(found) => {
            let count = found.drawables.len();
            let (_, drawable) = found
                .drawables
                .get(only.unwrap_or(0))
                .ok_or_else(|| anyhow!("no model {}: the image has {count}", only.unwrap_or(0)))?;
            let loaded = scene::drawable(&image, drawable.at)
                .ok_or_else(|| anyhow!("the model does not read"))?;
            let levels: Vec<usize> = drawable.levels.iter().map(Vec::len).collect();
            println!(
                "{:?} with {count} model(s); this one: geometries per level of detail {levels:?}, {} materials, {} geometries of the finest level not read",
                found.root,
                drawable.materials.len(),
                loaded.unread
            );
            loaded
        }
        None => {
            // No model at the root: the buffers paired by their sizes.
            let (mut meshes, alone) = mesh::meshes(&image);
            if let Some(n) = only {
                let count = meshes.len();
                let one = meshes.into_iter().nth(n);
                meshes = vec![one.ok_or_else(|| anyhow!("no mesh {n}: the image has {count}"))?];
            }
            if meshes.is_empty() {
                bail!(
                    "no mesh was found in this memory image ({} buffer records, {} meshlet groups without a vertex block)",
                    image.buffers().len(),
                    alone
                );
            }
            scene::Loaded {
                parts: meshes
                    .into_iter()
                    .map(|mesh| scene::Part { mesh, material: 0 })
                    .collect(),
                ..scene::Loaded::default()
            }
        }
    };
    let loaded = scene::Loaded { archive: Some(file.to_path_buf()), ..loaded };
    if loaded.parts.is_empty() {
        bail!("the model has no mesh that reads");
    }
    if out.extension().and_then(|e| e.to_str()) == Some("glb") {
        crate::world::model_glb(&loaded, library.as_ref(), out)?;
    } else if is_png {
        let camera = loaded.camera(mesh::VIEW.0, mesh::VIEW.1);
        let picture = scene::model_picture(&loaded, library.as_ref(), &camera, (1024, 768), false);
        crate::export::write_png(out, &picture)?;
    } else {
        std::fs::write(out, scene::obj(&loaded, library.as_ref()))?;
    }
    let vertices: usize = loaded.parts.iter().map(|p| p.mesh.points.len()).sum();
    let stored = loaded.parts.iter().filter(|p| p.mesh.stored_normals).count();
    let with_uvs = loaded.parts.iter().filter(|p| !p.mesh.uvs.is_empty()).count();
    println!(
        "{} meshes ({stored} with stored normals, {with_uvs} with texture coordinates), {vertices} vertices, {} triangles -> {}",
        loaded.parts.len(),
        loaded.triangles(),
        out.display()
    );
    Ok(())
}

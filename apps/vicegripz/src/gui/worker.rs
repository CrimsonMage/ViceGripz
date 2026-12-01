//! The background thread: opens files, decodes textures and sound, reads
//! payloads and writes out shader text, so the window never waits on a
//! file. A job that has been overtaken by a newer one of its kind is
//! skipped; thumbnails and exports all run.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use vg_content::archive::{self, ArchiveInfo};
use vg_content::audio::{self, Sound};
use vg_content::map::Mapped;
use vg_content::pixels::Image;
use vg_content::scan::{self, Index, Item};
use vg_content::shaders::{Program, SEARCH_LIMIT, ShaderFile};
use vg_content::textures::{Library, TextureFile};
use vg_content::{Error, Kind};

use super::gpu::CpuModel;
use super::view_textures;

pub struct ArchiveContent {
    pub info: ArchiveInfo,
    /// The file and its shader records, if it was searched.
    pub shaders: Option<(Arc<ShaderFile>, Vec<Program>)>,
    pub file: Arc<Mapped>,
    /// The index of its payloads kept from a scan, if there is one.
    pub index: Option<Index>,
}

pub enum Opened {
    Textures(Arc<TextureFile>),
    Archive(Box<ArchiveContent>),
    Other { size: u64 },
}

/// What is shown of a payload: at most [`PREVIEW`] bytes of it.
pub enum Preview {
    /// The model of a memory image, as the GPU takes it.
    Model(Box<ModelPreview>),
    Text(Vec<String>),
    Bank(Vec<audio::Stream>),
    Bytes(Vec<u8>),
}

/// A model read for showing it.
pub struct ModelPreview {
    pub model: CpuModel,
    /// Its colour textures, decoded.
    pub textures: Vec<(u64, view_textures::Decoded)>,
    /// The box about it.
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// What it is, in a line.
    pub facts: String,
}

/// The texture databases under the dump's folder, opened when first
/// needed and kept.
pub type SharedLibrary = Arc<std::sync::OnceLock<Option<Library>>>;

/// Bytes of a payload read for showing it.
pub const PREVIEW: usize = 1 << 20;
/// Thumbnails are at most this wide and high.
pub const THUMB: u32 = 96;

pub enum Job {
    Open {
        path: PathBuf,
        cache: PathBuf,
    },
    Decode {
        file: Arc<TextureFile>,
        index: usize,
        mip: u32,
        slice: u32,
    },
    Describe {
        file: Arc<ShaderFile>,
        program: Program,
    },
    Preview {
        file: Arc<Mapped>,
        item: Item,
        /// The items of the memory image the item starts, if it starts
        /// one.
        image: Vec<Item>,
        /// The dump's folder and its texture databases.
        root: PathBuf,
        library: SharedLibrary,
    },
    Sound {
        file: Arc<Mapped>,
        item: Item,
        stream: usize,
    },
    /// Writes a payload's unpacked bytes to `out`.
    Export {
        file: Arc<Mapped>,
        item: Item,
        out: PathBuf,
    },
    Thumb {
        file: Arc<TextureFile>,
        index: usize,
    },
}

pub enum Reply {
    Opened(PathBuf, Result<Opened, String>),
    Image(Result<Image, String>),
    Text(Result<String, String>),
    Preview(Result<Preview, String>),
    Sound(Result<Sound, String>),
    Exported(Result<String, String>),
    Thumb(usize, Result<Image, String>),
}

impl Job {
    /// Jobs of one class overtake each other; jobs of none all run.
    fn class(&self) -> Option<usize> {
        match self {
            Job::Open { .. } => Some(0),
            Job::Decode { .. } => Some(1),
            Job::Describe { .. } => Some(2),
            Job::Preview { .. } => Some(3),
            Job::Sound { .. } => Some(4),
            Job::Export { .. } | Job::Thumb { .. } => None,
        }
    }
}

const CLASSES: usize = 5;

fn open(path: &Path, cache: &Path) -> Result<Opened, Error> {
    Ok(match Kind::of_file(path)? {
        Kind::Textures => Opened::Textures(Arc::new(TextureFile::open(path)?)),
        Kind::Archive => {
            let info = archive::info(path)?;
            let shaders = if info.size <= SEARCH_LIMIT {
                let file = Arc::new(ShaderFile::open(path)?);
                let programs = file.programs();
                Some((file, programs))
            } else {
                None
            };
            Opened::Archive(Box::new(ArchiveContent {
                info,
                shaders,
                file: Arc::new(Mapped::open(path)?),
                index: scan::load(cache, path)?,
            }))
        }
        Kind::Other => Opened::Other {
            size: std::fs::metadata(path)?.len(),
        },
    })
}

fn bank<'a>(file: &'a Mapped, item: &Item) -> Result<&'a [u8], Error> {
    file.range(item.offset, item.size)
        .ok_or(Error::Corrupt("an item outside its file"))
}

/// A model's colour textures are read at this many texels a side at
/// most.
const MODEL_TEXTURE_SIDE: u32 = 512;

/// The model of the memory image made of `items`, if it has one: the
/// first drawable its root leads to, or else the meshes its buffers
/// pair up to.
fn model(file: &Mapped, items: &[Item], library: Option<&Library>) -> Option<ModelPreview> {
    use vg_content::{mesh, model, scene};
    let image = vg_content::image::load(file.bytes(), items, 0).ok()?;
    let (loaded, what) = match model::read(&image.system) {
        Some(found) => {
            let (_, first) = found.drawables.first()?;
            let loaded = scene::drawable(&image, first.at)?;
            let levels: Vec<usize> = first.levels.iter().map(Vec::len).collect();
            let what = format!(
                "{:?} with {} model(s); the first shown: geometries per level of detail {levels:?}, {} materials",
                found.root,
                found.drawables.len(),
                first.materials.len()
            );
            (loaded, what)
        }
        None => {
            let (meshes, _) = mesh::meshes(&image);
            let parts = meshes.into_iter().map(|mesh| scene::Part { mesh, material: 0 });
            let loaded = scene::Loaded {
                parts: parts.collect(),
                ..scene::Loaded::default()
            };
            (loaded, "No model at the root: the meshes its buffers pair up to".to_owned())
        }
    };
    // Its textures are looked for in its own archive's dictionaries too.
    let loaded = scene::Loaded { archive: Some(file.path().to_path_buf()), ..loaded };
    let (low, high) = loaded.bounds()?;
    let looks = scene::part_looks(&loaded, library);
    let mut ids: Vec<u64> = looks.iter().flat_map(vg_content::look::Look::ids).collect();
    ids.sort_unstable();
    ids.dedup();
    // The preview has no streamer: every mip up to the side at once.
    let reach = view_textures::Reach::Side(MODEL_TEXTURE_SIDE);
    let textures = library.map(|l| view_textures::decode_all(&ids, |id| view_textures::decode(l, id, MODEL_TEXTURE_SIDE, reach))).unwrap_or_default();
    let stored = loaded.parts.iter().filter(|p| p.mesh.stored_normals).count();
    let with_uvs = loaded.parts.iter().filter(|p| !p.mesh.uvs.is_empty()).count();
    let facts = format!(
        "{what}; {} meshes ({stored} with stored normals, {with_uvs} with texture coordinates), {} triangles, {} colour textures.",
        loaded.parts.len(),
        loaded.triangles(),
        textures.len()
    );
    Some(ModelPreview {
        model: CpuModel::new(&loaded, &looks),
        textures,
        low,
        high,
        facts,
    })
}

fn preview(
    file: &Mapped,
    item: &Item,
    image: &[Item],
    library: Option<&Library>,
) -> Result<Preview, Error> {
    if let Some(model) = model(file, image, library) {
        return Ok(Preview::Model(Box::new(model)));
    }
    if item.kind == scan::Kind::AudioBank {
        return Ok(Preview::Bank(audio::streams(bank(file, item)?)?));
    }
    let bytes = scan::read(file.bytes(), item, PREVIEW)?;
    Ok(if item.kind.is_text() {
        let text = String::from_utf8_lossy(&bytes);
        Preview::Text(text.lines().map(str::to_owned).collect())
    } else {
        Preview::Bytes(bytes)
    })
}

fn sound(file: &Mapped, item: &Item, stream: usize) -> Result<Sound, Error> {
    let bank = bank(file, item)?;
    let streams = audio::streams(bank)?;
    let stream = streams
        .get(stream)
        .ok_or(Error::Corrupt("no such stream"))?;
    audio::decode(bank, stream)
}

fn export(file: &Mapped, item: &Item, out: &Path) -> Result<String, Error> {
    let bytes = scan::read(file.bytes(), item, usize::MAX)?;
    std::fs::write(out, &bytes)?;
    Ok(format!("{} B written to {}", bytes.len(), out.display()))
}

/// The mip shown small: the largest of at most [`THUMB`] texels a side,
/// or the smallest there is, shrunk to that.
fn thumb(file: &TextureFile, index: usize) -> Result<Image, Error> {
    let entry = file
        .entries()
        .get(index)
        .ok_or(Error::Corrupt("no such entry"))?;
    let mips = file.plan(entry)?.mips();
    let small = |mip: &u32| entry.width.max(entry.height) >> mip <= THUMB;
    let mip = mips
        .clone()
        .find(small)
        .unwrap_or(mips.end.saturating_sub(1));
    Ok(shrink(file.decode(entry, mip, 0)?))
}

/// Every `n`th texel of a picture larger than a thumbnail.
fn shrink(image: Image) -> Image {
    let n = image.width.max(image.height).div_ceil(THUMB).max(1);
    if n == 1 {
        return image;
    }
    let (width, height) = (image.width.div_ceil(n), image.height.div_ceil(n));
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let at = ((y * n * image.width + x * n) * 4) as usize;
            rgba.extend_from_slice(&image.rgba[at..at + 4]);
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

fn run(job: Job) -> Reply {
    let text = |e: Error| e.to_string();
    match job {
        Job::Open { path, cache } => {
            let result = open(&path, &cache).map_err(text);
            Reply::Opened(path, result)
        }
        Job::Decode {
            file,
            index,
            mip,
            slice,
        } => {
            let entry = file.entries().get(index).copied();
            let image = entry
                .ok_or(Error::Corrupt("no such entry"))
                .and_then(|e| file.decode(&e, mip, slice));
            Reply::Image(image.map_err(text))
        }
        Job::Describe { file, program } => Reply::Text(file.describe(&program, true).map_err(text)),
        Job::Preview {
            file,
            item,
            image,
            root,
            library,
        } => {
            // Only a memory image needs the texture databases.
            let library = (!image.is_empty())
                .then(|| library.get_or_init(|| Library::open(&root).ok().map(|l| l.0)).as_ref())
                .flatten();
            Reply::Preview(preview(&file, &item, &image, library).map_err(text))
        }
        Job::Sound { file, item, stream } => {
            Reply::Sound(sound(&file, &item, stream).map_err(text))
        }
        Job::Export { file, item, out } => {
            Reply::Exported(export(&file, &item, &out).map_err(text))
        }
        Job::Thumb { file, index } => Reply::Thumb(index, thumb(&file, index).map_err(text)),
    }
}

/// A reply with the ticket of the job it answers.
pub type Ticketed = (u64, Reply);

pub struct Worker {
    jobs: Sender<(u64, Job)>,
    replies: Mutex<Receiver<Ticketed>>,
    /// The newest ticket of each job class.
    newest: Arc<[AtomicU64; CLASSES]>,
    next: u64,
}

impl Worker {
    /// `wake` is called after each reply, to have the window drawn again.
    pub fn start(wake: impl Fn() + Send + 'static) -> Worker {
        let (jobs, inbox) = channel::<(u64, Job)>();
        let (outbox, replies) = channel();
        let newest: Arc<[AtomicU64; CLASSES]> = Arc::default();
        let seen = Arc::clone(&newest);
        std::thread::spawn(move || {
            for (ticket, job) in inbox {
                let overtaken = |class: usize| seen[class].load(Ordering::Acquire) != ticket;
                if job.class().is_some_and(overtaken) {
                    continue;
                }
                if outbox.send((ticket, run(job))).is_err() {
                    break;
                }
                wake();
            }
        });
        Worker {
            jobs,
            replies: Mutex::new(replies),
            newest,
            next: 0,
        }
    }

    /// Queues `job`, overtaking older jobs of its class; the ticket comes
    /// back with the reply.
    pub fn send(&mut self, job: Job) -> u64 {
        self.next += 1;
        if let Some(class) = job.class() {
            self.newest[class].store(self.next, Ordering::Release);
        }
        // The thread lives as long as this sender.
        let _ = self.jobs.send((self.next, job));
        self.next
    }

    pub fn poll(&self) -> Option<Ticketed> {
        self.replies.lock().ok()?.try_recv().ok()
    }
}

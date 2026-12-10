//! A texture database file (`vg_game::ttpf`) opened for reading:
//! its entries, and any mip of an entry as pixels.
//!
//! A texture's memory in the file is a row of parts, each a console texture
//! of its own in tiled layout: the base (the smallest mips together), then
//! each streamed mip from the smallest to the largest. A part is unpacked
//! from the chunks that hold it (zlib, BCPack or stored), detiled and its
//! blocks decoded. The tiling is the 4 KiB standard mode, or the 64 KiB
//! display mode where the record's bits 56-57 are 0 (found by looking at
//! pictures: the other modes of the same block size give stripes); the
//! parts must fill the texture's span in the file and end where chunks
//! end, else the other mode is tried, and where neither fits only the
//! base is read.
//!
//! A **cube** is laid out apart ([`cube_level`]): its streamed part is
//! the whole cube from that mip down (so the last part alone holds every
//! mip), it is in the 4 KiB standard mode whatever its record's bits say
//! (that mode is tried first), and a part of more than 128 KiB is padded
//! to whole 64 KiB. Measured on every cube of a dump: with these rules
//! all their parts fill their spans and end where chunks end. A mip is
//! read from the last part that holds it, the earlier ones being the
//! fallback ([`Plan::parts_holding`]).

use std::path::Path;
use std::sync::OnceLock;

use vg_formats::bcpack::{self, Tables};
use vg_formats::texture::{Dimension, Layout, Swizzle, TextureDesc};
use vg_game::ttpf::{Chunk, Codec, Container, Directory, Entry, PAGE, Shape};

use crate::Error;
use crate::map::Mapped;
use crate::pixels::{self, Image};

/// One part of a texture's memory.
#[derive(Debug, Clone)]
pub struct Part {
    /// Where it starts in the file's address space.
    pub address: u64,
    /// Its size as a console texture.
    pub size: u64,
    /// The texture's mip its first mip is (0 is the largest).
    pub first_mip: u32,
    /// How many mips it holds, from `first_mip` down.
    pub mips: u32,
    layout: Layout,
}

impl Part {
    /// Where its mips lie in its tiled memory.
    pub(crate) fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Whether it holds the texture's mip `mip`.
    fn holds(&self, mip: u32) -> bool {
        (self.first_mip..self.first_mip + self.mips).contains(&mip)
    }
}

/// Where the mips of a texture lie.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The swizzle mode the parts are tiled in.
    pub swizzle: Swizzle,
    /// In file order: the base first, mip 0 last.
    pub parts: Vec<Part>,
    /// The parts fill the texture's span; if not, only the first is kept.
    pub complete: bool,
}

impl Plan {
    /// The texture's mips that can be read, smallest number first.
    pub fn mips(&self) -> std::ops::Range<u32> {
        let first = self.parts.iter().map(|p| p.first_mip).min().unwrap_or(0);
        let end = self.parts.iter().map(|p| p.first_mip + p.mips).max();
        first..end.unwrap_or(0)
    }

    /// The parts that hold `mip`, the last in the file first: a cube's
    /// later parts hold its smaller mips again, so where the last part
    /// does not read an earlier one may.
    pub fn parts_holding(&self, mip: u32) -> impl Iterator<Item = &Part> {
        self.parts.iter().rev().filter(move |p| p.holds(mip))
    }
}

fn part(entry: &Entry, first_mip: u32, mips: u32, swizzle: Swizzle) -> Result<Part, Error> {
    let volume = entry.shape == Shape::Volume;
    let desc = TextureDesc {
        dimension: if volume {
            Dimension::Tex3d
        } else {
            Dimension::Tex2d
        },
        width: (entry.width >> first_mip).max(1),
        height: (entry.height >> first_mip).max(1),
        depth_or_array: if volume {
            (entry.depth >> first_mip).max(1)
        } else {
            entry.depth
        },
        mips,
        format: entry.format,
        samples: 1,
        swizzle,
    };
    let layout = Layout::new(&desc).map_err(Error::Layout)?;
    Ok(Part {
        address: 0,
        size: part_size(entry, &layout),
        first_mip,
        mips,
        layout,
    })
}

/// A cube's part of more than this many bytes is padded to whole 64 KiB.
/// Measured: the dump's cube parts of 96 KiB and less are not padded,
/// those of 144 KiB and more are, and none lies in between.
const CUBE_UNPADDED: u64 = 128 << 10;

/// The bytes `layout` takes in the file: whole pages, and for a cube's
/// part of more than [`CUBE_UNPADDED`], whole 64 KiB.
fn part_size(entry: &Entry, layout: &Layout) -> u64 {
    let size = layout.size.next_multiple_of(PAGE);
    if entry.shape == Shape::Cube && size > CUBE_UNPADDED {
        size.next_multiple_of(64 << 10)
    } else {
        size
    }
}

/// The parts of `entry` with blocks of `swizzle`, placed one after the
/// other from the entry's address.
pub(crate) fn parts(entry: &Entry, swizzle: Swizzle) -> Result<Vec<Part>, Error> {
    let mut out = Vec::new();
    if entry.base_mips > 0 {
        out.push(part(entry, entry.streamed_mips, entry.base_mips, swizzle)?);
    }
    let cube = entry.shape == Shape::Cube && entry.streamed_mips > 0;
    for mip in (0..entry.streamed_mips).rev() {
        if cube {
            out.push(cube_level(entry, mip, swizzle)?);
        } else {
            out.push(part(entry, mip, 1, swizzle)?);
        }
    }
    let mut address = entry.address;
    for p in &mut out {
        p.address = address;
        address += p.size;
    }
    Ok(out)
}

/// A streamed level of a cube is not one mip but the whole cube at that
/// size, every smaller mip again with it (each level can be used without
/// the ones before); its padding is [`part_size`]'s.
fn cube_level(entry: &Entry, mip: u32, swizzle: Swizzle) -> Result<Part, Error> {
    part(entry, mip, entry.mips() - mip, swizzle)
}

/// The tiling modes to try for `entry`, the likelier first: a cube's
/// is the 4 KiB standard mode whatever its record says; else the
/// record's bits 56-57 say which (0 the 64 KiB display mode).
fn swizzle_order(entry: &Entry) -> [Swizzle; 2] {
    let display = entry.shape != Shape::Cube && (entry.raw[0] >> 56) & 3 == 0;
    if display {
        [Swizzle::SW_64KB_D, Swizzle::SW_4KB_S]
    } else {
        [Swizzle::SW_4KB_S, Swizzle::SW_64KB_D]
    }
}

/// Whether a chunk of `chunks` ends at `address`: the parts of a texture
/// are packed apart, so a part ends where a chunk does.
fn chunk_ends_at(chunks: &Container, address: u64) -> bool {
    address
        .checked_sub(1)
        .and_then(|last| chunks.covering(last, address).first())
        .is_some_and(|c| c.address + c.size == address)
}

/// Where the mips of `entry` lie in the file whose chunks are `chunks`.
pub fn plan(entry: &Entry, chunks: &Container) -> Result<Plan, Error> {
    if !pixels::readable(entry.format) {
        return Err(Error::Unsupported(format!(
            "pixel format {} is not read",
            entry.format
        )));
    }
    if matches!(entry.shape, Shape::Other(_)) {
        return Err(Error::Unsupported(
            "a shape this reader does not know".into(),
        ));
    }
    // A tiling counts only if its parts end where chunks end.
    let mut base_only = None;
    for swizzle in swizzle_order(entry) {
        let mut parts = parts(entry, swizzle)?;
        let fits = |p: &Part| chunk_ends_at(chunks, p.address + p.size);
        let end = parts.last().map_or(entry.address, |p| p.address + p.size);
        if end == entry.address + entry.span && parts.iter().all(fits) {
            return Ok(Plan {
                swizzle,
                parts,
                complete: true,
            });
        }
        parts.truncate(1);
        let inside = parts.first().is_some_and(|p| p.size <= entry.span);
        if base_only.is_none() && inside && parts.iter().all(fits) {
            base_only = Some(Plan {
                swizzle,
                parts,
                complete: false,
            });
        }
    }
    base_only.ok_or_else(|| {
        Error::Unsupported("the texture's memory does not match a known layout".into())
    })
}

fn tables() -> Result<&'static Tables, Error> {
    static TABLES: OnceLock<Result<Tables, bcpack::Error>> = OnceLock::new();
    TABLES
        .get_or_init(crate::bcpack_tables::load)
        .as_ref()
        .map_err(|e| Error::BcPack(*e))
}

/// Inflates a zlib stream into `out`; a stream that ends short of it
/// leaves the rest as it was.
fn inflate(source: &[u8], out: &mut [u8]) -> Result<(), Error> {
    let mut state = zlib_rs::Inflate::new(true, 15);
    let (mut read, mut written) = (0usize, 0usize);
    loop {
        if written == out.len() {
            return Ok(());
        }
        let status = state
            .decompress(
                &source[read..],
                &mut out[written..],
                zlib_rs::InflateFlush::NoFlush,
            )
            .map_err(|_| Error::Corrupt("zlib stream"))?;
        let (next_read, next_written) = (state.total_in() as usize, state.total_out() as usize);
        if status == zlib_rs::Status::StreamEnd {
            return Ok(());
        }
        if next_read == read && next_written == written {
            return Err(Error::Corrupt("zlib stream ends early"));
        }
        (read, written) = (next_read, next_written);
    }
}

/// Unpacks `packed` (one chunk's bytes) into `out`, the chunk's size in the
/// address space.
pub fn unpack(codec: Codec, packed: &[u8], out: &mut [u8]) -> Result<(), Error> {
    match codec {
        Codec::Stored => {
            let n = packed.len().min(out.len());
            out[..n].copy_from_slice(&packed[..n]);
            Ok(())
        }
        Codec::Zlib => inflate(packed, out),
        Codec::BcPack(bc) => Ok(bcpack::decode(bc, packed, out, tables()?)?),
        Codec::Both(_) => Err(Error::Unsupported(
            "a chunk packed with zlib and BCPack".into(),
        )),
    }
}

/// Most threads one read unpacks its chunks on.
pub const UNPACK_THREADS: usize = 8;

/// Where an unpacked chunk goes: straight into the read's buffer, or into
/// a buffer of its own when it reaches past the range read.
enum Target<'a> {
    Inside(&'a mut [u8]),
    Beside(Vec<u8>),
}

/// A texture database file, mapped, with its chunk table and directory.
pub struct TextureFile {
    file: Mapped,
    container: Container,
    directory: Directory,
    /// The cache folder BCPack parts are kept decoded under
    /// (`bccache.rs`), and the cache, opened when first needed (`None`
    /// where it cannot be).
    decoded: Option<(std::path::PathBuf, OnceLock<Option<crate::bccache::BcCache>>)>,
}

impl TextureFile {
    pub fn open(path: &Path) -> Result<TextureFile, Error> {
        let file = Mapped::open(path)?;
        let bytes = file.bytes();
        let len = vg_game::ttpf::table_len(bytes.get(..16).unwrap_or(bytes))?;
        let table = bytes
            .get(..len)
            .ok_or(vg_game::ttpf::Error::Truncated)?;
        let container = Container::parse(table)?;
        let first = container
            .chunks
            .first()
            .ok_or(Error::Corrupt("no directory chunk"))?;
        let mut unpacked = vec![0u8; first.size as usize];
        let packed = file
            .range(first.offset, first.packed)
            .ok_or(Error::Corrupt("the directory lies outside the file"))?;
        unpack(first.codec, packed, &mut unpacked)?;
        let directory = Directory::parse(&unpacked, container.unpacked)?;
        Ok(TextureFile {
            file,
            container,
            directory,
            decoded: None,
        })
    }

    /// Keeps the parts packed with BCPack, once decoded to plain blocks
    /// ([`TextureFile::decode_bc`]), in a cache under `cache`
    /// (`bccache.rs`), and reads them from there after.
    pub fn keep_decoded(&mut self, cache: &Path) {
        self.decoded = Some((cache.to_path_buf(), OnceLock::new()));
    }

    /// The cache of decoded parts, if one is asked for and opens.
    pub fn decoded_cache(&self) -> Option<&crate::bccache::BcCache> {
        let (folder, cache) = self.decoded.as_ref()?;
        cache.get_or_init(|| crate::bccache::BcCache::open(folder, self.path()).ok()).as_ref()
    }

    /// Whether a chunk holding part of `address..address + size` is
    /// packed with BCPack.
    pub fn bcpacked(&self, address: u64, size: u64) -> bool {
        self.container.covering(address, address + size).iter().any(|c| matches!(c.codec, Codec::BcPack(_) | Codec::Both(_)))
    }

    pub fn path(&self) -> &Path {
        self.file.path()
    }

    pub fn container(&self) -> &Container {
        &self.container
    }

    pub fn directory(&self) -> &Directory {
        &self.directory
    }

    pub fn entries(&self) -> &[Entry] {
        &self.directory.entries
    }

    /// Where the mips of `entry` lie.
    pub fn plan(&self, entry: &Entry) -> Result<Plan, Error> {
        plan(entry, &self.container)
    }

    /// The chunks that hold `entry`.
    pub fn chunks(&self, entry: &Entry) -> &[Chunk] {
        self.container
            .covering(entry.address, entry.address + entry.span)
    }

    /// `size` bytes of the address space from `address`, unpacked. The
    /// chunks are unpacked side by side on up to [`UNPACK_THREADS`]
    /// threads: one chunk's stream is sequential, but a large mip spans
    /// several.
    pub fn read(&self, address: u64, size: u64) -> Result<Vec<u8>, Error> {
        let mut out = vec![0u8; size as usize];
        let end = address + size;
        let chunks = self.container.covering(address, end);
        // Chunks that lie inside the range unpack straight into it; one
        // that reaches past it unpacks beside it and is copied in.
        let mut jobs: Vec<(&Chunk, Target)> = Vec::with_capacity(chunks.len());
        let mut rest: &mut [u8] = &mut out;
        let mut rest_start = address;
        for chunk in chunks {
            let chunk_end = chunk.address + chunk.size;
            if chunk.address >= address && chunk_end <= end {
                let (_, after_gap) = std::mem::take(&mut rest).split_at_mut((chunk.address - rest_start) as usize);
                let (inside, after) = after_gap.split_at_mut(chunk.size as usize);
                rest = after;
                rest_start = chunk_end;
                jobs.push((chunk, Target::Inside(inside)));
            } else {
                jobs.push((chunk, Target::Beside(Vec::new())));
            }
        }
        self.unpack_all(&mut jobs)?;
        let beside: Vec<(&Chunk, Vec<u8>)> = jobs
            .into_iter()
            .filter_map(|(chunk, target)| match target {
                Target::Beside(whole) => Some((chunk, whole)),
                Target::Inside(_) => None,
            })
            .collect();
        for (chunk, whole) in beside {
            let from = address.max(chunk.address);
            let to = end.min(chunk.address + chunk.size);
            out[(from - address) as usize..(to - address) as usize].copy_from_slice(
                &whole[(from - chunk.address) as usize..(to - chunk.address) as usize],
            );
        }
        Ok(out)
    }

    /// Unpacks every job's chunk into its target, in parallel when there
    /// are several.
    fn unpack_all(&self, jobs: &mut [(&Chunk, Target<'_>)]) -> Result<(), Error> {
        let threads = UNPACK_THREADS
            .min(std::thread::available_parallelism().map_or(1, |n| n.get()))
            .min(jobs.len());
        if threads <= 1 {
            return jobs.iter_mut().try_for_each(|(chunk, target)| self.unpack_into(chunk, target));
        }
        let per_thread = jobs.len().div_ceil(threads);
        std::thread::scope(|scope| {
            let handles: Vec<_> = jobs
                .chunks_mut(per_thread)
                .map(|group| {
                    scope.spawn(move || {
                        group.iter_mut().try_for_each(|(chunk, target)| self.unpack_into(chunk, target))
                    })
                })
                .collect();
            handles
                .into_iter()
                .try_for_each(|handle| handle.join().unwrap_or(Err(Error::Corrupt("an unpacking thread failed"))))
        })
    }

    fn unpack_into(&self, chunk: &Chunk, target: &mut Target<'_>) -> Result<(), Error> {
        let packed = self
            .file
            .range(chunk.offset, chunk.packed)
            .ok_or(Error::Corrupt("a chunk lies outside the file"))?;
        match target {
            Target::Inside(out) => unpack(chunk.codec, packed, out),
            Target::Beside(whole) => {
                whole.resize(chunk.size as usize, 0);
                unpack(chunk.codec, packed, whole)
            }
        }
    }

    /// Mip `mip` (0 the largest) of `entry` as pixels: array slice, cube
    /// face or depth slice `slice`. It is read from the last part that
    /// holds it, or where that fails from the one before, and so on.
    pub fn decode(&self, entry: &Entry, mip: u32, slice: u32) -> Result<Image, Error> {
        let plan = self.plan(entry)?;
        let mut last_error = None;
        for part in plan.parts_holding(mip) {
            let decoded = self
                .read(part.address, part.size)
                .and_then(|tiled| decode_part(entry, part, &tiled, mip, slice));
            match decoded {
                Ok(image) => return Ok(image),
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.unwrap_or_else(|| Error::Unsupported(format!("mip {mip} cannot be read"))))
    }

    /// Mip `mip` of `entry` untiled as stored, every layer of a volume
    /// (or slice of an array) one after another, rows tight: the texels'
    /// own bytes, for tables kept in float formats that [`decode`]'s
    /// eight-bit pictures would round.
    ///
    /// [`decode`]: TextureFile::decode
    pub fn texels(&self, entry: &Entry, mip: u32) -> Result<Vec<u8>, Error> {
        let plan = self.plan(entry)?;
        let part = plan.parts_holding(mip).next().ok_or_else(|| Error::Unsupported(format!("mip {mip} cannot be read")))?;
        let layout = &part.layout;
        let local = mip - part.first_mip;
        let m = layout.mips.get(local as usize).ok_or(Error::Corrupt("a mip outside its part"))?;
        let row = m.width as usize * layout.element_bytes as usize;
        let plane = row * m.height as usize;
        let layers = if layout.desc.dimension == Dimension::Tex3d { m.depth } else { layout.desc.depth_or_array };
        let tiled = self.read(part.address, part.size)?;
        let tiled = tiled.get(..layout.size as usize).ok_or(Error::Corrupt("a part shorter than its layout"))?;
        let mut linear = vec![0u8; plane * layers as usize];
        if layout.desc.dimension == Dimension::Tex3d {
            layout.detile(tiled, local, 0, &mut linear, row, plane).map_err(Error::Layout)?;
        } else {
            for (slice, out) in linear.chunks_exact_mut(plane).enumerate() {
                layout.detile(tiled, local, slice as u32, out, row, plane).map_err(Error::Layout)?;
            }
        }
        Ok(linear)
    }
}

/// One mip out of a part's tiled memory.
fn decode_part(
    entry: &Entry,
    part: &Part,
    tiled: &[u8],
    mip: u32,
    slice: u32,
) -> Result<Image, Error> {
    let layout = &part.layout;
    let local = mip - part.first_mip;
    let m = layout
        .mips
        .get(local as usize)
        .ok_or(Error::Corrupt("a mip outside its part"))?;
    let row = m.width as usize * layout.element_bytes as usize;
    let plane = row * m.height as usize;
    let volume = layout.desc.dimension == Dimension::Tex3d;
    let (layers, array_slice) = if volume { (m.depth, 0) } else { (1, slice) };
    if slice >= if volume { m.depth } else { layout.desc.depth_or_array } {
        return Err(Error::Unsupported(format!("no slice {slice}")));
    }
    let mut linear = vec![0u8; plane * layers as usize];
    let tiled = tiled
        .get(..layout.size as usize)
        .ok_or(Error::Corrupt("a part shorter than its layout"))?;
    layout
        .detile(tiled, local, array_slice, &mut linear, row, plane)
        .map_err(Error::Layout)?;
    let shown = if volume {
        &linear[plane * slice as usize..][..plane]
    } else {
        &linear[..]
    };
    pixels::to_rgba(
        entry.format,
        shown,
        (entry.width >> mip).max(1),
        (entry.height >> mip).max(1),
    )
}

/// Whether a DXGI format holds colours in sRGB: what a colour texture
/// is stored as, where maps of other things (normals, masks) are not.
pub fn is_srgb(format: u32) -> bool {
    matches!(format, 29 | 72 | 75 | 78 | 91 | 93 | 99)
}

/// Every texture database under a folder, each texture found by its id,
/// and the texture dictionaries of the archives (`sources.rs`), each
/// texture found by the hash of its name.
pub struct Library {
    files: Vec<TextureFile>,
    /// The folder it was opened from (empty for one made of files).
    root: std::path::PathBuf,
    /// (file, entry) by id; of two textures with one id the first stays.
    by_id: std::collections::HashMap<u64, (u32, u32)>,
    /// The archives' texture dictionaries, opened as they are asked for.
    shelf: crate::sources::Shelf,
    /// Textures models hold in their own images, by id, as the models
    /// that hold them were drawn (`sources.rs`).
    pub(crate) in_image: std::sync::Mutex<std::collections::HashMap<u64, std::sync::Arc<crate::dictionary::InImage>>>,
}

impl Library {
    /// Opens every texture database under `dir` (links followed), in the
    /// order of their paths: for a dump's folder `data/ttdb` first, then
    /// the packs' own `pack/<name>/data/ttdb`. A file that does not read
    /// is left out and counted. The archives' texture dictionaries are
    /// looked for through the default cache folder
    /// ([`scan::default_cache`](crate::scan::default_cache); another is
    /// named with [`Library::with_cache`]).
    pub fn open(dir: &Path) -> Result<(Library, usize), Error> {
        let mut files = Vec::new();
        let mut failed = 0;
        for path in crate::stats::files(dir)? {
            if crate::Kind::of_file(&path)? != crate::Kind::Textures {
                continue;
            }
            match TextureFile::open(&path) {
                Ok(file) => files.push(file),
                Err(_) => failed += 1,
            }
        }
        let shelf = crate::sources::Shelf::new(crate::scan::default_cache(), dir);
        Ok((Library { root: dir.to_path_buf(), shelf, ..Library::of(files) }, failed))
    }

    /// The library with the archives' scan indexes (and their texture
    /// dictionaries) looked for under `cache`.
    pub fn with_cache(self, cache: &Path) -> Library {
        let shelf = crate::sources::Shelf::new(Some(cache.to_path_buf()), &self.root);
        Library { shelf, ..self }
    }

    /// The archives' texture dictionaries.
    pub(crate) fn shelf(&self) -> &crate::sources::Shelf {
        &self.shelf
    }

    /// The folder the library was opened from (empty for one made of
    /// files): the dump's, whose shader archive names the shaders.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The library with the BCPack parts of its databases kept decoded
    /// under `cache` (`bccache.rs`), written as they are first decoded.
    pub fn with_decoded_cache(mut self, cache: &Path) -> Library {
        for file in &mut self.files {
            file.keep_decoded(cache);
        }
        self
    }

    /// A library of database files already open, without dictionaries.
    pub fn of(files: Vec<TextureFile>) -> Library {
        let mut by_id = std::collections::HashMap::new();
        for (f, file) in files.iter().enumerate() {
            for (e, entry) in file.entries().iter().enumerate() {
                by_id.entry(entry.id).or_insert((f as u32, e as u32));
            }
        }
        Library { files, root: std::path::PathBuf::new(), by_id, shelf: crate::sources::Shelf::default(), in_image: Default::default() }
    }

    /// Textures known (distinct ids).
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    /// Whether no database texture is known.
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// The database files, in the order they were opened.
    pub fn files(&self) -> &[TextureFile] {
        &self.files
    }

    /// The database file and entry of texture `id`, or of the texture it
    /// aliases (`aliases.rs`).
    pub fn find(&self, id: u64) -> Option<(&TextureFile, &Entry)> {
        let &(file, entry) = self.by_id.get(&id).or_else(|| self.by_id.get(&self.shelf.alias(id)?))?;
        let file = &self.files[file as usize];
        Some((file, &file.entries()[entry as usize]))
    }

    /// The texture `id` (a database id, or a dictionary texture's key,
    /// [`Library::key`]) as pixels: its largest mip of at most `side`
    /// texels a side (the smallest there is, if all are larger).
    pub fn decode(&self, id: u64, side: u32) -> Result<Image, Error> {
        let Some((file, entry)) = self.find(id) else {
            return self.decode_dictionary(id, side);
        };
        let mips = file.plan(entry)?.mips();
        let mip = crate::sources::mip_for_side(entry.width, entry.height, mips, side);
        file.decode(entry, mip, 0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    use crate::synthetic::{self, record};

    /// A file with one texture: its parts as (tiled bytes, zlib?), one
    /// chunk each.
    fn file(x: u64, parts: &[(Vec<u8>, bool)]) -> tempfile::NamedTempFile {
        let bytes = synthetic::file(&[synthetic::Texture {
            x,
            id: 0xABCD,
            parts: parts.to_vec(),
        }]);
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(&bytes).unwrap();
        f
    }

    /// The tiled memory of a part whose texel (x, y) of each mip is
    /// `colour(mip, x, y)`, with the slice's number added to its blue.
    fn tiled(part: &Part, colour: impl Fn(u32, u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut out = vec![0u8; part.size as usize];
        for local in 0..part.mips {
            let m = part.layout.mips[local as usize];
            for slice in 0..part.layout.desc.depth_or_array {
                let mut linear = Vec::new();
                for y in 0..m.height {
                    for x in 0..m.width {
                        let [r, g, b, a] = colour(part.first_mip + local, x, y);
                        linear.extend_from_slice(&[r, g, b + slice as u8, a]);
                    }
                }
                let row = m.width as usize * 4;
                part.layout
                    .tile(&mut out, local, slice, &linear, row, linear.len())
                    .unwrap();
            }
        }
        out
    }

    fn colour(mip: u32, x: u32, y: u32) -> [u8; 4] {
        [x as u8, y as u8, mip as u8 * 40, 255]
    }

    #[test]
    fn a_cube_level_is_the_whole_cube_again() {
        // 32x32 RGBA8 cube: mips 1 and 2 in the base, mip 0 streamed.
        let x = synthetic::cube(record(32, 32, 2, 1, 28, 1));
        let probe = Entry {
            id: 0,
            width: 32,
            height: 32,
            base_mips: 2,
            streamed_mips: 1,
            format: 28,
            depth: 6,
            shape: Shape::Cube,
            address: PAGE,
            span: 0,
            raw: [x, 1],
        };
        let layout = parts(&probe, Swizzle::SW_4KB_S).unwrap();
        assert_eq!(
            layout
                .iter()
                .map(|p| (p.first_mip, p.mips))
                .collect::<Vec<_>>(),
            [(1, 2), (0, 3)]
        );
        // The level holds mips 1 and 2 again, in other colours here.
        let level = tiled(&layout[1], |mip, x, y| {
            [y as u8, x as u8, mip as u8 * 40, 255]
        });
        let f = file(x, &[(tiled(&layout[0], colour), true), (level, true)]);
        let opened = TextureFile::open(f.path()).unwrap();
        let entry = opened.entries()[0];
        assert_eq!(entry.shape, Shape::Cube);
        let p = opened.plan(&entry).unwrap();
        assert!(p.complete);
        assert_eq!(p.mips(), 0..3);
        // Both mips from the level, the last part that holds them.
        let top = opened.decode(&entry, 0, 4).unwrap();
        assert_eq!(
            (top.width, top.rgba[..4].to_vec()),
            (32, vec![0, 0, 4, 255])
        );
        assert_eq!(top.rgba[4 * 5..4 * 5 + 4], [0, 5, 4, 255]);
        let lower = opened.decode(&entry, 1, 5).unwrap();
        assert_eq!(lower.rgba[4 * 5..4 * 5 + 4], [0, 5, 45, 255]);
        assert!(opened.decode(&entry, 0, 6).is_err());

        // Sizes as seen in a dump: a 256x256 BC7 cube with three streamed
        // levels takes 6, 12, 48 and 144 pages (132 filled up to 144).
        let big = Entry {
            width: 256,
            height: 256,
            base_mips: 6,
            streamed_mips: 3,
            format: 98,
            ..probe
        };
        let pages: Vec<u64> = parts(&big, Swizzle::SW_4KB_S)
            .unwrap()
            .iter()
            .map(|p| p.size / PAGE)
            .collect();
        assert_eq!(pages, [6, 12, 48, 144]);
    }

    /// A 64x64 RGBA8 cube whose record names the 64 KiB display mode
    /// (class 0): mips 1 to 6 in the base, mip 0 streamed.
    fn class_zero_cube() -> (u64, Entry) {
        let x = synthetic::cube(record(64, 64, 6, 1, 28, 0));
        let entry = Entry {
            id: 0,
            width: 64,
            height: 64,
            base_mips: 6,
            streamed_mips: 1,
            format: 28,
            depth: 6,
            shape: Shape::Cube,
            address: PAGE,
            span: 0,
            raw: [x, 1],
        };
        (x, entry)
    }

    /// A file holding [`class_zero_cube`] tiled with [`colour`] (each
    /// face's blue its number added), and the cube's id.
    pub(crate) fn cube_file() -> (tempfile::NamedTempFile, u64) {
        let (x, probe) = class_zero_cube();
        let layout = parts(&probe, Swizzle::SW_4KB_S).unwrap();
        let chunks: Vec<_> = layout.iter().map(|p| (tiled(p, colour), true)).collect();
        (file(x, &chunks), 0xABCD)
    }

    #[test]
    fn a_cube_is_tiled_in_4_kib_blocks_whatever_its_class() {
        let (x, probe) = class_zero_cube();
        let layout = parts(&probe, Swizzle::SW_4KB_S).unwrap();
        // The streamed part (the whole cube, 96 KiB of mip 0 alone) is
        // over 128 KiB, so padded to whole 64 KiB.
        assert!(layout[1].size > CUBE_UNPADDED && layout[1].size.is_multiple_of(64 << 10));
        assert!(layout[1].size - layout[1].layout.size < 64 << 10);
        let chunks: Vec<_> = layout.iter().map(|p| (tiled(p, colour), true)).collect();
        let f = file(x, &chunks);
        let opened = TextureFile::open(f.path()).unwrap();
        let entry = opened.entries()[0];
        let plan = opened.plan(&entry).unwrap();
        assert!(plan.complete);
        assert_eq!(plan.swizzle, Swizzle::SW_4KB_S);
        for mip in 0..7 {
            let image = opened.decode(&entry, mip, 2).unwrap();
            assert_eq!(image.width, 64 >> mip, "mip {mip}");
            assert_eq!(image.rgba[..4], [0, 0, mip as u8 * 40 + 2, 255], "mip {mip}");
        }
    }

    #[test]
    fn a_cube_mip_is_read_from_an_earlier_part_where_the_last_fails() {
        let (x, probe) = class_zero_cube();
        let layout = parts(&probe, Swizzle::SW_4KB_S).unwrap();
        let level = tiled(&layout[1], colour);
        let mut bytes = synthetic::file(&[synthetic::Texture {
            x,
            id: 0xABCD,
            parts: vec![(tiled(&layout[0], colour), true), (level.clone(), true)],
        }]);
        // Break the level's stream: its first block gets a type that
        // does not exist.
        let stream = synthetic::zlib_stored(&level);
        let at = bytes.windows(64).position(|w| w == &stream[..64]).unwrap();
        bytes[at + 2] = 0x07;
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(&bytes).unwrap();
        let opened = TextureFile::open(f.path()).unwrap();
        let entry = opened.entries()[0];
        assert!(opened.decode(&entry, 0, 0).is_err());
        let lower = opened.decode(&entry, 1, 0).unwrap();
        assert_eq!(lower.rgba[4 * 5..4 * 5 + 4], [5, 0, 40, 255]);
    }

    #[test]
    fn mips_of_base_and_streamed_parts_decode() {
        // 64x32 RGBA8: mips 2.. (16x8 down) in the base, 1 and 0 streamed.
        let x = record(64, 32, 3, 2, 28, 1);
        let mut probe = vg_game::ttpf::Entry {
            id: 0,
            width: 64,
            height: 32,
            base_mips: 3,
            streamed_mips: 2,
            format: 28,
            depth: 1,
            shape: Shape::Flat,
            address: PAGE,
            span: 0,
            raw: [x, 1],
        };
        let layout = parts(&probe, Swizzle::SW_4KB_S).unwrap();
        assert_eq!(layout.len(), 3);
        assert_eq!(
            layout
                .iter()
                .map(|p| (p.first_mip, p.mips))
                .collect::<Vec<_>>(),
            [(2, 3), (1, 1), (0, 1)]
        );
        probe.span = layout.iter().map(|p| p.size).sum();

        let chunks: Vec<_> = layout
            .iter()
            .enumerate()
            .map(|(i, p)| (tiled(p, colour), i != 1))
            .collect();
        let f = file(x, &chunks);
        let opened = TextureFile::open(f.path()).unwrap();
        assert_eq!(opened.entries().len(), 1);
        let entry = opened.entries()[0];
        assert_eq!((entry.id, entry.span), (0xABCD, probe.span));
        let p = opened.plan(&entry).unwrap();
        assert!(p.complete);
        assert_eq!(p.mips(), 0..5);
        assert_eq!(opened.chunks(&entry).len(), 3);

        for mip in 0..5 {
            let image = opened.decode(&entry, mip, 0).unwrap();
            let (w, h) = ((64u32 >> mip).max(1), (32u32 >> mip).max(1));
            assert_eq!((image.width, image.height), (w, h), "mip {mip}");
            for y in 0..h {
                for x in 0..w {
                    let at = ((y * w + x) * 4) as usize;
                    assert_eq!(
                        image.rgba[at..at + 4],
                        colour(mip, x, y),
                        "mip {mip} {x},{y}"
                    );
                }
            }
        }
        assert!(matches!(
            opened.decode(&entry, 5, 0),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            opened.decode(&entry, 0, 1),
            Err(Error::Unsupported(_))
        ));
    }

    /// The sizes of the parts of a 64x32 RGBA8 texture with a base of
    /// three mips and one streamed mip.
    fn part_sizes(x: u64) -> Vec<usize> {
        let probe = Entry {
            id: 0,
            width: 64,
            height: 32,
            base_mips: 3,
            streamed_mips: 1,
            format: 28,
            depth: 1,
            shape: Shape::Flat,
            address: PAGE,
            span: 0,
            raw: [x, 1],
        };
        parts(&probe, Swizzle::SW_4KB_S)
            .unwrap()
            .iter()
            .map(|p| p.size as usize)
            .collect()
    }

    #[test]
    fn parts_that_do_not_fit_the_chunks_keep_the_base_only_or_nothing() {
        let x = record(64, 32, 3, 1, 28, 1);
        let sizes = part_sizes(x);
        // The streamed mip's chunk is a page longer than the mip.
        let f = file(
            x,
            &[
                (vec![1; sizes[0]], false),
                (vec![2; sizes[1] + PAGE as usize], false),
            ],
        );
        let opened = TextureFile::open(f.path()).unwrap();
        let entry = opened.entries()[0];
        let p = opened.plan(&entry).unwrap();
        assert!(!p.complete);
        assert_eq!(p.mips(), 1..4);
        assert!(opened.decode(&entry, 1, 0).is_ok());
        assert!(matches!(
            opened.decode(&entry, 0, 0),
            Err(Error::Unsupported(_))
        ));

        // Base and mip in one chunk: the base ends inside it.
        let f = file(x, &[(vec![3; sizes[0] + sizes[1] + PAGE as usize], true)]);
        let opened = TextureFile::open(f.path()).unwrap();
        let entry = opened.entries()[0];
        assert!(matches!(opened.plan(&entry), Err(Error::Unsupported(_))));

        // A format with no reader.
        let unknown = Entry { format: 2, ..entry };
        assert!(matches!(opened.plan(&unknown), Err(Error::Unsupported(_))));
    }

    #[test]
    fn the_other_tiling_is_taken_where_the_first_does_not_fit() {
        // Bits 56-57 are 0 (64 KiB blocks), but the chunks are those of
        // 4 KiB blocks.
        let x = record(64, 32, 3, 1, 28, 0);
        let sizes = part_sizes(x);
        let f = file(x, &[(vec![1; sizes[0]], false), (vec![2; sizes[1]], true)]);
        let opened = TextureFile::open(f.path()).unwrap();
        let p = opened.plan(&opened.entries()[0]).unwrap();
        assert!(p.complete);
        assert_eq!(p.swizzle, Swizzle::SW_4KB_S);
    }

    #[test]
    fn reads_cross_chunk_borders() {
        let x = record(32, 32, 1, 0, 28, 1);
        let data: Vec<u8> = (0..PAGE as usize).map(|i| (i % 251) as u8).collect();
        let f = file(x, &[(data.clone(), true)]);
        let opened = TextureFile::open(f.path()).unwrap();
        // The second half of the directory page and the first of the data.
        let got = opened.read(PAGE / 2, PAGE).unwrap();
        assert_eq!(got[PAGE as usize / 2..], data[..PAGE as usize / 2]);
        assert!(got[..PAGE as usize / 2].iter().all(|&b| b == 0));
    }
}

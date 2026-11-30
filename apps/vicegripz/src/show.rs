//! `list`, `info` and `stats`: text about files.

use std::path::Path;

use anyhow::{Context, Result, bail};
use vg_content::shaders::{SEARCH_LIMIT, ShaderFile};
use vg_content::textures::TextureFile;
use vg_content::{Kind, archive, pixels, stats};
use vg_game::ttpf::{Codec, Entry, Shape};

pub(crate) fn kind(file: &Path) -> Result<Kind> {
    Kind::of_file(file).with_context(|| format!("reading {}", file.display()))
}

fn shape(entry: &Entry) -> String {
    match entry.shape {
        Shape::Flat => "2D".into(),
        Shape::Cube => "cube".into(),
        Shape::Volume => format!("3D x{}", entry.depth),
        Shape::Array => format!("array x{}", entry.depth),
        Shape::Other(n) => format!("shape {n}"),
    }
}

/// What can be read of an entry, in a few words.
pub(crate) fn readable(file: &TextureFile, entry: &Entry) -> String {
    match file.plan(entry) {
        Ok(plan) if plan.complete => "every mip".into(),
        Ok(plan) => format!(
            "mips {}.. only (layout of the rest not known)",
            plan.mips().start
        ),
        Err(e) => format!("not read: {e}"),
    }
}

fn codec(codec: Codec) -> String {
    match codec {
        Codec::Stored => "stored".into(),
        Codec::Zlib => "zlib".into(),
        Codec::BcPack(bc) => format!("BCPack BC{bc}"),
        Codec::Both(bc) => format!("zlib + BCPack BC{bc}"),
    }
}

pub(crate) fn entry_line(file: &TextureFile, index: usize, e: &Entry) -> String {
    format!(
        "{index:>7}  {:016x}  {:>5}x{:<5} {:<19} {:<9} mips {}+{}  {:>9} B  {}",
        e.id,
        e.width,
        e.height,
        pixels::format_name(e.format),
        shape(e),
        e.base_mips,
        e.streamed_mips,
        e.span,
        readable(file, e)
    )
}

fn list_textures(file: &Path, limit: usize) -> Result<()> {
    let opened = TextureFile::open(file)?;
    let entries = opened.entries();
    println!(
        "  index  id                size        format              shape     mips base+streamed, bytes unpacked, readable"
    );
    for (index, e) in entries.iter().enumerate().take(limit) {
        println!("{}", entry_line(&opened, index, e));
    }
    if entries.len() > limit {
        println!("... {} more", entries.len() - limit);
    }
    Ok(())
}

fn list_shaders(file: &Path, limit: usize, stages: bool, search: bool) -> Result<()> {
    let size = std::fs::metadata(file)?.len();
    if size > SEARCH_LIMIT && !search {
        bail!(
            "{}: an archive whose table of contents is not readable (see `info`); it is {size} B, pass --search to read all of it for shader records",
            file.display()
        );
    }
    let opened = ShaderFile::open(file)?;
    let programs = opened.programs();
    if programs.is_empty() {
        bail!(
            "{}: an archive whose table of contents is not readable (see `info`), and no shader records in it",
            file.display()
        );
    }
    println!(
        "  index  offset      type   packed  container  name{}",
        if stages { ", stages" } else { "" }
    );
    for (index, p) in programs.iter().enumerate().take(limit) {
        let stages = match stages.then(|| opened.stages(p)) {
            Some(Ok(list)) => format!("  {list:?}"),
            Some(Err(e)) => format!("  ({e})"),
            None => String::new(),
        };
        println!(
            "{index:>7}  {:#010x}  {:#04x}  {:>7}  {:>9}  {}{stages}",
            p.offset,
            p.kind,
            p.packed,
            p.unpacked,
            p.name.as_deref().unwrap_or("(no name)")
        );
    }
    if programs.len() > limit {
        println!("... {} more", programs.len() - limit);
    }
    Ok(())
}

pub struct ListOptions {
    pub limit: usize,
    pub kind: Option<String>,
    pub streams: Option<String>,
    pub shaders: bool,
    pub stages: bool,
    pub search: bool,
    pub cache: Option<std::path::PathBuf>,
}

fn list_archive(file: &Path, o: &ListOptions) -> Result<()> {
    if o.shaders {
        return list_shaders(file, o.limit, o.stages, o.search);
    }
    let cache = crate::items::cache(o.cache.as_deref())?;
    match &o.streams {
        Some(bank) => crate::items::list_streams(file, &cache, bank),
        None => crate::items::list(file, &cache, o.limit, o.kind.as_deref()),
    }
}

pub fn list(file: &Path, options: &ListOptions) -> Result<()> {
    match kind(file)? {
        Kind::Textures => list_textures(file, options.limit),
        Kind::Archive => list_archive(file, options),
        Kind::Other => bail!("{}: not a kind of file this viewer reads", file.display()),
    }
}

fn info_textures(file: &Path) -> Result<()> {
    let opened = TextureFile::open(file)?;
    let container = opened.container();
    let size = std::fs::metadata(file)?.len();
    println!("texture database (RDS5), {size} B");
    println!(
        "  address space    {} B unpacked, header tag {:#04x}",
        container.unpacked, container.tag
    );
    println!("  chunks           {}", container.chunks.len());
    let mut stats = stats::TextureStats::default();
    stats.add(&opened);
    for (c, n) in &stats.codecs {
        println!(
            "    {:<16} {:>8} chunks, {:>12} B packed",
            codec(*c),
            n.count,
            n.bytes
        );
    }
    let directory = opened.directory();
    println!(
        "  directory        ETPF version {:#x}, {} textures, {} B after the ids not decoded",
        directory.version,
        directory.entries.len(),
        directory.undecoded
    );
    print_texture_stats(&stats);
    Ok(())
}

fn print_texture_stats(stats: &stats::TextureStats) {
    println!("  textures         {}", stats.entries);
    for (format, n) in &stats.formats {
        println!(
            "    {:<19} {:>8}, {:>13} B unpacked",
            pixels::format_name(*format),
            n.count,
            n.bytes
        );
    }
    for (shape, n) in &stats.shapes {
        println!("    {:<19} {n:>8}", format!("{shape:?}"));
    }
    println!("  every mip placed {}", stats.complete);
    println!("  base only        {}", stats.base_only);
    for (reason, n) in &stats.unreadable {
        println!("  not read         {n}: {reason}");
    }
}

fn info_archive(file: &Path, cache: Option<&Path>) -> Result<()> {
    let info = archive::info(file)?;
    let h = &info.header;
    println!("archive (RPF9), {} B", info.size);
    println!("  payloads start   {:#x}", h.data_start);
    println!(
        "  last section     {:#x}: {} records of {} B (size fits: {})",
        h.last_section,
        h.count,
        8 + u32::from(h.extra),
        h.last_section_fits()
    );
    println!("  +0x0c            {:#x}", h.unknown_size);
    println!("  +0x10            {:#018x}", h.id);
    println!(
        "  +0x18, +0x1c     {:#x}, {:#x}",
        h.constants[0], h.constants[1]
    );
    println!("  +0x20            {}", h.flags);
    println!("  +0x28            {:#010x}", h.scheme);
    println!(
        "  table of contents {} B: {:.3} bits of entropy per byte, {} repeated 16-byte blocks, {} runs of text",
        info.table_bytes, info.table.entropy, info.table.repeated_blocks, info.table.text_runs
    );
    if info.table_is_noise {
        println!(
            "  The table of contents is not plain (encrypted): entries cannot be listed by name."
        );
        println!(
            "  Its payloads are found by what marks them: `scan`, then `list` (`list --shaders` for shader records)."
        );
    } else {
        println!(
            "  The table of contents does not read as noise; this viewer has no reader for it."
        );
    }
    let cache = crate::items::cache(cache)?;
    match vg_content::scan::load(&cache, file)? {
        Some(index) => crate::items::print_summary(&index),
        None => println!("  not scanned yet"),
    }
    Ok(())
}

pub fn info(file: &Path, cache: Option<&Path>) -> Result<()> {
    println!("{}", file.display());
    match kind(file)? {
        Kind::Textures => info_textures(file),
        Kind::Archive => info_archive(file, cache),
        Kind::Other => {
            println!(
                "not a kind of file this viewer reads ({} B)",
                std::fs::metadata(file)?.len()
            );
            Ok(())
        }
    }
}

pub fn stats(dir: &Path) -> Result<()> {
    let stats = stats::gather(dir).with_context(|| format!("reading {}", dir.display()))?;
    println!("{}", dir.display());
    for (kind, n) in &stats.kinds {
        let name = match kind {
            Kind::Textures => "texture databases",
            Kind::Archive => "archives",
            Kind::Other => "other files",
        };
        println!("  {name:<18} {:>6} files, {:>15} B", n.count, n.bytes);
    }
    println!(
        "  archives with a table of contents that is not plain: {} ({} B of tables)",
        stats.archives.noise_tables, stats.archives.table_bytes
    );
    for (c, n) in &stats.textures.codecs {
        println!(
            "  chunks {:<16} {:>8}, {:>13} B packed",
            codec(*c),
            n.count,
            n.bytes
        );
    }
    print_texture_stats(&stats.textures);
    for (path, e) in &stats.errors {
        println!("  could not read {}: {e}", path.display());
    }
    Ok(())
}

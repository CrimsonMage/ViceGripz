//! `export`: one entry to a file outside the repository.

use std::io::BufWriter;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use vg_content::Kind;
use vg_content::pixels::Image;
use vg_content::shaders::ShaderFile;
use vg_content::textures::TextureFile;

/// Writes `image` as an 8-bit RGBA PNG.
pub(crate) fn write_png(out: &Path, image: &Image) -> Result<()> {
    let file = std::fs::File::create(out).with_context(|| format!("creating {}", out.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&image.rgba)?;
    Ok(writer.finish()?)
}

/// An entry given as its number, or as an id of 16 hex digits.
fn texture_index(file: &TextureFile, entry: &str) -> Result<usize> {
    let entries = file.entries();
    let by_id = (entry.len() == 16)
        .then(|| u64::from_str_radix(entry, 16).ok())
        .flatten()
        .and_then(|id| entries.iter().position(|e| e.id == id));
    let index = match by_id {
        Some(index) => index,
        None => entry
            .parse()
            .map_err(|_| anyhow!("no entry {entry:?}: give its number or its id"))?,
    };
    if index >= entries.len() {
        bail!("no entry {index}: the file has {}", entries.len());
    }
    Ok(index)
}

/// Every mip in one picture: the largest at the left, the others in a
/// column beside it.
fn sheet(mips: &[Image]) -> Image {
    let Some(first) = mips.first() else {
        return Image {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
    };
    let rest = &mips[1..];
    let width = first.width + rest.iter().map(|m| m.width).max().unwrap_or(0);
    let height = first.height.max(rest.iter().map(|m| m.height).sum());
    let mut out = Image {
        width,
        height,
        rgba: vec![0; (width * height * 4) as usize],
    };
    let mut y = 0;
    for (i, mip) in mips.iter().enumerate() {
        let x = if i == 0 { 0 } else { first.width };
        blit(&mut out, mip, x, y);
        y += if i == 0 { 0 } else { mip.height };
    }
    out
}

fn blit(to: &mut Image, from: &Image, x: u32, y: u32) {
    let row = from.width as usize * 4;
    for (line, pixels) in from.rgba.chunks_exact(row.max(1)).enumerate() {
        let at = ((y as usize + line) * to.width as usize + x as usize) * 4;
        to.rgba[at..at + row].copy_from_slice(pixels);
    }
}

pub struct TextureOptions {
    pub mip: Option<u32>,
    pub slice: u32,
    pub opaque: bool,
    pub sheet: bool,
}

fn texture(file: &Path, entry: &str, out: &Path, options: &TextureOptions) -> Result<()> {
    if out.extension().and_then(|e| e.to_str()) != Some("png") {
        bail!("a texture is written as .png");
    }
    let opened = TextureFile::open(file)?;
    let index = texture_index(&opened, entry)?;
    let e = &opened.entries()[index];
    let readable = opened.plan(e)?.mips();
    let wanted = match options.mip {
        Some(mip) => mip..mip + 1,
        None if options.sheet => readable.clone(),
        None => readable.start..readable.start + 1,
    };
    let mips = wanted
        .clone()
        .map(|mip| opened.decode(e, mip, options.slice))
        .collect::<Result<Vec<_>, _>>()?;
    let mut image = sheet(&mips);
    if options.opaque {
        image.rgba.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
    write_png(out, &image)?;
    println!("{}", crate::show::entry_line(&opened, index, e));
    println!(
        "mips {wanted:?}, slice {}: {}x{} -> {}",
        options.slice,
        image.width,
        image.height,
        out.display()
    );
    Ok(())
}

fn shader(file: &Path, entry: &str, out: &Path) -> Result<()> {
    if out.extension().and_then(|e| e.to_str()) != Some("txt") {
        bail!("a shader record is written as .txt");
    }
    let opened = ShaderFile::open(file)?;
    let programs = opened.programs();
    let by_name = programs
        .iter()
        .position(|p| p.name.as_deref() == Some(entry));
    let index = match by_name {
        Some(index) => index,
        None => entry
            .parse()
            .map_err(|_| anyhow!("no shader record {entry:?}: give its number or its name"))?,
    };
    let program = programs
        .get(index)
        .ok_or_else(|| anyhow!("no shader record {index}: the file has {}", programs.len()))?;
    let text = opened.describe(program, true)?;
    std::fs::write(out, &text).with_context(|| format!("writing {}", out.display()))?;
    println!("{} lines -> {}", text.lines().count(), out.display());
    Ok(())
}

pub struct Options {
    pub texture: TextureOptions,
    /// Archive: a stream of an audio bank.
    pub stream: Option<usize>,
    /// Archive: the entry is a shader record.
    pub shader: bool,
    pub cache: Option<std::path::PathBuf>,
    /// Archive: the folder of the texture databases, for a model's
    /// picture.
    pub textures: Option<std::path::PathBuf>,
}

pub fn run(file: &Path, entry: &str, out: &Path, options: &Options) -> Result<()> {
    vg_content::ensure_outside_repo(out)?;
    match crate::show::kind(file)? {
        Kind::Textures => texture(file, entry, out, &options.texture),
        Kind::Archive if options.shader => shader(file, entry, out),
        Kind::Archive => {
            let cache = crate::items::cache(options.cache.as_deref())?;
            crate::items::export(file, &cache, entry, options.stream, out, options.textures.as_deref())
        }
        Kind::Other => bail!("{}: not a kind of file this viewer reads", file.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, value: u8) -> Image {
        Image {
            width,
            height,
            rgba: vec![value; (width * height * 4) as usize],
        }
    }

    #[test]
    fn a_sheet_holds_every_mip_beside_the_first() {
        let mips = [solid(4, 4, 1), solid(2, 2, 2), solid(1, 1, 3)];
        let s = sheet(&mips);
        assert_eq!((s.width, s.height), (6, 4));
        let at = |x: usize, y: usize| s.rgba[(y * 6 + x) * 4];
        assert_eq!((at(0, 0), at(3, 3)), (1, 1));
        assert_eq!((at(4, 0), at(5, 1)), (2, 2));
        assert_eq!((at(4, 2), at(5, 2), at(4, 3)), (3, 0, 0));
        assert_eq!(sheet(&mips[..1]).rgba, mips[0].rgba);
        assert_eq!(sheet(&[]).rgba.len(), 0);
    }
}

//! `cache-textures`: fills the cache of decoded textures
//! (`vg_content::bccache`) for every texture database under a dump's
//! folder at once: each part packed with BCPack of the flat 2D textures
//! the window uploads as plain blocks, decoded and kept, so the window
//! never unpacks one. The window fills the same cache as it goes; this
//! does it ahead, side by side on a bounded number of threads. Parts
//! kept already are passed over, so a fill that is stopped goes on.

use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use vg_content::textures::Library;

/// Bytes as MiB or GiB, for the lines printed.
fn size(bytes: u64) -> String {
    if bytes >= 1 << 30 { format!("{:.2} GiB", bytes as f64 / f64::from(1u32 << 30)) } else { format!("{:.1} MiB", bytes as f64 / f64::from(1u32 << 20)) }
}

/// Fills the cache under `cache` for the databases under `dir`, on
/// `threads` threads per database.
pub fn run(dir: &Path, cache: &Path, threads: usize) -> Result<()> {
    vg_content::ensure_outside_repo(cache)?;
    let (library, failed) = Library::open(dir)?;
    let library = library.with_decoded_cache(cache);
    let started = Instant::now();
    let (mut parts, mut bytes, mut kept) = (0usize, 0u64, 0u64);
    for file in library.files() {
        let at = Instant::now();
        let (written, decoded) = file.fill_decoded(threads, &|_| {})?;
        let held = file.decoded_cache().map_or(0, vg_content::bccache::BcCache::bytes);
        (parts, bytes, kept) = (parts + written, bytes + decoded, kept + held);
        println!("{}: {written} parts, {} decoded in {:.1} s; its cache holds {}", file.path().display(), size(decoded), at.elapsed().as_secs_f64(), size(held));
    }
    println!(
        "{} databases ({failed} did not open): {parts} parts, {} decoded in {:.1} s; the caches hold {} under {}",
        library.files().len(),
        size(bytes),
        started.elapsed().as_secs_f64(),
        size(kept),
        cache.join(vg_content::bccache::FOLDER).display()
    );
    Ok(())
}

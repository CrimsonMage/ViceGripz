//! A moving capture for the self-test, to find what a flight shows
//! badly between frames (a level of detail that pops, a hole while a
//! finer stand-in streams in). With `VG_CAPTURE=<folder>` (outside the
//! repository), every `VG_CAPTURE_EVERY` frames (4 by default) the
//! window's picture is kept: a small grey copy (`frame-NNNNN.grey`: one
//! byte a pixel, an eighth of the side; the width and height in
//! `size.txt`) for comparing frames, and every tenth one also as a PNG.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use eframe::egui;

/// The side of the grey copies, as a share of the picture's.
const SHRINK: usize = 8;
/// Every how many kept frames one is also written as a PNG.
const PICTURE_EVERY: u64 = 10;

pub struct Capture {
    dir: PathBuf,
    every: u64,
    frame: u64,
    kept: Arc<AtomicU64>,
}

impl Capture {
    /// The capture asked for by the environment, if any (and only into a
    /// folder outside the repository).
    pub fn from_env() -> Option<Capture> {
        let dir = PathBuf::from(std::env::var_os("VG_CAPTURE")?);
        if vg_content::ensure_outside_repo(&dir).is_err() || std::fs::create_dir_all(&dir).is_err() {
            return None;
        }
        let every = std::env::var("VG_CAPTURE_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(4u64).max(1);
        Some(Capture { dir, every, frame: 0, kept: Arc::default() })
    }

    /// Called once a frame: asks for the picture every `every` frames.
    pub fn tick(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        if !self.frame.is_multiple_of(self.every) {
            return;
        }
        let (dir, kept) = (self.dir.clone(), Arc::clone(&self.kept));
        ctx.request_screenshot(move |image| {
            let n = kept.fetch_add(1, Ordering::Relaxed);
            let (width, height) = (image.size[0], image.size[1]);
            let rgba = image.as_raw();
            let grey = shrunk_grey(rgba, width, height);
            let _ = std::fs::write(dir.join(format!("frame-{n:05}.grey")), &grey);
            if n == 0 {
                let _ = std::fs::write(dir.join("size.txt"), format!("{} {}\n", width / SHRINK, height / SHRINK));
            }
            if n.is_multiple_of(PICTURE_EVERY) {
                let picture = vg_content::pixels::Image { width: width as u32, height: height as u32, rgba: rgba.to_vec() };
                if let Err(e) = crate::export::write_png(&dir.join(format!("frame-{n:05}.png")), &picture) {
                    eprintln!("{e:#}");
                }
            }
        });
    }
}

/// The picture's brightness at an eighth of its side: the mean of each
/// 8 by 8 block.
fn shrunk_grey(rgba: &[u8], width: usize, height: usize) -> Vec<u8> {
    let (w, h) = (width / SHRINK, height / SHRINK);
    let mut out = Vec::with_capacity(w * h);
    for by in 0..h {
        for bx in 0..w {
            let mut sum = 0u32;
            for y in by * SHRINK..(by + 1) * SHRINK {
                for x in bx * SHRINK..(bx + 1) * SHRINK {
                    let p = &rgba[(y * width + x) * 4..][..3];
                    sum += u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
                }
            }
            out.push((sum / (3 * (SHRINK * SHRINK) as u32)) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_grey_copy_is_the_mean_of_blocks() {
        let (w, h) = (16, 8);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 8..16 {
                rgba[(y * w + x) * 4..][..3].copy_from_slice(&[90, 120, 150]);
            }
        }
        assert_eq!(super::shrunk_grey(&rgba, w, h), vec![0, 120]);
    }
}

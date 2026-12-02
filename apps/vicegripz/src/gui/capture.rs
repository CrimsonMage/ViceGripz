//! A moving capture for the self-test, to find what a flight shows
//! badly between frames (a level of detail that pops, a hole while a
//! finer stand-in streams in). With `VG_CAPTURE=<folder>` (outside the
//! repository), every `VG_CAPTURE_EVERY` frames (4 by default) the
//! window's picture is kept: a small grey copy (`frame-NNNNN.grey`: one
//! byte a pixel, an eighth of the side; the width and height in
//! `size.txt`) for comparing frames, and every tenth one also as a PNG.
//! With `VG_CAPTURE_BY_STEP`, pictures are taken by the steady flight's
//! steps instead of frames (every `VG_CAPTURE_EVERY` steps, named by the
//! step's number, and with `VG_CRUISE_WAIT` only once the region is
//! loaded), so that two runs along one path compare frame by frame.
//!
//! The pictures are shrunk and written on a thread of their own: written
//! on the window's thread, a PNG every thirtieth frame cost 130 to 150 ms
//! a time and was most of a flight's slowest hundredth of frames.
//!
//! The picture comes back from the GPU through a buffer mapped when the
//! GPU is done; the read-back (turning a padded copy into pixels, and
//! the copy handed to the writer) runs on whatever thread polls the
//! device then, which was the window's own (each frame's submit and
//! timer poll). A poller thread polls the device every millisecond while
//! the capture runs, so the read-back happens there instead, and a
//! capture run's frames measure like a quiet run's.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use eframe::egui;

/// The side of the grey copies, as a share of the picture's.
const SHRINK: usize = 8;
/// Every how many kept frames one is also written as a PNG.
const PICTURE_EVERY: u64 = 10;

pub struct Capture {
    every: u64,
    frame: u64,
    kept: Arc<AtomicU64>,
    /// Keyed by the flight's steps; the last step taken a picture at.
    by_step: bool,
    last_step: Option<u64>,
    /// The pictures to write (their number, width, height, pixels), and
    /// the thread writing them.
    send: Option<Sender<Picture>>,
    writer: Option<JoinHandle<()>>,
    /// The thread that polls the device (started at the first tick that
    /// has the device), and its stop.
    poller: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

/// How often the poller looks whether the GPU is done with a picture.
const POLL_EVERY: std::time::Duration = std::time::Duration::from_millis(1);

/// Polls `device` until `stop`, so the GPU's callbacks (the pictures'
/// read-back among them) run on this thread.
fn poll(device: &eframe::egui_wgpu::wgpu::Device, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        let _ = device.poll(eframe::egui_wgpu::wgpu::PollType::Poll);
        std::thread::sleep(POLL_EVERY);
    }
}

/// A picture taken: its number, width and height, and RGBA pixels.
type Picture = (u64, usize, usize, Vec<u8>);

impl Drop for Capture {
    /// Every picture taken is written before the window goes.
    fn drop(&mut self) {
        if let Some((stop, poller)) = self.poller.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = poller.join();
        }
        self.send = None;
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// Writes the pictures that come into `dir` (the grey copy, and for every
/// [`PICTURE_EVERY`]th a PNG) until the sender goes.
fn write_pictures(dir: PathBuf, pictures: std::sync::mpsc::Receiver<Picture>) {
    let mut first = true;
    for (n, width, height, rgba) in pictures {
        let grey = shrunk_grey(&rgba, width, height);
        let _ = std::fs::write(dir.join(format!("frame-{n:05}.grey")), &grey);
        if first {
            let _ = std::fs::write(dir.join("size.txt"), format!("{} {}\n", width / SHRINK, height / SHRINK));
            first = false;
        }
        if n.is_multiple_of(PICTURE_EVERY) {
            let picture = vg_content::pixels::Image { width: width as u32, height: height as u32, rgba };
            if let Err(e) = crate::export::write_png(&dir.join(format!("frame-{n:05}.png")), &picture) {
                eprintln!("{e:#}");
            }
        }
    }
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
        let by_step = std::env::var_os("VG_CAPTURE_BY_STEP").is_some();
        let (send, pictures) = channel();
        let writer = std::thread::Builder::new().name("capture".into()).spawn(move || {
            crate::gui::background::lower_priority();
            write_pictures(dir, pictures);
        }).ok()?;
        Some(Capture { every, frame: 0, kept: Arc::default(), by_step, last_step: None, send: Some(send), writer: Some(writer), poller: None })
    }

    /// Starts the poller for `device`, once.
    fn start_poller(&mut self, device: Option<&eframe::egui_wgpu::wgpu::Device>) {
        let Some(device) = device.filter(|_| self.poller.is_none()).cloned() else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        if let Ok(thread) = std::thread::Builder::new().name("capture poll".into()).spawn(move || poll(&device, &flag)) {
            self.poller = Some((stop, thread));
        }
    }

    /// Called once a frame (with the window's device, to poll it off
    /// the window's thread): asks for the picture every `every` frames.
    pub fn tick(&mut self, ctx: &egui::Context, device: Option<&eframe::egui_wgpu::wgpu::Device>) {
        self.start_poller(device);
        self.frame += 1;
        let number = if self.by_step {
            let step = crate::gui::frames::CRUISE_STEPS.load(Ordering::Relaxed);
            let waiting = std::env::var_os("VG_CRUISE_WAIT").is_some() && !crate::gui::frames::REGION_IDLE.load(Ordering::Relaxed);
            if step == 0 || !step.is_multiple_of(self.every) || self.last_step == Some(step) || waiting {
                return;
            }
            self.last_step = Some(step);
            Some(step / self.every)
        } else {
            if !self.frame.is_multiple_of(self.every) {
                return;
            }
            None
        };
        let (Some(send), kept) = (self.send.clone(), Arc::clone(&self.kept)) else {
            return;
        };
        ctx.request_screenshot(move |image| {
            let taken = kept.fetch_add(1, Ordering::Relaxed);
            let _ = send.send((number.unwrap_or(taken), image.resolution()[0], image.resolution()[1], image.as_raw().to_vec()));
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

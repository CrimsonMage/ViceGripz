//! Pictures taken along the self-test (`--smoke ...,snap:<name>,...`):
//! several from one launch, so a set of pictures costs one start of the
//! viewer. A view's step `snap:<name>` holds its next steps with the name
//! (its `snap` field) once it is idle; the window takes the picture after
//! a few frames and lets the view go on (`App::snap_wanted`,
//! `App::snap_written`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;

/// The name a step `snap:<name>` asks a picture for.
pub fn name(step: &str) -> Option<&str> {
    step.strip_prefix("snap:")
}

/// The file a name stands for: beside `beside` (the `--screenshot`
/// picture) unless it names a folder, `.png` unless it has an extension.
pub fn file(name: &str, beside: Option<&Path>) -> PathBuf {
    let mut out = PathBuf::from(name);
    if out.extension().is_none() {
        out.set_extension("png");
    }
    if out.components().count() > 1 {
        return out;
    }
    match beside.and_then(Path::parent) {
        Some(folder) => folder.join(out),
        None => out,
    }
}

/// A picture being taken.
pub struct Snapping {
    out: PathBuf,
    frames: u32,
    asked: bool,
    done: Arc<AtomicBool>,
}

impl Snapping {
    /// Starts taking a picture into `out`.
    pub fn new(out: PathBuf) -> Self {
        Self { out, frames: 0, asked: false, done: Arc::default() }
    }

    /// One frame of taking it: asks for the picture after `settle`
    /// frames; whether it is written.
    pub fn tick(&mut self, ctx: &egui::Context, settle: u32) -> bool {
        if self.done.load(Ordering::Acquire) {
            return true;
        }
        ctx.request_repaint();
        self.frames += 1;
        if self.asked || self.frames <= settle {
            return false;
        }
        self.asked = true;
        let (out, done) = (self.out.clone(), Arc::clone(&self.done));
        ctx.request_screenshot(move |image| {
            let picture = vg_content::pixels::Image {
                width: image.resolution()[0] as u32,
                height: image.resolution()[1] as u32,
                rgba: image.as_raw().to_vec(),
            };
            match crate::export::write_png(&out, &picture) {
                Ok(()) => println!("picture {}", out.display()),
                Err(e) => eprintln!("{e:#}"),
            }
            done.store(true, Ordering::Release);
        });
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_name_goes_beside_the_screenshot_as_png() {
        let beside = Path::new("/tmp/shots/main.png");
        assert_eq!(file("fb1-front", Some(beside)), PathBuf::from("/tmp/shots/fb1-front.png"));
        assert_eq!(file("/x/y.png", Some(beside)), PathBuf::from("/x/y.png"));
        assert_eq!(file("a.png", None), PathBuf::from("a.png"));
        assert_eq!(name("snap:front"), Some("front"));
        assert_eq!(name("wire"), None);
    }
}

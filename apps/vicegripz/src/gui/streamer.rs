//! A 3D view's streamer: the larger mips of its textures, read on a few
//! threads of their own as the GPU asks for them (`gpu/stream.rs`) and
//! handed back. The view pumps it each frame ([`Streamer::pump`]): the
//! GPU's new requests go to the threads, what they read goes to the GPU.
//! The threads end when the streamer is dropped.

use std::ops::Range;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui;

use super::gpu::Gpu;
use super::gpu::upload::PlainMip;

/// Reads the mips of `levels` of a texture.
pub type Fetch = Arc<dyn Fn(u64, Range<u32>) -> Result<Vec<PlainMip>, String> + Send + Sync>;

/// Threads a streamer reads on.
const THREADS: usize = 3;

/// A request: a texture's id and the levels asked for.
type Request = (u64, Range<u32>);
/// What a request read.
type Answer = (u64, Range<u32>, Result<Vec<PlainMip>, String>);

/// The threads and the ways to and from them.
pub struct Streamer {
    requests: Sender<Request>,
    answers: Receiver<Answer>,
}

impl Streamer {
    /// A streamer reading with `fetch`; `ctx` is woken when something is
    /// read.
    pub fn new(fetch: Fetch, ctx: &egui::Context) -> Streamer {
        let (requests, asked) = channel::<Request>();
        let (answer, answers) = channel::<Answer>();
        let asked = Arc::new(Mutex::new(asked));
        for _ in 0..THREADS {
            let (asked, answer, fetch, ctx) = (Arc::clone(&asked), answer.clone(), Arc::clone(&fetch), ctx.clone());
            std::thread::spawn(move || {
                crate::gui::background::lower_priority();
                loop {
                    let next = asked.lock().map_err(|_| ()).and_then(|a| a.recv().map_err(|_| ()));
                    let Ok((id, levels)) = next else {
                        break;
                    };
                    let read = fetch(id, levels.clone());
                    if answer.send((id, levels, read)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Streamer { requests, answers }
    }

    /// Hands the GPU's new requests to the threads and what they read to
    /// the GPU.
    pub fn pump(&self, gpu: &mut Gpu) {
        for request in gpu.take_requests() {
            let _ = self.requests.send(request);
        }
        while let Ok((id, levels, read)) = self.answers.try_recv() {
            gpu.add_mips(id, levels, read.ok());
        }
    }
}

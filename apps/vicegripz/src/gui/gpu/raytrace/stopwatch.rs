//! The GPU's time for the passes ray tracing replaces or adds: the shadow
//! cascades, the acceleration structures' builds and the trace. Each is
//! a pair of timestamps written between passes in a timed frame (one
//! frame at a time, read back a frame or more later, as `timer.rs`), and
//! their averages are written to standard error every two seconds, so a
//! measurement is many frames, not one.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui_wgpu::wgpu;

/// What is timed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    /// The sun's shadow cascades' passes.
    Cascades = 0,
    /// The bottom- and top-level structures' builds.
    Structures = 1,
    /// The ray-traced shadows' compute pass.
    Trace = 2,
}

const SPANS: usize = 3;
const STAMPS: u32 = 2 * SPANS as u32;
const BYTES: u64 = 8 * STAMPS as u64;
/// How often the averages are written.
const REPORT_EVERY: Duration = Duration::from_secs(2);

/// The read-back buffer is free, a frame is being recorded, a copy waits
/// to be read, or it is being read.
const IDLE: u8 = 0;
const RECORDING: u8 = 1;
const COPIED: u8 = 2;
const READING: u8 = 3;

/// Sums of the spans' times since the last report.
struct Totals {
    nanoseconds: [f64; SPANS],
    frames: u32,
    since: Instant,
}

pub struct Stopwatch {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    state: Arc<AtomicU8>,
    totals: Arc<Mutex<Totals>>,
    /// What the frame traced against, as last noted (reported with the
    /// times): the fields of a [`Tally`] in order.
    scene: Arc<[AtomicU64; TALLY]>,
    /// Nanoseconds a tick.
    period: f32,
}

impl Stopwatch {
    /// A stopwatch, if the device can write timestamps between passes.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Stopwatch> {
        if !device.features().contains(super::super::timer::features()) {
            return None;
        }
        let buffer = |label: &str, usage: wgpu::BufferUsages| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: BYTES, usage, mapped_at_creation: false });
        Some(Stopwatch {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("ray spans"), ty: wgpu::QueryType::Timestamp, count: STAMPS }),
            resolved: buffer("ray spans", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            readback: buffer("ray spans read", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            state: Arc::new(AtomicU8::new(IDLE)),
            totals: Arc::new(Mutex::new(Totals { nanoseconds: [0.0; SPANS], frames: 0, since: Instant::now() })),
            scene: Arc::new(std::array::from_fn(|_| AtomicU64::new(0))),
            period: queue.get_timestamp_period(),
        })
    }

    /// Before the frame's passes: times this frame if the last is read.
    pub fn begin(&self) {
        let _ = self.state.compare_exchange(IDLE, RECORDING, Ordering::AcqRel, Ordering::Acquire);
    }

    /// The start (`end` false) or end of `span`, in a timed frame. Every
    /// span's two stamps are written each timed frame (side by side for
    /// a span that did not run).
    pub fn stamp(&self, encoder: &mut wgpu::CommandEncoder, span: Span, end: bool) {
        if self.state.load(Ordering::Acquire) == RECORDING {
            encoder.write_timestamp(&self.queries, 2 * span as u32 + u32::from(end));
        }
    }

    /// What the frame traced against.
    pub fn note(&self, tally: Tally) {
        for (slot, value) in self.scene.iter().zip(tally.fields()) {
            slot.store(value, Ordering::Relaxed);
        }
    }

    /// After the frame's passes: the stamps copied out for reading.
    pub fn end(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.state.load(Ordering::Acquire) != RECORDING {
            return;
        }
        encoder.resolve_query_set(&self.queries, 0..STAMPS, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.readback, 0, BYTES);
        self.state.store(COPIED, Ordering::Release);
    }

    /// Asks for the last timed frame's stamps (at the next frame); they
    /// are added to the totals when they arrive.
    pub fn collect(&self) {
        if self.state.compare_exchange(COPIED, READING, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return;
        }
        let (buffer, state, totals, scene, period) = (self.readback.clone(), Arc::clone(&self.state), Arc::clone(&self.totals), Arc::clone(&self.scene), f64::from(self.period));
        self.readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            if result.is_ok() {
                let spans = buffer.slice(..).get_mapped_range().ok().map(|bytes| {
                    let word = |k: usize| u64::from_le_bytes(std::array::from_fn(|i| bytes[8 * k + i]));
                    std::array::from_fn::<f64, SPANS, _>(|span| word(2 * span + 1).saturating_sub(word(2 * span)) as f64 * period)
                });
                buffer.unmap();
                if let (Some(spans), Ok(mut totals)) = (spans, totals.lock()) {
                    add(&mut totals, spans, Tally::from_fields(std::array::from_fn(|k| scene[k].load(Ordering::Relaxed))));
                }
            }
            state.store(IDLE, Ordering::Release);
        });
    }
}

/// How many fields a [`Tally`] has.
const TALLY: usize = 5;

/// What a frame traced against, and how far the structures have come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// Placements in the top level.
    pub placed: u64,
    /// Placements the frame draws (of every model, built or not).
    pub drawn: u64,
    /// Models with a bottom level.
    pub built: u64,
    /// Models waiting for one.
    pub waiting: u64,
    /// Triangles in the bottom levels.
    pub triangles: u64,
}

impl Tally {
    fn fields(self) -> [u64; TALLY] {
        [self.placed, self.drawn, self.built, self.waiting, self.triangles]
    }

    fn from_fields([placed, drawn, built, waiting, triangles]: [u64; TALLY]) -> Tally {
        Tally { placed, drawn, built, waiting, triangles }
    }
}

/// Adds a frame's spans, and writes the averages (with what was traced
/// against) when it is time.
fn add(totals: &mut Totals, spans: [f64; SPANS], tally: Tally) {
    for (sum, span) in totals.nanoseconds.iter_mut().zip(spans) {
        *sum += span;
    }
    totals.frames += 1;
    if totals.since.elapsed() < REPORT_EVERY {
        return;
    }
    let ms = |span: Span| totals.nanoseconds[span as usize] / f64::from(totals.frames) / 1e6;
    eprintln!(
        "raytrace: GPU ms a frame over {} frames: cascades {:.3}, structures {:.3}, trace {:.3}; {} of {} drawn placements traced, {} models built ({:.2} M triangles), {} waiting",
        totals.frames,
        ms(Span::Cascades),
        ms(Span::Structures),
        ms(Span::Trace),
        tally.placed,
        tally.drawn,
        tally.built,
        tally.triangles as f64 / 1e6,
        tally.waiting
    );
    *totals = Totals { nanoseconds: [0.0; SPANS], frames: 0, since: Instant::now() };
}

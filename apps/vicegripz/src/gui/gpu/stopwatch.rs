//! The GPU's time between marks a frame's commands set (timestamps
//! written between passes, read back a frame or more later, as
//! `timer.rs`), summed per stretch and written to standard error every few
//! seconds as means, so a measurement is many frames: for the cost of
//! single passes (the atmosphere's: its air, its clouds, the water and the
//! sky).

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui_wgpu::wgpu;

/// How often the means are written.
const REPORT_EVERY: Duration = Duration::from_secs(5);
/// The read-back buffer is free, a copy waits to be read, or is being read.
const IDLE: u8 = 0;
const COPIED: u8 = 1;
const READING: u8 = 2;

/// Sums since the last report: nanoseconds per stretch, and frames.
#[derive(Default)]
struct Sums {
    nanoseconds: Vec<f64>,
    frames: u32,
}

/// A stopwatch over the stretches between `names.len() + 1` marks.
pub struct Stopwatch {
    /// What is timed (the report's first word) and each stretch's name.
    what: &'static str,
    names: &'static [&'static str],
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    state: Arc<AtomicU8>,
    sums: Arc<Mutex<Sums>>,
    since: Instant,
    /// Whether this frame's marks are written.
    timing: bool,
    /// Nanoseconds a tick.
    period: f32,
}

impl Stopwatch {
    /// A stopwatch for the stretches `names`, if the device can write
    /// timestamps between passes.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, what: &'static str, names: &'static [&'static str]) -> Option<Stopwatch> {
        if !device.features().contains(super::timer::features()) {
            return None;
        }
        let bytes = 8 * (names.len() as u64 + 1);
        let buffer = |label: &str, usage: wgpu::BufferUsages| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes, usage, mapped_at_creation: false });
        Some(Stopwatch {
            what,
            names,
            queries: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some(what), ty: wgpu::QueryType::Timestamp, count: names.len() as u32 + 1 }),
            resolved: buffer(what, wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            readback: buffer(what, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            state: Arc::new(AtomicU8::new(IDLE)),
            sums: Arc::new(Mutex::new(Sums { nanoseconds: vec![0.0; names.len()], frames: 0 })),
            since: Instant::now(),
            timing: false,
            period: queue.get_timestamp_period(),
        })
    }

    /// Mark `index` (0 the first): the first decides whether this frame is
    /// timed (one at a time is); the last copies the stamps out.
    pub fn mark(&mut self, encoder: &mut wgpu::CommandEncoder, index: usize) {
        if index == 0 {
            self.collect();
            self.timing = self.state.load(Ordering::Acquire) == IDLE;
        }
        if !self.timing {
            return;
        }
        encoder.write_timestamp(&self.queries, index as u32);
        let marks = self.names.len() as u32 + 1;
        if index as u32 + 1 == marks {
            encoder.resolve_query_set(&self.queries, 0..marks, &self.resolved, 0);
            encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.readback, 0, 8 * u64::from(marks));
            self.state.store(COPIED, Ordering::Release);
            self.timing = false;
        }
    }

    /// Asks for the last timed frame's stamps (its commands went at an
    /// earlier frame); writes the means when it is time.
    fn collect(&mut self) {
        self.report();
        if self.state.compare_exchange(COPIED, READING, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return;
        }
        let (buffer, state, sums, period, stretches) = (self.readback.clone(), Arc::clone(&self.state), Arc::clone(&self.sums), f64::from(self.period), self.names.len());
        self.readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            if result.is_ok() {
                let stamps: Option<Vec<u64>> = buffer.slice(..).get_mapped_range().ok().map(|bytes| bytes.chunks_exact(8).map(|word| u64::from_le_bytes(std::array::from_fn(|i| word[i]))).collect());
                buffer.unmap();
                if let (Some(stamps), Ok(mut sums)) = (stamps, sums.lock()) {
                    for k in 0..stretches {
                        sums.nanoseconds[k] += stamps[k + 1].saturating_sub(stamps[k]) as f64 * period;
                    }
                    sums.frames += 1;
                }
            }
            state.store(IDLE, Ordering::Release);
        });
    }

    /// Writes the means since the last report, every few seconds.
    fn report(&mut self) {
        if self.since.elapsed() < REPORT_EVERY {
            return;
        }
        self.since = Instant::now();
        let Ok(mut sums) = self.sums.lock() else {
            return;
        };
        if sums.frames == 0 {
            return;
        }
        let frames = f64::from(sums.frames);
        let parts: Vec<String> = self.names.iter().zip(&sums.nanoseconds).map(|(name, ns)| format!("{name} {:.3} ms", ns / frames / 1e6)).collect();
        eprintln!("{} GPU: {} (mean of {} frames)", self.what, parts.join(", "), sums.frames);
        sums.nanoseconds.iter_mut().for_each(|ns| *ns = 0.0);
        sums.frames = 0;
    }
}

//! The cost of the sprites: the GPU's time for their pass (timestamps at
//! the pass's start and end, read back a frame or more later, as
//! `timer.rs`) and the CPU's for sorting and packing their points, summed
//! and written to standard error every few seconds while sprites are
//! drawn, so a measurement is many frames.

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

/// Sums since the last report.
#[derive(Default)]
struct Sums {
    gpu_ns: f64,
    gpu_frames: u32,
    cpu: Duration,
    cpu_frames: u32,
    points: u64,
}

pub struct Clock {
    queries: Option<(wgpu::QuerySet, wgpu::Buffer, wgpu::Buffer)>,
    state: Arc<AtomicU8>,
    sums: Arc<Mutex<Sums>>,
    since: Instant,
    /// Nanoseconds a tick.
    period: f32,
}

impl Clock {
    /// A clock; its GPU half where the device writes timestamps.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Clock {
        let queries = device.features().contains(wgpu::Features::TIMESTAMP_QUERY).then(|| {
            let buffer = |label: &str, usage: wgpu::BufferUsages| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: 16, usage, mapped_at_creation: false });
            (
                device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("sprite time"), ty: wgpu::QueryType::Timestamp, count: 2 }),
                buffer("sprite time", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
                buffer("sprite time read", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            )
        });
        Clock { queries, state: Arc::new(AtomicU8::new(IDLE)), sums: Arc::new(Mutex::new(Sums::default())), since: Instant::now(), period: queue.get_timestamp_period() }
    }

    /// The pass's timestamp writes, if this frame's pass is timed.
    pub fn pass_writes(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let (queries, _, _) = self.queries.as_ref()?;
        (self.state.load(Ordering::Acquire) == IDLE).then_some(wgpu::RenderPassTimestampWrites { query_set: queries, beginning_of_pass_write_index: Some(0), end_of_pass_write_index: Some(1) })
    }

    /// After a timed pass: its stamps copied out for reading.
    pub fn after_pass(&self, encoder: &mut wgpu::CommandEncoder, timed: bool) {
        let Some((queries, resolved, readback)) = self.queries.as_ref().filter(|_| timed) else {
            return;
        };
        encoder.resolve_query_set(queries, 0..2, resolved, 0);
        encoder.copy_buffer_to_buffer(resolved, 0, readback, 0, 16);
        self.state.store(COPIED, Ordering::Release);
    }

    /// Asks for the last timed pass's stamps (once its commands went).
    pub fn collect(&self) {
        let Some((_, _, readback)) = &self.queries else {
            return;
        };
        if self.state.compare_exchange(COPIED, READING, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return;
        }
        let (buffer, state, sums, period) = (readback.clone(), Arc::clone(&self.state), Arc::clone(&self.sums), f64::from(self.period));
        readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            if result.is_ok() {
                let ticks = buffer.slice(..).get_mapped_range().ok().map(|bytes| {
                    let word = |k: usize| u64::from_le_bytes(std::array::from_fn(|i| bytes[8 * k + i]));
                    word(1).saturating_sub(word(0))
                });
                buffer.unmap();
                if let (Some(ticks), Ok(mut sums)) = (ticks, sums.lock()) {
                    sums.gpu_ns += ticks as f64 * period;
                    sums.gpu_frames += 1;
                }
            }
            state.store(IDLE, Ordering::Release);
        });
    }

    /// Adds a frame's CPU time for `points` points; writes the means when
    /// it is time.
    pub fn note(&mut self, cpu: Duration, points: usize) {
        let Ok(mut sums) = self.sums.lock() else {
            return;
        };
        sums.cpu += cpu;
        sums.cpu_frames += 1;
        sums.points += points as u64;
        if self.since.elapsed() < REPORT_EVERY {
            return;
        }
        let frames = sums.cpu_frames.max(1);
        let gpu = if sums.gpu_frames > 0 { format!("{:.3}", sums.gpu_ns / f64::from(sums.gpu_frames) / 1e6) } else { "-".into() };
        eprintln!(
            "particles: {} points a frame; GPU pass {gpu} ms ({} frames timed), CPU sort and pack {:.3} ms, over {frames} frames",
            sums.points / u64::from(frames),
            sums.gpu_frames,
            sums.cpu.as_secs_f64() * 1e3 / f64::from(frames)
        );
        *sums = Sums::default();
        self.since = Instant::now();
    }
}

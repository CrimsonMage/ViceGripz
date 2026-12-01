//! The GPU's own time for a view's passes: timestamps written before the
//! first and after the last of a frame's passes, read back a frame or
//! more later, and added to the frame times (`frames.rs`, the GPU
//! column). Frame intervals are held to the display's rate; this is what
//! the passes cost.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use eframe::egui_wgpu::wgpu;

/// The read-back buffer is free, holds a copy waiting to be read, or is
/// being read.
const IDLE: u8 = 0;
const COPIED: u8 = 1;
const READING: u8 = 2;

pub struct Timer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// Nanoseconds a tick.
    period: f32,
}

/// The features the timer needs.
pub fn features() -> wgpu::Features {
    wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
}

impl Timer {
    /// A timer, if the device can write timestamps between passes.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Timer> {
        if !device.features().contains(features()) {
            return None;
        }
        let buffer = |label: &str, usage: wgpu::BufferUsages| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: 16, usage, mapped_at_creation: false });
        Some(Timer {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("view time"), ty: wgpu::QueryType::Timestamp, count: 2 }),
            resolved: buffer("view time", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            readback: buffer("view time read", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            state: Arc::new(AtomicU8::new(IDLE)),
            period: queue.get_timestamp_period(),
        })
    }

    /// Before the frame's passes: whether this frame is timed (one frame
    /// at a time is).
    pub fn begin(&self, encoder: &mut wgpu::CommandEncoder) -> bool {
        let free = self.state.load(Ordering::Acquire) == IDLE;
        if free {
            encoder.write_timestamp(&self.queries, 0);
        }
        free
    }

    /// After the frame's passes, if it is timed.
    pub fn end(&self, encoder: &mut wgpu::CommandEncoder, timed: bool) {
        if !timed {
            return;
        }
        encoder.write_timestamp(&self.queries, 1);
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.readback, 0, 16);
        self.state.store(COPIED, Ordering::Release);
    }

    /// Asks for the last timed frame's times once its commands were
    /// submitted (at the next frame); they are noted when they arrive.
    pub fn collect(&self, device: &wgpu::Device) {
        let _ = device.poll(wgpu::PollType::Poll);
        if self.state.compare_exchange(COPIED, READING, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return;
        }
        let (buffer, state, period) = (self.readback.clone(), Arc::clone(&self.state), self.period);
        self.readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            if result.is_ok() {
                let ticks = buffer.slice(..).get_mapped_range().ok().map(|bytes| {
                    let word = |k: usize| u64::from_le_bytes(std::array::from_fn(|i| bytes[8 * k + i]));
                    word(1).saturating_sub(word(0))
                });
                buffer.unmap();
                if let Some(ticks) = ticks {
                    crate::gui::frames::gpu_time((ticks as f64 * f64::from(period) / 1000.0) as u64);
                }
            }
            state.store(IDLE, Ordering::Release);
        });
    }
}

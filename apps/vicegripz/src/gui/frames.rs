//! Frame times: how long each frame took from the one before, and what
//! of it the window's thread spent where (the window's own work,
//! choosing what is drawn, uploads to the GPU, drawing). A readout for
//! the status bar, and with `VG_FRAMES=<file>` a log of every frame and
//! the worst ones, written when the window closes (outside the
//! repository).
//!
//! The parts are told by counters any code on the window's thread adds
//! to ([`note`]); each frame takes and clears them. The GPU's time for
//! the 3D views' passes ([`gpu_time`]) arrives a frame or two late and
//! is noted against the frame it arrives in.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

/// Where a frame's time went, in microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Choose,
    Upload,
    Draw,
    Take,
}

static PARTS: [AtomicU64; 4] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static GPU: AtomicU64 = AtomicU64::new(0);
static UPLOADED: AtomicU64 = AtomicU64::new(0);
/// A steady flight of the self-test is on: its frames are the ones
/// measured.
pub static CRUISING: AtomicBool = AtomicBool::new(false);
/// Steps the steady flight has taken (`capture.rs` keys pictures by it
/// when frames are compared along one path).
pub static CRUISE_STEPS: AtomicU64 = AtomicU64::new(0);
/// The world view's region is wholly loaded (nothing loading or being
/// chosen).
pub static REGION_IDLE: AtomicBool = AtomicBool::new(false);

/// Adds the time since `since` to a part of this frame.
pub fn note(part: Part, since: Instant) {
    PARTS[part as usize].fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
}

/// Adds the GPU's time for a view's passes, in microseconds.
pub fn gpu_time(us: u64) {
    GPU.fetch_add(us, Ordering::Relaxed);
}

/// Adds bytes uploaded to the GPU this frame.
pub fn uploaded(bytes: usize) {
    UPLOADED.fetch_add(bytes as u64, Ordering::Relaxed);
}

/// One frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Record {
    /// From the start of the frame before, and the window's own work.
    pub interval_us: u64,
    pub ui_us: u64,
    /// Parts (of this frame's window work, and of the paint of the
    /// frame before, which runs after it).
    pub parts: [u64; 4],
    /// The GPU's time for the 3D views' passes that arrived this frame.
    pub gpu_us: u64,
    pub uploaded: u64,
    pub cruising: bool,
    /// The window thread's CPU time from the start of the frame before:
    /// its work, not its waits, so it compares builds even while other
    /// processes slow the machine.
    pub cpu_us: u64,
    /// The window thread's CPU time in the window's own work (`ui`); the
    /// rest of `cpu_us` is eframe's: laying out and painting the frame,
    /// the views' paint callbacks, submitting and presenting.
    pub ui_cpu_us: u64,
    /// eframe's measure of the frame before: from the start of its work
    /// to the end of its paint, less the wait for the surface's texture.
    pub busy_us: u64,
}

/// The calling thread's CPU time, in microseconds (0 where the system
/// does not tell).
fn thread_cpu_us() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
        t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000
    }
    #[cfg(not(target_os = "linux"))]
    {
        0
    }
}

/// Frames kept for the readout.
const KEPT: usize = 240;

#[derive(Default)]
pub struct Frames {
    last_start: Option<Instant>,
    started: Option<Instant>,
    /// The window thread's CPU time at the start of this frame and the
    /// one before.
    cpu_started: u64,
    cpu_last: Option<u64>,
    /// eframe's measure of the frame before ([`Record::busy_us`]).
    pub busy_us: u64,
    recent: std::collections::VecDeque<Record>,
    /// Every frame, if a log was asked for.
    all: Option<Vec<Record>>,
}

impl Frames {
    pub fn new() -> Frames {
        Frames { all: std::env::var_os("VG_FRAMES").map(|_| Vec::new()), ..Frames::default() }
    }

    /// At the start of a frame.
    pub fn begin(&mut self) {
        let now = Instant::now();
        self.started = Some(now);
        self.last_start = self.last_start.or(Some(now));
        self.cpu_started = thread_cpu_us();
        self.cpu_last = self.cpu_last.or(Some(self.cpu_started));
    }

    /// At the end of a frame's window work.
    pub fn end(&mut self) {
        let (Some(start), Some(last)) = (self.started, self.last_start) else {
            return;
        };
        let record = Record {
            interval_us: start.duration_since(last).as_micros() as u64,
            ui_us: start.elapsed().as_micros() as u64,
            parts: std::array::from_fn(|i| PARTS[i].swap(0, Ordering::Relaxed)),
            gpu_us: GPU.swap(0, Ordering::Relaxed),
            uploaded: UPLOADED.swap(0, Ordering::Relaxed),
            cruising: CRUISING.load(Ordering::Relaxed),
            cpu_us: self.cpu_started.saturating_sub(self.cpu_last.unwrap_or(self.cpu_started)),
            ui_cpu_us: thread_cpu_us().saturating_sub(self.cpu_started),
            busy_us: self.busy_us,
        };
        self.last_start = Some(start);
        self.cpu_last = Some(self.cpu_started);
        if self.recent.len() == KEPT {
            self.recent.pop_front();
        }
        self.recent.push_back(record);
        if let Some(all) = &mut self.all {
            all.push(record);
        }
    }

    /// The last frames' times in a line: percentiles of the interval and
    /// the worst window work.
    pub fn readout(&self) -> String {
        let mut times: Vec<u64> = self.recent.iter().map(|r| r.interval_us).collect();
        if times.is_empty() {
            return String::new();
        }
        let ui = self.recent.iter().map(|r| r.ui_us).max().unwrap_or(0);
        let [p50, p95, max] = percentiles(&mut times, [0.5, 0.95, 1.0]);
        format!("Frames: {:.1} / {:.1} / {:.1} ms (median, 95%, worst of {}); window work at most {:.1} ms.", ms(p50), ms(p95), ms(max), times.len(), ms(ui))
    }

    /// Writes the log, if one was asked for: every frame, then the
    /// percentiles of the frames of a steady flight (all if none) and
    /// the worst of them.
    pub fn write(&self) {
        let (Some(all), Some(path)) = (&self.all, std::env::var_os("VG_FRAMES")) else {
            return;
        };
        let path = std::path::PathBuf::from(path);
        if vg_content::ensure_outside_repo(&path).is_err() {
            return;
        }
        let _ = std::fs::write(&path, report(all));
    }
}

fn ms(us: u64) -> f64 {
    us as f64 / 1000.0
}

/// The values at the shares `at` of `values` sorted.
pub fn percentiles<const N: usize>(values: &mut [u64], at: [f64; N]) -> [u64; N] {
    values.sort_unstable();
    at.map(|share| values.get(((values.len().saturating_sub(1)) as f64 * share).round() as usize).copied().unwrap_or(0))
}

/// The log of frames as text.
pub fn report(all: &[Record]) -> String {
    let cruise: Vec<&Record> = all.iter().filter(|r| r.cruising).collect();
    let measured: Vec<&Record> = if cruise.is_empty() { all.iter().collect() } else { cruise };
    let mut times: Vec<u64> = measured.iter().map(|r| r.interval_us).collect();
    let [p50, p95, p99, max] = percentiles(&mut times, [0.5, 0.95, 0.99, 1.0]);
    let over = measured.iter().filter(|r| r.interval_us > 20_000).count();
    let mut out = format!(
        "frames {} (of {}): p50 {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, max {:.2} ms; over 20 ms: {over}\n",
        measured.len(),
        all.len(),
        ms(p50),
        ms(p95),
        ms(p99),
        ms(max)
    );
    let mut cpu: Vec<u64> = measured.iter().map(|r| r.cpu_us).collect();
    if cpu.iter().any(|&t| t > 0) {
        let mean = cpu.iter().sum::<u64>() / cpu.len().max(1) as u64;
        let [c50, c95] = percentiles(&mut cpu, [0.5, 0.95]);
        out += &format!("window thread CPU a frame: mean {:.2} ms, p50 {:.2} ms, p95 {:.2} ms\n", ms(mean), ms(c50), ms(c95));
        let n = measured.len().max(1) as u64;
        let ui = measured.iter().map(|r| r.ui_cpu_us).sum::<u64>() / n;
        let painted = measured.iter().map(|r| r.parts[1] + r.parts[2]).sum::<u64>() / n;
        out += &format!(
            "of which: window work {:.2} ms, the views' upload and draw {:.2} ms, eframe's own (layout, paint, submit, present) {:.2} ms\n",
            ms(ui),
            ms(painted),
            ms(mean.saturating_sub(ui + painted))
        );
    }
    let mut gpu: Vec<u64> = measured.iter().map(|r| r.gpu_us).filter(|&t| t > 0).collect();
    if !gpu.is_empty() {
        let [g50, g95, g99, gmax] = percentiles(&mut gpu, [0.5, 0.95, 0.99, 1.0]);
        out += &format!("gpu (the 3D views' passes, {} frames timed): p50 {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, max {:.2} ms\n", gpu.len(), ms(g50), ms(g95), ms(g99), ms(gmax));
    }
    out += &crate::gui::gpu::phases::report();
    let mut worst = measured.clone();
    worst.sort_by_key(|r| std::cmp::Reverse(r.interval_us));
    out += "worst: interval ui choose upload draw take gpu (ms), uploaded bytes\n";
    for r in worst.iter().take(20) {
        out += &format!(
            "  {:7.2} {:7.2} {:7.2} {:7.2} {:7.2} {:7.2} {:7.2} {}\n",
            ms(r.interval_us),
            ms(r.ui_us),
            ms(r.parts[0]),
            ms(r.parts[1]),
            ms(r.parts[2]),
            ms(r.parts[3]),
            ms(r.gpu_us),
            r.uploaded
        );
    }
    out += "all: interval ui choose upload draw take gpu uploaded cruising cpu busy\n";
    for r in all {
        out += &format!("{} {} {} {} {} {} {} {} {} {} {}\n", r.interval_us, r.ui_us, r.parts[0], r.parts[1], r.parts[2], r.parts[3], r.gpu_us, r.uploaded, u8::from(r.cruising), r.cpu_us, r.busy_us);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_of_frames() {
        let mut v: Vec<u64> = (1..=100).collect();
        assert_eq!(percentiles(&mut v, [0.5, 0.95, 1.0]), [51, 95, 100]);
        let records: Vec<Record> = (0..10).map(|n| Record { interval_us: 1000 * (n + 1), cruising: n >= 5, ..Record::default() }).collect();
        let text = report(&records);
        assert!(text.starts_with("frames 5 (of 10): p50 8.00 ms"), "{text}");
    }
}

//! The window's startup, timed: from `gui::run` to the first frame a 3D
//! view (World or Models) encodes, split into the window and device, the
//! shared programs (`device::Shared::new`, with the time spent making
//! shader modules and pipelines in it, summed over the threads that made
//! them), and what comes after them. `VG_STARTUP=1` prints it as one line
//! on the error stream at that first frame.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Time spent making one kind of object, and how many were made.
#[derive(Default)]
pub struct Tally {
    nanos: AtomicU64,
    count: AtomicU32,
}

impl Tally {
    /// Adds one object that took `took`.
    pub fn add(&self, took: Duration) {
        self.nanos.fetch_add(u64::try_from(took.as_nanos()).unwrap_or(u64::MAX), Relaxed);
        self.count.fetch_add(1, Relaxed);
    }

    fn read(&self) -> Spent {
        Spent { took: Duration::from_nanos(self.nanos.load(Relaxed)), count: self.count.load(Relaxed) }
    }
}

/// A [`Tally`] read at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spent {
    pub took: Duration,
    pub count: u32,
}

impl std::ops::Sub for Spent {
    type Output = Spent;
    fn sub(self, earlier: Spent) -> Spent {
        Spent { took: self.took.saturating_sub(earlier.took), count: self.count.saturating_sub(earlier.count) }
    }
}

/// Where the shared programs' making stood when it finished.
#[derive(Clone, Copy, Debug)]
struct Installed {
    /// When it began and how long it took.
    began: Duration,
    took: Duration,
    modules: Spent,
    pipelines: Spent,
}

/// The startup's times.
pub struct StartupTimes {
    started: Instant,
    pub modules: Tally,
    pub pipelines: Tally,
    installed: Mutex<Option<Installed>>,
    reported: AtomicBool,
}

impl StartupTimes {
    /// Times from `started` (when the window was asked for).
    pub fn new(started: Instant) -> StartupTimes {
        StartupTimes { started, modules: Tally::default(), pipelines: Tally::default(), installed: Mutex::new(None), reported: AtomicBool::new(false) }
    }

    /// Notes that the shared programs, begun at `began`, are made.
    pub fn installed(&self, began: Instant) {
        let made = Installed {
            began: began.saturating_duration_since(self.started),
            took: began.elapsed(),
            modules: self.modules.read(),
            pipelines: self.pipelines.read(),
        };
        if let Ok(mut installed) = self.installed.lock() {
            *installed = Some(made);
        }
    }

    /// The startup line, the first time a 3D view's frame is encoded
    /// (`None` after that, or before the programs are made).
    pub fn first_frame(&self) -> Option<String> {
        if self.reported.swap(true, Relaxed) {
            return None;
        }
        let installed = (*self.installed.lock().ok()?)?;
        Some(report(installed, self.started.elapsed(), self.modules.read(), self.pipelines.read()))
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The line: the whole, then its parts.
fn report(installed: Installed, total: Duration, modules: Spent, pipelines: Spent) -> String {
    let after = total.saturating_sub(installed.began + installed.took);
    let (late_modules, late_pipelines) = (modules - installed.modules, pipelines - installed.pipelines);
    format!(
        "startup: first 3D frame at {:.1} ms: window and device {:.1} ms; shared programs {:.1} ms (making modules {:.1} ms for {}, pipelines {:.1} ms for {}, summed over threads); then {:.1} ms to the first frame (modules {:.1} ms for {}, pipelines {:.1} ms for {})",
        ms(total),
        ms(installed.began),
        ms(installed.took),
        ms(installed.modules.took),
        installed.modules.count,
        ms(installed.pipelines.took),
        installed.pipelines.count,
        ms(after),
        ms(late_modules.took),
        late_modules.count,
        ms(late_pipelines.took),
        late_pipelines.count,
    )
}

/// Whether `VG_STARTUP` asks for the startup line.
pub fn wanted() -> bool {
    std::env::var_os("VG_STARTUP").is_some_and(|v| v != "0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_splits_the_programs_from_the_rest() {
        let spent = |ms: u64, count: u32| Spent { took: Duration::from_millis(ms), count };
        let installed = Installed { began: Duration::from_millis(100), took: Duration::from_millis(400), modules: spent(150, 10), pipelines: spent(200, 30) };
        let line = report(installed, Duration::from_millis(600), spent(160, 11), spent(200, 30));
        assert!(line.contains("first 3D frame at 600.0 ms"), "{line}");
        assert!(line.contains("window and device 100.0 ms"), "{line}");
        assert!(line.contains("shared programs 400.0 ms (making modules 150.0 ms for 10, pipelines 200.0 ms for 30"), "{line}");
        assert!(line.contains("then 100.0 ms to the first frame (modules 10.0 ms for 1, pipelines 0.0 ms for 0)"), "{line}");
    }

    #[test]
    fn the_line_is_given_once_and_only_after_the_programs() {
        let times = StartupTimes::new(Instant::now());
        assert_eq!(times.first_frame(), None);
        let times = StartupTimes::new(Instant::now());
        times.installed(Instant::now());
        assert!(times.first_frame().is_some());
        assert_eq!(times.first_frame(), None);
    }
}

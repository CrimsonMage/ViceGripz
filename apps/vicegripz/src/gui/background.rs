//! Background threads that yield to the window. A flight's loading
//! threads fan out into texture decoding and unpacking threads of their
//! own (six loaders, each up to four decoders, each up to eight unpackers
//! on a 28-thread machine): at the start of a fast flight they took every
//! core, and the window's thread and the compositor waited their turn,
//! so frames whose own work was 8 ms took 20 to 30. A thread that calls
//! [`lower_priority`] runs at a lower priority, and so do the threads it
//! starts (on Linux the priority is a thread's and is inherited).

/// How much lower than the window a background thread runs (a nice
/// value: 0 is the default, 19 the lowest).
#[cfg(target_os = "linux")]
const NICE: i32 = 10;

/// Lowers the calling thread's priority (and that of the threads it
/// starts from now on); nothing where the system cannot (for now,
/// everywhere but Linux).
pub fn lower_priority() {
    #[cfg(target_os = "linux")]
    {
        // Linux's priority is per thread: `None` names the calling one.
        let _ = rustix::process::setpriority_process(None, NICE);
    }
}

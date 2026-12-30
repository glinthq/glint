//! Startup and latency measurements.
//!
//! `GLINT_TIMING=1` prints "process start → first presented frame" and popup
//! latencies to stderr; `GLINT_EXIT_AFTER_FIRST_FRAME=1` quits right after the
//! first frame (for scripted startup benchmarks); `GLINT_EXIT_AFTER_SECS=8` quits
//! (through the normal Quit path: layouts saved) that long after the first frame,
//! for scripted smoke runs.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();
static FIRST_FRAME: OnceLock<Duration> = OnceLock::new();
static FIRST_RENDER: AtomicBool = AtomicBool::new(false);

/// Records the process start (call first thing in `main`).
pub fn mark_start() {
    START.set(Instant::now()).ok();
}

/// Time since [`mark_start`].
pub fn since_start() -> Duration {
    START.get().map(|s| s.elapsed()).unwrap_or_default()
}

/// `GLINT_TIMING` is set.
pub fn enabled() -> bool {
    std::env::var_os("GLINT_TIMING").is_some_and(|v| !v.is_empty() && v != "0")
}

/// `GLINT_EXIT_AFTER_FIRST_FRAME` is set.
pub fn exit_after_first_frame() -> bool {
    std::env::var_os("GLINT_EXIT_AFTER_FIRST_FRAME").is_some_and(|v| !v.is_empty() && v != "0")
}

/// `GLINT_EXIT_AFTER_SECS`: quit this long after the first frame.
pub fn exit_after() -> Option<Duration> {
    let secs: f64 = std::env::var("GLINT_EXIT_AFTER_SECS")
        .ok()?
        .trim()
        .parse()
        .ok()?;
    (secs.is_finite() && secs > 0.).then(|| Duration::from_secs_f64(secs))
}

/// Returns true exactly once: on the first workspace render.
pub fn first_render() -> bool {
    !FIRST_RENDER.swap(true, Ordering::SeqCst)
}

/// Records the first presented frame (once) and returns the elapsed time.
pub fn first_frame() -> Duration {
    *FIRST_FRAME.get_or_init(|| {
        let elapsed = since_start();
        if enabled() {
            eprintln!(
                "[glint] process start → first frame: {:.1} ms",
                elapsed.as_secs_f64() * 1000.
            );
        }
        elapsed
    })
}

/// The recorded first-frame time.
pub fn first_frame_time() -> Option<Duration> {
    FIRST_FRAME.get().copied()
}

/// Prints a startup milestone when timing is enabled.
pub fn mark(label: &str) {
    if enabled() {
        eprintln!(
            "[glint]   {:7.1} ms  {label}",
            since_start().as_secs_f64() * 1000.
        );
    }
}

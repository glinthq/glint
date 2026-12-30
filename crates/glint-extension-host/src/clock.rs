//! The clock that bounds an extension's time.
//!
//! wasmtime checks an engine-wide epoch at every function entry and loop in compiled
//! code. A timer thread advances it every 10 ms, and counts the same ticks itself, so a
//! call can say how much of its time it has used. The thread ticks only while a call
//! runs: an idle Glint has no wakeups for it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use wasmtime::Engine;

/// How often the epoch advances.
pub(crate) const TICK: Duration = Duration::from_millis(10);

/// The number of ticks in `duration`, at least one.
pub(crate) fn ticks(duration: Duration) -> u64 {
    let ticks = duration.as_nanos() / TICK.as_nanos();
    u64::try_from(ticks).unwrap_or(u64::MAX).max(1)
}

struct Shared {
    engine: Engine,
    ticks: AtomicU64,
    /// Calls running now; the thread ticks while this is above zero.
    running: Mutex<usize>,
    wake: Condvar,
    stop: AtomicBool,
}

impl Shared {
    fn tick(&self, by: u64) {
        for _ in 0..by {
            // The count goes first, so it is never behind the engine's epoch: a deadline
            // callback that fires at an epoch reads at least that many ticks.
            self.ticks.fetch_add(1, Ordering::SeqCst);
            self.engine.increment_epoch();
        }
    }
}

/// The host's clock: real (a thread ticking every 10 ms) or manual (advanced by a test).
pub(crate) struct Clock {
    shared: Arc<Shared>,
    manual: bool,
}

impl Clock {
    /// A clock whose thread ticks every 10 ms while a call runs.
    pub(crate) fn real(engine: &Engine) -> std::io::Result<Clock> {
        let shared = Arc::new(Shared {
            engine: engine.clone(),
            ticks: AtomicU64::new(0),
            running: Mutex::new(0),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let thread_shared = shared.clone();
        thread::Builder::new()
            .name("glint-extension-clock".into())
            .spawn(move || run(&thread_shared))?;
        Ok(Clock {
            shared,
            manual: false,
        })
    }

    /// A clock that moves only when [`ManualClock::advance`] moves it.
    pub(crate) fn manual(engine: &Engine) -> Clock {
        Clock {
            shared: Arc::new(Shared {
                engine: engine.clone(),
                ticks: AtomicU64::new(0),
                running: Mutex::new(0),
                wake: Condvar::new(),
                // No thread waits on a manual clock.
                stop: AtomicBool::new(true),
            }),
            manual: true,
        }
    }

    pub(crate) fn is_manual(&self) -> bool {
        self.manual
    }

    /// The ticks counted so far.
    pub(crate) fn now(&self) -> u64 {
        self.shared.ticks.load(Ordering::SeqCst)
    }

    /// Ticks while the returned guard lives.
    pub(crate) fn running(&self) -> Running {
        let mut running = self
            .shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *running += 1;
        self.shared.wake.notify_all();
        Running {
            shared: self.shared.clone(),
        }
    }

    /// While the returned guard lives, this call does not keep the clock ticking: it
    /// waits for the person or a download, and other calls may still tick it.
    pub(crate) fn paused(&self) -> Paused {
        let mut running = self
            .shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *running = running.saturating_sub(1);
        Paused {
            shared: self.shared.clone(),
        }
    }

    /// A handle a test advances the clock with.
    pub(crate) fn hand(&self) -> ManualClock {
        ManualClock {
            shared: self.shared.clone(),
        }
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.wake.notify_all();
    }
}

fn run(shared: &Shared) {
    loop {
        {
            let mut running = shared
                .running
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            while *running == 0 && !shared.stop.load(Ordering::SeqCst) {
                running = shared
                    .wake
                    .wait(running)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
        if shared.stop.load(Ordering::SeqCst) {
            return;
        }
        thread::sleep(TICK);
        shared.tick(1);
    }
}

/// While it lives, the clock ticks.
pub(crate) struct Running {
    shared: Arc<Shared>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut running = self
            .shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *running = running.saturating_sub(1);
    }
}

/// While it lives, a running call does not count towards the clock's ticking.
pub(crate) struct Paused {
    shared: Arc<Shared>,
}

impl Drop for Paused {
    fn drop(&mut self) {
        let mut running = self
            .shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *running += 1;
        self.shared.wake.notify_all();
    }
}

/// The hand of a manual clock (see [`HostOptions::manual_clock`](crate::HostOptions)):
/// an extension's time passes only when a test advances it, so a test of the limits
/// waits for nothing.
#[derive(Clone)]
pub struct ManualClock {
    shared: Arc<Shared>,
}

impl ManualClock {
    /// Moves the clock on by `by`, in steps of 10 ms (at least one).
    pub fn advance(&self, by: Duration) {
        self.shared.tick(ticks(by));
    }
}

impl std::fmt::Debug for ManualClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManualClock")
            .field("ticks", &self.shared.ticks.load(Ordering::SeqCst))
            .finish()
    }
}

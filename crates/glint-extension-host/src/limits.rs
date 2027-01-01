//! An extension's limits: its time per call, its memory, and how often it may stop.

use std::fmt;
use std::time::Duration;

/// The largest SVG a drawing may give: 32 MB. Reading a larger one would hold more memory than the
/// picture is worth.
pub(crate) const LARGEST_PICTURE: usize = 32 * 1024 * 1024;

/// The limits every extension runs under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// A language-server hook's own running time: 2 s. Waiting for the person and for
    /// a download is not counted.
    pub hook: Duration,
    /// A command's own running time: 30 s.
    pub command: Duration,
    /// The own running time of one picture, or of one event of an editable view other than a
    /// pointer's move, which has [`Limits::hook`]: 10 s.
    pub draw: Duration,
    /// All its linear memories and tables together, in bytes: 256 MB.
    pub memory: u64,
    /// The stops within [`Limits::stop_window`] that leave it off until Glint
    /// restarts: 3.
    pub stops: usize,
    /// 10 minutes.
    pub stop_window: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            hook: Duration::from_secs(2),
            command: Duration::from_secs(30),
            draw: Duration::from_secs(10),
            memory: 256 * 1024 * 1024,
            stops: 3,
            stop_window: Duration::from_secs(10 * 60),
        }
    }
}

/// Why the host stopped a call: raised as the trap's error, and found in it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stopping {
    Time,
    Memory,
}

impl fmt::Display for Stopping {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stopping::Time => f.write_str("the extension ran past its time"),
            Stopping::Memory => f.write_str("the extension asked for more memory than its limit"),
        }
    }
}

impl std::error::Error for Stopping {}

/// Bytes a table element is counted as: a pointer and a little more, so that a table
/// grown to millions of entries counts against the memory limit too.
const TABLE_ELEMENT: u64 = 16;

/// Holds an instance's memories and tables, together, under one limit.
pub(crate) struct MemoryLimiter {
    limit: u64,
    used: u64,
}

impl MemoryLimiter {
    pub(crate) fn new(limit: u64) -> Self {
        Self { limit, used: 0 }
    }

    fn grow(&mut self, current: u64, desired: u64) -> wasmtime::Result<bool> {
        let used = self.used.saturating_sub(current).saturating_add(desired);
        if used > self.limit {
            return Err(wasmtime::Error::new(Stopping::Memory));
        }
        self.used = used;
        Ok(true)
    }
}

impl wasmtime::ResourceLimiter for MemoryLimiter {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        self.grow(as_u64(current), as_u64(desired))
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        self.grow(
            as_u64(current).saturating_mul(TABLE_ELEMENT),
            as_u64(desired).saturating_mul(TABLE_ELEMENT),
        )
    }
}

fn as_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memories_and_tables_count_together() {
        let mut limiter = MemoryLimiter::new(1000);
        limiter.grow(0, 600).unwrap();
        // Growing the same memory counts only the difference.
        limiter.grow(600, 900).unwrap();
        let over = limiter
            .grow(0, 200)
            .expect_err("a second memory over the limit");
        assert_eq!(over.downcast_ref::<Stopping>(), Some(&Stopping::Memory));
        limiter.grow(0, 100).unwrap();
    }
}

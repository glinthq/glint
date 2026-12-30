//! How long a test waits before it calls something a hang.
//!
//! A test never holds code to a time budget: on a busy machine any budget fails with no regression
//! behind it. Speed is measured apart from the tests, by `cargo perf-test` and the `#[perf]` tests
//! (docs/ARCHITECTURE.md "Measuring speed").
//!
//! A wait is not a budget: [`HANG_GUARD`] is how long a test waits for an event before
//! it calls it a hang.
//!
//! This file uses the standard library only, so the tests of a crate that does not
//! depend on glint-platform can include it by its path
//! (`#[path = "../../glint-platform/src/timing.rs"] mod timing;`) rather than add a
//! dependency.

use std::time::Duration;

/// How long a test waits for something before it calls it a hang: a minute.
///
/// A test waits for the event itself (a message, a file, a gate, a process's exit) and
/// goes on the moment it comes; this deadline only keeps a hang from holding the run
/// forever, so it is never a window the code under test has to meet. On a CI machine
/// busy with other builds, what takes milliseconds alone can take seconds: a 10 s
/// deadline is too short for a scripted agent there. Every wait in test code uses this one, or a
/// longer one for slow real work (a download); `crates/glint-platform/tests/hang_guard.rs`
/// finds a shorter literal deadline.
pub const HANG_GUARD: Duration = Duration::from_secs(60);

//! Temporary folders a test can trust to be its own.
//!
//! A folder named by the process id alone (`$TMPDIR/glint-x-<pid>`) is not: ids come
//! round, and on a machine that builds and tests all day a test process gets an id an
//! older one had. When the older one left its folder behind (it was stopped, or never
//! cleaned up), the new one finds it with whatever the older one wrote there: a test of
//! an untrusted folder found its folder trusted by an earlier run. [`run_dir`] names
//! the folder by the process id and the moment this process first asked, so the same
//! name gives the same folder all through one run and never an earlier run's.
//! `crates/glint-platform/tests/temp.rs` fails on a temporary folder named by the
//! process id alone anywhere under `crates/`.
//!
//! This file uses the standard library only, so the tests of a crate that does not
//! depend on glint-platform can include it by its path
//! (`#[path = "../../glint-platform/src/temp.rs"] mod temp;`) rather than add a
//! dependency.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// The folder `name` in the system's temporary folder, for this run of the program:
/// `<temp>/<name>-<pid>-<when this run first asked>`. The same `name` gives the same
/// path all through the run; no earlier process, whatever its id, had it. Nothing is
/// made or removed: the caller does that, as with any path.
pub fn run_dir(name: &str) -> PathBuf {
    static RUN: OnceLock<String> = OnceLock::new();
    let run = RUN.get_or_init(|| {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        format!("{}-{nanos}", std::process::id())
    });
    std::env::temp_dir().join(format!("{name}-{run}"))
}

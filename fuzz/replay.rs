//! Replays the inputs kept in `fuzz/regressions/<target>/` through a target's body, so that a crash
//! the fuzzer once found stays fixed without nightly or cargo-fuzz.
//!
//! The owning crate includes this file by its path in its `fuzzing` module's tests, as
//! `glint_platform::seeds` is included where it is needed: it is test code only and never part
//! of a crate's public API.

use std::path::{Path, PathBuf};

/// The folder of `target`'s kept inputs, from the crate at `manifest_dir`
/// (`crates/<name>`).
pub fn folder(manifest_dir: &str, target: &str) -> PathBuf {
    Path::new(manifest_dir)
        .join("../../fuzz/regressions")
        .join(target)
}

/// Runs `body` on every input kept for `target`. Fails when the folder is missing or empty, so
/// a moved folder does not turn the replay into a test that checks nothing, and names the input
/// that panicked.
pub fn replay(manifest_dir: &str, target: &str, body: impl Fn(&[u8])) {
    let dir = folder(manifest_dir, target);
    let mut inputs: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect();
    inputs.sort();
    assert!(
        !inputs.is_empty(),
        "{} holds no inputs: each target keeps at least one",
        dir.display()
    );
    for input in inputs {
        let data =
            std::fs::read(&input).unwrap_or_else(|error| panic!("{}: {error}", input.display()));
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(&data)));
        assert!(outcome.is_ok(), "{} panics again", input.display());
    }
}

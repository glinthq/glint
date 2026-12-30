//! The bodies of the fuzz target for what the update server sends: the feed and the release notes.
//! `fuzz/` calls it under libFuzzer, and this crate's tests replay the inputs kept in
//! `fuzz/regressions/` through it. It only has to return: a panic, a hang or a huge allocation is
//! the finding.
//!
//! Built for tests and with the `fuzzing` feature only, never into a release.

use std::sync::OnceLock;

use semver::Version;

use crate::feed::Manifest;
use crate::sign::{PublicKey, SecretKey};

/// Keeps `value` from being optimized away: the target looks at what it parsed, as Glint would.
fn seen<T>(value: T) {
    std::hint::black_box(&value);
}

/// `update_feed`: the same text read as a feed (and asked for a release, as the updater asks)
/// and as release notes.
pub fn update_feed(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(feed) = Manifest::parse(&text) {
        // Any key will do: a feed the fuzzer wrote is not signed, and the check must say so
        // rather than fall over before it.
        static KEY: OnceLock<Option<PublicKey>> = OnceLock::new();
        let Some(key) = KEY.get_or_init(|| SecretKey::generate().ok().map(|k| k.public_key()))
        else {
            return;
        };
        for platform in ["darwin-aarch64", "linux-x86_64", "windows-x86_64"] {
            seen(feed.release_for(
                "https://updates.example/feed.json",
                platform,
                &Version::new(0, 0, 1),
                key,
            ));
        }
    }
    if let Ok(notes) = crate::notes::parse(&text) {
        let newest = notes.versions.first().map(|v| v.version.clone());
        if let Some(version) = newest {
            seen(notes.up_to(&version));
            seen(notes.get(&version));
        }
        for version in &notes.versions {
            seen(version.long_date());
            seen(version.short_date());
        }
    }
}

#[cfg(test)]
#[path = "../../../fuzz/replay.rs"]
mod replay;

#[cfg(test)]
mod tests {
    use super::replay;

    #[test]
    fn fuzz_regressions_do_not_panic() {
        replay::replay(
            env!("CARGO_MANIFEST_DIR"),
            "update_feed",
            super::update_feed,
        );
    }
}

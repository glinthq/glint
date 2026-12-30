//! Updates: how a running Glint finds a newer version, downloads it, checks that
//! it is ours and puts it in place of itself; and how a release is signed and
//! published. No UI here: `glint-app` drives this and shows what happens.
//!
//! An update travels as two static files on any HTTPS host:
//!
//! - the **feed**, a small JSON manifest (`latest.json`) naming the newest
//!   version and, per platform, an archive with its size, SHA-256 and signature
//!   ([`feed`]);
//! - the **archive**, a `tar.gz` of the app (`Glint.app` on macOS, the app
//!   folder with its `release.json` on Linux and Windows).
//!
//! Trust does not rest on the host: every entry of the feed is signed with the
//! release key (Ed25519, [`sign`]) over the version, the platform, the size and
//! the digest of the archive, and the app carries the public key. A feed that
//! names an older version, another platform's archive or different bytes is
//! refused before or after the download ([`fetch`]).
//!
//! [`install`] unpacks the archive and swaps it with the running app; the new
//! version runs from the next start. How an installed copy is laid out, and so
//! how it is swapped, differs per system and is a value
//! ([`install::Layout`]), so every system's rules are tested on any machine.
//! [`publish`] is the other side: packing, signing and writing the feed (the
//! `glint-release` tool).

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod feed;
pub mod fetch;
pub mod install;
pub mod notes;
pub mod publish;
pub mod sign;

/// The bodies of the fuzz targets (`fuzz/`): built for tests and with the `fuzzing` feature only.
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing;

pub use feed::{Asset, Manifest, Release};
pub use fetch::{Progress, Source, check, download};
pub use glint_platform::Platform;
pub use install::{Installation, Layout, ReleaseInfo};
pub use semver::Version;
pub use sign::{PublicKey, SecretKey};

/// The platform this build runs on, as the feed names it: `macos-aarch64`,
/// `macos-x86_64`, `linux-x86_64`, `windows-x86_64`.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The archive's file name for a version and platform:
/// `Glint-0.2.0-macos-aarch64.tar.gz`.
pub fn archive_name(version: &Version, platform: &str) -> String {
    format!("Glint-{version}-{platform}.tar.gz")
}

//! A stand-in npm registry and GitHub on this machine for Glint extensions' downloads: tests here
//! and in the app publish a pinned version and get the checksum to pin in their manifest, count
//! what was asked, hold a download half-way, or have every request fail.
//!
//! It is the tools' stand-in ([`crate::tools::stand_in`]), which answers the same paths, with
//! publishing that is not tied to Prettier, Biome and Ruff.
//!
//! ```no_run
//! use glint_extensions::glint::stand_in::GlintStandIn;
//! use glint_extensions::tools::stand_in::Checksum;
//! let registry = GlintStandIn::start().expect("a port on this machine");
//! let integrity = registry
//!     .publish_npm("tool-darwin-arm64", "1.0.0", &[("bin/tool", b"#!/bin/sh\n".as_slice())], Checksum::Right)
//!     .expect("published");
//! // `integrity` goes in the manifest; `registry.sources()` is where to fetch from.
//! # let _ = (integrity, registry.sources());
//! ```

use crate::tools::Sources;
use crate::tools::stand_in::{Checksum, StandIn, hex, integrity, sha256};

/// One entry of a `.tar.gz` a test builds, mistakes allowed (`..`, absolute
/// paths, links out), which `tar`'s own builder refuses to write.
#[derive(Clone, Copy, Debug)]
pub enum Entry<'a> {
    /// A file: its path and bytes.
    File(&'a str, &'a [u8]),
    /// A symbolic link: its path and target.
    Symlink(&'a str, &'a str),
    /// A hard link: its path and target (from the archive's top).
    HardLink(&'a str, &'a str),
}

/// Why a fixture could not be packaged.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Failed to write the archive.
    #[error("{0}")]
    Write(#[from] std::io::Error),
    /// The entry cannot fit into a tar header.
    #[error("{0}: too long")]
    TooLong(String),
    /// The header format or number of files is wrong.
    #[error("{0}")]
    Invalid(&'static str),
}

/// A `.tar.gz` of `entries`, written as given.
pub fn tar_gz(entries: &[Entry<'_>]) -> Result<Vec<u8>, Error> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for entry in entries {
        let mut header = tar::Header::new_gnu();
        let (path, kind, link, bytes): (&str, tar::EntryType, Option<&str>, &[u8]) = match *entry {
            Entry::File(path, bytes) => (path, tar::EntryType::Regular, None, bytes),
            Entry::Symlink(path, target) => (path, tar::EntryType::Symlink, Some(target), &[]),
            Entry::HardLink(path, target) => (path, tar::EntryType::Link, Some(target), &[]),
        };
        // The names go in as bytes: `set_path` refuses `..` and roots,
        // which these archives are made to carry.
        let gnu = header
            .as_gnu_mut()
            .ok_or(Error::Invalid("not a GNU header"))?;
        if path.len() > gnu.name.len() {
            return Err(Error::TooLong(path.into()));
        }
        gnu.name[..path.len()].copy_from_slice(path.as_bytes());
        if let Some(link) = link {
            if link.len() > gnu.linkname.len() {
                return Err(Error::TooLong(link.into()));
            }
            gnu.linkname[..link.len()].copy_from_slice(link.as_bytes());
        }
        header.set_entry_type(kind);
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_cksum();
        tar.append(&header, bytes)?;
    }
    tar.into_inner()
        .and_then(|gz| gz.finish())
        .map_err(Error::Write)
}

/// The stand-in server. It stops when dropped.
pub struct GlintStandIn {
    inner: StandIn,
}

impl GlintStandIn {
    /// Starts it on a free port of `127.0.0.1`.
    pub fn start() -> std::io::Result<Self> {
        Ok(Self {
            inner: StandIn::start()?,
        })
    }

    /// The sources it stands in for.
    pub fn sources(&self) -> Sources {
        self.inner.sources()
    }

    /// What was asked of it so far, in order: `GET /npm/x/-/x-1.0.0.tgz`.
    pub fn requests(&self) -> Vec<String> {
        self.inner.requests()
    }

    /// From now on, every download stops half-way until [`Self::release`].
    pub fn hold_downloads(&self) {
        self.inner.hold_downloads();
    }

    /// Lets the held downloads go on.
    pub fn release(&self) {
        self.inner.release();
    }

    /// Answers every request with `503 Service Unavailable` (`true`) or as
    /// before (`false`).
    pub fn set_offline(&self, offline: bool) {
        self.inner.set_offline(offline);
    }

    /// Publishes `version` of the npm package `package` with `files` (paths
    /// in the package, under `package/` in its tarball). Returns the
    /// `integrity` a manifest pins: the tarball's own for
    /// [`Checksum::Right`], another's for [`Checksum::Wrong`], an empty one
    /// for [`Checksum::Missing`]. The registry says no integrity of its own:
    /// a manifest's is the one checked.
    pub fn publish_npm(
        &self,
        package: &str,
        version: &str,
        files: &[(&str, &[u8])],
        checksum: Checksum,
    ) -> Result<String, Error> {
        let entries: Vec<(String, &[u8])> = files
            .iter()
            .map(|(name, bytes)| (format!("package/{name}"), *bytes))
            .collect();
        let tarball = crate::tools::stand_in::tar_gz(&entries)?;
        let pinned = match checksum {
            Checksum::Right => integrity(&tarball),
            Checksum::Wrong => integrity(b"other bytes"),
            Checksum::Missing => String::new(),
        };
        self.inner.add_npm(package, version, tarball, None);
        Ok(pinned)
    }

    /// The size of the npm tarball of `package` at `version`, as the store's index gives a
    /// download's size.
    pub fn npm_size(&self, package: &str, version: &str) -> Option<u64> {
        self.inner.npm_size(package, version)
    }

    /// Publishes `file` in the GitHub release `tag`, made of `files` by `file`'s kind: a `.tar.gz`
    /// or `.tgz` of them, a `.zip`, a `.gz` of the one file, or the one file itself. Returns the
    /// SHA-256 (in hex) a manifest pins, as [`Self::publish_npm`] does. Like the tools' stand-in,
    /// it keeps one list of releases for every repository: the repository in an address is not
    /// looked at, and `_repository` only names the release for the reader.
    pub fn publish_release(
        &self,
        _repository: &str,
        tag: &str,
        file: &str,
        files: &[(&str, &[u8])],
        checksum: Checksum,
    ) -> Result<String, Error> {
        let bytes = if file.ends_with(".tar.gz") || file.ends_with(".tgz") {
            let entries: Vec<(String, &[u8])> = files
                .iter()
                .map(|(name, bytes)| (name.to_string(), *bytes))
                .collect();
            crate::tools::stand_in::tar_gz(&entries)?
        } else if file.ends_with(".zip") {
            crate::tools::stand_in::zip(files)
        } else if file.ends_with(".gz") {
            let [(_, bytes)] = files else {
                return Err(Error::Invalid("a .gz holds one file"));
            };
            use std::io::Write as _;
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            gz.write_all(bytes).and_then(|()| gz.finish())?
        } else {
            let [(_, bytes)] = files else {
                return Err(Error::Invalid("a plain file is one file"));
            };
            bytes.to_vec()
        };
        let pinned = match checksum {
            Checksum::Right => hex(&sha256(&bytes)),
            Checksum::Wrong => hex(&sha256(b"other bytes")),
            Checksum::Missing => String::new(),
        };
        self.inner.add_release_file(tag, file, bytes);
        Ok(pinned)
    }

    /// Publishes `bytes` as `file` in the release `tag`, as they are;
    /// returns their SHA-256 in hex. `_repository` only names the release
    /// for the reader (see [`Self::publish_release`]).
    pub fn publish_release_bytes(
        &self,
        _repository: &str,
        tag: &str,
        file: &str,
        bytes: Vec<u8>,
    ) -> String {
        let pinned = hex(&sha256(&bytes));
        self.inner.add_release_file(tag, file, bytes);
        pinned
    }
}

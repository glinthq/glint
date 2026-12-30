//! Downloading a file and checking it against the checksum pinned for it:
//! what the extensions' downloads and the store share.

use std::io::Read as _;
use std::path::Path;

use super::source::{agent, http_error, source_error};
use super::{Cancel, Error};

/// The largest download taken.
pub(crate) const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
/// How much is read between two looks at the [`Cancel`].
const CHUNK: usize = 64 * 1024;

/// What a download is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Downloading.
    Downloading,
    /// Checking the download against its published checksum.
    Checking,
    /// Unpacking it and putting it in place.
    Unpacking,
}

/// How far a download is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Progress {
    /// What it is doing.
    pub phase: Phase,
    /// The bytes downloaded so far.
    pub received: u64,
    /// The download's size, when known.
    pub total: Option<u64>,
}

/// A version or file name with nothing that would make it a path.
pub(crate) fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && name.chars().all(|c| !c.is_control())
}

/// What the download must hash to.
pub(crate) enum Expected {
    Sha512(Vec<u8>),
    Sha256(Vec<u8>),
}

/// Downloads `url` (of `size` bytes, when its source said) and checks it against `expected`; the
/// bytes when they match. Glint's extensions' downloads come through here too.
pub(crate) fn fetch(
    url: &str,
    size: Option<u64>,
    expected: &Expected,
    progress: &mut dyn FnMut(Progress),
    cancel: &Cancel,
) -> Result<Vec<u8>, Error> {
    let mut response = agent(url)
        .get(url)
        .call()
        .map_err(|error| http_error(url, error))?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .or(size);
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(MAX_DOWNLOAD)
        .reader();
    let (algorithm, digest) = match expected {
        Expected::Sha512(digest) => (&ring::digest::SHA512, digest),
        Expected::Sha256(digest) => (&ring::digest::SHA256, digest),
    };
    let mut context = ring::digest::Context::new(algorithm);
    let mut bytes = Vec::with_capacity(total.unwrap_or(0).min(MAX_DOWNLOAD) as usize);
    let mut buffer = vec![0u8; CHUNK];
    progress(Progress {
        phase: Phase::Downloading,
        received: 0,
        total,
    });
    loop {
        if cancel.is_stopped() {
            return Err(Error::Stopped);
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(source_error(url, error)),
        };
        context.update(&buffer[..read]);
        bytes.extend_from_slice(&buffer[..read]);
        progress(Progress {
            phase: Phase::Downloading,
            received: bytes.len() as u64,
            total,
        });
    }
    if cancel.is_stopped() {
        return Err(Error::Stopped);
    }
    progress(Progress {
        phase: Phase::Checking,
        received: bytes.len() as u64,
        total: Some(bytes.len() as u64),
    });
    if context.finish().as_ref() != digest.as_slice() {
        return Err(Error::Checksum);
    }
    Ok(bytes)
}

fn failed(what: &Path, error: impl std::fmt::Display) -> Error {
    Error::Failed(format!("{}: {error}", what.display()))
}

/// `path` as a `/`-separated path inside its folder (`./bin/a.cjs` →
/// `bin/a.cjs`); `None` for one that leaves it.
pub(crate) fn clean_relative(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            part if part.contains(':') => return None,
            part => parts.push(part),
        }
    }
    (!parts.is_empty() && !path.starts_with(['/', '\\'])).then(|| parts.join("/"))
}

pub(crate) fn make_executable(program: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut permissions = std::fs::metadata(program)
            .map_err(|error| failed(program, error))?
            .permissions();
        permissions.set_mode(permissions.mode() | 0o755);
        std::fs::set_permissions(program, permissions).map_err(|error| failed(program, error))?;
    }
    #[cfg(not(unix))]
    let _ = program;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_in_a_package_stay_in_it() {
        assert_eq!(
            clean_relative("./bin/prettier.cjs").as_deref(),
            Some("bin/prettier.cjs")
        );
        assert_eq!(clean_relative("bin\\a.cjs").as_deref(), Some("bin/a.cjs"));
        assert_eq!(clean_relative("../escape"), None);
        assert_eq!(clean_relative("a/../../b"), None);
        assert_eq!(clean_relative("/etc/passwd"), None);
        assert_eq!(clean_relative("C:/Windows"), None);
        assert_eq!(clean_relative(""), None);
        assert!(is_plain_name("3.7.4") && !is_plain_name("../3") && !is_plain_name(".x"));
    }
}

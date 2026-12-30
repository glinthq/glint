//! `.vsix` files: zip archives with the extension under `extension/`.
//!
//! A small reader for what VS Code's packager writes: stored or deflated
//! entries, no encryption, no zip64. Every entry name is checked: nothing is
//! written outside the destination folder.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Largest total size unpacked from one archive.
const MAX_UNPACKED: u64 = 512 * 1024 * 1024;
/// Most entries in one archive.
const MAX_ENTRIES: usize = 100_000;

/// Why a `.vsix` could not be read or unpacked.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The bytes are not a zip archive, or its directory is cut short.
    #[error("not a .vsix (zip) file")]
    NotZip,
    /// More entries than Glint unpacks.
    #[error("the archive has {0} files")]
    TooManyFiles(usize),
    /// An entry is encrypted.
    #[error("the archive is encrypted")]
    Encrypted,
    /// The archive needs zip64.
    #[error("the archive is too large (zip64)")]
    Zip64,
    /// It unpacks to more than Glint writes (the size in MB).
    #[error("the archive unpacks to {0} MB")]
    TooLarge(u64),
    /// An entry's bytes do not match its record.
    #[error("{0}: the archive is damaged")]
    Damaged(String),
    /// An entry's deflate stream is broken.
    #[error("{entry}: {source}")]
    Inflate {
        /// The entry's name.
        entry: String,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// An entry is compressed with a method Glint does not read.
    #[error("{entry}: compression {method} is not supported")]
    Compression {
        /// The entry's name.
        entry: String,
        /// The zip method number.
        method: u16,
    },
    /// An entry's name leads outside the destination.
    #[error("{0}: a path outside the extension")]
    OutsideDestination(String),
    /// A file or folder could not be written.
    #[error("{}: {source}", path.display())]
    Write {
        /// The file or folder.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
}

/// One file in the archive.
struct Entry {
    name: String,
    method: u16,
    compressed: u64,
    size: u64,
    header: u64,
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// The archive's entries, from its central directory.
fn entries(archive: &[u8]) -> Result<Vec<Entry>, Error> {
    const END: u32 = 0x0605_4b50;
    const CENTRAL: u32 = 0x0201_4b50;
    let not_zip = || Error::NotZip;
    // The end record: the last 22 bytes, or earlier by a comment of up to 64K.
    let lowest = archive.len().saturating_sub(22 + 65_535);
    let end = (lowest..=archive.len().saturating_sub(22))
        .rev()
        .find(|&at| u32_at(archive, at) == Some(END))
        .ok_or_else(not_zip)?;
    let count = u16_at(archive, end + 10).ok_or_else(not_zip)? as usize;
    let mut at = u32_at(archive, end + 16).ok_or_else(not_zip)? as usize;
    if count > MAX_ENTRIES {
        return Err(Error::TooManyFiles(count));
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if u32_at(archive, at) != Some(CENTRAL) {
            return Err(not_zip());
        }
        let field16 = |offset: usize| u16_at(archive, at + offset).ok_or_else(not_zip);
        let field32 = |offset: usize| u32_at(archive, at + offset).ok_or_else(not_zip);
        let flags = field16(8)?;
        let method = field16(10)?;
        let compressed = field32(20)?;
        let size = field32(24)?;
        let name_len = field16(28)? as usize;
        let extra_len = field16(30)? as usize;
        let comment_len = field16(32)? as usize;
        let header = field32(42)?;
        if flags & 1 != 0 {
            return Err(Error::Encrypted);
        }
        if [compressed, size, header].contains(&u32::MAX) {
            return Err(Error::Zip64);
        }
        let name = archive
            .get(at + 46..at + 46 + name_len)
            .ok_or_else(not_zip)?;
        out.push(Entry {
            name: String::from_utf8_lossy(name).replace('\\', "/"),
            method,
            compressed: compressed as u64,
            size: size as u64,
            header: header as u64,
        });
        at += 46 + name_len + extra_len + comment_len;
    }
    Ok(out)
}

/// The bytes of `entry`, unpacked.
fn contents(archive: &[u8], entry: &Entry) -> Result<Vec<u8>, Error> {
    const LOCAL: u32 = 0x0403_4b50;
    let broken = || Error::Damaged(entry.name.clone());
    if entry.size > MAX_UNPACKED {
        return Err(Error::TooLarge(entry.size / (1024 * 1024)));
    }
    let at = usize::try_from(entry.header).map_err(|_| broken())?;
    if u32_at(archive, at) != Some(LOCAL) {
        return Err(broken());
    }
    let name_len = u16_at(archive, at + 26).ok_or_else(broken)? as usize;
    let extra_len = u16_at(archive, at + 28).ok_or_else(broken)? as usize;
    let start = at + 30 + name_len + extra_len;
    let packed = usize::try_from(entry.compressed).map_err(|_| broken())?;
    let data = archive.get(start..start + packed).ok_or_else(broken)?;
    let bytes = match entry.method {
        0 => data.to_vec(),
        8 => {
            // Memory grows with what is unpacked: the size in the record is only a claim.
            let mut out = Vec::new();
            flate2::read::DeflateDecoder::new(data)
                .take(entry.size + 1)
                .read_to_end(&mut out)
                .map_err(|source| Error::Inflate {
                    entry: entry.name.clone(),
                    source,
                })?;
            out
        }
        method => {
            return Err(Error::Compression {
                entry: entry.name.clone(),
                method,
            });
        }
    };
    if bytes.len() as u64 != entry.size {
        return Err(broken());
    }
    Ok(bytes)
}

/// The file `name` of the archive (`extension/package.json`), if it is there.
pub fn read_file(archive: &[u8], name: &str) -> Result<Option<Vec<u8>>, Error> {
    let all = entries(archive)?;
    match all.iter().find(|entry| entry.name == name) {
        Some(entry) => contents(archive, entry).map(Some),
        None => Ok(None),
    }
}

/// Unpacks the entries under `prefix` (`extension/`) into `dest`, without
/// the prefix.
pub fn unpack(archive: &[u8], prefix: &str, dest: &Path) -> Result<(), Error> {
    let all = entries(archive)?;
    let total: u64 = all.iter().map(|entry| entry.size).sum();
    if total > MAX_UNPACKED {
        return Err(Error::TooLarge(total / (1024 * 1024)));
    }
    for entry in &all {
        let Some(relative) = entry.name.strip_prefix(prefix) else {
            continue;
        };
        if relative.is_empty() || relative.ends_with('/') {
            continue;
        }
        let target = safe_join(dest, relative)
            .ok_or_else(|| Error::OutsideDestination(entry.name.clone()))?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|source| Error::Write {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        std::fs::write(&target, contents(archive, entry)?).map_err(|source| Error::Write {
            path: target.clone(),
            source,
        })?;
    }
    Ok(())
}

/// `dest` joined with `relative`, if `relative` stays inside it.
fn safe_join(dest: &Path, relative: &str) -> Option<PathBuf> {
    let mut out = dest.to_path_buf();
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (out != dest).then_some(out)
}

/// Builds a zip archive (tests): the stand-in sources' writer.
#[cfg(test)]
pub(crate) use crate::tools::stand_in::zip;

#[cfg(test)]
mod tests {
    use super::*;

    /// The fuzzer's first finding: an archive of a kilobyte made Glint ask for the gigabytes its
    /// record claimed.
    #[test]
    fn a_file_that_claims_gigabytes_is_refused() {
        let mut archive = zip(&[("extension/package.json", b"{}")]);
        let central = archive
            .windows(4)
            .position(|bytes| bytes == 0x0201_4b50u32.to_le_bytes())
            .expect("a central directory");
        archive[central + 24..central + 28].copy_from_slice(&3_000_000_000u32.to_le_bytes());
        assert!(matches!(
            read_file(&archive, "extension/package.json"),
            Err(Error::TooLarge(2861))
        ));
        // A smaller lie is found out by the bytes themselves.
        archive[central + 24..central + 28].copy_from_slice(&500_000_000u32.to_le_bytes());
        assert!(matches!(
            read_file(&archive, "extension/package.json"),
            Err(Error::Damaged(_))
        ));
    }
}

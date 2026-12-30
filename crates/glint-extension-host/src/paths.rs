//! Paths between the host and an extension, which reads and writes them as text.
//!
//! An extension builds paths with `/`, as Rust on `wasm32-wasip2` does. Windows takes
//! `/` for `\`, except after the prefix `\\?\`, where it reads a path as it is: the
//! system's own spelling of a path its programs canonicalized. So the host gives an
//! extension paths without that prefix, and reads the paths it gets back with `/` turned
//! into the system's separator.

use std::path::{Path, PathBuf};

/// The path the extension's text names, on a system whose separator is `separator`. A
/// name on Windows has no `/` in it, so there every `/` is a separator.
pub(crate) fn local_path(text: &str, separator: char) -> PathBuf {
    if separator == '\\' {
        PathBuf::from(text.replace('/', "\\"))
    } else {
        PathBuf::from(text)
    }
}

/// The path the extension's text names, on this system.
pub(crate) fn local(text: &str) -> PathBuf {
    local_path(text, std::path::MAIN_SEPARATOR)
}

/// `path` as text for the extension: `\\?\C:\x` as `C:\x`, which it can add to with
/// `/`. `None` for a path that is not UTF-8, which cannot be given whole.
pub(crate) fn guest_text(path: &Path) -> Option<String> {
    path.to_str().map(|text| without_verbatim(text).to_string())
}

/// `path` as the extension spells it: `\\?\C:\x` as `C:\x`.
pub(crate) fn plain(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(text) => PathBuf::from(without_verbatim(text)),
        None => path.to_path_buf(),
    }
}

/// The path the extension gave back (`asked`), spelled as the app gave it when it is one
/// of the paths the app gave (`given`): an app that finds an open document by its path
/// finds it again, whichever way the extension spells it.
pub(crate) fn given_as(asked: &Path, given: &[PathBuf]) -> Option<PathBuf> {
    let asked_plain = plain(asked);
    given
        .iter()
        .rev()
        .find(|path| plain(path) == asked_plain)
        .cloned()
}

fn without_verbatim(text: &str) -> &str {
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        let drive = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\';
        if drive {
            return rest;
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules for Windows' paths are about their text, so every system checks them.
    #[test]
    fn windows_paths_go_to_an_extension_and_back() {
        // What the extension gets: a drive's path without the prefix. A share or a device
        // keeps it, since without it, it is another path.
        for (path, given) in [
            (r"\\?\C:\data\server", r"C:\data\server"),
            (r"\\?\UNC\host\share", r"\\?\UNC\host\share"),
            ("/data/server", "/data/server"),
        ] {
            assert_eq!(guest_text(Path::new(path)).as_deref(), Some(given));
        }
        // What the extension built with `/`, and the file it names.
        for (built, separator, file) in [
            (
                r"\\?\C:\data\server/bin/lls.exe",
                '\\',
                r"\\?\C:\data\server\bin\lls.exe",
            ),
            ("/data/server/bin/lls", '/', "/data/server/bin/lls"),
        ] {
            assert_eq!(local_path(built, separator), PathBuf::from(file));
        }
        // A document goes back to the app as the app spelled it; a path the app never gave
        // is none of its documents.
        let documents = [r"\\?\C:\work\a.txt", r"\\?\C:\work\notes.txt"].map(PathBuf::from);
        for (asked, document) in [
            (r"C:\work\notes.txt", Some(r"\\?\C:\work\notes.txt")),
            (r"C:\work\other.txt", None),
        ] {
            assert_eq!(
                given_as(Path::new(asked), &documents),
                document.map(PathBuf::from),
                "{asked}"
            );
        }
    }
}

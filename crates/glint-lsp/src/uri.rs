//! `file://` URIs from paths and back.
//!
//! A document's URI is made once, when it is opened, and that exact string
//! is used for it from then on. What a server sends back is read as a path
//! and compared as a path: servers spell drive letters and escapes their own
//! way.

use std::path::{Path, PathBuf};

/// The `file://` URI of an absolute `path`.
pub fn from_path(path: &Path) -> String {
    match url::Url::from_file_path(path) {
        Ok(url) => url.into(),
        // A relative path (not something Glint opens): spelled plainly.
        Err(()) => format!("file://{}", path.to_string_lossy().replace('\\', "/")),
    }
}

/// The path a `file://` URI names (`None` for other schemes: `jdt://`,
/// `untitled:`, a server's virtual documents).
pub fn to_path(uri: &str) -> Option<PathBuf> {
    let url = url::Url::parse(uri).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok()
}

/// Whether two paths name the same file as far as text goes (on Windows the
/// case of a drive letter and of the names does not matter).
pub fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn paths_and_uris_round_trip() {
        let path = Path::new("/work/my project/src/ё.rs");
        let uri = from_path(path);
        assert_eq!(uri, "file:///work/my%20project/src/%D1%91.rs");
        assert_eq!(to_path(&uri).as_deref(), Some(path));
        assert_eq!(to_path("jdt://contents/x.class"), None);
        assert_eq!(to_path("not a uri"), None);
    }

    #[cfg(windows)]
    #[test]
    fn paths_and_uris_round_trip() {
        let path = Path::new(r"C:\work\my project\src\main.rs");
        let uri = from_path(path);
        assert_eq!(uri, "file:///C:/work/my%20project/src/main.rs");
        assert_eq!(to_path(&uri).as_deref(), Some(path));
        let lower = to_path("file:///c%3A/work/my%20project/src/main.rs").expect("a path");
        assert!(same_path(&lower, path));
    }
}

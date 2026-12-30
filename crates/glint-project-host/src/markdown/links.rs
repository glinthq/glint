//! Where a link or an image of a Markdown preview points.
//!
//! A path is relative to the Markdown file's folder, or to the workspace root when
//! it starts with `/` (as on GitHub). Only `https:` reaches the network: a link
//! opens in the browser, an image is downloaded. `data:` images are decoded in
//! place. Every other scheme does nothing.

use std::path::{Component, Path, PathBuf};

use glint_platform::num::saturate;

/// Where a click on a link goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// An `https://` page, for the browser.
    Web(String),
    /// A heading of the same file (`#install`).
    Anchor(String),
    /// Another Markdown file, at a heading if the link names one.
    Markdown {
        /// The file.
        path: PathBuf,
        /// The heading's anchor.
        anchor: Option<String>,
    },
    /// Any other file, at a 0-based line if the link names one (`#L42`).
    File {
        /// The file.
        path: PathBuf,
        /// 0-based line.
        line: Option<u32>,
    },
    /// Nothing to do: another scheme, or a path that is not there.
    Nothing,
}

/// Where an image is read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageTarget {
    /// A file on disk.
    File(PathBuf),
    /// An `https://` image, downloaded.
    Web(String),
    /// A `data:` URL, decoded in place.
    Data,
    /// A file that is not there (the path as written).
    Missing(String),
    /// A scheme Glint does not load (`http:`, `file:`, …).
    Blocked(String),
}

/// What the preview needs to resolve paths: the Markdown file's folder and the
/// workspace root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    /// The folder of the Markdown file.
    pub dir: PathBuf,
    /// The workspace root, for paths that start with `/`.
    pub root: Option<PathBuf>,
}

impl Base {
    /// The file a path of the document names (`None` for a `/` path without a root).
    pub fn resolve(&self, path: &str) -> Option<PathBuf> {
        let path = percent_decode(path);
        let joined = match path.strip_prefix('/') {
            Some(rest) => self.root.as_ref()?.join(rest),
            None => self.dir.join(path),
        };
        Some(normalize(&joined))
    }
}

/// The scheme of `url` (`https`, `mailto`), lower case; `None` for a path. One
/// letter is a Windows drive, not a scheme.
pub fn scheme(url: &str) -> Option<String> {
    let colon = url.find(':')?;
    let name = &url[..colon];
    let valid = name.len() > 1
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid.then(|| name.to_ascii_lowercase())
}

/// Where a click on `url` goes. `exists` says whether a file is there and
/// `is_markdown` whether it is Markdown (by its name, as the editor would open it).
pub fn resolve_link(
    url: &str,
    base: &Base,
    exists: impl Fn(&Path) -> bool,
    is_markdown: impl Fn(&Path) -> bool,
) -> LinkTarget {
    let url = url.trim();
    if let Some(scheme) = scheme(url) {
        return if scheme == "https" {
            LinkTarget::Web(url.to_string())
        } else {
            LinkTarget::Nothing
        };
    }
    if let Some(anchor) = url.strip_prefix('#') {
        return if anchor.is_empty() {
            LinkTarget::Nothing
        } else {
            LinkTarget::Anchor(percent_decode(anchor))
        };
    }
    let (path, fragment) = match url.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment)),
        None => (url, None),
    };
    // A query (`?raw=true`) means nothing on disk.
    let path = path.split('?').next().unwrap_or_default();
    if path.is_empty() {
        return LinkTarget::Nothing;
    }
    let Some(path) = base.resolve(path) else {
        return LinkTarget::Nothing;
    };
    if !exists(&path) {
        return LinkTarget::Nothing;
    }
    let fragment = fragment.filter(|f| !f.is_empty());
    if is_markdown(&path) {
        LinkTarget::Markdown {
            path,
            anchor: fragment.map(percent_decode),
        }
    } else {
        LinkTarget::File {
            path,
            line: fragment.and_then(line_of_fragment),
        }
    }
}

/// The 0-based line of a GitHub line fragment: `L42` and `L42-L50` are line 42.
fn line_of_fragment(fragment: &str) -> Option<u32> {
    let first = fragment.split('-').next()?;
    let number: u32 = first.strip_prefix(['L', 'l'])?.parse().ok()?;
    number.checked_sub(1)
}

/// Where the image `url` is read from.
pub fn resolve_image(url: &str, base: &Base, exists: impl Fn(&Path) -> bool) -> ImageTarget {
    let url = url.trim();
    match scheme(url).as_deref() {
        Some("https") => return ImageTarget::Web(url.to_string()),
        Some("data") => return ImageTarget::Data,
        Some(_) => return ImageTarget::Blocked(url.to_string()),
        None => {}
    }
    let path = url.split(['?', '#']).next().unwrap_or_default();
    match base.resolve(path) {
        Some(file) if !path.is_empty() && exists(&file) => ImageTarget::File(file),
        _ => ImageTarget::Missing(url.to_string()),
    }
}

/// `path` with `.` and `..` taken out, without asking the file system.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// `%20` and the like decoded; a broken escape stays as written.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(value) = text
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(value);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// The image a `data:` URL carries: its format and bytes. `None` for a URL that is
/// not an image GPUI decodes, or that does not decode.
pub fn decode_data_url(url: &str) -> Option<(gpui_kit::ImageFormat, Vec<u8>)> {
    use gpui_kit::ImageFormat;
    let rest = url.trim().strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next()?.trim().to_ascii_lowercase();
    let base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    let format = match mime.as_str() {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        "image/svg+xml" => ImageFormat::Svg,
        "image/bmp" => ImageFormat::Bmp,
        "image/tiff" => ImageFormat::Tiff,
        _ => return None,
    };
    let bytes = if base64 {
        decode_base64(data)?
    } else {
        percent_decode(data).into_bytes()
    };
    Some((format, bytes))
}

/// Standard base64, padding optional, whitespace skipped.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    fn value(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    }
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for &c in text.as_bytes() {
        if c == b'=' {
            break;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        acc = (acc << 6) | value(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(saturate::<u8>(acc >> bits));
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Base {
        Base {
            dir: PathBuf::from("/w/proj/docs"),
            root: Some(PathBuf::from("/w/proj")),
        }
    }

    fn there(path: &Path) -> bool {
        [
            "/w/proj/docs/RELEASING.md",
            "/w/proj/README.md",
            "/w/proj/src/main.rs",
            "/w/proj/docs/my notes.md",
        ]
        .iter()
        .any(|p| Path::new(p) == path)
    }

    fn markdown(path: &Path) -> bool {
        path.extension().is_some_and(|e| e == "md")
    }

    fn link(url: &str) -> LinkTarget {
        resolve_link(url, &base(), there, markdown)
    }

    #[test]
    fn resolves_links() {
        assert_eq!(
            link("https://www.gpui.rs"),
            LinkTarget::Web("https://www.gpui.rs".into())
        );
        for url in [
            "http://example.com",
            "mailto:hello@example.com",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "",
            "#",
        ] {
            assert_eq!(link(url), LinkTarget::Nothing, "{url}");
        }
        assert_eq!(
            link("#before-a-release"),
            LinkTarget::Anchor("before-a-release".into())
        );
        assert_eq!(
            link("RELEASING.md"),
            LinkTarget::Markdown {
                path: "/w/proj/docs/RELEASING.md".into(),
                anchor: None
            }
        );
        assert_eq!(
            link("../README.md#install"),
            LinkTarget::Markdown {
                path: "/w/proj/README.md".into(),
                anchor: Some("install".into())
            }
        );
        assert_eq!(
            link("/README.md"),
            LinkTarget::Markdown {
                path: "/w/proj/README.md".into(),
                anchor: None
            },
            "a / path is the workspace root's"
        );
        assert_eq!(
            link("my%20notes.md"),
            LinkTarget::Markdown {
                path: "/w/proj/docs/my notes.md".into(),
                anchor: None
            }
        );
        assert_eq!(
            link("/src/main.rs#L42"),
            LinkTarget::File {
                path: "/w/proj/src/main.rs".into(),
                line: Some(41)
            }
        );
        assert_eq!(
            link("../src/main.rs#L10-L20"),
            LinkTarget::File {
                path: "/w/proj/src/main.rs".into(),
                line: Some(9)
            }
        );
        assert_eq!(
            link("./../src/main.rs"),
            LinkTarget::File {
                path: "/w/proj/src/main.rs".into(),
                line: None
            }
        );
        assert_eq!(link("missing.md"), LinkTarget::Nothing);
        // Without a workspace a `/` path names nothing.
        let alone = Base {
            dir: "/w/proj/docs".into(),
            root: None,
        };
        assert_eq!(
            resolve_link("/README.md", &alone, there, markdown),
            LinkTarget::Nothing
        );
    }

    #[test]
    fn decodes_data_urls() {
        // "GIF8" in base64, and an SVG written out.
        let (format, bytes) = decode_data_url("data:image/gif;base64,R0lGOA==").expect("gif");
        assert_eq!(format, gpui_kit::ImageFormat::Gif);
        assert_eq!(bytes, b"GIF8");
        let (format, bytes) = decode_data_url("data:image/svg+xml,%3Csvg%2F%3E").expect("svg");
        assert_eq!(format, gpui_kit::ImageFormat::Svg);
        assert_eq!(bytes, b"<svg/>");
        assert_eq!(decode_data_url("data:text/plain,hello"), None);
        assert_eq!(decode_data_url("data:image/png;base64,!!"), None);
    }
}

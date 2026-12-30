//! The ACP registry's icons: the entry's `icon`, read when the agent is first shown, at most 64
//! KiB, and kept in `<cache>/agents/icons/<id>.svg`. The registry requires them in one color
//! (`currentColor`), so they are drawn in the text color; one that cannot be read is the first
//! letter of the agent's name.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::http::{self, Patience};
use crate::registry;

/// The largest icon read: a guard, not a choice a person makes.
pub const MAX_ICON: u64 = 64 * 1024;

/// Why an icon was not kept.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// It names no file of the icons' folder.
    #[error("`{0}` is not an agent id")]
    NotAnId(String),
    /// It could not be read.
    #[error(transparent)]
    Http(#[from] http::Error),
    /// What the address gave is something else.
    #[error("{WHAT} at {address} is not an SVG")]
    NotSvg { address: String },
    /// The disk refused it.
    #[error("could not keep {WHAT}: {source}")]
    Keep { path: PathBuf, source: io::Error },
}

/// What an error calls it.
const WHAT: &str = "the agent's icon";

/// Where the icon of the agent `id` is kept; `None` for what is not an
/// agent id (it names one file of the folder).
pub fn path(cache: &Path, id: &str) -> Option<PathBuf> {
    registry::is_agent_id(id).then(|| cache.join("icons").join(format!("{id}.svg")))
}

/// The icon kept for the agent `id`, if one was read.
pub fn kept(cache: &Path, id: &str) -> Option<PathBuf> {
    path(cache, id).filter(|path| path.is_file())
}

/// Reads the icon of the agent `id` from `address` and keeps it: an SVG of
/// at most [`MAX_ICON`] bytes. Anything else keeps nothing.
pub fn fetch(cache: &Path, id: &str, address: &str) -> Result<PathBuf, Error> {
    let path = path(cache, id).ok_or_else(|| Error::NotAnId(id.to_string()))?;
    let mut response = http::get(
        address,
        WHAT,
        Patience {
            total: Some(Duration::from_secs(30)),
            per_read: Duration::from_secs(30),
        },
    )?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_ICON)
        .read_to_vec()
        .map_err(|error| http::Error::network(WHAT, error))?;
    if !is_svg(&bytes) {
        return Err(Error::NotSvg {
            address: address.to_string(),
        });
    }
    match keep(&path, &bytes) {
        Ok(()) => Ok(path),
        Err(source) => Err(Error::Keep { path, source }),
    }
}

/// Whether `bytes` read as an SVG document.
fn is_svg(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        let text = text.trim_start_matches('\u{feff}').trim_start();
        (text.starts_with("<svg") || text.starts_with("<?xml")) && text.contains("<svg")
    })
}

/// Writes `bytes` to `path` whole or not at all.
fn keep(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension(format!("svg.{}.part", std::process::id()));
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, path)
}

#[cfg(test)]
mod tests {
    use glint_platform::num::saturate;

    use super::*;
    use crate::test_server::{Reply, Server};

    const ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="currentColor"/></svg>"#;

    fn temp(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-icons-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        dir
    }

    /// An SVG of at most 64 KiB is kept in `<cache>/icons/<id>.svg`;
    /// anything larger, anything else, or a name that is not an id keeps
    /// nothing.
    #[test]
    fn an_icon_is_read_once_and_kept() {
        let cache = temp("read");
        let big = format!("<svg>{}</svg>", " ".repeat(saturate(MAX_ICON)));
        let server = Server::start(move |path| match path {
            "/gemini.svg" => Reply::ok(ICON),
            "/big.svg" => Reply::ok(big.clone()),
            "/page.html" => Reply::ok("<html>not an icon</html>"),
            _ => Reply::status(404),
        });
        let kept_at = fetch(&cache, "gemini", &server.url("/gemini.svg")).unwrap();
        assert_eq!(kept_at, cache.join("icons").join("gemini.svg"));
        assert_eq!(std::fs::read_to_string(&kept_at).unwrap(), ICON);
        assert_eq!(kept(&cache, "gemini"), Some(kept_at));

        fetch(&cache, "big", &server.url("/big.svg")).unwrap_err();
        fetch(&cache, "page", &server.url("/page.html")).unwrap_err();
        fetch(&cache, "gone", &server.url("/gone.svg")).unwrap_err();
        fetch(&cache, "../x", &server.url("/gemini.svg")).unwrap_err();
        for id in ["big", "page", "gone"] {
            assert_eq!(kept(&cache, id), None, "{id}");
        }
        assert_eq!(path(&cache, "../x"), None);
        std::fs::remove_dir_all(&cache).ok();
    }
}

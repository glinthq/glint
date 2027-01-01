//! What the website shows of a theme or an icon pack, made with Glint's own code.
//!
//! The extension store (`glinthq/extensions`) runs `glint-previews` when it publishes: it takes the
//! archives of the published packs and writes one file, `previews.json`, with the colors of every
//! theme and samples of every pack's icons. The site draws a Glint window from them, so what it shows
//! is what Glint draws, and a new pack is there with its picture without a change of the site.
//!
//! - [`colors`]: the 29 colors of a theme.
//! - [`icons`]: the 30 samples of an icon pack.
//! - [`pack`]: one unpacked extension.
//! - [`store`]: the packs of the store's index, and the file.
//!
//! Nothing here asks the network or uses the machine's fonts: the same packs give the same bytes.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Error, Result, bail, ensure};

pub mod colors;
pub mod icons;
pub mod pack;
pub mod store;

/// The longest reason that is printed.
const MAX_REASON: usize = 1000;

/// `error` with its causes, each said once: the text of a typed error has its source's in it.
pub fn said(error: &Error) -> String {
    let mut text = String::new();
    for cause in error.chain() {
        let words = cause.to_string();
        if text.is_empty() {
            text = words;
        } else if !text.contains(&words) {
            text = format!("{text}: {words}");
        }
    }
    text
}

/// `reason` on one line and not longer than a person reads. It may have words of a pack in it, such
/// as a path with line breaks, and in a log of GitHub Actions a line that starts with `::` can be a
/// command, and so can `##[` anywhere in a line.
fn on_one_line(reason: &str) -> String {
    let mut line = String::new();
    for c in reason.trim().chars() {
        if line.len() > MAX_REASON {
            line.push('…');
            break;
        }
        if c.is_control() {
            line.extend(c.escape_default());
        } else {
            line.push(c);
        }
    }
    line.replace("##[", r"##\[")
}

/// Refuses a folder that has a link in it, as the store does. A path through a link is one file for
/// a check and may be another for the code that reads it.
fn no_links(root: &Path) -> Result<()> {
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let name = || folder.display().to_string();
        for entry in std::fs::read_dir(&folder).with_context(name)? {
            let entry = entry.with_context(name)?;
            let kind = entry.file_type().with_context(name)?;
            if kind.is_symlink() {
                bail!("{} is a link", entry.path().display());
            }
            if kind.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    Ok(())
}

/// The file at `path` with every `..` and link followed, when it is in the folder `root` (a path
/// without them). A pack that names a file elsewhere is refused: what is read here gets published.
fn inside(root: &Path, path: &Path) -> Result<PathBuf> {
    let real = std::fs::canonicalize(path).with_context(|| path.display().to_string())?;
    ensure!(
        real.starts_with(root),
        "{} is outside the extension's folder",
        path.display()
    );
    Ok(real)
}

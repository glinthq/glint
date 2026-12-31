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

use anyhow::{Context as _, Result, ensure};

pub mod colors;
pub mod icons;
pub mod pack;
pub mod store;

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

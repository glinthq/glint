//! VS Code extensions in Glint, without UI.
//!
//! Glint runs no extension code: it takes what an extension *declares* in its
//! `package.json` — color themes, file icon themes, snippets, languages — the
//! parts that are data. An extension that also carries code (`main`,
//! `browser`) gives its declared parts and nothing else (see
//! [`Manifest::has_code`]).
//!
//! - [`Manifest`] reads an extension folder's `package.json` and its
//!   `package.nls.json` strings (`%key%`).
//! - [`scan`] lists the extensions installed in Glint's own folder and in the
//!   VS Code-family editors on this machine ([`Source`]): an extension already
//!   installed in VS Code or Cursor is there without installing it again.
//! - [`install`] unpacks a `.vsix` (a zip, [`vsix`]) into Glint's folder;
//!   [`openvsx`] searches the Open VSX registry and downloads from it.
//! - [`color_theme`] reads a contributed color theme (following `include`),
//!   its colors as written (`glint_theme::vscode` makes a Glint theme of it);
//!   [`icon_theme`] reads a file icon theme into an [`IconTheme`];
//!   [`snippets`] reads snippet files (an extension's, or a user's).
//! - [`tools`] is what Glint knows about the tools its code drives (Prettier, Biome, Ruff), which
//!   come as Glint's extensions, the move of those Glint 0.5 and 0.6 installed into extensions, and
//!   the network and checksum code the downloads share.
//! - [`glint`] is Glint's own extensions: `glint-extension.json`, the language servers they bring
//!   and the programs those download, their folder, their permissions in words.
//! - [`store`] is Glint's extension store: its signed index, search, installing and updating from
//!   it, and the registry's tool.
//!
//! No GPUI here (a crate without a UI): colors stay text and icons paths.
//!
//! Everything here reads files or the network and blocks: call it off the UI
//! thread.

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod color_theme;
pub mod glint;
pub mod icon_theme;
pub mod install;
pub mod json;
pub mod manifest;
pub mod openvsx;
pub mod snippets;
pub mod sources;
pub mod store;
pub mod tools;
pub mod vsix;

/// The bodies of the fuzz targets (`fuzz/`): built for tests and with the `fuzzing` feature only.
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing;

pub use icon_theme::IconTheme;
pub use install::{install, uninstall};
pub use manifest::{
    IconThemeContribution, LanguageContribution, Manifest, SnippetContribution, ThemeContribution,
};
pub use sources::{Extension, Source, other_editors, scan};

#[cfg(test)]
pub(crate) mod test_support;

/// `relative` (as an extension writes it: `./themes/a.json`,
/// `../icons/b.svg`, `/`-separated) under `dir`, with `.` and `..` resolved.
pub(crate) fn resolve(dir: &std::path::Path, relative: &str) -> std::path::PathBuf {
    let mut path = dir.to_path_buf();
    for part in relative.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            part => path.push(part),
        }
    }
    path
}

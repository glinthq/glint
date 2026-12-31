//! Glint's own extensions: a folder with a `glint-extension.json` and the files it names.
//!
//! An extension is data first: the language servers it brings and the programs they download, color
//! themes, file icon themes and snippets (VS Code's shapes). Glint's own code does the work: what
//! runs of an extension is the programs its manifest names, in trusted folders, and its code, in
//! the sandbox of `glint-extension-host`.
//!
//! - [`manifest`] reads `glint-extension.json` and checks it, with the line
//!   and column of each mistake ([`Manifest`], [`Host`]).
//! - [`download`] fetches a manifest's programs: one pinned version from npm
//!   or a GitHub release for each [`System`], checked against the checksum
//!   the manifest pins.
//! - [`installed`] keeps Glint's extensions folder (`<data>/extensions`): its record, installing an
//!   archive ([`install_archive`], for the store), linking an author's folder ([`link_folder`]),
//!   uninstalling.
//! - [`component`] checks an extension's code before it is installed.
//! - [`permissions`] writes what an extension may do in sentences, from its
//!   manifest.
//! - [`stand_in`] is a stand-in npm and GitHub on this machine, for tests.
//!
//! Everything here reads files or the network and blocks: call it off the UI
//! thread.
//!
//! ```no_run
//! use glint_extensions::glint::{self, Host};
//! let host = Host::this_glint(vec![("typescript".into(), "TypeScript".into())]);
//! let root = std::path::Path::new("/data/extensions");
//! for listed in glint::installed::list(root, &host) {
//!     match &listed.extension {
//!         Ok(extension) => println!("{} {}", extension.manifest.name, extension.manifest.version),
//!         Err(why) => println!("{}: {why}", listed.record.id),
//!     }
//! }
//! ```

pub mod component;
pub mod download;
pub mod installed;
pub mod manifest;
#[cfg(test)]
mod panels;
pub mod permissions;
pub mod stand_in;

pub use download::System;
pub use installed::{
    Installed, Listed, Origin, Uninstalled, install_archive, link_folder, uninstall,
};
pub use manifest::{Host, Manifest, ReadError};

/// A Glint that detects the languages the tests name, at version 0.5.0.
#[cfg(test)]
pub(crate) fn test_host() -> Host {
    let languages = [
        ("typescript", "TypeScript"),
        ("typescriptreact", "TypeScript JSX"),
        ("javascript", "JavaScript"),
        ("javascriptreact", "JavaScript JSX"),
        ("rust", "Rust"),
        ("go", "Go"),
        ("markdown", "Markdown"),
        ("python", "Python"),
        ("shellscript", "Shell Script"),
    ];
    Host::new(
        semver::Version::new(0, 5, 0),
        languages
            .iter()
            .map(|(id, name)| (id.to_string(), name.to_string()))
            .collect(),
    )
}

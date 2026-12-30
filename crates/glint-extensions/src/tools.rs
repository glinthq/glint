//! The tools Glint's own code drives: Prettier, Biome and Ruff, which come as Glint's extensions.
//!
//! Their programs are downloaded by the extensions' manifests, as every
//! extension's downloads are ([`crate::glint::download`]). What is left here
//! is what Glint knows about each ([`Tool`]: its name, what Glint runs it as,
//! who makes it), the move of the tools Glint 0.5 and 0.6 installed into
//! extensions ([`migrate`]), a stand-in npm and GitHub for tests
//! ([`stand_in`]), and the network and checksum code the extensions'
//! downloads and the store share.

mod fetch;
mod migrate;
mod source;
pub mod stand_in;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glint_l10n::{Locale, tr};

pub use fetch::{Phase, Progress};
pub(crate) use migrate::remove as remove_earlier;
pub use migrate::{earlier_program, migrate};
pub use source::Sources;
// Shared with Glint's extensions' downloads and the store, inside this crate.
pub(crate) use fetch::{
    Expected, MAX_DOWNLOAD, clean_relative, fetch, is_plain_name, make_executable,
};
pub(crate) use source::{
    agent, file_at, github_latest_tag, host_of, http_error, http_error_text, npm_manifest,
    source_error,
};

/// A tool Glint's own code drives; an extension gives its program (the
/// `tools` contribution).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tool {
    /// Prettier: formats JavaScript, TypeScript, CSS, JSON, Markdown and more.
    Prettier,
    /// Biome: lints and formats JavaScript, TypeScript, JSON and CSS.
    Biome,
    /// Ruff: lints and formats Python.
    Ruff,
}

impl Tool {
    /// Every tool.
    pub const ALL: [Tool; 3] = [Tool::Prettier, Tool::Biome, Tool::Ruff];

    /// Its id in commands, settings and its extension: `prettier`.
    pub fn id(self) -> &'static str {
        match self {
            Tool::Prettier => "prettier",
            Tool::Biome => "biome",
            Tool::Ruff => "ruff",
        }
    }

    /// Its name as its makers write it: `Prettier`.
    pub fn name(self) -> &'static str {
        match self {
            Tool::Prettier => "Prettier",
            Tool::Biome => "Biome",
            Tool::Ruff => "Ruff",
        }
    }

    /// The tool with this id.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.id() == id)
    }

    /// What Glint runs it as, for the extension's permission sentence, in `locale`.
    pub fn role(self, locale: Locale) -> &'static str {
        match self {
            Tool::Prettier => tr!(
                locale,
                "the formatter of JavaScript, TypeScript, CSS, JSON, Markdown and other files"
            ),
            Tool::Biome => tr!(
                locale,
                "the formatter and linter of JavaScript, TypeScript, JSON and CSS files"
            ),
            Tool::Ruff => tr!(locale, "the formatter and linter of Python files"),
        }
    }

    /// Who makes it.
    pub fn maker(self) -> &'static str {
        match self {
            Tool::Prettier => "the Prettier contributors",
            Tool::Biome => "the Biome developers and contributors",
            Tool::Ruff => "Astral",
        }
    }

    /// Its license, as its repository states it.
    pub fn license(self) -> &'static str {
        match self {
            Tool::Prettier | Tool::Ruff => "MIT",
            Tool::Biome => "MIT or Apache-2.0",
        }
    }

    /// When Glint uses it, in one sentence.
    pub fn when_used(self) -> &'static str {
        match self {
            Tool::Prettier => {
                "Glint uses it where a project has a Prettier configuration and no Prettier of its own, or where \"editor.defaultFormatter\" is \"prettier\"."
            }
            Tool::Biome => {
                "Glint lints with it where a project has a biome.json and no Biome of its own, and formats with it where \"editor.defaultFormatter\" is \"biome\"."
            }
            Tool::Ruff => {
                "Glint lints with it where a project has a ruff.toml or [tool.ruff] and no Ruff of its own, and formats with it where \"editor.defaultFormatter\" is \"ruff\"."
            }
        }
    }
}

/// A CPU Glint's extensions have builds for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Arch {
    /// 64-bit ARM (Apple silicon, `arm64`).
    Aarch64,
    /// 64-bit x86 (`x64`, `amd64`).
    X86_64,
}

impl Arch {
    /// Both, for tests that go through every system.
    pub const ALL: [Arch; 2] = [Arch::Aarch64, Arch::X86_64];

    /// The CPU this build runs on; `None` for one there are no builds for.
    pub fn native() -> Option<Self> {
        Self::named(std::env::consts::ARCH)
    }

    /// The CPU of this name, as Rust, npm or a download page spells it.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "aarch64" | "arm64" => Some(Arch::Aarch64),
            "x86_64" | "x64" | "amd64" => Some(Arch::X86_64),
            _ => None,
        }
    }
}

/// Whether the version `latest` is newer than `installed`: by the rules of
/// semantic versions, and for a version that is not one, when the two differ.
pub(crate) fn newer(latest: &str, installed: &str) -> bool {
    match (
        semver::Version::parse(latest),
        semver::Version::parse(installed),
    ) {
        (Ok(latest), Ok(installed)) => latest > installed,
        _ => latest != installed,
    }
}

/// Why a download did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Stopped by its [`Cancel`].
    Stopped,
    /// The source did not answer, or not with what was asked: its host and
    /// why.
    Source(String),
    /// The source publishes no checksum for the download: nothing was
    /// downloaded.
    NoChecksum,
    /// The download does not match its published checksum: it was deleted.
    Checksum,
    /// The download could not be unpacked or put in place: why.
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Stopped => f.write_str("stopped"),
            Error::Source(why) | Error::Failed(why) => f.write_str(why),
            Error::NoChecksum => {
                f.write_str("its source publishes no checksum for it, so it was not downloaded")
            }
            Error::Checksum => {
                f.write_str("the download does not match its published checksum, so it was deleted")
            }
        }
    }
}

impl std::error::Error for Error {}

/// Stops a download that is no longer wanted: [`Cancel::stop`] from any
/// thread.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Stops the downloads that hold this handle.
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether [`Cancel::stop`] was called.
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

//! The formatters a file can be formatted with: Glint's own, a language server's and those
//! extensions declare. Which one a file gets is decided in `project_host/format.rs`.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, PoisonError};

use glint_extensions::tools::Tool;

/// `text`, kept for as long as the app runs: a [`Formatter`] is copied
/// about, and extensions' ids and names are few.
fn interned(text: &str) -> &'static str {
    static KEPT: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = kept.get(text) {
        return found;
    }
    let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
    kept.insert(leaked);
    leaked
}

/// A formatter Glint can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Formatter {
    /// The project's Prettier (or the Prettier extension's).
    Prettier,
    /// Biome's formatter.
    Biome,
    /// Ruff's formatter.
    Ruff,
    /// A language server's formatting.
    Server {
        /// Its id in settings (`rust-analyzer`).
        id: &'static str,
        /// Its name for people.
        name: &'static str,
    },
    /// A formatter an extension declares.
    Extension {
        /// Its id in settings (`shfmt`).
        id: &'static str,
        /// Its name for people.
        name: &'static str,
    },
}

impl Formatter {
    /// The extension's formatter `id`, called `name`.
    pub fn extension(id: &str, name: &str) -> Self {
        Formatter::Extension {
            id: interned(id),
            name: interned(name),
        }
    }

    /// Its id in `editor.defaultFormatter`: `prettier`, the server's id or
    /// the extension's formatter's.
    pub fn id(self) -> &'static str {
        match self {
            Formatter::Prettier => "prettier",
            Formatter::Biome => "biome",
            Formatter::Ruff => "ruff",
            Formatter::Server { id, .. } | Formatter::Extension { id, .. } => id,
        }
    }

    /// Its name for people.
    pub fn name(self) -> &'static str {
        match self {
            Formatter::Prettier => "Prettier",
            Formatter::Biome => "Biome",
            Formatter::Ruff => "Ruff",
            Formatter::Server { name, .. } | Formatter::Extension { name, .. } => name,
        }
    }

    /// The tool that this formatter is, if it is one.
    pub fn tool(self) -> Option<Tool> {
        match self {
            Formatter::Prettier => Some(Tool::Prettier),
            Formatter::Biome => Some(Tool::Biome),
            Formatter::Ruff => Some(Tool::Ruff),
            Formatter::Server { .. } | Formatter::Extension { .. } => None,
        }
    }
}

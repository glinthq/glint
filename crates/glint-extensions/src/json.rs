//! JSON as extensions write it: comments and trailing commas allowed.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// What is wrong with JSON text: the parser's message, with the line and column.
pub type SyntaxError = jsonc_parser::errors::ParseError;

/// Why a JSON file could not be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file could not be read (missing, not readable, not UTF-8).
    #[error("{}: {source}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// The file is not JSON.
    #[error("{}: {source}", path.display())]
    Syntax {
        /// The file.
        path: PathBuf,
        /// Where and what.
        #[source]
        source: SyntaxError,
    },
}

/// `text` parsed as JSON with comments (`package.json` is strict JSON, but
/// themes and snippets are usually JSONC).
pub(crate) fn parse(text: &str) -> Result<Value, SyntaxError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    jsonc_parser::parse_to_serde_value::<Value>(text, &jsonc_parser::ParseOptions::default())
}

/// The file at `path`, parsed as JSON with comments.
pub(crate) fn read(path: &Path) -> Result<Value, Error> {
    let text = std::fs::read_to_string(path).map_err(|source| Error::Read {
        path: path.to_path_buf(),
        source,
    })?;
    parse(&text).map_err(|source| Error::Syntax {
        path: path.to_path_buf(),
        source,
    })
}

/// A string field of `value`.
pub(crate) fn string<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

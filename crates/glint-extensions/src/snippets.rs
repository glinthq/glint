//! Snippet files, as VS Code writes them.
//!
//! A snippet file is JSON with comments: each entry is a snippet named by its
//! key, with `prefix` (a string or several), `body` (a string, or lines),
//! `description`, and in a global file (`*.code-snippets`) `scope`, the
//! languages it is for (`"rust,toml"`; none: every language). Entries that are
//! not snippets (no body) are left out.

use std::path::Path;

use serde_json::Value;

use crate::json;

/// A snippet, as its file says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetDef {
    /// Its name (the entry's key).
    pub name: String,
    /// What typing triggers it (none: only "Insert Snippet").
    pub prefixes: Vec<String>,
    /// Its body (VS Code's snippet syntax), lines joined with `\n`.
    pub body: String,
    /// One line about it.
    pub description: String,
    /// The languages of its `scope` (VS Code ids); `None`: not limited.
    pub scope: Option<Vec<String>>,
}

/// The snippets in the file at `path`.
pub fn read(path: &Path) -> Result<Vec<SnippetDef>, json::Error> {
    Ok(parse(&json::read(path)?))
}

/// The snippets in a snippet file's JSON.
pub fn parse(value: &Value) -> Vec<SnippetDef> {
    let Some(entries) = value.as_object() else {
        return Vec::new();
    };
    let lines = |value: Option<&Value>| -> Option<String> {
        match value? {
            Value::String(text) => Some(text.clone()),
            Value::Array(lines) => Some(
                lines
                    .iter()
                    .map(|line| line.as_str().unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            _ => None,
        }
    };
    entries
        .iter()
        .filter_map(|(name, entry)| {
            let body = lines(entry.get("body"))?;
            let prefixes = match entry.get("prefix") {
                Some(Value::String(prefix)) => vec![prefix.clone()],
                Some(Value::Array(prefixes)) => prefixes
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                _ => Vec::new(),
            };
            let scope = json::string(entry, "scope").map(|scope| {
                scope
                    .split(',')
                    .map(str::trim)
                    .filter(|language| !language.is_empty())
                    .map(str::to_string)
                    .collect()
            });
            Some(SnippetDef {
                name: name.clone(),
                prefixes: prefixes
                    .into_iter()
                    .filter(|prefix| !prefix.trim().is_empty())
                    .collect(),
                body,
                description: lines(entry.get("description")).unwrap_or_default(),
                scope,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_with_one_or_many_prefixes_lines_and_scopes() {
        let value = json::parse(
            r##"{
                // a comment
                "Print to console": {
                    "prefix": "log",
                    "body": ["console.log('$1');", "$2"],
                    "description": "Log output to console"
                },
                "Region": { "prefix": ["#region", "region"], "body": "// #region $0", "scope": "typescript, javascript" },
                "No prefix": { "body": "x" },
                "Not a snippet": { "prefix": "nope" },
                "$schema": "ignored"
            }"##,
        )
        .unwrap();
        let snippets = parse(&value);
        assert_eq!(snippets.len(), 3);
        let log = snippets
            .iter()
            .find(|s| s.name == "Print to console")
            .unwrap();
        assert_eq!(log.prefixes, ["log"]);
        assert_eq!(log.body, "console.log('$1');\n$2");
        assert_eq!(log.description, "Log output to console");
        assert_eq!(log.scope, None);
        let region = snippets.iter().find(|s| s.name == "Region").unwrap();
        assert_eq!(region.prefixes, ["#region", "region"]);
        assert_eq!(
            region.scope.as_deref(),
            Some(&["typescript".to_string(), "javascript".to_string()][..])
        );
        let bare = snippets.iter().find(|s| s.name == "No prefix").unwrap();
        assert!(bare.prefixes.is_empty());
        assert!(parse(&Value::Array(Vec::new())).is_empty());
    }
}

//! Snippets in the editor: the snippets of each language (a GPUI global the
//! app fills from extensions and the user's snippet files), inserting one with
//! its variables resolved, and Tab after a snippet's prefix
//! (`editor.tabCompletion`).
//!
//! The snippet session itself (Tab and ⇧Tab through the tabstops, mirrors)
//! is `glint_text`'s; the view adds `inSnippetMode`, `hasNextTabstop` and
//! `hasPrevTabstop` to its key context for the keymap.

use std::collections::HashMap;
use std::sync::Arc;

use glint_text::RopeExt;
use gpui_kit::{App, Context, Global};

use super::Editor;

/// A snippet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    /// Its name.
    pub name: String,
    /// What Tab expands (none: only "Insert Snippet").
    pub prefixes: Vec<String>,
    /// Its body, in VS Code's snippet syntax.
    pub body: String,
    /// One line about it.
    pub description: String,
    /// Where it comes from ("Rust Snippets", "User").
    pub source: String,
    /// The Glint extension that gives it, by id: an editor whose window's
    /// project turns that extension off does not offer it
    /// ([`crate::EditorOptions::hidden_snippet_extensions`]).
    pub extension: Option<String>,
}

impl Snippet {
    /// Whether one of `hidden` (extension ids) gives it.
    pub fn is_hidden(&self, hidden: &[String]) -> bool {
        self.extension
            .as_ref()
            .is_some_and(|extension| hidden.contains(extension))
    }
}

/// The snippets of every language (a GPUI global).
#[derive(Clone, Debug, Default)]
pub struct Snippets {
    by_language: HashMap<String, Vec<Arc<Snippet>>>,
    /// Snippets for every language.
    everywhere: Vec<Arc<Snippet>>,
}

impl Global for Snippets {}

impl Snippets {
    /// Adds `snippet` for `languages` (VS Code ids; `None`: every language).
    pub fn add(&mut self, languages: Option<&[String]>, snippet: Snippet) {
        let snippet = Arc::new(snippet);
        match languages {
            None => self.everywhere.push(snippet),
            Some(languages) => {
                for language in languages {
                    self.by_language
                        .entry(language.clone())
                        .or_default()
                        .push(snippet.clone());
                }
            }
        }
    }

    /// The snippets of `language` (`plaintext` for none), those for every
    /// language last.
    pub fn for_language(&self, language: &str) -> Vec<Arc<Snippet>> {
        self.by_language
            .get(language)
            .into_iter()
            .flatten()
            .chain(&self.everywhere)
            .cloned()
            .collect()
    }

    /// The snippet whose prefix `before` (the text before the caret) ends
    /// with, the longest prefix winning, and that prefix's length in bytes. A
    /// prefix starting with a word character must start a word (`xfn` does
    /// not end with the prefix `fn`). The snippets of the extensions `hidden`
    /// (ids) do not count.
    pub fn by_prefix_except(
        &self,
        language: &str,
        before: &str,
        hidden: &[String],
    ) -> Option<(Arc<Snippet>, usize)> {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        self.for_language(language)
            .into_iter()
            .filter(|snippet| !snippet.is_hidden(hidden))
            .flat_map(|snippet| {
                snippet
                    .prefixes
                    .iter()
                    .filter(|prefix| {
                        let Some(rest) = before.strip_suffix(prefix.as_str()) else {
                            return false;
                        };
                        let starts_word = prefix.chars().next().is_some_and(word);
                        !(starts_word && rest.chars().next_back().is_some_and(word))
                    })
                    .map(|prefix| prefix.len())
                    .max()
                    .map(|len| (snippet.clone(), len))
            })
            .max_by_key(|(_, len)| *len)
    }
}

/// Makes `snippets` the snippets of every editor.
pub fn set_snippets(snippets: Snippets, cx: &mut App) {
    cx.set_global(snippets);
}

/// The snippets of `language` (`plaintext` for none).
pub fn snippets_for(language: &str, cx: &App) -> Vec<Arc<Snippet>> {
    cx.try_global::<Snippets>()
        .map(|snippets| snippets.for_language(language))
        .unwrap_or_default()
}

/// A random number below `bound` (snippet variables: not for secrets).
fn random(bound: u64) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    hasher.finish() % bound.max(1)
}

fn uuid() -> String {
    let hex: String = (0..4).map(|_| format!("{:08x}", random(1 << 32))).collect();
    // Version 4, RFC 4122 variant.
    format!(
        "{}-{}-4{}-{:x}{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        8 + random(4),
        &hex[17..20],
        &hex[20..32]
    )
}

/// The value of a date, time or random variable (`CURRENT_YEAR`, `UUID` …).
fn clock_variable(name: &str) -> Option<String> {
    use chrono::{Datelike, Local, Timelike};
    let now = Local::now();
    Some(match name {
        "CURRENT_YEAR" => now.year().to_string(),
        "CURRENT_YEAR_SHORT" => format!("{:02}", now.year() % 100),
        "CURRENT_MONTH" => format!("{:02}", now.month()),
        "CURRENT_MONTH_NAME" => now.format("%B").to_string(),
        "CURRENT_MONTH_NAME_SHORT" => now.format("%b").to_string(),
        "CURRENT_DATE" => format!("{:02}", now.day()),
        "CURRENT_DAY_NAME" => now.format("%A").to_string(),
        "CURRENT_DAY_NAME_SHORT" => now.format("%a").to_string(),
        "CURRENT_HOUR" => format!("{:02}", now.hour()),
        "CURRENT_MINUTE" => format!("{:02}", now.minute()),
        "CURRENT_SECOND" => format!("{:02}", now.second()),
        "CURRENT_SECONDS_UNIX" => now.timestamp().to_string(),
        "CURRENT_TIMEZONE_OFFSET" => now.format("%:z").to_string(),
        "RANDOM" => format!("{:06}", random(1_000_000)),
        "RANDOM_HEX" => format!("{:06x}", random(1 << 24)),
        "UUID" => uuid(),
        _ => return None,
    })
}

impl Editor {
    /// The value of a snippet variable this view knows: the file's
    /// (`TM_FILENAME` …), the clipboard, the language's comment tokens, dates
    /// and random values. The selection and line variables are
    /// `glint_text`'s.
    fn snippet_variable(&self, name: &str, cx: &App) -> Option<String> {
        let doc = self.document.read(cx);
        let path = doc.path();
        let text = |value: Option<&std::ffi::OsStr>| {
            Some(
                value
                    .map(|v| v.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
        };
        let language = doc.language();
        match name {
            "TM_FILENAME" => text(path.and_then(|p| p.file_name())),
            "TM_FILENAME_BASE" => text(path.and_then(|p| p.file_stem())),
            "TM_DIRECTORY" => text(path.and_then(|p| p.parent()).map(|p| p.as_os_str())),
            "TM_FILEPATH" | "RELATIVE_FILEPATH" => text(path.map(|p| p.as_os_str())),
            "CLIPBOARD" => Some(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default(),
            ),
            "WORKSPACE_NAME" | "WORKSPACE_FOLDER" => Some(String::new()),
            "LINE_COMMENT" => Some(
                language
                    .and_then(|l| l.line_comment())
                    .unwrap_or_default()
                    .to_string(),
            ),
            "BLOCK_COMMENT_START" => Some(
                language
                    .and_then(|l| l.block_comment())
                    .map(|(start, _)| start)
                    .unwrap_or_default()
                    .to_string(),
            ),
            "BLOCK_COMMENT_END" => Some(
                language
                    .and_then(|l| l.block_comment())
                    .map(|(_, end)| end)
                    .unwrap_or_default()
                    .to_string(),
            ),
            other => clock_variable(other),
        }
    }

    /// Inserts the snippet `body` at every selection (`editor.action.insertSnippet`).
    pub fn insert_snippet(&mut self, body: &str, cx: &mut Context<Self>) {
        self.insert_snippet_replacing(body, 0, cx);
    }

    /// The variables a snippet may use that this view resolves, resolved now
    /// (the edit itself cannot reach the app).
    pub(crate) fn snippet_variables(&self, cx: &App) -> HashMap<&'static str, Option<String>> {
        VARIABLES
            .iter()
            .map(|name| (*name, self.snippet_variable(name, cx)))
            .collect()
    }

    fn insert_snippet_replacing(&mut self, body: &str, prefix: usize, cx: &mut Context<Self>) {
        let variables = self.snippet_variables(cx);
        let body = body.to_string();
        self.edit(false, cx, move |t, out| {
            let variable = |name: &str| variables.get(name).cloned().flatten();
            out.extend(t.insert_snippet(&body, prefix, &variable));
        });
    }

    /// The language id snippets are looked up by (`plaintext` for none).
    pub fn snippet_language(&self, cx: &App) -> &'static str {
        self.document
            .read(cx)
            .language()
            .map_or("plaintext", |language| language.as_str())
    }

    /// Tab after a snippet's prefix: inserts the snippet in place of the
    /// prefix at every caret and returns `true`; `false` when Tab should do
    /// what it does (completion off, a selection, no prefix before a caret).
    pub(crate) fn tab_complete(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.options.tab_completion || self.selections.iter().any(|s| !s.is_empty()) {
            return false;
        }
        let Some(snippets) = cx.try_global::<Snippets>() else {
            return false;
        };
        let language = self.snippet_language(cx);
        let found = {
            let rope = self.document.read(cx).text();
            let before = |head: usize| {
                let row = rope.row_of(head);
                rope.text_in(rope.line_start(row)..head)
            };
            let primary = self.selections.primary().head;
            snippets
                .by_prefix_except(
                    language,
                    &before(primary),
                    &self.options.hidden_snippet_extensions,
                )
                .filter(|(_, len)| {
                    // Every caret has the same prefix before it.
                    let prefix = before(primary);
                    let prefix = &prefix[prefix.len() - len..];
                    self.selections
                        .iter()
                        .all(|s| before(s.head).ends_with(prefix))
                })
        };
        let Some((snippet, len)) = found else {
            return false;
        };
        self.insert_snippet_replacing(&snippet.body.clone(), len, cx);
        true
    }
}

/// The variables a view resolves for `glint_text` (resolved before the edit,
/// which cannot reach the app).
const VARIABLES: &[&str] = &[
    "TM_FILENAME",
    "TM_FILENAME_BASE",
    "TM_DIRECTORY",
    "TM_FILEPATH",
    "RELATIVE_FILEPATH",
    "CLIPBOARD",
    "WORKSPACE_NAME",
    "WORKSPACE_FOLDER",
    "LINE_COMMENT",
    "BLOCK_COMMENT_START",
    "BLOCK_COMMENT_END",
    "CURRENT_YEAR",
    "CURRENT_YEAR_SHORT",
    "CURRENT_MONTH",
    "CURRENT_MONTH_NAME",
    "CURRENT_MONTH_NAME_SHORT",
    "CURRENT_DATE",
    "CURRENT_DAY_NAME",
    "CURRENT_DAY_NAME_SHORT",
    "CURRENT_HOUR",
    "CURRENT_MINUTE",
    "CURRENT_SECOND",
    "CURRENT_SECONDS_UNIX",
    "CURRENT_TIMEZONE_OFFSET",
    "RANDOM",
    "RANDOM_HEX",
    "UUID",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(name: &str, prefixes: &[&str]) -> Snippet {
        Snippet {
            name: name.into(),
            prefixes: prefixes.iter().map(|p| p.to_string()).collect(),
            body: format!("<{name}>"),
            description: String::new(),
            source: "test".into(),
            extension: None,
        }
    }

    /// The snippets of an extension the window's project turns off do not expand; others' do.
    #[test]
    fn hidden_extensions_do_not_expand() {
        let mut snippets = Snippets::default();
        let from = |name: &str, extension: &str| Snippet {
            extension: Some(extension.into()),
            ..snippet(name, &["hello"])
        };
        snippets.add(Some(&["rust".into()]), from("Dusk hello", "dusk"));
        let found = |snippets: &Snippets, hidden: &[String]| {
            snippets
                .by_prefix_except("rust", "hello", hidden)
                .map(|(s, _)| s.name.clone())
        };
        assert_eq!(found(&snippets, &[]), Some("Dusk hello".into()));
        assert_eq!(found(&snippets, &["dusk".into()]), None);
        assert_eq!(
            found(&snippets, &["dawn".into()]),
            Some("Dusk hello".into())
        );
        // A snippet of the user's, or of a VS Code extension, is never hidden.
        snippets.add(Some(&["rust".into()]), snippet("mine", &["hello"]));
        assert_eq!(found(&snippets, &["dusk".into()]), Some("mine".into()));
        assert!(snippets.for_language("rust")[0].is_hidden(&["dusk".into()]));
    }

    #[test]
    fn prefixes_by_language_longest_first_on_a_word_start() {
        let mut snippets = Snippets::default();
        snippets.add(Some(&["rust".into()]), snippet("fn", &["fn"]));
        snippets.add(Some(&["rust".into()]), snippet("pub fn", &["pfn", "pubfn"]));
        snippets.add(None, snippet("todo", &["todo", "#todo"]));
        let found = |before: &str| {
            snippets
                .by_prefix_except("rust", before, &[])
                .map(|(s, len)| (s.name.clone(), len))
        };
        assert_eq!(found("    fn"), Some(("fn".into(), 2)));
        assert_eq!(found("let x = pubfn"), Some(("pub fn".into(), 5)));
        assert_eq!(found("xfn"), None, "inside a word");
        assert_eq!(found("(fn"), Some(("fn".into(), 2)));
        assert_eq!(
            found("a#todo"),
            Some(("todo".into(), 5)),
            "not a word prefix"
        );
        assert_eq!(
            found("todo"),
            Some(("todo".into(), 4)),
            "for every language"
        );
        assert!(snippets.by_prefix_except("python", "fn", &[]).is_none());
        assert_eq!(snippets.for_language("python").len(), 1);
    }

    #[test]
    fn clock_and_random_variables() {
        assert_eq!(clock_variable("CURRENT_YEAR").unwrap().len(), 4);
        assert_eq!(clock_variable("CURRENT_MONTH").unwrap().len(), 2);
        assert_eq!(clock_variable("RANDOM").unwrap().len(), 6);
        assert_eq!(clock_variable("RANDOM_HEX").unwrap().len(), 6);
        let id = uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert!(clock_variable("NOPE").is_none());
    }
}

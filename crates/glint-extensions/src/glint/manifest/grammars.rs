//! TextMate JSON grammars in a Glint extension. The index carries only the metadata.
//! Only the installation reader opens the files, never the index or the UI.

use std::collections::BTreeSet;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Manifest, ObjectProp, ReadError, Reader, is_plain_name, range_of};

const MAX_GRAMMARS: usize = 32;
const MAX_FILE: usize = 2 * 1024 * 1024;
const MAX_PACK: usize = 4 * 1024 * 1024;

/// A TextMate grammar and its place in this extension's private set of scopes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarContribution {
    /// A language a person can select, or `None` for an embedded grammar.
    pub language: Option<GrammarLanguage>,
    /// The name other grammars in the same extension can include.
    pub scope_name: String,
    /// The JSON file, relative to the extension root.
    pub path: PathBuf,
    /// The checked JSON after [`Manifest::read`]. An index or [`Manifest::parse`] has none.
    pub source: Option<Arc<str>>,
}

/// A selectable language. Its id need not be a language with a built-in parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarLanguage {
    /// The id used in `files.associations`.
    pub id: String,
    /// The name in the language picker.
    pub label: String,
    /// Literal suffixes, including the first dot.
    pub extensions: Vec<String>,
    /// Exact file names, without a folder.
    pub filenames: Vec<String>,
    /// What the comment commands write.
    pub comments: CommentTokens,
}

/// The tokens around a comment. A grammar only colors comments and cannot say it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommentTokens {
    /// Comments out the rest of a line.
    pub line: Option<String>,
    /// Opens and closes a comment.
    pub block: Option<(String, String)>,
}

impl GrammarLanguage {
    /// Rank a literal file name above a suffix and longer suffixes above shorter ones.
    /// The signed catalog and installed extensions use exactly the same matching rules.
    pub fn rank(&self, name: &str) -> Option<usize> {
        if self.filenames.iter().any(|f| f.eq_ignore_ascii_case(name)) {
            return Some(usize::MAX);
        }
        self.extensions
            .iter()
            .filter(|ext| {
                name.get(name.len().saturating_sub(ext.len())..)
                    .is_some_and(|tail| tail.eq_ignore_ascii_case(ext))
            })
            .map(String::len)
            .max()
    }
}

fn identifier(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= 128
        && word.starts_with(|c: char| c.is_ascii_alphanumeric())
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".+-_".contains(c))
}

fn file_name(name: &str) -> bool {
    name.len() <= 255
        && is_plain_name(name)
        && !name.contains(['*', '?'])
        && !name.chars().any(char::is_control)
}

impl<'a> Reader<'a> {
    pub(super) fn grammars(
        &self,
        prop: &ObjectProp<'a>,
    ) -> Result<Vec<GrammarContribution>, ReadError> {
        let items = self.list(prop)?;
        if items.len() > MAX_GRAMMARS {
            return Err(self.error(
                range_of(&prop.value),
                format!("at most {MAX_GRAMMARS} grammars per extension"),
            ));
        }
        let mut scopes = BTreeSet::new();
        let mut languages = BTreeSet::new();
        let mut out = Vec::new();
        for item in items {
            let object = self.object(item, "a grammar")?;
            let fields = self.fields(
                object,
                &[
                    "path",
                    "scopeName",
                    "language",
                    "label",
                    "extensions",
                    "filenames",
                    "comments",
                ],
            )?;
            let path = self.inner_path(self.required(&fields, "path", object)?)?;
            let scope_name = self.text(self.required(&fields, "scopeName", object)?)?;
            if !identifier(&scope_name) || !scopes.insert(scope_name.clone()) {
                return Err(self.error(
                    range_of(item),
                    "a grammar needs a unique TextMate scope name",
                ));
            }
            let language = if let Some(language) = fields.get("language") {
                let id = self.text(language)?;
                // Configure Snippets uses the id as a file stem on every platform.
                let stem = id
                    .split('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if !identifier(&id)
                    || id == "plaintext"
                    || super::DEVICE_NAMES.contains(&stem.as_str())
                    || !languages.insert(id.clone())
                {
                    return Err(self.error(
                        range_of(&language.value),
                        "an invalid or duplicate grammar language id",
                    ));
                }
                let label = self.text(self.required(&fields, "label", object)?)?;
                if label.len() > 128 || label.chars().any(char::is_control) {
                    return Err(
                        self.error(range_of(item), "a grammar label must be one short line")
                    );
                }
                let extensions = self.optional_strings(&fields, "extensions")?;
                let filenames = self.optional_strings(&fields, "filenames")?;
                if extensions.is_empty() && filenames.is_empty() {
                    return Err(self.error(
                        range_of(item),
                        "a language needs file extensions or file names",
                    ));
                }
                if extensions
                    .iter()
                    .any(|s| !s.strip_prefix('.').is_some_and(file_name))
                    || filenames.iter().any(|s| !file_name(s))
                    || extensions.len() + filenames.len() > 256
                {
                    return Err(self.error(
                        range_of(item),
                        "expected up to 256 literal file names or suffixes starting with a dot",
                    ));
                }
                let comments = match fields.get("comments") {
                    Some(comments) => self.comments(comments)?,
                    None => CommentTokens::default(),
                };
                Some(GrammarLanguage {
                    id,
                    label,
                    extensions,
                    filenames,
                    comments,
                })
            } else {
                if fields.len() != 2 {
                    return Err(self.error(
                        range_of(item),
                        "an embedded grammar takes only `scopeName` and `path`",
                    ));
                }
                None
            };
            out.push(GrammarContribution {
                language,
                scope_name,
                path: PathBuf::from(path),
                source: None,
            });
        }
        if !items.is_empty() && languages.is_empty() {
            return Err(self.error(range_of(&prop.value), "no grammar declares a language"));
        }
        Ok(out)
    }

    /// `comments`, with the names VS Code gives them in a language's configuration.
    fn comments(&self, prop: &ObjectProp<'a>) -> Result<CommentTokens, ReadError> {
        let object = self.object(&prop.value, "the comment tokens")?;
        let fields = self.fields(object, &["lineComment", "blockComment"])?;
        // They are written into the person's file. Liquid's own has spaces inside.
        let token = |token: &str| {
            (1..=32).contains(&token.len())
                && token.trim() == token
                && !token.contains(char::is_control)
        };
        let line = match fields.get("lineComment") {
            Some(line) => Some(self.text(line)?),
            None => None,
        };
        let mut block = self.optional_strings(&fields, "blockComment")?;
        let block = match (fields.get("blockComment"), block.pop(), block.pop()) {
            (None, ..) => None,
            (Some(_), Some(close), Some(open)) if block.is_empty() => Some((open, close)),
            (Some(block), ..) => {
                return Err(self.error(
                    range_of(&block.value),
                    "`blockComment` needs the opening and the closing token",
                ));
            }
        };
        let pair = block.iter().flat_map(|(open, close)| [open, close]);
        if (line.is_none() && block.is_none()) || !line.iter().chain(pair).all(|t| token(t)) {
            return Err(self.error(
                range_of(&prop.value),
                "expected comment tokens of up to 32 characters, with no space around them",
            ));
        }
        Ok(CommentTokens { line, block })
    }
}

/// The reason a grammar file cannot be used, with its path.
#[derive(Debug, thiserror::Error)]
pub enum GrammarError {
    /// Reading the extension folder or one of its grammar files failed.
    #[error("{}: {source}", path.display())]
    Read {
        /// The folder or file that could not be read.
        path: PathBuf,
        /// The filesystem's error.
        source: io::Error,
    },
    /// The resolved file is outside the extension or is not a regular file.
    #[error("{}: expected a regular file inside the extension", .0.display())]
    Outside(PathBuf),
    /// The file would exceed the size limit.
    #[error("{}: grammar file or pack exceeds the size limit", .0.display())]
    TooLarge(PathBuf),
    /// The grammar is not JSON.
    #[error("{}: {source}", path.display())]
    Json {
        /// The grammar file.
        path: PathBuf,
        /// The JSON reader's diagnostic.
        source: serde_json::Error,
    },
    /// The scope does not match, or a pattern is malformed.
    #[error("{}: expected a TextMate grammar with scope {scope} and a list of patterns", path.display())]
    Invalid {
        /// The grammar file.
        path: PathBuf,
        /// The scope in the manifest.
        scope: String,
    },
}

impl From<GrammarError> for ReadError {
    fn from(error: GrammarError) -> Self {
        Self::Grammar(error.into())
    }
}

impl Manifest {
    /// The languages that appear in the picker and permission list, in declaration order.
    pub fn grammar_languages(&self) -> impl Iterator<Item = &GrammarLanguage> {
        self.grammars.iter().filter_map(|g| g.language.as_ref())
    }

    /// The same check runs in the store, in staging before replacing a good copy and at load.
    pub(crate) fn read_grammars(&mut self, dir: &Path) -> Result<(), ReadError> {
        if self.grammars.is_empty() {
            return Ok(());
        }
        let root = dir.canonicalize().map_err(|source| GrammarError::Read {
            path: dir.to_path_buf(),
            source,
        })?;
        let mut remaining = MAX_PACK;
        for grammar in &mut self.grammars {
            let text = read(&root, grammar, remaining.min(MAX_FILE))?;
            remaining -= text.len();
            grammar.source = Some(text.into());
        }
        Ok(())
    }
}

fn read(root: &Path, grammar: &GrammarContribution, limit: usize) -> Result<String, GrammarError> {
    let path = root.join(&grammar.path);
    let failed = |source| GrammarError::Read {
        path: path.clone(),
        source,
    };
    let resolved = path.canonicalize().map_err(failed)?;
    if !resolved.starts_with(root) || !resolved.is_file() {
        return Err(GrammarError::Outside(path));
    }
    let mut text = String::new();
    std::fs::File::open(resolved)
        .map_err(failed)?
        .take(limit as u64 + 1)
        .read_to_string(&mut text)
        .map_err(failed)?;
    if text.len() > limit {
        return Err(GrammarError::TooLarge(path));
    }
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    validate(&text, &grammar.scope_name, path)?;
    Ok(text)
}

fn validate(text: &str, scope: &str, path: PathBuf) -> Result<(), GrammarError> {
    let json: serde_json::Value =
        serde_json::from_str(text).map_err(|source| GrammarError::Json {
            path: path.clone(),
            source,
        })?;
    if json.get("scopeName").and_then(serde_json::Value::as_str) != Some(scope)
        || !json
            .get("patterns")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|rules| !rules.is_empty())
        || !rules_are_valid(&json)
    {
        return Err(GrammarError::Invalid {
            path,
            scope: scope.to_owned(),
        });
    }
    Ok(())
}

/// Check every nested list, including those under repositories and capture groups.
/// The engine intentionally skips malformed children. Reject them before replacing a pack.
fn rules_are_valid(rule: &serde_json::Value) -> bool {
    use serde_json::Value;
    let Some(fields) = rule.as_object() else {
        return false;
    };
    for key in [
        "name",
        "contentName",
        "include",
        "match",
        "begin",
        "end",
        "while",
    ] {
        if fields.get(key).is_some_and(|item| !item.is_string()) {
            return false;
        }
    }
    if let Some(patterns) = fields.get("patterns") {
        let Some(list) = patterns.as_array() else {
            return false;
        };
        if !list.iter().all(|item| {
            let opens = ["include", "match", "begin"].into_iter().any(|key| {
                item.get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
            });
            let groups = item
                .get("patterns")
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty());
            (opens || groups) && rules_are_valid(item)
        }) {
            return false;
        }
    }
    for key in ["repository", "injections"] {
        if let Some(value) = fields.get(key)
            && !value
                .as_object()
                .is_some_and(|entries| entries.values().all(rules_are_valid))
        {
            return false;
        }
    }
    for key in ["captures", "beginCaptures", "endCaptures", "whileCaptures"] {
        if let Some(captures) = fields.get(key) {
            match captures {
                Value::Object(entries) if entries.values().all(rules_are_valid) => {}
                Value::Array(entries) if entries.iter().all(rules_are_valid) => {}
                _ => return false,
            }
        }
    }
    true
}

#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn fuzz_grammar(text: &str) {
    std::hint::black_box(validate(
        text,
        "source.sample",
        PathBuf::from("sample.json"),
    ))
    .ok();
}

//! What the answers to feature requests mean in Glint's terms: byte ranges
//! of the text the request was made against, Markdown, paths.
//!
//! Answers are read leniently, field by field: an item a server shaped
//! oddly is skipped, not the whole answer.

use std::ops::Range;
use std::path::{Path, PathBuf};

use glint_text::{Point, Rope, RopeExt};
use serde_json::Value;

use crate::position::Encoding;
use crate::uri;

/// The protocol's `CompletionItemKind`, by name.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    Text,
    Method,
    Function,
    Constructor,
    Field,
    Variable,
    Class,
    Interface,
    Module,
    Property,
    Unit,
    Value,
    Enum,
    Keyword,
    Snippet,
    Color,
    File,
    Reference,
    Folder,
    EnumMember,
    Constant,
    Struct,
    Event,
    Operator,
    TypeParameter,
}

impl CompletionKind {
    /// The kind of protocol value `kind` (1–25).
    pub fn from_lsp(kind: u64) -> Option<Self> {
        use CompletionKind::*;
        const ALL: [CompletionKind; 25] = [
            Text,
            Method,
            Function,
            Constructor,
            Field,
            Variable,
            Class,
            Interface,
            Module,
            Property,
            Unit,
            Value,
            Enum,
            Keyword,
            Snippet,
            Color,
            File,
            Reference,
            Folder,
            EnumMember,
            Constant,
            Struct,
            Event,
            Operator,
            TypeParameter,
        ];
        ALL.get(usize::try_from(kind.checked_sub(1)?).ok()?)
            .copied()
    }
}

/// One completion, ready to insert.
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    /// What the list shows.
    pub label: String,
    /// Shown right after the label, dimmed (`(…)`, a signature).
    pub label_detail: Option<String>,
    /// Shown at the right of the row (a type, a module).
    pub detail: Option<String>,
    /// Documentation, as Markdown.
    pub documentation: Option<String>,
    /// Its kind.
    pub kind: Option<CompletionKind>,
    /// What typing is matched against.
    pub filter_text: String,
    /// The server's order.
    pub sort_text: String,
    /// The server wants it selected first.
    pub preselect: bool,
    /// It is deprecated.
    pub deprecated: bool,
    /// The bytes it replaces in the text the request was made against (the
    /// typed prefix, usually; it ends at the caret or after it).
    pub replace: Range<usize>,
    /// The text inserted there.
    pub insert: String,
    /// Where the caret goes inside `insert` (a snippet's `$0`), else its end.
    pub cursor: Option<usize>,
    /// The snippet it inserts (VS Code syntax: `push(${1:value})$0`), when the
    /// server sent one; `insert` is its text without tabstops.
    pub snippet: Option<String>,
    /// Other edits made with it (an import), in the same text.
    pub additional_edits: Vec<(Range<usize>, String)>,
    /// The item as the server sent it (resolve sends it back).
    pub item: Value,
}

/// A completion answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Completions {
    /// The items, in the server's order.
    pub items: Vec<Completion>,
    /// Typing more must ask again (the server did not send everything).
    pub incomplete: bool,
}

/// Whether `ch` continues an identifier (what typing filters completions by).
pub fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// The start of the word that ends at `offset` of `text`.
pub fn word_start(text: &Rope, offset: usize) -> usize {
    let offset = offset.min(text.len());
    let row = text.row_of(offset);
    let line_start = text.line_start(row);
    let before = text.text_in(line_start..offset);
    let mut start = offset;
    for ch in before.chars().rev() {
        if !is_word_char(ch) {
            break;
        }
        start -= ch.len_utf8();
    }
    start
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Object(markup) => markup
            .get("value")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
    .filter(|s| !s.trim().is_empty())
}

fn range_of(value: &Value, text: &Rope, encoding: Encoding) -> Option<Range<usize>> {
    let range: gen_lsp_types::Range = serde_json::from_value(value.clone()).ok()?;
    Some(encoding.byte_range(text, &range))
}

/// Reads a completion answer given for byte `offset` of `text`.
pub fn completions(answer: Value, text: &Rope, encoding: Encoding, offset: usize) -> Completions {
    let (items, incomplete, defaults) = match answer {
        Value::Array(items) => (items, false, Value::Null),
        Value::Object(mut list) => (
            match list.remove("items") {
                Some(Value::Array(items)) => items,
                _ => Vec::new(),
            },
            list.get("isIncomplete")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            list.remove("itemDefaults").unwrap_or(Value::Null),
        ),
        _ => (Vec::new(), false, Value::Null),
    };
    let offset = offset.min(text.len());
    let word = word_start(text, offset)..offset;
    let default_range = match &defaults["editRange"] {
        Value::Object(range) if range.contains_key("insert") => {
            range_of(&defaults["editRange"]["insert"], text, encoding)
        }
        Value::Object(_) => range_of(&defaults["editRange"], text, encoding),
        _ => None,
    };
    let default_format = defaults["insertTextFormat"].as_u64();
    let line = text.line_range(text.row_of(offset));
    // A range must be on the caret's line and hold the caret.
    let usable = |range: &Range<usize>| {
        range.start <= offset
            && range.end >= offset
            && range.start >= line.start
            && range.end <= line.end
    };
    let items = items
        .into_iter()
        .filter_map(|item| {
            let label = item["label"].as_str()?.to_string();
            let edit = &item["textEdit"];
            let (replace, new_text) = if edit.is_object() {
                let range = if edit.get("insert").is_some() {
                    range_of(&edit["insert"], text, encoding)
                } else {
                    range_of(&edit["range"], text, encoding)
                };
                (range, edit["newText"].as_str().map(str::to_string))
            } else if let Some(range) = default_range.clone() {
                let new_text = item["textEditText"]
                    .as_str()
                    .or(item["insertText"].as_str())
                    .map(str::to_string);
                (Some(range), new_text)
            } else {
                (None, item["insertText"].as_str().map(str::to_string))
            };
            let replace = replace.filter(usable).unwrap_or_else(|| word.clone());
            let new_text = new_text.unwrap_or_else(|| label.clone());
            let snippet = item["insertTextFormat"].as_u64().or(default_format) == Some(2);
            let (insert, cursor, snippet) = if snippet {
                let (insert, cursor) = snippet_text(&new_text);
                (insert, Some(cursor), Some(new_text))
            } else {
                (new_text, None, None)
            };
            let additional_edits = item["additionalTextEdits"]
                .as_array()
                .map(|edits| {
                    edits
                        .iter()
                        .filter_map(|edit| {
                            let range = range_of(&edit["range"], text, encoding)?;
                            Some((range, edit["newText"].as_str()?.to_string()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let tags = item["tags"].as_array();
            Some(Completion {
                label_detail: item["labelDetails"]["detail"].as_str().map(str::to_string),
                detail: item["labelDetails"]["description"]
                    .as_str()
                    .or(item["detail"].as_str())
                    .map(str::to_string)
                    .filter(|d| !d.is_empty()),
                documentation: text_of(&item["documentation"]),
                kind: item["kind"].as_u64().and_then(CompletionKind::from_lsp),
                filter_text: item["filterText"].as_str().unwrap_or(&label).to_string(),
                sort_text: item["sortText"].as_str().unwrap_or(&label).to_string(),
                preselect: item["preselect"].as_bool().unwrap_or(false),
                deprecated: item["deprecated"].as_bool().unwrap_or(false)
                    || tags.is_some_and(|tags| tags.iter().any(|t| t.as_u64() == Some(1))),
                replace,
                insert,
                cursor,
                snippet,
                additional_edits,
                label,
                item,
            })
        })
        .collect();
    Completions { items, incomplete }
}

/// What a resolved item adds: its documentation and detail.
pub fn resolved(item: &Value) -> (Option<String>, Option<String>) {
    (
        text_of(&item["documentation"]),
        item["detail"]
            .as_str()
            .map(str::to_string)
            .filter(|d| !d.is_empty()),
    )
}

/// What to show over a symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverInfo {
    /// The text, as Markdown.
    pub markdown: String,
    /// The bytes it is about (the hover stays while the pointer is in them).
    pub range: Option<Range<usize>>,
}

fn marked(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) if o.contains_key("language") => {
            let language = o.get("language").and_then(Value::as_str).unwrap_or("");
            let code = o.get("value").and_then(Value::as_str).unwrap_or("");
            Some(format!("```{language}\n{}\n```", code.trim_end()))
        }
        Value::Object(o) => o.get("value").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
    .filter(|s| !s.trim().is_empty())
}

/// Reads a hover answer about `text`.
pub fn hover(answer: Value, text: &Rope, encoding: Encoding) -> Option<HoverInfo> {
    let contents = &answer["contents"];
    let markdown = match contents {
        Value::Array(parts) => {
            let parts: Vec<String> = parts.iter().filter_map(marked).collect();
            (!parts.is_empty()).then(|| parts.join("\n\n"))
        }
        other => marked(other),
    }?;
    Some(HoverInfo {
        markdown: markdown.trim().to_string(),
        range: range_of(&answer["range"], text, encoding),
    })
}

/// A place in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// The file.
    pub path: PathBuf,
    /// Rows and byte columns.
    pub range: Range<Point>,
}

/// Reads a definition answer (`Location`, a list of them, or of
/// `LocationLink`s). `text_of` gives a file's text (the open document's,
/// else read from the disk): it places the columns. Blocks on reading files.
pub fn locations(
    answer: Value,
    encoding: Encoding,
    text_of: &dyn Fn(&Path) -> Option<Rope>,
) -> Vec<Location> {
    let items = match answer {
        Value::Array(items) => items,
        Value::Null => Vec::new(),
        single => vec![single],
    };
    items
        .iter()
        .filter_map(|item| {
            let (uri, range) = if item.get("targetUri").is_some() {
                (&item["targetUri"], &item["targetSelectionRange"])
            } else {
                (&item["uri"], &item["range"])
            };
            let path = uri::to_path(uri.as_str()?)?;
            let range: gen_lsp_types::Range = serde_json::from_value(range.clone()).ok()?;
            let range = match text_of(&path) {
                Some(text) => {
                    encoding.point(&text, &range.start)..encoding.point(&text, &range.end)
                }
                None => {
                    let point = |p: &gen_lsp_types::Position| {
                        Point::new(p.line as usize, p.character as usize)
                    };
                    point(&range.start)..point(&range.end)
                }
            };
            Some(Location { path, range })
        })
        .collect()
}

/// One place of a definition answer, with the bytes of the asked-about text it is the
/// definition of: a `LocationLink`'s `originSelectionRange` (the whole string of an
/// import, quotes included, for the TypeScript server). `None` for a plain `Location`,
/// which says nothing about them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionLink {
    /// Bytes of the asked-about text the answer is about.
    pub origin: Option<Range<usize>>,
    /// Where the definition is.
    pub target: Location,
}

/// Reads a definition answer as [`locations`] does, keeping each place's origin in
/// `text`, the document the request was about (an editor underlines it while ⌘ is held).
/// Blocks on reading files.
pub fn definition_links(
    answer: Value,
    text: &Rope,
    encoding: Encoding,
    text_of: &dyn Fn(&Path) -> Option<Rope>,
) -> Vec<DefinitionLink> {
    let items = match answer {
        Value::Array(items) => items,
        Value::Null => Vec::new(),
        single => vec![single],
    };
    items
        .into_iter()
        .filter_map(|item| {
            let origin = range_of(&item["originSelectionRange"], text, encoding);
            let target = locations(item, encoding, text_of).into_iter().next()?;
            Some(DefinitionLink { origin, target })
        })
        .collect()
}

/// What a rename would rename: the symbol's range in the text the request
/// was made against, and the name to offer (the text there, unless the
/// server suggests another).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameTarget {
    /// The symbol's bytes.
    pub range: Range<usize>,
    /// The name the rename box starts with.
    pub placeholder: String,
}

/// Reads a `prepareRename` answer for byte `offset` of `text`: a range, a
/// range with a placeholder, or "the word there" (`defaultBehavior`).
/// `None`: nothing to rename there.
pub fn rename_target(
    answer: Value,
    text: &Rope,
    encoding: Encoding,
    offset: usize,
) -> Option<RenameTarget> {
    let word = || {
        let start = word_start(text, offset);
        let mut end = offset;
        while text.char_at(end).is_some_and(is_word_char) {
            end += text.char_at(end).map_or(1, char::len_utf8);
        }
        (start < end).then_some(start..end)
    };
    let range = match &answer {
        Value::Null => return None,
        Value::Object(o) if o.contains_key("defaultBehavior") => word()?,
        Value::Object(o) if o.contains_key("range") => range_of(&answer["range"], text, encoding)?,
        Value::Object(_) => range_of(&answer, text, encoding)?,
        _ => return None,
    };
    let placeholder = answer["placeholder"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| text.text_in(range.clone()));
    Some(RenameTarget { range, placeholder })
}

/// The edits of one file in a workspace edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEdit {
    /// The file.
    pub path: PathBuf,
    /// Its edits: byte ranges of its text (as `text_of` gave it) and what
    /// replaces them, sorted, not overlapping.
    pub edits: Vec<(Range<usize>, String)>,
}

/// Why an edit cannot be applied.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    /// The server wants to create, rename or delete files.
    #[error("the server wants to create, rename or delete files")]
    ResourceOperation,
    /// An edit without its file.
    #[error("an edit without its file")]
    MissingFile,
    /// An edit glint cannot read.
    #[error("an edit Glint cannot read")]
    InvalidEdit,
    /// An answer glint cannot read.
    #[error("an answer Glint cannot read")]
    InvalidAnswer,
    /// An edit out of the text.
    #[error("an edit out of the text")]
    Range,
    /// Overlapping edits.
    #[error("overlapping edits")]
    Overlap,
    /// Not a file: the target.
    #[error("not a file: {0}")]
    Uri(String),
    /// Cannot read the target.
    #[error("cannot read {}", .0.display())]
    Read(PathBuf),
    /// An edit of the target out of its text.
    #[error("an edit of {} out of its text", .0.display())]
    FileRange(PathBuf),
    /// Overlapping edits in the target.
    #[error("overlapping edits in {}", .0.display())]
    FileOverlap(PathBuf),
}

/// Reads a workspace edit (`changes`, or `documentChanges` of text document
/// edits), its ranges placed in the files' texts as `text_of` gives them
/// (the open document's, else the disk's). Creating, renaming or deleting
/// files is not supported (the client says so): such an edit is an error, as
/// are edits that overlap or a file that cannot be read.
pub fn workspace_edit(
    answer: Value,
    encoding: Encoding,
    text_of: &dyn Fn(&Path) -> Option<Rope>,
) -> Result<Vec<FileEdit>, EditError> {
    // (uri, its text edits) in the answer's order.
    let mut per_file: Vec<(String, Vec<Value>)> = Vec::new();
    let mut add = |uri: &str, edits: &[Value]| match per_file.iter_mut().find(|(u, _)| u == uri) {
        Some((_, list)) => list.extend(edits.iter().cloned()),
        None => per_file.push((uri.to_string(), edits.to_vec())),
    };
    if let Some(changes) = answer["documentChanges"].as_array() {
        for change in changes {
            if change.get("kind").is_some() {
                return Err(EditError::ResourceOperation);
            }
            let uri = change["textDocument"]["uri"]
                .as_str()
                .ok_or(EditError::MissingFile)?;
            add(
                uri,
                change["edits"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            );
        }
    } else if let Some(changes) = answer["changes"].as_object() {
        for (uri, edits) in changes {
            add(uri, edits.as_array().map(Vec::as_slice).unwrap_or_default());
        }
    } else if !answer.is_null() {
        return Err(EditError::InvalidEdit);
    }
    per_file
        .into_iter()
        .map(|(uri, edits)| {
            let path = uri::to_path(&uri).ok_or_else(|| EditError::Uri(uri.clone()))?;
            let text = text_of(&path).ok_or_else(|| EditError::Read(path.clone()))?;
            let mut edits: Vec<(Range<usize>, String)> = edits
                .iter()
                .map(|edit| {
                    let range = range_of(&edit["range"], &text, encoding)
                        .ok_or_else(|| EditError::FileRange(path.clone()))?;
                    Ok((
                        range,
                        edit["newText"].as_str().unwrap_or_default().to_string(),
                    ))
                })
                .collect::<Result<_, EditError>>()?;
            edits.sort_by_key(|(range, _)| (range.start, range.end));
            if edits.windows(2).any(|w| w[0].0.end > w[1].0.start) {
                return Err(EditError::FileOverlap(path));
            }
            Ok(FileEdit { path, edits })
        })
        .filter(|file| file.as_ref().map_or(true, |file| !file.edits.is_empty()))
        .collect()
}

/// Reads a formatting answer (`TextEdit[]`, or `null` for none), its ranges
/// placed in `text` (the text the request was made against): byte ranges and
/// what replaces them, sorted. Edits out of the text or overlapping are an
/// error.
pub fn text_edits(
    answer: Value,
    text: &Rope,
    encoding: Encoding,
) -> Result<Vec<(Range<usize>, String)>, EditError> {
    let list = match &answer {
        Value::Null => return Ok(Vec::new()),
        Value::Array(list) => list,
        _ => return Err(EditError::InvalidAnswer),
    };
    let mut edits: Vec<(Range<usize>, String)> = list
        .iter()
        .map(|edit| {
            let range = range_of(&edit["range"], text, encoding).ok_or(EditError::Range)?;
            Ok((
                range,
                edit["newText"].as_str().unwrap_or_default().to_string(),
            ))
        })
        .collect::<Result<_, EditError>>()?;
    // Stable: edits at one place keep the server's order, as the protocol says.
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    if edits.windows(2).any(|w| w[0].0.end > w[1].0.start) {
        return Err(EditError::Overlap);
    }
    Ok(edits)
}

/// `text` with `edits` (sorted, not overlapping, as [`text_edits`] gives
/// them) made.
pub fn apply_edits(text: &Rope, edits: &[(Range<usize>, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, new_text) in edits {
        out.push_str(&text.text_in(at..range.start));
        out.push_str(new_text);
        at = range.end;
    }
    out.push_str(&text.text_in(at..text.len()));
    out
}

/// What kind of code action it is, as the list groups them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActionKind {
    /// Fixes a problem (`quickfix`).
    QuickFix,
    /// Rewrites code (`refactor.*`).
    Refactor,
    /// Acts on the whole file (`source.*`: organize imports, fix all).
    Source,
    /// Anything else.
    Other,
}

impl ActionKind {
    fn of(kind: Option<&str>) -> Self {
        match kind.unwrap_or_default().split('.').next() {
            Some("quickfix") => ActionKind::QuickFix,
            Some("refactor") => ActionKind::Refactor,
            Some("source") => ActionKind::Source,
            _ => ActionKind::Other,
        }
    }
}

/// A code action (or a bare command) a server offers.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeAction {
    /// What it does (`Import 'HashMap'`).
    pub title: String,
    /// What kind it is.
    pub kind: ActionKind,
    /// The server recommends it (the fix to make).
    pub preferred: bool,
    /// Why it cannot be done now, if it cannot.
    pub disabled: Option<String>,
    /// Its workspace edit, when the server gave it.
    pub edit: Option<Value>,
    /// A command to run after the edit (`{ command, arguments }`).
    pub command: Option<Value>,
    /// The action as the server sent it (resolve sends it back).
    pub raw: Value,
}

impl CodeAction {
    /// Its edit has to be asked for (`codeAction/resolve`).
    pub fn needs_resolve(&self) -> bool {
        self.edit.is_none() && self.raw.get("data").is_some()
    }
}

/// Reads a code action answer: `CodeAction`s and bare `Command`s, preferred
/// quick fixes first, then quick fixes, refactorings, file actions; those
/// that cannot be done now last.
pub fn code_actions(answer: Value) -> Vec<CodeAction> {
    let Value::Array(items) = answer else {
        return Vec::new();
    };
    let mut actions: Vec<CodeAction> = items
        .into_iter()
        .filter_map(|item| {
            let title = item["title"].as_str()?.to_string();
            // A bare Command: its `command` is a string.
            if item["command"].is_string() {
                return Some(CodeAction {
                    title,
                    kind: ActionKind::Other,
                    preferred: false,
                    disabled: None,
                    edit: None,
                    command: Some(item.clone()),
                    raw: item,
                });
            }
            Some(CodeAction {
                title,
                kind: ActionKind::of(item["kind"].as_str()),
                preferred: item["isPreferred"].as_bool().unwrap_or(false),
                disabled: item["disabled"]["reason"].as_str().map(str::to_string),
                edit: item.get("edit").filter(|edit| !edit.is_null()).cloned(),
                command: item.get("command").filter(|c| c.is_object()).cloned(),
                raw: item,
            })
        })
        .collect();
    actions.sort_by_key(|action| (action.disabled.is_some(), !action.preferred, action.kind));
    actions
}

/// The text a snippet inserts (`${1:name}` becomes `name`, a choice its
/// first option, a variable its default or nothing), and the byte where the
/// caret goes: `$0`, else the first tab stop, else the end.
pub fn snippet_text(snippet: &str) -> (String, usize) {
    let chars: Vec<char> = snippet.chars().collect();
    let mut out = String::new();
    let mut stops: Vec<(u32, usize)> = Vec::new();
    parse_snippet(&chars, &mut 0, &mut out, &mut stops, false);
    let cursor = stops
        .iter()
        .find(|(n, _)| *n == 0)
        .or_else(|| stops.iter().filter(|(n, _)| *n > 0).min_by_key(|(n, _)| *n))
        .map_or(out.len(), |(_, at)| *at);
    (out, cursor)
}

fn parse_number(chars: &[char], i: &mut usize) -> Option<u32> {
    let start = *i;
    while *i < chars.len() && chars[*i].is_ascii_digit() {
        *i += 1;
    }
    chars[start..*i].iter().collect::<String>().parse().ok()
}

fn parse_name(chars: &[char], i: &mut usize) -> bool {
    let start = *i;
    while *i < chars.len() && (chars[*i].is_ascii_alphanumeric() || chars[*i] == '_') {
        *i += 1;
    }
    *i > start
}

/// Parses until the end, or until an unescaped `}` when `nested`.
fn parse_snippet(
    chars: &[char],
    i: &mut usize,
    out: &mut String,
    stops: &mut Vec<(u32, usize)>,
    nested: bool,
) {
    while *i < chars.len() {
        let ch = chars[*i];
        match ch {
            '\\' if matches!(chars.get(*i + 1), Some('$' | '}' | '\\' | ',' | '|')) => {
                out.push(chars[*i + 1]);
                *i += 2;
            }
            '}' if nested => return,
            '$' => {
                *i += 1;
                match chars.get(*i) {
                    Some(c) if c.is_ascii_digit() => {
                        if let Some(n) = parse_number(chars, i) {
                            stops.push((n, out.len()));
                        }
                    }
                    Some('{') => {
                        *i += 1;
                        if chars.get(*i).is_some_and(char::is_ascii_digit) {
                            let n = parse_number(chars, i).unwrap_or(0);
                            stops.push((n, out.len()));
                            match chars.get(*i) {
                                Some(':') => {
                                    *i += 1;
                                    parse_snippet(chars, i, out, stops, true);
                                }
                                Some('|') => {
                                    *i += 1;
                                    let mut first = String::new();
                                    let mut in_first = true;
                                    while *i < chars.len() && chars[*i] != '|' {
                                        match chars[*i] {
                                            '\\' if *i + 1 < chars.len() => {
                                                if in_first {
                                                    first.push(chars[*i + 1]);
                                                }
                                                *i += 2;
                                                continue;
                                            }
                                            ',' => in_first = false,
                                            c if in_first => first.push(c),
                                            _ => {}
                                        }
                                        *i += 1;
                                    }
                                    out.push_str(&first);
                                    *i += 1; // `|`
                                }
                                _ => {}
                            }
                        } else if parse_name(chars, i) && chars.get(*i) == Some(&':') {
                            // A variable with a default: the default.
                            *i += 1;
                            parse_snippet(chars, i, out, stops, true);
                        } else {
                            // A variable (or a transform): nothing.
                            let mut depth = 1;
                            while *i < chars.len() && depth > 0 {
                                match chars[*i] {
                                    '{' => depth += 1,
                                    '}' => depth -= 1,
                                    _ => {}
                                }
                                if depth > 0 {
                                    *i += 1;
                                }
                            }
                        }
                        // The closing `}`.
                        if chars.get(*i) == Some(&'}') {
                            *i += 1;
                        }
                    }
                    Some(c) if c.is_ascii_alphabetic() || *c == '_' => {
                        parse_name(chars, i);
                    }
                    _ => out.push('$'),
                }
            }
            _ => {
                out.push(ch);
                *i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn code_actions_sorted_with_commands_and_resolvable_ones() {
        let actions = code_actions(json!([
            { "title": "Extract into function", "kind": "refactor.extract", "data": { "id": 1 } },
            { "title": "Run test", "command": "rust-analyzer.runSingle", "arguments": [] },
            { "title": "Remove unused import", "kind": "quickfix",
              "edit": { "changes": {} } },
            { "title": "Import HashMap", "kind": "quickfix", "isPreferred": true,
              "edit": { "changes": {} } },
            { "title": "Inline variable", "kind": "refactor.inline",
              "disabled": { "reason": "no variable here" } },
            { "title": "Organize imports", "kind": "source.organizeImports",
              "command": { "title": "x", "command": "fake.organize" } },
            { "no": "title" }
        ]));
        let titles: Vec<&str> = actions.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Import HashMap",
                "Remove unused import",
                "Extract into function",
                "Organize imports",
                "Run test",
                "Inline variable"
            ]
        );
        assert!(actions[2].needs_resolve());
        assert!(!actions[0].needs_resolve());
        assert_eq!(actions[3].kind, ActionKind::Source);
        assert!(actions[3].command.is_some());
        assert_eq!(
            actions[4].command.as_ref().unwrap()["command"],
            "rust-analyzer.runSingle"
        );
        assert_eq!(actions[5].disabled.as_deref(), Some("no variable here"));
        assert!(code_actions(Value::Null).is_empty());
    }

    #[test]
    fn rename_targets_in_every_shape() {
        let text = Rope::from_str("let value = 1;\nvalue + 2");
        let at = 6;
        let range =
            json!({ "start": { "line": 0, "character": 4 }, "end": { "line": 0, "character": 9 } });
        let plain = rename_target(range.clone(), &text, Encoding::Utf16, at).unwrap();
        assert_eq!(
            plain,
            RenameTarget {
                range: 4..9,
                placeholder: "value".into()
            }
        );
        let named = rename_target(
            json!({ "range": range, "placeholder": "val" }),
            &text,
            Encoding::Utf16,
            at,
        )
        .unwrap();
        assert_eq!(named.placeholder, "val");
        let default = rename_target(
            json!({ "defaultBehavior": true }),
            &text,
            Encoding::Utf16,
            17,
        )
        .unwrap();
        assert_eq!(default.range, 15..20);
        assert!(rename_target(Value::Null, &text, Encoding::Utf16, at).is_none());
    }

    #[test]
    fn workspace_edits_by_file_sorted() {
        let a = Rope::from_str("let value = 1;\nvalue + 2\n");
        let b = Rope::from_str("use crate::value;\n");
        let text_of = |path: &Path| -> Option<Rope> {
            match path.file_name()?.to_str()? {
                "a.rs" => Some(a.clone()),
                "b.rs" => Some(b.clone()),
                _ => None,
            }
        };
        let edit = |line: u32, from: u32, to: u32| json!({ "range": { "start": { "line": line, "character": from }, "end": { "line": line, "character": to } }, "newText": "amount" });
        // Absolute on every system: "/w/a.rs" has no drive on Windows, so its
        // URI would not read back as a file.
        let root = std::env::temp_dir().join("w");
        let a_uri = crate::uri::from_path(&root.join("a.rs"));
        let b_uri = crate::uri::from_path(&root.join("b.rs"));
        let changes = json!({ "changes": { a_uri.clone(): [edit(1, 0, 5), edit(0, 4, 9)], b_uri.clone(): [edit(0, 11, 16)] } });
        let files = workspace_edit(changes, Encoding::Utf16, &text_of).unwrap();
        let a_file = files.iter().find(|f| f.path.ends_with("a.rs")).unwrap();
        assert_eq!(
            a_file.edits,
            [(4..9, "amount".to_string()), (15..20, "amount".to_string())]
        );
        assert_eq!(files.len(), 2);
        let document = json!({ "documentChanges": [
            { "textDocument": { "uri": a_uri, "version": 3 }, "edits": [edit(0, 4, 9)] },
        ] });
        assert_eq!(
            workspace_edit(document, Encoding::Utf16, &text_of)
                .unwrap()
                .len(),
            1
        );
        let create = json!({ "documentChanges": [{ "kind": "create", "uri": b_uri }] });
        workspace_edit(create, Encoding::Utf16, &text_of).unwrap_err();
        let overlapping = json!({ "changes": { a_uri: [edit(0, 4, 9), edit(0, 6, 8)] } });
        workspace_edit(overlapping, Encoding::Utf16, &text_of).unwrap_err();
        let missing =
            json!({ "changes": { crate::uri::from_path(&root.join("c.rs")): [edit(0, 0, 1)] } });
        workspace_edit(missing, Encoding::Utf16, &text_of).unwrap_err();
    }

    #[test]
    fn formatting_edits_are_placed_and_made() {
        let text = Rope::from_str("é  = 1;\nb=2\n");
        let answer = json!([
            { "range": { "start": { "line": 1, "character": 1 }, "end": { "line": 1, "character": 2 } }, "newText": " = " },
            { "range": { "start": { "line": 0, "character": 1 }, "end": { "line": 0, "character": 3 } }, "newText": " " },
        ]);
        let edits = text_edits(answer, &text, Encoding::Utf16).expect("edits");
        assert_eq!(edits, [(2..4, " ".into()), (10..11, " = ".into())]);
        assert_eq!(apply_edits(&text, &edits), "é = 1;\nb = 2\n");
        assert_eq!(
            text_edits(Value::Null, &text, Encoding::Utf16),
            Ok(Vec::new())
        );
        let overlapping = json!([
            { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } }, "newText": "" },
            { "range": { "start": { "line": 0, "character": 2 }, "end": { "line": 0, "character": 4 } }, "newText": "" },
        ]);
        text_edits(overlapping, &text, Encoding::Utf16).unwrap_err();
        text_edits(json!({ "x": 1 }), &text, Encoding::Utf16).unwrap_err();
    }

    #[test]
    fn snippets_become_text_with_a_caret() {
        assert_eq!(
            snippet_text("push(${1:value})$0"),
            ("push(value)".into(), 11)
        );
        assert_eq!(
            snippet_text("fn ${1:name}($2) {\n\t$0\n}"),
            ("fn name() {\n\t\n}".into(), 13)
        );
        assert_eq!(snippet_text("${1|let,const|} x"), ("let x".into(), 0));
        assert_eq!(snippet_text("a${1:b${2:c}}d"), ("abcd".into(), 1));
        assert_eq!(
            snippet_text("cost: \\$5 ${TM_FILENAME} ${HOME:~}"),
            ("cost: $5  ~".into(), 11)
        );
        assert_eq!(snippet_text("plain"), ("plain".into(), 5));
        assert_eq!(snippet_text("x$"), ("x$".into(), 2));
    }

    /// The items of a list in each shape servers send: an edit of the item's own, one with a range
    /// to insert at, the list's defaults, or only a label, which replaces the word before the caret.
    #[test]
    fn completion_answers_in_every_shape() {
        let range = |from: u32, to: u32| json!({ "start": { "line": 0, "character": from }, "end": { "line": 0, "character": to } });
        let push = json!({
            "label": "push", "kind": 2, "detail": "fn(&mut self, value: T)", "labelDetails": { "detail": "(…)" },
            "documentation": { "kind": "markdown", "value": "Appends." }, "insertTextFormat": 2,
            "textEdit": { "range": range(12, 14), "newText": "push(${1:value})$0" },
        });
        let pop = json!({ "label": "pop", "insertText": "pop()", "kind": 999, "tags": [1] });
        let put = json!({
            "label": "put", "textEdit": { "insert": range(12, 14), "replace": range(12, 15), "newText": "put" },
            "additionalTextEdits": [{ "range": range(0, 0), "newText": "use x;\n" }],
        });
        let line = Rope::from_str("let v = vec.pu)\n");
        let answer = json!({ "isIncomplete": true, "items": [push, { "no": "label" }, pop, put] });
        let list = completions(answer, &line, Encoding::Utf16, 14);
        assert!(list.incomplete);
        let [push, pop, put] = &list.items[..] else {
            panic!("the three with a label: {:?}", list.items)
        };
        let inserted = |item: &Completion| (item.replace.clone(), item.insert.clone(), item.cursor);
        assert_eq!(inserted(push), (12..14, "push(value)".into(), Some(11)));
        assert_eq!(inserted(pop), (12..14, "pop()".into(), None));
        assert_eq!(inserted(put), (12..14, "put".into(), None));
        assert_eq!(push.kind, Some(CompletionKind::Method));
        assert_eq!(push.label_detail.as_deref(), Some("(…)"));
        assert_eq!(push.detail.as_deref(), Some("fn(&mut self, value: T)"));
        assert_eq!(push.documentation.as_deref(), Some("Appends."));
        assert!(pop.kind.is_none() && pop.deprecated && !push.deprecated);
        assert_eq!(put.additional_edits, [(0..0, "use x;\n".to_string())]);

        let defaults = json!({
            "itemDefaults": { "editRange": range(0, 2), "insertTextFormat": 2 },
            "items": [{ "label": "abc", "textEditText": "abc($1)" }],
        });
        for (text, offset, answer, want) in [
            ("ab", 2, defaults, Some((0..2, "abc()", Some(4)))),
            ("ab", 2, Value::Null, None),
            (
                "a.b_cé1 x",
                8,
                json!([{ "label": "y" }]),
                Some((2..8, "y", None)),
            ),
            (
                "a.b_cé1 x",
                2,
                json!([{ "label": "y" }]),
                Some((2..2, "y", None)),
            ),
            (
                "a.b_cé1 x",
                1,
                json!([{ "label": "y" }]),
                Some((0..1, "y", None)),
            ),
        ] {
            let list = completions(answer, &Rope::from_str(text), Encoding::Utf8, offset);
            assert!(!list.incomplete, "{text} {offset}");
            let got: Vec<_> = list.items.iter().map(inserted).collect();
            let want = want.map(|(replace, insert, cursor)| (replace, insert.to_string(), cursor));
            assert_eq!(got, Vec::from_iter(want), "{text} {offset}");
        }
    }

    #[test]
    fn hovers_join_their_parts() {
        let text = Rope::from_str("let x = 1;");
        let answer = json!({
            "contents": [
                { "language": "rust", "value": "let x: i32" },
                "A number.",
            ],
            "range": { "start": { "line": 0, "character": 4 }, "end": { "line": 0, "character": 5 } },
        });
        let info = hover(answer, &text, Encoding::Utf16).expect("a hover");
        assert_eq!(info.markdown, "```rust\nlet x: i32\n```\n\nA number.");
        assert_eq!(info.range, Some(4..5));
        let markup = json!({ "contents": { "kind": "markdown", "value": "**x**" } });
        assert_eq!(
            hover(markup, &text, Encoding::Utf16)
                .expect("hover")
                .markdown,
            "**x**"
        );
        assert!(hover(json!({ "contents": "" }), &text, Encoding::Utf16).is_none());
        assert!(hover(Value::Null, &text, Encoding::Utf16).is_none());
    }

    /// Where a definition is, in each shape: a place, a list of them, or links, which say what of
    /// the asked-about text they are about. The columns are counted in the text of the file, or
    /// stay as they are when it cannot be read.
    #[cfg(unix)]
    #[test]
    fn definition_answers_in_every_shape() {
        let range = |line: u32, from: u32, to: u32| json!({ "start": { "line": line, "character": from }, "end": { "line": line, "character": to } });
        let asked = Rope::from_str("import a from \"./😀a\";\n");
        let there = Rope::from_str("😀 fn main() {}\n");
        let text_of = |path: &Path| path.ends_with("main.rs").then(|| there.clone());
        let place = json!({ "uri": "file:///w/src/main.rs", "range": range(0, 6, 10) });
        let link = json!({
            "targetUri": "file:///w/%F0%9F%98%80a.ts", "targetRange": range(0, 0, 0),
            "targetSelectionRange": range(1, 3, 7), "originSelectionRange": range(0, 14, 21),
        });
        let main = ("/w/src/main.rs", 0, 8..12, None);
        // The origin is the string with its quotes, in bytes.
        let linked = ("/w/😀a.ts", 1, 3..7, Some(14..23));
        for (answer, want) in [
            (place.clone(), vec![main.clone()]),
            (json!([place, link]), vec![main, linked]),
            (Value::Null, vec![]),
        ] {
            let found = definition_links(answer.clone(), &asked, Encoding::Utf16, &text_of);
            let want = want.into_iter().map(|(path, row, columns, origin)| {
                let range = Point::new(row, columns.start)..Point::new(row, columns.end);
                let target = Location {
                    path: path.into(),
                    range,
                };
                DefinitionLink { origin, target }
            });
            assert_eq!(found, Vec::from_iter(want), "{answer}");
            let places = locations(answer, Encoding::Utf16, &text_of);
            assert_eq!(places, Vec::from_iter(found.into_iter().map(|l| l.target)));
        }
    }
}

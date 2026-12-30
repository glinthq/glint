//! Every string marked in `crates/*/src` (`tr!`, `trn!`, `en!`) has its Russian, with the same
//! `{arguments}`, and every Russian line is marked somewhere. The marks take only string literals,
//! so they are read from the sources as `xgettext` reads C. A string nobody marked is not seen, but
//! for the text field's placeholder: it was forgotten 17 times (UX audit 9-H1).

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use glint_l10n::{Locale, check};

/// Where a failure tells the author to add the line.
const TABLE: &str = "crates/glint-l10n/src/ru/ui.rs";

/// Literals that are not words: the shape of a value, the same in every language.
const NOT_WORDS: &[&str] = &[
    // A command to run as a check.
    "cargo clippy --all-targets -- -D warnings",
    // The prefix GitHub gives a fine-grained token.
    "github_pat_…",
    // The prefix YouTrack gives a permanent token, and an example address.
    "perm-…",
    "https://youtrack.example.com",
    // A task's `every:` value: the file format's words, English in every language.
    "day 09:00",
    // A path to a gate script.
    "scripts/outdated.sh",
];

/// What a mark holds.
#[derive(Debug)]
enum Kind {
    /// `tr!(locale, "english")`, `tr!(locale, "english", in "context")`, `en!("english")`.
    Text { context: String, english: String },
    /// `trn!(locale, n, "one", "other")`.
    Count { one: String, other: String },
    /// A mark whose text is not a string literal (the macro would not compile; a
    /// broken reading of the sources must fail loudly, not pass quietly).
    Unreadable(String),
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("the repository root")
}

/// Every `.rs` file under `crates/*/src`.
fn sources(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(crates) = std::fs::read_dir(root.join("crates")) else {
        return out;
    };
    let mut stack: Vec<PathBuf> = crates
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("src"))
        .filter(|path| path.is_dir())
        .collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// The source without its comments (`//` to the end of a line, outside strings), so
/// a mark written in a doc comment as an example is not read as one.
fn without_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut in_string = false;
    let mut previous = ' ';
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        let ident_before = previous.is_alphanumeric() || previous == '_';
        previous = c;
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            // A raw string (`r"…"`, `r#"…"#`) is copied whole: its quotes and `//`
            // are text. Marks never use one.
            'r' if !ident_before && matches!(chars.peek(), Some('"' | '#')) => {
                out.push(c);
                let mut hashes = 0;
                while chars.peek() == Some(&'#') {
                    hashes += 1;
                    out.push('#');
                    chars.next();
                }
                if chars.peek() != Some(&'"') {
                    continue;
                }
                out.push('"');
                chars.next();
                let closing: String = std::iter::once('"')
                    .chain(std::iter::repeat_n('#', hashes))
                    .collect();
                let mut body = String::new();
                for inner in chars.by_ref() {
                    body.push(inner);
                    if body.ends_with(&closing) {
                        break;
                    }
                }
                out.push_str(&body);
                previous = '"';
            }
            // A char literal: `'"'` and `'\"'` must not start a string.
            '\'' => {
                out.push(c);
                match chars.peek() {
                    Some('"') => {
                        if let Some(quote) = chars.next() {
                            out.push(quote);
                        }
                    }
                    Some('\\') => {
                        for _ in 0..2 {
                            if let Some(escaped) = chars.next() {
                                out.push(escaped);
                            }
                        }
                    }
                    _ => {}
                }
            }
            '/' if chars.peek() == Some(&'/') => {
                // Skip to the end of the line, keeping the newline for line numbers.
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// A cursor over one file's text.
struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn skip_space(&mut self) {
        while self.at < self.text.len() && self.text[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    /// Skips one argument: up to the comma at depth 0 (consumed) or the closing
    /// parenthesis (not consumed).
    fn skip_argument(&mut self) {
        let mut depth = 0usize;
        while self.at < self.text.len() {
            match self.text[self.at] {
                b'"' => {
                    self.string();
                    continue;
                }
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' if depth == 0 => return,
                b')' | b']' | b'}' => depth -= 1,
                b',' if depth == 0 => {
                    self.at += 1;
                    return;
                }
                _ => {}
            }
            self.at += 1;
        }
    }

    /// A string literal at the cursor, decoded; `None` if there is none.
    fn string(&mut self) -> Option<String> {
        self.skip_space();
        if self.text.get(self.at) != Some(&b'"') {
            return None;
        }
        self.at += 1;
        let mut bytes = Vec::new();
        while self.at < self.text.len() {
            let byte = self.text[self.at];
            self.at += 1;
            match byte {
                b'"' => return String::from_utf8(bytes).ok(),
                b'\\' => {
                    let escaped = *self.text.get(self.at)?;
                    self.at += 1;
                    match escaped {
                        b'n' => bytes.push(b'\n'),
                        b't' => bytes.push(b'\t'),
                        b'\\' | b'"' | b'\'' => bytes.push(escaped),
                        b'u' => {
                            let rest = &self.text[self.at..];
                            let close = rest.iter().position(|&b| b == b'}')?;
                            let hex = std::str::from_utf8(&rest[1..close]).ok()?;
                            let c = char::from_u32(u32::from_str_radix(hex, 16).ok()?)?;
                            let mut buffer = [0; 4];
                            bytes.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
                            self.at += close + 1;
                        }
                        // A line continuation: the newline and the next line's
                        // leading spaces are not part of the string.
                        b'\n' => self.skip_space(),
                        other => bytes.push(other),
                    }
                }
                other => bytes.push(other),
            }
        }
        None
    }

    /// `, in "context"` after a `tr!` literal.
    fn context(&mut self) -> Option<String> {
        let save = self.at;
        self.skip_space();
        if self.text.get(self.at) == Some(&b',') {
            self.at += 1;
            self.skip_space();
            if self.text[self.at..].starts_with(b"in") {
                self.at += 2;
                if let Some(context) = self.string() {
                    return Some(context);
                }
            }
        }
        self.at = save;
        None
    }
}

/// The marks in one source, each with its line.
fn marks_in(source: &str) -> Vec<(usize, Kind)> {
    let text = without_comments(source);
    let bytes = text.as_bytes();
    let mut marks = Vec::new();
    for (name, kind) in [("tr!(", 0), ("trn!(", 1), ("en!(", 2)] {
        let mut from = 0;
        while let Some(found) = text[from..].find(name) {
            let start = from + found;
            from = start + name.len();
            // A whole name: `tr!(`, not `str!(` or `len!(`.
            if start > 0 {
                let before = bytes[start - 1];
                if before.is_ascii_alphanumeric() || before == b'_' {
                    continue;
                }
            }
            let line = text[..start].matches('\n').count() + 1;
            let mut reader = Reader {
                text: bytes,
                at: from,
            };
            let unreadable = |reader: &Reader| {
                Kind::Unreadable(
                    text[start..(reader.at + 40).min(text.len())]
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_string(),
                )
            };
            let kind = match kind {
                0 => {
                    reader.skip_argument();
                    match reader.string() {
                        Some(english) => Kind::Text {
                            context: reader.context().unwrap_or_default(),
                            english,
                        },
                        None => unreadable(&reader),
                    }
                }
                1 => {
                    reader.skip_argument();
                    reader.skip_argument();
                    let one = reader.string();
                    reader.skip_space();
                    if reader.text.get(reader.at) == Some(&b',') {
                        reader.at += 1;
                    }
                    match (one, reader.string()) {
                        (Some(one), Some(other)) => Kind::Count { one, other },
                        _ => unreadable(&reader),
                    }
                }
                _ => match reader.string() {
                    Some(english) => Kind::Text {
                        context: reader.context().unwrap_or_default(),
                        english,
                    },
                    None => unreadable(&reader),
                },
            };
            marks.push((line, kind));
        }
    }
    marks
}

/// `(line, literal)` for each `.placeholder(` whose argument is a string literal,
/// outside tests and comments.
fn bare_placeholders(source: &str) -> Vec<(usize, String)> {
    let body = source
        .find("#[cfg(test)]")
        .map_or(source, |at| &source[..at]);
    let mut out = Vec::new();
    let needle = ".placeholder(";
    for (at, _) in body.match_indices(needle) {
        let line_start = body[..at].rfind('\n').map_or(0, |n| n + 1);
        if body[line_start..at].trim_start().starts_with("//") {
            continue;
        }
        let rest = body[at + needle.len()..].trim_start();
        let Some(literal) = rest.strip_prefix('"') else {
            continue;
        };
        let text: String = literal.chars().take_while(|c| *c != '"').collect();
        let line = body[..at].matches('\n').count() + 1;
        out.push((line, text));
    }
    out
}

/// The `{names}` a string fills.
fn arguments(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        out.insert(after[..close].to_string());
        rest = &after[close + 1..];
    }
    out
}

#[test]
fn every_marked_string_is_russian() {
    let root = repo_root();
    let mut problems = Vec::new();
    let mut texts = HashSet::new();
    let mut counts = HashSet::new();
    for file in sources(&root) {
        let source = std::fs::read_to_string(&file).expect("a source");
        let file = file
            .strip_prefix(&root)
            .expect("in the repository")
            .display();
        for (line, kind) in marks_in(&source) {
            let mut wrong = |what: String| problems.push(format!("{file}:{line}: {what}"));
            match kind {
                Kind::Unreadable(text) => wrong(format!("not a string literal: {text}")),
                Kind::Text { context, english } => {
                    match check::translation(Locale::Ru, &context, &english) {
                        None => wrong(format!("no Russian for ({context:?}, {english:?})")),
                        Some(russian) if arguments(russian) != arguments(&english) => {
                            wrong(format!("{english:?} and {russian:?} fill other names"));
                        }
                        Some(_) => {}
                    }
                    texts.insert((context, english));
                }
                Kind::Count { one, other } => {
                    let Some(forms) = check::count_forms(Locale::Ru, &other) else {
                        wrong(format!("no Russian forms for the count {other:?}"));
                        continue;
                    };
                    for form in forms.into_iter().chain([&*one]) {
                        if arguments(form) != arguments(&other) {
                            wrong(format!("{form:?} and {other:?} fill other names"));
                        }
                    }
                    counts.insert(other);
                }
            }
        }
        for (line, literal) in bare_placeholders(&source) {
            if !NOT_WORDS.contains(&&*literal) {
                problems.push(format!(
                    "{file}:{line}: a placeholder without tr!: {literal:?}"
                ));
            }
        }
    }
    // Renamed or removed in the sources.
    for (context, english) in check::texts(Locale::Ru) {
        if !texts.contains(&(context.to_string(), english.to_string())) {
            problems.push(format!("nothing marks ({context:?}, {english:?})"));
        }
    }
    for other in check::counts(Locale::Ru) {
        if !counts.contains(other) {
            problems.push(format!("nothing marks the count {other:?}"));
        }
    }
    let problems = problems.join("\n");
    assert!(
        problems.is_empty(),
        "the Russian is in {TABLE}:\n{problems}"
    );
}

/// The reader itself, on a made-up source.
#[test]
fn reads_marks_as_the_compiler_does() {
    let source = r#"
        // tr!(locale, "In a comment")
        let a = tr!(locale, "Plain");
        let b = glint_l10n::tr!(
            l,
            "Split \"across\" lines",
            in "heading"
        );
        let c = tr!(cx.locale(), "With {query}", query = q);
        const ROWS: [&str; 2] = [en!("Kept"), en!("Grouped", in "group")];
        let e = str!("not a mark"); let f = format!("http://x"); // tr!(x, "Late")
        let d = trn!(locale, items.len(), "{n} item", "{n} items");
        let g = tr!(locale, english);
        // .placeholder("in a comment")
        x.placeholder(
            "Search",
        );
        y.placeholder(tr!(l, "Find"));
    "#;
    let marks = marks_in(source).into_iter().map(|(line, kind)| {
        let kind = match kind {
            Kind::Text { context, english } => format!("{context}/{english}"),
            Kind::Count { one, other } => format!("{one}, {other}"),
            Kind::Unreadable(text) => format!("unreadable: {text}"),
        };
        format!("{line} {kind}")
    });
    assert_eq!(
        marks.collect::<Vec<_>>(),
        [
            "3 /Plain",
            "4 heading/Split \"across\" lines",
            "9 /With {query}",
            "13 unreadable: tr!(locale, english);",
            "18 /Find",
            "12 {n} item, {n} items",
            "10 /Kept",
            "10 group/Grouped",
        ]
    );
    assert_eq!(bare_placeholders(source), [(15, "Search".to_string())]);
}

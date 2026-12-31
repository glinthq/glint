//! TextMate highlighting for languages without a built-in parser.
//!
//! A [`Language`] is shared across files. A document edits its [`Snapshot`] inline, reparses
//! a cheap clone on a worker and reads spans from the result on the foreground thread. No grammar
//! is bundled and no include can look outside the sources a single extension provided.

use std::ops::Range;
use std::sync::{Arc, LazyLock, OnceLock};

use ropey::LineType;
use syntactic::{Grammar, HIGHLIGHT_NAMES, Highlighter, LineState, Registry, Tokenizer};

use crate::{HighlightKind, HighlightSpan, Rope, TextEdit};

/// The scope that could not be loaded and the engine's diagnostic.
#[derive(Clone, Debug, thiserror::Error)]
#[error("TextMate grammar {scope}: {source}")]
pub struct Error {
    scope: String,
    #[source]
    source: Arc<syntactic::Error>,
}

/// One selectable language from an extension. Compiling its private dependencies is lazy.
#[derive(Debug)]
pub struct Language {
    /// Language id used by the file associations setting.
    pub id: String,
    /// Name for the status bar and the language picker.
    pub label: String,
    scope: String,
    sources: Arc<[Arc<str>]>,
    compiled: OnceLock<Result<Arc<Grammar>, Error>>,
}

impl Language {
    /// Declares a root `scope` among the JSON grammars in `sources`. Does no parsing.
    pub fn new(id: String, label: String, scope: String, sources: Arc<[Arc<str>]>) -> Arc<Self> {
        Arc::new(Self {
            id,
            label,
            scope,
            sources,
            compiled: OnceLock::new(),
        })
    }

    fn compile(&self) -> Result<Arc<Grammar>, Error> {
        self.compiled
            .get_or_init(|| {
                let failed = |source| Error {
                    scope: self.scope.clone(),
                    source: Arc::new(source),
                };
                let mut registry = Registry::new();
                for json in self.sources.iter() {
                    registry.add_json(json).map_err(failed)?;
                }
                registry.grammar(&self.scope).map_err(failed)
            })
            .clone()
    }
}

/// All offsets are relative to the line. Inserting a line moves no token.
struct Line {
    state: LineState,
    spans: Box<[HighlightSpan]>,
}

/// The cached lines and the lengths of the unchanged prefix and suffix.
/// They overlap only when no edit has been made since the last parse.
#[derive(Clone)]
pub struct Snapshot {
    language: Arc<Language>,
    lines: Arc<[Arc<Line>]>,
    prefix: usize,
    suffix: usize,
    rows: usize,
}

impl Snapshot {
    /// Before the first background parse.
    pub fn new(language: Arc<Language>) -> Self {
        Self {
            language,
            lines: Arc::default(),
            prefix: 0,
            suffix: 0,
            rows: 0,
        }
    }

    /// Apply edits in the same successive coordinates as [`crate::SyntaxTree::edit`].
    /// Changed lines cannot be painted from the old text, even while a parse is in flight.
    pub fn edit(&mut self, edits: &[TextEdit]) {
        for edit in edits {
            let old = edit.old_end_point.row;
            self.prefix = self.prefix.min(edit.start_point.row);
            self.suffix = self
                .suffix
                .min(self.rows.saturating_sub(old.saturating_add(1)));
            self.rows = self
                .rows
                .saturating_sub(old)
                .saturating_add(edit.new_end_point.row);
        }
    }

    /// Re-tokenize from the first changed line until the state passed to the next untouched
    /// line agrees. Runs off the UI thread. Cancellation leaves the previous snapshot intact.
    pub fn reparse(&mut self, text: &Rope, cancelled: impl Fn() -> bool) -> Result<bool, Error> {
        if cancelled() {
            return Ok(false);
        }
        let rows = text.len_lines(LineType::LF);
        let mut tokenizer = Tokenizer::new(self.language.compile()?);
        let prefix = self.prefix.min(rows);
        let suffix = self.suffix.min(rows - prefix).min(self.lines.len());
        let mut lines = Vec::with_capacity(rows);
        lines.extend_from_slice(&self.lines[..prefix]);
        for (row, slice) in text.lines_at(prefix, LineType::LF).enumerate() {
            if cancelled() {
                return Ok(false);
            }
            let i = prefix + row;
            let previous = lines.last().map(|line| &line.state);
            if i >= rows - suffix {
                let old = self.lines.len() - (rows - i);
                if self.lines[..old].last().map(|line| &line.state) == previous {
                    lines.extend_from_slice(&self.lines[old..]);
                    break;
                }
            }
            let owned;
            let value = if let Some(line) = slice.as_str() {
                line
            } else {
                owned = slice.to_string();
                &owned
            };
            let value = value.strip_suffix('\n').unwrap_or(value);
            let tokens =
                tokenizer.tokenize_line(value.strip_suffix('\r').unwrap_or(value), previous);
            let spans = colored(&tokens.tokens);
            lines.push(Arc::new(Line {
                state: tokens.state,
                spans,
            }));
        }
        self.lines = lines.into();
        self.prefix = rows;
        self.suffix = rows;
        self.rows = rows;
        Ok(true)
    }

    /// Replace `out` with the sorted, non-overlapping spans clipped to `range` in the
    /// current text. Reads only the visible lines and never runs a pattern.
    pub fn highlights_into(&self, text: &Rope, range: Range<usize>, out: &mut Vec<HighlightSpan>) {
        out.clear();
        let end = range.end.min(text.len());
        if range.start >= end || self.lines.is_empty() {
            return;
        }
        let first = text.byte_to_line_idx(range.start, LineType::LF);
        let last = text.byte_to_line_idx(end - 1, LineType::LF);
        let mut start = text.line_to_byte_idx(first, LineType::LF);
        for row in first..=last {
            let old = if row < self.prefix {
                Some(row)
            } else if row < self.rows && self.rows - row <= self.suffix {
                self.lines.len().checked_sub(self.rows - row)
            } else {
                None
            };
            if let Some(line) = old.and_then(|i| self.lines.get(i)) {
                for span in &line.spans {
                    let range = (start + span.range.start).max(range.start)
                        ..(start + span.range.end).min(end);
                    if !range.is_empty() {
                        out.push(HighlightSpan {
                            range,
                            kind: span.kind,
                        });
                    }
                }
            }
            start += text.line(row, LineType::LF).len();
        }
    }
}

fn colored(tokens: &[syntactic::Token]) -> Box<[HighlightSpan]> {
    static HIGHLIGHTER: LazyLock<Highlighter> = LazyLock::new(|| Highlighter::new(HIGHLIGHT_NAMES));
    let mut out: Vec<HighlightSpan> = Vec::new();
    for token in tokens {
        let Some(kind) = HIGHLIGHTER
            .highlight(&token.scopes)
            .and_then(|n| HIGHLIGHT_NAMES.get(n))
            .and_then(|name| HighlightKind::from_capture_name(name))
        else {
            continue;
        };
        if kind == HighlightKind::Text || token.start >= token.end {
            continue;
        }
        if let Some(last) = out.last_mut()
            && last.range.end == token.start
            && last.kind == kind
        {
            last.range.end = token.end;
        } else {
            out.push(HighlightSpan {
                range: token.start..token.end,
                kind,
            });
        }
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HighlightKind as Kind;
    use crate::seeds;

    fn grammar() -> Arc<Language> {
        Language::new(
            "sample".into(),
            "Sample".into(),
            "source.sample".into(),
            Arc::from([
                Arc::from(
                    r#"{"scopeName":"source.sample","patterns":[
                {"name":"comment.block","begin":"/[*]","end":"[*]/"},
                {"name":"keyword.control","match":"if"},
                {"include":"source.inner"}
            ]}"#,
                ),
                Arc::from(
                    r#"{"scopeName":"source.inner","patterns":[{"name":"constant.numeric","match":"[0-9]+"}]}"#,
                ),
            ]),
        )
    }

    fn spans(s: &Snapshot, text: &Rope) -> Vec<HighlightSpan> {
        let mut out = Vec::new();
        s.highlights_into(text, 0..text.len(), &mut out);
        out
    }

    #[test]
    fn textmate_byte_offsets_scopes_includes_and_viewports() {
        let text = Rope::from_str("😀 if 2\n/* a\nb */ 42");
        let mut s = Snapshot::new(grammar());
        assert!(s.reparse(&text, || false).unwrap());
        let got = spans(&s, &text);
        let value = text.to_string();
        let tokens: Vec<_> = got
            .iter()
            .map(|span| (&value[span.range.clone()], span.kind))
            .collect();
        assert_eq!(
            tokens,
            [
                ("if", Kind::Control),
                ("2", Kind::Number),
                ("/* a", Kind::Comment),
                ("b */", Kind::Comment),
                ("42", Kind::Number)
            ]
        );
        let mut out = got;
        s.highlights_into(&text, 6..8, &mut out);
        assert_eq!(
            out,
            [HighlightSpan {
                range: 6..7,
                kind: Kind::Control
            }]
        );
    }

    #[test]
    fn textmate_changes_propagate_until_the_multiline_state_agrees() {
        let mut text = Rope::from_str("if\nif\n42");
        let mut s = Snapshot::new(grammar());
        s.reparse(&text, || false).unwrap();
        s.edit(&[TextEdit::insert(&text, 3, "/* ")]);
        text.insert(3, "/* ");
        assert!(!s.reparse(&text, || true).unwrap());
        assert_eq!(
            spans(&s, &text).first().map(|s| s.kind),
            Some(Kind::Control)
        );
        assert!(s.reparse(&text, || false).unwrap());
        assert_eq!(spans(&s, &text).last().map(|s| s.kind), Some(Kind::Comment));
    }

    #[test]
    fn random_textmate_edits_match_a_fresh_tokenization() {
        seeds::run(
            env!("CARGO_PKG_NAME"),
            "random_textmate_edits_match_a_fresh_tokenization",
            seeds::DEFAULT_ITERATIONS,
            |rng| {
                let lang = grammar();
                let mut s = Snapshot::new(lang.clone());
                let mut plain = String::from("if 23\n/* π */\nif\n42");
                let mut log = Vec::new();
                s.reparse(&Rope::from_str(&plain), || false).unwrap();
                for step in 0..48 {
                    let points: Vec<_> = plain
                        .char_indices()
                        .map(|(at, _)| at)
                        .chain([plain.len()])
                        .collect();
                    let a = points[rng.below(points.len())];
                    let b = points[rng.below(points.len())];
                    let range = a.min(b)..a.max(b);
                    let replacement = *rng
                        .pick(&["/*", "*/", "if", "\n", "😀", "2", "", "if\n/*"])
                        .unwrap();
                    log.push((range.clone(), replacement));
                    s.edit(&[TextEdit::replace(
                        &Rope::from_str(&plain),
                        range.clone(),
                        replacement,
                    )]);
                    plain.replace_range(range, replacement);
                    let rope = Rope::from_str(&plain);
                    // Some edits supersede an in-flight parse.
                    if step < 47 && rng.chance(25) {
                        continue;
                    }
                    s.reparse(&rope, || false).unwrap();
                    let mut fresh = Snapshot::new(lang.clone());
                    fresh.reparse(&rope, || false).unwrap();
                    assert_eq!(spans(&s, &rope), spans(&fresh, &rope), "{log:?}");
                }
            },
        );
    }
}

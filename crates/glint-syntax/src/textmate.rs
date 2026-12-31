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

/// The tokens around a comment, as an extension declares them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comments {
    /// Comments out the rest of a line.
    pub line: Option<String>,
    /// Opens and closes a comment.
    pub block: Option<(String, String)>,
}

/// One selectable language from an extension. Compiling its private dependencies is lazy.
#[derive(Debug)]
pub struct Language {
    /// Language id used by the file associations setting.
    pub id: String,
    /// Name for the status bar and the language picker.
    pub label: String,
    /// What the comment commands write. A grammar only colors comments and cannot say it.
    pub comments: Comments,
    scope: String,
    sources: Arc<[Arc<str>]>,
    compiled: OnceLock<Result<Arc<Grammar>, Error>>,
}

impl Language {
    /// Declares a root `scope` among the JSON grammars in `sources`. Does no parsing.
    pub fn new(
        id: String,
        label: String,
        comments: Comments,
        scope: String,
        sources: Arc<[Arc<str>]>,
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            label,
            comments,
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
    spans: Spans,
}

type Spans = Arc<[HighlightSpan]>;

/// The cached lines and the lengths of the unchanged prefix and suffix.
/// They overlap only when no edit has been made since the last parse.
#[derive(Clone)]
pub struct Snapshot {
    language: Arc<Language>,
    lines: Arc<[Arc<Line>]>,
    prefix: usize,
    /// The colors of the rows between the two, moved along with the text. Only for painting
    /// until the next parse, which takes nothing from them.
    edited: Vec<Spans>,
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
            edited: Vec::new(),
            suffix: 0,
            rows: 0,
        }
    }

    /// Apply edits in the same successive coordinates as [`crate::SyntaxTree::edit`].
    /// The text around an edit keeps its colors while the parse is in flight: without them the
    /// line would blink at every key.
    pub fn edit(&mut self, edits: &[TextEdit]) {
        if self.lines.is_empty() {
            return;
        }
        for edit in edits {
            let (start, old) = (edit.start_point.row, edit.old_end_point.row);
            if self.prefix + self.suffix > self.rows {
                self.prefix = start.min(self.rows);
                self.suffix = self.rows - self.prefix;
            }
            let prefix = self.prefix.min(start);
            let suffix = self
                .suffix
                .min(self.rows.saturating_sub(old.saturating_add(1)));
            let above: Vec<_> = (prefix..self.prefix).map(|row| self.spans(row)).collect();
            let below: Vec<_> = (self.rows - self.suffix..self.rows - suffix)
                .map(|row| self.spans(row))
                .collect();
            self.edited.splice(0..0, above);
            self.edited.extend(below);
            (self.prefix, self.suffix) = (prefix, suffix);

            let end = (old - prefix + 1).min(self.edited.len());
            let replaced = (start - prefix).min(end)..end;
            let moved = moved(&self.edited[replaced.clone()], edit);
            self.edited.splice(replaced, moved);
            self.rows = prefix + self.edited.len() + suffix;
        }
    }

    /// The spans to paint in a row of the current text.
    fn spans(&self, row: usize) -> Spans {
        let line = if row < self.prefix {
            self.lines.get(row)
        } else if row < self.rows && self.rows - row <= self.suffix {
            (self.lines.len() + row)
                .checked_sub(self.rows)
                .and_then(|row| self.lines.get(row))
        } else {
            return self
                .edited
                .get(row - self.prefix)
                .cloned()
                .unwrap_or_default();
        };
        line.map(|line| line.spans.clone()).unwrap_or_default()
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
        self.edited.clear();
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
            for span in self.spans(row).iter() {
                let range =
                    (start + span.range.start).max(range.start)..(start + span.range.end).min(end);
                if !range.is_empty() {
                    out.push(HighlightSpan {
                        range,
                        kind: span.kind,
                    });
                }
            }
            start += text.line(row, LineType::LF).len();
        }
    }
}

/// The colors of the rows an edit leaves in place of `replaced`: the start of the first and the
/// end of the last. A key typed at the end of a token takes the token's color, as in VS Code.
fn moved(replaced: &[Spans], edit: &TextEdit) -> Vec<Spans> {
    let (start, old, new) = (
        edit.start_point.column,
        edit.old_end_point.column,
        edit.new_end_point.column,
    );
    let mut head: Vec<HighlightSpan> = Vec::new();
    for span in replaced.first().into_iter().flat_map(|spans| spans.iter()) {
        if span.range.start < start {
            head.push(HighlightSpan {
                range: span.range.start..span.range.end.min(start),
                kind: span.kind,
            });
        }
    }
    let tail = replaced
        .last()
        .into_iter()
        .flat_map(|spans| spans.iter())
        .filter(|span| span.range.end > old)
        .map(|span| HighlightSpan {
            range: new + span.range.start.saturating_sub(old)..new + (span.range.end - old),
            kind: span.kind,
        });
    let added = edit.new_end_point.row.saturating_sub(edit.start_point.row);
    if added > 0 {
        let mut rows = vec![Spans::default(); added];
        rows[0] = head.into();
        rows.push(tail.collect());
        return rows;
    }
    if let Some(last) = head.last_mut()
        && last.range.end == start
    {
        last.range.end = new;
    }
    for span in tail {
        push(&mut head, span);
    }
    vec![head.into()]
}

/// Two touching spans of one kind are one span.
fn push(out: &mut Vec<HighlightSpan>, span: HighlightSpan) {
    if let Some(last) = out.last_mut()
        && last.range.end == span.range.start
        && last.kind == span.kind
    {
        last.range.end = span.range.end;
    } else {
        out.push(span);
    }
}

fn colored(tokens: &[syntactic::Token]) -> Spans {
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
        push(
            &mut out,
            HighlightSpan {
                range: token.start..token.end,
                kind,
            },
        );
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
            Comments::default(),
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

    /// Between an edit and its parse, a line keeps the colors of the text around the edit.
    /// The model is one color per byte.
    #[test]
    fn random_textmate_edits_move_the_colors_until_the_parse() {
        fn painted(s: &Snapshot, text: &Rope) -> Vec<Option<Kind>> {
            let mut out = vec![None; text.len()];
            for span in spans(s, text) {
                out[span.range].fill(Some(span.kind));
            }
            out
        }
        seeds::run(
            env!("CARGO_PKG_NAME"),
            "random_textmate_edits_move_the_colors_until_the_parse",
            seeds::DEFAULT_ITERATIONS,
            |rng| {
                let mut s = Snapshot::new(grammar());
                let mut plain = String::from("if 23\n/* π */ if\nif\n42\n\n7 if");
                s.reparse(&Rope::from_str(&plain), || false).unwrap();
                let mut model = painted(&s, &Rope::from_str(&plain));
                let mut log = Vec::new();
                for _ in 0..48 {
                    let points: Vec<_> = plain
                        .char_indices()
                        .map(|(at, _)| at)
                        .chain([plain.len()])
                        .collect();
                    let first = rng.below(points.len());
                    // Mostly a key or a short selection, so that the lines are not all lost.
                    let last = (first + rng.below(4)).min(points.len() - 1);
                    let range = points[first]..points[last];
                    let replacement = *rng
                        .pick(&["i", "if", "\n", "😀", "2", "", "", "4\n\nif", "*/"])
                        .unwrap();
                    log.push((range.clone(), replacement));
                    s.edit(&[TextEdit::replace(
                        &Rope::from_str(&plain),
                        range.clone(),
                        replacement,
                    )]);
                    let before = range.start.checked_sub(1).and_then(|at| model[at]);
                    let typed = before.filter(|_| !replacement.contains('\n'));
                    model.splice(range.clone(), vec![typed; replacement.len()]);
                    plain.replace_range(range, replacement);
                    let rope = Rope::from_str(&plain);
                    assert_eq!(painted(&s, &rope), model, "{log:?}");
                    if rng.chance(20) {
                        s.reparse(&rope, || false).unwrap();
                        model = painted(&s, &rope);
                    }
                }
            },
        );
    }
}

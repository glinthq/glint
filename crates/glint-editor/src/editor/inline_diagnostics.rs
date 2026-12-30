//! A row's problem at the end of the line, as VS Code's Error Lens and Zed's inline diagnostics
//! show it.
//!
//! The editor builds the notes itself from its document's diagnostics and its own options
//! (`errorLens.*`); the host gives nothing more. A note is drawn the way line annotations are:
//! after the line's text, never part of it. On a row that also has a host note (blame), the problem
//! comes first.
//!
//! A note never shows a message that may be out of date: a row edited since its
//! diagnostics arrived hides its note until the next diagnostics come, and
//! `errorLens.delay` holds back a note whose message changed until the delay has passed.

use std::ops::Range;
use std::time::Duration;

use glint_text::{ChangeSet, Rope, RopeExt as _};
use gpui_kit::{App, Bounds, Context, Pixels, SharedString, Task};

use super::Editor;
use crate::document::{Diagnostic, Severity};
use crate::options::{FollowCursor, InlineDiagnosticsOptions};

/// A problem drawn after the end of its row's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineNote {
    /// The buffer row (from 0).
    pub row: usize,
    /// How bad it is: the note's icon and color.
    pub severity: Severity,
    /// What it says: the template filled in, cut at `errorLens.messageMaxChars`.
    pub text: SharedString,
    /// The problem's range in the text: a click on the note opens its hover card.
    pub range: Range<usize>,
}

/// What the editor remembers between frames for the notes.
#[derive(Default)]
pub(crate) struct InlineState {
    /// Text edited since its problems were last new. A row they touch shows no note: its
    /// message may no longer be true.
    edited: Vec<Edited>,
    /// While `errorLens.delay` runs after new diagnostics: the notes of every row before
    /// them, which stay; a new or changed note waits for the timer.
    held: Option<Held>,
    /// The notes of every row in the last frame, whatever `followCursor` showed, as
    /// (row, text).
    pub(crate) known: Vec<(usize, SharedString)>,
    /// Where the last frame drew each note: its bounds, its row and the problem's range.
    pub(crate) bounds: Vec<(Bounds<Pixels>, usize, Range<usize>)>,
}

/// Text edited since its rows' problems were last new.
struct Edited {
    /// The edited text, in the current text.
    range: Range<usize>,
    /// The problems of its rows when it was first edited, as (level, message), sorted.
    ///
    /// The host does not say which version of the text its diagnostics describe: a server
    /// can publish again for an older text, and a linter's findings are the saved file's.
    /// So the mark goes only when its rows' problems change, or when the file is saved
    /// (the text is the one the linters and the build read).
    before: Vec<(Severity, SharedString)>,
}

/// The notes of every row when new diagnostics arrived, kept while `errorLens.delay` runs.
struct Held {
    /// The notes, as (row, text).
    before: Vec<(usize, SharedString)>,
    /// Ends the hold when the delay has passed.
    _timer: Task<()>,
}

/// The problems that start on `rows`, as (level, message), sorted and without repeats.
fn problems_on(
    diagnostics: &[Diagnostic],
    rope: &Rope,
    rows: std::ops::RangeInclusive<usize>,
) -> Vec<(Severity, SharedString)> {
    let len = rope.len();
    let bytes = rope.line_start(*rows.start())..rope.line_end(*rows.end());
    let mut out: Vec<(Severity, SharedString)> = diagnostics
        .iter()
        .filter(|d| {
            let start = d.range.start.min(len);
            bytes.start <= start && start <= bytes.end
        })
        .map(|d| (d.severity, d.message.clone()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The rows `range` touches.
fn rows_of(rope: &Rope, range: &Range<usize>) -> std::ops::RangeInclusive<usize> {
    let len = rope.len();
    rope.row_of(range.start.min(len))..=rope.row_of(range.end.min(len))
}

impl InlineState {
    /// Follows an edit: text it touched is marked edited, the earlier marks move with it.
    /// `diagnostics` and `rope` are the document's after the edit.
    pub(crate) fn edited(&mut self, changes: &ChangeSet, diagnostics: &[Diagnostic], rope: &Rope) {
        for mark in &mut self.edited {
            mark.range = changes.map_range(mark.range.clone());
        }
        for range in changes.new_ranges() {
            let before = problems_on(diagnostics, rope, rows_of(rope, &range));
            self.edited.push(Edited { range, before });
        }
        // Touching marks are one mark, so typing a long line keeps one; it remembers the
        // problems all of them saw.
        self.edited.sort_by_key(|m| m.range.start);
        let mut merged: Vec<Edited> = Vec::with_capacity(self.edited.len());
        for mark in self.edited.drain(..) {
            match merged.last_mut() {
                Some(last) if mark.range.start <= last.range.end => {
                    last.range.end = last.range.end.max(mark.range.end);
                    last.before.extend(mark.before);
                    last.before.sort();
                    last.before.dedup();
                }
                _ => merged.push(mark),
            }
        }
        self.edited = merged;
    }

    /// New diagnostics: a mark goes when its rows' problems changed, every mark when the
    /// text is the saved one.
    fn arrived(&mut self, diagnostics: &[Diagnostic], rope: &Rope, saved: bool) {
        if saved {
            self.edited.clear();
            return;
        }
        self.edited.retain(|mark| {
            problems_on(diagnostics, rope, rows_of(rope, &mark.range)) == mark.before
        });
    }
}

impl Editor {
    /// The problems drawn at the end of their rows now, top to bottom.
    pub fn inline_notes(&self, cx: &App) -> Vec<InlineNote> {
        self.inline_notes_and_all(cx).0
    }

    /// The notes shown now, and the notes of every row whatever `followCursor` shows.
    pub(crate) fn inline_notes_and_all(&self, cx: &App) -> (Vec<InlineNote>, Vec<InlineNote>) {
        let doc = self.document.read(cx);
        let options = &self.options.inline_diagnostics;
        if !options.enabled {
            return (Vec::new(), Vec::new());
        }
        let rope = doc.text();
        let edited: Vec<Range<usize>> =
            self.inline.edited.iter().map(|m| m.range.clone()).collect();
        let all = all_notes(doc.diagnostics(), rope, options, &edited);
        let mut shown = all.clone();
        if let Some(held) = &self.inline.held {
            shown.retain(|n| {
                held.before
                    .iter()
                    .any(|(row, text)| *row == n.row && *text == n.text)
            });
        }
        let carets: Vec<usize> = self.selections.iter().map(|s| s.head).collect();
        let shown = follow(
            shown,
            rope,
            options.follow_cursor,
            &carets,
            self.selections.primary().head,
        );
        (shown, all)
    }

    /// Where the last frame drew each problem note: its row and bounds in the window.
    pub fn inline_note_bounds(&self) -> Vec<(usize, Bounds<Pixels>)> {
        self.inline
            .bounds
            .iter()
            .map(|(bounds, row, _)| (*row, *bounds))
            .collect()
    }

    /// The problem whose note is under `position`, if one is.
    pub(crate) fn inline_note_at(&self, position: gpui_kit::Point<Pixels>) -> Option<Range<usize>> {
        self.inline
            .bounds
            .iter()
            .find(|(bounds, _, _)| bounds.contains(&position))
            .map(|(_, _, range)| range.clone())
    }

    /// A click on a note: the squiggle's hover card for its problem, quick fixes included.
    /// It stays open as one opened from the keyboard does, since the pointer leaves the
    /// squiggle's text to reach it.
    pub(crate) fn open_inline_note(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let len = self.document.read(cx).len();
        // An empty problem marks the character after it.
        let range = if range.is_empty() {
            range.start.min(len.saturating_sub(1))..(range.start + 1).min(len)
        } else {
            range
        };
        self.open_hover_for(range, cx);
    }

    /// Edits: the rows they touch hide their notes until their problems are new.
    pub(crate) fn inline_edited(&mut self, changes: &[ChangeSet], cx: &App) {
        let doc = self.document.read(cx);
        for change in changes {
            self.inline.edited(change, doc.diagnostics(), doc.text());
        }
    }

    /// New diagnostics: an edited row shows its note again once its problems changed,
    /// after `errorLens.delay` for a note that changed.
    pub(crate) fn inline_diagnostics_arrived(&mut self, cx: &mut Context<Self>) {
        {
            let doc = self.document.read(cx);
            let saved = !doc.is_dirty();
            self.inline.arrived(doc.diagnostics(), doc.text(), saved);
        }
        let delay = self.options.inline_diagnostics.delay;
        if delay == 0 || !self.options.inline_diagnostics.enabled {
            self.inline.held = None;
            return;
        }
        // Across several arrivals inside one delay, the notes known before the first stay.
        let before = match self.inline.held.take() {
            Some(held) => held.before,
            None => self.inline.known.clone(),
        };
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(u64::from(delay)))
                .await;
            this.update(cx, |this, cx| {
                this.inline.held = None;
                cx.notify();
            })
            .ok();
        });
        self.inline.held = Some(Held {
            before,
            _timer: timer,
        });
    }
}

/// The note of each row with a problem of an enabled level, top to bottom, but on text
/// `edited` since its problems were new.
pub(crate) fn all_notes(
    diagnostics: &[Diagnostic],
    rope: &Rope,
    options: &InlineDiagnosticsOptions,
    edited: &[Range<usize>],
) -> Vec<InlineNote> {
    let len = rope.len();
    // The most severe problem of each row, then the first by column. The diagnostics come
    // sorted by start, so a row's problems are next to each other.
    let mut best: Vec<(usize, &Diagnostic)> = Vec::new();
    for d in diagnostics {
        if !options.levels[level(d.severity)] {
            continue;
        }
        let row = rope.row_of(d.range.start.min(len));
        match best.last_mut() {
            Some((r, kept)) if *r == row => {
                if d.severity < kept.severity {
                    *kept = d;
                }
            }
            _ => best.push((row, d)),
        }
    }
    // A row edited since shows nothing until its problems are new.
    if !edited.is_empty() {
        best.retain(|(row, _)| {
            let line = rope.line_start(*row)..rope.line_end(*row);
            !edited
                .iter()
                .any(|e| e.start <= line.end && e.end >= line.start)
        });
    }
    best.into_iter()
        .map(|(row, d)| InlineNote {
            row,
            severity: d.severity,
            text: cut(&fill(&options.template, d), options.max_chars).into(),
            range: d.range.clone(),
        })
        .collect()
}

/// The notes `follow` shows with the carets at `carets`, the main one at `primary`.
pub(crate) fn follow(
    mut notes: Vec<InlineNote>,
    rope: &Rope,
    follow: FollowCursor,
    carets: &[usize],
    primary: usize,
) -> Vec<InlineNote> {
    let len = rope.len();
    let caret_rows: Vec<usize> = carets.iter().map(|&c| rope.row_of(c.min(len))).collect();
    match follow {
        FollowCursor::AllLines => {}
        FollowCursor::AllLinesExceptActive => notes.retain(|n| !caret_rows.contains(&n.row)),
        FollowCursor::ActiveLine => notes.retain(|n| caret_rows.contains(&n.row)),
        FollowCursor::ClosestProblem => {
            let caret_row = rope.row_of(primary.min(len));
            let closest = notes
                .iter()
                .enumerate()
                .min_by_key(|(_, n)| (n.row.abs_diff(caret_row), n.range.start.abs_diff(primary)))
                .map(|(i, _)| i);
            notes = match closest {
                Some(i) => vec![notes.swap_remove(i)],
                None => Vec::new(),
            };
        }
    }
    notes
}

/// The index of `severity` in `errorLens.enabledDiagnosticLevels`' order.
fn level(severity: Severity) -> usize {
    match severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
        Severity::Hint => 3,
    }
}

/// `template` with `$message` (its first line), `$source` and `$code` filled in from `d`,
/// in one pass: a message that itself says `$code` stays as it is.
fn fill(template: &str, d: &Diagnostic) -> String {
    let detail = d.detail.as_deref();
    let source = detail.and_then(|d| d.source.as_deref()).unwrap_or_default();
    let code = detail.and_then(|d| d.code.as_deref()).unwrap_or_default();
    let fields = [
        ("$message", message(d)),
        ("$source", source),
        ("$code", code),
    ];
    let mut out = String::with_capacity(template.len() + d.message.len());
    let mut rest = template;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match fields.iter().find(|(name, _)| rest.starts_with(name)) {
            Some((name, value)) => {
                out.push_str(value);
                rest = &rest[name.len()..];
            }
            None => {
                out.push('$');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    // A template that names a source or code the problem lacks leaves no stray space.
    out.trim().to_string()
}

/// The first line of `d`'s message, without the "rustc(E0308)" the host adds at its end for
/// the Problems tool and the status bar.
fn message(d: &Diagnostic) -> &str {
    let mut text: &str = d.message.as_ref();
    if let Some(source) = d.detail.as_deref().and_then(|d| d.source.as_deref())
        && let Some(at) = text.rfind(&format!(" {source}"))
    {
        let rest = &text[at + 1 + source.len()..];
        if rest.is_empty() || (rest.starts_with('(') && rest.ends_with(')')) {
            text = &text[..at];
        }
    }
    text.lines().next().unwrap_or_default().trim_end()
}

/// `text` cut to `max` characters, with "…" when something was cut (0: never cut).
fn cut(text: &str, max: usize) -> String {
    if max == 0 || text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

//! The side-by-side diff with two real editors (JetBrains and Fleet style).
//!
//! The left editor shows the old text, read-only. The right one shows the new text:
//! for a working-tree diff that is the user's document itself, so typing, undo and
//! ⌘S work as in any editor tab, and the diff follows the edits after a short pause.
//! The two views scroll together (the row in the middle of one stays next to its
//! counterpart in the other) and bands in the strip between them connect each
//! changed block to its other side. Lines keep their own height on each side, no
//! filler rows are inserted.

use std::ops::Range;
use std::path::Path;
use std::time::Duration;

use glint_editor::{Document, DocumentEvent, Editor, EditorEvent, EditorOptions, RowHighlight};
use glint_platform::num::saturate;
use glint_project::git::HunkKind;
use glint_text::RopeExt as _;
use gpui_kit::{
    AppContext as _, Bounds, ContentMask, Context, Entity, Hsla, ParentElement as _, PathBuilder,
    Pixels, Styled as _, Subscription, Task, Window, canvas, div, point, px,
};

use super::{DiffModel, DiffView};

/// Pause after an edit before the diff is computed again.
const REDIFF_DELAY: Duration = Duration::from_millis(80);
/// Width of the strip between the two editors.
pub(crate) const STRIP_WIDTH: f32 = 28.;

/// Which editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pane {
    Left,
    Right,
}

/// The two editors of the side-by-side layout.
pub(crate) struct Split {
    pub(crate) left: Entity<Editor>,
    pub(crate) right: Entity<Editor>,
    left_doc: Entity<Document>,
    right_doc: Entity<Document>,
    /// The right side is the user's document (edits are real).
    pub(crate) live: bool,
    /// Language of both sides (syntax colors).
    language: Option<glint_syntax::LanguageId>,
    /// The scroll position this view set on a pane to follow the other one: that
    /// pane's next `Scrolled` is this view's own doing, not the user's.
    expected: Option<(Pane, (f32, f32))>,
    rediff: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Split {
    /// The editors over `old` (read-only) and `document` (the user's, live) or
    /// `new` (read-only text).
    pub(crate) fn new(
        old: &str,
        new: &str,
        document: Option<Entity<Document>>,
        path: Option<&Path>,
        options: EditorOptions,
        window: &mut Window,
        cx: &mut Context<DiffView>,
    ) -> Self {
        let language = path.and_then(glint_syntax::detect);
        let left_doc = cx.new(|cx| {
            let mut doc = Document::new(old, language, cx);
            doc.set_read_only(true, cx);
            doc
        });
        let live = document.is_some();
        let right_doc = document.unwrap_or_else(|| {
            cx.new(|cx| {
                let mut doc = Document::new(new, language, cx);
                doc.set_read_only(true, cx);
                doc
            })
        });
        let read_only = EditorOptions {
            read_only: true,
            problems_widget: false,
            ..options.clone()
        };
        let left = cx.new(|cx| {
            let mut editor = Editor::new(left_doc.clone(), window, cx);
            editor.set_options(read_only.clone(), cx);
            editor
        });
        let right = cx.new(|cx| {
            let mut editor = Editor::new(right_doc.clone(), window, cx);
            editor.set_options(
                if live {
                    options.clone()
                } else {
                    read_only.clone()
                },
                cx,
            );
            editor
        });
        let mut subscriptions = vec![
            cx.subscribe(&left, |this, _, event: &EditorEvent, cx| {
                if *event == EditorEvent::Scrolled {
                    this.follow(Pane::Left, cx);
                }
            }),
            cx.subscribe(&right, |this, _, event: &EditorEvent, cx| match event {
                EditorEvent::Scrolled => this.follow(Pane::Right, cx),
                EditorEvent::SelectionsChanged => this.track_caret(cx),
                _ => {}
            }),
        ];
        if live {
            subscriptions.push(
                cx.subscribe(&right_doc, |this, _, event: &DocumentEvent, cx| {
                    if matches!(event, DocumentEvent::Edited { .. } | DocumentEvent::Loaded) {
                        this.schedule_rediff(cx);
                    }
                }),
            );
        }
        Self {
            left,
            right,
            left_doc,
            right_doc,
            live,
            language,
            expected: None,
            rediff: None,
            _subscriptions: subscriptions,
        }
    }

    /// The new side's current text.
    pub(crate) fn right_text(&self, cx: &gpui_kit::App) -> String {
        self.right_doc.read(cx).text().to_string()
    }

    /// Shows `old` on the left (and `new` on a read-only right side), colored as
    /// `language` (the path may only be known now, after the editors were built).
    pub(crate) fn set_texts(
        &mut self,
        old: &str,
        new: &str,
        language: Option<glint_syntax::LanguageId>,
        cx: &mut gpui_kit::App,
    ) {
        let relanguage = language.is_some() && language != self.language;
        if relanguage {
            self.language = language;
        }
        let left_changed = relanguage || self.left_doc.read(cx).text() != old;
        let language = self.language;
        // A whole new text: parse it from scratch now (setting the language does),
        // rather than as an incremental edit after a pause.
        let replace = |doc: &mut Document, text: &str, cx: &mut Context<Document>| {
            doc.set_read_only(false, cx);
            doc.set_text(text, cx);
            doc.set_language(language, cx);
            doc.set_read_only(true, cx);
        };
        if left_changed {
            self.left_doc.update(cx, |doc, cx| replace(doc, old, cx));
        }
        if !self.live && (relanguage || self.right_doc.read(cx).text() != new) {
            self.right_doc.update(cx, |doc, cx| replace(doc, new, cx));
        }
    }

    /// Editor options from the app (font, size…); the left side stays read-only.
    pub(crate) fn set_options(&self, options: EditorOptions, cx: &mut gpui_kit::App) {
        let read_only = EditorOptions {
            read_only: true,
            problems_widget: false,
            ..options.clone()
        };
        self.left
            .update(cx, |e, cx| e.set_options(read_only.clone(), cx));
        let live = self.live;
        self.right.update(cx, |e, cx| {
            e.set_options(if live { options } else { read_only }, cx)
        });
    }

    /// Paints `model` on both editors: tinted rows, changed words, and a marker
    /// line where the other side has lines this one lacks.
    pub(crate) fn paint_model(&self, model: &DiffModel, cx: &mut gpui_kit::App) {
        let t = glint_theme::theme(cx).clone();
        let mut left_rows = Vec::new();
        let mut right_rows = Vec::new();
        for hunk in model.hunks() {
            let old = hunk.base_rows.start as usize..hunk.base_rows.end as usize;
            let new = hunk.rows.start as usize..hunk.rows.end as usize;
            left_rows.push(RowHighlight {
                color: if old.is_empty() {
                    t.git.added
                } else {
                    t.editor.diff_deleted
                },
                rows: old,
            });
            right_rows.push(RowHighlight {
                color: if new.is_empty() {
                    t.git.deleted
                } else {
                    t.editor.diff_added
                },
                rows: new,
            });
        }
        let words = |doc: &Entity<Document>,
                     rows: &mut dyn Iterator<Item = (usize, &[Range<usize>])>,
                     color: Hsla,
                     cx: &gpui_kit::App| {
            let rope = doc.read(cx).text();
            let mut out = Vec::new();
            for (row, ranges) in rows {
                if row >= rope.line_count() {
                    continue;
                }
                let start = rope.line_start(row);
                out.extend(
                    ranges
                        .iter()
                        .map(|r| (start + r.start..start + r.end, color)),
                );
            }
            out
        };
        let modified: Vec<_> = model
            .hunks()
            .iter()
            .filter(|h| h.kind == HunkKind::Modified)
            .cloned()
            .collect();
        let left_words = words(
            &self.left_doc,
            &mut modified
                .iter()
                .flat_map(|h| h.base_rows.clone())
                .map(|r| (r as usize, model.old_words(r as usize))),
            t.editor.diff_deleted_word,
            cx,
        );
        let right_words = words(
            &self.right_doc,
            &mut modified
                .iter()
                .flat_map(|h| h.rows.clone())
                .map(|r| (r as usize, model.new_words(r as usize))),
            t.editor.diff_added_word,
            cx,
        );
        self.left.update(cx, |e, cx| {
            e.set_row_highlights(left_rows, cx);
            e.set_text_highlights(left_words, cx);
        });
        self.right.update(cx, |e, cx| {
            e.set_row_highlights(right_rows, cx);
            e.set_text_highlights(right_words, cx);
        });
    }

    /// Puts the right caret on the first line of hunk `ix` and brings it into view;
    /// the left side follows through the scroll sync.
    pub(crate) fn reveal_hunk(&self, model: &DiffModel, ix: usize, cx: &mut gpui_kit::App) {
        let Some(hunk) = model.hunks().get(ix) else {
            return;
        };
        let line = hunk.rows.start as usize;
        self.right.update(cx, |e, cx| {
            let top = e.row_top(line);
            let target = (top - e.viewport_height() / 3.).max(0.);
            let (x, _) = e.scroll_position();
            e.set_scroll_position(x, target, cx);
            e.go_to(line, 0, cx);
        });
    }

    /// The strip between the editors: a band from each changed block on the left to
    /// its counterpart on the right, drawn from both views' positions in this frame.
    pub(crate) fn strip(&self, model: &DiffModel, cx: &gpui_kit::App) -> gpui_kit::AnyElement {
        use gpui_kit::IntoElement as _;
        let t = glint_theme::theme(cx).clone();
        let blocks: Vec<(Range<u32>, Range<u32>, HunkKind)> = model
            .hunks()
            .iter()
            .map(|h| (h.base_rows.clone(), h.rows.clone(), h.kind))
            .collect();
        let (left, right) = (self.left.clone(), self.right.clone());
        div()
            .flex_none()
            .w(px(STRIP_WIDTH))
            .h_full()
            .bg(t.surface.panel)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds: Bounds<Pixels>, _, window, cx| {
                        // A band whose block is scrolled partly out of view keeps its
                        // curve inside the strip (it would reach into a header above).
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            let (l, r) = (left.read(cx), right.read(cx));
                            let (l_scroll, r_scroll) =
                                (l.scroll_position().1, r.scroll_position().1);
                            let top = bounds.top();
                            let (x0, x1) = (bounds.left(), bounds.right());
                            let mid = (x0 + x1) / 2.;
                            for (old, new, kind) in &blocks {
                                let y = |editor: &Editor, row: u32, scroll: f32| {
                                    top + px(editor.row_top(row as usize) - scroll)
                                };
                                let (lt, lb) = (y(l, old.start, l_scroll), y(l, old.end, l_scroll));
                                let (rt, rb) = (y(r, new.start, r_scroll), y(r, new.end, r_scroll));
                                // Off screen on both sides: nothing to draw.
                                if (lb < top && rb < top)
                                    || (lt > bounds.bottom() && rt > bounds.bottom())
                                {
                                    continue;
                                }
                                let color = match kind {
                                    HunkKind::Added => t.git.added,
                                    HunkKind::Deleted => t.git.deleted,
                                    HunkKind::Modified => t.git.modified,
                                }
                                .opacity(0.22);
                                // A block that is empty on one side still shows a 2px edge.
                                let (lb, rb) = (lb.max(lt + px(2.)), rb.max(rt + px(2.)));
                                let mut path = PathBuilder::fill();
                                path.move_to(point(x0, lt));
                                path.cubic_bezier_to(point(x1, rt), point(mid, lt), point(mid, rt));
                                path.line_to(point(x1, rb));
                                path.cubic_bezier_to(point(x0, lb), point(mid, rb), point(mid, lb));
                                path.close();
                                if let Ok(path) = path.build() {
                                    window.paint_path(path, color);
                                }
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

impl DiffView {
    /// A pane scrolled: the other one follows, so the row in the middle of the
    /// view that moved shows next to its counterpart.
    fn follow(&mut self, moved: Pane, cx: &mut Context<Self>) {
        let Some(split) = self.split.as_mut() else {
            return;
        };
        let (source, target) = match moved {
            Pane::Left => (&split.left, &split.right),
            Pane::Right => (&split.right, &split.left),
        };
        let position = source.read(cx).scroll_position();
        // This view's own follow: done.
        if let Some((pane, expected)) = split.expected
            && pane == moved
            && (expected.1 - position.1).abs() < 1.
        {
            split.expected = None;
            return;
        }
        let (row, height) = {
            let s = source.read(cx);
            (
                s.row_at(position.1 + s.viewport_height() / 2.),
                s.viewport_height(),
            )
        };
        let other_row = match moved {
            Pane::Left => self.model.new_row_at(row),
            Pane::Right => self.model.old_row_at(row),
        };
        let (target_pos, other) = {
            let t = target.read(cx);
            // The fraction is of the row's whole height on screen: a soft-wrapped row
            // spans several screen rows, and the other side must glide through all
            // of them instead of moving one row's height and then jumping.
            let row = saturate::<usize>(other_row.floor());
            let y = t.row_top(row) + other_row.fract() * t.row_span(row);
            let _ = height;
            (
                (position.0, (y - t.viewport_height() / 2.).max(0.)),
                t.scroll_position(),
            )
        };
        if (target_pos.1 - other.1).abs() < 1. && (target_pos.0 - other.0).abs() < 1. {
            return;
        }
        let other_pane = match moved {
            Pane::Left => Pane::Right,
            Pane::Right => Pane::Left,
        };
        split.expected = Some((other_pane, target_pos));
        let target = target.clone();
        target.update(cx, |e, cx| {
            e.set_scroll_position(target_pos.0, target_pos.1, cx)
        });
        cx.notify();
    }

    /// The right caret moved: the hunk under it becomes the current one.
    fn track_caret(&mut self, cx: &mut Context<Self>) {
        let Some(split) = self.split.as_ref() else {
            return;
        };
        let (row, _) = split.right.read(cx).cursor_position(cx);
        let hunks = self.model.hunks();
        let current = hunks.iter().position(|h| {
            let rows = h.rows.start as usize..(h.rows.end as usize).max(h.rows.start as usize + 1);
            rows.contains(&row)
        });
        if current.is_some() && current != self.current_hunk {
            self.current_hunk = current;
            cx.notify();
        }
    }

    /// The user's document changed: diff again after a short pause.
    fn schedule_rediff(&mut self, cx: &mut Context<Self>) {
        let Some(split) = self.split.as_mut() else {
            return;
        };
        split.rediff = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REDIFF_DELAY).await;
            this.update(cx, |this, cx| this.rediff(cx)).ok();
        }));
    }

    fn rediff(&mut self, cx: &mut Context<Self>) {
        let Some(new) = self.split.as_ref().map(|s| s.right_text(cx)) else {
            return;
        };
        let old = self.model.old_text().to_string();
        let path = self.path.clone();
        self.set_texts(&old, &new, path.as_deref(), cx);
    }

    /// Builds the two editors for the side-by-side layout if they are missing.
    pub(super) fn ensure_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.split.is_some() || !self.side_by_side {
            return;
        }
        let options = self.editor_options.clone().unwrap_or_default();
        let split = Split::new(
            self.model.old_text(),
            self.model.new_text(),
            self.document.clone(),
            self.path.as_deref(),
            options,
            window,
            cx,
        );
        split.paint_model(&self.model, cx);
        self.split = Some(split);
        if let Some(ix) = self.current_hunk
            && let Some(split) = &self.split
        {
            split.reveal_hunk(&self.model, ix, cx);
        }
    }
}

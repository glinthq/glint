//! The hover card: what is said about the code under the pointer.
//!
//! When the pointer rests on a word (`editor.hover.delay`, 300 ms) the
//! editor shows the problems reported there (a linter's or a language
//! server's) at once, and asks its host for more with
//! [`EditorEvent::HoverRequested`]; the host answers with
//! [`Editor::show_hover`] (a language server's Markdown). The card stays
//! while the pointer is on the word or on the card, and goes on typing,
//! scrolling or Escape. "Show Hover" (⌘K ⌘I) opens it at the caret.

use std::ops::Range;
use std::time::Duration;

use glint_text::RopeExt;
use glint_ui::IconName;
use glint_ui::markdown::Opens;
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Point,
    SharedString, StatefulInteractiveElement, Styled, Task, div, prelude::FluentBuilder as _, px,
};

use super::{Editor, EditorEvent};
use crate::document::{Diagnostic, Severity};
use crate::problem_text::{self, ShownLine};

/// Highlights a Markdown code block in the editor's colors (a hover's
/// signature, a completion's example, a code block in the Markdown preview), for
/// `TextView::code_block_highlighter`. A block whose language Glint has no grammar
/// for stays plain.
pub fn code_highlighter(
    colors: glint_theme::SyntaxColors,
) -> impl Fn(&gpui_kit::base::text::CodeBlock) -> Vec<(Range<usize>, gpui_kit::HighlightStyle)>
+ Send
+ Sync
+ 'static {
    move |block| {
        let Some(language) = block
            .lang()
            .as_deref()
            .and_then(glint_syntax::LanguageId::from_name)
            .filter(|language| language.has_grammar())
        else {
            return Vec::new();
        };
        let code = block.code();
        let rope = glint_text::Rope::from_str(&code);
        let Ok(tree) = glint_syntax::SyntaxTree::parse(language, &rope) else {
            return Vec::new();
        };
        tree.highlights(&rope, 0..code.len())
            .into_iter()
            .filter(|span| span.kind != glint_syntax::HighlightKind::Text)
            .map(|span| {
                (
                    span.range,
                    gpui_kit::HighlightStyle {
                        color: Some(crate::layout::syntax_color(&colors, span.kind)),
                        ..Default::default()
                    },
                )
            })
            .collect()
    }
}

/// What the card shows.
pub(crate) struct HoverPopup {
    /// The text it is about (it stays while the pointer is in it).
    range: Range<usize>,
    /// The offset the host was asked about.
    requested: usize,
    diagnostics: Vec<Diagnostic>,
    /// Each problem's lines as drawn, for those with a detail: highlighted
    /// once, when the card opens.
    shown: Vec<Option<Vec<ShownLine>>>,
    markdown: Option<SharedString>,
    /// The link there: where it leads, and how to follow it.
    link: Option<(SharedString, SharedString)>,
    /// Opened at the caret by the command: stays until the caret moves.
    keyboard: bool,
    /// Keys the Markdown view (a new card, a new view).
    generation: usize,
}

#[derive(Default)]
pub(crate) struct HoverState {
    /// The text under the pointer, waiting for the delay.
    target: Option<Range<usize>>,
    timer: Option<Task<()>>,
    popup: Option<HoverPopup>,
    /// The pointer is over the card.
    over_popup: bool,
    generation: usize,
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

impl Editor {
    /// The word (or the one character) at `offset` of the text.
    fn hover_range_at(&self, offset: usize, cx: &Context<Self>) -> Option<Range<usize>> {
        let rope = self.document.read(cx).text();
        let ch = rope.char_at(offset)?;
        if ch.is_whitespace() {
            return None;
        }
        if !is_word_char(ch) {
            return Some(offset..offset + ch.len_utf8());
        }
        let line = rope.line_range(rope.row_of(offset));
        let text = rope.text_in(line.clone());
        let at = offset - line.start;
        let start = text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_word_char(*c))
            .last()
            .map_or(at, |(i, _)| i);
        let end = text[at..]
            .char_indices()
            .find(|(_, c)| !is_word_char(*c))
            .map_or(text.len(), |(i, _)| at + i);
        Some(line.start + start..line.start + end)
    }

    /// The text under a window position: the character the pointer is over
    /// (not the caret slot nearest to it), widened to its word.
    fn hover_target_at(&self, position: Point<Pixels>, cx: &Context<Self>) -> Option<Range<usize>> {
        let (offset, _) = self.hit(position, cx);
        let rope = self.document.read(cx).text();
        let slot = self.position_for_offset(offset, cx)?;
        let start = if position.x >= slot.x {
            offset
        } else {
            rope.prev_grapheme_boundary(offset)
        };
        let ch = rope.char_at(start)?;
        if ch == '\n' {
            return None;
        }
        // The pointer must be over the character, not past the line's end.
        let left = self.position_for_offset(start, cx)?;
        let right = self.position_for_offset(start + ch.len_utf8(), cx);
        let cell = self.geometry.as_ref().map_or(px(8.), |g| g.cell_width);
        let right_x = right
            .filter(|r| r.y == left.y)
            .map_or(left.x + cell, |r| r.x);
        if position.x < left.x || position.x >= right_x.max(left.x + px(1.)) {
            return None;
        }
        self.hover_range_at(start, cx)
    }

    /// The pointer moved (no button down): the card follows it.
    pub(crate) fn hover_pointer(
        &mut self,
        position: Point<Pixels>,
        over_text: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.options.hover || self.completion.is_some() {
            return;
        }
        let target = over_text
            .then(|| self.hover_target_at(position, cx))
            .flatten()
            // Anywhere on a link is the link: the card stays while the pointer moves along it.
            .map(|target| {
                self.link_on(target.start, cx)
                    .map_or(target, |link| link.range.clone())
            });
        if let Some(popup) = &self.card.popup {
            let inside = target.as_ref().is_some_and(|t| {
                t.start < popup.range.end.max(popup.range.start + 1) && t.end > popup.range.start
            });
            if !inside && !self.card.over_popup && !popup.keyboard {
                self.card.popup = None;
                cx.notify();
            }
        }
        if target == self.card.target || self.card.over_popup {
            return;
        }
        self.card.target = target.clone();
        self.card.timer = None;
        let Some(range) = target else {
            return;
        };
        if self
            .card
            .popup
            .as_ref()
            .is_some_and(|popup| popup.range == range)
        {
            return;
        }
        let delay = Duration::from_millis(self.options.hover_delay as u64);
        self.card.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| {
                if this.card.target.as_ref() == Some(&range) {
                    this.open_hover(range, false, cx);
                }
            })
            .ok();
        }));
    }

    /// Opens the card about `range`: its problems now, the host's answer
    /// when it comes.
    fn open_hover(&mut self, range: Range<usize>, keyboard: bool, cx: &mut Context<Self>) {
        // On a link the card is about all of it, and names where it leads.
        let link = self
            .link_on(range.start, cx)
            .map(|link| (link.range.clone(), link.label.clone()));
        let range = match &link {
            Some((link, _)) => range.start.min(link.start)..range.end.max(link.end),
            None => range,
        };
        let link = link.map(|(_, label)| {
            let key = if glint_ui::platform(cx).is_mac() {
                "⌘"
            } else {
                "Ctrl"
            };
            (label, format!("Follow link ({key} + click)").into())
        });
        let diagnostics: Vec<Diagnostic> = self
            .document
            .read(cx)
            .diagnostics()
            .iter()
            .filter(|d| {
                (d.range.start < range.end && d.range.end > range.start)
                    || (d.range.is_empty() && range.contains(&d.range.start))
            })
            .cloned()
            .collect();
        let readable = self.options.readable_typescript_errors;
        let shown = diagnostics
            .iter()
            .map(|d| {
                d.detail
                    .as_ref()
                    .map(|detail| problem_text::shown_lines(detail, readable))
            })
            .collect();
        self.card.generation += 1;
        self.card.popup = Some(HoverPopup {
            requested: range.start,
            range,
            diagnostics,
            shown,
            markdown: None,
            link,
            keyboard,
            generation: self.card.generation,
        });
        let offset = self.card.popup.as_ref().map_or(0, |p| p.requested);
        cx.emit(EditorEvent::HoverRequested { offset });
        cx.notify();
    }

    /// Opens the card about `range` as one opened from the keyboard: it stays until the caret
    /// leaves the range or Escape (a click on a problem's note).
    pub(crate) fn open_hover_for(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.card.timer = None;
        self.card.target = Some(range.clone());
        self.open_hover(range, true, cx);
    }

    /// "Show Hover": the card for the word at the caret.
    pub fn show_hover_at_caret(&mut self, cx: &mut Context<Self>) {
        let caret = self.selections.primary().head;
        let range = self
            .hover_range_at(caret, cx)
            .or_else(|| {
                caret
                    .checked_sub(1)
                    .and_then(|before| self.hover_range_at(before, cx))
            })
            .unwrap_or(caret..caret);
        self.open_hover(range, true, cx);
    }

    /// Opens the card about the word at `offset`, as if the pointer rested
    /// there (screenshots, tests).
    pub fn hover_at(&mut self, offset: usize, cx: &mut Context<Self>) {
        if let Some(range) = self.hover_range_at(offset, cx) {
            self.card.target = Some(range.clone());
            self.open_hover(range, false, cx);
        }
    }

    /// The host's answer to [`EditorEvent::HoverRequested`] for `offset`:
    /// Markdown about `range` (or about the word asked about). Ignored when
    /// the card has moved on.
    pub fn show_hover(
        &mut self,
        offset: usize,
        range: Option<Range<usize>>,
        markdown: SharedString,
        cx: &mut Context<Self>,
    ) {
        let Some(popup) = self.card.popup.as_mut() else {
            return;
        };
        if popup.requested != offset {
            return;
        }
        if let Some(range) = range.filter(|r| r.start <= offset && r.end >= offset) {
            popup.range = popup.range.start.min(range.start)..popup.range.end.max(range.end);
        }
        popup.markdown = Some(markdown);
        cx.notify();
    }

    /// Closes the card.
    pub fn hide_hover(&mut self, cx: &mut Context<Self>) {
        self.card.timer = None;
        self.card.over_popup = false;
        if self.card.popup.take().is_some() {
            cx.notify();
        }
    }

    /// Whether the card is open (it may wait for the host's answer).
    pub(crate) fn card_open(&self) -> bool {
        self.card.popup.is_some()
    }

    /// The card's link line, while it shows one: where the link leads and how to
    /// follow it (`src/lib/api.ts`, "Follow link (⌘ + click)").
    pub fn hover_link(&self) -> Option<(SharedString, SharedString)> {
        self.card
            .popup
            .as_ref()
            .and_then(|popup| popup.link.clone())
    }

    /// Whether the card has something to show and is drawn.
    pub fn hover_card_shown(&self) -> bool {
        self.card.popup.as_ref().is_some_and(|popup| {
            !popup.diagnostics.is_empty() || popup.markdown.is_some() || popup.link.is_some()
        })
    }

    /// The parts of the card in the order it draws them: `problems`, `markdown`, `link`
    /// (tests).
    pub fn hover_parts(&self) -> Vec<&'static str> {
        let Some(popup) = &self.card.popup else {
            return Vec::new();
        };
        [
            (!popup.diagnostics.is_empty()).then_some("problems"),
            popup.markdown.is_some().then_some("markdown"),
            popup.link.is_some().then_some("link"),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Whether the card is shown, and its Markdown (tests).
    pub fn hover_markdown(&self) -> Option<Option<SharedString>> {
        self.card.popup.as_ref().map(|popup| popup.markdown.clone())
    }

    /// The problems the card shows, each as the text it draws: its lines
    /// joined by `\n`, each indented two spaces a level, who says it at the
    /// end (tests).
    pub fn hover_problem_text(&self) -> Option<Vec<String>> {
        let popup = self.card.popup.as_ref()?;
        Some(
            popup
                .diagnostics
                .iter()
                .zip(&popup.shown)
                .map(|(d, shown)| match shown {
                    Some(lines) => problem_text::as_text(lines),
                    None => d.message.to_string(),
                })
                .collect(),
        )
    }

    /// The caret moved: a card opened at the caret goes.
    pub(crate) fn hover_follow_caret(&mut self, cx: &mut Context<Self>) {
        let caret = self.selections.primary().head;
        let moved = self
            .card
            .popup
            .as_ref()
            .is_some_and(|p| p.keyboard && !(p.range.start <= caret && caret <= p.range.end));
        if moved {
            self.hide_hover(cx);
        }
    }

    /// The card, above the word (below it near the top of the window).
    pub(crate) fn render_hover(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let popup = self.card.popup.as_ref()?;
        if popup.diagnostics.is_empty() && popup.markdown.is_none() && popup.link.is_none() {
            return None;
        }
        let origin = self.position_for_offset(popup.range.start, cx)?;
        let t = glint_theme::theme(cx).clone();
        let line_height = self.row_height();
        // Above the word when there is room for a card above it.
        let above = origin.y > px(180.);
        let position = if above {
            gpui_kit::point(origin.x, origin.y - px(4.))
        } else {
            gpui_kit::point(origin.x, origin.y + line_height + px(4.))
        };
        let problems: Vec<AnyElement> = popup
            .diagnostics
            .iter()
            .zip(&popup.shown)
            .enumerate()
            .map(|(ix, (d, shown))| {
                let (icon, color) = match d.severity {
                    Severity::Error => (IconName::CircleX, t.status.error),
                    Severity::Warning => (IconName::TriangleAlert, t.status.warning),
                    Severity::Info => (IconName::Info, t.status.info),
                    Severity::Hint => (IconName::Info, t.text.muted),
                };
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(div().pt(px(2.)).child(glint_ui::icon(icon, px(13.), color)))
                    .child(match shown {
                        Some(lines) => problem_text::render(ix, lines, &t),
                        None => div()
                            .min_w_0()
                            .text_color(t.text.primary)
                            .child(d.message.clone())
                            .into_any_element(),
                    })
                    .into_any_element()
            })
            .collect();
        let has_problems = !problems.is_empty();
        let has_markdown = popup.markdown.is_some();
        let link = popup.link.clone();
        let markdown = popup.markdown.clone();
        let generation = popup.generation;
        let frame = div()
            .id("glint-hover")
            .debug_selector(|| "glint-hover".into())
            .occlude()
            .max_w(px(560.))
            .max_h(px(360.))
            .overflow_y_scroll()
            .px(px(12.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .bg(t.surface.elevated)
            .border_1()
            .border_color(t.border.subtle)
            .rounded(t.radius.lg)
            .shadow(t.shadow.popover.clone())
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.secondary)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.card.over_popup = *hovered;
                cx.notify();
            }))
            .children(problems)
            .when_some(markdown, |frame, markdown| {
                frame
                    .when(has_problems, |frame| {
                        frame.child(glint_ui::separator().mx(px(-12.)))
                    })
                    .child(
                        glint_ui::markdown::view(
                            ("glint-hover-markdown", generation),
                            markdown,
                            Opens::Web,
                        )
                        .code_block_highlighter(code_highlighter(t.syntax.clone())),
                    )
            })
            .when_some(link, |frame, (label, hint)| {
                frame
                    .when(has_problems || has_markdown, |frame| {
                        frame.child(glint_ui::separator().mx(px(-12.)))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap(px(6.))
                            .child(
                                div()
                                    .min_w_0()
                                    .font_family(t.font.code_family.clone())
                                    .text_color(t.text.primary)
                                    .child(label),
                            )
                            .child(div().text_color(t.text.muted).child("—"))
                            .child(div().text_color(t.text.muted).child(hint)),
                    )
            });
        let anchor = if above {
            gpui_kit::Anchor::BottomLeft
        } else {
            gpui_kit::Anchor::TopLeft
        };
        Some(
            gpui_kit::deferred(
                gpui_kit::anchored()
                    .position(position)
                    .anchor(anchor)
                    .snap_to_window_with_margin(px(8.))
                    .child(frame),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

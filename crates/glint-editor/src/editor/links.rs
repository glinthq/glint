//! Links in code: the paths and addresses the host found in the text ([`Editor::set_links`]), and a
//! symbol the host has a definition for.
//!
//! - Before ⌘ (Ctrl off macOS) is pressed, links marked `underlined` (VS Code's document
//!   links: CSS, HTML and Markdown paths, web addresses) are underlined in the text's own
//!   colour; an import's path is not.
//! - While ⌘ is held, the link under the pointer is drawn in the link colour, underlined,
//!   and the pointer is a hand. Pressing ⌘ while the pointer rests shows it; releasing ⌘,
//!   another key, a scroll, an edit or losing focus take it away.
//! - Over a word that is no link, ⌘ asks the host once per word
//!   ([`EditorEvent::DefinitionLinkRequested`]); its answer ([`Editor::show_symbol_link`])
//!   is drawn the same way.
//! - ⌘-click on a link emits [`EditorEvent::FollowLink`] instead of
//!   [`EditorEvent::CmdClick`] and starts no selection.
//!
//! Links move with the text; an edit inside one removes it until the host sets them again.

use std::ops::Range;

use glint_syntax::{HighlightKind, HighlightSpan};
use glint_text::{ChangeSet, RopeExt};
use gpui_kit::{Context, Modifiers, Pixels, Point, SharedString};

use super::{Editor, EditorEvent};

/// A link in the text, given by the host with [`Editor::set_links`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorLink {
    /// Bytes of the link: the path without its quotes, the address.
    pub range: Range<usize>,
    /// Where it leads, as the hover card names it: a path relative to the workspace
    /// (`src/lib/api.ts`), a web address.
    pub label: SharedString,
    /// Underlined before ⌘ is held (VS Code's document links). An import's path is not.
    pub underlined: bool,
    /// The host's own number for it, given back by [`EditorEvent::FollowLink`].
    pub id: u64,
}

/// What is drawn as the link under the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Active {
    range: Range<usize>,
    /// The host's link; `None` for a symbol the host has a definition for.
    id: Option<u64>,
}

#[derive(Default)]
pub(crate) struct LinkState {
    /// Sorted by start, without overlaps.
    links: Vec<EditorLink>,
    /// The link modifier is held.
    held: bool,
    /// Where the pointer rests over the text (no button down).
    pointer: Option<Point<Pixels>>,
    active: Option<Active>,
    /// The word last asked about with [`EditorEvent::DefinitionLinkRequested`].
    asked: Option<Range<usize>>,
    /// The host's answer for `asked`.
    symbol: Option<Range<usize>>,
}

/// Characters around a link that still count as being on it (a path's quotes, an
/// autolink's angle brackets).
fn is_wrapper(ch: char) -> bool {
    matches!(ch, '"' | '\'' | '<' | '>' | '`')
}

/// Whether `ch` typed at a link's edge makes it part of the path.
fn continues_path(ch: char) -> bool {
    !ch.is_whitespace()
        && !is_wrapper(ch)
        && !matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';')
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

impl Editor {
    /// Replaces the links of the text, found in the document's text of `version`; links
    /// found in an older text are dropped (the host finds them again). With
    /// `editor.links` off, there are none.
    pub fn set_links(&mut self, mut links: Vec<EditorLink>, version: u64, cx: &mut Context<Self>) {
        if version != self.document.read(cx).version() {
            return;
        }
        if !self.options.links {
            links.clear();
        }
        let len = self.document.read(cx).text().len();
        links.retain(|link| link.range.start < link.range.end && link.range.end <= len);
        links.sort_by_key(|link| link.range.start);
        links.dedup_by(|b, a| b.range.start < a.range.end);
        if links != self.links.links {
            self.links.links = links;
            self.refresh_link(cx);
            cx.notify();
        }
    }

    /// The links of the text, in order (moved with its edits).
    pub fn links(&self) -> &[EditorLink] {
        &self.links.links
    }

    /// The link that holds byte `offset` (F12 and Open Link at the caret: the caret
    /// right after a link is still on it).
    pub fn link_at(&self, offset: usize) -> Option<&EditorLink> {
        self.links
            .links
            .iter()
            .find(|link| link.range.start <= offset && offset <= link.range.end)
    }

    /// The host's answer to [`EditorEvent::DefinitionLinkRequested`] for `offset`: the
    /// symbol there has a definition, and `range` is what to draw as its link. Ignored
    /// when the pointer has left that word or ⌘ is no longer held.
    pub fn show_symbol_link(&mut self, offset: usize, range: Range<usize>, cx: &mut Context<Self>) {
        let current = self
            .links
            .asked
            .as_ref()
            .is_some_and(|asked| asked.start == offset);
        if !current || !self.links.held || range.start >= range.end {
            return;
        }
        self.links.symbol = Some(range);
        self.refresh_link(cx);
    }

    /// As if ⌘ were held with the pointer on the character at `offset` (screenshots,
    /// tests). Needs a frame drawn: the pointer's place comes from it.
    pub fn hold_link_modifier_at(&mut self, offset: usize, cx: &mut Context<Self>) {
        let Some(slot) = self.position_for_offset(offset, cx) else {
            return;
        };
        self.links.held = true;
        self.links.pointer = Some(gpui_kit::point(
            slot.x + gpui_kit::px(2.),
            slot.y + gpui_kit::px(5.),
        ));
        self.refresh_link(cx);
    }

    /// What is drawn as the link under the pointer, if anything.
    pub fn active_link(&self) -> Option<Range<usize>> {
        self.links
            .active
            .as_ref()
            .map(|active| active.range.clone())
    }

    /// Whether the pointer is a hand: ⌘ is held over a link.
    pub fn shows_hand(&self) -> bool {
        self.links.active.is_some()
    }

    /// The link ranges drawn underlined, in order, and whether each is the active one
    /// (in the link colour) or underlined in its text's colour.
    pub fn link_underlines(&self) -> Vec<(Range<usize>, bool)> {
        let active = self.links.active.as_ref();
        let mut out: Vec<(Range<usize>, bool)> = self
            .links
            .links
            .iter()
            .filter(|link| active.is_none_or(|a| a.range != link.range))
            .filter(|link| link.underlined)
            .map(|link| (link.range.clone(), false))
            .collect();
        if let Some(active) = active {
            out.push((active.range.clone(), true));
        }
        out.sort_by_key(|(range, _)| range.start);
        out
    }

    /// The link, if any, whose text holds the character at `offset` or that `offset`'s
    /// character wraps (its quote).
    pub(crate) fn link_on(&self, offset: usize, cx: &Context<Self>) -> Option<&EditorLink> {
        let rope = self.document.read(cx).text();
        let ch = rope.char_at(offset);
        self.links.links.iter().find(|link| {
            link.range.contains(&offset)
                || (ch.is_some_and(is_wrapper)
                    && (offset + ch.map_or(1, char::len_utf8) == link.range.start
                        || offset == link.range.end))
        })
    }

    /// The first byte of the character under a window position (not the caret slot
    /// nearest to it), if the pointer is over one.
    pub(crate) fn char_under(&self, position: Point<Pixels>, cx: &Context<Self>) -> Option<usize> {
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
        let left = self.position_for_offset(start, cx)?;
        let right = self.position_for_offset(start + ch.len_utf8(), cx);
        let cell = self
            .geometry
            .as_ref()
            .map_or(gpui_kit::px(8.), |g| g.cell_width);
        let right_x = right
            .filter(|r| r.y == left.y)
            .map_or(left.x + cell, |r| r.x);
        (position.x >= left.x && position.x < right_x.max(left.x + gpui_kit::px(1.)))
            .then_some(start)
    }

    /// The host's id of the link under the pointer at `position`.
    pub(crate) fn link_id_under(&self, position: Point<Pixels>, cx: &Context<Self>) -> Option<u64> {
        let offset = self.char_under(position, cx)?;
        self.link_on(offset, cx).map(|link| link.id)
    }

    /// The pointer moved: the link under it, with ⌘ held, is the active one.
    pub(crate) fn link_pointer(
        &mut self,
        position: Point<Pixels>,
        modifiers: &Modifiers,
        over_text: bool,
        cx: &mut Context<Self>,
    ) {
        self.links.held = self.is_link_modifier(modifiers, cx);
        self.links.pointer = over_text.then_some(position);
        self.refresh_link(cx);
    }

    /// The modifiers changed while the focus is elsewhere (the host hears it): ⌘
    /// pressed or released over a link shows or hides it as it does in the editor.
    pub fn modifiers_changed(&mut self, modifiers: &Modifiers, cx: &mut Context<Self>) {
        self.link_modifiers(modifiers, cx);
    }

    /// The modifiers changed (⌘ pressed or released while the pointer rests).
    pub(crate) fn link_modifiers(&mut self, modifiers: &Modifiers, cx: &mut Context<Self>) {
        let held = self.is_link_modifier(modifiers, cx);
        if held != self.links.held {
            self.links.held = held;
            self.refresh_link(cx);
        }
    }

    /// A key went down: another key with ⌘ held takes the link away (so ⌘S does not
    /// leave a hand behind) until the pointer moves again.
    pub(crate) fn link_key_down(&mut self, cx: &mut Context<Self>) {
        if self.links.held {
            self.links.held = false;
            self.refresh_link(cx);
        }
    }

    /// A scroll, an edit or the focus leaving: nothing is active until the pointer moves.
    pub(crate) fn deactivate_link(&mut self, cx: &mut Context<Self>) {
        self.links.held = false;
        self.links.asked = None;
        self.links.symbol = None;
        self.refresh_link(cx);
    }

    /// The text changed: links move with it, one an edit touched inside goes.
    pub(crate) fn links_edited(&mut self, changes: &[ChangeSet], cx: &mut Context<Self>) {
        if !self.links.links.is_empty() {
            let mut links = std::mem::take(&mut self.links.links);
            for change in changes {
                links.retain_mut(|link| {
                    let touched = change.edits().iter().any(|edit| {
                        let r = &edit.range;
                        // Inside, or replacing part of it; an insertion at either end
                        // that continues the path (`x` after `./foo`, `.` before it)
                        // changes what it names, while a space or a quote only moves it.
                        let continues = |ch: Option<char>| ch.is_some_and(continues_path);
                        (r.start < link.range.end && r.end > link.range.start)
                            || (r.start > link.range.start && r.start < link.range.end)
                            || (r.is_empty()
                                && ((r.start == link.range.end
                                    && continues(edit.text.chars().next()))
                                    || (r.start == link.range.start
                                        && continues(edit.text.chars().last()))))
                    });
                    if touched {
                        return false;
                    }
                    let start = change.map_offset(link.range.start, glint_text::Bias::Right);
                    let end = change.map_offset(link.range.end, glint_text::Bias::Left);
                    link.range = start..end.max(start);
                    link.range.start < link.range.end
                });
            }
            self.links.links = links;
        }
        self.deactivate_link(cx);
    }

    /// Whether `modifiers` are the link modifier alone: ⌘ on macOS, Ctrl elsewhere (a
    /// `Platform` value), without ⌥ (⌥-click adds a caret).
    fn is_link_modifier(&self, modifiers: &Modifiers, cx: &Context<Self>) -> bool {
        glint_ui::primary_modifier(modifiers, cx) && !modifiers.alt && !modifiers.shift
    }

    /// Works out what is active from the modifier and the pointer, and redraws the rows
    /// that changed.
    fn refresh_link(&mut self, cx: &mut Context<Self>) {
        let mut next = None;
        if let (true, Some(position)) = (self.links.held, self.links.pointer) {
            let offset = self.char_under(position, cx);
            if let Some(link) = offset.and_then(|offset| self.link_on(offset, cx)) {
                next = Some(Active {
                    range: link.range.clone(),
                    id: Some(link.id),
                });
                self.links.asked = None;
                self.links.symbol = None;
            } else {
                let word = offset.and_then(|offset| self.word_on(offset, cx));
                if word != self.links.asked {
                    self.links.symbol = None;
                    self.links.asked = word.clone();
                    if let Some(word) = word {
                        cx.emit(EditorEvent::DefinitionLinkRequested { offset: word.start });
                    }
                }
                next = self
                    .links
                    .symbol
                    .clone()
                    .map(|range| Active { range, id: None });
            }
        } else if !self.links.held {
            self.links.asked = None;
            self.links.symbol = None;
        }
        if next != self.links.active {
            let rope = self.document.read(cx).text().clone();
            for active in [&self.links.active, &next].into_iter().flatten() {
                let first = rope.row_of(active.range.start.min(rope.len()));
                let last = rope.row_of(active.range.end.min(rope.len()));
                self.cache.forget_rows(first..last + 1);
            }
            self.links.active = next;
            cx.notify();
        }
    }

    /// The word of identifier characters at `offset`.
    fn word_on(&self, offset: usize, cx: &Context<Self>) -> Option<Range<usize>> {
        let rope = self.document.read(cx).text();
        if !rope.char_at(offset).is_some_and(is_word_char) {
            return None;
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
}

/// `spans` (the highlights of `range`, sorted) with `active` drawn as a link: its part of
/// `range` takes [`HighlightKind::Link`], the spans around it keep theirs.
pub(crate) fn paint_active(
    spans: &mut Vec<HighlightSpan>,
    range: &Range<usize>,
    active: &Range<usize>,
) {
    let link = active.start.max(range.start)..active.end.min(range.end);
    if link.start >= link.end {
        return;
    }
    let mut out = Vec::with_capacity(spans.len() + 2);
    for span in spans.drain(..) {
        if span.range.end <= link.start || span.range.start >= link.end {
            out.push(span);
            continue;
        }
        if span.range.start < link.start {
            out.push(HighlightSpan {
                range: span.range.start..link.start,
                kind: span.kind,
            });
        }
        if span.range.end > link.end {
            out.push(HighlightSpan {
                range: link.end..span.range.end,
                kind: span.kind,
            });
        }
    }
    out.push(HighlightSpan {
        range: link,
        kind: HighlightKind::Link,
    });
    out.sort_by_key(|span| span.range.start);
    *spans = out;
}

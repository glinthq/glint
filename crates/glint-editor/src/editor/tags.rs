//! Matching tags: the tag pair at the caret, from the syntax tree.
//!
//! - The pair is looked up when the caret, the text or the tree changes, never per frame:
//!   the answer is cached by document version, syntax generation and caret.
//! - Both names get the matching bracket's box (`highlight-matching-tag.enabled`).
//! - Linked names are also filled (`theme.editor.linked_editing`, VS Code's
//!   `editor.linkedEditingBackground`), so Escape visibly unlinks them.
//! - Editing one name edits the other (`editor.linkedEditing`): right before an edit the
//!   view starts a linked editing session in the text editor when its only selection lies
//!   in one of two names that read the same. The session itself (`glint-text`) follows
//!   the edits, so it outlives states the parser no longer pairs (`<>` while renaming).
//! - As in VS Code, the names count as linked as soon as the caret rests in one of them:
//!   Escape then, before any edit, makes the next edit go to one tag
//!   only. The session itself still starts at that edit, so a caret passing through tag
//!   names changes nothing in the document's shared text editor.
//! - Go to Matching Tag moves the caret to the same place in the other name.

use std::cell::RefCell;
use std::ops::Range;

use glint_syntax::TagPair;
use glint_text::{RopeExt, SelectionSet};
use gpui_kit::{App, Context};

use super::{Autoscroll, Editor};

/// What a looked-up pair is valid for: document version, syntax generation, caret.
type TagKey = (u64, u64, usize);

/// What the view knows about the tag pair at its caret.
#[derive(Debug, Default)]
pub(crate) struct TagState {
    /// The pair at the caret and what it was looked up for.
    cache: RefCell<Option<(TagKey, Option<TagPair>)>>,
    /// The names boxed in the last frame.
    pub(crate) boxes: Vec<Range<usize>>,
    /// The linked names filled in the last frame.
    pub(crate) fills: Vec<Range<usize>>,
    /// Escape ended linked editing at this document version and these selections: no
    /// session starts again until one of them changes. A caret move clears it, since
    /// VS Code links again on any caret move, away and back included.
    cancelled: Option<(u64, SelectionSet)>,
}

impl Editor {
    /// The tag names boxed in the last frame (both names of the pair at the caret, or
    /// none): what `highlight-matching-tag.enabled` drew.
    pub fn matching_tag_boxes(&self) -> &[Range<usize>] {
        &self.tags.boxes
    }

    /// The linked tag names filled in the last frame (the names an edit here goes to,
    /// emptied ones included, or none): what `editor.linkedEditing` drew.
    pub fn linked_name_fills(&self) -> &[Range<usize>] {
        &self.tags.fills
    }

    /// The names an edit here would go to: the running session's for this view (in
    /// current coordinates, so an emptied name is an empty range), else the names the
    /// next edit would link. Empty when Escape unlinked them.
    pub(crate) fn linked_fill_ranges(&self, cx: &App) -> Vec<Range<usize>> {
        if self.linked_here(cx) {
            return self
                .document
                .read(cx)
                .text_editor()
                .linked_ranges()
                .to_vec();
        }
        if self.would_link(cx)
            && let Some(names) = self.linked_names(cx)
        {
            return names.to_vec();
        }
        Vec::new()
    }

    /// The pair of the tag holding the caret, when there is one selection.
    pub(crate) fn tag_pair_at_caret(&self, cx: &App) -> Option<TagPair> {
        if self.selections.len() != 1 {
            return None;
        }
        let head = self.selections.primary().head;
        let doc = self.document.read(cx);
        let key = (doc.version(), doc.syntax_generation(), head);
        if let Some((cached, pair)) = self.tags.cache.borrow().as_ref()
            && *cached == key
        {
            return pair.clone();
        }
        let pair = doc
            .syntax_tree()
            .and_then(|tree| tree.tag_pair(doc.text(), head));
        *self.tags.cache.borrow_mut() = Some((key, pair.clone()));
        pair
    }

    /// The two names to edit together: the only selection lies in one of them and the
    /// text editor can link them (they read the same, in name characters; a document
    /// whose names already differ starts no session).
    fn linked_names(&self, cx: &App) -> Option<[Range<usize>; 2]> {
        let pair = self.tag_pair_at_caret(cx)?;
        let selection = self.selections.primary().range();
        let inside =
            |name: &Range<usize>| name.start <= selection.start && selection.end <= name.end;
        if !inside(&pair.open) && !inside(&pair.close) {
            return None;
        }
        let names = [pair.open, pair.close];
        self.document
            .read(cx)
            .text_editor()
            .can_link(&names)
            .then_some(names)
    }

    /// Whether the text editor runs a session for this view's selections.
    fn linked_here(&self, cx: &App) -> bool {
        let text = self.document.read(cx).text_editor();
        text.in_linked_editing() && text.selections() == &self.selections
    }

    fn linked_cancelled(&self, cx: &App) -> bool {
        let version = self.document.read(cx).version();
        self.tags
            .cancelled
            .as_ref()
            .is_some_and(|(at, selections)| *at == version && *selections == self.selections)
    }

    /// Whether Escape ends linked editing here (`LinkedEditingInputVisible`): while a
    /// session runs for this view, and, as in VS Code, while the caret rests in a name
    /// the next edit would link. The first Escape there is linked editing's, before the
    /// find bar, the hover card or the selection; elsewhere Escape keeps its usual work.
    pub(crate) fn linked_editing_visible(&self, cx: &App) -> bool {
        self.linked_here(cx) || self.would_link(cx)
    }

    /// Whether the next edit would start linked editing ([`Self::arm_linked_editing`]).
    fn would_link(&self, cx: &App) -> bool {
        self.options.linked_editing
            && self.can_edit(cx)
            && !self.linked_cancelled(cx)
            && self.linked_names(cx).is_some()
    }

    /// Before an edit: starts linked editing of the tag pair at the caret when
    /// `editor.linkedEditing` is on, unless Escape just ended it here.
    pub(crate) fn arm_linked_editing(&mut self, cx: &mut Context<Self>) {
        if !self.options.linked_editing || self.linked_here(cx) || self.linked_cancelled(cx) {
            return;
        }
        self.tags.cancelled = None;
        if let Some(names) = self.linked_names(cx) {
            self.start_linked(names, cx);
        }
    }

    fn start_linked(&mut self, names: [Range<usize>; 2], cx: &mut Context<Self>) -> bool {
        let mut selections = self.selections.clone();
        let started = self.document.update(cx, |doc, cx| {
            doc.run(
                None,
                &mut selections,
                |text, _| text.start_linked_editing(&names),
                cx,
            )
        });
        cx.notify();
        started
    }

    /// After this view's selections changed from `previous`: an Escape given before no
    /// longer holds, and while the text editor links tag names for this view (it holds
    /// this view's selections), it learns the new ones right away, so a caret leaving the
    /// name (or a second caret) ends the session now rather than at the next edit. A
    /// caret moved in another view of the document leaves the session alone.
    pub(crate) fn linked_follow_caret(&mut self, previous: &SelectionSet, cx: &mut Context<Self>) {
        self.tags.cancelled = None;
        let text = self.document.read(cx).text_editor();
        if !text.in_linked_editing()
            || text.selections() != previous
            || text.selections() == &self.selections
        {
            return;
        }
        let mut selections = self.selections.clone();
        self.document
            .update(cx, |doc, cx| doc.run(None, &mut selections, |_, _| (), cx));
    }

    /// Start Linked Editing (`editor.action.linkedEditing`): links the pair's names at
    /// the caret even with `editor.linkedEditing` off.
    pub(crate) fn start_linked_editing(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit(cx) {
            return;
        }
        self.tags.cancelled = None;
        if let Some(names) = self.linked_names(cx) {
            self.start_linked(names, cx);
        }
    }

    /// Escape while linked (`cancelLinkedEditingInput`), in a rename or before its first
    /// edit: the next edit goes to one tag only.
    pub(crate) fn cancel_linked_editing(&mut self, cx: &mut Context<Self>) {
        if self.linked_here(cx) {
            self.select(None, cx, |text| text.cancel_linked_editing());
        }
        // After the session ended, so nothing that ending it did clears the mark.
        let version = self.document.read(cx).version();
        self.tags.cancelled = Some((version, self.selections.clone()));
        cx.notify();
    }

    /// Go to Matching Tag (`editor.emmet.action.matchTag`): the caret to the same place
    /// in the other name (clamped to it); nothing without a pair.
    pub(crate) fn go_to_matching_tag(&mut self, cx: &mut Context<Self>) {
        let Some(pair) = self.tag_pair_at_caret(cx) else {
            return;
        };
        let head = self.selections.primary().head;
        let rope = self.document.read(cx).text();
        let target = if in_closing_tag(rope, &pair, head) {
            pair.open.start + head.saturating_sub(pair.close.start).min(pair.open.len())
        } else {
            pair.close.start + head.saturating_sub(pair.open.start).min(pair.close.len())
        };
        // The names read the same, so this is a character boundary; a stale tree could
        // still say otherwise.
        let target = rope.clip_offset(target, glint_text::Bias::Left);
        self.change_selections(SelectionSet::cursor(target), Some(Autoscroll::Center), cx);
    }
}

/// Whether `head` (in one of the pair's tags) is in the closing tag: at or after the
/// `<` of its `</`. Whitespace before that `<` is the element's content, so a caret right
/// after the opening `>` stays in the opening tag, as [`glint_syntax::SyntaxTree::tag_pair`]
/// found it.
fn in_closing_tag(rope: &glint_text::Rope, pair: &TagPair, head: usize) -> bool {
    let mut start = pair.close.start;
    let mut back_over = |pred: fn(char) -> bool| {
        let mut moved = false;
        while start > pair.open.end
            && let Some(c) = rope.char_before(start)
            && pred(c)
        {
            start -= c.len_utf8();
            moved = true;
            if !c.is_whitespace() {
                break;
            }
        }
        moved
    };
    back_over(char::is_whitespace);
    back_over(|c| c == '/');
    back_over(char::is_whitespace);
    back_over(|c| c == '<');
    head >= start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caret_side_of_a_pair() {
        let text = "<div a=\"1\"></div>";
        let rope = glint_text::Rope::from_str(text);
        let pair = TagPair {
            open: 1..4,
            close: 13..16,
        };
        for head in [0, 1, 4, 6, 10] {
            assert!(!in_closing_tag(&rope, &pair, head), "{head}");
        }
        for head in [11, 12, 13, 16, 17] {
            assert!(in_closing_tag(&rope, &pair, head), "{head}");
        }
        // Only whitespace between the tags: right after `>` is still the opening tag.
        let rope = glint_text::Rope::from_str("<div>\n  </div>");
        let pair = TagPair {
            open: 1..4,
            close: 10..13,
        };
        for head in [0, 4, 5, 6] {
            assert!(!in_closing_tag(&rope, &pair, head), "{head}");
        }
        for head in [8, 9, 10, 14] {
            assert!(in_closing_tag(&rope, &pair, head), "{head}");
        }
    }
}

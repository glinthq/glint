//! The completion list (VS Code's suggest widget).
//!
//! The editor knows nothing of where completions come from: the host asks a
//! language server and hands the answer to [`Editor::show_completions`] with
//! the text it asked about. From then on the editor keeps the list itself:
//! typing more of the word filters it (fuzzy, like VS Code), the ranges
//! follow the edits, and accepting replaces the typed word with the item's
//! text (plus its other edits, such as an import) as one undo step.
//!
//! While the list is open the text area has the `SuggestWidget` key context,
//! deeper than `Editor`, so ↑ ↓ PageUp PageDown Enter Tab Escape move in it
//! and accept it instead of editing ([`crate::actions::bind_builtin_keys`]).

use std::ops::Range;

use glint_platform::num::{saturate, step_round};
use glint_text::{Bias, ChangeSet, Rope, RopeExt, SelectionSet};
use glint_ui::markdown::Opens;
use glint_ui::{HighlightedLabel, KindBadge, SymbolKind};
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, ScrollEvent, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _, px,
};

use super::{Autoscroll, Editor, EditorEvent};

/// Rows shown at once.
const VISIBLE_ROWS: usize = 10;
/// Width of the list (the FleetEdit mockup's).
const WIDTH: f32 = 470.;
/// The list's padding, a row's padding, the kind badge and the gap after it:
/// the labels start this far right of the list's edge, so they line up with
/// the typed word.
const LABEL_INSET: f32 = 5. + 8. + 16. + 9.;

/// One completion, ready to insert. Ranges are byte offsets of the text the
/// request was made against ([`Completions::text`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompletionItem {
    /// What the row shows.
    pub label: SharedString,
    /// Dimmed right after the label (`(…)`).
    pub label_detail: Option<SharedString>,
    /// Dimmed after that (a signature, a type).
    pub detail: Option<SharedString>,
    /// Documentation (Markdown), shown under the list for the selected row.
    pub documentation: Option<SharedString>,
    /// Its kind (the badge).
    pub kind: Option<SymbolKind>,
    /// What typing is matched against.
    pub filter_text: SharedString,
    /// The order among equally good matches.
    pub sort_text: SharedString,
    /// Selected first when nothing is typed yet.
    pub preselect: bool,
    /// Drawn faded.
    pub deprecated: bool,
    /// The bytes it replaces (the typed word; it may reach past the caret).
    pub replace: Range<usize>,
    /// What it inserts there.
    pub insert: SharedString,
    /// Where the caret goes inside `insert` (its end if `None`).
    pub cursor: Option<usize>,
    /// The snippet it inserts with its tabstops (VS Code syntax), in place of
    /// `insert`.
    pub snippet: Option<SharedString>,
    /// Other edits made with it (an import at the top of the file).
    pub additional_edits: Vec<(Range<usize>, SharedString)>,
}

/// An answer to one completion request.
#[derive(Clone, Debug, Default)]
pub struct Completions {
    /// The items, in the server's order.
    pub items: Vec<CompletionItem>,
    /// Typing more needs a new request (the host asks again).
    pub incomplete: bool,
    /// The text the request was made against.
    pub text: Rope,
    /// The caret in it.
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Match {
    index: usize,
    score: i32,
    /// Matched characters of the item's label.
    positions: Vec<usize>,
}

/// The open list.
pub(crate) struct CompletionMenu {
    items: Vec<CompletionItem>,
    /// Where the typed word starts (what filters the list).
    word_start: usize,
    incomplete: bool,
    matches: Vec<Match>,
    selected: usize,
    top: usize,
    /// The item the host was last told about (resolve).
    announced: Option<usize>,
}

/// What a row shows after the label: the label's own detail, then the item's,
/// on one line. A server may send a detail of several lines (TypeScript gives a
/// DOM global as `interface X` and `var X: {…}`); a row has room for one, so it
/// shows the first and ends in "…", and the pane below the list shows all of it
/// ([`detail_for_pane`]).
fn row_detail(label_detail: Option<&str>, detail: Option<&str>) -> Option<String> {
    let first = detail.and_then(|d| {
        let mut lines = d.lines().map(str::trim).filter(|l| !l.is_empty());
        let first = lines.next()?;
        Some(if lines.next().is_some() {
            format!("{first} …")
        } else {
            first.to_string()
        })
    });
    match (label_detail, first) {
        (Some(a), Some(b)) => Some(format!("{a}  {b}")),
        (Some(a), None) => Some(a.to_string()),
        (None, b) => b,
    }
}

/// An item's detail for the pane below the list when it has no documentation:
/// one that a row cuts short, by length or by its lines.
fn detail_for_pane(detail: &str) -> Option<SharedString> {
    (detail.len() > 40 || detail.trim().contains('\n')).then(|| detail.to_string().into())
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// Scores `query` against `target` as VS Code's suggest widget does: the
/// first character must match where the target or one of its words starts,
/// the others follow in order. Starting at the start, runs of consecutive
/// characters, word starts and exact case score higher. Returns the score
/// and the matched character indices.
pub(crate) fn fuzzy_match(query: &str, target: &str) -> Option<(i32, Vec<usize>)> {
    let query: Vec<char> = query.chars().collect();
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let target: Vec<char> = target.chars().collect();
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let word_start = |i: usize| {
        i == 0
            || !target[i - 1].is_alphanumeric()
            || (target[i - 1].is_lowercase() && target[i].is_uppercase())
    };
    let first = (0..target.len()).find(|&i| word_start(i) && same(target[i], query[0]))?;
    let mut positions = vec![first];
    for &ch in &query[1..] {
        let last = *positions.last().unwrap_or(&first);
        let next = if target.get(last + 1).is_some_and(|&t| same(t, ch)) {
            Some(last + 1)
        } else {
            (last + 1..target.len())
                .find(|&i| word_start(i) && same(target[i], ch))
                .or_else(|| (last + 1..target.len()).find(|&i| same(target[i], ch)))
        };
        positions.push(next?);
    }
    let mut score = if first == 0 { 100 } else { 50 };
    for (k, &at) in positions.iter().enumerate() {
        if k > 0 && at == positions[k - 1] + 1 {
            score += 10;
        } else if word_start(at) {
            score += 8;
        } else {
            score += 1;
        }
        if target[at] == query[k] {
            score += 1;
        }
    }
    let span = positions.last().unwrap_or(&first) - first;
    score -= saturate::<i32>(span / 4);
    if target.iter().take(query.len()).eq(query.iter()) {
        score += 20;
    }
    Some((score, positions))
}

impl CompletionMenu {
    fn refilter(&mut self, query: &str) {
        let previous = self.matches.get(self.selected).map(|m| m.index);
        let mut matches: Vec<Match> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let (score, _) = fuzzy_match(query, &item.filter_text)?;
                // Highlight in the label (often the filter text itself).
                let positions = fuzzy_match(query, &item.label)
                    .map(|(_, p)| p)
                    .unwrap_or_default();
                Some(Match {
                    index,
                    score,
                    positions,
                })
            })
            .collect();
        let items = &self.items;
        matches.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| items[a.index].sort_text.cmp(&items[b.index].sort_text))
                .then_with(|| items[a.index].label.cmp(&items[b.index].label))
        });
        self.matches = matches;
        self.selected = if query.is_empty() {
            self.matches
                .iter()
                .position(|m| self.items[m.index].preselect)
                .unwrap_or(0)
        } else {
            // The best match, unless the one selected before still matches
            // as well (typing on should not make the selection jump).
            previous
                .and_then(|index| self.matches.iter().position(|m| m.index == index))
                .filter(|&ix| self.matches[ix].score >= self.matches[0].score)
                .unwrap_or(0)
        };
        self.top = 0;
        self.reveal();
    }

    fn reveal(&mut self) {
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + VISIBLE_ROWS {
            self.top = self.selected + 1 - VISIBLE_ROWS;
        }
    }

    fn map_through(&mut self, change: &ChangeSet) {
        let map = |range: &Range<usize>| {
            let start = change.map_offset(range.start, Bias::Left);
            let end = change.map_offset(range.end, Bias::Right).max(start);
            start..end
        };
        for item in &mut self.items {
            item.replace = map(&item.replace);
            for (range, _) in &mut item.additional_edits {
                *range = map(range);
            }
        }
        self.word_start = change.map_offset(self.word_start, Bias::Left);
    }
}

/// Moves the ranges of `items` from `before` (where the caret was at
/// `offset`) to `now` (caret at `caret`), when `now` is `before` with only
/// text typed at the caret (the person kept typing while the server
/// answered). `None` when something else changed.
fn follow_typing(
    items: &mut [CompletionItem],
    before: &Rope,
    offset: usize,
    now: &Rope,
    caret: usize,
) -> Option<()> {
    let offset = offset.min(before.len());
    let typed = now.len().checked_sub(before.len())?;
    if caret != offset + typed {
        return None;
    }
    let row = before.row_of(offset);
    if now.row_of(caret) != row {
        return None;
    }
    // The line around the caret is the same; what is between is typed.
    let line_start = before.line_start(row);
    if now.line_start(row) != line_start
        || now.text_in(line_start..offset) != before.text_in(line_start..offset)
        || now.text_in(caret..now.line_end(row)) != before.text_in(offset..before.line_end(row))
    {
        return None;
    }
    if typed > 0 && !now.text_in(offset..caret).chars().all(is_word_char) {
        return None;
    }
    let shift = |at: usize, right: bool| {
        if at > offset || (right && at == offset) {
            at + typed
        } else {
            at
        }
    };
    for item in items {
        item.replace = shift(item.replace.start, false)..shift(item.replace.end, true);
        for (range, _) in &mut item.additional_edits {
            *range = shift(range.start, false)..shift(range.end, true);
        }
    }
    Some(())
}

impl Editor {
    /// Shows `completions` under the caret. They are dropped when the text
    /// moved on in another way than typing more of the word at the caret
    /// (the host has asked again by then), or when nothing matches what is
    /// typed. Returns whether the list is open.
    pub fn show_completions(&mut self, completions: Completions, cx: &mut Context<Self>) -> bool {
        let Completions {
            mut items,
            incomplete,
            text,
            offset,
        } = completions;
        if self.selections.len() != 1 || !self.selections.primary().is_empty() {
            return false;
        }
        let caret = self.selections.primary().head;
        let now = self.document.read(cx).text().clone();
        if follow_typing(&mut items, &text, offset, &now, caret).is_none() {
            return false;
        }
        let row = now.row_of(caret);
        let word_start = {
            let line_start = now.line_start(row);
            let before = now.text_in(line_start..caret);
            let mut start = caret;
            for ch in before.chars().rev() {
                if !is_word_char(ch) {
                    break;
                }
                start -= ch.len_utf8();
            }
            // A server's range may start elsewhere (after `.`): its start,
            // if it is on the line and not after the caret.
            items
                .iter()
                .map(|item| item.replace.start)
                .filter(|&s| s >= line_start && s <= caret)
                .min()
                .map_or(start, |s| s.max(start).min(caret))
        };
        if items.is_empty() {
            self.completion = None;
            cx.notify();
            return false;
        }
        let mut menu = CompletionMenu {
            items,
            word_start,
            incomplete,
            matches: Vec::new(),
            selected: 0,
            top: 0,
            announced: None,
        };
        menu.refilter(&now.text_in(word_start..caret));
        if menu.matches.is_empty() {
            self.completion = None;
            cx.notify();
            return false;
        }
        self.completion = Some(menu);
        self.hide_hover(cx);
        self.announce_completion(cx);
        cx.notify();
        true
    }

    /// Closes the completion list.
    pub fn hide_completions(&mut self, cx: &mut Context<Self>) {
        if self.completion.take().is_some() {
            cx.notify();
        }
    }

    /// Whether the completion list is open.
    pub fn is_completion_open(&self) -> bool {
        self.completion.is_some()
    }

    /// Whether the open list wants a new request as typing goes on.
    pub fn completion_incomplete(&self) -> bool {
        self.completion.as_ref().is_some_and(|menu| menu.incomplete)
    }

    /// The labels of the list as shown (filtered and sorted), and the
    /// selected one's position (tests, screenshots).
    pub fn completion_labels(&self) -> Option<(Vec<SharedString>, usize)> {
        let menu = self.completion.as_ref()?;
        Some((
            menu.matches
                .iter()
                .map(|m| menu.items[m.index].label.clone())
                .collect(),
            menu.selected,
        ))
    }

    /// Fills in what resolving item `index` (of the list given to
    /// [`Self::show_completions`]) brought: its documentation and detail.
    pub fn resolve_completion(
        &mut self,
        index: usize,
        detail: Option<SharedString>,
        documentation: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self
            .completion
            .as_mut()
            .and_then(|menu| menu.items.get_mut(index))
        else {
            return;
        };
        if documentation.is_some() {
            item.documentation = documentation;
        }
        if detail.is_some() && item.detail.is_none() {
            item.detail = detail;
        }
        cx.notify();
    }

    /// Tells the host which item is selected (it resolves its documentation).
    fn announce_completion(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.completion.as_mut() else {
            return;
        };
        let index = menu.matches.get(menu.selected).map(|m| m.index);
        if index != menu.announced
            && let Some(index) = index
        {
            menu.announced = Some(index);
            cx.emit(EditorEvent::CompletionSelected { index });
        }
    }

    /// Follows an edit of the document: the list's ranges move with it; an
    /// edit made elsewhere closes it.
    pub(crate) fn completion_edited(
        &mut self,
        changes: &[ChangeSet],
        own: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.completion.as_mut() else {
            return;
        };
        if !own {
            self.completion = None;
            cx.notify();
            return;
        }
        for change in changes {
            menu.map_through(change);
        }
    }

    /// The caret moved or the word changed: filter again, or close when the
    /// caret left the word.
    pub(crate) fn completion_follow_caret(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.completion.as_mut() else {
            return;
        };
        let rope = self.document.read(cx).text();
        let caret = self.selections.primary().head;
        let single = self.selections.len() == 1 && self.selections.primary().is_empty();
        let same_row = rope.row_of(caret) == rope.row_of(menu.word_start.min(rope.len()));
        let query = (caret >= menu.word_start).then(|| rope.text_in(menu.word_start..caret));
        let Some(query) = query.filter(|q| single && same_row && q.chars().all(is_word_char))
        else {
            self.completion = None;
            cx.notify();
            return;
        };
        menu.refilter(&query);
        if menu.matches.is_empty() {
            self.completion = None;
        } else {
            self.announce_completion(cx);
        }
        cx.notify();
    }

    pub(crate) fn select_completion(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(menu) = self.completion.as_mut() else {
            return;
        };
        let len = menu.matches.len();
        if len == 0 {
            return;
        }
        // Single steps wrap around; pages stop at the ends.
        menu.selected = if delta.abs() == 1 {
            step_round(menu.selected, delta, len).unwrap_or(0)
        } else {
            menu.selected.saturating_add_signed(delta).min(len - 1)
        };
        menu.reveal();
        self.announce_completion(cx);
        cx.notify();
    }

    pub(crate) fn select_completion_page(&mut self, forward: bool, cx: &mut Context<Self>) {
        let page = saturate::<isize>(VISIBLE_ROWS) - 1;
        self.select_completion(if forward { page } else { -page }, cx);
    }

    /// Replaces the typed word with the selected item (and makes its other
    /// edits), as one undo step.
    pub(crate) fn accept_completion(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.completion.take() else {
            return;
        };
        cx.notify();
        let Some(m) = menu.matches.get(menu.selected) else {
            return;
        };
        if !self.can_edit(cx) {
            return;
        }
        let item = menu.items[m.index].clone();
        // An item accepted in a tag name renames its pair, as typing there does.
        self.arm_linked_editing(cx);
        let caret = self.selections.primary().head;
        let start = item.replace.start.min(caret);
        let end = item.replace.end.max(caret);
        // A snippet: the word goes, then the snippet is inserted with its
        // tabstops where it was.
        let snippet = item.snippet.as_ref().map(|body| body.to_string());
        let variables = snippet.as_ref().map(|_| self.snippet_variables(cx));
        let main = (
            start..end,
            if snippet.is_some() {
                String::new()
            } else {
                item.insert.to_string()
            },
        );
        let mut edits = vec![main.clone()];
        edits.extend(
            item.additional_edits
                .iter()
                .filter(|(range, _)| range.end <= start || range.start >= end)
                .map(|(range, text)| (range.clone(), text.to_string())),
        );
        let changes = ChangeSet::from_edits(edits.iter().cloned())
            .or_else(|_| ChangeSet::from_edits([main.clone()]));
        let Ok(changes) = changes else {
            return;
        };
        let snippet_at = changes.map_offset(start, glint_text::Bias::Right);
        // Made as this view's edit (one undo step), so its own caret is set
        // here and not moved again when the edit is announced.
        let id = cx.entity_id();
        let mut selections = self.selections.clone();
        let landed = self.document.update(cx, |doc, cx| {
            doc.run(
                Some(id),
                &mut selections,
                |text, out| {
                    // A plain item in a linked tag name renames both names, as typing
                    // does; a snippet (tabstops, maybe attributes) goes to its own tag.
                    let applied = if snippet.is_some() {
                        text.apply_changes(changes, glint_text::EditKind::Other)
                    } else {
                        text.apply_typed_changes(changes, glint_text::EditKind::Other)
                    };
                    match applied {
                        Ok(applied) => {
                            // Where the inserted text landed once every edit (and its
                            // linked copy) was made.
                            let landed = applied
                                .changes
                                .edits()
                                .iter()
                                .zip(applied.changes.new_ranges())
                                .find(|(edit, _)| edit.range == main.0 && *edit.text == *main.1)
                                .map(|(_, range)| range.start);
                            out.push(applied);
                            if let (Some(body), Some(variables)) = (&snippet, &variables) {
                                text.set_selections(SelectionSet::cursor(snippet_at));
                                let variable = |name: &str| variables.get(name).cloned().flatten();
                                out.extend(text.insert_snippet(body, 0, &variable));
                            }
                            Some(landed)
                        }
                        Err(error) => {
                            log::warn!("completion edit rejected: {error}");
                            None
                        }
                    }
                },
                cx,
            )
        });
        let Some(landed) = landed else {
            return;
        };
        if snippet.is_some() {
            // The carets are on the snippet's first tabstop.
            self.change_selections(selections, Some(Autoscroll::Fit), cx);
            cx.emit(EditorEvent::CompletionAccepted { index: m.index });
            return;
        }
        let caret = match landed {
            Some(at) => {
                at + item
                    .cursor
                    .unwrap_or(item.insert.len())
                    .min(item.insert.len())
            }
            None => selections.primary().head,
        };
        self.change_selections(SelectionSet::cursor(caret), Some(Autoscroll::Fit), cx);
        cx.emit(EditorEvent::CompletionAccepted { index: m.index });
    }

    /// The list, under the caret's line (above it when there is no room).
    pub(crate) fn render_completion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.completion.as_ref()?;
        let origin = self.position_for_offset(menu.word_start, cx)?;
        let t = glint_theme::theme(cx).clone();
        let line_height = self.row_height();
        let row_height = t.metrics.row_height;
        let shown = menu.matches.len().min(VISIBLE_ROWS);
        let selected_item = menu
            .matches
            .get(menu.selected)
            .map(|m| &menu.items[m.index]);
        let docs = selected_item.and_then(|item| {
            item.documentation.clone().or_else(|| {
                // A detail that the row cut short reads in full here.
                item.detail.as_deref().and_then(detail_for_pane)
            })
        });
        // A signature is code, documentation is prose.
        let docs_family = match selected_item {
            Some(item) if item.documentation.is_none() => t.font.code_family.clone(),
            _ => t.font.ui_family.clone(),
        };
        let rows: Vec<AnyElement> = menu
            .matches
            .iter()
            .enumerate()
            .skip(menu.top)
            .take(VISIBLE_ROWS)
            .map(|(ix, m)| {
                let item = &menu.items[m.index];
                let selected = ix == menu.selected;
                let badge = match item.kind {
                    Some(kind) => KindBadge::new(kind).into_any_element(),
                    None => KindBadge::custom("·", t.text.muted).into_any_element(),
                };
                let label_color = if item.deprecated {
                    t.text.faint
                } else if selected {
                    t.text.primary
                } else {
                    t.text.secondary
                };
                let detail = row_detail(item.label_detail.as_deref(), item.detail.as_deref());
                div()
                    .id(("glint-completion-row", ix))
                    .h(row_height)
                    .flex_none()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .rounded(t.radius.sm)
                    // Names and signatures: code, under the code they complete.
                    .font_family(t.font.code_family.clone())
                    .when(selected, |row| row.bg(t.surface.elevated_hover))
                    .child(badge)
                    .child(
                        div().flex_none().max_w(px(WIDTH * 0.6)).child(
                            HighlightedLabel::from_char_indices(item.label.clone(), &m.positions)
                                .color(label_color),
                        ),
                    )
                    .when_some(detail, |row, detail| {
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(t.text.muted)
                                .child(detail),
                        )
                    })
                    .on_mouse_down(
                        gpui_kit::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(menu) = this.completion.as_mut() {
                                menu.selected = ix;
                            }
                            this.accept_completion(cx);
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let list_height = row_height * shown as f32 + px(10.);
        let docs_height = if docs.is_some() { px(140.) } else { px(0.) };
        let below = origin.y + line_height;
        let room_below = window.viewport_size().height - below;
        let above = room_below < list_height + docs_height && origin.y > room_below;
        let position = gpui_kit::point(
            origin.x - px(LABEL_INSET),
            if above { origin.y } else { below },
        );
        let generation = self.completion_generation();
        let frame = div()
            .id("glint-completion")
            .occlude()
            .w(px(WIDTH))
            .p(px(5.))
            .flex()
            .flex_col()
            .when(above, |frame| frame.flex_col_reverse())
            .bg(t.surface.elevated)
            .border_1()
            .border_color(t.border.subtle)
            .rounded(t.radius.lg)
            .shadow(t.shadow.popover.clone())
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.secondary)
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let dy = f32::from(event.delta.pixel_delta(px(20.)).y);
                if let Some(menu) = this.completion.as_mut() {
                    let max = menu.matches.len().saturating_sub(VISIBLE_ROWS);
                    if dy < 0. {
                        menu.top = (menu.top + 1).min(max);
                    } else if dy > 0. {
                        menu.top = menu.top.saturating_sub(1);
                    }
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(div().flex().flex_col().children(rows))
            .when_some(docs, |frame, docs| {
                frame.child(
                    div()
                        .id("glint-completion-docs")
                        .debug_selector(|| "glint-completion-docs".into())
                        .max_h(docs_height)
                        .font_family(docs_family)
                        .overflow_y_scroll()
                        .mt(px(5.))
                        .mx(px(-5.))
                        .px(px(12.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .border_t_1()
                        .border_color(t.border.subtle)
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(
                            glint_ui::markdown::view(
                                ("glint-completion-markdown", generation),
                                docs,
                                Opens::Web,
                            )
                            .code_block_highlighter(super::hover::code_highlighter(
                                t.syntax.clone(),
                            ))
                            .selectable(false),
                        ),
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

    /// A number that changes with the selected item (the documentation view
    /// is keyed by it).
    fn completion_generation(&self) -> usize {
        self.completion
            .as_ref()
            .and_then(|menu| menu.matches.get(menu.selected))
            .map_or(0, |m| m.index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_matching_starts_at_a_word_and_prefers_prefixes() {
        let (prefix, p) = fuzzy_match("pu", "push").expect("match");
        assert_eq!(p, vec![0, 1]);
        let (inner, p) = fuzzy_match("pu", "try_push").expect("match");
        assert_eq!(p, vec![4, 5]);
        assert!(prefix > inner);
        let (_, p) = fuzzy_match("ec", "ease_out_cubic").expect("match");
        assert_eq!(p, vec![0, 9]);
        assert_eq!(fuzzy_match("gc", "getCount").expect("match").1, vec![0, 3]);
        assert!(fuzzy_match("us", "push").is_none(), "must start a word");
        assert!(fuzzy_match("px", "push").is_none());
        assert_eq!(fuzzy_match("", "anything"), Some((0, Vec::new())));
        let (exact, _) = fuzzy_match("Ea", "EaseCurve").expect("match");
        let (folded, _) = fuzzy_match("ea", "EaseCurve").expect("match");
        assert!(exact > folded);
    }

    /// TypeScript sends a DOM global's detail on two lines ("interface
    /// AnimationEvent" and "var AnimationEvent: {…}"); drawn whole, it ran over
    /// the rows below. A row shows one line, and the pane below shows the rest.
    #[test]
    fn a_row_shows_one_line_of_a_detail() {
        let two =
            "interface AnimationEvent\nvar AnimationEvent: {\n    prototype: AnimationEvent;\n}";
        assert_eq!(
            row_detail(None, Some(two)).as_deref(),
            Some("interface AnimationEvent …")
        );
        assert_eq!(
            row_detail(Some("(alias)"), Some(two)).as_deref(),
            Some("(alias)  interface AnimationEvent …")
        );
        assert_eq!(
            row_detail(None, Some("fn len(&self) -> usize")).as_deref(),
            Some("fn len(&self) -> usize")
        );
        assert_eq!(row_detail(Some("pkg"), None).as_deref(), Some("pkg"));
        assert_eq!(row_detail(None, Some("\n")), None);
        assert_eq!(row_detail(None, None), None);
        assert!(detail_for_pane(two).is_some(), "the pane shows all of it");
        assert!(detail_for_pane("fn len(&self) -> usize").is_none());
    }

    fn item(label: &str, sort: &str) -> CompletionItem {
        CompletionItem {
            label: label.to_string().into(),
            filter_text: label.to_string().into(),
            sort_text: sort.to_string().into(),
            insert: label.to_string().into(),
            ..Default::default()
        }
    }

    #[test]
    fn the_list_filters_and_keeps_the_servers_order_among_equals() {
        let mut menu = CompletionMenu {
            items: vec![
                item("pop", "2"),
                item("push", "1"),
                item("len", "3"),
                item("put", "0"),
            ],
            word_start: 0,
            incomplete: false,
            matches: Vec::new(),
            selected: 0,
            top: 0,
            announced: None,
        };
        menu.refilter("");
        let labels = |menu: &CompletionMenu| -> Vec<String> {
            menu.matches
                .iter()
                .map(|m| menu.items[m.index].label.to_string())
                .collect()
        };
        assert_eq!(labels(&menu), ["put", "push", "pop", "len"]);
        menu.refilter("pu");
        assert_eq!(labels(&menu), ["put", "push"]);
        menu.refilter("pus");
        assert_eq!(labels(&menu), ["push"]);
        menu.items[2].preselect = true;
        menu.refilter("");
        assert_eq!(menu.selected, 3, "the preselected one");
    }

    #[test]
    fn typing_while_the_server_answered_is_followed() {
        let before = Rope::from_str("v.pu\nx");
        let mut items = vec![CompletionItem {
            replace: 2..4,
            additional_edits: vec![(0..0, "use a;\n".into())],
            ..item("push", "0")
        }];
        let now = Rope::from_str("v.push\nx");
        follow_typing(&mut items, &before, 4, &now, 6).expect("followed");
        assert_eq!(items[0].replace, 2..6);
        assert_eq!(items[0].additional_edits[0].0, 0..0);
        // A character that is not part of a word, or an edit elsewhere.
        let other = Rope::from_str("v.pu(\nx");
        assert!(follow_typing(&mut items.clone(), &before, 4, &other, 5).is_none());
        let elsewhere = Rope::from_str("v.pu\nxy");
        assert!(follow_typing(&mut items.clone(), &before, 4, &elsewhere, 4).is_none());
    }
}

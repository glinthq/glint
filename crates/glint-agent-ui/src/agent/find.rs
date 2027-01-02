//! A chat's find bar. ⌘F (Ctrl+F) in a chat opens a bar at the top right of its conversation, as
//! the editor's find bar opens over a file, and finds what the person and the agent said: the
//! person's messages and the agent's replies as they are shown, not the agent's steps (its
//! thinking, its tool calls and their output). Every match is painted in `editor.find_match`, the
//! current one in `editor.find_match_active`, and the current one is scrolled into view with a line
//! of air. Enter and ⌘G (F3) go to the next match, ⇧Enter and ⇧⌘G (⇧F3) to the previous one, round
//! from the last to the first. Escape and × close the bar and take the paint away; the query is
//! kept for the chat's life.
//!
//! Each window the chat is drawn in has a bar of its own (one chat, two views), with its own query
//! and current match, as it has its own scroll. So the text views the matches are painted on are
//! that window's own: the person's messages' already were (see [`super::message`]), and the
//! replies' are too ([`super::Surface::replies`]).
//!
//! What is matched:
//! - a person's message, by its text: a message is shown as sent, and its text is there
//!   before the message has a text view, which it gets only when it is drawn;
//! - a reply, by the text its view shows ([`TextViewState::rendered_text`]): a reply's
//!   Markdown marks are not part of it, its code is, and what is found is what is painted.
//!   Every reply gets its view when the bar searches. A reply its view reads in the
//!   background is matched once it is read: the view is watched, and searched again when
//!   its text changes, as it streams.
//!
//! The query is found as typed in any case, a space matching any run of spaces and line
//! breaks ([`Query`]). At most [`MATCH_LIMIT`] matches are counted: past that, the count
//! says "1000+", and the rest are neither counted nor painted.
//!
//! Matches are painted as each text view is drawn: one out of sight is painted when it
//! comes into sight. The current match waits to be scrolled to until its entry is drawn;
//! a row out of sight is scrolled to first, and a folded message whose match is in its
//! folded part opens (Show more) first.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glint_agent::search::Query;
use glint_agent::{EntryId, EntryKind};
use glint_kit::input::Input;
use glint_ui::IconName;
use gpui_kit::base::TextSelection;
use gpui_kit::base::input::{self as kit_input, InputEvent, InputState};
use gpui_kit::base::text::TextViewState;
use gpui_kit::base::text::{RangeHighlight, RenderedText};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, EntityId,
    Focusable as _, Hsla, InteractiveElement as _, IntoElement as _, KeyContext, ListOffset,
    ParentElement as _, Pixels, Styled as _, Subscription, WeakEntity, Window, div, point, px,
};

use super::{AgentView, KEY_CONTEXT, Row, message};

/// The most matches counted: past it, the count says "1000+".
pub(super) const MATCH_LIMIT: usize = 1000;

/// The key context of the find bar, beside the chat's own: Escape there is Close Find in
/// Chat (`agentFindFocus` in `keymap.json`).
pub const FIND_KEY_CONTEXT: &str = "agentFindFocus";

/// The most characters of a selection's first line that become the query.
const SEED_LIMIT: usize = 100;

/// How far down from the conversation's top the bar's card reaches (8 px from the top, a
/// 28 px field with 4 px around it and a border): a line scrolled up to clears it. While
/// the bar is open the conversation has this much room above its first row, so its first
/// message can be scrolled below the card too, as VS Code's editor makes room above its
/// first line for its find widget.
pub(super) const BAR_CLEARANCE: f32 = 8. + 4. + 28. + 4. + 2.;

/// How far up from the conversation's bottom the jump-to-latest button reaches while it
/// shows: gpui-component's message scroller centres a 2 rem button 1 rem above the bottom
/// (16 px to the rem). A line scrolled down to stops above it.
const JUMP_BUTTON_CLEARANCE: f32 = 16. + 32.;

/// The bar's width, at most: the conversation's less 16 px when that is less.
const BAR_WIDTH: f32 = 360.;

/// How long a text view asks the list for the line of a range it was told to scroll to,
/// at most (gpui-base 0.10 gives up after a second).
const REVEAL_WINDOW: Duration = Duration::from_secs(1);

/// Where the current match is picked when the query changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Start {
    /// The first match at or below the top of what is in sight, as the editor starts from
    /// its caret; with none below, the first.
    InSight,
    /// The first match of the conversation: a chat opened at a place a list showed.
    First,
}

/// A place the conversation says the query.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Match {
    /// The message or reply it is in.
    entry: EntryId,
    /// Which of its entry's matches it is (0: the first).
    nth: usize,
    /// Where it is in the text it was found in: a message's text, or a reply's text as
    /// shown.
    range: Range<usize>,
}

/// What an entry was found to say.
struct Searched {
    /// The reply's text as its view showed it when it was searched (`None` for a person's
    /// message, whose text does not change).
    shown: Option<RenderedText>,
    /// The places it says the query, at most as many as were left to count.
    ranges: Vec<Range<usize>>,
    /// Every place was found: the count did not run out first.
    complete: bool,
    /// The length of the text searched: where a place is in it, as a share of it, is
    /// about where it is drawn.
    len: usize,
}

/// What a text view was last painted with, so it is painted again only when that changed.
struct Painted {
    view: WeakEntity<TextViewState>,
    shown: RenderedText,
    generation: u64,
    current: Option<usize>,
    count: usize,
    colors: (Hsla, Hsla),
    /// The places painted, in the view's text.
    ranges: Vec<Range<usize>>,
}

/// A chat's find bar in one window.
#[derive(Default)]
pub(super) struct FindBar {
    /// The field, made the first time the bar opens, in its window.
    input: Option<Entity<InputState>>,
    _input_events: Option<Subscription>,
    /// The bar is shown.
    open: bool,
    /// The query as typed, kept for the chat's life.
    query: String,
    /// What is searched for (`None`: the query is empty, or blanks).
    searcher: Option<Query>,
    /// Counts the queries searched: a view painted for an older one is painted again.
    generation: u64,
    /// What each entry was found to say.
    searched: HashMap<EntryId, Searched>,
    /// Every match, in the conversation's order: at most [`MATCH_LIMIT`].
    matches: Vec<Match>,
    /// Where each entry's matches start in [`Self::matches`], and how many it has there.
    entries: HashMap<EntryId, (usize, usize)>,
    /// More than [`MATCH_LIMIT`] were found.
    more: bool,
    /// The current match: its entry, and which of the entry's matches it is.
    current: Option<(EntryId, usize)>,
    /// The current match waits to be scrolled into view, as soon as its entry is drawn.
    reveal: Option<(EntryId, usize)>,
    /// A chat opened at a place a list showed: its first match is the current one until
    /// the person steps, types or closes the bar, also a match found later before the one
    /// current (a long reply's text is read as it is drawn; a thread read back comes after
    /// the bar opened).
    at_first: bool,
    /// The entry whose match was last scrolled to, and when: the line its text view asks
    /// the list to scroll to gets air above and below, for as long as the text view asks
    /// ([`REVEAL_WINDOW`]).
    revealing: Rc<Cell<Option<(EntryId, Instant)>>>,
    /// What each text view was painted with, by its entity.
    painted: HashMap<EntityId, Painted>,
    /// The rows of the conversation drawn in the window's last frame, with their bounds.
    pub(super) rows_drawn: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    /// Where the conversation was drawn last.
    pub(super) viewport: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where the line of the match last scrolled to was drawn, as its text view last asked
    /// the list for it.
    shown_line: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl FindBar {
    /// The bar shows a match: the conversation holds its place.
    fn holds_place(&self) -> bool {
        self.open && self.current.is_some()
    }

    /// The index of the current match in [`Self::matches`].
    fn current_index(&self) -> Option<usize> {
        let (entry, nth) = self.current?;
        let (start, count) = *self.entries.get(&entry)?;
        (nth < count).then_some(start + nth)
    }

    /// Makes the match at `index` the current one.
    fn set_current(&mut self, index: usize) {
        self.current = self.matches.get(index).map(|m| (m.entry, m.nth));
    }

    /// The conversation is another one: nothing found in the last one stays.
    fn forget_conversation(&mut self) {
        self.searched.clear();
        self.matches.clear();
        self.entries.clear();
        self.more = false;
        self.current = None;
        self.reveal = None;
        self.revealing.set(None);
        self.painted.clear();
    }
}

/// What a selection in the conversation makes the query: its first line, at most
/// [`SEED_LIMIT`] characters; `None` when its first line is blank.
fn seed(selected: &str) -> Option<String> {
    let line = selected.split('\n').next()?.trim_end_matches('\r');
    if line.trim().is_empty() {
        return None;
    }
    Some(line.chars().take(SEED_LIMIT).collect())
}

impl AgentView {
    // ----- opening, stepping, closing -----

    /// ⌘F (`glint.agent.find`): opens the bar of the chat in `window` with the keyboard in
    /// its field, its text selected. Text selected in the conversation becomes the query,
    /// its first line, as the editor does; otherwise the bar holds the query it had.
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A terminal chat has no conversation to search.
        if !self.offers(super::terminal_chat::Feature::Search) {
            return;
        }
        let selected = seed(&TextSelection::selected_text(window, cx));
        let at = self.surface_of(window, cx);
        let query = selected.unwrap_or_else(|| self.surfaces[at].find.query.clone());
        self.show_find(at, query, Start::InSight, window, cx);
    }

    /// Opens the chat's bar in `window` holding `query`, the conversation's first match current and
    /// in view, "1 of N": a chat found by its text opens at the place its row showed. A
    /// conversation still being read back gets its first match once it is read.
    pub fn open_find_at_first(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.offers(super::terminal_chat::Feature::Search) {
            return;
        }
        let at = self.surface_of(window, cx);
        self.surfaces[at].find.at_first = true;
        self.show_find(at, query.to_string(), Start::First, window, cx);
    }

    /// Shows the bar of the surface `at` holding `query`, its text selected and the
    /// keyboard in it; a query it did not hold, or a bar that was closed, is searched
    /// anew, the current match picked from `start`.
    fn show_find(
        &mut self,
        at: usize,
        query: String,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.find_input(at, window, cx);
        input.update(cx, |input, cx| {
            // Setting the text tells no one it changed: the search below is the one.
            input.set_value(query.clone(), window, cx);
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        let find = &mut self.surfaces[at].find;
        let was_open = std::mem::replace(&mut find.open, true);
        if !was_open {
            self.make_find_room(at, px(BAR_CLEARANCE), cx);
        }
        let find = &mut self.surfaces[at].find;
        if !was_open || find.query != query || start == Start::First {
            self.set_find_query(at, query, start, cx);
        }
        cx.notify();
    }

    /// The bar of the surface `at` opened (`room` its reach) or closed (`room` less than
    /// none): the conversation's first row is measured again with the room above it, or
    /// without. What is in sight stays put, unless the conversation is at its very top:
    /// there the bar takes its room above the first message, as a find bar laid above a
    /// page does, and gives it back when it closes.
    fn make_find_room(&mut self, at: usize, room: Pixels, cx: &mut Context<Self>) {
        let scroller = self.surfaces[at].scroller.clone();
        scroller.update(cx, |scroller, cx| {
            if scroller.item_count() == 0 {
                return;
            }
            scroller.remeasure_items(0..1, cx);
            let top = scroller.logical_scroll_top();
            if scroller.is_following_tail() || top.item_ix != 0 || top.offset_in_item <= px(0.) {
                return;
            }
            let offset_in_item = (top.offset_in_item + room).max(px(0.));
            scroller.scroll_to_offset(
                ListOffset {
                    item_ix: 0,
                    offset_in_item,
                },
                cx,
            );
        });
    }

    /// The bar's field in the surface `at`, made the first time it is needed: typing in it
    /// searches, Enter and ⇧Enter step.
    fn find_input(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.surfaces[at].find.input {
            return input.clone();
        }
        let locale = glint_ui::locale(cx);
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(glint_l10n::tr!(locale, "Find in chat"))
        });
        // The field is this window's; the chat is drawn in others too, and GPUI hands a
        // subscriber the window it was drawn in last (see `Relay`): the field's own window
        // is the one it was made in.
        let own = window.window_handle();
        let events = cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &InputEvent, _, cx| {
                let Some(at) = this
                    .surfaces
                    .iter()
                    .position(|surface| surface.window == own)
                else {
                    return;
                };
                match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        if text != this.surfaces[at].find.query {
                            this.set_find_query(at, text, Start::InSight, cx);
                        }
                    }
                    // ⌘Enter is no step.
                    InputEvent::PressEnter {
                        secondary: false,
                        shift,
                    } if this.surfaces[at].find.open => this.step_find(at, !shift, cx),
                    _ => {}
                }
            },
        );
        let find = &mut self.surfaces[at].find;
        find.input = Some(input.clone());
        find._input_events = Some(events);
        input
    }

    /// Enter and ⌘G (`glint.agent.findNext`): the next match; ⇧Enter and ⇧⌘G
    /// (`glint.agent.findPrevious`): the previous one, round from the last to the first.
    /// With the bar closed, it opens with the query it had.
    pub(super) fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.surface_of(window, cx);
        if !self.surfaces[at].find.open {
            let query = self.surfaces[at].find.query.clone();
            self.show_find(at, query, Start::InSight, window, cx);
            return;
        }
        self.step_find(at, forward, cx);
    }

    /// The open bar of the surface `at` goes to its next match (`forward`) or its previous
    /// one, round from the last to the first.
    fn step_find(&mut self, at: usize, forward: bool, cx: &mut Context<Self>) {
        let find = &mut self.surfaces[at].find;
        find.at_first = false;
        let count = find.matches.len();
        if count == 0 {
            return;
        }
        let index = match find.current_index() {
            Some(index) if forward => (index + 1) % count,
            Some(index) => (index + count - 1) % count,
            None if forward => 0,
            None => count - 1,
        };
        find.set_current(index);
        self.reveal_current(at, cx);
        cx.notify();
    }

    /// Escape and × (`glint.agent.closeFind`): the bar and its paint go, and the keyboard
    /// goes to the chat's field. The query stays: ⌘F shows it again.
    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.surface_of(window, cx);
        let find = &mut self.surfaces[at].find;
        if !find.open {
            return;
        }
        find.open = false;
        find.reveal = None;
        find.at_first = false;
        find.revealing.set(None);
        for (_, painted) in find.painted.drain() {
            if let Some(view) = painted.view.upgrade() {
                view.update(cx, |view, cx| view.clear_range_highlights(cx));
            }
        }
        self.make_find_room(at, -px(BAR_CLEARANCE), cx);
        self.focus_prompt(window, cx);
        cx.notify();
    }

    // ----- searching -----

    /// The surface `at` searches for `text` from now on: every match found again, the
    /// current one picked from `start` and scrolled to.
    fn set_find_query(&mut self, at: usize, text: String, start: Start, cx: &mut Context<Self>) {
        let find = &mut self.surfaces[at].find;
        // Typed, or found again from what is in sight: no longer held to the first match.
        if start != Start::First {
            find.at_first = false;
        }
        find.searcher = Query::new(&text);
        find.query = text;
        find.generation += 1;
        find.searched.clear();
        find.current = None;
        find.reveal = None;
        find.revealing.set(None);
        self.find_rebuild(at, cx);
        self.pick_current(at, start, true, cx);
        cx.notify();
    }

    /// Picks the current match of the surface `at` from `start`, and scrolls to it when
    /// `reveal`. A conversation with no match yet has none.
    fn pick_current(&mut self, at: usize, start: Start, reveal: bool, cx: &mut Context<Self>) {
        let index = match start {
            _ if self.surfaces[at].find.matches.is_empty() => None,
            Start::First => Some(0),
            Start::InSight => Some(self.first_in_sight(at, cx).unwrap_or(0)),
        };
        let find = &mut self.surfaces[at].find;
        let Some(index) = index else {
            return;
        };
        find.set_current(index);
        if reveal {
            self.reveal_current(at, cx);
        }
    }

    /// Finds the matches of the surface `at` again, searching only the entries whose text
    /// changed since they were searched (a reply as it streams); the current match stays
    /// the one it was, while it is there.
    fn find_rebuild(&mut self, at: usize, cx: &mut Context<Self>) {
        let entries = self.session.thread().entries();
        let surface = &mut self.surfaces[at];
        let find = &mut surface.find;
        find.matches.clear();
        find.entries.clear();
        find.more = false;
        let Some(query) = find.searcher.clone() else {
            find.current = None;
            return;
        };
        for entry in entries {
            // One more than counted: whether there are more.
            let budget = MATCH_LIMIT + 1 - find.matches.len();
            let (shown, text): (Option<RenderedText>, Option<Cow<'_, str>>) = match &entry.kind {
                EntryKind::User { text, .. } if !text.trim().is_empty() => {
                    // A card of Glint's has no text of its own to stop at.
                    let Some(said) = glint_agent::children::letters::said(text) else {
                        continue;
                    };
                    (None, Some(said))
                }
                EntryKind::Text { text, .. } => {
                    let kept = (&mut surface.replies, &mut surface.unread);
                    let view = super::reply_view(kept, surface.window, entry.id, text, cx);
                    (Some(view.read(cx).rendered_text()), None)
                }
                _ => continue,
            };
            let fresh = find.searched.get(&entry.id).is_some_and(|searched| {
                searched.shown == shown && (searched.complete || searched.ranges.len() >= budget)
            });
            if !fresh {
                let searched = match (&shown, text) {
                    (Some(shown), _) => search(&query, shown.as_str(), budget, Some(shown.clone())),
                    (None, Some(text)) => search(&query, &text, budget, None),
                    (None, None) => continue,
                };
                find.searched.insert(entry.id, searched);
            }
            let Some(searched) = find.searched.get(&entry.id) else {
                continue;
            };
            let start = find.matches.len();
            for (nth, range) in searched.ranges.iter().take(budget).enumerate() {
                find.matches.push(Match {
                    entry: entry.id,
                    nth,
                    range: range.clone(),
                });
            }
            let count = find.matches.len() - start;
            if count > 0 {
                find.entries.insert(entry.id, (start, count));
            }
            if find.matches.len() > MATCH_LIMIT {
                find.matches.truncate(MATCH_LIMIT);
                if let Some((_, count)) = find.entries.get_mut(&entry.id) {
                    *count = MATCH_LIMIT - start;
                }
                find.more = true;
                break;
            }
        }
        if find.current_index().is_none() {
            find.current = None;
        }
    }

    /// The first match of the surface `at` at or below the top of what is in sight: in a
    /// row drawn last frame, where its text view put it, as a share of its text; in a row
    /// under the ones drawn, below. `None` when every match is above.
    fn first_in_sight(&self, at: usize, cx: &App) -> Option<usize> {
        let surface = &self.surfaces[at];
        let find = &surface.find;
        let drawn = find.rows_drawn.borrow();
        let (Some(top), Some(first), Some(last)) = (
            find.viewport.get().map(|viewport| viewport.top()),
            drawn.keys().min().copied(),
            drawn.keys().max().copied(),
        ) else {
            return Some(0);
        };
        let rows = self.entry_rows();
        find.matches.iter().position(|m| {
            let Some(&row) = rows.get(&m.entry) else {
                return false;
            };
            if row < first {
                return false;
            }
            if row > last {
                return true;
            }
            let bounds = self
                .find_view_of(at, m.entry)
                .map(|view| view.read(cx).bounds())
                .filter(|bounds| bounds.size.height > px(0.))
                .or_else(|| drawn.get(&row).copied());
            let Some(bounds) = bounds else {
                return true;
            };
            let len = find
                .searched
                .get(&m.entry)
                .map_or(1, |searched| searched.len.max(1));
            let share = m.range.start as f32 / len as f32;
            bounds.top() + bounds.size.height * share >= top - px(0.5)
        })
    }

    /// The row each message and reply of the conversation is drawn in.
    fn entry_rows(&self) -> HashMap<EntryId, usize> {
        let entries = self.session.thread().entries();
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(row, kind)| match kind {
                Row::Entry(at) => entries.get(*at).map(|entry| (entry.id, row)),
                Row::Steps(_) => None,
            })
            .collect()
    }

    /// The text view the surface `at` draws `entry` with: a reply's, or a message's.
    fn find_view_of(&self, at: usize, entry: EntryId) -> Option<Entity<TextViewState>> {
        let surface = &self.surfaces[at];
        surface
            .replies
            .get(&entry)
            .map(|reply| reply.view.clone())
            .or_else(|| message::view_of(&surface.messages, entry))
    }

    /// The surface `at` scrolls its current match into view: its row first when it was
    /// not drawn, then the match's line, once its entry is drawn (see [`Self::find_drawn`]).
    ///
    /// The line is scrolled to by the list, as the frame is laid out: its text view asks
    /// for it. A list at the conversation's end follows the end again at every layout that
    /// finds it there, in the middle of that frame, and so undoes a scroll up asked for in
    /// it (gpui 0.3's list). So a list at its end is first moved 2 px above it.
    fn reveal_current(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(current) = self.surfaces[at].find.current else {
            return;
        };
        let row = self.entry_rows().get(&current.0).copied();
        let surface = &mut self.surfaces[at];
        surface.find.reveal = Some(current);
        surface.find.revealing.set(None);
        let drawn = row.is_some_and(|row| surface.find.rows_drawn.borrow().contains_key(&row));
        surface.scroller.update(cx, |scroller, cx| match row {
            Some(row) if !drawn => {
                scroller.scroll_to_item(row, cx);
            }
            // Between frames, it follows the end when the last layout found it there.
            Some(_) if scroller.is_following_tail() => {
                let top = scroller.logical_scroll_top();
                scroller.scroll_to_offset(
                    ListOffset {
                        item_ix: top.item_ix,
                        offset_in_item: (top.offset_in_item - px(2.)).max(px(0.)),
                    },
                    cx,
                );
            }
            _ => {}
        });
        cx.notify();
    }

    /// Each bar whose current match waits to be shown scrolls to it again: the conversation
    /// was moved after the match was picked (a chat read back opens at its end).
    pub(super) fn find_reveal_again(&mut self, cx: &mut Context<Self>) {
        for at in 0..self.surfaces.len() {
            let find = &self.surfaces[at].find;
            if find.open && find.reveal.is_some() {
                self.reveal_current(at, cx);
            }
        }
    }

    /// While the bar of the window being drawn shows a match, its conversation holds its place: it
    /// does not follow a reply's end down as it streams, as it does not when the person has
    /// scrolled up. Called as the window is drawn, before its list is laid out: the list follows
    /// the end again at any layout that finds it there.
    pub(super) fn find_holds_place(&mut self, cx: &mut Context<Self>) {
        let at = self.drawing.min(self.surfaces.len().saturating_sub(1));
        let surface = &self.surfaces[at];
        if !surface.find.holds_place() {
            return;
        }
        surface.scroller.update(cx, |scroller, cx| {
            if scroller.is_following_tail() {
                // A redraw asked for while the window draws is dropped: no frame follows.
                scroller.scroll_to_offset(scroller.logical_scroll_top(), cx);
            }
        });
    }

    /// The conversation changed (see `sync`): each window's open bar searches what changed,
    /// and its current match stays.
    pub(super) fn find_synced(&mut self, cx: &mut Context<Self>) {
        for at in 0..self.surfaces.len() {
            let find = &self.surfaces[at].find;
            if find.open && find.searcher.is_some() {
                self.find_changed(at, cx);
            }
        }
    }

    /// What the surface `at` searches changed: found again, and a current match picked
    /// when there is none. A chat opened at a place keeps to its first match, scrolled to,
    /// also one found before the current one since.
    fn find_changed(&mut self, at: usize, cx: &mut Context<Self>) {
        self.find_rebuild(at, cx);
        let find = &self.surfaces[at].find;
        if !find.matches.is_empty() {
            if find.at_first {
                if find.current_index() != Some(0) {
                    self.pick_current(at, Start::First, true, cx);
                }
            } else if find.current.is_none() {
                self.pick_current(at, Start::InSight, false, cx);
            }
        }
        cx.notify();
    }

    /// A reply's text view in `window` changed: once its text is another (read, or grown
    /// as it streams), that window's bar searches it again.
    pub(super) fn reply_view_changed(
        &mut self,
        window: AnyWindowHandle,
        entry: EntryId,
        view: &Entity<TextViewState>,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.surfaces.iter().position(|s| s.window == window) else {
            return;
        };
        let find = &self.surfaces[at].find;
        if !find.open || find.searcher.is_none() {
            return;
        }
        let shown = view.read(cx).rendered_text();
        let changed = find
            .searched
            .get(&entry)
            .is_none_or(|searched| searched.shown.as_ref() != Some(&shown));
        if changed {
            self.find_changed(at, cx);
        }
    }

    /// The conversation is another one (another chat in its place): each bar finds in it
    /// anew, the query kept.
    pub(super) fn find_conversation_replaced(&mut self, cx: &mut Context<Self>) {
        for at in 0..self.surfaces.len() {
            self.surfaces[at].find.forget_conversation();
            if self.surfaces[at].find.open {
                self.find_changed(at, cx);
            }
        }
    }

    // ----- painting -----

    /// Paints the matches of `entry` on its text view `view`, in the window being drawn,
    /// and asks the view to scroll to the current match when it waits for that. `cut`:
    /// where a folded message's text in sight ends; a current match past it opens the
    /// message first. Returns what the entry draws after its text view: what gives the
    /// line scrolled to its air.
    pub(super) fn find_drawn(
        &mut self,
        entry: EntryId,
        view: &Entity<TextViewState>,
        cut: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Option<impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static> {
        let t = glint_theme::theme(cx).clone();
        let at = self.drawing.min(self.surfaces.len().saturating_sub(1));
        let colors = (t.editor.find_match, t.editor.find_match_active);
        let find = &mut self.surfaces[at].find;
        let wanted = match (&find.searcher, find.open) {
            (Some(query), true) => find
                .entries
                .get(&entry)
                .map(|&(_, count)| (query.clone(), count)),
            _ => None,
        };
        let key = view.entity_id();
        let Some((query, count)) = wanted else {
            if let Some(painted) = find.painted.remove(&key) {
                view.update(cx, |view, cx| view.clear_range_highlights(cx));
                drop(painted);
            }
            return None;
        };
        let current = find
            .current
            .filter(|(e, _)| *e == entry)
            .map(|(_, nth)| nth);
        let shown = view.read(cx).rendered_text();
        let same = find.painted.get(&key).is_some_and(|painted| {
            painted.shown == shown
                && painted.generation == find.generation
                && painted.current == current
                && painted.count == count
                && painted.colors == colors
        });
        if !same {
            let ranges = query.find(shown.as_str(), count);
            let highlights: Vec<RangeHighlight> = ranges
                .iter()
                .enumerate()
                .map(|(nth, range)| {
                    let color = if Some(nth) == current {
                        colors.1
                    } else {
                        colors.0
                    };
                    RangeHighlight::new(range.clone(), color)
                })
                .collect();
            let set = view.update(cx, |view, cx| view.set_range_highlights(highlights, cx));
            if let Err(error) = set {
                log::warn!("agent: find: painting a match: {error}");
            }
            find.painted.insert(
                key,
                Painted {
                    view: view.downgrade(),
                    shown,
                    generation: find.generation,
                    current,
                    count,
                    colors,
                    ranges,
                },
            );
        }
        // The current match waits for its entry to be drawn.
        if let Some((target, nth)) = find.reveal
            && target == entry
        {
            let past_the_fold = cut.is_some_and(|cut| {
                find.entries
                    .get(&entry)
                    .and_then(|&(start, _)| find.matches.get(start + nth))
                    .is_some_and(|m| m.range.end > cut)
            });
            if past_the_fold {
                // Its line is not drawn until the message is open: Show more, then the
                // reveal (once this frame is done: the list is being laid out).
                let chat = cx.weak_entity();
                cx.defer(move |cx| {
                    chat.update(cx, |chat, cx| chat.set_message_open(entry, true, cx))
                        .ok();
                });
                return None;
            }
            find.reveal = None;
            if let Some(range) = find
                .painted
                .get(&key)
                .and_then(|painted| painted.ranges.get(nth))
                .cloned()
            {
                find.revealing.set(Some((entry, Instant::now())));
                find.shown_line.set(None);
                view.update(cx, |view, cx| {
                    if let Err(error) = view.reveal_range(range, cx) {
                        log::warn!("agent: find: scrolling to a match: {error}");
                    }
                });
            }
        }
        let asks = move |revealing: Option<(EntryId, Instant)>| {
            revealing.is_some_and(|(e, at)| e == entry && at.elapsed() < REVEAL_WINDOW)
        };
        if !asks(find.revealing.get()) {
            return None;
        }
        let revealing = find.revealing.clone();
        let shown_line = find.shown_line.clone();
        let line = super::message::line_height(&t);
        let (above, below) = (px(BAR_CLEARANCE) + line, px(JUMP_BUTTON_CLEARANCE) + line);
        // The text view asks the list for its line as it is laid out, until the line is in
        // sight: with air above and below, clear of the bar and of the jump button.
        Some(move |_: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            if asks(revealing.get())
                && let Some(line) = window.take_autoscroll()
            {
                shown_line.set(Some(line));
                window.request_autoscroll(Bounds::from_corners(
                    point(line.left(), line.top() - above),
                    point(line.right(), line.bottom() + below),
                ));
            }
        })
    }

    // ----- drawing the bar -----

    /// The find bar of the window being drawn, while it is open: a card at the top right of
    /// the conversation, over it.
    pub(super) fn render_find_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.drawing.min(self.surfaces.len().saturating_sub(1));
        let find = &self.surfaces[at].find;
        if !find.open {
            return None;
        }
        let input = find.input.clone()?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let count = count_text(find, locale);
        let none = find.searcher.is_some() && find.matches.is_empty();
        let mut context = KeyContext::default();
        context.add(KEY_CONTEXT);
        context.add(FIND_KEY_CONTEXT);
        let field = div().flex_1().min_w_0().child(Input::new(&input));
        // The kit's button is observed under its id, so glint-shot's scenes point at it wherever
        // the layout put the bar.
        let button = |id: &'static str, icon: IconName, tip: String| {
            div()
                .debug_selector(move || id.to_string())
                .flex_none()
                .child(glint_ui::IconButton::new(id, icon).tooltip(tip))
        };
        let key = |keys: &str| glint_ui::key_text(keys, cx);
        let previous = format!(
            "{} ({})",
            glint_l10n::tr!(locale, "Previous Match"),
            key("shift-enter")
        );
        let next = format!(
            "{} ({})",
            glint_l10n::tr!(locale, "Next Match"),
            key("enter")
        );
        let close = format!("{} ({})", glint_l10n::tr!(locale, "Close"), key("escape"));
        let bar = div()
            .id("agent-find-bar")
            .debug_selector(|| "agent-find-bar".into())
            .key_context(context)
            .occlude()
            .w(px(BAR_WIDTH))
            .min_w_0()
            // Room for the field's focus ring, which the kit draws outside it.
            .p(px(6.))
            .flex()
            .items_center()
            .gap(px(4.))
            .bg(t.surface.elevated)
            .border_1()
            .border_color(t.border.subtle)
            .rounded(t.radius.lg)
            .shadow(t.shadow.popover.clone())
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .capture_action(cx.listener(|this, _: &kit_input::Escape, window, cx| {
                this.close_find(window, cx);
                cx.stop_propagation();
            }))
            .child(field)
            .child(
                div()
                    .debug_selector(|| "agent-find-count".into())
                    .min_w(px(52.))
                    .flex_none()
                    .text_size(t.font.ui_size_sm)
                    .text_color(if none { t.status.error } else { t.text.muted })
                    .whitespace_nowrap()
                    .children(count),
            )
            .child(
                button("agent-find-previous", IconName::ArrowUp, previous).on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.find_step(false, window, cx);
                    }),
                ),
            )
            .child(
                button("agent-find-next", IconName::ArrowDown, next).on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.find_step(true, window, cx);
                    }),
                ),
            )
            .child(
                button("agent-find-close", IconName::Close, close).on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_find(window, cx);
                    }),
                ),
            );
        // The card keeps to the conversation's right edge, as wide as it may be: the
        // conversation's width less 16 px when that is less than 360.
        Some(
            div()
                .absolute()
                .top(px(8.))
                .left(px(8.))
                .right(px(8.))
                .flex()
                .justify_end()
                .child(bar)
                .into_any_element(),
        )
    }

    // ----- what tests and the host read -----

    /// Whether the chat's find bar is open in `window`.
    pub fn is_find_open(&self, window: AnyWindowHandle) -> bool {
        self.find_bar(window).is_some_and(|find| find.open)
    }

    /// The query of the chat's find bar in `window`: kept after the bar closes.
    pub fn find_query(&self, window: AnyWindowHandle, _: &App) -> String {
        self.find_bar(window)
            .map(|find| find.query.clone())
            .unwrap_or_default()
    }

    /// What the bar's count says in `window` ("3 of 12", "No results"); `None` with an
    /// empty field.
    pub fn find_count(&self, window: AnyWindowHandle, cx: &App) -> Option<String> {
        count_text(self.find_bar(window)?, glint_ui::locale(cx))
    }

    /// The message or reply the current match of the bar in `window` is in.
    pub fn find_current(&self, window: AnyWindowHandle) -> Option<EntryId> {
        self.find_bar(window)?.current.map(|(entry, _)| entry)
    }

    /// Where the line of the match the bar in `window` last scrolled to was drawn, in the
    /// window: what its text view last asked the conversation for.
    pub fn find_current_line(&self, window: AnyWindowHandle) -> Option<Bounds<Pixels>> {
        self.find_bar(window)?.shown_line.get()
    }

    /// The room the bar of the window being drawn takes above the conversation's first row:
    /// its card's reach while it is open, none while it is closed.
    pub(super) fn find_room(&self) -> Pixels {
        let at = self.drawing.min(self.surfaces.len().saturating_sub(1));
        match self.surfaces.get(at) {
            Some(surface) if surface.find.open => px(BAR_CLEARANCE),
            _ => px(0.),
        }
    }

    /// The colors the matches of `entry` are painted in, in `window`, in order: what was
    /// last painted on its text view there.
    pub fn find_painted(&self, window: AnyWindowHandle, entry: EntryId, cx: &App) -> Vec<Hsla> {
        let _ = cx;
        let Some(at) = self.surfaces.iter().position(|s| s.window == window) else {
            return Vec::new();
        };
        let Some(view) = self.find_view_of(at, entry) else {
            return Vec::new();
        };
        let Some(painted) = self.surfaces[at].find.painted.get(&view.entity_id()) else {
            return Vec::new();
        };
        (0..painted.ranges.len())
            .map(|nth| {
                if Some(nth) == painted.current {
                    painted.colors.1
                } else {
                    painted.colors.0
                }
            })
            .collect()
    }

    /// Whether the find bar's field has the keyboard in `window`.
    pub fn is_find_focused(&self, window: &Window, cx: &App) -> bool {
        self.find_bar(window.window_handle())
            .and_then(|find| find.input.as_ref())
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Whether the message field has the keyboard in `window`.
    pub fn is_prompt_focused(&self, window: &Window, cx: &App) -> bool {
        self.surfaces
            .iter()
            .find(|surface| surface.window == window.window_handle())
            .is_some_and(|surface| surface.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Whether the conversation in `window` is held above its end, its jump-to-latest
    /// button showing.
    pub fn is_scrolled_up(&self, window: AnyWindowHandle, cx: &App) -> bool {
        self.surfaces
            .iter()
            .find(|surface| surface.window == window)
            .is_some_and(|surface| surface.scroller.read(cx).is_scrolled_up())
    }

    fn find_bar(&self, window: AnyWindowHandle) -> Option<&FindBar> {
        self.surfaces
            .iter()
            .find(|surface| surface.window == window)
            .map(|surface| &surface.find)
    }
}

/// Searches `text` for `query`, at most `budget` places.
fn search(query: &Query, text: &str, budget: usize, shown: Option<RenderedText>) -> Searched {
    let ranges = query.find(text, budget);
    Searched {
        complete: ranges.len() < budget,
        ranges,
        shown,
        len: text.len(),
    }
}

/// What the bar's count says: "3 of 12", "3 of 1000+", "No results"; nothing with an
/// empty field.
fn count_text(find: &FindBar, locale: glint_l10n::Locale) -> Option<String> {
    find.searcher.as_ref()?;
    if find.matches.is_empty() {
        return Some(glint_l10n::tr!(locale, "No results").to_string());
    }
    let total = if find.more {
        format!("{MATCH_LIMIT}+")
    } else {
        find.matches.len().to_string()
    };
    let current = find
        .current_index()
        .map_or_else(|| "?".to_string(), |index| (index + 1).to_string());
    Some(glint_l10n::tr!(
        locale,
        "{current} of {total}",
        current = current,
        total = total
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a selection makes the query: its first line, at most 100 characters.
    #[test]
    fn a_selection_seeds_the_query() {
        assert_eq!(seed("ALPHA BRAVO\nCHARLIE").as_deref(), Some("ALPHA BRAVO"));
        assert_eq!(seed("a line\r\nthe next").as_deref(), Some("a line"));
        assert_eq!(seed("  spaced  ").as_deref(), Some("  spaced  "));
        assert_eq!(seed(""), None);
        assert_eq!(seed("\nthe second line"), None, "its first line is blank");
        assert_eq!(seed(" \t\nx"), None);
        let long = "ж".repeat(150);
        assert_eq!(seed(&long).map(|s| s.chars().count()), Some(100));
    }
}

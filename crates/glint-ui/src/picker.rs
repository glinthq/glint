//! The ⌘K popup shell: shadcn's Command in a Dialog, drawn with `glint_kit::command` and
//! `glint_kit::tabs` (DESIGN.md): mode tabs (cycled with Tab), a search field over a line, a
//! virtualized result list with keyboard navigation, group headings, match-highlighted rows, an
//! optional preview, and a breadcrumb + key-hint footer. All content comes from a
//! [`PickerDelegate`].
//!
//! ```ignore
//! use glint_ui::picker::{Picker, PickerDelegate, PickerOverlay};
//! // Open: create the entity and focus its input.
//! let picker = cx.new(|cx| Picker::new(MyDelegate::new(), window, cx));
//! picker.update(cx, |picker, cx| picker.focus(window, cx));
//! cx.subscribe(&picker, |this, _, _: &DismissEvent, cx| this.picker = None).detach();
//! // Render it over the workspace with a scrim:
//! PickerOverlay::new(picker.clone()).on_dismiss(|window, cx| { /* close */ })
//! ```
//!
//! Keys (focus in the input): ↑/↓ select (skipping group headings, wrapping),
//! PgUp/PgDn jump, ↵ confirm, ⌘↵ secondary confirm, ⇥/⇧⇥ (or ⌃⇥/⌃⇧⇥) cycle
//! modes, esc dismiss. The same commands are actions in the `GlintPicker` key
//! context (see [`crate::init`]), so a keymap can rebind them.
//!
//! Mouse: a click on a row confirms it, a click on a mode tab selects it. Only
//! the first click of a double-click counts, so a double-click on a button that
//! opens the popup never lands on the row drawn under the pointer.
//!
//! The popup grows with its results up to [`PickerDelegate::max_visible_rows`]
//! and never past the bottom of the window.

mod demo;
pub mod nav;

pub use demo::{DemoDelegate, DemoItem, DemoLeading};
use glint_platform::num::saturate;

use std::ops::Range;
use std::rc::Rc;

use glint_kit::command::{
    Command as CommandBox, CommandDialog, CommandEmpty, CommandHeading, CommandItem,
    CommandShortcut,
};
use glint_kit::dialog::DialogOverlay;
use glint_kit::input_group::InputGroupInput;
use glint_kit::tabs::{TabsList, TabsTrigger};
use glint_kit::toggle::{Toggle, ToggleSize};
use glint_kit::tokens::{colors, rem};
use gpui_kit::assets::IconName;
use gpui_kit::base::input::{
    Backspace, Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MovePageDown,
    MovePageUp, MoveUp, OutdentInline,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, HighlightStyle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, RenderOnce, ScrollStrategy, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Subscription, Task, TestSupportExt as _,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use smallvec::SmallVec;

use crate::highlight::HighlightedLabel;
use crate::icon::icon;
use crate::info_bar::Breadcrumbs;
use crate::kbd::Kbd;
use crate::motion::popup_enter;
use crate::style::{picker_top, selected_hover, sizes};

/// Around the field and the rows, to the window's edge: `p-1` of the `Command` and `p-1` of what
/// is in it.
const EDGE: Pixels = rem(0.5);
/// What a row and a heading keep to their sides (`px-2`).
const ROW_PAD: Pixels = rem(0.5);

gpui_kit::actions!(
    glint_picker,
    [
        /// Select the next result.
        SelectNext,
        /// Select the previous result.
        SelectPrevious,
        /// Jump one page down.
        SelectPageDown,
        /// Jump one page up.
        SelectPageUp,
        /// Open the selected result.
        Confirm,
        /// Open the selected result the alternative way (e.g. in a panel).
        SecondaryConfirm,
        /// Close the picker.
        Dismiss,
        /// Switch to the next mode tab.
        NextMode,
        /// Switch to the previous mode tab.
        PreviousMode,
    ]
);

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type DismissHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Key context of the picker root.
pub const KEY_CONTEXT: &str = "GlintPicker";

/// A key hint in the footer: keystroke chip + description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyHint {
    /// Keystroke in GPUI syntax (`"cmd-enter"`), shown as a [`Kbd`].
    pub keystroke: SharedString,
    /// What it does (`"open"`).
    pub label: SharedString,
}

impl KeyHint {
    /// A hint.
    pub fn new(keystroke: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            keystroke: keystroke.into(),
            label: label.into(),
        }
    }
}

/// Supplies modes, results and actions to a [`Picker`].
///
/// Results are addressed by index; the delegate owns matching, the selection
/// and any background work. `update_matches` may return a running task (e.g. a
/// fuzzy search on the background executor) that later stores results and calls
/// [`Picker::matches_updated`]; the picker drops (cancels) the previous task
/// whenever the query or mode changes.
pub trait PickerDelegate: Sized + 'static {
    /// Mode tab labels ("Go to", "Actions", …). Fewer than two hides the tabs.
    fn modes(&self) -> Vec<SharedString> {
        Vec::new()
    }

    /// Index of the active mode.
    fn active_mode(&self) -> usize {
        0
    }

    /// Switches the active mode (matches are refreshed afterwards).
    fn set_active_mode(
        &mut self,
        _ix: usize,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) {
    }

    /// Placeholder text of the query input for the current mode.
    fn placeholder(&self) -> SharedString;

    /// Number of current results.
    fn match_count(&self) -> usize;

    /// Index of the selected result.
    fn selected_index(&self) -> usize;

    /// Stores the selected result index (always `< match_count()`, never a
    /// [`Self::section_header`] row).
    fn set_selected_index(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    );

    /// Recomputes results for `query`. Synchronous delegates do the work and
    /// return `Task::ready(())`.
    fn update_matches(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()>;

    /// A group heading ("RECENT", "FILES", "SYMBOLS"): when this returns
    /// `Some` for row `ix`, the picker draws the row as a non-selectable
    /// section label (shadcn `CommandGroup` heading) instead of calling
    /// [`Self::render_match`]; navigation skips it and it is never confirmed.
    fn section_header(&self, _ix: usize) -> Option<SharedString> {
        None
    }

    /// Whether row `ix` is a result that cannot be picked now: navigation skips it and it is never
    /// confirmed. [`Self::render_match`] draws it dimmed, with the reason.
    fn is_disabled(&self, _ix: usize) -> bool {
        false
    }

    /// The content of result row `ix` (the picker draws the row chrome:
    /// height, padding, selection fill, click handling). See [`PickerRow`].
    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement;

    /// Opens the selected result; `secondary` is ⌘↵ / ⌘-click. Emit
    /// [`DismissEvent`] from `cx` to close the picker.
    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>);

    /// A click on the selected result (it is selected by then): what ↵ does, unless the delegate
    /// shows the result under the list, where a click is for looking.
    fn clicked(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.confirm(secondary, window, cx);
    }

    /// Esc, before it closes the picker: a delegate that has a step of its own open (a question, a new
    /// name being typed) closes that instead, and says so.
    fn escape(&mut self, _window: &mut Window, _cx: &mut Context<Picker<Self>>) -> bool {
        false
    }

    /// Enter with no rows listed: a delegate whose rows are still being read can keep it for
    /// them.
    fn confirm_without_rows(&mut self, _window: &mut Window, _cx: &mut Context<Picker<Self>>) {}

    /// Extra controls at the right of the mode row (e.g. "open in panel").
    fn render_header_actions(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        None
    }

    /// Toggles inside the query input, right side (e.g. `Aa` `W` `.*`).
    fn render_input_suffix(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        None
    }

    /// A row of filters below the input (folder, mask…).
    fn render_filters(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        None
    }

    /// A status line above the results ("4 matches in 2 files · 3 ms").
    fn status(&self) -> Option<SharedString> {
        None
    }

    /// How tall a preview that scrolls itself may grow. `Some`: the box under
    /// the list takes the preview's height up to this and is a column, so a
    /// smaller window gives it less and it still scrolls. `None`: the usual
    /// box ([`sizes::PICKER_PREVIEW`]), which cuts what does not fit.
    fn preview_scrolls_to(&self) -> Option<Pixels> {
        None
    }

    /// Preview of the selected result, drawn in an inset box under the list.
    fn render_preview(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        None
    }

    /// Breadcrumbs of the selected result for the footer.
    fn breadcrumbs(&self) -> Vec<SharedString> {
        Vec::new()
    }

    /// Key hints for the footer.
    fn key_hints(&self) -> Vec<KeyHint> {
        let mut hints = vec![KeyHint::new("enter", "open")];
        if self.modes().len() > 1 {
            hints.push(KeyHint::new("tab", "mode"));
        }
        hints
    }

    /// Text shown when there are no results.
    fn empty_text(&self) -> SharedString {
        "No matches".into()
    }

    /// Backspace in an empty query (e.g. leave a prefix mode). Return `true` when
    /// handled; the input then ignores the key.
    fn backspace_on_empty(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> bool {
        false
    }

    /// Whether the popup is as high with one result as with many
    /// ([`sizes::PICKER_HEIGHT`]), so that nothing jumps while one types. The list takes the
    /// room that the preview leaves.
    fn keeps_height(&self) -> bool {
        false
    }

    /// Whether the selected row answers the query as it is now. A delegate that leaves the old
    /// rows in place until the new ones are found says `false` meanwhile: ↵ then waits for them.
    fn settled(&self) -> bool {
        true
    }

    /// Maximum rows visible before the list scrolls.
    fn max_visible_rows(&self) -> usize {
        10
    }
}

/// The ⌘K popup entity. Create with [`Picker::new`]; render it inside a
/// [`PickerOverlay`] (or any container).
pub struct Picker<D: PickerDelegate> {
    /// The delegate; mutate it and call [`Picker::matches_updated`].
    pub delegate: D,
    query: Entity<InputState>,
    scroll: UniformListScrollHandle,
    pending: Option<Task<()>>,
    /// ↵ (or ⌘↵, `true`) pressed before the rows of the query were there.
    held_enter: Option<bool>,
    width: Pixels,
    animate: bool,
    _subscriptions: SmallVec<[Subscription; 1]>,
}

impl<D: PickerDelegate> EventEmitter<DismissEvent> for Picker<D> {}

impl<D: PickerDelegate> Focusable for Picker<D> {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl<D: PickerDelegate> Picker<D> {
    /// Creates the picker and computes the initial (empty-query) matches.
    pub fn new(delegate: D, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = delegate.placeholder();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription =
            cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::Change = event {
                    this.refresh(window, cx);
                }
            });
        let width = glint_theme::theme(cx).metrics.palette_width;
        let mut picker = Self {
            delegate,
            query,
            scroll: UniformListScrollHandle::new(),
            pending: None,
            held_enter: None,
            width,
            animate: true,
            _subscriptions: SmallVec::from_iter([subscription]),
        };
        picker.refresh(window, cx);
        picker
    }

    /// Sets the popup width (default `theme.metrics.palette_width`, 720px).
    pub fn with_width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// Disables the enter animation for this instance.
    pub fn without_animation(mut self) -> Self {
        self.animate = false;
        self
    }

    /// Moves keyboard focus into the query input.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.query.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// The current query text.
    pub fn query(&self, cx: &App) -> SharedString {
        self.query.read(cx).value()
    }

    /// Replaces the query and refreshes the matches.
    pub fn set_query(
        &mut self,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text: SharedString = text.into();
        // A delegate that moved on to another list (a second step) names it.
        let placeholder = self.delegate.placeholder();
        self.query.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
            state.set_value(text.to_string(), window, cx)
        });
        self.refresh(window, cx);
    }

    /// Re-runs [`PickerDelegate::update_matches`] for the current query.
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.held_enter = None;
        let query = self.query.read(cx).value();
        let task = self.delegate.update_matches(&query, window, cx);
        self.pending = Some(task);
        self.matches_updated(window, cx);
    }

    /// Clamps the selection into the new result range (off group headings),
    /// scrolls it into view and re-renders. Call after storing new results
    /// asynchronously.
    pub fn matches_updated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.delegate.selected_index();
        self.select_nearest(selected, 0, window, cx);
        if self.delegate.settled()
            && let Some(secondary) = self.held_enter.take()
        {
            self.confirm(secondary, window, cx);
        }
        cx.notify();
    }

    /// Selects result `ix` (clamped; a heading moves to the next selectable
    /// row) and scrolls it into view.
    pub fn set_selected(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.select_nearest(ix, 0, window, cx);
        cx.notify();
    }

    /// Moves the selection by `delta` rows (single steps wrap; headings are
    /// skipped).
    pub fn move_selection(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.delegate.selected_index();
        self.select_nearest(current, delta, window, cx);
        cx.notify();
    }

    /// Whether row `ix` can be selected (it exists, is not a heading and is not disabled).
    pub fn is_selectable(&self, ix: usize) -> bool {
        ix < self.delegate.match_count()
            && self.delegate.section_header(ix).is_none()
            && !self.delegate.is_disabled(ix)
    }

    fn select_nearest(
        &mut self,
        from: usize,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.delegate.match_count();
        let delegate = &self.delegate;
        let target = nav::step_selectable(from, count, delta, true, |ix| {
            delegate.section_header(ix).is_none() && !delegate.is_disabled(ix)
        });
        if let Some(ix) = target {
            if ix != self.delegate.selected_index() {
                self.delegate.set_selected_index(ix, window, cx);
            }
            self.scroll_to_selected();
        }
    }

    /// Switches to mode `ix` and refreshes the matches.
    pub fn set_mode(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.delegate.modes().len();
        if count == 0 || ix >= count || ix == self.delegate.active_mode() {
            return;
        }
        self.delegate.set_active_mode(ix, window, cx);
        let placeholder = self.delegate.placeholder();
        self.query.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx)
        });
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.refresh(window, cx);
    }

    /// Cycles the mode tabs (Tab / Shift-Tab).
    pub fn cycle_mode(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.delegate.modes().len();
        if count < 2 {
            return;
        }
        let next = nav::cycle(self.delegate.active_mode(), count, forward);
        self.set_mode(next, window, cx);
    }

    /// ↵ in the field: confirms the selected result, or the one that will be selected once the
    /// rows of what was just typed are there ([`PickerDelegate::settled`]).
    fn enter(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.delegate.settled() {
            self.confirm(secondary, window, cx);
        } else {
            self.held_enter = Some(secondary);
        }
    }

    /// Confirms the selected result.
    pub fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_selectable(self.delegate.selected_index()) {
            if !secondary && self.delegate.match_count() == 0 {
                self.delegate.confirm_without_rows(window, cx);
            }
            return;
        }
        self.delegate.confirm(secondary, window, cx);
    }

    /// Dismisses the picker: emits [`DismissEvent`].
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        cx.emit(DismissEvent);
    }

    fn scroll_to_selected(&self) {
        let selected = self.delegate.selected_index();
        if selected < self.delegate.match_count() {
            // Keep the heading above the first row of a group visible.
            let top = if selected > 0 && self.delegate.section_header(selected - 1).is_some() {
                selected - 1
            } else {
                selected
            };
            self.scroll.scroll_to_item(top, ScrollStrategy::Nearest);
            self.scroll
                .scroll_to_item(selected, ScrollStrategy::Nearest);
        }
    }

    fn visible_rows(&self) -> usize {
        self.delegate
            .match_count()
            .min(self.delegate.max_visible_rows().max(1))
    }

    fn page(&self) -> isize {
        saturate::<isize>(nav::page_size(self.delegate.max_visible_rows()))
    }

    fn render_row(
        &mut self,
        ix: usize,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(title) = self.delegate.section_header(ix) {
            // As high as a row, which the list needs: the room between two groups is over it.
            return div()
                .id(("glint-picker-heading", ix))
                .h(sizes::PICKER_ROW)
                .flex()
                .flex_col()
                .justify_end()
                .overflow_hidden()
                .child(
                    CommandHeading::new()
                        .debug_selector(|| "picker-heading".into())
                        .child(title),
                )
                .test_support()
                .into_any_element();
        }
        let t = glint_theme::theme(cx);
        // A row under the pointer is lit too, one step less than the one ↵ picks; and that one
        // is a step brighter under the pointer, though the keyboard picked it.
        let hover_bg = if selected {
            selected_hover(t, colors(cx).muted)
        } else {
            t.surface.hover
        };
        let content = self.delegate.render_match(ix, selected, window, cx);
        // GPUI keeps the hover state of an element with an id only, and repaints the picker when
        // it changes.
        CommandItem::new(("glint-picker-row", ix))
            .in_dialog(true)
            .selected(selected)
            // What stands at the end of a row is in its content.
            .has_shortcut(true)
            .w_full()
            .h(sizes::PICKER_ROW)
            .whitespace_nowrap()
            .overflow_hidden()
            .hover(move |row| row.bg(hover_bg))
            .child(content)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                // A later press of a double-click was aimed at whatever opened
                // the popup (or at a row the first press already confirmed),
                // not at the row now under the pointer.
                if is_follow_up(event) {
                    return;
                }
                if this.is_selectable(ix) {
                    this.set_selected(ix, window, cx);
                    let secondary = crate::primary_modifier(&event.modifiers(), cx);
                    this.delegate.clicked(secondary, window, cx);
                }
            }))
            .into_any_element()
    }

    fn render_modes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modes = self.delegate.modes();
        if modes.len() < 2 {
            return None;
        }
        let active = self.delegate.active_mode();
        let hover_bg = selected_hover(glint_theme::theme(cx), colors(cx).input.opacity(0.3));
        let tabs = modes.into_iter().enumerate().map(|(ix, label)| {
            TabsTrigger::new(("glint-picker-mode", ix))
                .active(ix == active)
                .when(ix == active, |tab| tab.hover(move |tab| tab.bg(hover_bg)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_mode(ix, window, cx);
                }))
        });
        let bar = TabsList::new("glint-picker-modes").children(tabs);
        Some(
            // The typing stays in the search field: a tab takes the keyboard on a
            // press. And the second press of a double-click is stopped here (see
            // `is_follow_up`).
            div()
                .min_w_0()
                .capture_any_mouse_down(|event, window, cx| {
                    window.prevent_default();
                    if event.click_count > 1 {
                        cx.stop_propagation();
                    }
                })
                .child(bar)
                .into_any_element(),
        )
    }

    fn render_footer(&self, cx: &App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let crumbs = self.delegate.breadcrumbs();
        let hints = self.delegate.key_hints();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(sizes::PICKER_FOOTER)
            .px(EDGE + ROW_PAD)
            .gap(px(6.))
            .border_t_1()
            .border_color(colors(cx).border)
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(div().flex_1().min_w_0().child(Breadcrumbs::new(crumbs)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .text_color(t.text.faint)
                    .children(hints.into_iter().enumerate().map(|(ix, hint)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .when(ix > 0, |this| this.ml(px(8.)))
                            .child(Kbd::keystroke(&hint.keystroke))
                            .child(hint.label)
                    })),
            )
    }
}

impl<D: PickerDelegate> Render for Picker<D> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let count = self.delegate.match_count();

        let modes = self.render_modes(cx);
        let header_actions = self.delegate.render_header_actions(window, cx);
        let suffix = self.delegate.render_input_suffix(window, cx);
        let filters = self.delegate.render_filters(window, cx);
        let status = self.delegate.status();
        let preview = self.delegate.render_preview(window, cx);
        let preview_scrolls_to = self.delegate.preview_scrolls_to();
        let empty_text = self.delegate.empty_text();
        let keeps_height = self.delegate.keeps_height();
        let has_header = modes.is_some() || header_actions.is_some();

        let rows = self.visible_rows();
        let list_height = if keeps_height {
            sizes::PICKER_ROW * self.delegate.max_visible_rows() as f32
        } else {
            sizes::PICKER_ROW * rows as f32
        };
        // When the container is shorter than the popup (small windows), only
        // the list shrinks, down to three rows, and scrolls.
        let min_list_height = sizes::PICKER_ROW * rows.min(3) as f32;

        // `gap-2` between the tabs and what is under them, half of it over the field already.
        let header = has_header.then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .pt(rem(0.25))
                .px(rem(0.25))
                .pb(rem(0.25))
                .gap(px(4.))
                .children(modes)
                .when_some(header_actions, |this, actions| {
                    this.child(
                        div()
                            .ml_auto()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(actions),
                    )
                })
        });

        // Not shadcn's box: the owner asked for the field without one, larger, over a line from
        // side to side.
        let input = div()
            .debug_selector(|| "picker-input".into())
            .flex()
            .flex_none()
            .items_center()
            .h(sizes::PICKER_INPUT)
            // Over the `p-1` of the `Command`, to the window's edges.
            .mx(-rem(0.25))
            .px(EDGE + ROW_PAD)
            .gap(px(8.))
            .border_b_1()
            .border_color(colors(cx).border)
            .child(icon(IconName::Search, px(15.), colors(cx).muted_foreground))
            .child(
                div().flex_1().min_w_0().child(
                    InputGroupInput::new(&self.query)
                        .px_0()
                        .text_size(t.font.ui_size_lg)
                        .text_color(colors(cx).foreground),
                ),
            )
            .children(suffix);

        let results = if count == 0 && empty_text.is_empty() {
            div().into_any_element()
        } else if count == 0 {
            CommandEmpty::new().child(empty_text).into_any_element()
        } else {
            uniform_list(
                "glint-picker-results",
                count,
                cx.processor(|this, range: Range<usize>, window, cx| {
                    let selected = this.delegate.selected_index();
                    range
                        .map(|ix| this.render_row(ix, ix == selected, window, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .h(list_height)
            .when(keeps_height, |list| list.flex_grow(1.))
            .flex_shrink(1.)
            .min_h(min_list_height)
            .into_any_element()
        };

        let command = CommandBox::new()
            // As high as what is in it, and lower in a window that is too low.
            .h_auto()
            .when(keeps_height, |command| command.flex_grow(1.))
            .flex_shrink(1.)
            .min_h_0()
            .children(header)
            .child(input)
            .when_some(filters, |this, filters| {
                this.child(div().flex_none().mx(rem(0.25)).mt(rem(0.5)).child(filters))
            })
            .when_some(status, |this, status| {
                this.child(
                    div()
                        .flex_none()
                        .px(rem(0.25) + ROW_PAD)
                        .pt(px(12.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.faint)
                        .child(status),
                )
            })
            .child(
                // `CommandGroup`'s `p-1`.
                div()
                    .flex()
                    .flex_col()
                    .when(keeps_height, |group| group.flex_grow(1.))
                    .flex_shrink(1.)
                    .min_h_0()
                    .p(rem(0.25))
                    .child(results),
            );
        let window_frame = CommandDialog::new()
            .max_w_full()
            .min_h_0()
            .when(keeps_height, |frame| frame.h(sizes::PICKER_HEIGHT))
            .flex_shrink(1.)
            .child(command)
            .when_some(preview, |this, preview| {
                this.child(
                    // The preview gives up space before the footer does.
                    div()
                        .flex_shrink(1.)
                        .min_h_0()
                        .mx(EDGE)
                        .mb(EDGE)
                        .when(keeps_height, |this| this.h(sizes::PICKER_PREVIEW_KEPT))
                        .max_h(preview_scrolls_to.unwrap_or(sizes::PICKER_PREVIEW))
                        .when(preview_scrolls_to.is_some(), |this| this.flex().flex_col())
                        .py(px(8.))
                        .rounded(glint_kit::tokens::rounded_lg(cx))
                        .bg(t.surface.canvas)
                        .border_1()
                        .border_color(t.border.subtle)
                        .overflow_hidden()
                        .child(preview),
                )
            })
            .child(self.render_footer(cx));

        let card = div()
            .id("glint-picker")
            .key_context(KEY_CONTEXT)
            .w(self.width)
            .max_w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .font_family(t.font.ui_family)
            // Keys arrive as the Kit input's own actions while it has focus;
            // take them in the capture phase before the input moves its caret.
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                this.move_selection(-1, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.move_selection(1, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MovePageUp, window, cx| {
                let page = this.page();
                this.move_selection(-page, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MovePageDown, window, cx| {
                let page = this.page();
                this.move_selection(page, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                this.enter(action.secondary, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if !this.delegate.escape(window, cx) {
                    this.dismiss(cx);
                }
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Backspace, window, cx| {
                let empty = this.query.read(cx).value().is_empty();
                if empty && this.delegate.backspace_on_empty(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.cycle_mode(true, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                this.cycle_mode(false, window, cx);
                cx.stop_propagation();
            }))
            // The same commands as rebindable Glint actions.
            .on_action(
                cx.listener(|this, _: &SelectNext, window, cx| this.move_selection(1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPrevious, window, cx| {
                this.move_selection(-1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageDown, window, cx| {
                let page = this.page();
                this.move_selection(page, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageUp, window, cx| {
                let page = this.page();
                this.move_selection(-page, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.enter(false, window, cx)))
            .on_action(
                cx.listener(|this, _: &SecondaryConfirm, window, cx| this.enter(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.dismiss(cx)))
            .on_action(
                cx.listener(|this, _: &NextMode, window, cx| this.cycle_mode(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousMode, window, cx| {
                    this.cycle_mode(false, window, cx)
                }),
            )
            .child(window_frame)
            .test_support();

        if self.animate {
            popup_enter(card, ("glint-picker-enter", cx.entity_id()), cx)
        } else {
            card.into_any_element()
        }
    }
}

/// A standard result row: optional leading element, highlighted label, dim
/// detail, right-aligned trailing text (location, keybinding…).
///
/// shadcn: none: the content of one result (label, detail, trailing text); the row around
/// it is the picker list's. The picker as a whole stands for kit `Command` (shadcn
/// Command): it has modes by prefix, a code preview, filters and a delegate that streams
/// results, which kit `Command`'s fixed item list does not (fleet-ux-spec CommandPopup).
#[derive(IntoElement)]
pub struct PickerRow {
    leading: Option<AnyElement>,
    label: HighlightedLabel,
    detail: Option<HighlightedLabel>,
    trailing: Option<AnyElement>,
    selected: bool,
}

impl PickerRow {
    /// A row with a highlighted label.
    pub fn new(label: HighlightedLabel) -> Self {
        Self {
            leading: None,
            label,
            detail: None,
            trailing: None,
            selected: false,
        }
    }

    /// Leading icon / badge.
    pub fn leading(mut self, element: impl IntoElement) -> Self {
        self.leading = Some(element.into_any_element());
        self
    }

    /// Dim text after the label.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(HighlightedLabel::new(detail, Vec::new()));
        self
    }

    /// Dim text after the label with matched characters marked, as the label's are: the English
    /// original of a translated command, when the query matched it.
    pub fn detail_highlighted(mut self, detail: HighlightedLabel) -> Self {
        self.detail = Some(detail);
        self
    }

    /// Whether its row is the selected one: the text at its right edge is brighter then. Say it
    /// before [`Self::trailing_text`].
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Muted text at the right edge (`element.rs:16`), as the key of a command.
    pub fn trailing_text(mut self, text: impl Into<SharedString>) -> Self {
        let key = CommandShortcut::new()
            .selected(self.selected)
            .child(text.into());
        self.trailing = Some(key.into_any_element());
        self
    }

    /// Any element at the right edge (e.g. a [`Kbd`]).
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }
}

impl RenderOnce for PickerRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(rem(0.5))
            .children(self.leading)
            // The name never gives way while the detail can: it does not shrink at
            // all (a shrink of a thousandth of a pixel is enough for the text to be
            // cut with "…"), and only a name wider than the room between the
            // leading and trailing elements is held to that room and cut. The
            // detail takes what is left, down to nothing.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(rem(0.5))
                    .overflow_hidden()
                    .child(
                        div()
                            .debug_selector(|| "picker-row-label".into())
                            .flex_none()
                            .max_w_full()
                            .truncate()
                            .child(self.label),
                    )
                    .when_some(self.detail, |this, detail| {
                        this.child(
                            div()
                                .debug_selector(|| "picker-row-detail".into())
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(t.text.faint)
                                .child(detail.color(t.text.faint)),
                        )
                    }),
            )
            .when_some(self.trailing, |this, trailing| {
                this.child(
                    div()
                        .debug_selector(|| "picker-row-trailing".into())
                        .pl(px(12.))
                        .flex_none()
                        .child(trailing),
                )
            })
    }
}

/// One line of a [`CodePreview`].
#[derive(Clone, Debug)]
pub struct CodeLine {
    /// 1-based line number.
    pub number: usize,
    /// The text (no newline).
    pub text: SharedString,
    /// Styled byte ranges (sorted, non-overlapping, on char boundaries).
    pub spans: Vec<(Range<usize>, HighlightStyle)>,
}

impl CodeLine {
    /// A plain line.
    pub fn plain(number: usize, text: impl Into<SharedString>) -> Self {
        Self {
            number,
            text: text.into(),
            spans: Vec::new(),
        }
    }
}

/// Code lines with line numbers and one highlighted current line, for picker
/// previews (FleetGoto).
///
/// shadcn: none in kit `Command`: the picker's preview of code (FleetGoto).
#[derive(IntoElement, Clone, Debug)]
pub struct CodePreview {
    lines: Vec<CodeLine>,
    current: Option<usize>,
}

impl CodePreview {
    /// A preview; `current` is the line *number* to highlight.
    pub fn new(lines: Vec<CodeLine>, current: Option<usize>) -> Self {
        Self { lines, current }
    }
}

impl RenderOnce for CodePreview {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let line_height = px(20.);
        div()
            .flex()
            .flex_col()
            .font_family(t.font.code_family.clone())
            .text_size(t.font.ui_size)
            .line_height(line_height)
            .text_color(t.syntax.text)
            .children(self.lines.into_iter().map(|line| {
                let current = self.current == Some(line.number);
                // Invalid spans would trip GPUI's run builder: fall back to
                // plain text instead.
                let styled = if crate::highlight::ranges_are_valid(
                    &line.text,
                    line.spans.iter().map(|(r, _)| r),
                ) {
                    StyledText::new(line.text).with_highlights(line.spans)
                } else {
                    StyledText::new(line.text)
                };
                div()
                    .flex()
                    .h(line_height)
                    .whitespace_nowrap()
                    .when(current, |this| this.bg(t.surface.hover))
                    .child(
                        div()
                            .flex_none()
                            .w(px(40.))
                            .pr(px(14.))
                            .flex()
                            .justify_end()
                            .text_size(t.font.ui_size_sm)
                            .text_color(if current {
                                t.editor.line_number_active
                            } else {
                                t.editor.line_number
                            })
                            .child(line.number.to_string()),
                    )
                    .child(div().min_w_0().overflow_hidden().child(styled))
            }))
    }
}

/// A small toggle chip for input suffixes (`Aa`, `W`, `.*` in FleetGoto).
///
/// shadcn: built on kit `Toggle`, drawn as the kit draws it at its small size.
#[derive(IntoElement)]
pub struct ToggleChip {
    id: gpui_kit::ElementId,
    label: SharedString,
    on: bool,
    on_click: Option<ClickHandler>,
}

impl ToggleChip {
    /// A chip; `on` draws the shadcn toggle-on state (neutral `accent` fill).
    pub fn new(
        id: impl Into<gpui_kit::ElementId>,
        label: impl Into<SharedString>,
        on: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            on,
            on_click: None,
        }
    }

    /// Click handler.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ToggleChip {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let toggle = Toggle::new(self.id)
            .size(ToggleSize::Sm)
            .accessibility_label(self.label.clone())
            .child(self.label)
            .pressed(self.on);
        let toggle = match self.on_click {
            // The kit says what the toggle became; the handlers here take a click
            // and read their own state, so they get a plain one.
            Some(handler) => {
                toggle.on_change(move |_, window, cx| handler(&ClickEvent::default(), window, cx))
            }
            None => toggle,
        };
        // A chip sits in a search field: a click switches it and the typing goes on
        // in the field, as with VS Code's Aa.
        crate::style::keeps_focus(toggle)
    }
}

/// A labelled filter field (`In folder: crates/`) for [`PickerDelegate::render_filters`].
///
/// shadcn: none as such: kit `Input` edits text through its own state; this shows a
/// filter's label and the value set elsewhere, in an input's frame.
#[derive(IntoElement)]
pub struct FilterField {
    label: SharedString,
    value: SharedString,
    width: Option<Pixels>,
}

impl FilterField {
    /// A filter showing `label` and its current `value`.
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            width: None,
        }
    }

    /// Fixed width (otherwise the field grows).
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }
}

impl RenderOnce for FilterField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        div()
            .flex()
            .items_center()
            .h(px(30.))
            .px(px(10.))
            .gap(px(6.))
            .rounded(t.radius.md)
            .border_1()
            .border_color(t.border.strong)
            .text_size(px(12.))
            .text_color(t.text.faint)
            .whitespace_nowrap()
            .map(|this| match self.width {
                Some(width) => this.flex_none().w(width),
                None => this.flex_1(),
            })
            .child(self.label)
            .child(div().text_color(t.text.secondary).child(self.value))
    }
}

/// Full-window layer for a picker: scrim + the popup centered horizontally,
/// [`picker_top`] (82px: the top of island content) below the window top.
/// Clicking the scrim dismisses; the second press of a double-click does not.
///
/// shadcn: kit `Dialog`, which the window's kit `Root` opens with `open_dialog`; the picker
/// is a layer of the window's own view instead, placed at the top of the islands (DESIGN.md
/// CommandPopup), as part of the picker (see [`PickerRow`]).
#[derive(IntoElement)]
pub struct PickerOverlay {
    content: AnyElement,
    top: Option<Pixels>,
    on_dismiss: Option<DismissHandler>,
}

impl PickerOverlay {
    /// An overlay around a picker (any element works).
    pub fn new(content: impl IntoElement) -> Self {
        Self {
            content: content.into_any_element(),
            top: None,
            on_dismiss: None,
        }
    }

    /// Distance from the window top (default [`picker_top`], 82px).
    pub fn top(mut self, top: Pixels) -> Self {
        self.top = Some(top);
        self
    }

    /// Called when the scrim is clicked.
    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for PickerOverlay {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let on_dismiss = self.on_dismiss;
        let top = self.top.unwrap_or_else(|| picker_top(t));
        div()
            .id("glint-picker-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(top)
            .px(t.space.xl)
            .pb(t.space.xl)
            .occlude()
            .child(DialogOverlay::new())
            .child(
                div()
                    .max_w_full()
                    .min_h_0()
                    .flex_shrink(1.)
                    .flex()
                    .flex_col()
                    .when_some(on_dismiss, |this, handler| {
                        this.on_mouse_down_out(move |event, window, cx| {
                            // The second press of a double-click on the button that
                            // opened the popup lands on the scrim: keep it open.
                            if event.click_count < 2 {
                                handler(window, cx)
                            }
                        })
                    })
                    .child(self.content),
            )
            .test_support()
    }
}

/// Whether `event` is the second (or later) click of a multi-click. Rows and tabs
/// act on the first click only: a double-click on a button that opens the popup
/// would otherwise click through into the popup drawn under the pointer.
fn is_follow_up(event: &ClickEvent) -> bool {
    event.click_count() > 1
}

/// Text styles for code previews built by delegates (keyword, function…).
pub fn code_style(color: gpui_kit::Hsla) -> HighlightStyle {
    HighlightStyle {
        color: Some(color),
        ..Default::default()
    }
}

/// Bold accent highlight used for completion-style matches.
pub fn bold_style(color: gpui_kit::Hsla) -> HighlightStyle {
    HighlightStyle {
        color: Some(color),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    }
}

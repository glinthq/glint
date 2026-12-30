//! The Extensions view: a search field with its `@` suggestions, then the groups of extensions. A
//! side panel shows it as the Extensions tool ([`ExtensionsItem`]); the Extensions window shows the
//! same ([`Layout::Window`]), with the selected extension's details under the list and the hint
//! line.
//!
//! The rows, the actions and what each key does are the content's
//! ([`ExtensionsPicker`]); this view lays them out.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use glint_extensions::Extension;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::input_group::InputGroupInput;
use glint_kit::menu::PopupMenuItem;
use glint_l10n::tr;
use glint_platform::num::saturate;
use glint_platform::num::step_round;
use glint_ui::picker::nav;
use glint_ui::style::{selected_hover, sizes};
use glint_ui::{IconButton, IconMenuButton, IconName, Kbd, ToolHeader, icon};
use gpui_kit::base::input::{
    Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MovePageDown, MovePageUp,
    MoveUp, OutdentInline,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, ListAlignment, ListState,
    MouseButton, ParentElement as _, Pixels, Point, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Window,
    canvas, div, list, px,
};

use glint_base::item::{ItemEvent, TabIcon, TabItem};
use glint_base::persistence::SerializedItem;
use glint_base::tools::ToolId;
use glint_extensions_ui::dev_tools;
use glint_extensions_ui::extensions_picker::{
    ActionKind, ContentHost, DetailKey, ExtensionsOutcome, ExtensionsPicker, GlintRow, Group,
    RowLook, RowRef, StoreView, ask_open_vsx, ask_registry,
};
use glint_extensions_ui::extensions_query::{CATEGORIES, complete, suggestions};

gpui_kit::actions!(
    extensions,
    [
        /// ⌥↵ in the Extensions view and window: disables the selected Glint
        /// extension, or enables it.
        ToggleExtension,
    ]
);

/// The key context of the view: ⌥↵ is bound in it (`glint_app::keymap_bridge`).
pub const KEY_CONTEXT: &str = "ExtensionsList";

/// A row of an extension: three lines.
const ROW: Pixels = px(60.);

/// The window's width and height, as the other popups'.
const WINDOW_WIDTH: Pixels = px(720.);
const WINDOW_HEIGHT: Pixels = px(720.);

/// How tall the window's details box may grow with what an extension says:
/// its permission sentences whole, then it scrolls. A
/// smaller window takes from the box and the list, which keeps three rows.
const DETAIL_MAX_HEIGHT: Pixels = px(400.);

/// A panel narrower than this draws its rows' buttons with short words.
const NARROW: Pixels = px(280.);

/// How many rows Page Up and Page Down move.
const PAGE: usize = 8;

/// Where the view is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// A side panel: an extension opens in a tab of its own.
    Panel,
    /// The Extensions window: details under the list, and what ↵ does closes
    /// it.
    Window,
}

/// The Extensions view.
pub struct ExtensionsList {
    content: ExtensionsPicker,
    layout: Layout,
    input: Entity<InputState>,
    list: ListState,
    /// Where the window's details are scrolled to, and the row they are of.
    detail_scroll: ScrollHandle,
    detail_row: String,
    /// Whether it has asked what it needs (the store, Open VSX): a view
    /// restored out of sight asks nothing until it is drawn.
    asked: bool,
    /// The suggestion ↵ and ⇥ would take.
    suggestion: usize,
    /// The text whose suggestions Esc closed.
    closed: Option<String>,
    /// The Open VSX search under way.
    pending: Option<Task<()>>,
    /// The MCP Registry's first page being asked.
    registry_pending: Option<Task<()>>,
    /// Its next page being asked.
    registry_more: Option<Task<()>>,
    /// The MCP Registry's settings changed: the field is followed again when next drawn.
    refollow: bool,
    /// The updates waiting, as the tool's tab last drew them.
    counted: usize,
    /// The view's width as last drawn.
    width: Rc<Cell<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for ExtensionsList {}
impl EventEmitter<ItemEvent> for ExtensionsList {}

impl Focusable for ExtensionsList {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl ContentHost for ExtensionsList {
    fn content(&self) -> &ExtensionsPicker {
        &self.content
    }

    fn content_mut(&mut self) -> &mut ExtensionsPicker {
        &mut self.content
    }

    fn press_row(
        &mut self,
        row: RowRef,
        action: ActionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Gone meanwhile: nothing else is acted on in its place.
        if !self.content.select_row(&row) {
            return;
        }
        cx.notify();
        let outcome = self.content.outcome_for(action);
        self.act(outcome, window, cx);
    }

    fn ask_registry(&mut self, retry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.asked {
            return;
        }
        if retry && self.content.registry_more_failed() {
            self.registry_more = self.content.retry_more_registry().map(|ask| {
                ask_registry(ask, window, cx, |view: &mut Self, _, cx| view.updated(cx))
            });
            self.updated(cx);
            return;
        }
        if retry {
            self.registry_pending = self.content.narrow_registry(true, cx).map(|ask| {
                ask_registry(ask, window, cx, |view: &mut Self, _, cx| view.updated(cx))
            });
            self.updated(cx);
            return;
        }
        if let Some(ask) = self.content.more_registry() {
            self.registry_more = Some(ask_registry(ask, window, cx, |view: &mut Self, _, cx| {
                view.updated(cx)
            }));
        }
    }
}

impl ExtensionsList {
    /// A view drawing `content` as `layout` does.
    pub fn new(
        content: ExtensionsPicker,
        layout: Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = content.text().to_string();
        let input = cx.new(|cx| {
            let placeholder = tr!(glint_ui::locale(cx), "Search Extensions");
            let mut input = InputState::new(window, cx).placeholder(placeholder);
            input.set_value(text, window, cx);
            input
        });
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::Change = event {
                    this.search(window, cx);
                }
            }),
            // A `.vsix` or Open VSX extension installed or removed anywhere.
            cx.observe_global_in::<glint_base::extensions::Extensions>(window, |this, _, cx| {
                let installed = glint_base::extensions::extensions(cx);
                this.set_installed(&installed, cx);
            }),
        ];
        let rows =
            ListState::new(content.match_count(), ListAlignment::Top, px(400.)).measure_all();
        Self {
            content,
            layout,
            input,
            list: rows,
            detail_scroll: ScrollHandle::new(),
            detail_row: String::new(),
            asked: false,
            suggestion: 0,
            closed: None,
            pending: None,
            registry_pending: None,
            registry_more: None,
            refollow: false,
            counted: 0,
            width: Rc::default(),
            _subscriptions: subscriptions,
        }
    }

    /// What the view shows (tests).
    pub fn content(&self) -> &ExtensionsPicker {
        &self.content
    }

    /// The search field's text.
    pub fn text(&self, cx: &App) -> SharedString {
        self.input.read(cx).value()
    }

    /// Puts `text` in the search field, as typing it does.
    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.search(window, cx);
    }

    /// Whether the keyboard is in the search field.
    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }

    /// Puts the keyboard in the search field.
    pub fn focus_search(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.input.focus_handle(cx), cx);
    }

    /// The suggestions drawn under the field.
    pub fn suggestions(&self, cx: &App) -> Vec<String> {
        let text = self.input.read(cx).value().to_string();
        if self.closed.as_ref() == Some(&text) {
            return Vec::new();
        }
        suggestions(&text)
    }

    /// Selects the store's extension `id`, scrolled to.
    pub fn show_store_row(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.content.store_misses(id) {
            return;
        }
        self.content.select_store(id);
        self.reveal(cx);
    }

    /// The `.vsix`, Open VSX and other editors' extensions changed.
    pub fn set_installed(&mut self, installed: &[Extension], cx: &mut Context<Self>) {
        self.content.set_installed(installed);
        self.updated(cx);
    }

    /// The next time it is drawn counts as opening it.
    pub fn ask_again(&mut self) {
        self.asked = false;
    }

    /// The MCP Registry's settings or the person's servers changed.
    pub fn set_registry(
        &mut self,
        settings: glint_extensions_ui::mcp_registry::RegistrySettings,
        cx: &mut Context<Self>,
    ) {
        let before = self.content.registry_settings();
        if *before == settings {
            return;
        }
        // Turned on, or another copy: it is asked as the field asks, when next drawn.
        self.refollow |= before.on != settings.on || before.url != settings.url;
        let search = glint_extensions_ui::mcp_registry::search(cx);
        self.content.set_registry(settings, search);
        self.updated(cx);
    }

    /// The Glint extensions or the ones turned off changed.
    pub fn set_glint(&mut self, rows: Vec<GlintRow>, pending: bool, cx: &mut Context<Self>) {
        self.content.set_glint(rows);
        self.content.set_awaiting_glint(pending);
        self.updated(cx);
    }

    /// The store changed: the rows follow, on the extension Review asked for.
    pub fn set_store(&mut self, view: StoreView, select: Option<&str>, cx: &mut Context<Self>) {
        self.content.set_store(view);
        if let Some(id) = select {
            self.content.select_store(id);
        }
        // Review's row, scrolled to; an id the store does not list moves nothing.
        if select.is_some_and(|id| {
            self.content
                .selected_store()
                .is_some_and(|row| row.id == id)
        }) {
            self.reveal(cx);
        } else {
            self.updated(cx);
        }
    }

    /// The Open VSX extensions being installed changed.
    pub fn set_installing(&mut self, ids: BTreeSet<String>, cx: &mut Context<Self>) {
        self.content.set_installing(ids);
        self.updated(cx);
    }

    /// Collapses `group`, or shows it again, and has the window saved.
    pub fn toggle_group(&mut self, group: Group, cx: &mut Context<Self>) {
        self.content.toggle_group(group);
        cx.emit(ItemEvent::Changed);
        self.updated(cx);
    }

    /// Collapses exactly `groups` (a saved layout).
    pub fn set_collapsed(&mut self, groups: BTreeSet<Group>, cx: &mut Context<Self>) {
        self.content.set_collapsed(groups);
        self.updated(cx);
    }

    /// The list follows the content's rows; it stays where it was scrolled.
    fn sync_list(&mut self) {
        let top = self.list.logical_scroll_top();
        self.list.reset(self.content.match_count());
        self.list.scroll_to(top);
    }

    /// The rows changed under the person (an install, a setting, another
    /// window): the selection stays on a row, and the list where they left it.
    fn updated(&mut self, cx: &mut Context<Self>) {
        let count = self.content.updates_count();
        if count != self.counted {
            self.counted = count;
            // The tool's tab draws the count.
            cx.emit(ItemEvent::Changed);
        }
        if !self.content.has_selection() {
            self.select_nearest(self.content.selected_index(), 0, false);
        }
        self.sync_list();
        cx.notify();
    }

    /// The person asked for other rows or another selection: it is scrolled
    /// into view.
    fn reveal(&mut self, cx: &mut Context<Self>) {
        self.sync_list();
        self.select_nearest(self.content.selected_index(), 0, true);
        cx.notify();
    }

    /// Selects row `ix`, or the nearest one after it that can be, `delta`
    /// rows away; `scroll` brings it into view.
    fn select_nearest(&mut self, ix: usize, delta: isize, scroll: bool) {
        let content = &self.content;
        let Some(target) = nav::step_selectable(ix, content.match_count(), delta, true, |ix| {
            content.is_selectable(ix)
        }) else {
            return;
        };
        if target != self.content.selected_index() {
            self.content.select(target);
        }
        if scroll {
            // A group's heading stays in sight above its first row.
            if target > 0 && !self.content.is_selectable(target - 1) {
                self.list.scroll_to_reveal_item(target - 1);
            }
            self.list.scroll_to_reveal_item(target);
        }
    }

    /// Narrows the list to what the field holds.
    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.suggestion = 0;
        self.follow_text(window, cx);
        self.reveal(cx);
    }

    /// Takes the field's text, asking Open VSX when it has nothing fresh for
    /// it.
    fn follow_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        // A newer question drops the task of an older one.
        self.pending = self.content.narrow(&text, cx).and_then(|(key, search)| {
            // Out of sight, nothing asks (see `asked`).
            self.asked.then(|| {
                ask_open_vsx(key, search, window, cx, |view: &mut Self, _, cx| {
                    view.updated(cx)
                })
            })
        });
        // The MCP Registry, under `@registry` and `@mcp` with words.
        let ask = self.content.narrow_registry(false, cx);
        if ask.is_some() || self.content.query().registry_words().is_none() {
            // A page being asked is dropped with the question: it may be asked again.
            if self.registry_more.take().is_some() {
                self.content.drop_more_registry();
            }
        }
        self.registry_pending = ask.and_then(|ask| {
            self.asked
                .then(|| ask_registry(ask, window, cx, |view: &mut Self, _, cx| view.updated(cx)))
        });
    }

    /// The view was brought back by its key or a command, which is opening it
    /// again. The list stays where it was left.
    pub fn came_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A view not drawn yet asks when it first is.
        if !self.asked {
            return;
        }
        self.content.opened(window, cx);
        self.follow_text(window, cx);
        self.updated(cx);
    }

    /// The first time the view is in sight: what opening it asks.
    pub fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked {
            return;
        }
        self.asked = true;
        self.content.opened(window, cx);
        self.follow_text(window, cx);
        self.updated(cx);
    }

    /// What a key (↵, ⌘↵, ⌥↵) does on the selected row. In a panel ↵ opens the
    /// extension; in the window it does what the row's button says.
    fn press(&mut self, key: DetailKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout == Layout::Panel && key == DetailKey::Enter {
            match self.content.selected_ref() {
                Some(extension) => self.content.open(extension, false, window, cx),
                // A row that is no extension (Install from VSIX…).
                None => self.act_on_selected(key, window, cx),
            }
            return;
        }
        self.act_on_selected(key, window, cx);
    }

    /// What `key` does on the selected row.
    fn act_on_selected(&mut self, key: DetailKey, window: &mut Window, cx: &mut Context<Self>) {
        let outcome =
            match key {
                DetailKey::Enter => self.content.outcome(false),
                DetailKey::Secondary => self.content.outcome(true),
                // ⌥↵ does nothing on a row that is not a Glint extension.
                DetailKey::Alt => self.content.selected_glint().map(|(id, disabled)| {
                    ExtensionsOutcome::SetDisabled {
                        id,
                        disabled: !disabled,
                    }
                }),
                DetailKey::Menu => None,
            };
        self.act(outcome, window, cx);
    }

    /// Has `outcome` done, as this view does it.
    fn act(
        &mut self,
        outcome: Option<ExtensionsOutcome>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_window = self.layout == Layout::Window;
        match outcome {
            None => {}
            Some(ExtensionsOutcome::NodeGuide) => cx.open_url(dev_tools::NODE_GUIDE),
            // The window's own list leads to Glint's extension.
            Some(ExtensionsOutcome::ShowStore(id)) if in_window => {
                self.set_text("@store ", window, cx);
                self.show_store_row(&id, cx);
            }
            // What the store does shows as it goes, and so does a switch.
            Some(
                outcome @ (ExtensionsOutcome::Store(_)
                | ExtensionsOutcome::ShowStore(_)
                | ExtensionsOutcome::SetDisabled { .. }),
            ) => self.content.act(outcome, window, cx),
            // In a panel there is no active editor in front: the one active
            // last comes to it.
            Some(ExtensionsOutcome::InsertSnippet) if !in_window => {
                self.content
                    .act(ExtensionsOutcome::InsertSnippetInLastEditor, window, cx)
            }
            Some(outcome) => {
                self.content.act(outcome, window, cx);
                if in_window {
                    cx.emit(DismissEvent);
                }
            }
        }
    }

    /// A click on row `ix`.
    fn click(
        &mut self,
        ix: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_search(window, cx);
        if let Some(group) = self.content.heading_group(ix) {
            self.toggle_group(group, cx);
            return;
        }
        if !self.content.is_selectable(ix) {
            return;
        }
        self.content.select(ix);
        cx.notify();
        match self.layout {
            Layout::Panel => match self.content.selected_ref() {
                // A click previews, a double click keeps the page.
                Some(extension) => {
                    let preview = event.click_count() < 2;
                    self.content.open(extension, preview, window, cx);
                }
                None => self.act_on_selected(DetailKey::Enter, window, cx),
            },
            Layout::Window => {
                let key = if glint_ui::primary_modifier(&event.modifiers(), cx) {
                    DetailKey::Secondary
                } else {
                    DetailKey::Enter
                };
                self.act_on_selected(key, window, cx);
            }
        }
    }

    fn move_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.suggestions(cx).len();
        let at = self.suggestion.min(count.saturating_sub(1));
        if let Some(next) = step_round(at, delta.signum(), count) {
            self.suggestion = next;
        } else {
            self.select_nearest(self.content.selected_index(), delta, true);
        }
        cx.notify();
    }

    /// Takes the highlighted suggestion, if any is shown.
    fn take_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let found = self.suggestions(cx);
        let Some(taken) = found.get(self.suggestion.min(found.len().saturating_sub(1))) else {
            return false;
        };
        let text = complete(&self.input.read(cx).value(), taken);
        self.set_text(&text, window, cx);
        true
    }

    /// Esc: the suggestions close, else the text goes; the window closes with
    /// no suggestion to close, a panel never does.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.suggestions(cx).is_empty() {
            self.closed = Some(self.input.read(cx).value().to_string());
            cx.notify();
            cx.stop_propagation();
            return;
        }
        match self.layout {
            Layout::Window => {
                cx.emit(DismissEvent);
                cx.stop_propagation();
            }
            Layout::Panel if !self.input.read(cx).value().is_empty() => {
                self.set_text("", window, cx);
                cx.stop_propagation();
            }
            Layout::Panel => {}
        }
    }

    /// The Filter Extensions menu and Clear Search.
    fn render_actions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let locale = glint_ui::locale(cx);
        let view = cx.entity();
        let filters: [(&'static str, &'static str); 9] = [
            (tr!(locale, "Installed"), "@installed "),
            (tr!(locale, "Enabled"), "@enabled "),
            (tr!(locale, "Disabled", in "extension filter"), "@disabled "),
            (tr!(locale, "Updates"), "@updates "),
            (tr!(locale, "Popular"), "@popular "),
            (tr!(locale, "Glint Store"), "@store "),
            (tr!(locale, "MCP Servers"), "@mcp "),
            ("Open VSX", "@openvsx "),
            ("MCP Registry", "@registry "),
        ];
        let categories = tr!(locale, "Categories");
        let filter = IconMenuButton::new("extensions-filter", IconName::ListFilter)
            .tooltip(tr!(locale, "Filter Extensions"))
            .dropdown_menu(move |mut menu, window, cx| {
                for (label, text) in filters {
                    menu = menu.item(PopupMenuItem::new(label).on_click(take(
                        &view,
                        window,
                        text.into(),
                    )));
                }
                let view = view.clone();
                menu.separator()
                    .submenu(categories, window, cx, move |mut menu, window, _| {
                        for name in CATEGORIES {
                            let text = complete("@", &format!("@category:{}", quoted(name)));
                            menu = menu.item(
                                PopupMenuItem::new(*name).on_click(take(&view, window, text)),
                            );
                        }
                        menu
                    })
            });
        let mut actions = vec![
            div()
                .debug_selector(|| "extensions-filter".into())
                .child(filter)
                .into_any_element(),
        ];
        if !self.input.read(cx).value().is_empty() {
            let clear = IconButton::new("extensions-clear", IconName::X)
                .tooltip(tr!(locale, "Clear Search"))
                .on_click({
                    let view = cx.entity();
                    move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.set_text("", window, cx);
                            this.focus_search(window, cx);
                        })
                    }
                });
            actions.push(
                div()
                    .debug_selector(|| "extensions-clear".into())
                    .child(clear)
                    .into_any_element(),
            );
        }
        actions
    }

    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        // A panel's actions are in its header; the window's beside the field.
        let actions = match self.layout {
            Layout::Window => self.render_actions(cx),
            Layout::Panel => Vec::new(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(sizes::PICKER_INPUT)
            .pl(px(14.))
            .pr(px(8.))
            .border_b_1()
            .border_color(t.border.subtle)
            .child(icon(IconName::Search, px(15.), t.text.muted))
            .child(
                div().flex_1().min_w_0().child(
                    InputGroupInput::new(&self.input)
                        .px_0()
                        .text_size(t.font.ui_size)
                        .text_color(t.text.primary),
                ),
            )
            .children(actions)
    }

    /// The filters under the field while one is typed.
    fn render_suggestions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let found = self.suggestions(cx);
        if found.is_empty() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let highlighted = self.suggestion.min(found.len() - 1);
        Some(
            div()
                .absolute()
                .top_0()
                .left(px(6.))
                .right(px(6.))
                .p(px(4.))
                .flex()
                .flex_col()
                .bg(t.surface.elevated)
                .border_1()
                .border_color(t.border.subtle)
                .rounded(t.radius.lg)
                .shadow(t.shadow.popover.clone())
                .occlude()
                .debug_selector(|| "extensions-suggestions".into())
                .children(found.into_iter().enumerate().map(|(ix, filter)| {
                    div()
                        .id(("extensions-suggestion", ix))
                        .h(sizes::PICKER_ROW)
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .rounded(t.radius.md)
                        .cursor_pointer()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .when(ix == highlighted, |this| this.bg(t.surface.selected))
                        .hover(|s| s.bg(t.surface.hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.suggestion = ix;
                            this.take_suggestion(window, cx);
                            this.focus_search(window, cx);
                        }))
                        .child(filter)
                }))
                .into_any_element(),
        )
    }

    /// Row `ix` with its chrome.
    fn render_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        if ix >= self.content.match_count() {
            return div().into_any_element();
        }
        let t = glint_theme::theme(cx).clone();
        let selectable = self.content.is_selectable(ix);
        let heading = self.content.heading_group(ix).is_some();
        let selected = selectable && ix == self.content.selected_index();
        let selected_hover_bg = selected_hover(&t, t.surface.selected);
        let look = RowLook {
            narrow: self.layout == Layout::Panel && {
                let width = self.width.get();
                width > px(0.) && width < NARROW
            },
            enter_acts: self.layout == Layout::Window,
        };
        let content = self.content.row_element(ix, look, cx);
        let fill = div()
            .id(("extensions-row-fill", ix))
            .w_full()
            .flex()
            .items_center()
            .px(px(8.))
            .rounded(t.radius.md)
            .text_size(t.font.ui_size)
            .overflow_hidden()
            .map(|this| {
                if selectable {
                    this.h(ROW)
                } else if heading {
                    this.h(sizes::PICKER_ROW)
                } else {
                    // A note is a sentence: it wraps.
                    this.min_h(sizes::PICKER_ROW).py(px(3.))
                }
            })
            .map(|this| {
                if selected {
                    this.bg(t.surface.selected)
                        .text_color(t.text.primary)
                        .hover(move |s| s.bg(selected_hover_bg))
                } else if selectable {
                    this.text_color(t.text.secondary)
                        .hover(|s| s.bg(t.surface.hover))
                } else {
                    this
                }
            })
            .child(content);
        div()
            .id(("extensions-row", ix))
            .w_full()
            .px(px(6.))
            .debug_selector(move || format!("extensions-row-{ix}"))
            .child(fill)
            .when(selectable || heading, |this| this.cursor_pointer())
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click(ix, event, window, cx);
            }))
            .test_support()
            .into_any_element()
    }

    /// The window's details of the selected extension, and its hint line.
    fn render_window_foot(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Another row's details start at their top.
        let id = self.content.selected_row_id();
        if id != self.detail_row {
            self.detail_row = id;
            self.detail_scroll.set_offset(Point::default());
        }
        let t = glint_theme::theme(cx).clone();
        let detail = self.content.detail_element(Some(&self.detail_scroll), cx);
        let mut foot = Vec::new();
        if let Some(detail) = detail {
            foot.push(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink(1.)
                    .min_h_0()
                    .max_h(DETAIL_MAX_HEIGHT)
                    .mx(px(6.))
                    .mb(px(6.))
                    .py(px(6.))
                    .rounded(t.radius.md)
                    .bg(t.surface.hover)
                    .debug_selector(|| "extensions-window-detail".into())
                    .child(detail)
                    .into_any_element(),
            );
        }
        foot.push(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .h(sizes::PICKER_FOOTER)
                .px(px(16.))
                .gap(px(14.))
                .overflow_hidden()
                .border_t_1()
                .border_color(t.border.subtle)
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .children(self.content.key_hints().into_iter().map(|hint| {
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .child(Kbd::keystroke(&hint.keystroke))
                        .child(hint.label)
                }))
                .into_any_element(),
        );
        foot
    }
}

/// A menu item's handler putting `text` in the field of `view`.
fn take(
    view: &Entity<ExtensionsList>,
    window: &mut Window,
    text: String,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    window.listener_for(view, move |view: &mut ExtensionsList, _, window, cx| {
        view.set_text(&text, window, cx);
        view.focus_search(window, cx);
    })
}

/// `name` as it follows `@category:`.
fn quoted(name: &str) -> String {
    if name.contains(' ') {
        format!("\"{name}\"")
    } else {
        name.to_string()
    }
}

impl Render for ExtensionsList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.asked {
            // Asking changes what is drawn: after this frame.
            cx.defer_in(window, |this, window, cx| this.ask(window, cx));
        } else if self.refollow {
            self.refollow = false;
            cx.defer_in(window, |this, window, cx| {
                this.follow_text(window, cx);
                this.updated(cx);
            });
        }
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let header = (self.layout == Layout::Panel).then(|| {
            let mut header = ToolHeader::new("extensions-header").title(tr!(locale, "Extensions"));
            for action in self.render_actions(cx) {
                header = header.action(action);
            }
            header
        });
        let rows = list(
            self.list.clone(),
            cx.processor(|this, ix: usize, _, cx| this.render_row(ix, cx)),
        )
        .size_full();
        let foot = match self.layout {
            Layout::Window => self.render_window_foot(cx),
            Layout::Panel => Vec::new(),
        };
        let suggestions = self.render_suggestions(cx);
        let measured = self.width.clone();
        let view = cx.entity_id();
        // The window keeps the popups' keys (⌃N, ⌃P) and `inQuickOpen`.
        let context = match self.layout {
            Layout::Panel => KEY_CONTEXT.to_string(),
            Layout::Window => format!("{KEY_CONTEXT} {}", glint_ui::picker::KEY_CONTEXT),
        };
        div()
            .id("extensions-list")
            .key_context(context.as_str())
            .flex()
            .flex_col()
            .overflow_hidden()
            .relative()
            .font_family(t.font.ui_family.clone())
            .text_color(t.text.secondary)
            .map(|this| match self.layout {
                Layout::Panel => this.size_full(),
                Layout::Window => this
                    .w(WINDOW_WIDTH)
                    .max_w_full()
                    .h(WINDOW_HEIGHT)
                    .flex_shrink(1.)
                    .min_h_0()
                    .bg(t.surface.elevated)
                    .border_1()
                    .border_color(t.border.subtle)
                    .rounded(t.radius.xl)
                    .shadow(t.shadow.popover.clone()),
            })
            // Keys arrive as the search field's own actions while it has focus;
            // take them before the field moves its caret.
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.move_by(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.move_by(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MovePageUp, _, cx| {
                this.move_by(-saturate::<isize>(nav::page_size(PAGE)), cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MovePageDown, _, cx| {
                this.move_by(saturate::<isize>(nav::page_size(PAGE)), cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                cx.stop_propagation();
                if this.take_suggestion(window, cx) {
                    return;
                }
                let key = if action.secondary {
                    DetailKey::Secondary
                } else {
                    DetailKey::Enter
                };
                this.press(key, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                this.escape(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.take_suggestion(window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|_, _: &OutdentInline, _, cx| {
                cx.stop_propagation();
            }))
            // A click anywhere in the view leaves the keyboard in the search
            // field, where its keys are heard.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_search(window, cx);
                    window.prevent_default();
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleExtension, window, cx| {
                this.act_on_selected(DetailKey::Alt, window, cx);
            }))
            .children(header)
            .child(self.render_search(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // The window's list keeps three rows over its details.
                    .when(self.layout == Layout::Window, |this| this.min_h(ROW * 3.))
                    .debug_selector(|| "extensions-list-rows".into())
                    .child(rows)
                    .children(suggestions),
            )
            .children(foot)
            // How wide the view is: the next frame draws its rows for that.
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let width = bounds.size.width;
                        if measured.replace(width) != width {
                            // Deferred: a notification while the window draws
                            // schedules no frame.
                            cx.defer(move |cx| cx.notify(view));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .test_support()
    }
}

/// The Extensions tool: the view in a side panel.
pub struct ExtensionsItem {
    view: Entity<ExtensionsList>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ItemEvent> for ExtensionsItem {}

impl Focusable for ExtensionsItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.focus_handle(cx)
    }
}

impl Render for ExtensionsItem {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.view.clone())
    }
}

impl ExtensionsItem {
    /// The tool around `view`.
    pub fn new(view: Entity<ExtensionsList>, cx: &mut Context<Self>) -> Self {
        let subscriptions =
            vec![cx.subscribe(&view, |_, _, event: &ItemEvent, cx| cx.emit(event.clone()))];
        Self {
            view,
            _subscriptions: subscriptions,
        }
    }

    /// The view it shows.
    pub fn view(&self) -> &Entity<ExtensionsList> {
        &self.view
    }
}

impl TabItem for ExtensionsItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        ToolId::Extensions.name(glint_ui::locale(cx)).into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(ToolId::Extensions.icon())
    }

    fn tool_id(&self) -> Option<ToolId> {
        Some(ToolId::Extensions)
    }

    /// The updates waiting, as VS Code's Extensions icon counts them.
    fn tab_badge(&self, cx: &App) -> Option<SharedString> {
        let count = self.view.read(cx).content.updates_count();
        (count > 0
            && glint_base::config::settings(cx)
                .glint
                .extensions_count_badge)
            .then(|| match count {
                0..1_000 => count.to_string().into(),
                _ => "999+".into(),
            })
    }

    fn serialize(&self, cx: &App) -> Option<SerializedItem> {
        let collapsed: Vec<&str> = self
            .view
            .read(cx)
            .content
            .collapsed()
            .iter()
            .map(|group| group.key())
            .collect();
        Some(SerializedItem::Tool {
            tool: ToolId::Extensions.as_str().into(),
            state: (!collapsed.is_empty()).then(|| serde_json::json!({ "collapsed": collapsed })),
        })
    }

    fn restore_state(&mut self, state: &serde_json::Value, _: &mut Window, cx: &mut Context<Self>) {
        let groups: BTreeSet<Group> = state
            .get("collapsed")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|key| key.as_str().and_then(Group::from_key))
            .collect();
        self.view
            .update(cx, |view, cx| view.set_collapsed(groups, cx));
    }
}

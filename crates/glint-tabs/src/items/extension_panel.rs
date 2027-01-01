//! A native panel contributed by an installed extension. The guest returns
//! values. The view owns focus, menus and question controls. It cannot run
//! a command named by the guest.

mod question;
mod row;
mod top;

use glint_agent::Agent;
use glint_agent_ui::agent::AgentView;
use glint_agent_ui::agent::panel::{Answer, Question};
use glint_base::item::{ItemEvent, TabIcon, TabItem};
use glint_extensions::glint::manifest::{PanelAccess, PanelContribution};
use glint_extensions::glint::panel::{Action, Row, View};
use glint_extensions::glint::permissions::{Said, Sentence};
use glint_kit::button::Button;
use glint_l10n::{Locale, tr};
use glint_tools::{list, ui::SectionHeader};
use glint_ui::{Card, EmptyState, IconName};
use gpui_kit::{
    AnyWindowHandle, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseDownEvent, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};
use question::{Form, Press};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Shared list commands run in the panel, outside the question's text field.
pub const BINDING_CONTEXT: &str = "ExtensionPanel && !Input";

/// Panel commands can also run while the question's field has focus.
pub const KEY_CONTEXT: &str = "ExtensionPanel";

gpui_kit::actions!(
    glint_extension_panel,
    [
        /// Request a new view from the focused extension panel.
        Refresh,
        /// Cancel the focused panel's pending reply before delivery.
        UndoReply,
        /// Open the selected row's native chat or task.
        OpenSource,
    ]
);

/// Bindable actions of the focused panel.
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    vec![
        ("glint.extensions.refreshPanel", Box::new(Refresh)),
        ("glint.extensions.undoPanelReply", Box::new(UndoReply)),
        ("glint.extensions.openPanelSource", Box::new(OpenSource)),
    ]
}

/// Host-owned information accompanying a target in a validated view.
#[derive(Clone)]
pub struct Target {
    /// The host's title, independent of the guest's row label.
    pub title: String,
    /// The agent of a chat. A task has none.
    pub agent: Option<Agent>,
    /// A live, typed question, when the person permitted replies.
    pub question: Option<Question>,
    /// The chat itself, for what Glint draws of it on an open row. The extension gets none of it.
    pub chat: Option<WeakEntity<AgentView>>,
}

/// A reply that was given in a panel and is on its way to the agent.
pub struct Sending {
    /// The window it was given in.
    pub window: AnyWindowHandle,
    /// Whose question it answers.
    pub target: String,
    /// The answers in the words the person sees. Empty when every question was skipped.
    pub answer: String,
    /// Whether there is still time to take it back.
    pub undo: bool,
}

/// Data shared by the views of one panel in the open windows.
#[derive(Default)]
pub struct Content {
    /// The runtime stopped permanently. Reload controls are unavailable.
    pub stopped: bool,
    /// Waiting for the person to grant the listed capabilities.
    pub permissions: Vec<PanelAccess>,
    /// Last successfully validated view.
    pub view: Option<Arc<View>>,
    /// Current native targets, keyed by the ids in the snapshot.
    pub targets: HashMap<String, Target>,
    /// An error when the guest fails or an action is no longer possible.
    pub error: Option<String>,
    /// The replies on their way, the latest at the end, one for a target. Undo and a refusal take
    /// theirs out. One that went stays until another is given: its question can be on the screen a
    /// little longer.
    pub replies: Vec<Sending>,
    /// Increases when targets change. A gesture made in the old view is refused.
    pub revision: u64,
}

impl Content {
    /// The reply on its way to `target`.
    pub fn reply_to(&self, target: &str) -> Option<&Sending> {
        self.replies.iter().find(|reply| reply.target == target)
    }

    /// Whether a reply can still be taken back.
    pub fn can_undo(&self) -> bool {
        self.replies.iter().any(|reply| reply.undo)
    }

    /// The question of a row that the person can answer in the panel, with its target and the
    /// time for Undo.
    fn question<'a>(&'a self, row: &'a Row) -> Option<(&'a str, &'a Question, u64)> {
        let (options, target) = (row.reply.as_ref()?, row.target.as_deref()?);
        let question = self.targets.get(target)?.question.as_ref()?;
        Some((target, question, options.undo_ms))
    }
}

impl EventEmitter<Gesture> for Content {}

/// A gesture made in one window. Only `Event` is sent to the extension.
pub struct Gesture {
    /// The window holding the control.
    pub window: AnyWindowHandle,
    /// Which source snapshot the person saw.
    pub revision: u64,
    /// What the person did.
    pub action: Interaction,
}

/// An operation triggered by a native control. Guest JSON cannot construct one.
pub enum Interaction {
    /// Start using the panel with its declared access.
    Grant,
    /// Refresh or interact with the view.
    Event(Value),
    /// Show an existing source, after checking it again.
    Open(String),
    /// A native question was answered.
    Answer {
        /// The opaque source id.
        target: String,
        /// The original request.
        question: Box<Question>,
        /// The person's choices.
        answers: Vec<Answer>,
        /// The requested time to allow Undo.
        undo_ms: u64,
    },
    /// Withdraw a reply before it is delivered: the one to this target, or the latest.
    Undo(Option<String>),
}

/// A panel can be opened like any tool tab. Each window keeps its own fold
/// and keyboard positions while the extension's data is shared.
pub struct PanelItem {
    descriptor: PanelContribution,
    content: Entity<Content>,
    focus: FocusHandle,
    /// Has the keyboard while the field the person writes in is off the screen. What they type
    /// until it is back runs nothing here.
    aside: FocusHandle,
    /// The Undo button of each reply that can be taken back, by its target.
    undo_buttons: HashMap<String, FocusHandle>,
    scroll: ScrollHandle,
    follow_cursor: bool,
    expanded: Option<String>,
    cursor: Option<String>,
    /// The row under the pointer.
    hovered: Option<String>,
    /// The row with a menu of its corner open: the pointer is on the menu, not on the row.
    menu_of: Option<String>,
    /// The rows as they were drawn last, for the cursor when its own row leaves.
    order: Vec<String>,
    folded: HashMap<String, bool>,
    details: HashSet<(String, usize)>,
    /// What the person has begun to answer, by target, each as long as its request lives.
    forms: HashMap<String, Form>,
    shortcuts_open: bool,
    /// Enter ran the list's command, and the key itself is still to be looked at.
    entering: bool,
    /// The last press did something, so that something else can be under the pointer now. The
    /// second click of a double click was not meant for it.
    settled: bool,
    _watch: Subscription,
}

impl EventEmitter<ItemEvent> for PanelItem {}

impl Focusable for PanelItem {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TabItem for PanelItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        title(&self.descriptor, cx).into()
    }
    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::Blocks)
    }
}

/// The name the manifest gives this panel in the interface language.
pub fn title<'a>(panel: &'a PanelContribution, cx: &App) -> &'a str {
    if glint_ui::locale(cx) == Locale::Ru
        && let Some(name) = &panel.ru
    {
        name
    } else {
        &panel.title
    }
}

impl PanelItem {
    /// A new tab of the named panel.
    pub fn new(
        descriptor: PanelContribution,
        content: Entity<Content>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        glint_ui::escape::register(cx.weak_entity(), window, cx, |this, window, cx| {
            if !this.focus.contains_focused(window, cx) {
                return false;
            }
            this.step_back(window, cx)
        });
        let watch = cx.observe_in(&content, window, |this, data, window, cx| {
            let typing = this.typing(window, cx);
            this.keep_what_is_there(&data, cx);
            this.keep_keyboard(typing, window, cx);
            cx.notify();
        });
        Self {
            descriptor,
            content,
            focus: cx.focus_handle(),
            aside: cx.focus_handle(),
            undo_buttons: HashMap::new(),
            scroll: ScrollHandle::new(),
            follow_cursor: false,
            expanded: None,
            cursor: None,
            hovered: None,
            menu_of: None,
            order: Vec::new(),
            folded: HashMap::new(),
            details: HashSet::new(),
            forms: HashMap::new(),
            shortcuts_open: false,
            entering: false,
            settled: false,
            _watch: watch,
        }
    }

    /// Forgets what this window kept for rows and questions that are gone.
    fn keep_what_is_there(&mut self, data: &Entity<Content>, cx: &mut Context<Self>) {
        let shown = data.read(cx);
        // A draft lives as long as its request, also while the extension shows other rows: a row
        // id can be used again for a different question, a target cannot.
        self.forms.retain(|id, form| {
            let target = shown.targets.get(id);
            let question = target.and_then(|target| target.question.as_ref());
            question.is_some_and(|question| form.answers(question))
        });
        if let Some(view) = &shown.view {
            let rows = || view.sections.iter().flat_map(|section| &section.rows);
            let has = |id: &str| rows().any(|row| row.id == id);
            for (target, question, undo_ms) in rows().filter_map(|row| shown.question(row)) {
                let form = self.forms.get_mut(target);
                if let Some(form) = form.filter(|form| form.answers(question)) {
                    form.set_undo_ms(undo_ms)
                }
            }
            self.expanded = self.expanded.take().filter(|id| has(id));
            self.cursor = self.cursor.take().and_then(|id| {
                if has(&id) {
                    return Some(id);
                }
                // The row that took its place, or the last one when it was the last.
                let at = self.order.iter().position(|row| *row == id)?;
                let mut near = self.order[at..].iter().chain(self.order[..at].iter().rev());
                near.find(|row| has(row)).cloned()
            });
            // A row that leaves takes the pointer's leaving with it.
            self.hovered = self.hovered.take().filter(|id| has(id));
            self.menu_of = self.menu_of.take().filter(|id| has(id));
            self.folded
                .retain(|id, _| view.sections.iter().any(|section| section.id == *id));
            self.details.retain(|(id, _)| has(id));
        } else if shown.targets.is_empty() {
            self.expanded = None;
            self.cursor = None;
        }
    }

    /// The registered command id.
    pub fn id(&self) -> &str {
        &self.descriptor.id
    }
    /// The extension's current view.
    pub fn view(&self, cx: &App) -> Option<Arc<View>> {
        self.content.read(cx).view.clone()
    }
    /// The last problem the panel displays.
    pub fn error<'a>(&self, cx: &'a App) -> Option<&'a str> {
        self.content.read(cx).error.as_deref()
    }
    /// The shared data this tab is attached to.
    pub fn content(&self) -> &Entity<Content> {
        &self.content
    }

    fn current_source(&self, cx: &App) -> Option<String> {
        self.current_row(&*self.view(cx)?)?.target.clone()
    }

    /// The row under the cursor, unless its section is folded.
    fn current_row<'a>(&self, view: &'a View) -> Option<&'a Row> {
        let selected = self.cursor.as_ref()?;
        let mut rows = self.visible_rows(view).into_iter();
        rows.find(|row| row.id == *selected)
    }

    /// The row that is open and on the screen.
    fn open_row<'a>(&self, view: &'a View) -> Option<&'a Row> {
        let open = self.expanded.as_ref()?;
        let mut rows = self.visible_rows(view).into_iter();
        rows.find(|row| row.id == *open)
    }

    /// Only offer the focused panel's commands that can run now.
    pub fn offers(&self, id: &str, cx: &App) -> bool {
        let data = self.content.read(cx);
        if data.stopped || !data.permissions.is_empty() {
            return false;
        }
        match id {
            "glint.extensions.refreshPanel" => true,
            "glint.extensions.undoPanelReply" => data.can_undo(),
            "glint.extensions.openPanelSource" => self.current_source(cx).is_some(),
            _ => false,
        }
    }

    fn send(&mut self, action: Interaction, window: &Window, cx: &mut App) {
        self.settled = true;
        let window = window.window_handle();
        self.content.update(cx, |content, cx| {
            cx.emit(Gesture {
                window,
                revision: content.revision,
                action,
            })
        });
    }
    fn event(&mut self, event: Value, window: &Window, cx: &mut App) {
        self.send(Interaction::Event(event), window, cx)
    }

    /// The target of the form that is on the screen: of the open row, while its reply is not on
    /// its way.
    fn drawn_form(&self, cx: &App) -> Option<String> {
        let content = self.content.read(cx);
        let row = self.open_row(content.view.as_ref()?)?;
        let (target, ..) = content.question(row)?;
        let answered = content.reply_to(target).is_some();
        (!answered).then(|| target.to_owned())
    }

    /// The target of the question the person answers with the keyboard now.
    fn typing(&self, window: &Window, cx: &App) -> Option<String> {
        let mut forms = self.forms.iter();
        let (target, _) = forms.find(|(_, form)| form.has_keyboard(window, cx))?;
        Some(target.clone())
    }

    /// Whether the keys are the list's: neither a field nor a button of the panel has them.
    fn at_list(&self, window: &Window) -> bool {
        self.focus.is_focused(window) || self.forms.values().any(|form| form.is_focused(window))
    }

    /// Looks after the keyboard when the field that had it (`typing`) leaves the screen, and when
    /// it is back: a reply waits for Undo, the extension draws anew, a section is folded.
    fn keep_keyboard(
        &mut self,
        typing: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = window.window_handle();
        let content = self.content.read(cx);
        let can_undo = |target: &str| content.reply_to(target).is_some_and(|reply| reply.undo);
        // The button goes with the time for Undo, also when it was pressed from the keyboard.
        let mut left_button = false;
        self.undo_buttons.retain(|target, button| {
            let stays = can_undo(target);
            left_button |= !stays && button.is_focused(window);
            stays
        });
        for reply in content.replies.iter().filter(|reply| reply.undo) {
            let button = self.undo_buttons.entry(reply.target.clone());
            button.or_insert_with(|| cx.focus_handle());
        }
        if left_button {
            window.focus(&self.focus, cx);
        }
        let drawn = self.drawn_form(cx);
        let content = self.content.read(cx);
        if let Some(target) = typing.filter(|target| drawn.as_ref() != Some(target)) {
            // The person's own answer went, and the panel's keys go on with the list. After one
            // from elsewhere the rest of their sentence would run the actions of its rows.
            let reply = content.reply_to(&target);
            let own = reply.is_some_and(|reply| reply.window == here);
            if let Some(form) = self.forms.get_mut(&target) {
                form.leave();
            }
            window.focus(if own { &self.focus } else { &self.aside }, cx);
            return;
        }
        let Some(form) = drawn.and_then(|target| self.forms.get_mut(&target)) else {
            return;
        };
        if form.is_away() {
            let field = form.come_back();
            if !self.focus.is_focused(window) && !self.aside.is_focused(window) {
                return;
            }
            match field {
                Some(field) => field.update(cx, |field, cx| field.focus(window, cx)),
                None => window.focus(&self.focus, cx),
            }
        }
    }

    /// Open a row by its stable key, as a click does.
    pub fn reveal(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.cursor = Some(id.clone());
        let show = self.expanded.as_ref() != Some(&id);
        self.expanded = show.then_some(id.clone());
        // The person is somewhere else now: a form that comes back leaves them there.
        for form in self.forms.values_mut() {
            form.let_go()
        }
        self.event(
            json!({"type":if show{"expand"}else{"collapse"},"id":id}),
            window,
            cx,
        );
        cx.notify();
    }

    fn visible_rows<'a>(&self, view: &'a View) -> Vec<&'a Row> {
        view.sections
            .iter()
            .filter(|s| !self.folded.get(&s.id).copied().unwrap_or(s.collapsed))
            .flat_map(|s| &s.rows)
            .collect()
    }

    fn move_cursor(
        &mut self,
        step: isize,
        from_end: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.at_list(window) {
            cx.propagate();
            return;
        }
        let Some(view) = self.view(cx) else { return };
        let rows = self.visible_rows(&view);
        let current = self
            .cursor
            .as_ref()
            .filter(|_| !from_end)
            .and_then(|wanted| rows.iter().position(|row| row.id == *wanted));
        if let Some(index) = list::step(current, step, rows.len()) {
            self.cursor = Some(rows[index].id.clone());
            self.follow_cursor = true;
            cx.notify();
        }
    }

    /// Opens the row under the cursor, or with `toggle` closes it when it is open.
    fn expand(&mut self, toggle: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.at_list(window) {
            cx.propagate();
            return;
        }
        let Some(view) = self.view(cx) else { return };
        if let Some(row) = self.current_row(&view)
            && (toggle || self.expanded.as_ref() != Some(&row.id))
        {
            self.follow_cursor = true;
            self.reveal(row.id.clone(), window, cx);
        }
    }

    /// The list's command for Enter. It does not say whether the key is held, and a held Enter
    /// would answer one question after another: the key's own event, right after it, says that.
    fn on_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.propagate();
        if !self.at_list(window) {
            return;
        }
        self.entering = true;
        cx.defer_in(window, |this, window, cx| {
            // Run from elsewhere than the keyboard, the command has no key after it.
            if std::mem::take(&mut this.entering) {
                this.enter(window, cx)
            }
        });
    }

    /// Enter on the row under the cursor: the answer it offers, or what a click does.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.view(cx) else { return };
        let Some(row) = self.current_row(&view) else {
            return;
        };
        let content = self.content.read(cx);
        // One Enter too many after an answer does nothing: it must not close what Undo gives back.
        let target = row.target.as_deref();
        if target.is_some_and(|target| content.reply_to(target).is_some()) {
            return;
        }
        if self.expanded.as_ref() != Some(&row.id) {
            match self.quick_reply(row, cx) {
                Some(reply) => self.send(reply.interaction(), window, cx),
                None => self.expand(true, window, cx),
            }
            return;
        }
        let target = self.drawn_form(cx);
        let form = target.as_ref().and_then(|target| self.forms.get(target));
        match (form.and_then(|form| form.enter(cx)), target) {
            (Some(press), Some(target)) => self.press(&target, press, window, cx),
            _ => self.expand(true, window, cx),
        }
    }

    /// Escape: from the field to the choices, and then out of the open row.
    fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut forms = self.forms.values_mut();
        if forms.any(|form| form.stop_writing(window, cx)) {
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        self.collapse(window, cx)
    }

    fn collapse(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.expanded.clone() else {
            return false;
        };
        let cursor = self.cursor.clone();
        self.reveal(id, window, cx);
        self.cursor = cursor;
        true
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.content.read(cx).can_undo() {
            self.send(Interaction::Undo(None), window, cx);
        } else {
            // Another ⌘Z further out can have something to take back.
            cx.propagate()
        }
    }

    fn open_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.current_source(cx) {
            self.send(Interaction::Open(id), window, cx);
        }
    }

    fn keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.entering) {
            cx.stop_propagation();
            if !event.is_held {
                self.enter(window, cx)
            }
            return;
        }
        // Keys of an input, menu or question belong to that control.
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        let key = match event.keystroke.key.as_str() {
            "/" if modifiers.shift => "?",
            key => key,
        };
        if (modifiers.shift && key != "?") || (event.is_held && !matches!(key, "j" | "k")) {
            return;
        }
        if let Ok(number @ 1..=9) = key.parse::<usize>() {
            if self.choose(number - 1, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if !self.at_list(window) {
            return;
        }
        let Some(view) = self.view(cx) else { return };
        match key {
            "j" => self.move_cursor(1, false, window, cx),
            "k" => self.move_cursor(-1, false, window, cx),
            _ => {
                if let Some(event) = self.extension_key(&view, key) {
                    self.event(event, window, cx)
                } else if has_key(&view, key) {
                    // The letter is another row's. It does not mean something else on this one.
                    return;
                } else {
                    match key {
                        "c" => self.open_source(window, cx),
                        "?" => self.show_shortcuts(!self.shortcuts_open, cx),
                        _ => return,
                    }
                }
            }
        }
        cx.stop_propagation();
    }

    /// The number of a choice, on the open row that the cursor is on.
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.drawn_form(cx) else {
            return false;
        };
        let form = self.forms.get(&target);
        let in_form = form.is_some_and(|form| form.takes_numbers(window, cx));
        let on_row = self.at_list(window) && self.cursor == self.expanded;
        if !in_form && !on_row {
            return false;
        }
        self.press(&target, Press::Choice(index), window, cx);
        true
    }

    /// What the extension gets for `key`: of the row under the cursor first, then of the panel.
    fn extension_key(&self, view: &View, key: &str) -> Option<Value> {
        let row = self.current_row(view);
        let of_row = row.and_then(|row| pressed(&row.actions, &row.id, key));
        of_row.or_else(|| pressed(&view.actions, "", key))
    }
}

/// Whether `key` is the letter an extension gave to something.
fn is(letter: Option<char>, key: &str) -> bool {
    letter.is_some_and(|letter| key.eq_ignore_ascii_case(letter.encode_utf8(&mut [0; 4])))
}

/// The event of the action, or of the choice in an action's menu, that has `key`.
fn pressed(actions: &[Action], owner: &str, key: &str) -> Option<Value> {
    actions.iter().find_map(|action| {
        let event = json!({"type":"action","owner":owner,"id":action.id});
        if action.options.is_empty() {
            return is(action.key, key).then_some(event);
        }
        let mut options = action.options.iter();
        let option = options.find(|option| is(option.key, key))?;
        Some(with_option(event, &option.id))
    })
}

/// The event of an action's menu, with what was chosen in it.
fn with_option(mut event: Value, option: &str) -> Value {
    event["option"] = json!(option);
    event
}

/// Whether the extension uses `key` anywhere in this view.
fn has_key(view: &View, key: &str) -> bool {
    let rows = view.sections.iter().flat_map(|section| &section.rows);
    rows.map(|row| &row.actions)
        .chain([&view.actions])
        .any(|actions| pressed(actions, "", key).is_some())
}

impl Render for PanelItem {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = glint_ui::locale(cx);
        let t = glint_theme::theme(cx).clone();
        let name = title(&self.descriptor, cx).to_owned();
        let mut root = div()
            .id("extension-panel")
            .size_full()
            .min_w_0()
            .min_h_0()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &OpenSource, window, cx| this.open_source(window, cx)))
            .on_action(cx.listener(|this, _: &Refresh, window, cx| {
                if this.offers("glint.extensions.refreshPanel", cx) {
                    this.event(json!({"type":"refresh"}), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &UndoReply, window, cx| this.undo(window, cx)))
            .on_action(
                cx.listener(|this, _: &list::SelectNext, w, cx| this.move_cursor(1, false, w, cx)),
            )
            .on_action(cx.listener(|this, _: &list::SelectPrevious, w, cx| {
                this.move_cursor(-1, false, w, cx)
            }))
            .on_action(cx.listener(|this, _: &list::SelectPageDown, w, cx| {
                this.move_cursor(list::PAGE, false, w, cx)
            }))
            .on_action(cx.listener(|this, _: &list::SelectPageUp, w, cx| {
                this.move_cursor(-list::PAGE, false, w, cx)
            }))
            .on_action(
                cx.listener(|this, _: &list::SelectFirst, w, cx| this.move_cursor(1, true, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectLast, w, cx| this.move_cursor(-1, true, w, cx)),
            )
            .on_action(cx.listener(|this, _: &list::OpenSelected, w, cx| this.on_enter(w, cx)))
            .on_action(
                cx.listener(|this, _: &list::PreviewSelected, w, cx| this.expand(true, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::ExpandSelected, w, cx| this.expand(false, w, cx)),
            )
            .on_action(cx.listener(|this, _: &list::CollapseSelected, w, cx| {
                if !this.at_list(w) || !this.collapse(w, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &list::Cancel, w, cx| {
                if !this.step_back(w, cx) {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(Self::keys))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                if event.click_count > 1 && this.settled {
                    cx.stop_propagation();
                } else {
                    this.settled = false;
                }
            }))
            .child(div().track_focus(&self.aside))
            .flex()
            .flex_col()
            .text_size(t.font.ui_size)
            .text_color(t.text.primary);
        let body = div()
            .id("extension-panel-body")
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .px(px(6.))
            .pb(px(8.));
        let content = self.content.read(cx);
        if !content.permissions.is_empty() {
            let issuer = self
                .id()
                .split_once('.')
                .map_or(self.id(), |(id, _)| id)
                .to_owned();
            let label = tr!(locale, "Extension {id}", id = issuer);
            let grant = Card::new("panel-permissions")
                .title(
                    glint_ui::icon(IconName::Blocks, px(14.), t.text.secondary),
                    SharedString::from(name),
                )
                .child(
                    div()
                        .debug_selector(move || format!("extension-panel-source-{issuer}"))
                        .text_color(t.text.secondary)
                        .child(label),
                )
                .children(content.permissions.iter().map(|right| {
                    let line = Sentence {
                        identity: String::new(),
                        said: Said::PanelAccess(*right),
                    }
                    .text(locale);
                    div().child(SharedString::from(line))
                }))
                .actions([Button::new("extension-panel-grant")
                    .label(tr!(locale, "Allow panel access"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.send(Interaction::Grant, window, cx)
                    }))]);
            return root.child(body.pt_2().child(grant)).into_any_element();
        }
        let (view, error) = (content.view.clone(), content.error.clone());
        root = root.child(self.header(view.as_deref(), &name, cx));
        let has_error = error.is_some();
        let mut before = Vec::new();
        if let Some(error) = error {
            before.push(
                div()
                    .p_2()
                    .child(
                        Card::new("panel-error")
                            .tinted(t.status.error)
                            .child(SharedString::from(error)),
                    )
                    .into_any_element(),
            );
        }
        let Some(view) = view else {
            if !has_error {
                before.push(
                    EmptyState::new(tr!(locale, "Loading…"))
                        .content(
                            div()
                                .w_full()
                                .flex()
                                .justify_center()
                                .child(glint_ui::spinner(px(16.), t.text.secondary, cx)),
                        )
                        .into_any_element(),
                );
            }
            return root.child(body.children(before)).into_any_element();
        };
        let rows = self.visible_rows(&view);
        self.order = rows.iter().map(|row| row.id.clone()).collect();
        before.extend(self.replies_out_of_sight(&rows, cx));
        if !view.filters.is_empty() {
            before.push(self.filters(&view.filters, cx));
        }
        if !view.actions.is_empty() {
            before.push(self.actions(&view.actions, "", cx));
        }
        if view.sections.is_empty() {
            let text = if view.empty.is_empty() {
                tr!(locale, "Nothing to show").to_string()
            } else {
                view.empty.clone()
            };
            before.push(
                EmptyState::new(text)
                    .description(tr!(locale, "Refresh the panel or change its filters."))
                    .into_any_element(),
            );
        }
        // Track the actual children, including headers and expanded cards.
        // Row numbers alone do not describe a scroll position in this list.
        let follow = std::mem::take(&mut self.follow_cursor);
        let mut list = before;
        for section in &view.sections {
            let key = section.id.clone();
            let folded = self.folded.get(&key).copied().unwrap_or(section.collapsed);
            let count = section
                .count
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(section.rows.len());
            list.push(
                SectionHeader::new(
                    SharedString::from(format!("panel-section-{key}")),
                    section.title.clone(),
                )
                .when_some(section.tone, |header, tone| {
                    header.leading(row::dot(tone, cx))
                })
                .count(count)
                .collapsed(folded)
                .on_toggle(cx.listener(move |this, _, window, cx| {
                    let typing = this.typing(window, cx);
                    this.folded.insert(key.clone(), !folded);
                    this.keep_keyboard(typing, window, cx);
                    this.event(json!({"type":"section","id":key,"open":folded}), window, cx);
                    cx.notify();
                }))
                .into_any_element(),
            );
            if folded {
                continue;
            }
            for row in &section.rows {
                let selected = follow && self.cursor.as_ref() == Some(&row.id);
                let open = self.expanded.as_ref() == Some(&row.id);
                if selected && open {
                    self.scroll.scroll_to_top_of_item(list.len());
                } else if selected {
                    self.scroll.scroll_to_item(list.len());
                }
                list.push(if open {
                    self.open(row, window, cx)
                } else {
                    self.row(row, window, cx).into_any_element()
                });
            }
            if !section.actions.is_empty() {
                list.push(self.actions(&section.actions, &section.id, cx));
            }
        }
        root.child(body.children(list)).into_any_element()
    }
}

//! A native panel contributed by an installed extension. The guest returns
//! values. The view owns focus, menus and question controls. It cannot run
//! a command named by the guest.

mod question;

use glint_agent::Agent;
use glint_agent_ui::agent::panel::{Answer, Question};
use glint_base::item::{ItemEvent, TabIcon, TabItem};
use glint_extensions::glint::manifest::{PanelAccess, PanelContribution};
use glint_extensions::glint::panel::{Action, Row, Tag, Tone, View};
use glint_extensions::glint::permissions::{Said, Sentence};
use glint_kit::badge::Badge;
use glint_kit::button::Button;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::PopupMenuItem;
use glint_kit::toggle_group::{ToggleGroup, ToggleGroupItem};
use glint_l10n::{Locale, tr};
use glint_tools::{list, ui::SectionHeader};
use glint_ui::{Card, EmptyState, IconButton, IconName, Says as _, ToolHeader, ToolRow};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use question::Form;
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
    /// A send that can still be cancelled, with the real source name.
    pub undo: Option<String>,
    /// The last reply on its way, by the window it was given in and its target. Undo and a
    /// refusal take it back.
    pub sent: Option<(AnyWindowHandle, String)>,
    /// Increases when targets change. A gesture made in the old view is refused.
    pub revision: u64,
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
    /// Withdraw a send before it is delivered.
    Undo,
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
    undo_button: FocusHandle,
    scroll: ScrollHandle,
    follow_cursor: bool,
    expanded: Option<String>,
    cursor: Option<String>,
    folded: HashMap<String, bool>,
    details: HashSet<(String, usize)>,
    form: Option<Form>,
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
            this.collapse(window, cx)
        });
        let watch = cx.observe_in(&content, window, |this, data, window, cx| {
            let typing = this.typing(window, cx);
            let shown = data.read(cx);
            if let Some(view) = &shown.view {
                let has = |id: &str| {
                    view.sections
                        .iter()
                        .flat_map(|s| &s.rows)
                        .any(|r| r.id == id)
                };
                this.expanded = this.expanded.take().filter(|id| has(id));
                this.cursor = this.cursor.take().filter(|id| has(id));
                // Keep a draft only as long as the same reply form exists.
                // A filter or a different question may reuse a row id.
                this.form = this.form.take().filter(|form| {
                    view.sections.iter().flat_map(|s| &s.rows).any(|row| {
                        let (Some(options), Some(id)) = (&row.reply, &row.target) else {
                            return false;
                        };
                        this.expanded.as_ref() == Some(&row.id)
                            && shown
                                .targets
                                .get(id)
                                .and_then(|t| t.question.as_ref())
                                .is_some_and(|q| form.matches(id, q, options.undo_ms))
                    })
                });
                this.folded
                    .retain(|id, _| view.sections.iter().any(|s| s.id == *id));
                this.details.retain(|(id, _)| has(id));
            } else if shown.targets.is_empty() {
                this.form = None;
                this.expanded = None;
                this.cursor = None;
            } else {
                this.form = this.form.take().filter(|f| f.still_current(&shown.targets));
            }
            this.keep_keyboard(typing, window, cx);
            cx.notify();
        });
        Self {
            descriptor,
            content,
            focus: cx.focus_handle(),
            aside: cx.focus_handle(),
            undo_button: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            follow_cursor: false,
            expanded: None,
            cursor: None,
            folded: HashMap::new(),
            details: HashSet::new(),
            form: None,
            _watch: watch,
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
        let view = self.view(cx)?;
        let selected = self.cursor.as_ref()?;
        self.visible_rows(&view)
            .into_iter()
            .find(|row| row.id == *selected)?
            .target
            .clone()
    }

    /// Only offer the focused panel's commands that can run now.
    pub fn offers(&self, id: &str, cx: &App) -> bool {
        let data = self.content.read(cx);
        if data.stopped || !data.permissions.is_empty() {
            return false;
        }
        match id {
            "glint.extensions.refreshPanel" => true,
            "glint.extensions.undoPanelReply" => data.undo.is_some(),
            "glint.extensions.openPanelSource" => self.current_source(cx).is_some(),
            _ => false,
        }
    }

    fn send(&self, action: Interaction, window: &Window, cx: &mut App) {
        let window = window.window_handle();
        self.content.update(cx, |content, cx| {
            cx.emit(Gesture {
                window,
                revision: content.revision,
                action,
            })
        });
    }
    fn event(&self, event: Value, window: &Window, cx: &mut App) {
        self.send(Interaction::Event(event), window, cx)
    }

    /// The target of the question the person answers with the keyboard now.
    fn typing(&self, window: &Window, cx: &App) -> Option<String> {
        let form = self.form.as_ref()?;
        form.has_keyboard(window, cx)
            .then(|| form.target().to_owned())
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
        // The button goes with the time for Undo, also when it was pressed from the keyboard.
        if self.content.read(cx).undo.is_none() && self.undo_button.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        let content = self.content.read(cx);
        let sent = content.sent.clone().filter(|(window, _)| *window == here);
        let sent_here = |target: &str| sent.as_ref().is_some_and(|(_, sent)| sent == target);
        let drawn = content.undo.is_none()
            && content.view.as_ref().is_some_and(|view| {
                let mut rows = self.visible_rows(view).into_iter();
                rows.any(|row| self.expanded.as_ref() == Some(&row.id))
            });
        let Some(form) = &mut self.form else {
            // The person's own answer went, and the panel's keys go on with the list. After one
            // from elsewhere the rest of their sentence would run the actions of its rows.
            if typing.is_some_and(|target| sent_here(&target)) {
                window.focus(&self.focus, cx);
            }
            return;
        };
        let own = sent_here(form.target());
        if !drawn {
            if typing.is_some() {
                form.leave(window, cx);
                window.focus(if own { &self.focus } else { &self.aside }, cx);
            }
        } else if !own && form.is_away() {
            let waits = self.focus.is_focused(window) || self.aside.is_focused(window);
            form.come_back(waits, window, cx);
        }
    }

    /// Open a row by its stable key, as a click does.
    pub fn reveal(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.cursor = Some(id.clone());
        let show = self.expanded.as_ref() != Some(&id);
        self.expanded = show.then_some(id.clone());
        self.form = None;
        self.event(
            json!({"type":if show{"expand"}else{"collapse"},"id":id}),
            window,
            cx,
        );
        cx.notify();
    }

    fn action(&self, action: &Action, owner: &str, cx: &mut Context<Self>) -> AnyElement {
        let name = if owner.is_empty() {
            SharedString::from(format!("extension-action--{}", action.id))
        } else {
            SharedString::from(format!(
                "extension-action-{}-{owner}-{}",
                owner.len(),
                action.id
            ))
        };
        let send = json!({"type":"action","owner":owner,"id":action.id});
        let button = Button::new(name)
            .small()
            .outline()
            .label(action.label.clone());
        if action.options.is_empty() {
            button
                .on_click(
                    cx.listener(move |this, _, window, cx| this.event(send.clone(), window, cx)),
                )
                .into_any_element()
        } else {
            let options = action.options.clone();
            let view = cx.weak_entity();
            button
                .dropdown_menu(move |mut menu, _, _| {
                    for option in &options {
                        let mut payload = send.clone();
                        payload["option"] = json!(option.id);
                        let target = view.clone();
                        menu = menu.item(PopupMenuItem::new(option.label.clone()).on_click(
                            move |_, window, cx| {
                                target
                                    .update(cx, |item, cx| item.event(payload.clone(), window, cx))
                                    .ok();
                            },
                        ));
                    }
                    menu
                })
                .into_any_element()
        }
    }

    fn actions(&self, list: &[Action], owner: &str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .p_1()
            .children(list.iter().map(|a| self.action(a, owner, cx)))
            .into_any_element()
    }

    fn badge(label: &Tag, cx: &App) -> Badge {
        let t = glint_theme::theme(cx);
        let badge = Badge::new();
        let badge = match label.tone {
            Tone::Neutral => badge.secondary(),
            Tone::Warning => badge.tint(t.status.warning),
            Tone::Danger => badge.danger(),
            Tone::Success => badge.tint(t.status.success),
        };
        badge.child(SharedString::from(label.text.clone()))
    }

    fn row(&self, row: &Row, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = glint_theme::theme(cx);
        let agent = row
            .target
            .as_ref()
            .and_then(|id| self.content.read(cx).targets.get(id))
            .and_then(|target| target.agent);
        let mark = match agent {
            Some(agent) => glint_tools::agents::mark(agent, px(18.), cx),
            None => {
                glint_ui::icon(IconName::ListTodo, px(14.), t.text.secondary).into_any_element()
            }
        };
        let id = row.id.clone();
        let selector = format!("extension-row-{id}");
        ToolRow::new(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .mark(mark)
            .selected(self.expanded.as_ref() == Some(&id) || self.cursor.as_ref() == Some(&id))
            .title(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(row.title.clone())),
            )
            .when(!row.detail.is_empty(), |it| {
                it.second(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(row.detail.clone())),
                )
            })
            .when_some(row.badge.as_ref(), |it, tag| {
                let badge = Self::badge(tag, cx);
                if tag.tooltip.is_empty() {
                    it.end(badge)
                } else {
                    it.end(
                        div()
                            .id(SharedString::from(format!("panel-badge-{}", row.id)))
                            .says(tag.tooltip.clone())
                            .child(badge),
                    )
                }
            })
            .when(!row.meta.is_empty(), |it| {
                it.end(
                    div()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(SharedString::from(row.meta.clone())),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| this.reveal(id.clone(), window, cx)))
    }
    fn card(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let mut card = Card::new(SharedString::from(format!("extension-details-{}", row.id)));
        if !row.body.is_empty() {
            card = card.child(SharedString::from(row.body.clone()));
        }
        let mut buttons = Vec::new();
        if let Some(id) = row.target.as_ref()
            && let Some(target) = self.content.read(cx).targets.get(id).cloned()
        {
            let open = id.clone();
            card = card.title(
                glint_ui::icon(
                    IconName::Blocks,
                    px(14.),
                    glint_theme::theme(cx).text.secondary,
                ),
                SharedString::from(target.title),
            );
            let label = if target.agent.is_some() {
                tr!(locale, "Open Chat")
            } else {
                tr!(locale, "Open Task")
            };
            buttons.push(
                Button::new("extension-panel-open")
                    .debug_selector(|| "extension-panel-open".into())
                    .outline()
                    .small()
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.send(Interaction::Open(open.clone()), window, cx)
                    }))
                    .into_any_element(),
            );
            if let Some(options) = &row.reply
                && let Some(question) = target.question
                && self.content.read(cx).undo.is_none()
            {
                if self
                    .form
                    .as_ref()
                    .is_none_or(|form| !form.matches(id, &question, options.undo_ms))
                {
                    self.form = Form::new(id.clone(), question, options.undo_ms, window, cx);
                }
                if let Some(form) = &self.form {
                    card = card.child(form.draw(cx));
                }
            }
        }
        for (i, detail) in row.details.iter().enumerate() {
            let key = (row.id.clone(), i);
            let shown = self.details.contains(&key);
            card = card.child(
                SectionHeader::new(("extension-detail", i), detail.title.clone())
                    .collapsed(!shown)
                    .on_toggle(cx.listener(move |this, _, _, cx| {
                        if !this.details.remove(&key) {
                            this.details.insert(key.clone());
                        }
                        cx.notify();
                    })),
            );
            if shown {
                card = card.child(SharedString::from(detail.text.clone()));
            }
        }
        buttons.extend(row.actions.iter().map(|a| self.action(a, &row.id, cx)));
        div()
            .px_1()
            .py_1()
            .child(card.actions(buttons))
            .into_any_element()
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
        if !self.focus.is_focused(window) {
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

    fn expand(&mut self, toggle: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        // One Enter too many after an answer, or a held one, must not drop what Undo gives back.
        let sent = self.content.read(cx).sent.as_ref();
        let answered = self
            .form
            .as_ref()
            .is_some_and(|form| sent.is_some_and(|(_, target)| target == form.target()));
        if let Some(id) = self.cursor.clone()
            && ((toggle && !answered) || self.expanded.as_ref() != Some(&id))
            && self
                .view(cx)
                .is_some_and(|view| self.visible_rows(&view).iter().any(|row| row.id == id))
        {
            self.follow_cursor = true;
            self.reveal(id, window, cx);
        }
    }

    fn collapse(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.expanded.take() else {
            return false;
        };
        self.form = None;
        window.focus(&self.focus, cx);
        self.event(json!({"type":"collapse","id":id}), window, cx);
        cx.notify();
        true
    }

    fn keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys of an input, menu or question belong to that control.
        let modifiers = event.keystroke.modifiers;
        if !self.focus.is_focused(window)
            || modifiers.control
            || modifiers.alt
            || modifiers.platform
            || modifiers.function
        {
            return;
        }
        let Some(view) = self.view(cx) else { return };
        let key = match event.keystroke.key.as_str() {
            "/" if modifiers.shift => "?",
            key => key,
        };
        if (modifiers.shift && key != "?") || (event.is_held && !matches!(key, "j" | "k")) {
            return;
        }
        match key {
            "j" => self.move_cursor(1, false, window, cx),
            "k" => self.move_cursor(-1, false, window, cx),
            _ => {
                let row = self
                    .visible_rows(&view)
                    .into_iter()
                    .find(|r| self.cursor.as_ref() == Some(&r.id));
                let matched = |a: &&Action| {
                    a.options.is_empty()
                        && a.key
                            .is_some_and(|ch| key.eq_ignore_ascii_case(&ch.to_string()))
                };
                let hit = row
                    .and_then(|r| r.actions.iter().find(matched).map(|a| (r.id.as_str(), a)))
                    .or_else(|| view.actions.iter().find(matched).map(|a| ("", a)));
                let Some((owner, action)) = hit else { return };
                self.event(
                    json!({"type":"action","owner":owner,"id":action.id}),
                    window,
                    cx,
                )
            }
        }
        cx.stop_propagation();
    }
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
            .on_action(cx.listener(|this, _: &OpenSource, window, cx| {
                if let Some(id) = this.current_source(cx) {
                    this.send(Interaction::Open(id), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Refresh, window, cx| {
                if this.offers("glint.extensions.refreshPanel", cx) {
                    this.event(json!({"type":"refresh"}), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &UndoReply, window, cx| {
                if this.content.read(cx).undo.is_some() {
                    this.send(Interaction::Undo, window, cx);
                }
            }))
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
            .on_action(cx.listener(|this, _: &list::OpenSelected, w, cx| this.expand(true, w, cx)))
            .on_action(
                cx.listener(|this, _: &list::PreviewSelected, w, cx| this.expand(true, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::ExpandSelected, w, cx| this.expand(false, w, cx)),
            )
            .on_action(cx.listener(|this, _: &list::CollapseSelected, w, cx| {
                if !this.focus.is_focused(w) || !this.collapse(w, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &list::Cancel, w, cx| {
                if !this.collapse(w, cx) {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(Self::keys))
            .child(div().track_focus(&self.aside))
            .flex()
            .flex_col()
            .text_size(t.font.ui_size)
            .text_color(t.text.primary);
        let mut body = div()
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
        let view = content.view.clone();
        let retry =
            IconButton::new("extension-panel-refresh", IconName::RefreshCw)
                .tooltip(tr!(locale, "Refresh"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.event(json!({"type":"refresh"}), window, cx)
                }));
        let header = view
            .as_ref()
            .map(|v| v.title.as_str())
            .filter(|s| !s.is_empty() && *s != name);
        root = root.child(
            ToolHeader::top("extension-panel-top")
                .when_some(header, |bar, title| bar.title(title.to_owned()))
                .when(!content.stopped, |bar| bar.action(retry)),
        );
        if let Some(text) = &content.undo {
            root = root.child(
                div().p_2().child(
                    Card::new("panel-undo")
                        .child(SharedString::from(text.clone()))
                        .actions([Button::new("extension-panel-undo")
                            .debug_selector(|| "extension-panel-undo".into())
                            .track_focus(&self.undo_button)
                            .small()
                            .outline()
                            .label(tr!(locale, "Undo"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send(Interaction::Undo, window, cx)
                            }))]),
                ),
            );
        }
        let has_error = content.error.is_some();
        if let Some(error) = &content.error {
            body = body.child(
                div().p_2().child(
                    Card::new("panel-error")
                        .tinted(t.status.error)
                        .child(SharedString::from(error.clone())),
                ),
            );
        }
        let Some(view) = view else {
            if content.error.is_none() {
                body = body.child(
                    EmptyState::new(tr!(locale, "Loading…")).content(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(glint_ui::spinner(px(16.), t.text.secondary, cx)),
                    ),
                );
            }
            return root.child(body).into_any_element();
        };
        if !view.description.is_empty() {
            body = body.child(
                div()
                    .px_2()
                    .py_1()
                    .text_color(t.text.muted)
                    .text_size(t.font.ui_size_sm)
                    .child(SharedString::from(view.description.clone())),
            )
        }
        if !view.filters.is_empty() {
            let here = cx.weak_entity();
            let active = view
                .filters
                .iter()
                .filter(|f| f.selected)
                .map(|f| f.id.clone());
            let filters = ToggleGroup::new("panel-filters")
                .value(active)
                .on_value_change(move |value, window, cx| {
                    if let Some(id) = value.first() {
                        here.update(cx, |this, cx| {
                            this.event(json!({"type":"filter","id":id.as_ref()}), window, cx)
                        })
                        .ok();
                    }
                })
                .children(view.filters.iter().map(|filter| {
                    let item = ToggleGroupItem::new(filter.id.clone())
                        .accessibility_label(filter.label.clone());
                    let agent = filter
                        .target
                        .as_ref()
                        .and_then(|id| content.targets.get(id))
                        .and_then(|target| target.agent);
                    if let Some(agent) = agent {
                        item.child(
                            div()
                                .id(SharedString::from(format!("panel-filter-{}", filter.id)))
                                .says(filter.label.clone())
                                .child(glint_tools::agents::mark(agent, px(16.), cx)),
                        )
                    } else {
                        item.child(SharedString::from(filter.label.clone()))
                    }
                }));
            body = body.child(
                div()
                    .id("panel-filters-scroll")
                    .flex_none()
                    .overflow_x_scroll()
                    .py_1()
                    .child(filters),
            );
        }
        if !view.actions.is_empty() {
            body = body.child(self.actions(&view.actions, "", cx));
        }
        if view.sections.is_empty() {
            let text = if view.empty.is_empty() {
                tr!(locale, "Nothing to show").to_string()
            } else {
                view.empty.clone()
            };
            body = body.child(
                EmptyState::new(text)
                    .description(tr!(locale, "Refresh the panel or change its filters.")),
            );
        }
        // Track the actual children, including headers and expanded cards.
        // Row numbers alone do not describe a scroll position in this list.
        let follow = std::mem::take(&mut self.follow_cursor);
        let before = usize::from(has_error)
            + usize::from(!view.description.is_empty())
            + usize::from(!view.filters.is_empty())
            + usize::from(!view.actions.is_empty());
        let mut list = Vec::new();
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
                let index = before + list.len();
                list.push(self.row(row, cx).into_any_element());
                if self.expanded.as_ref() == Some(&row.id) {
                    list.push(self.card(row, window, cx));
                    if selected {
                        self.scroll.scroll_to_top_of_item(index);
                    }
                } else if selected {
                    self.scroll.scroll_to_item(index);
                }
            }
            if !section.actions.is_empty() {
                list.push(self.actions(&section.actions, &section.id, cx));
            }
        }
        root.child(body.children(list)).into_any_element()
    }
}

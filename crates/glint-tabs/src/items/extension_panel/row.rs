//! A row of an extension's panel, closed and open.

use super::question::Form;
use super::{Interaction, PanelItem, with_option};
use glint_agent::Agent;
use glint_agent_ui::agent::panel::{Answer, Question};
use glint_extensions::glint::panel::{Action, Icon, Row, Tag, Tone};
use glint_kit::badge::Badge;
use glint_kit::button::Button;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_l10n::tr;
use glint_tools::ui::SectionHeader;
use glint_ui::{IconButton, IconButtonSize, IconMenuButton, IconName, Says as _, ToolRow};
use gpui_kit::base::ElementExt as _;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use serde_json::{Value, json};

/// How many letters of an answer a row offers. The tooltip has the whole.
const QUICK_LETTERS: usize = 24;

/// How far in what is under an open row stands: in line with its title.
const INSET: gpui_kit::Pixels = px(34.);

/// How much of the agent's words an open row shows before Read more.
const WORDS_LINES: usize = 3;
const WORDS_LINE: gpui_kit::Pixels = px(16.);

/// The answer the agent recommends, offered on a closed row.
pub(super) struct Quick {
    target: String,
    question: Question,
    choice: usize,
    undo_ms: u64,
}

impl Quick {
    fn words(&self) -> &str {
        self.question.items[0].shown(self.choice)
    }

    pub(super) fn interaction(self) -> Interaction {
        Interaction::Answer {
            target: self.target,
            question: Box::new(self.question),
            answers: vec![Answer::Choice(vec![self.choice])],
            undo_ms: self.undo_ms,
        }
    }
}

/// `text` in at most [`QUICK_LETTERS`] letters.
fn cut(text: &str) -> SharedString {
    match text.char_indices().nth(QUICK_LETTERS) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()).into(),
        None => text.to_owned().into(),
    }
}

/// Words on one line, cut where the room ends.
fn line(words: SharedString) -> Div {
    div().min_w_0().truncate().child(words)
}

/// What the second line of a row says: the question that waits, in Glint's own words from the agent,
/// and after it what the extension says of the row, which a narrow panel cuts first. An open row has
/// the question over its choices, so the line does not say it again.
fn second_words(asks: Option<&str>, detail: &str, open: bool) -> Option<String> {
    let asks = asks.filter(|_| !open).map(|asks| {
        let words: Vec<_> = asks.split_whitespace().collect();
        words.join(" ")
    });
    let parts: Vec<_> = asks.as_deref().into_iter().chain([detail]).collect();
    let said: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    (!said.is_empty()).then(|| said.join(" · "))
}

fn icon_of(icon: Icon) -> IconName {
    match icon {
        Icon::Clock => IconName::Clock,
        Icon::Check => IconName::Check,
        Icon::Undo => IconName::Undo2,
        Icon::Archive => IconName::Archive,
    }
}

fn color_of(tone: Tone, cx: &App) -> Hsla {
    let t = glint_theme::theme(cx);
    match tone {
        Tone::Neutral => t.text.muted,
        Tone::Warning => t.status.warning,
        Tone::Danger => t.status.error,
        Tone::Success => t.status.success,
    }
}

/// The dot before a section's heading, in the color of its tone.
pub(super) fn dot(tone: Tone, cx: &App) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .size(glint_ui::style::sizes::DOT)
        .rounded_full()
        .bg(color_of(tone, cx))
}

fn badge(label: &Tag, cx: &App) -> Badge {
    let badge = Badge::new();
    let badge = match label.tone {
        Tone::Neutral => badge.secondary(),
        Tone::Danger => badge.danger(),
        tone => badge.tint(color_of(tone, cx)),
    };
    badge.child(SharedString::from(label.text.clone()))
}

impl PanelItem {
    fn name_of(action: &Action, owner: &str) -> SharedString {
        if owner.is_empty() {
            format!("extension-action--{}", action.id).into()
        } else {
            format!("extension-action-{}-{owner}-{}", owner.len(), action.id).into()
        }
    }

    /// Fills the menu of an action.
    fn menu(
        action: &Action,
        event: &Value,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let (options, event, view) = (action.options.clone(), event.clone(), cx.weak_entity());
        move |menu, _, _| {
            options.iter().fold(menu, |menu, option| {
                let event = with_option(event.clone(), &option.id);
                let view = view.clone();
                let item = PopupMenuItem::new(option.label.clone());
                let item = match option.key {
                    Some(key) => item.shortcut(key.to_ascii_uppercase().to_string()),
                    None => item,
                };
                menu.item(item.on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.event(event.clone(), window, cx))
                        .ok();
                }))
            })
        }
    }

    /// An action as a button with its label.
    fn action(&self, action: &Action, owner: &str, cx: &mut Context<Self>) -> AnyElement {
        let event = json!({"type":"action","owner":owner,"id":action.id});
        let button = Button::new(Self::name_of(action, owner))
            .small()
            .outline()
            .when_some(action.icon, |button, icon| button.icon_start(icon_of(icon)))
            .label(action.label.clone());
        if action.options.is_empty() {
            button
                .on_click(
                    cx.listener(move |this, _, window, cx| this.event(event.clone(), window, cx)),
                )
                .into_any_element()
        } else {
            button
                .dropdown_menu(Self::menu(action, &event, cx))
                .into_any_element()
        }
    }

    pub(super) fn actions(
        &self,
        list: &[Action],
        owner: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .p_1()
            .children(list.iter().map(|a| self.action(a, owner, cx)))
            .into_any_element()
    }

    /// The icons in the corner of `row`: its source and the actions that have a picture. They
    /// stand in place of its age.
    fn corner(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let open = self.expanded.as_ref() == Some(&row.id);
        let content = self.content.read(cx);
        let source = row.target.as_ref().and_then(|id| {
            let agent = content.targets.get(id)?.agent;
            let (icon, label) = if agent.is_some() {
                (IconName::MessageCircle, tr!(locale, "Open Chat"))
            } else {
                (IconName::ListTodo, tr!(locale, "Open Task"))
            };
            Some((id.clone(), icon, label))
        });
        let source = source.map(|(id, icon, label)| {
            let selector = if open {
                "extension-panel-open".to_owned()
            } else {
                format!("extension-row-open-{}", row.id)
            };
            div().debug_selector(move || selector).child(
                IconButton::new("extension-panel-open", icon)
                    .size(IconButtonSize::Small)
                    .tooltip(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.send(Interaction::Open(id.clone()), window, cx)
                    })),
            )
        });
        let icons = row.actions.iter().filter_map(|action| {
            let icon = icon_of(action.icon?);
            Some(self.corner_action(action, icon, &row.id, cx))
        });
        let icons: Vec<_> = icons.collect();
        let selector = format!("panel-corner-{}", row.id);
        div()
            .debug_selector(move || selector)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .children(source)
            .children(icons)
            // A press between the icons is not one on the row: without the release the row does not
            // see a click.
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .into_any_element()
    }

    fn corner_action(
        &self,
        action: &Action,
        icon: IconName,
        owner: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let event = json!({"type":"action","owner":owner,"id":action.id});
        let name = Self::name_of(action, owner);
        if action.options.is_empty() {
            return IconButton::new(name, icon)
                .size(IconButtonSize::Small)
                .tooltip(action.label.clone())
                .on_click(
                    cx.listener(move |this, _, window, cx| this.event(event.clone(), window, cx)),
                )
                .into_any_element();
        }
        let (view, row) = (cx.weak_entity(), owner.to_owned());
        IconMenuButton::new(name, icon)
            .size(IconButtonSize::Small)
            .tooltip(action.label.clone())
            .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, Self::menu(action, &event, cx))
            .on_open_change(move |open, _, cx| {
                let row = open.then(|| row.clone());
                view.update(cx, |this, cx| {
                    this.menu_of = row;
                    cx.notify()
                })
                .ok();
            })
            .into_any_element()
    }

    /// The recommended answer that a press on the closed `row` sends. Only where one press is
    /// the whole answer, and nothing else was begun.
    pub(super) fn quick_reply(&self, row: &Row, cx: &App) -> Option<Quick> {
        let content = self.content.read(cx);
        let (target, question, undo_ms) = content.question(row)?;
        let [item] = &question.items[..] else {
            return None;
        };
        let choice = item.recommended.filter(|_| !item.multiple && undo_ms > 0)?;
        let begun = self
            .forms
            .get(target)
            .is_some_and(|form| form.has_draft(cx));
        if begun || content.reply_to(target).is_some() {
            return None;
        }
        Some(Quick {
            target: target.to_owned(),
            question: question.clone(),
            choice,
            undo_ms,
        })
    }

    /// What is on its way to the agent of `target`, in words.
    fn sending(&self, target: &str, cx: &App) -> Option<SharedString> {
        let locale = glint_ui::locale(cx);
        let reply = self.content.read(cx).reply_to(target)?;
        Some(if reply.answer.is_empty() {
            tr!(locale, "Sending: no answer").into()
        } else {
            tr!(locale, "Sending: {answer}", answer = reply.answer).into()
        })
    }

    /// Undo of the reply to `target`, while there is time.
    fn undo_button(&self, target: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let content = self.content.read(cx);
        content.reply_to(target).filter(|reply| reply.undo)?;
        let focus = self.undo_buttons.get(target)?;
        let (id, selector) = (target.to_owned(), format!("extension-undo-{target}"));
        Some(
            div()
                .flex_none()
                .debug_selector(move || selector)
                .child(
                    Button::new(SharedString::from(format!("panel-undo-{target}")))
                        .debug_selector(|| "extension-panel-undo".into())
                        .track_focus(focus)
                        .xsmall()
                        .h(px(20.))
                        .outline()
                        .label(tr!(glint_ui::locale(cx), "Undo"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.send(Interaction::Undo(Some(id.clone())), window, cx)
                        })),
                )
                .into_any_element(),
        )
    }

    /// Replies that can still be taken back and whose rows are not on the screen: under another
    /// filter, or in a folded section.
    pub(super) fn replies_out_of_sight(
        &self,
        rows: &[&Row],
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let content = self.content.read(cx);
        let hidden = content.replies.iter().filter(|reply| {
            let mut targets = rows.iter().filter_map(|row| row.target.as_ref());
            reply.undo && targets.all(|target| *target != reply.target)
        });
        hidden
            .map(|reply| {
                let target = content.targets.get(&reply.target);
                let title = target.map(|target| SharedString::from(target.title.clone()));
                let mark = Self::mark(target.and_then(|target| target.agent), cx);
                let selector = format!("extension-reply-{}", reply.target);
                ToolRow::new(SharedString::from(selector.clone()))
                    .debug_selector(move || selector)
                    .flat(true)
                    .mark(mark)
                    .title(div().flex_1().min_w_0().truncate().children(title))
                    .second(div().children(self.sending(&reply.target, cx)))
                    .map(|it| match self.undo_button(&reply.target, cx) {
                        Some(undo) => it.second_end(undo),
                        None => it,
                    })
                    .into_any_element()
            })
            .collect()
    }

    /// The logo of the agent of a row's chat, or the mark of a task.
    fn mark(agent: Option<Agent>, cx: &App) -> AnyElement {
        match agent {
            Some(agent) => glint_tools::agents::mark(agent, px(18.), cx),
            None => {
                let color = glint_theme::theme(cx).text.secondary;
                glint_ui::icon(IconName::ListTodo, px(14.), color).into_any_element()
            }
        }
    }

    /// The reply on its way, with its Undo.
    fn pending(&self, target: &str, cx: &Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().children(self.sending(target, cx)))
            .children(self.undo_button(target, cx))
            .into_any_element()
    }

    /// The two lines of a row.
    pub(super) fn row(&self, row: &Row, window: &Window, cx: &mut Context<Self>) -> ToolRow {
        let here = self.cursor.as_ref() == Some(&row.id);
        let open = self.expanded.as_ref() == Some(&row.id);
        let over = self.hovered.as_ref() == Some(&row.id);
        let content = self.content.read(cx);
        let target = row.target.as_deref();
        let agent = target
            .and_then(|id| content.targets.get(id))
            .and_then(|target| target.agent);
        let quick = self.quick_reply(row, cx).filter(|_| !open);
        let sending = target
            .filter(|_| !open)
            .and_then(|target| self.sending(target, cx));
        let undo = target
            .filter(|_| sending.is_some())
            .and_then(|target| self.undo_button(target, cx));
        let offered = quick.filter(|_| here || over);
        let question = content.question(row).map(|(_, question, _)| question);
        let asks = question.map(|question| question.items[0].text.as_str());
        let asked = asks.is_some() && !open;
        let second = match (sending, second_words(asks, &row.detail, open)) {
            (Some(sending), _) => {
                let id = SharedString::from(format!("extension-sending-{}", row.id));
                Some(
                    line(sending.clone())
                        .id(id)
                        .says(sending)
                        .into_any_element(),
                )
            }
            (None, Some(words)) => {
                let selector = format!(
                    "extension-{}-{}",
                    if asked { "asks" } else { "says" },
                    row.id
                );
                Some(
                    line(words.into())
                        .debug_selector(move || selector)
                        .into_any_element(),
                )
            }
            (None, None) => None,
        };
        let end = match (undo, offered) {
            (Some(undo), _) => Some(undo),
            (None, Some(quick)) => {
                let enter = here && self.at_list(window);
                Some(self.quick_button(&row.id, quick, enter, cx))
            }
            (None, None) => row.badge.as_ref().map(|tag| self.badge_of(row, tag, cx)),
        };
        let t = glint_theme::theme(cx);
        let mark = Self::mark(agent, cx);
        let age = div()
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(SharedString::from(row.meta.clone()));
        let shows_corner = (open || here || over || self.menu_of.as_ref() == Some(&row.id))
            && (row.target.is_some() || row.actions.iter().any(|action| action.icon.is_some()));
        let (id, over_id) = (row.id.clone(), row.id.clone());
        let selector = format!("extension-row-{id}");
        // The first line ends with the age or the icons, so what ends the row needs the second one.
        let second = second.or_else(|| end.as_ref().map(|_| div().into_any_element()));
        ToolRow::new(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .mark(mark)
            .selected(open || here)
            .flat(open)
            .title(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(open, |title| title.font_weight(FontWeight::MEDIUM))
                    .child(SharedString::from(row.title.clone())),
            )
            .when_some(second, |it, words| it.second(words))
            .when_some(end, |it, end| it.second_end(end))
            .map(|it| {
                if shows_corner {
                    it.end(self.corner(row, cx))
                } else if row.meta.is_empty() {
                    it
                } else {
                    it.end(age)
                }
            })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.hovered = Some(over_id.clone());
                } else if this.hovered.as_ref() == Some(&over_id) {
                    this.hovered = None;
                }
                cx.notify()
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.reveal(id.clone(), window, cx)))
    }

    fn badge_of(&self, row: &Row, tag: &Tag, cx: &App) -> AnyElement {
        let badge = badge(tag, cx);
        if tag.tooltip.is_empty() {
            return badge.into_any_element();
        }
        div()
            .id(SharedString::from(format!("panel-badge-{}", row.id)))
            .says(tag.tooltip.clone())
            .child(badge)
            .into_any_element()
    }

    /// The recommended answer at the end of a closed row. With `enter`, the key that sends it.
    fn quick_button(&self, row: &str, quick: Quick, enter: bool, cx: &Context<Self>) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let words = quick.words().to_owned();
        let asks = &quick.question.items[0].text;
        let whole = format!(
            "{asks}\n{}",
            tr!(locale, "Answer: {answer}", answer = words)
        );
        let selector = format!("extension-quick-{row}");
        let quick = std::cell::Cell::new(Some(quick));
        Button::new(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .xsmall()
            .h(px(20.))
            .outline()
            .max_w_full()
            .label(cut(&words))
            .when(enter, |button| button.icon_end(IconName::CornerDownLeft))
            .says(whole)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                // Pressed twice before the row is drawn anew, it is still one answer.
                if let Some(quick) = quick.take() {
                    window.focus(&this.focus, cx);
                    this.send(quick.interaction(), window, cx)
                }
            }))
            .into_any_element()
    }

    /// The open row: its two lines and what is under them, on one surface.
    pub(super) fn open(
        &mut self,
        row: &Row,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.make_form(row, cx);
        let t = glint_theme::theme(cx).clone();
        let head = self.row(row, window, cx);
        let target = row.target.as_deref();
        let form = self.drawn_form(cx);
        let mut under = Vec::new();
        if let Some(target) = target
            && self.content.read(cx).reply_to(target).is_some()
        {
            under.push(self.pending(target, cx));
        } else if let Some(target) = form
            && let Some(form) = self.forms.get(&target)
        {
            under.push(form.draw(&target, cx).into_any_element());
            under.extend(self.words(&target, form, cx));
        } else if let Some(request) = target.and_then(|target| {
            let chat = self.content.read(cx).targets.get(target)?.chat.as_ref()?;
            chat.upgrade()?.read(cx).asked_permission()
        }) {
            under.push(
                div()
                    .debug_selector(|| "panel-permission-asked".into())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(SharedString::from(request.text))
                    .child(
                        div()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(tr!(glint_ui::locale(cx), "Allow or deny it in the chat.")),
                    )
                    .when(!request.detail.is_empty(), |it| {
                        it.child(
                            div()
                                .font_family(t.font.code_family.clone())
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.secondary)
                                .line_clamp(6)
                                .text_ellipsis()
                                .child(SharedString::from(request.detail)),
                        )
                    })
                    .into_any_element(),
            );
        }
        if !row.body.is_empty() {
            under.push(
                div()
                    .child(SharedString::from(row.body.clone()))
                    .into_any_element(),
            );
        }
        for (i, detail) in row.details.iter().enumerate() {
            let key = (row.id.clone(), i);
            let shown = self.details.contains(&key);
            under.push(
                SectionHeader::new(("extension-detail", i), detail.title.clone())
                    .collapsed(!shown)
                    .on_toggle(cx.listener(move |this, _, _, cx| {
                        if !this.details.remove(&key) {
                            this.details.insert(key.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if shown {
                under.push(
                    div()
                        .child(SharedString::from(detail.text.clone()))
                        .into_any_element(),
                );
            }
        }
        let labelled: Vec<_> = row
            .actions
            .iter()
            .filter(|action| action.icon.is_none())
            .map(|action| self.action(action, &row.id, cx))
            .collect();
        if !labelled.is_empty() {
            under.push(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(labelled)
                    .into_any_element(),
            );
        }
        div()
            .id(SharedString::from(format!("extension-open-{}", row.id)))
            .flex_none()
            .w_full()
            // Only below: its title stays where it was when the row was closed.
            .mb(px(2.))
            .rounded(t.radius.md)
            .bg(t.surface.selected.opacity(0.55))
            .child(head)
            .when(!under.is_empty(), |it| {
                it.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .pl(INSET)
                        .pr(px(8.))
                        .pt(px(2.))
                        .pb(px(8.))
                        .children(under),
                )
            })
            .into_any_element()
    }

    /// Makes the form of the open row, once for its request.
    fn make_form(&mut self, row: &Row, cx: &mut Context<Self>) {
        let content = self.content.read(cx);
        let Some((target, question, undo_ms)) = content.question(row) else {
            return;
        };
        if self.forms.contains_key(target) {
            return;
        }
        let chat = content.targets.get(target).and_then(|t| t.chat.as_ref());
        // Read here and not with every snapshot: only an open row shows them.
        let words = chat
            .and_then(gpui_kit::WeakEntity::upgrade)
            .and_then(|chat| chat.read(cx).words_before(question));
        let (target, question) = (target.to_owned(), question.clone());
        let form = Form::new(question, undo_ms, words, cx);
        self.forms.insert(target, form);
    }

    /// What the agent wrote before it asked: three lines, and all of it with Read more.
    fn words(&self, target: &str, form: &Form, cx: &Context<Self>) -> Option<AnyElement> {
        let words = form.words.clone()?;
        let locale = glint_ui::locale(cx);
        let t = glint_theme::theme(cx);
        let (all, long) = (form.all_words, form.long_words);
        let target = target.to_owned();
        let (view, measured) = (cx.weak_entity(), target.clone());
        // Three lines are three at one width and two at another: how high the whole text is says
        // whether something is cut off.
        let whole = div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .invisible()
            .child(words.clone())
            .on_prepaint(move |bounds, window, cx| {
                let now = bounds.size.height > WORDS_LINE * (WORDS_LINES as f32 + 0.5);
                if now == long {
                    return;
                }
                window.defer(cx, move |_, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(form) = this.forms.get_mut(&measured) {
                            form.long_words = now;
                            cx.notify();
                        }
                    })
                    .ok();
                });
            });
        Some(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(2.))
                .text_size(t.font.ui_size_sm)
                .line_height(WORDS_LINE)
                .text_color(t.text.muted)
                .child(
                    div()
                        .debug_selector(|| "panel-words-before".into())
                        .relative()
                        .w_full()
                        .child(whole)
                        .child(
                            div()
                                .when(!all, |it| it.line_clamp(WORDS_LINES).text_ellipsis())
                                .child(words),
                        ),
                )
                .when(long, |it| {
                    let label = if all {
                        tr!(locale, "Show less")
                    } else {
                        tr!(locale, "Read more")
                    };
                    it.child(
                        Button::new("panel-words-more")
                            .debug_selector(|| "panel-words-more".into())
                            .link()
                            // As every link of Glint: the accent is too dark for words on a dark
                            // theme.
                            .text_color(t.text.secondary)
                            .underline()
                            .xsmall()
                            .px(px(0.))
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(form) = this.forms.get_mut(&target) {
                                    form.all_words = !form.all_words;
                                    cx.notify();
                                }
                            })),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_says_its_question_once() {
        let asks = Some("Where should\n  it stop?");
        let closed = second_words(asks, "Sample", false);
        assert_eq!(closed.as_deref(), Some("Where should it stop? · Sample"));
        let closed = second_words(asks, "", false);
        assert_eq!(closed.as_deref(), Some("Where should it stop?"));
        let open = second_words(asks, "Sample", true);
        assert_eq!(open.as_deref(), Some("Sample"));
        assert_eq!(second_words(asks, "", true), None);
        let quiet = second_words(None, "Sample", false);
        assert_eq!(quiet.as_deref(), Some("Sample"));
    }
}

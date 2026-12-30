//! The Chats tool's list: a search field over every known project's chats, open and past in one
//! list with no days, the pinned ones above it (`chats_list::order`). A row shows the chat's title,
//! its project and the branch of the worktree it runs in, its agent's mark and its state. While a
//! project's chats are read, a quiet line says so; an agent that could not list them says why,
//! once, and the rest of the list works.
//!
//! A search also finds chats by what they say: they follow under "Found in conversations", each row
//! a line taller, with the words around the first place its conversation says the query. While
//! chats are still read for it, the list ends with a faint line that says how far it got.

use std::time::SystemTime;

use glint_agent_ui::agent::chats_list::{self, Item, Row, State};
use glint_kit::badge::Badge;
use glint_kit::input::Input;
use glint_l10n::{tr, translate, trn};
use glint_ui::{IconButton, IconName};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::drag::RowPlace;
use super::row_menu::RowKey;
use super::{ChatsList, ChatsRequest};

/// A row's height: two lines.
const ROW_HEIGHT: f32 = 46.;

/// The height of a row found by its text: a line more, the words that say the query.
const FOUND_ROW_HEIGHT: f32 = 64.;

/// The lines of a row, set so that they fill it exactly with the padding and the gaps: at the
/// text's own line height they are taller than the row, and the lower one lost its descenders.
const TITLE_LINE: f32 = 18.;
const SMALL_LINE: f32 = 16.;

impl ChatsList {
    /// A key pressed while the list has the keyboard.
    fn key_in_list(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Esc closes a row's menu, or ends a rename with the title as it was; while a row is
        // renamed, the keys are the field's.
        if key == "escape" && self.row_menu_open() {
            self.close_row_menu(cx);
            cx.stop_propagation();
            return;
        }
        if self.renaming_field().is_some() {
            if key == "escape" {
                self.cancel_rename(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        let count: usize = self
            .sections(cx)
            .iter()
            .map(|section| section.rows.len())
            .sum();
        if count == 0 {
            return;
        }
        match key {
            "down" => self.cursor = Some(self.cursor.map_or(0, |at| (at + 1).min(count - 1))),
            "up" => self.cursor = Some(self.cursor.map_or(0, |at| at.saturating_sub(1))),
            "enter" => {
                if let Some(at) = self.cursor {
                    self.select_row(at, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The Chats tool's content: the search field and the list.
    pub(super) fn render_chats(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sections = self.sections(cx);
        // A rename whose row went (the chat closed, or went to the Trash elsewhere) ends.
        self.drop_rename_without_row(
            sections
                .iter()
                .flat_map(|section| &section.rows)
                .map(RowKey::of),
        );
        let notes = self.list_notes(cx);
        let search_notes = self.search_notes(cx);
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        // Until the search by text is done, a list that found nothing does not say so.
        let empty = sections.is_empty()
            // What is never listed says nothing of the chats that are.
            && notes.iter().all(|(project, _, _)| project.is_empty())
            && search_notes.is_empty()
            && !self.is_searching_text(cx);
        let mut body = div()
            .id("agents-list")
            .debug_selector(|| "agents-list".into())
            .track_focus(&self.focus)
            // ⇧⌘A puts the keyboard here: ↑ ↓ move along the rows, Enter opens one.
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    this.key_in_list(event.keystroke.key.as_str(), window, cx)
                }),
            )
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .px(px(6.))
            .pb(px(8.));
        let drop = self.drop_places(&sections, cx);
        // Nothing is pinned yet: while a chat is dragged, the place that pins it shows, under
        // the main chat.
        let mut zone = drop.zone;
        let mut index = 0;
        for section in sections {
            match section.heading {
                Some(chats_list::PINNED_HEADING) => {
                    body = body.child(self.render_pinned_heading(
                        section.folded,
                        drop.top.clone(),
                        cx,
                    ));
                }
                Some(chats_list::RECENTS_HEADING) => {
                    body = body.child(self.render_recents_heading(drop.unpins, cx));
                }
                Some(heading) => {
                    let found = heading == chats_list::FOUND_HEADING;
                    body = body.child(
                        div()
                            .when(found, |this| {
                                this.debug_selector(|| "agents-list-found".into())
                            })
                            .px(px(8.))
                            .pt(px(10.))
                            .pb(px(4.))
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .child(translate(locale, heading).to_string()),
                    );
                }
                None => {}
            }
            let mut in_main = false;
            for row in section.rows {
                in_main = row.pinned || (in_main && row.under_first);
                if zone && !in_main {
                    body = body.child(self.render_pin_zone(cx));
                    zone = false;
                }
                let place = drop.rows.get(&index).cloned();
                body = body.child(self.render_row(index, &row, place, cx));
                index += 1;
            }
        }
        if zone {
            body = body.child(self.render_pin_zone(cx));
        }
        let mut body = self.takes_dragged(body, cx);
        if empty {
            let query = self.query.read(cx).value();
            let says = if query.is_empty() {
                tr!(locale, "No chats yet")
            } else {
                tr!(locale, "No chats match")
            };
            body = body.child(
                div()
                    .debug_selector(|| "agents-list-empty".into())
                    .px(px(8.))
                    .py(px(16.))
                    .text_color(t.text.muted)
                    .child(says.to_string()),
            );
        }
        for (project, line, failed) in notes {
            body = body.child(
                div()
                    .debug_selector(move || {
                        if failed {
                            "agents-list-failure".into()
                        } else {
                            "agents-list-reading".into()
                        }
                    })
                    .flex()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(if failed { t.status.error } else { t.text.faint })
                    .when(!project.is_empty(), |this| {
                        this.child(div().flex_none().text_color(t.text.muted).child(project))
                    })
                    .child(div().min_w_0().child(line)),
            );
        }
        // The search by text's own lines, last: how far reading got, what was searched by
        // title only.
        if !search_notes.is_empty() {
            body = body.child(
                div()
                    .debug_selector(|| "agents-list-search-notes".into())
                    .flex()
                    .flex_col()
                    .children(search_notes.into_iter().map(|note| {
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .child(note)
                    })),
            );
        }
        let search = div()
            .px(px(8.))
            .pt(px(8.))
            .pb(px(6.))
            .child(Input::new(&self.query).cleanable(true));
        // What the window says is a toast, wherever the list sits: no line under the search.
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(search)
            .child(body)
            .children(self.render_row_menu(window, cx))
            .into_any_element()
    }

    /// One row: the agent's mark, the title, its state or its age, and under the title the
    /// project and the worktree's branch. An open chat's row has a menu and, when this
    /// window shows it, × under the pointer.
    fn render_row(
        &self,
        index: usize,
        row: &Row,
        drop: Option<RowPlace>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let selected = match (&row.item, self.selected) {
            (Item::Live(chat), Some(selected)) => chat.entity_id() == selected,
            _ => false,
        };
        let group = SharedString::from(format!("agents-row-{index}"));
        let failed = row.terminal.is_some_and(|mark| mark.failed);
        // A chat with nothing to say has its age, open or past.
        let age = || {
            row.place.map(|place| {
                div()
                    .flex_none()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(age_text(place, SystemTime::now(), locale))
                    .into_any_element()
            })
        };
        // Nothing where there is neither: an empty block would still take the gap.
        let end: Option<AnyElement> = match row.state {
            // A terminal chat whose program ended badly: the failed mark, once nothing more
            // pressing is going on.
            Some(State::Idle | State::Unseen) if failed => Some(render_failed(cx)),
            // The window's main chat always stands first: its age says nothing.
            Some(State::Idle) if row.pinned => None,
            Some(state) => render_state(state, cx).or_else(age),
            None => age(),
        };
        let place = place_text(row, locale);
        // How many results wait for the main chat's next message, and which row of another
        // project's is its main chat.
        let waiting = row.main.as_ref().map_or(0, |main| main.waiting);
        let marks_main = row.main.is_some() && !row.pinned;
        let key = RowKey::of(row);
        let renaming = self.renaming_field().filter(|_| self.is_renaming(&key));
        let title: AnyElement = match renaming {
            Some(field) => div()
                .flex_1()
                .min_w_0()
                .child(glint_ui::row_field(&field, cx))
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.text.primary)
                .when(row.state == Some(State::NeedsYou), |this| {
                    this.font_weight(FontWeight::MEDIUM)
                })
                .child(title_text(row, locale))
                .into_any_element(),
        };
        // Its menu under "…", as under a right click; a chat its agent keeps itself, past,
        // has none. An open chat this window has a tab of has × too; one that only another
        // window shows is closed there.
        let has_menu = !self.actions_of(row, cx).is_empty();
        let menu_open = self.row_menu_open_on(&key);
        let menu = has_menu.then(|| {
            let key = key.clone();
            IconButton::new(("agents-row-menu", index), IconName::Ellipsis)
                .tooltip(tr!(locale, "More Actions"))
                .on_click(
                    cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_menu_of(key.clone(), event.position(), window, cx);
                    }),
                )
        });
        let x = match &row.item {
            // Weak, as every handle a row's controls keep: a chat ends when its last view
            // lets go.
            Item::Live(chat) if self.closes(chat, cx) => {
                let close = chat.downgrade();
                Some(
                    IconButton::new(("agents-row-close", index), IconName::X)
                        .tooltip(tr!(locale, "Close Chat"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(chat) = close.upgrade() {
                                this.ask(ChatsRequest::Close { chat, keep: true }, cx)
                            }
                        })),
                )
            }
            _ => None,
        };
        let controls_shown = menu.is_some() || x.is_some();
        let controls = controls_shown.then(|| {
            div()
                .absolute()
                .right(px(4.))
                .top(px(4.))
                .flex()
                .gap(px(2.))
                .when(!menu_open, |this| {
                    this.invisible()
                        .group_hover(group.clone(), |style| style.visible())
                })
                .bg(t.surface.panel)
                .rounded(t.radius.md)
                .children(menu)
                .children(x)
        });
        let opened = Opened::of(row);
        let right_key = key.clone();
        // A chat found by its text: the words around the place, faint, the query in the
        // title's color and always in sight.
        let found = row.found.as_ref().map(|found| {
            glint_agent_ui::agent::chat_search::found_line(
                &found.snippet,
                t.text.primary,
                format!("agents-row-snippet-{index}"),
            )
            .flex_none()
            .line_height(px(SMALL_LINE))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.faint)
        });
        let height = if found.is_some() {
            FOUND_ROW_HEIGHT
        } else {
            ROW_HEIGHT
        };
        let drawn = div()
            .id(("agents-row", index))
            .debug_selector(move || format!("agents-row-{index}"))
            .group(group.clone())
            .relative()
            .flex_none()
            .h(px(height))
            .px(px(8.))
            // A run listed under its group's first stands in, as a reply does.
            .when(row.under_first, |this| this.pl(px(24.)))
            .py(px(5.))
            .flex()
            .gap(px(8.))
            .rounded(t.radius.md)
            .cursor_pointer()
            .map(|this| {
                if selected {
                    this.bg(t.surface.selected)
                } else {
                    this.hover(|style| style.bg(t.surface.hover))
                }
            })
            // The row the keyboard is on (⇧⌘A, ↑ ↓): Enter opens it.
            .when(self.cursor == Some(index), |this| {
                this.border_1().border_color(t.accent.primary)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                // A click in the rename field stays in it; one on another row ends the rename
                // with the name typed, as a field that loses the keyboard keeps it.
                if !this.is_renaming(&key) {
                    this.finish_rename(window, cx);
                    opened.open(this, cx)
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu_of(right_key.clone(), event.position, window, cx);
                }),
            )
            .child(
                div().flex_none().pt(px(1.)).child(match row.terminal {
                    // A terminal chat of a program Glint knows no agent for: the terminal's mark.
                    Some(mark) if !mark.known_agent => {
                        glint_ui::icon(glint_ui::IconName::Terminal, px(18.), t.text.secondary)
                            .into_any_element()
                    }
                    _ => glint_tools::agents::mark(row.agent, px(18.), cx),
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex_none()
                            .line_height(px(TITLE_LINE))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(title)
                            .when(marks_main, |this| this.child(render_main_mark(cx)))
                            // The row's controls take the state's place under the pointer and
                            // while its menu is open: drawn over it, they would cut it.
                            .children((waiting > 0 || end.is_some()).then(|| {
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .debug_selector(move || format!("agents-row-end-{index}"))
                                    .when(waiting > 0, |this| {
                                        this.child(render_waiting(waiting, cx))
                                    })
                                    .children(end)
                                    .when(controls_shown, |this| {
                                        if menu_open {
                                            this.invisible()
                                        } else {
                                            this.group_hover(group.clone(), |style| {
                                                style.invisible()
                                            })
                                        }
                                    })
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .truncate()
                            .debug_selector(move || format!("agents-row-place-{index}"))
                            .line_height(px(SMALL_LINE))
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.muted)
                            .child(place),
                    )
                    .children(found),
            )
            .children(controls);
        self.drags(drawn, row, drop, cx).into_any_element()
    }
}

/// Another project's main chat among the ordinary rows: "Main", as a quiet tag.
fn render_main_mark(cx: &mut Context<ChatsList>) -> AnyElement {
    let t = glint_theme::theme(cx).clone();
    let locale = glint_ui::locale(cx);
    div()
        .flex_none()
        .debug_selector(|| "agents-row-main".into())
        .text_size(t.font.ui_size_sm)
        .text_color(t.text.muted)
        .child(tr!(locale, "Main", in "main chat"))
        .into_any_element()
}

/// How many results wait for the person's next message to a main chat.
fn render_waiting(waiting: usize, cx: &mut Context<ChatsList>) -> AnyElement {
    let t = glint_theme::theme(cx).clone();
    let locale = glint_ui::locale(cx);
    div()
        .flex_none()
        .debug_selector(|| "agents-row-waiting".into())
        .text_size(t.font.ui_size_sm)
        .text_color(t.accent.primary)
        .child(trn!(locale, waiting, "{n} result", "{n} results"))
        .into_any_element()
}

/// A terminal chat whose program ended with an exit code other than 0: a red mark and the word.
fn render_failed(cx: &mut Context<ChatsList>) -> AnyElement {
    let t = glint_theme::theme(cx).clone();
    let locale = glint_ui::locale(cx);
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .debug_selector(|| "agents-row-failed".into())
        .text_size(t.font.ui_size_sm)
        .text_color(t.status.error)
        .child(glint_ui::icon(
            glint_ui::IconName::CircleAlert,
            px(12.),
            t.status.error,
        ))
        .child(tr!(locale, "Failed", in "terminal chat"))
        .into_any_element()
}

/// A live chat's state at the row's end: Needs you in an amber tag, Working with a spinner,
/// Unseen with the tab's emerald dot; nothing for the rest.
fn render_state(state: State, cx: &mut Context<ChatsList>) -> Option<AnyElement> {
    let t = glint_theme::theme(cx).clone();
    let locale = glint_ui::locale(cx);
    let label = translate(locale, state.label()?).to_string();
    let drawn = match state {
        State::NeedsYou => Badge::new()
            .tint(t.status.warning)
            .child(label)
            .into_any_element(),
        State::Working => div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(glint_ui::spinner(px(12.), t.text.muted, cx))
            .child(label)
            .into_any_element(),
        State::Unseen => div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.accent.primary)
            .child(div().size(px(6.)).rounded_full().bg(t.accent.primary))
            .child(label)
            .into_any_element(),
        State::Idle => return None,
    };
    Some(drawn)
}

/// What a click on a row opens, holding a live chat weakly (see `render_row`); `found`: the
/// query a chat found by its text was found for, which it opens at.
enum Opened {
    Live {
        chat: gpui_kit::WeakEntity<glint_agent_ui::agent::AgentView>,
        found: Option<String>,
    },
    Past(Box<Row>),
}

impl Opened {
    fn of(row: &Row) -> Self {
        match &row.item {
            Item::Live(chat) => Opened::Live {
                chat: chat.downgrade(),
                found: row.found.as_ref().map(|found| found.query.clone()),
            },
            Item::Past(_) | Item::Main(_) => Opened::Past(Box::new(row.clone())),
        }
    }

    fn open(&self, this: &mut ChatsList, cx: &mut Context<ChatsList>) {
        match self {
            Opened::Live { chat, found } => {
                if let Some(chat) = chat.upgrade() {
                    this.ask(
                        ChatsRequest::Show {
                            chat,
                            find: found.clone(),
                        },
                        cx,
                    );
                }
            }
            Opened::Past(row) => this.open_row(row, cx),
        }
    }
}

/// A past chat's age in a few characters ("now", "5m", "3h", "2d", "3w", "4mo", "1y"), in the
/// interface's language.
fn age_text(modified: SystemTime, now: SystemTime, locale: glint_l10n::Locale) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    match now.duration_since(modified).unwrap_or_default().as_secs() {
        seconds if seconds < MINUTE => tr!(locale, "now", in "age").to_string(),
        seconds if seconds < HOUR => tr!(locale, "{n}m", n = seconds / MINUTE),
        seconds if seconds < DAY => tr!(locale, "{n}h", n = seconds / HOUR),
        seconds if seconds < 7 * DAY => tr!(locale, "{n}d", n = seconds / DAY),
        seconds if seconds < 30 * DAY => tr!(locale, "{n}w", n = seconds / (7 * DAY)),
        seconds if seconds < 365 * DAY => tr!(locale, "{n}mo", n = seconds / (30 * DAY)),
        seconds => tr!(locale, "{n}y", n = seconds / (365 * DAY)),
    }
}

/// Where a row's chat works, as the row says it: its project's name and its worktree's
/// branch. A folder's name is the folder's in any language; "No Folder" is the interface's.
pub(super) fn place_text(row: &Row, locale: glint_l10n::Locale) -> String {
    // What the window's own main chat is for, until something was sent to it.
    if row.pinned && row.main.as_ref().is_some_and(|main| main.is_new) {
        return tr!(locale, "Send anything about this project").to_string();
    }
    let project = match &row.project {
        Some(_) => row.project_name(),
        None => translate(locale, &row.project_name()).to_string(),
    };
    match &row.branch {
        Some(branch) => format!("{project} · {branch}"),
        None => project,
    }
}

/// A row's title: the chat's first message, or "New Chat" in the interface's language
/// while it has none.
pub(super) fn title_text(row: &Row, locale: glint_l10n::Locale) -> String {
    if row.untitled || row.main.is_some() {
        translate(locale, &row.title).to_string()
    } else {
        row.title.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    use glint_agent::Agent;
    use glint_agent::history::SessionSummary;
    use glint_agent_ui::agent::chats_list::Row;
    use glint_l10n::Locale;

    use super::{place_text, title_text};

    fn row(title: &str, project: Option<&str>, untitled: bool) -> Row {
        let summary = SessionSummary {
            id: "1".into(),
            title: title.into(),
            modified: SystemTime::now() - Duration::from_secs(60),
            path: PathBuf::from("1.jsonl"),
            agent: Agent::Claude,
            folder: PathBuf::from("/tmp"),
            branch: None,
            profile: None,
        };
        let mut row = Row::past(&summary, &PathBuf::from("/tmp"));
        row.project = project.map(PathBuf::from);
        row.untitled = untitled;
        row
    }

    /// In Russian a folder named like a word of the interface keeps its
    /// name; "No Folder" and an untitled chat's "New Chat" are translated, a chat's own
    /// title is not.
    #[test]
    fn only_the_interface_is_translated() {
        let ru = Locale::Ru;
        assert_eq!(
            place_text(&row("x", Some("/work/Search"), false), ru),
            "Search"
        );
        assert_eq!(place_text(&row("x", None, false), ru), "Без папки");
        assert_eq!(title_text(&row("New Chat", None, true), ru), "Новый чат");
        assert_eq!(title_text(&row("Search", None, false), ru), "Search");
    }
}

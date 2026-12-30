//! What the person sees of chats an agent started: in the parent, the card of each chat it started,
//! the card of what came of them and the rows of what it has not heard over its field; in the
//! child, who started it.

use glint_agent::children::family::{Child, Family, State};
use glint_agent::children::letters::{self, Came, Told};
use glint_kit::link::Link;
use glint_l10n::{Locale, tr};
use glint_ui::{Card, IconButton, IconButtonSize, IconName, icon, markdown};
use gpui_kit::{
    AnyElement, App, Context, ElementId, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, div, px,
};

use super::{
    AgentView, ChildKey, about, answer_waits_later, family, family_mut, open_child, open_parent,
    save,
};
use crate::agent::{REPLY_OPENS, main_chat};
use glint_agent::EntryId;
use glint_tools::agents;

/// How many rows of news stand over the field; the rest are counted.
const ROWS_SHOWN: usize = 4;

/// A row over the field: a child with something this chat has not heard, since it was stopped,
/// failed or was only opened again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewsRow {
    /// The child's id.
    pub chat: String,
    /// "Review the diff finished", in the interface's language.
    pub text: String,
    /// The part of `text` that is the child's title: where a narrow row cuts it, so what
    /// became of the chat stays in sight.
    title: std::ops::Range<usize>,
}

/// A child's state as the cards and the rows show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Works,
    Came(Came),
}

impl Shown {
    fn of(state: State) -> Self {
        match state {
            State::Works => Shown::Works,
            State::Waits => Shown::Came(Came::Waits),
            State::Ended(came) => Shown::Came(came),
        }
    }

    fn label(self, locale: Locale) -> &'static str {
        match self {
            Shown::Works => tr!(locale, "Working"),
            Shown::Came(Came::Waits) => tr!(locale, "Needs you"),
            Shown::Came(Came::Finished) => tr!(locale, "Finished", in "started chat"),
            Shown::Came(Came::Failed) => tr!(locale, "Failed", in "started chat"),
            Shown::Came(Came::Stopped | Came::StoppedByParent) => {
                tr!(locale, "Stopped", in "started chat")
            }
            Shown::Came(Came::CutShort) => tr!(locale, "Cut short", in "started chat"),
        }
    }

    fn color(self, t: &glint_theme::Theme) -> Hsla {
        match self {
            Shown::Came(Came::Waits) => t.status.warning,
            Shown::Came(Came::Failed) => t.status.error,
            _ => t.text.muted,
        }
    }
}

/// "Review the diff finished": what a row over the field says, and where in it the title is.
fn news_of(came: Came, title: &str, locale: Locale) -> (String, std::ops::Range<usize>) {
    // The words around the title, in whatever order the language has them.
    const MARK: &str = "\u{0}";
    let around = words_of(came, MARK, locale);
    let (before, after) = around.split_once(MARK).unwrap_or(("", &around));
    let title_at = before.len()..before.len() + title.len();
    (format!("{before}{title}{after}"), title_at)
}

fn words_of(came: Came, title: &str, locale: Locale) -> String {
    match came {
        Came::Waits => tr!(locale, "{title} needs you", title = title),
        Came::Finished => tr!(locale, "{title} finished", title = title),
        Came::Failed => tr!(locale, "{title} failed", title = title),
        Came::Stopped | Came::StoppedByParent => {
            tr!(locale, "{title} was stopped", title = title)
        }
        Came::CutShort => tr!(locale, "{title} was cut short", title = title),
    }
}

impl AgentView {
    // ----- the rows over the field -----

    /// What this chat has not heard of the chats it started and is not told by itself, a row a
    /// chat. Nothing while a turn runs: it is told when that has ended.
    pub fn news_rows(&self, cx: &App) -> Vec<NewsRow> {
        if self.is_working() || self.may_be_woken(cx) {
            return Vec::new();
        }
        let locale = glint_ui::locale(cx);
        let family = self
            .children
            .family
            .as_deref()
            .and_then(|id| family(id, cx));
        family
            .into_iter()
            .flat_map(Family::with_news)
            .filter_map(|child| {
                let last = child.news.last()?;
                let title = child.title.split_whitespace().collect::<Vec<_>>().join(" ");
                let (text, title) = news_of(last.came, &title, locale);
                Some(NewsRow {
                    chat: child.id.clone(),
                    text,
                    title,
                })
            })
            .collect()
    }

    /// Whether this chat can be told now: ↑ stands in its rows of news. A chat whose worktree
    /// is gone takes no message, and one whose files are being put back would get it into its
    /// field.
    pub fn can_be_told(&self) -> bool {
        self.worktree_ended().is_none()
            && !self.is_going_back()
            && !self.session.thread().is_running()
    }

    /// ↑: tells this chat what came of the child `id` now. A turn starts.
    pub fn send_news(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.can_be_told() {
            return;
        }
        let news = self.take_news(id, cx);
        if !news.is_empty() {
            self.send_letter(&letters::results(&news), cx);
        }
    }

    /// ×: this chat is not told; the child keeps its reply.
    pub fn drop_news(&mut self, id: &str, cx: &mut Context<Self>) {
        self.end_news(id, Family::drop_news_of, cx);
        cx.notify();
    }

    fn take_news(&mut self, id: &str, cx: &mut Context<Self>) -> Vec<Told> {
        self.end_news(id, Family::take_news_of, cx)
    }

    fn end_news(
        &mut self,
        id: &str,
        end: fn(&mut Family, &str) -> Vec<Told>,
        cx: &mut Context<Self>,
    ) -> Vec<Told> {
        let Some(family_id) = self.children.family.clone() else {
            return Vec::new();
        };
        let news = family_mut(&family_id, cx)
            .map(|family| end(family, id))
            .unwrap_or_default();
        answer_waits_later(&family_id, cx);
        save(cx);
        news
    }

    /// The rows of [`news_rows`](Self::news_rows), drawn as the queued messages are.
    pub(in crate::agent) fn render_news(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = self.news_rows(cx);
        if rows.is_empty() {
            return None;
        }
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let folded = rows.len().saturating_sub(ROWS_SHOWN);
        let mut drawn: Vec<AnyElement> = rows
            .iter()
            .take(ROWS_SHOWN)
            .enumerate()
            .map(|(index, row)| self.render_news_row(index, row, cx))
            .collect();
        if folded > 0 {
            drawn.push(
                div()
                    .px(px(10.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(tr!(locale, "+{n} more", n = folded))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .debug_selector(|| "agent-news".into())
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(4.))
                .py(px(4.))
                .border_b_1()
                .border_color(t.border.subtle)
                .children(drawn)
                .into_any_element(),
        )
    }

    fn render_news_row(&self, index: usize, row: &NewsRow, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let button = |name: &'static str, button: IconButton| {
            div()
                .debug_selector(move || format!("agent-news-{name}-{index}"))
                .flex_none()
                .child(button.size(IconButtonSize::Small))
        };
        // The title is cut, the words around it are not.
        let part = |at: std::ops::Range<usize>| {
            let words = SharedString::from(row.text[at].to_owned());
            (!words.is_empty()).then(|| div().flex_none().child(words))
        };
        let (sent, dropped) = (row.chat.clone(), row.chat.clone());
        let now = IconButton::new(("agent-news-now", index), IconName::ArrowUp)
            .tooltip(tr!(locale, "Send Now"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.used_in(window);
                this.send_news(&sent, cx)
            }));
        let remove = IconButton::new(("agent-news-remove", index), IconName::X)
            .tooltip(tr!(locale, "Remove"))
            .on_click(cx.listener(move |this, _, _, cx| this.drop_news(&dropped, cx)));
        div()
            .id(("agent-news", index))
            .debug_selector(move || format!("agent-news-{index}"))
            .h(px(26.))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(8.))
            .pr(px(2.))
            .rounded(t.radius.sm)
            .bg(t.surface.hover.opacity(0.5))
            .child(icon(IconName::MessageCircle, px(12.), t.text.faint))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.primary)
                    .whitespace_nowrap()
                    .children(part(0..row.title.start))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(row.text[row.title.clone()].to_owned())),
                    )
                    .children(part(row.title.end..row.text.len()).map(|after| {
                        after.debug_selector(move || format!("agent-news-came-{index}"))
                    })),
            )
            .children(self.can_be_told().then(|| button("now", now)))
            .child(button("remove", remove))
            .into_any_element()
    }

    // ----- the cards -----

    /// The card of the chat a `start_chat` step started: its agent's mark, its title, which
    /// opens it, and its state as it is now. `None`: the record no longer has it, and the step
    /// is drawn as any other.
    pub(in crate::agent) fn render_started_chat(
        &self,
        entry: EntryId,
        chat: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let child = self
            .children
            .family
            .as_deref()
            .and_then(|id| family(id, cx))
            .and_then(|family| family.child(chat))?
            .clone();
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let number = entry.0;
        let (shown, about) = self.child_now(&child, cx);
        let link = self.child_link(("agent-started", number), &child.id, &child.title, cx);
        let detail = Some(about::shown(&about, locale))
            .filter(|about| !about.is_empty())
            .map(SharedString::from);
        Some(
            Card::new(("agent-started-card", number))
                .debug_selector(move || format!("agent-started-{number}"))
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .children(child_mark(&child, cx))
                        .child(div().flex_1().min_w_0().child(link))
                        .child(state_mark(
                            shown,
                            format!("agent-started-state-{number}"),
                            cx,
                        )),
                )
                .children(detail.map(|detail| {
                    div()
                        .pl(px(26.))
                        .truncate()
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(detail)
                }))
                .into_any_element(),
        )
    }

    /// What `child` does as its card says it, with why it failed or what it waits for. Its
    /// agent hears that it waits only after a while ([`super::WAITS_AFTER`]); the person sees
    /// it at once, as in the child's own row.
    fn child_now(&self, child: &Child, cx: &App) -> (Shown, String) {
        let waits = self
            .children
            .family
            .as_ref()
            .filter(|_| child.state == State::Works)
            .and_then(|family| {
                let key = ChildKey {
                    family: family.clone(),
                    child: child.id.clone(),
                };
                open_child(&key, cx)?.read(cx).waits_for_the_person()
            });
        match waits {
            Some(about) => (Shown::Came(Came::Waits), about),
            None => (Shown::of(child.state), child.about.clone()),
        }
    }

    /// What the card of the child `id` says it does, in the interface's language, with its
    /// second line (tests).
    pub fn started_chat_says(&self, id: &str, cx: &App) -> Option<(String, String)> {
        let child = family(self.children.family.as_deref()?, cx)?.child(id)?;
        let locale = glint_ui::locale(cx);
        let (shown, about) = self.child_now(child, cx);
        Some((shown.label(locale).to_owned(), about::shown(&about, locale)))
    }

    /// The card of what Glint wrote to this chat about those it started: a line each, its
    /// reply folded under it.
    pub(in crate::agent) fn render_results(
        &mut self,
        entry: EntryId,
        news: &[Told],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let number = entry.0;
        let parts: Vec<AnyElement> = news
            .iter()
            .enumerate()
            .map(|(index, told)| self.render_result(entry, index, told, cx))
            .collect();
        Card::new(("agent-results-card", number))
            .debug_selector(move || format!("agent-results-{number}"))
            .children(parts)
            .into_any_element()
    }

    fn render_result(
        &mut self,
        entry: EntryId,
        index: usize,
        told: &Told,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let number = entry.0;
        let shown = Shown::Came(told.came);
        let open = self.children.open_results.contains(&(entry, index));
        // What it waits for or failed with is said at once; a reply is long.
        let about = Some(about::shown(&told.about, locale))
            .filter(|about| !about.is_empty())
            .map(SharedString::from);
        let has_reply = !told.reply.trim().is_empty();
        let name = move |part: &str| format!("agent-result-{part}-{number}-{index}");
        let link = self.child_link(
            (
                "agent-result",
                number.wrapping_mul(1000).wrapping_add(index as u64),
            ),
            &told.chat,
            &told.title,
            cx,
        );
        let fold = has_reply.then(|| {
            let (glyph, tip) = match open {
                true => (IconName::ChevronDown, tr!(locale, "Hide the reply")),
                false => (IconName::ChevronRight, tr!(locale, "Show the reply")),
            };
            div()
                .debug_selector(move || name("fold"))
                .flex_none()
                .child(
                    IconButton::new(SharedString::from(name("fold")), glyph)
                        .size(IconButtonSize::Small)
                        .tooltip(tip)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.toggle_result(entry, index, cx)),
                        ),
                )
        });
        let reply = (open && has_reply).then(|| {
            let text = told.reply.trim().to_owned();
            let reply = markdown::view(SharedString::from(name("reply")), text, REPLY_OPENS);
            let view = self.markdown(reply.selectable(true), t.text.secondary, cx);
            let cut = told.whole.map(|whole| {
                div()
                    .pt(px(4.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(tr!(
                        locale,
                        "Cut at {shown} of {whole} characters: the chat has the whole reply",
                        shown = told.reply.chars().count(),
                        whole = whole
                    ))
            });
            div()
                .debug_selector(move || name("text"))
                .ml(px(6.))
                .pl(px(10.))
                .border_l_1()
                .border_color(t.border.subtle)
                .text_color(t.text.secondary)
                .child(view)
                .children(cut)
        });
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(fold)
                    .child(div().flex_1().min_w_0().child(link))
                    .child(state_mark(shown, name("state"), cx)),
            )
            .children(about.map(|about| {
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(about)
            }))
            .children(reply)
            .into_any_element()
    }

    /// Opens or folds the reply of a results card's line.
    pub fn toggle_result(&mut self, entry: EntryId, index: usize, cx: &mut Context<Self>) {
        let open = &mut self.children.open_results;
        if !open.remove(&(entry, index)) {
            open.insert((entry, index));
        }
        self.remeasure_entry(entry, cx);
        cx.notify();
    }

    /// A child's title: a link while it can be opened, live or from the past chats. It wraps,
    /// as the titles of cards do (DESIGN.md, "Narrow panels").
    fn child_link(
        &self,
        id: (&'static str, u64),
        chat: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = SharedString::from(title.to_owned());
        let selector = format!("{}-link-{}", id.0, id.1);
        // Only the main chat opens tasks: in the conversation it left the title is text.
        let is_task = self.is_main_chat() && letters::task_number(chat).is_some();
        let opens = is_task
            || self.children.family.as_deref().is_some_and(|family_id| {
                let key = ChildKey {
                    family: family_id.to_owned(),
                    child: chat.to_owned(),
                };
                open_child(&key, cx).is_some()
                    || family(family_id, cx)
                        .and_then(|family| family.child(chat))
                        .is_some_and(|child| !child.session.is_null())
            });
        if !opens {
            return div().min_w_0().child(title).into_any_element();
        }
        let (this, chat) = (cx.entity().downgrade(), chat.to_owned());
        div()
            .debug_selector(move || selector)
            .min_w_0()
            .child(
                Link::new(ElementId::NamedInteger(id.0.into(), id.1))
                    .inline(true)
                    .min_w_0()
                    .child(title)
                    .on_click(move |_, window, cx| {
                        this.update(cx, |this, cx| {
                            this.used_in(window);
                            this.open_by_id(&chat, cx)
                        })
                        .ok();
                    }),
            )
            .into_any_element()
    }

    /// The title of the chat that started this one.
    pub fn started_by(&self, cx: &App) -> Option<String> {
        let of = self.children.of.as_ref()?;
        Some(family(&of.key.family, cx)?.title.clone())
    }

    /// A started chat's first line: "Started by Fix the parser", which goes there.
    pub(in crate::agent) fn render_started_by(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let title = self.started_by(cx)?;
        let of = self.children.of.as_ref()?;
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let opens = open_parent(&of.key.family, cx).is_some()
            || family(&of.key.family, cx).is_some_and(|family| !family.session.is_null());
        let title = match title.trim() {
            "" => SharedString::from(tr!(locale, "New Chat")),
            title => SharedString::from(shown_title(title, locale)),
        };
        let this = cx.entity().downgrade();
        Some(
            div()
                .debug_selector(|| "agent-started-by".into())
                .w_full()
                .min_w_0()
                // The air every message has above it.
                .pb(px(18.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(icon(IconName::MessageCircle, px(12.), t.text.muted))
                .child(div().flex_none().child(tr!(locale, "Started by")))
                .child(if opens {
                    div()
                        .debug_selector(|| "agent-started-by-link".into())
                        .min_w_0()
                        .child(
                            Link::new("agent-started-by-link")
                                .inline(true)
                                .min_w_0()
                                .truncate()
                                .child(title)
                                .on_click(move |_, window, cx| {
                                    this.update(cx, |this, cx| {
                                        this.used_in(window);
                                        this.open_parent_chat(cx)
                                    })
                                    .ok();
                                }),
                        )
                } else {
                    div().min_w_0().truncate().child(title)
                })
                .into_any_element(),
        )
    }

    /// The faint line under a message another chat wrote here: "from Fix the parser".
    pub(in crate::agent) fn render_from_mark(
        &self,
        entry: EntryId,
        title: &str,
        cx: &App,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let number = entry.0;
        div()
            .debug_selector(move || format!("agent-from-{number}"))
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(3.))
            .text_size(t.font.ui_size_xs)
            .text_color(t.text.faint)
            .child(icon(IconName::MessageCircle, px(10.), t.text.faint))
            .child(div().min_w_0().truncate().child(from_words(title, locale)))
            .into_any_element()
    }
}

/// "from Fix the parser": whose words a message is. A chat with no title yet is named as its
/// tab is.
pub(in crate::agent) fn from_words(title: &str, locale: glint_l10n::Locale) -> String {
    let title = match title.trim() {
        "" => tr!(locale, "New Chat").to_owned(),
        title => shown_title(title, locale),
    };
    tr!(locale, "from {title}", title = title)
}

/// A chat's title as drawn: a main chat's is Glint's words, in the interface's language.
fn shown_title(title: &str, locale: Locale) -> String {
    match title {
        main_chat::TITLE => tr!(locale, "Main Chat").to_owned(),
        title => title.to_owned(),
    }
}

/// The mark of a child's agent.
fn child_mark(child: &Child, cx: &App) -> Option<AnyElement> {
    let pick = agents::find_pick(&child.agent, cx)?;
    Some(glint_tools::agents::mark(pick.agent, px(18.), cx))
}

/// A child's state at the end of its line, as its row in the list shows it.
fn state_mark(shown: Shown, selector: String, cx: &App) -> AnyElement {
    let t = glint_theme::theme(cx).clone();
    let color = shown.color(&t);
    let glyph = match shown {
        Shown::Works => glint_ui::spinner(px(12.), color, cx),
        Shown::Came(came) => icon(
            match came {
                Came::Finished => IconName::CircleCheck,
                Came::Failed | Came::Waits => IconName::CircleAlert,
                Came::Stopped | Came::StoppedByParent | Came::CutShort => IconName::CircleStop,
            },
            px(12.),
            color,
        )
        .into_any_element(),
    };
    div()
        .debug_selector(move || selector)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(t.font.ui_size_sm)
        .text_color(color)
        .child(glyph)
        .child(shown.label(glint_ui::locale(cx)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row knows where its title is, in every language: a narrow one cuts that, never what
    /// became of the chat.
    #[test]
    fn a_row_knows_its_title() {
        for locale in [Locale::En, Locale::Ru] {
            for came in [
                Came::Waits,
                Came::Finished,
                Came::Failed,
                Came::Stopped,
                Came::CutShort,
            ] {
                for title in ["Проверь {title} finished", ""] {
                    let (text, at) = news_of(came, title, locale);
                    assert_eq!(&text[at.clone()], title, "{text}");
                    assert_eq!(text, words_of(came, title, locale));
                    assert!(text.len() > at.len(), "{text}: nothing but the title");
                }
            }
        }
        let (text, at) = news_of(Came::Finished, "Review the diff", Locale::En);
        assert_eq!(
            (&text[at.clone()], &text[at.end..]),
            ("Review the diff", " finished")
        );
    }
}

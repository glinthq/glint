//! An ordinary chat on another machine that has started already: opened again from what Glint keeps
//! of it here ([`Record`]), with that machine there or not; what the chat says while the machine
//! does not answer; and its place there, given back after a while with nothing to do.

use std::time::{Instant, SystemTime};

use glint_agent::history::SessionSummary;
use glint_agent::remote::Remote;
use glint_agent::remote_chat::{IDLE_FOR, Kept, Record};
use glint_agent::usage::LocalTime;
use glint_l10n::{Locale, tr};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, div, px,
};

use glint_ui::{IconName, icon};

use super::machine_work::ended_there;
use super::paired::{self, machines_of};
use super::{AgentView, agents, usage};

/// What a chat says while its machine does not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwayLine {
    /// "Home PC does not answer · as of 14:20".
    pub title: String,
    /// What that means for the chat.
    pub text: &'static str,
}

/// The time the chat is as of: of today "14:20", of the week before "Thu 14:20", else its date.
fn as_of(at: LocalTime, now: LocalTime, locale: Locale) -> String {
    let time = match now.day.saturating_sub(at.day) {
        ..=0 => at.clock(),
        1..=6 => format!("{} {}", usage::weekday(at.weekday, locale), at.clock()),
        _ => at.date(),
    };
    tr!(locale, "as of {time}", time = time)
}

impl AgentView {
    // ----- opening one again -----

    /// Opens, in this blank chat, the past chat `summary`, which works on another machine. `false`:
    /// it is no such chat.
    pub(super) fn open_past_there(
        &mut self,
        summary: &SessionSummary,
        cx: &mut Context<Self>,
    ) -> bool {
        if summary.machine.is_none() {
            return false;
        }
        let Some(record) = Record::of(&summary.path) else {
            return false;
        };
        self.open_kept(record, cx);
        true
    }

    /// Opens the chat again that had the record `id` when Glint closed.
    pub(super) fn restore_kept(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(records) = machines_of(cx).and_then(|machines| machines.records()) else {
            return;
        };
        let file = records.join(id).with_extension("jsonl");
        if let Some(record) = Record::of(&file) {
            self.open_kept(record, cx);
        }
    }

    /// Opens in this blank chat what `record` keeps. Its machine is asked for nothing first: the
    /// chat is here whole, and what the agent did since comes in when the machine answers.
    fn open_kept(&mut self, record: Record, cx: &mut Context<Self>) {
        let app = machines_of(cx);
        let machines = self.worktree.options.machines.clone();
        // The list knows it by its record at once, read or not (one chat, one tab).
        self.resuming = Some(record.id().to_owned());
        self.machine.opening = true;
        self.check_tab(cx);
        let read = cx.background_spawn(async move {
            let kept = record.load()?;
            let machine = machines
                .iter()
                .find(|machine| machine.id == kept.head.there.machine);
            let remote = machine.zip(app).and_then(|(machine, app)| {
                let remote = app.remote(machine);
                remote
                    .inspect_err(|refused| {
                        let why = refused.text(machine.shown_name(), Locale::En);
                        log::warn!("agent chat: its machine cannot be used: {why}");
                    })
                    .ok()
            });
            Ok::<_, glint_agent::remote_chat::RecordError>((kept, remote))
        });
        self._restore = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                this.resuming = None;
                this.machine.opening = false;
                match read {
                    // Unless a chat began here meanwhile.
                    Ok((kept, remote)) if this.holds_nothing() => this.show_kept(kept, remote, cx),
                    Ok(_) => {}
                    Err(error) => {
                        log::warn!("agent chat: {error}");
                        this.session
                            .note_error(format!("This chat could not come back: {error}."));
                        this.sync(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn show_kept(&mut self, kept: Kept, remote: Option<Remote>, cx: &mut Context<Self>) {
        let head = &kept.head;
        let name = remote
            .as_ref()
            .map_or(&head.there.name, |remote| &remote.name);
        let note = format!("Taken up on {name}: it went on while Glint was closed.");
        let profile = head
            .profile
            .as_deref()
            .and_then(|id| agents::profile(id, cx));
        self.custom_title.clone_from(&head.renamed);
        self.changed = Some(head.modified());
        self.profile.clone_from(&profile);
        let session = glint_agent::Session::reopen(kept, remote, profile, &note, Instant::now());
        self.mode_asked = session.mode();
        self.worktree.ended = session.there().and_then(ended_there);
        self.replace_session(session, cx);
        self.each_list(cx, |scroller, cx| scroller.scroll_to_end(cx));
        // A chat found by its text opens at that place, not at its end.
        self.find_reveal_again(cx);
        if self.worktree.ended.is_none() {
            self.read_worktree_state(cx);
        }
        self.sync(cx);
    }

    /// The record this chat comes back from after a restart, by its id: a chat on another machine,
    /// or one that is still being opened.
    pub(super) fn saved_record(&self) -> Option<&str> {
        match self.session.record() {
            Some(record) => Some(record.id()),
            None => self.resuming.as_deref().filter(|_| self.machine.opening),
        }
    }

    /// This chat, on another machine, as a list of past chats has it.
    pub(super) fn summary_there(&self) -> Option<SessionSummary> {
        let (there, record) = (self.session.there()?, self.session.record()?);
        Some(SessionSummary {
            id: record.id().to_owned(),
            title: self.title().unwrap_or_default(),
            modified: SystemTime::now(),
            path: record.file(),
            agent: self.session.agent(),
            folder: self.session.cwd().to_path_buf(),
            branch: Some(there.branch.clone()),
            profile: self.session.profile().map(|profile| profile.id.clone()),
            machine: Some(there.name.clone()),
        })
    }

    // ----- while it is open -----

    /// The session of a chat on another machine changed: what waited for the machine goes on once it
    /// is back, and a chat with nothing to do is let rest there.
    pub(super) fn sync_there(&mut self, cx: &mut Context<Self>) {
        let Some(there) = self.session.there() else {
            return;
        };
        let machine = there.machine.clone();
        let away = self.session.machine_away().is_some();
        if std::mem::replace(&mut self.machine.away, away) != away {
            if let Some(watch) = paired::watch(cx) {
                // The menus of other chats say how it is.
                watch.update(cx, |watch, _| watch.changed(&machine));
            }
            // What the agent did meanwhile is not in the bar yet.
            self.machine.read_again |= !away;
        }
        self.read_there_again(cx);
        self.rest_there(cx);
    }

    /// Gives the chat's place on its machine back once it did nothing for [`IDLE_FOR`]. The next
    /// message starts its agent again, in the same conversation.
    fn rest_there(&mut self, cx: &mut Context<Self>) {
        if !self.session.holds_a_place() || self.is_working() {
            self.machine.resting = None;
            return;
        }
        if self.machine.resting.is_some() {
            return;
        }
        self.machine.resting = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(IDLE_FOR).await;
                let waits_on = this.update(cx, |this, cx| {
                    // Something of it still runs, or waits for the person or the machine.
                    if !this.session.give_place_back() {
                        return true;
                    }
                    this.machine.resting = None;
                    this.place_is_free(cx);
                    this.sync(cx);
                    cx.notify();
                    false
                });
                if !waits_on.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    /// The chat runs nothing on its machine any more: the menus and Work count anew.
    fn place_is_free(&mut self, cx: &mut Context<Self>) {
        if let Some(there) = self.session.there()
            && let Some(record) = self.session.record()
            && let Some(watch) = paired::watch(cx)
        {
            watch.update(cx, |watch, _| watch.left(&there.machine, record.id()));
        }
        cx.emit(super::AgentEvent::TitleChanged);
    }

    /// The machine this chat takes a place of, by its id: an ordinary chat's agent runs there, or
    /// its worktree is being made for it.
    pub fn takes_place_on(&self) -> Option<&str> {
        if self.session.holds_a_place() {
            return self.session.there().map(|there| there.machine.as_str());
        }
        self.starts_there().then(|| self.wanted_id()).flatten()
    }

    /// The chat's tab was closed for good: its agent ends there, as an ordinary chat's does here.
    pub fn close_there(&mut self, cx: &mut Context<Self>) {
        if self.session.there().is_none() {
            return;
        }
        self.session.keep_now(Instant::now());
        self.session.end_agent();
        self.place_is_free(cx);
    }

    /// Glint is closing: the chat is kept as it stands, and its agent goes on there. What is written
    /// is on the disk after [`glint_agent::remote_chat::flush`].
    pub fn keep_there(&mut self) {
        self.session.keep_now(Instant::now());
    }

    // ----- while the machine does not answer -----

    /// What the chat says while its machine does not answer.
    pub fn away_line(&self, cx: &App) -> Option<AwayLine> {
        let since = self.session.machine_away()?;
        let name = self.machine_name()?;
        let locale = glint_ui::locale(cx);
        let silent = tr!(locale, "{machine} does not answer", machine = name);
        let time = as_of(
            LocalTime::of(since),
            LocalTime::of(SystemTime::now()),
            locale,
        );
        Some(AwayLine {
            title: format!("{silent} · {time}"),
            text: match self.is_working() {
                true => tr!(
                    locale,
                    "The agent may still be working there. Its changes come here when the machine is back."
                ),
                false => tr!(
                    locale,
                    "A message you send waits here and goes when the machine is back."
                ),
            },
        })
    }

    pub(super) fn render_away(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = self.away_line(cx)?;
        let t = glint_theme::theme(cx).clone();
        Some(
            div()
                .id("agent-machine-away")
                .debug_selector(|| "agent-machine-away".into())
                .flex()
                .items_start()
                .gap(px(8.))
                .px(px(4.))
                .child(div().pt(px(2.)).flex_none().child(icon(
                    IconName::Unplug,
                    px(14.),
                    t.status.warning,
                )))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_color(t.status.warning).child(line.title))
                        .child(
                            div()
                                .text_size(t.font.ui_size_sm)
                                .text_color(t.text.muted)
                                .child(line.text),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Yesterday's time never reads as today's, and last week's not as this week's.
    #[test]
    fn a_time_that_is_not_todays_has_its_day() {
        let at = |day, hour| LocalTime {
            hour,
            minute: 20,
            weekday: 3,
            day,
        };
        // A Thursday.
        let then = at(739_974, 14);
        assert_eq!(then.date(), "2026-12-24");
        let said = |now| as_of(then, now, Locale::En);
        assert_eq!(said(at(739_974, 23)), "as of 14:20");
        assert_eq!(said(at(739_975, 1)), "as of Thu 14:20");
        assert_eq!(said(at(739_980, 9)), "as of Thu 14:20");
        assert_eq!(said(at(739_981, 9)), "as of 2026-12-24");
    }
}

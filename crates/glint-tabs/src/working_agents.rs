//! The question before Glint quits, or restarts to update, while agents work: their turns
//! end with it, so the person hears which ones first.
//!
//! It is the system's dialog, like the one about unsaved documents. `glint.agent.confirmQuit`
//! `false` never asks. Claude Code in a session on a paired computer goes on without Glint and is
//! not counted.

use glint_agent_ui::agent::{Activity, chats_list};
use gpui_kit::{App, PromptButton, PromptLevel, Task, Window};

/// The most chats the question names; past that it says how many more there are.
const MOST_NAMED: usize = 8;

/// The most characters of a chat's title: a title is the whole first line of its first
/// message, which can be a paragraph.
const LONGEST_NAME: usize = 60;

/// What Glint is about to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaving {
    /// ⌘Q, or the last window closes.
    Quit,
    /// "Restart to Update".
    Restart,
}

/// The dialog's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    message: String,
    detail: String,
    go_on: String,
    cancel: String,
}

impl Question {
    /// Shows the question in `window`. Resolves to whether Glint may go on.
    pub fn show(self, window: &mut Window, cx: &mut App) -> Task<bool> {
        let answer = window.prompt(
            PromptLevel::Warning,
            &self.message,
            Some(&self.detail),
            // The cancel button is marked as one: the system knows it by that, not by its
            // word, which may be Russian.
            &[
                PromptButton::new(self.go_on),
                PromptButton::cancel(self.cancel),
            ],
            cx,
        );
        cx.spawn(async move |_| matches!(answer.await, Ok(0)))
    }
}

/// What to ask before `leaving`; `None` when no agent would be cut short, or the person
/// turned the question off.
pub fn question(leaving: Leaving, cx: &App) -> Option<Question> {
    if !glint_base::config::settings(cx).glint.agent_confirm_quit {
        return None;
    }
    let locale = glint_ui::locale(cx);
    let mut names: Vec<String> = chats_list::chats_read(cx)?
        .live()
        .iter()
        .map(|chat| chat.read(cx))
        .filter(|chat| chat.stops_with_glint())
        .map(|chat| {
            let title = chat
                .shown_title(locale)
                .unwrap_or_else(|| glint_l10n::tr!(locale, "New Chat").to_string());
            let title = crate::items::tools::cut_at_word(&title, LONGEST_NAME);
            if chat.activity() == Activity::Waiting {
                format!("{title} — {}", glint_l10n::tr!(locale, "Needs you"))
            } else {
                title
            }
        })
        .collect();
    if names.is_empty() {
        return None;
    }
    let count = names.len();
    if count > MOST_NAMED {
        names.truncate(MOST_NAMED);
        names.push(glint_l10n::tr!(locale, "{n} more", n = count - MOST_NAMED));
    }
    let (stops, go_on) = match leaving {
        Leaving::Quit => (
            glint_l10n::tr!(locale, "Quitting Glint cuts this work short."),
            glint_l10n::tr!(locale, "Quit Anyway"),
        ),
        Leaving::Restart => (
            glint_l10n::tr!(locale, "Restarting Glint cuts this work short."),
            glint_l10n::tr!(locale, "Restart Anyway"),
        ),
    };
    Some(Question {
        message: glint_l10n::trn!(
            locale,
            count,
            "{n} agent is still working",
            "{n} agents are still working"
        ),
        detail: format!("{}\n\n{stops}", names.join("\n")),
        go_on: go_on.to_string(),
        cancel: glint_l10n::tr!(locale, "Cancel").to_string(),
    })
}

/// Asks before `leaving`, in the window in front, else in the first one. Resolves to whether
/// Glint may go on: at once when there is nothing to ask, or no window to ask in.
pub fn ask(leaving: Leaving, cx: &mut App) -> Task<bool> {
    let Some(question) = question(leaving, cx) else {
        return Task::ready(true);
    };
    let window = cx
        .active_window()
        .or_else(|| cx.windows().into_iter().next());
    let Some(window) = window else {
        return Task::ready(true);
    };
    window
        .update(cx, |_, window, cx| question.show(window, cx))
        .unwrap_or_else(|error| {
            log::warn!("the question about working agents: {error}");
            Task::ready(false)
        })
}

/// As [`ask`], in `window`, which is being updated.
pub fn ask_in(leaving: Leaving, window: &mut Window, cx: &mut App) -> Task<bool> {
    match question(leaving, cx) {
        Some(question) => question.show(window, cx),
        None => Task::ready(true),
    }
}

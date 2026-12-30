//! System notifications for chats: when a chat starts waiting for the person, or finishes, and is
//! not on screen, the system's notification center names the agent and the chat ("Claude Code needs
//! you · Fix the login form"). A click brings the chat to the front: the Agents window when it is
//! open, else the window that shows it.
//!
//! - **On screen** means drawn in the window that is active: the Agents window's chat in
//!   front, or a project window's chat tab in front with its island shown.
//! - **The setting** `glint.agents.notifications`: `off`, `whenHidden` (the default) or
//!   `always`.
//! - **One state.** What a chat is doing is its [`Activity`], the value its tab, the Agents
//!   window's list and the title bar's count read too.
//!
//! GPUI posts them on every system: UNUserNotificationCenter on macOS (from an app bundle
//! only; a `cargo run` build posts nothing), toasts on Windows (with the app identity set
//! here) and the XDG notifications interface on Linux.

use std::collections::HashMap;
use std::rc::Rc;

use glint_agent_ui::agent::chats_list;
use glint_agent_ui::agent::{Activity, AgentView};
use glint_l10n::{tr, trn};
use glint_settings::settings::AgentNotifications;
use gpui_kit::{
    AnyWindowHandle, App, Entity, EntityId, Global, SharedString, Subscription, SystemNotification,
    SystemNotificationResponse,
};

use crate::attention::News;
use glint_base::windows::{ProjectWindow, on_screen};

/// The identity notifications are posted under (Windows' AppUserModelID; the name Linux
/// shows).
const APP_ID: &str = "dev.glint.Glint";
const APP_NAME: &str = "Glint";

/// What the app knew of each chat when it last looked: whether it waited, whether a turn
/// ran.
#[derive(Default)]
struct Watched {
    chats: HashMap<EntityId, (bool, bool)>,
    _registry: Option<Subscription>,
}

impl Global for Watched {}

/// Starts watching the app's chats, and takes clicks on their notifications.
pub fn init(show_chat: fn(Entity<AgentView>, &mut App), cx: &mut App) {
    if cx.has_global::<Watched>() {
        return;
    }
    cx.set_app_identity(APP_ID, APP_NAME);
    cx.on_system_notification_response(move |response, cx| clicked(&response, show_chat, cx));
    let registry = chats_list::chats(cx);
    let subscription = cx.observe(&registry, |_, cx| look(cx));
    cx.set_global(Watched {
        chats: HashMap::new(),
        _registry: Some(subscription),
    });
}

/// How the turn that just stopped running ended, as the thread tells it: finished, or
/// stopped with why. `None` when the person stopped it, or it was cut short without a word
/// (its chat's worktree removed): they know; nothing is posted. Every agent ends a turn
/// with its summary, so a turn with none and no error ended by the person's doing.
fn ending(thread: &glint_agent::thread::Thread) -> Option<News> {
    use glint_agent::thread::{EntryKind, Level};
    for entry in thread.entries().iter().rev() {
        match &entry.kind {
            EntryKind::TurnEnd(summary) if summary.stopped => return None,
            // An empty reason was said by an error notice above it.
            EntryKind::TurnEnd(summary) => match &summary.error {
                Some(why) if !why.trim().is_empty() => return Some(News::Stopped(why.clone())),
                Some(_) => continue,
                None => return Some(News::Finished),
            },
            // The process ended mid-turn (a crash), or the failure's own notice.
            EntryKind::Notice {
                level: Level::Error,
                text,
            } => return Some(News::Stopped(text.clone())),
            EntryKind::User { .. } => break,
            _ => continue,
        }
    }
    None
}

/// How a terminal chat's program ended: finished with code 0, else stopped with its code. `None`
/// for any other chat.
fn terminal_ending(view: &AgentView, locale: glint_l10n::Locale) -> Option<News> {
    use glint_agent_ui::agent::terminal_chat::Run;
    match view.terminal_run()? {
        Run::Exited(Some(0)) => Some(News::Finished),
        Run::Exited(Some(code)) => {
            Some(News::Stopped(tr!(locale, "exit code {code}", code = code)))
        }
        Run::Exited(None) => Some(News::Stopped(tr!(locale, "killed").to_string())),
        Run::Failed(why) => Some(News::Stopped(why.clone())),
        Run::Starting | Run::Running | Run::Restored => None,
    }
}

/// A reason short enough for a notification's title: its first line, at most 120
/// characters.
fn short(reason: &str) -> String {
    let line = reason
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() <= 120 {
        return line.to_string();
    }
    let cut: String = line.chars().take(119).collect();
    format!("{}…", cut.trim_end())
}

/// Looks at every chat: one that started waiting, or whose turn ended, posts a
/// notification, as the setting says.
fn look(cx: &mut App) {
    let chats = chats_list::chats(cx).read(cx).live();
    let mut news = Vec::new();
    let mut seen = HashMap::new();
    for chat in chats {
        let view = chat.read(cx);
        // A terminal chat's program runs in place of a turn.
        let running = if view.is_terminal() {
            view.terminal_running()
        } else {
            // A workflow that goes on after its turn is the chat's work too.
            view.is_working()
        };
        let now = (view.activity() == Activity::Waiting, running);
        let before = cx
            .try_global::<Watched>()
            .and_then(|watched| watched.chats.get(&chat.entity_id()).copied());
        seen.insert(chat.entity_id(), now);
        let Some((waited, ran)) = before else {
            continue;
        };
        if now.0 && !waited {
            news.push((chat.clone(), News::NeedsYou));
        } else if ran
            && !now.1
            && !now.0
            && let Some(ended) = terminal_ending(view, glint_ui::locale(cx))
                .or_else(|| ending(view.session().thread()))
            // The chat that started this one goes on from it, and says so itself.
            && !view.parent_goes_on(cx)
        {
            news.push((chat.clone(), ended));
        }
    }
    if cx.has_global::<Watched>() {
        cx.global_mut::<Watched>().chats = seen;
    }
    // A round of a loop that ended is no news: the loop says when it is done.
    news.retain(|(chat, news)| {
        *news == News::NeedsYou || !crate::loops::quiet(chat.entity_id(), cx)
    });
    // The sound comes with the notification, and the badge counts the chats that wait now.
    crate::attention::heard(&news, cx);
    for (chat, news) in news {
        notify(&chat, news, cx);
    }
}

/// Posts what `news` says of `chat`, unless the setting or the chat being on screen says
/// not to.
fn notify(chat: &Entity<AgentView>, news: News, cx: &mut App) {
    let when = glint_base::config::settings(cx).glint.agents_notifications;
    let post = match when {
        AgentNotifications::Off => false,
        AgentNotifications::Always => true,
        AgentNotifications::WhenHidden => !on_screen(chat, cx),
    };
    if !post {
        return;
    }
    let locale = glint_ui::locale(cx);
    let view = chat.read(cx);
    // A terminal chat is named by what it runs.
    let agent = match view.terminal_launch() {
        Some(launch) => view.terminal_name().unwrap_or(&launch.name).to_string(),
        None => view.agent().product().to_string(),
    };
    let title = match news {
        News::NeedsYou => tr!(locale, "{agent} needs you", agent = agent),
        News::Finished => tr!(locale, "{agent} finished", agent = agent),
        News::Stopped(why) => tr!(
            locale,
            "{agent} stopped: {reason}",
            agent = agent,
            reason = short(&why)
        ),
    };
    let body = view
        .shown_title(locale)
        .unwrap_or_else(|| tr!(locale, "New Chat").to_string());
    cx.show_system_notification(SystemNotification {
        tag: tag_of(chat),
        title: title.into(),
        body: body.into(),
        actions: Vec::new(),
    });
}

/// The notification's tag: the chat it is about.
fn tag_of(chat: &Entity<AgentView>) -> SharedString {
    format!("glint-chat-{}", chat.entity_id().as_u64()).into()
}

/// What a task waits for, as its notification says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskNews {
    /// Its plan waits for approval.
    PlanReady,
    /// Its work waits for review.
    Review,
    /// Taking it failed: why.
    Failed(String),
    /// A template's gate failed and paused its schedule: why.
    ScheduleFailed(String),
    /// Its loop stopped by itself: why.
    LoopStopped(String),
    /// Its loop's check passed, after this many rounds; the reviewer looks next.
    LoopPassed(u32),
}

/// The window that runs a notification's task, and the task.
type TaskTag = (Rc<dyn ProjectWindow>, Option<AnyWindowHandle>, TaskRef);

/// The tasks' notifications, by tag: the window that runs them and the task.
#[derive(Default)]
struct TaskTags {
    tags: HashMap<SharedString, TaskTag>,
    /// Every one posted, for tests: the task and the title.
    posted: Vec<(u32, String)>,
}

impl Global for TaskTags {}

/// Which task a notification is about: its folder's Work host in the window, the folder
/// (`None`: the window's own), and the task.
#[derive(Clone, Debug)]
pub struct TaskRef {
    /// The Work host that posted it.
    pub host: u64,
    /// The folder of the task; `None` for the window's own.
    pub folder: Option<std::path::PathBuf>,
    /// The task's number.
    pub number: u32,
}

/// Posts what `news` says of `task` (`title`, "065 Tasks format"), as
/// `glint.agents.notifications` says; a click shows the task in the panel of `project`,
/// its folder in front.
pub fn notify_task(
    project: Rc<dyn ProjectWindow>,
    window: Option<AnyWindowHandle>,
    task: TaskRef,
    title: &str,
    news: TaskNews,
    cx: &mut App,
) {
    let when = glint_base::config::settings(cx).glint.agents_notifications;
    let post = match when {
        AgentNotifications::Off => false,
        AgentNotifications::Always => true,
        AgentNotifications::WhenHidden => window.is_none_or(|w| cx.active_window() != Some(w)),
    };
    if !post {
        return;
    }
    let locale = glint_ui::locale(cx);
    let head = match &news {
        TaskNews::PlanReady => tr!(locale, "Plan ready to approve").to_string(),
        TaskNews::Review => tr!(locale, "Ready for review").to_string(),
        TaskNews::Failed(why) => tr!(
            locale,
            "Could not start the task: {reason}",
            reason = short(why)
        ),
        TaskNews::ScheduleFailed(why) => {
            tr!(locale, "Schedule paused: {reason}", reason = short(why))
        }
        TaskNews::LoopStopped(why) => {
            tr!(locale, "The loop stopped: {why}", why = short(why))
        }
        TaskNews::LoopPassed(rounds) => trn!(
            locale,
            *rounds as usize,
            "The check passed after {n} round",
            "The check passed after {n} rounds"
        ),
    };
    let id = project.view().entity_id().as_u64();
    let number = task.number;
    let tag: SharedString = format!("glint-task-{id}-{}-{number}", task.host).into();
    let tags = cx.default_global::<TaskTags>();
    tags.tags.insert(tag.clone(), (project, window, task));
    tags.posted.push((number, head.clone()));
    cx.show_system_notification(SystemNotification {
        tag,
        title: head.into(),
        body: title.to_owned().into(),
        actions: Vec::new(),
    });
}

/// The tasks' notifications posted so far: the task and the title (tests).
pub fn posted_task_notifications(cx: &App) -> Vec<(u32, String)> {
    cx.try_global::<TaskTags>()
        .map(|tags| tags.posted.clone())
        .unwrap_or_default()
}

/// A click on a chat's notification: the chat in front of the window that shows it, else a tab of
/// the window used last. A task's shows the task in its window's panel.
fn clicked(
    response: &SystemNotificationResponse,
    show_chat: fn(Entity<AgentView>, &mut App),
    cx: &mut App,
) {
    let task = cx
        .try_global::<TaskTags>()
        .and_then(|tags| tags.tags.get(&response.tag).cloned());
    if let Some((project, window, task)) = task {
        if let (Some(_), Some(window)) = (project.view().upgrade(), window) {
            window
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    project.show_task(task.folder.as_deref(), task.number, window, cx);
                })
                .ok();
            cx.activate(true);
        }
        return;
    }
    let chats = chats_list::chats(cx).read(cx).live();
    let Some(chat) = chats.into_iter().find(|chat| tag_of(chat) == response.tag) else {
        return;
    };
    // The window that shows it, else the window used last, as a tab there.
    show_chat(chat, cx);
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use glint_agent::thread::Thread;

    use super::{News, ending};

    /// A turn cut short without a word (its chat's worktree removed
    /// mid-turn) says nothing; an agent that ended mid-turn says it stopped, and why.
    #[test]
    fn how_a_turn_ended() {
        let now = Instant::now();
        let mut cut = Thread::new();
        cut.push_user("Tidy up", Vec::new(), now);
        cut.process_exited(None, now);
        assert_eq!(ending(&cut), None);
        let mut crashed = Thread::new();
        crashed.push_user("Tidy up", Vec::new(), now);
        crashed.process_exited(Some("Claude Code exited (code 1).".into()), now);
        assert_eq!(
            ending(&crashed),
            Some(News::Stopped("Claude Code exited (code 1).".into()))
        );
    }
}

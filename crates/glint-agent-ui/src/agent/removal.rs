//! Removing a worktree without one of its chats asking for it: a done task's goes by the window's
//! runner, whether its chats are open or not. The steps are Remove Worktree's own: the project's
//! cleanup commands first, then the chats in the folder let their agents go, the dev servers in it
//! stop, and git removes it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_agent::acp;
use glint_agent::worktree_setup::{SetupEnd, SetupEvent, SetupJob, SetupLog, SetupRun};
use glint_platform::Platform;
use glint_project::git::GitOptions;
use glint_project::git::worktree::{self as git_worktree, Removed, WorktreeError};
use glint_settings::settings::worktree_setup as sources;
use glint_tasks::cleanup::Busy;
use gpui_kit::{App, AppContext as _, Entity, Task};

use super::chats_list::{self, State};
use super::setup::{FAILED_LINES, StopOnDrop, end_reason, repository_of};
use super::worktree::{Ended, WorktreeInfo, WorktreeOptions};
use super::{AgentView, rewind};

/// How often running cleanup commands are asked whether they ended.
const POLL: Duration = Duration::from_millis(100);

/// Why a worktree's cleanup commands did not end well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanupFailure {
    /// "npm run down exited with code 1".
    pub why: String,
    /// The end of what they printed.
    pub lines: Vec<String>,
}

/// Whether `folder` is `path` or inside it, whichever name each goes by.
fn is_in(folder: &Path, path: &Path) -> bool {
    folder.starts_with(path)
        || matches!(
            (folder.canonicalize(), path.canonicalize()),
            (Ok(folder), Ok(path)) if folder.starts_with(&path)
        )
}

/// The live chats, in any window, that work in the worktree at `path`: the chats that made it
/// or entered it, and the chats of a window that has the folder open as its project.
pub fn chats_in(path: &Path, cx: &App) -> Vec<Entity<AgentView>> {
    let Some(chats) = chats_list::chats_read(cx) else {
        return Vec::new();
    };
    chats
        .live()
        .into_iter()
        .filter(|chat| {
            let chat = chat.read(cx);
            match chat.chat_worktree() {
                // An ended chat works nowhere, though it still names its folder.
                Some(_) if chat.worktree_ended().is_some() => false,
                Some(worktree) => is_in(&worktree.path, path),
                // One on another machine works in none of these.
                None if chat.session().there().is_some() => false,
                None => is_in(chat.session().cwd(), path),
            }
        })
        .collect()
}

/// What runs in the worktree at `path` now, in any chat; `None`: nothing does.
pub fn busy_in(path: &Path, cx: &App) -> Option<Busy> {
    let chats = chats_in(path, cx);
    let any = |is: fn(&AgentView) -> bool| chats.iter().any(|chat| is(chat.read(cx)));
    if any(|chat| matches!(State::of(chat.activity()), State::Working | State::NeedsYou)) {
        Some(Busy::Agent)
    } else if any(|chat| chat.setup_running() || chat.cleanup_pending()) {
        Some(Busy::Setup)
    } else if any(|chat| chat.worktree_busy().is_some() || chat.worktree.pull.running()) {
        Some(Busy::Merge)
    } else {
        None
    }
}

/// Runs the project's cleanup commands in `worktree` (`glint.agent.worktreeCleanup`), when it
/// has some and the folder is trusted. Dropping the task stops them.
pub fn run_cleanup(
    worktree: &WorktreeInfo,
    options: &WorktreeOptions,
    cx: &mut App,
) -> Task<Result<(), CleanupFailure>> {
    let locale = glint_ui::locale(cx);
    let key = options.cleanup.clone();
    let worktree = worktree.clone();
    cx.spawn(async move |cx| {
        let project = worktree.project.clone();
        let folder = worktree.cwd.clone();
        let (cleanup, trusted) = cx
            .background_spawn(async move {
                let cleanup =
                    sources::find_cleanup(key.as_ref(), &project, Platform::native(), locale);
                let trusted = matches!(cleanup, Ok(None)) || acp::starts_in(&folder);
                (cleanup, trusted)
            })
            .await;
        let commands = match cleanup {
            // An untrusted folder runs nothing, and the removal goes on.
            Ok(None) => return Ok(()),
            _ if !trusted => return Ok(()),
            Ok(Some(cleanup)) => cleanup.commands,
            Err(error) => {
                return Err(CleanupFailure {
                    why: error.message,
                    lines: Vec::new(),
                });
            }
        };
        let run = SetupRun::start(SetupJob::new(
            commands.clone(),
            worktree.path.clone(),
            repository_of(&worktree),
            worktree.path.clone(),
        ));
        let _stop = StopOnDrop(run.stopper());
        let mut log = SetupLog::default();
        loop {
            while let Ok(event) = run.events().try_recv() {
                match event {
                    SetupEvent::Started(_) => {}
                    SetupEvent::Output(lines) => log.extend(lines),
                    SetupEvent::Ended(SetupEnd::Done) => return Ok(()),
                    SetupEvent::Ended(end) => {
                        return Err(CleanupFailure {
                            why: end_reason(&end, &commands, locale).unwrap_or_default(),
                            lines: log
                                .tail(FAILED_LINES)
                                .0
                                .into_iter()
                                .map(str::to_owned)
                                .collect(),
                        });
                    }
                }
            }
            cx.background_executor().timer(POLL).await;
        }
    })
}

/// Removes `worktree`: the chats in it end, the dev servers in it stop, and git removes the
/// folder and its branch, when that is merged. The person agreed, or nothing is lost.
pub fn remove_worktree(
    worktree: &WorktreeInfo,
    git: &GitOptions,
    cx: &mut App,
) -> Task<Result<Removed, WorktreeError>> {
    let chats = chats_in(&worktree.path, cx);
    for chat in &chats {
        chat.update(cx, |chat, cx| {
            // No program may hold the folder while it goes (Windows refuses).
            chat.session.end_agent();
            chat.worktree.removing = true;
            cx.notify();
        });
    }
    let stopped = super::preview::stop_in(&worktree.path, cx);
    let (project, path, git) = (worktree.project.clone(), worktree.path.clone(), git.clone());
    cx.spawn(async move |cx| {
        stopped.await;
        let done = cx
            .background_spawn(async move { remove_and_forget(&project, &path, &git) })
            .await;
        cx.update(|cx| {
            for chat in &chats {
                chat.update(cx, |chat, cx| {
                    chat.worktree.removing = false;
                    if done.is_ok() && chat.worktree.worktree.is_some() {
                        chat.worktree.ended = Some(Ended::Removed);
                        chat.worktree.preview = None;
                    }
                    cx.notify();
                });
            }
        });
        done
    })
}

/// git removes the worktree at `path`, and Glint's snapshots of its files go with it, with those of
/// any other worktree of the project gone meanwhile.
pub(super) fn remove_and_forget(
    project: &Path,
    path: &Path,
    git: &GitOptions,
) -> Result<Removed, WorktreeError> {
    let removed = git_worktree::remove(project, path, git)?;
    if let Err(error) = glint_agent::checkpoint::forget_gone(project, &rewind::checkpoint_git(git))
    {
        log::warn!("the removed worktree's snapshots stay: {error}");
    }
    Ok(removed)
}

/// The worktree that was at `was` is back as `worktree`: the open chats that ended with it go
/// on in it. `true`: one of them runs its setup; `false`: no chat of it is open.
pub fn worktree_is_back(was: &[PathBuf], worktree: &WorktreeInfo, cx: &mut App) -> bool {
    let Some(chats) = chats_list::chats_read(cx) else {
        return false;
    };
    let ended: Vec<Entity<AgentView>> = chats
        .live()
        .into_iter()
        .filter(|chat| {
            let chat = chat.read(cx);
            matches!(chat.worktree_ended(), Some(Ended::Removed | Ended::Gone(_)))
                && chat
                    .chat_worktree()
                    .is_some_and(|own| was.contains(&own.path) || own.path == worktree.path)
        })
        .collect();
    for (index, chat) in ended.iter().enumerate() {
        chat.update(cx, |chat, cx| {
            chat.take_worktree(worktree.clone(), cx);
            // One of them is enough for the folder's setup.
            if index == 0 {
                chat.set_up_again(cx);
            }
        });
    }
    !ended.is_empty()
}

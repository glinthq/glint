//! The open windows, as the app's features know them: what a feature may ask of a project
//! window ([`ProjectWindow`]), which windows are open and which one is in front.
//!
//! A window's workspace is put together from the features, so a feature cannot name it. The
//! workspace answers for itself ([`track`]), and a feature reaches a window through here.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_agent::children::server::Request;
use glint_agent_ui::agent::AgentView;
use gpui_kit::{AnyWeakEntity, AnyWindowHandle, App, Entity, Global, Window};

use crate::notifications::Notification;

/// What a feature may ask of a project window. Asked of one that is gone, nothing happens.
pub trait ProjectWindow {
    /// The window's view.
    fn view(&self) -> AnyWeakEntity;
    /// Its folder.
    fn root(&self, cx: &App) -> Option<PathBuf>;
    /// The project whose main chat it has.
    fn main_project(&self, cx: &App) -> Option<PathBuf>;
    /// Whether it has a tab of `chat`.
    fn shows_chat(&self, chat: &Entity<AgentView>, cx: &App) -> bool;
    /// Whether `chat` is drawn: a tab in front, with its island shown.
    fn draws_chat(&self, chat: &Entity<AgentView>, cx: &App) -> bool;
    /// Shows a notification.
    fn notify(&self, notification: Notification, cx: &mut App);
    /// A new chat in `root`, in no tab.
    fn new_chat_without_tab(
        &self,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<AgentView>>;
    /// Shows task `number` of `folder` (`None`: the window's own) in the Work panel.
    fn show_task(&self, folder: Option<&Path>, number: u32, window: &mut Window, cx: &mut App);
    /// The Chats tools follow the projects' main chats.
    fn sync_chats_lists(&self, cx: &mut App);
    /// Says that the main chat's record, put `aside`, could not be read.
    fn say_main_chat_unread(&self, aside: &Path, cx: &mut App);
    /// Reads the tasks of the window's own folder again, and follows them from now on.
    fn follow_own_work(&self, cx: &mut App);
    /// The task folder and the numbering of the window's own folder.
    fn own_work_config(&self, cx: &App) -> Option<glint_tasks::Config>;
    /// Answers the main chat's `request` for the list of tasks, once they are read.
    fn list_tasks_for(&self, request: Request, cx: &mut App);
}

/// An open project window.
#[derive(Clone)]
pub struct OpenWindow {
    /// The system's window.
    pub handle: AnyWindowHandle,
    /// What it answers to.
    pub project: Rc<dyn ProjectWindow>,
}

impl OpenWindow {
    fn is_open(&self) -> bool {
        self.project.view().upgrade().is_some()
    }
}

/// Every open project window, in the order they opened.
#[derive(Default)]
struct OpenWindows {
    windows: Vec<OpenWindow>,
    quitting: bool,
    /// The window the person was in last.
    used_last: Option<AnyWindowHandle>,
}

impl Global for OpenWindows {}

/// Registers a window.
pub fn track(window: OpenWindow, cx: &mut App) {
    let open = cx.default_global::<OpenWindows>();
    open.windows.retain(OpenWindow::is_open);
    open.windows.push(window);
}

/// The open project windows.
pub fn open_windows(cx: &App) -> Vec<OpenWindow> {
    cx.try_global::<OpenWindows>()
        .map(|open| {
            let windows = open.windows.iter();
            windows.filter(|window| window.is_open()).cloned().collect()
        })
        .unwrap_or_default()
}

/// The window the person is in: the window in front, else the first window. `None` with no
/// window at all.
pub fn front_window(cx: &App) -> Option<OpenWindow> {
    let active = cx.active_window();
    let windows = open_windows(cx);
    let front = windows.iter().find(|w| Some(w.handle) == active);
    front.or(windows.first()).cloned()
}

/// The folders of the open project windows, the window the person is in first.
pub fn open_roots(cx: &App) -> Vec<PathBuf> {
    let active = cx.active_window();
    let mut windows = open_windows(cx);
    windows.sort_by_key(|window| Some(window.handle) != active);
    windows
        .into_iter()
        .filter_map(|window| window.project.root(cx))
        .collect()
}

/// How many windows have a tab of `chat` (one chat in two windows is one session).
pub fn windows_showing(chat: &Entity<AgentView>, cx: &App) -> usize {
    open_windows(cx)
        .iter()
        .filter(|window| window.project.shows_chat(chat, cx))
        .count()
}

/// Whether `chat` is drawn in the window that is active: a tab in front with its island
/// shown.
pub fn on_screen(chat: &Entity<AgentView>, cx: &App) -> bool {
    let Some(active) = cx.active_window() else {
        return false;
    };
    open_windows(cx)
        .iter()
        .any(|window| window.handle == active && window.project.draws_chat(chat, cx))
}

/// Notes that the person is in `window` (it came to the front).
pub fn note_used(window: AnyWindowHandle, cx: &mut App) {
    cx.default_global::<OpenWindows>().used_last = Some(window);
}

/// The window the person was in last.
pub fn used_last(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<OpenWindows>()?.used_last
}

/// Whether Glint is quitting (⌘Q, Restart to Update): windows that close now were open at
/// quit.
pub fn is_quitting(cx: &App) -> bool {
    cx.try_global::<OpenWindows>()
        .is_some_and(|open| open.quitting)
}

/// Says whether Glint is quitting.
pub fn set_quitting(quitting: bool, cx: &mut App) {
    cx.default_global::<OpenWindows>().quitting = quitting;
}

/// Shows a notification in the window the user is in: the window in front (the first one
/// otherwise). Deferred, so it also works from inside that window's own event.
pub fn notify_active(notification: Notification, cx: &mut App) {
    cx.defer(move |cx| match front_window(cx) {
        Some(front) => {
            let notified = front.handle.update(cx, |_, _, cx| {
                front.project.notify(notification, cx);
            });
            if notified.is_err() {
                log::warn!("the active window closed before it could be used");
            }
        }
        None => log::info!("no window for: {}", notification.title),
    });
}

//! The windows' side of [`glint_base::windows`]: a workspace answers what the features ask of a
//! window, and windows open here, one per folder.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_agent::children::server::Request;
use glint_agent_ui::agent::AgentView;
use glint_ui::TitleBar;
use gpui_kit::{
    AnyWeakEntity, AnyWindowHandle, App, AppContext as _, Bounds, Entity, Focusable as _, Global,
    Task, WeakEntity, Window, WindowBounds, WindowOptions, px, size,
};

use super::{Workspace, WorkspaceOptions};
use glint_base::item::OpenMode;
use glint_base::notifications::Notification;
use glint_base::windows::{self, OpenWindow, ProjectWindow};
use glint_tabs::items::tools::AgentItem;
use glint_work::host::work_asks::WorkRunner as _;

/// A workspace as the features know it. A type of its own: the traits are the lower crates', and a crate
/// may implement them only for its own types.
pub(crate) struct WorkspaceWindow(pub(crate) WeakEntity<Workspace>);

impl ProjectWindow for WorkspaceWindow {
    fn view(&self) -> AnyWeakEntity {
        self.0.clone().into()
    }

    fn root(&self, cx: &App) -> Option<PathBuf> {
        self.0.upgrade()?.read(cx).root(cx)
    }

    fn main_project(&self, cx: &App) -> Option<PathBuf> {
        let workspace = self.0.upgrade()?;
        workspace.read(cx).main_project().map(Path::to_path_buf)
    }

    fn shows_chat(&self, chat: &Entity<AgentView>, cx: &App) -> bool {
        self.0
            .upgrade()
            .is_some_and(|workspace| workspace.read(cx).shows_chat(chat, cx))
    }

    fn draws_chat(&self, chat: &Entity<AgentView>, cx: &App) -> bool {
        self.0.upgrade().is_some_and(|workspace| {
            let workspace = workspace.read(cx);
            workspace.items_of::<AgentItem>(cx).iter().any(|item| {
                item.read(cx).tool() == chat && workspace.is_in_sight(item.entity_id(), cx)
            })
        })
    }

    fn notify(&self, notification: Notification, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| workspace.notify(notification, cx))
            .ok();
    }

    fn new_chat_without_tab(
        &self,
        root: Option<PathBuf>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<AgentView>> {
        self.0
            .update(cx, |workspace, cx| {
                workspace.new_chat_without_tab(root, window, cx)
            })
            .ok()
    }

    fn show_task(&self, number: u32, window: &mut Window, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| workspace.show_task(number, window, cx))
            .ok();
    }

    fn sync_chats_lists(&self, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| workspace.sync_chats_lists(cx))
            .ok();
    }

    fn say_main_chat_unread(&self, aside: &Path, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| {
                workspace.say_main_chat_unread(aside, cx)
            })
            .ok();
    }

    fn follow_own_work(&self, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| workspace.follow_own_work(cx))
            .ok();
    }

    fn own_work_config(&self, cx: &App) -> Option<glint_tasks::Config> {
        Some(self.0.upgrade()?.read(cx).own_work_config(cx))
    }

    fn list_tasks_for(&self, request: Request, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| workspace.list_tasks_for(request, cx))
            .ok();
    }
}

/// The folders whose window is being opened (a window opens on a later turn of the event loop),
/// each with the requests for the same folder that came meanwhile: they get the window once it is
/// there instead of opening a second one.
#[derive(Default)]
struct Opening(Vec<(PathBuf, Vec<futures_channel::oneshot::Sender<Opened>>)>);

impl Global for Opening {}

/// The workspace of `window`.
fn workspace_of(window: &OpenWindow) -> Option<Entity<Workspace>> {
    window.project.view().upgrade()?.downcast().ok()
}

/// The open project windows, each with its workspace.
pub fn open_windows(cx: &App) -> Vec<(AnyWindowHandle, Entity<Workspace>)> {
    windows::open_windows(cx)
        .iter()
        .filter_map(|window| Some((window.handle, workspace_of(window)?)))
        .collect()
}

/// The open project windows' workspaces.
pub fn open_workspaces(cx: &App) -> Vec<Entity<Workspace>> {
    let windows = open_windows(cx).into_iter();
    windows.map(|(_, workspace)| workspace).collect()
}

/// [`windows::front_window`] with its workspace.
pub fn front_window(cx: &App) -> Option<(AnyWindowHandle, Entity<Workspace>)> {
    let front = windows::front_window(cx)?;
    Some((front.handle, workspace_of(&front)?))
}

/// What `glint <path>` asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchTarget {
    /// The folder to open.
    pub root: Option<PathBuf>,
    /// A file to open in it.
    pub file: Option<PathBuf>,
}

/// The folder to open for a single file: the nearest ancestor with a `.git`,
/// otherwise the file's directory.
pub fn workspace_root_for(file: &Path) -> PathBuf {
    let dir = file.parent().unwrap_or(file);
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .unwrap_or(dir)
        .to_path_buf()
}

/// A project window and its workspace.
pub type Opened = Option<(AnyWindowHandle, WeakEntity<Workspace>)>;

/// Registers a window's workspace for ⌘Q (unsaved changes, layouts) and routes the
/// platform's close request (red traffic light) through its unsaved-changes question.
pub fn track_workspace(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let weak = workspace.downgrade();
    windows::track(
        OpenWindow {
            handle: window.window_handle(),
            project: Rc::new(WorkspaceWindow(weak.clone())),
        },
        cx,
    );
    // Which projects have a window: their main chats are woken.
    glint_tabs::main_chat::windows_changed(cx);
    glint_base::panel::sources_changed(cx);
    cx.observe_release(workspace, |_, cx| {
        glint_base::panel::sources_changed(cx);
        glint_tabs::main_chat::windows_changed(cx)
    })
    .detach();
    // Unsaved changes keep the window open until the user answers.
    window.on_window_should_close(cx, move |window, cx| {
        weak.update(cx, |ws, cx| ws.should_close(window, cx))
            .unwrap_or(true)
    });
}

/// The project window of `root` (`None`: a window with no folder), brought to the front, or opened
/// when there is none; then `then` runs on its workspace. Never a second window for a folder that
/// is open already.
fn in_project_window(
    root: Option<PathBuf>,
    then: impl FnOnce(&mut Workspace, &mut Window, &mut gpui_kit::Context<Workspace>) + 'static,
    cx: &mut App,
) {
    let found = match &root {
        Some(root) => window_with_root(root, None, cx),
        None => {
            let mut windows = open_windows(cx).into_iter();
            windows
                .find(|(_, workspace)| workspace.read(cx).root(cx).is_none())
                .map(|(handle, workspace)| (handle, workspace.downgrade()))
        }
    };
    match found {
        Some((handle, workspace)) => run_in_window(handle, workspace, then, cx),
        None => {
            // A window opens on a later turn of the event loop (GPUI 0.3.16): `then` runs on it
            // once it is there, and not at all when the platform refused to open one.
            let opening = open_window(root, cx);
            cx.spawn(async move |cx| {
                if let Some((handle, workspace)) = opening.await {
                    cx.update(|cx| run_in_window(handle, workspace, then, cx));
                }
            })
            .detach();
        }
    }
}

/// Brings `handle` to the front and runs `then` on its `workspace`.
fn run_in_window(
    handle: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
    then: impl FnOnce(&mut Workspace, &mut Window, &mut gpui_kit::Context<Workspace>) + 'static,
    cx: &mut App,
) {
    let done = handle.update(cx, |_, window, cx| {
        window.activate_window();
        workspace.update(cx, |ws, cx| then(ws, window, cx))
    });
    if done.is_ok() {
        cx.activate(true);
    }
}

/// `chat` in front, its window brought to the front (a click on its notification): in a window that
/// shows it, else as a tab of the window used last. With no window open, a window of the chat's
/// project opens for it.
pub fn bring_chat_to_front(chat: Entity<glint_agent_ui::agent::AgentView>, cx: &mut App) {
    let windows = open_windows(cx);
    let used_last = windows::used_last(cx);
    let showing = windows
        .iter()
        .find(|(_, workspace)| workspace.read(cx).shows_chat(&chat, cx))
        .cloned();
    let target = showing
        .or_else(|| {
            windows
                .iter()
                .find(|(handle, _)| Some(*handle) == used_last)
                .cloned()
        })
        .or_else(|| windows.first().cloned());
    let Some((handle, workspace)) = target else {
        let root = chat.read(cx).root().map(std::path::Path::to_path_buf);
        in_project_window(
            root,
            move |ws, window, cx| ws.show_chat(chat, window, cx),
            cx,
        );
        return;
    };
    let done = handle.update(cx, |_, window, cx| {
        window.activate_window();
        workspace.update(cx, |ws, cx| ws.show_chat_here(&chat, None, window, cx))
    });
    if done.is_ok() {
        cx.activate(true);
    }
}

/// Trusts `root` (a chat's Trust Folder in the Agents window): its project windows take it
/// as their own Trust Folder does, and every chat working there.
pub fn trust_folder(root: &Path, cx: &mut App) {
    let mut trusted_by_a_window = false;
    for workspace in open_workspaces(cx) {
        if workspace
            .read(cx)
            .root(cx)
            .is_some_and(|open| canonical(&open) == canonical(root))
        {
            workspace.update(cx, |ws, cx| ws.trust_workspace(cx));
            trusted_by_a_window = true;
        }
    }
    if !trusted_by_a_window {
        if let Err(error) = glint_base::persistence::trust_folder(root) {
            log::warn!("trusted.json: {error}");
        }
        // The folder's servers and linters may run now, in every window that shows it.
        if let Some(host) = glint_project_host::project_host::ProjectHost::existing(root, cx) {
            host.update(cx, |host, cx| host.trusted_now(cx));
        }
    }
    let chats = glint_agent_ui::agent::chats_list::chats(cx).read(cx).live();
    for chat in chats {
        if chat
            .read(cx)
            .root()
            .is_some_and(|folder| canonical(folder) == canonical(root))
        {
            chat.update(cx, |chat, cx| chat.folder_trust_changed(cx));
        }
    }
}

/// Window options: custom title bar, 1440×900 (or 90% of a smaller screen),
/// minimum 960×600.
pub fn window_options(cx: &App) -> WindowOptions {
    let theme = glint_theme::theme(cx);
    let mut options = TitleBar::window_options(theme, glint_theme::platform(cx));
    let display = cx.primary_display().map(|d| d.bounds().size);
    let (w, h) = match display {
        Some(screen) => (
            f32::from(screen.width * 0.9).min(1440.),
            f32::from(screen.height * 0.9).min(900.),
        ),
        None => (1440., 900.),
    };
    options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
        None,
        size(px(w), px(h)),
        cx,
    )));
    options.window_min_size = Some(size(px(960.), px(600.)));
    options.app_id = Some("dev.glint.Glint".into());
    // Only an X11 window is given its icon this way (GPUI ignores it elsewhere).
    if cfg!(target_os = "linux") {
        options.icon = crate::brand::window_icon();
    }
    options
}

/// Opens a window on `root` (welcome page without one), or brings the one that has it to
/// the front. A new window opens on a later turn of the event loop; the task gives the
/// window, none when the platform refused to open one.
pub fn open_window(root: Option<PathBuf>, cx: &mut App) -> Task<Opened> {
    open_target(LaunchTarget { root, file: None }, cx)
}

/// The window that has `root` open, if any (paths compared after resolving symlinks,
/// so `~/p` and `/Users/me/p/` are the same folder). `except` leaves one window out
/// (the caller's own, which is being updated and cannot be read).
pub fn window_with_root(
    root: &Path,
    except: Option<AnyWindowHandle>,
    cx: &mut App,
) -> Option<(AnyWindowHandle, WeakEntity<Workspace>)> {
    let wanted = canonical(root);
    let found = windows::open_windows(cx).into_iter().find(|open| {
        Some(open.handle) != except
            && open
                .project
                .root(cx)
                .is_some_and(|r| canonical(&r) == wanted)
    })?;
    Some((found.handle, workspace_of(&found)?.downgrade()))
}

pub(super) fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Brings the window of `workspace` to the front (and opens `file` in it), as VS Code
/// does when a folder that is already open is opened again.
fn focus_existing(
    handle: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
    file: Option<PathBuf>,
    cx: &mut App,
) -> bool {
    let result = handle.update(cx, |_, window, cx| {
        window.activate_window();
        if let Some(file) = &file {
            workspace
                .update(cx, |ws, cx| {
                    ws.open_path(file, OpenMode::Permanent, None, window, cx)
                })
                .ok();
        }
    });
    if result.is_ok() {
        cx.activate(true);
    }
    result.is_ok()
}

/// Opens a window for a launch target (folder and optional file). A folder that is
/// already open in a window, or whose window is being opened, brings that window to the
/// front instead. A new window opens on a later turn of the event loop; the task gives the
/// window, none when the platform refused to open one.
pub fn open_target(target: LaunchTarget, cx: &mut App) -> Task<Opened> {
    if let Some(root) = &target.root {
        if let Some((handle, workspace)) = window_with_root(root, None, cx)
            && focus_existing(handle, workspace.clone(), target.file.clone(), cx)
        {
            return Task::ready(Some((handle, workspace)));
        }
        // Asked again before its window is there: wait for that window.
        let wanted = canonical(root);
        let opening = &mut cx.default_global::<Opening>().0;
        if let Some((_, waiting)) = opening.iter_mut().find(|(r, _)| *r == wanted) {
            let (tx, rx) = futures_channel::oneshot::channel();
            waiting.push(tx);
            let file = target.file.clone();
            return cx.spawn(async move |cx| {
                let (handle, workspace) = rx.await.ok().flatten()?;
                cx.update(|cx| focus_existing(handle, workspace.clone(), file, cx))
                    .then_some((handle, workspace))
            });
        }
        opening.push((wanted, Vec::new()));
    }
    let pending = target.root.as_deref().map(canonical);
    let flags = glint_base::persistence::load_flags();
    let options = WorkspaceOptions {
        first_run: !flags.onboarding_done,
        ..WorkspaceOptions::default()
    };
    let window_options = window_options(cx);
    let opening = gpui_kit::open_window(window_options, cx, move |window, cx| {
        crate::timing::mark("window created");
        let workspace = cx.new(|cx| Workspace::new(target.root.clone(), options, window, cx));
        crate::timing::mark("workspace built");
        if let Some(file) = &target.file {
            workspace.update(cx, |ws, cx| {
                ws.open_path(file, OpenMode::Permanent, None, window, cx)
            });
        }
        track_workspace(&workspace, window, cx);
        let focus = workspace.read(cx).focus_handle(cx);
        if window.focused(cx).is_none() {
            window.focus(&focus, cx);
        }
        workspace
    });
    cx.spawn(async move |cx| {
        let opened = match opening.await {
            Ok((handle, workspace)) => Some((handle, workspace.downgrade())),
            Err(error) => {
                log::error!("cannot open a window: {error:#}");
                None
            }
        };
        cx.update(|cx| {
            if opened.is_some() {
                measure_traffic_lights(cx);
                cx.activate(true);
            }
            if let Some(pending) = pending {
                let opening = &mut cx.default_global::<Opening>().0;
                if let Some(ix) = opening.iter().position(|(r, _)| *r == pending) {
                    let (_, waiting) = opening.swap_remove(ix);
                    for tx in waiting {
                        // A request that was dropped no longer waits for the window.
                        tx.send(opened.clone()).ok();
                    }
                }
            }
        });
        opened
    })
}

/// Reads how wide the native traffic lights are, once a window has them, so
/// the title bar leaves them room (their size changed with macOS 26).
fn measure_traffic_lights(cx: &mut App) {
    if cx.has_global::<glint_ui::TrafficLights>() {
        return;
    }
    if let Some(span) = crate::brand::traffic_light_span() {
        cx.set_global(glint_ui::TrafficLights { span: px(span) });
        cx.refresh_windows();
    }
}

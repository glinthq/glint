//! The workspace's side of Git: Clone: the URL picker, the folder to clone into, git's progress in
//! a notification with Cancel, and opening the clone.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use glint_project::git::clone::{self as git_clone, CloneError, CloneEvent};
use glint_ui::picker::{Picker, PickerOverlay};
use gpui_kit::{
    AnyElement, AppContext as _, Context, DismissEvent, Entity, FocusHandle, IntoElement,
    Subscription, Window,
};

use super::Workspace;
use glint_base::config;
use glint_base::notifications::Notification;
use glint_pickers::clone_picker::{ClonePicker, CloneRepository};

/// The notification button that stops a clone; its argument is the notification's id.
pub const CANCEL_CLONE_COMMAND: &str = "glint.git.cancelClone";

/// The open Git: Clone picker.
pub(super) struct ClonePickerState {
    picker: Entity<Picker<ClonePicker>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

/// A clone in progress: the notification that shows it, and the flag that stops it.
pub(super) struct RunningClone {
    notification: u64,
    cancel: Arc<AtomicBool>,
}

/// `~/x` and `~` as the home folder; other text as it is.
fn expand_home(text: &str) -> PathBuf {
    let home = dirs::home_dir();
    match (text.strip_prefix('~'), home) {
        (Some(""), Some(home)) => home,
        (Some(rest), Some(home)) if rest.starts_with(['/', '\\']) => home.join(&rest[1..]),
        _ => PathBuf::from(text),
    }
}

/// The Git: Clone picker, the folder chosen last and the clones running, of a window.
pub(crate) struct CloneState {
    picker: Option<ClonePickerState>,
    /// The folder chosen last time (`state.json`), when kept.
    folder: Option<PathBuf>,
    running: Vec<RunningClone>,
}

impl CloneState {
    /// A window's: the folder chosen last read when `persist`.
    pub(crate) fn new(persist: bool) -> Self {
        Self {
            picker: None,
            folder: if persist {
                glint_base::persistence::load_flags().clone_folder
            } else {
                None
            },
            running: Vec::new(),
        }
    }
}

/// A window that runs Git: Clone: a project window and the Agents window. Each says how it shows
/// notices and what opening the clone is; the rest is one implementation.
pub(crate) trait CloneWindow: Sized + 'static {
    /// The window's clone state.
    fn clone_state(&mut self) -> &mut CloneState;
    /// The window's clone state, to read.
    fn clone_state_ref(&self) -> &CloneState;
    /// Whether the folder chosen is kept for next time (not in tests).
    fn clone_persist(&self) -> bool;
    /// Whether pickers animate.
    fn clone_animate(&self) -> bool;
    /// Closes the window's other pickers and menus before the picker opens.
    fn clone_clear_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Gives the keyboard back when nothing had it before the picker opened.
    fn clone_focus_home(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Says `notification` in this window.
    fn clone_say(&mut self, notification: Notification, cx: &mut Context<Self>);
    /// Shows `notification` and returns its id, for its progress to replace it.
    fn clone_push_notice(&mut self, notification: Notification, cx: &mut Context<Self>) -> u64;
    /// Shows `notification` in place of notice `id`, keeping its toast.
    fn clone_replace_notice(&mut self, id: u64, notification: Notification, cx: &mut Context<Self>);
    /// Takes notice `id` away.
    fn clone_remove_notice(&mut self, id: u64, cx: &mut Context<Self>);
    /// Opens the finished clone at `dest`.
    fn clone_open(&mut self, dest: PathBuf, window: &mut Window, cx: &mut Context<Self>);

    /// The folder a clone goes into without asking: `git.defaultCloneDirectory` when set,
    /// else the one chosen last time.
    fn known_clone_folder(&self, cx: &gpui_kit::App) -> Option<PathBuf> {
        let setting = config::settings(cx)
            .explorer
            .default_clone_directory
            .clone();
        let setting = setting.trim();
        if !setting.is_empty() {
            return Some(expand_home(setting));
        }
        self.clone_state_ref().folder.clone()
    }

    /// Opens Git: Clone, or closes it when it is open.
    fn open_clone_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clone_state().picker.is_some() {
            self.close_clone_picker(window, cx);
            return;
        }
        self.clone_clear_overlays(window, cx);
        let this = cx.entity().downgrade();
        let host: glint_pickers::clone_picker::CloneHost =
            std::rc::Rc::new(move |url, folder, window, cx| {
                this.update(cx, |this, cx| {
                    this.clone_repository(url, folder, window, cx)
                })
                .ok();
            });
        let delegate = ClonePicker::new(
            Some(host),
            self.known_clone_folder(cx),
            glint_ui::locale(cx),
        );
        let animate = self.clone_animate();
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_clone_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.clone_state().picker = Some(ClonePickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes Git: Clone, giving the focus back.
    fn close_clone_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.clone_state().picker.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.clone_focus_home(window, cx),
            }
            cx.notify();
        }
    }

    /// The open Git: Clone picker.
    fn clone_picker(&self) -> Option<&Entity<Picker<ClonePicker>>> {
        self.clone_state_ref().picker.as_ref().map(|s| &s.picker)
    }

    /// Clones `url` into `folder`, or into a folder asked for in the system's dialog when
    /// `folder` is `None` (remembered for next time).
    fn clone_repository(
        &mut self,
        url: String,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(folder) = folder {
            self.start_clone(url, &folder, window, cx);
            return;
        }
        let paths = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Clone Here".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                this.remember_clone_folder(&folder);
                this.start_clone(url, &folder, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Keeps the folder a clone went into for the next one (`state.json`).
    fn remember_clone_folder(&mut self, folder: &Path) {
        self.clone_state().folder = Some(folder.to_path_buf());
        if self.clone_persist() {
            let folder = folder.to_path_buf();
            if let Err(error) =
                glint_base::persistence::update_flags(|flags| flags.clone_folder = Some(folder))
            {
                log::warn!("cannot remember the clone folder: {error}");
            }
        }
    }

    /// Runs `git clone` of `url` into `folder/<name>`: its progress in a notification with
    /// Cancel, then the clone opens (here when this window has no folder).
    fn start_clone(
        &mut self,
        url: String,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = git_clone::repository_name(&url) else {
            self.clone_say(Notification::error("Not a repository URL").message(url), cx);
            return;
        };
        let dest = folder.join(&name);
        let id = self.clone_push_notice(Notification::info(format!("Cloning {name}…")), cx);
        // The notification while git runs: its progress, and Cancel, whose argument is the
        // notification's own id so the button finds this clone.
        let running = {
            let name = name.clone();
            move |message: String| {
                Notification::info(format!("Cloning {name}…"))
                    .message(message)
                    .action_with("Cancel", CANCEL_CLONE_COMMAND, id.to_string())
                    .changing()
            }
        };
        self.clone_replace_notice(id, running(glint_base::item::tilde_path(&dest)), cx);
        // Credentials and host keys are asked in Glint; the person's own git setup applies
        // (their credential helpers, `PATH`), as it does in a folder they trust.
        let handle = git_clone::spawn(url, dest.clone(), glint_base::project::git_options(true));
        self.clone_state().running.push(RunningClone {
            notification: id,
            cancel: handle.cancel_flag(),
        });
        cx.spawn_in(window, async move |this, cx| {
            let events = handle.events().clone();
            let result = loop {
                let events = events.clone();
                let (batch, ended) = cx
                    .background_spawn(async move {
                        let mut batch = Vec::new();
                        match events.recv_timeout(Duration::from_millis(100)) {
                            Ok(first) => {
                                batch.push(first);
                                batch.extend(events.try_iter());
                                (batch, false)
                            }
                            Err(crossbeam_channel::RecvTimeoutError::Timeout) => (batch, false),
                            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => (batch, true),
                        }
                    })
                    .await;
                let mut last = None;
                let mut done = None;
                for event in batch {
                    match event {
                        CloneEvent::Progress(step) => last = Some(step.label()),
                        CloneEvent::Done(result) => done = Some(result),
                    }
                }
                if let Some(step) = last {
                    let shown = this.update(cx, |this, cx| {
                        this.clone_replace_notice(id, running(step), cx);
                    });
                    if shown.is_err() {
                        // The window closed: the clone stops with it.
                        handle.cancel_flag().store(true, Ordering::Relaxed);
                    }
                }
                if let Some(result) = done {
                    break result;
                }
                if ended {
                    break Err(CloneError::Cancelled);
                }
            };
            this.update_in(cx, |this, window, cx| {
                this.clone_state()
                    .running
                    .retain(|clone| clone.notification != id);
                this.clone_remove_notice(id, cx);
                match result {
                    Ok(()) => this.clone_open(dest, window, cx),
                    Err(CloneError::Cancelled) => {
                        this.clone_say(Notification::info("Clone cancelled"), cx)
                    }
                    Err(error) => this.clone_say(
                        Notification::error(format!("Could not clone {name}"))
                            .message(error.summary()),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Cancel on a clone's notification: git stops, and what it wrote goes.
    fn cancel_clone(&mut self, argument: Option<&str>, cx: &mut Context<Self>) {
        let id = argument.and_then(|a| a.parse::<u64>().ok());
        for clone in &self.clone_state_ref().running {
            if Some(clone.notification) == id {
                clone.cancel.store(true, Ordering::Relaxed);
            }
        }
        cx.notify();
    }

    fn render_clone_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.clone_picker()?.clone();
        let this = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    this.update(cx, |this, cx| this.close_clone_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }
}

impl CloneWindow for Workspace {
    fn clone_state(&mut self) -> &mut CloneState {
        &mut self.git.clone
    }

    fn clone_state_ref(&self) -> &CloneState {
        &self.git.clone
    }

    fn clone_persist(&self) -> bool {
        self.options.persist
    }

    fn clone_animate(&self) -> bool {
        self.options.animate
    }

    fn clone_clear_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popup(window, cx);
        self.clear_overlay(window, cx);
    }

    fn clone_focus_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }

    fn clone_say(&mut self, notification: Notification, cx: &mut Context<Self>) {
        self.notify(notification, cx);
    }

    fn clone_push_notice(&mut self, notification: Notification, cx: &mut Context<Self>) -> u64 {
        let id = self.notices.notifications.push(notification);
        cx.notify();
        id
    }

    fn clone_replace_notice(
        &mut self,
        id: u64,
        notification: Notification,
        cx: &mut Context<Self>,
    ) {
        self.notices.notifications.replace(id, notification);
        cx.notify();
    }

    fn clone_remove_notice(&mut self, id: u64, cx: &mut Context<Self>) {
        self.notices.notifications.remove(id);
        cx.notify();
    }

    /// The clone opens here when this window has no folder, else in a new window.
    fn clone_open(&mut self, dest: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_workspace(dest, window, cx);
    }
}

/// Git: Clone of a project window, as callers outside this module call it.
impl Workspace {
    /// Opens Git: Clone, or closes it when it is open.
    pub fn open_clone_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        CloneWindow::open_clone_picker(self, window, cx)
    }

    /// Cancel on a clone's notification.
    pub(super) fn cancel_clone(&mut self, argument: Option<&str>, cx: &mut Context<Self>) {
        CloneWindow::cancel_clone(self, argument, cx)
    }

    pub(super) fn render_clone_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        CloneWindow::render_clone_picker(self, cx)
    }
}

/// Git: Clone's listener on a window's root (a project window's or the Agents window's).
pub(crate) fn clone_listeners<W: CloneWindow>(
    root: gpui_kit::Stateful<gpui_kit::Div>,
    cx: &mut Context<W>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    use gpui_kit::InteractiveElement as _;
    root.on_action(
        cx.listener(|this, _: &CloneRepository, window, cx| this.open_clone_picker(window, cx)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_home_folder_as_tilde() {
        if let Some(home) = dirs::home_dir() {
            assert_eq!(expand_home("~"), home);
            assert_eq!(expand_home("~/code"), home.join("code"));
        }
        assert_eq!(expand_home("/work"), PathBuf::from("/work"));
        assert_eq!(expand_home("~other"), PathBuf::from("~other"));
    }
}

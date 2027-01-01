//! The buttons of the notifications in the bell's list. A notification stays there long after it
//! was said, so its button may have nothing left to do: the extension it installs is installed, the
//! file it reloads was closed. Such a button is not in the list; the words are.

use std::path::Path;

use gpui_kit::{App, Context, Window};

use super::{Overlay, Workspace};
use glint_base::notifications::{DISMISS_COMMAND, NotificationAction};
use glint_base::updater;
use glint_extensions_ui::extensions_store as shop;
use glint_project_host::project_host::ProjectHost;
use glint_work::host::work_asks::{WorkCleanup as _, WorkTasks as _};

/// How long a notification's button has something to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lasts {
    /// It only opens something: always.
    Always,
    /// What it does can be seen in Glint's state: while that is still to be done.
    While(bool),
    /// Until it is pressed.
    Once,
}

impl Workspace {
    /// A button of a notification was pressed, in its toast or in the bell's list. The list
    /// closes as a menu does: what the button opens would come under it.
    pub(super) fn press_notice_button(
        &mut self,
        button: &NotificationAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popups.overlay == Some(Overlay::Notifications) {
            self.clear_overlay(window, cx);
        }
        if self.notice_button_lasts(button, cx) == Lasts::Once {
            self.notices.notifications.answered(button);
        }
        self.run_notification_action(&button.command, button.argument.as_deref(), window, cx);
    }

    /// Whether `button` is in the bell's list: not when a press would do nothing, or something
    /// else than it says.
    pub(super) fn offers_notice_button(&self, button: &NotificationAction, cx: &App) -> bool {
        self.notice_button_lasts(button, cx) != Lasts::While(false)
    }

    fn notice_button_lasts(&self, button: &NotificationAction, cx: &App) -> Lasts {
        let argument = button.argument.as_deref();
        match button.command.as_ref() {
            DISMISS_COMMAND
            | crate::crash_notice::OPEN_REPORT_COMMAND
            | crate::crash_notice::REPORT_ON_GITHUB_COMMAND
            | glint_base::extensions::NODE_GUIDE_COMMAND
            | glint_base::github::OPEN_STARTED_RUN_COMMAND
            | glint_base::github::TOKEN_SETTINGS_COMMAND
            | updater::NOTES_COMMAND
            | super::store_commands::SHOW_STORE_COMMAND
            | super::dev_tools::SHOW_TOOLS_COMMAND
            | "editor.action.formatDocument.multiple"
            | "editor.action.insertSnippet"
            | "glint.mcp.showServers"
            | "glint.mcp.useToken"
            | "glint.work.connectYouTrack"
            | "workbench.action.selectIconTheme"
            | "workbench.action.selectTheme" => Lasts::Always,

            // Reload discards the unsaved changes: after the conflict it would discard others
            // than those it asked about.
            super::integration::REVERT_COMMAND | super::integration::KEEP_COMMAND => {
                let document = argument.and_then(|path| self.document(Path::new(path)));
                Lasts::While(document.is_some_and(|document| document.read(cx).has_conflict()))
            }
            super::store_commands::INSTALL_COMMAND | super::dev_tools::INSTALL_COMMAND => {
                Lasts::While(argument.is_some_and(|id| may_install(id, cx)))
            }
            super::store_commands::IGNORE_RECOMMENDATION_COMMAND => Lasts::While(
                argument.is_some_and(|id| may_install(id, cx) && shop::offer_allowed(id, cx)),
            ),
            glint_base::extensions::ENABLE_COMMAND => {
                // "<extension>#<offer>" when a format waits for it.
                let id = argument.map(|id| id.split_once('#').map_or(id, |(id, _)| id));
                let off = glint_base::extensions::disabled_for(self.root(cx).as_deref(), cx);
                Lasts::While(id.is_some_and(|id| off.contains(id)))
            }
            super::trust::TRUST_COMMAND => {
                Lasts::While(self.may_trust(argument.map(Path::new), cx))
            }
            "glint.github.signIn" => {
                let actions = self.git.github.actions.read(cx);
                // Signed in, another sign-in helps when this one may not write.
                Lasts::While(!actions.signed_in(cx) || actions.read_only().is_some())
            }
            glint_base::github::RETRY_COMMAND => {
                Lasts::While(self.git.github.actions.read(cx).can_retry())
            }
            updater::RESTART_COMMAND => Lasts::While(updater::ready(cx).is_some()),
            glint_work::host::UNDO_COMMAND => {
                Lasts::While(self.can_undo_worktree_removal(argument))
            }
            glint_work::host::SHOW_KEPT_COMMAND => Lasts::While(self.has_kept_worktrees(argument)),
            "glint.work.moveTasksIntoGlint" | "glint.work.keepTasksFolder" => {
                Lasts::While(self.has_tasks_to_move())
            }
            "glint.work.convertTasks" => Lasts::While(self.has_tasks_in_the_old_format()),
            _ => Lasts::Once,
        }
    }

    /// Whether Trust Folder about `folder`, or about the window's own, is still to be answered: a
    /// window shows the folder, and it is not trusted.
    fn may_trust(&self, folder: Option<&Path>, cx: &App) -> bool {
        let host = match folder {
            Some(folder) => ProjectHost::existing(folder, cx),
            None => Some(self.folder.host.clone()),
        };
        host.is_some_and(|host| {
            let host = host.read(cx);
            host.root().is_some() && !host.folder_trusted()
        })
    }
}

/// Whether the extension `id` is neither installed nor being installed.
fn may_install(id: &str, cx: &App) -> bool {
    let installing = shop::peek(cx).is_some_and(|state| state.installing.contains_key(id));
    let listed = glint_base::extensions::glint_extensions(cx);
    !installing && !listed.iter().any(|listed| listed.record.id == id)
}

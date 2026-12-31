//! What extensions' code does in a window: its commands run from here, and its notifications,
//! questions, pick lists and files are shown here. The code itself runs in
//! [`glint_project_host::extension_host`], which calls this module on the main thread.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use glint_editor::Editor;
use glint_extension_host::{Level, PickItem};
use glint_ui::picker::{Picker, PickerOverlay};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, DismissEvent, Entity, FocusHandle, IntoElement as _,
    Subscription, Window,
};

use super::trust::TRUST_COMMAND;
use super::windows::WorkspaceWindow;
use super::{OpenMode, Workspace};
use glint_base::actions::RunExtensionCommand;
use glint_base::config;
use glint_base::item::Request;
use glint_base::notifications::{Notification, NotificationAction};
use glint_extensions_ui::extension_pick::ExtensionPick;
use glint_project_host::extension_host::{self, Answer, ExtensionWindow};
use glint_project_host::project_host::ProjectHost;
use glint_tabs::items::tools::cut_at_word;

/// The command of a question's buttons; its argument is the question and the button.
pub(super) const ANSWER_COMMAND: &str = "glint.extensions.answer";

/// A notification has room for three buttons.
const MOST_BUTTONS: usize = 3;

/// A button's label is a word or two; a longer one is cut.
const LONGEST_LABEL: usize = 32;

/// What extensions asked in this window.
#[derive(Default)]
pub(super) struct ExtensionQuestions {
    /// The questions not answered yet, by their number.
    asked: HashMap<u64, Question>,
    next: u64,
    pick: Option<OpenPick>,
}

struct Question {
    /// Its notification.
    notification: u64,
    answer: Answer<Option<u32>>,
}

struct OpenPick {
    picker: Entity<Picker<ExtensionPick>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

impl ExtensionWindow for WorkspaceWindow {
    fn is_open(&self) -> bool {
        self.0.upgrade().is_some()
    }

    fn host(&self, cx: &App) -> Option<Entity<ProjectHost>> {
        Some(self.0.upgrade()?.read(cx).host().clone())
    }

    fn active_editor(&self, cx: &App) -> Option<Entity<Editor>> {
        let item = self.0.upgrade()?.read(cx).active_editor(cx)?;
        Some(item.read(cx).editor().clone())
    }

    fn notify(&self, notification: Notification, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| workspace.notify(notification, cx))
            .ok();
    }

    fn say(
        &self,
        name: &str,
        level: Level,
        message: String,
        buttons: Vec<String>,
        answer: Option<Answer<Option<u32>>>,
        cx: &mut App,
    ) {
        self.0
            .update(cx, |workspace, cx| {
                workspace.show_extension_message(name, level, message, buttons, answer, cx)
            })
            .ok();
    }

    fn pick(
        &self,
        name: String,
        title: String,
        items: Vec<PickItem>,
        answer: Answer<Option<u32>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0
            .update(cx, |workspace, cx| {
                workspace.show_extension_pick(name, title, items, answer, window, cx)
            })
            .ok();
    }

    fn open(&self, path: &Path, place: Option<(u32, u32)>, window: &mut Window, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| {
                workspace.open_for_extension(path, place, window, cx)
            })
            .ok();
    }
}

impl Workspace {
    /// Runs the extension command `command` for this window.
    fn run_extension_code(
        &mut self,
        action: &RunExtensionCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let off = glint_base::extensions::disabled_for(self.root(cx).as_deref(), cx);
        let turned_off = cx
            .global::<glint_base::command_hub::CommandHub>()
            .extension_commands()
            .iter()
            .any(|command| {
                command.id == action.command.as_ref() && off.contains(&command.extension)
            });
        if turned_off {
            self.notify(
                Notification::info("This extension is off in this project"),
                cx,
            );
            return;
        }
        // A view can only change the document it was shown, even in an
        // untrusted folder. Never route a view action through run-command.
        if let Some(id) = cx
            .global::<glint_base::command_hub::CommandHub>()
            .extension_commands()
            .iter()
            .find(|command| command.id == action.command.as_ref())
            .and_then(|command| command.view.as_deref())
        {
            if let Some(view) = self.active_file_view(cx)
                && view.read(cx).view().id == id
            {
                view.update(cx, |view, cx| view.run_view_action(&action.command, cx));
            }
            return;
        }
        // As an extension's server: nothing of it runs before the folder is trusted.
        // Panels check Smart Mode against their own window's folder.
        if !super::extension_panels::registered(&action.command, cx)
            && !config::settings(cx).glint.smart_mode
        {
            self.notify(
                Notification::info("Extensions' commands do not run in this mode")
                    .message("glint.smartMode is off in your settings."),
                cx,
            );
            return;
        }
        let host = self.host().clone();
        let trusted = host.read(cx).root().is_none() || host.read(cx).folder_trusted();
        if !trusted {
            self.notify_about(
                Notification::info("This command waits for Trust Folder")
                    .message("Extensions run their commands only in a folder you trust.")
                    .action("Trust Folder", TRUST_COMMAND),
                &host,
                cx,
            );
            return;
        }
        if self.open_extension_panel(&action.command, window, cx) {
            return;
        }
        let asker = Rc::new(WorkspaceWindow(cx.weak_entity()));
        extension_host::run_command(&action.command, action.args.clone(), asker, window, cx);
    }

    /// Shows what the extension named `name` says. With `answer` it is a question: the button
    /// pressed goes there, or nothing when the notification is closed.
    pub(crate) fn show_extension_message(
        &mut self,
        name: &str,
        level: Level,
        message: String,
        buttons: Vec<String>,
        answer: Option<Answer<Option<u32>>>,
        cx: &mut Context<Self>,
    ) {
        let mut notification = match level {
            Level::Info => Notification::info(name.to_string()),
            Level::Warning => Notification::warning(name.to_string()),
            Level::Error => Notification::error(name.to_string()),
        }
        .message(message);
        let Some(answer) = answer else {
            self.notify(notification, cx);
            return;
        };
        if buttons.len() > MOST_BUTTONS {
            log::warn!(
                "{name}: a notification shows {MOST_BUTTONS} buttons, not {}",
                buttons.len()
            );
        }
        self.tooling.extension_questions.next += 1;
        let question = self.tooling.extension_questions.next;
        let mut actions = buttons
            .iter()
            .take(MOST_BUTTONS)
            .enumerate()
            .map(|(button, label)| NotificationAction {
                label: cut_at_word(label, LONGEST_LABEL).into(),
                command: ANSWER_COMMAND.into(),
                argument: Some(format!("{question} {button}").into()),
            });
        notification.action = actions.next();
        notification.secondary = actions.next();
        notification.tertiary = actions.next().map(Box::new);
        let notification = self.notices.notifications.push(notification);
        self.tooling.extension_questions.asked.insert(
            question,
            Question {
                notification,
                answer,
            },
        );
        cx.notify();
    }

    /// A question's button was pressed: `argument` names both.
    pub(super) fn answer_extension(&mut self, argument: Option<&str>, cx: &mut Context<Self>) {
        let pressed = argument
            .and_then(|argument| argument.split_once(' '))
            .and_then(|(question, button)| {
                Some((question.parse::<u64>().ok()?, button.parse::<u32>().ok()?))
            });
        let Some((question, button)) = pressed else {
            return;
        };
        if let Some(asked) = self.tooling.extension_questions.asked.remove(&question) {
            if asked.answer.try_send(Some(button)).is_err() {
                log::debug!("extensions: nobody waits for this answer");
            }
            // It stays in the bell's list as what was said: its buttons would do nothing now.
            self.notices.notifications.take_buttons(asked.notification);
        }
        cx.notify();
    }

    /// Closes the questions whose notification the person closed or removed: their extension
    /// hears that nothing was pressed. (Dropping the answer says so.) One that only left the
    /// screen, for newer toasts or for the bell's list, waits in that list with its buttons.
    pub(super) fn settle_extension_questions(&mut self, cx: &mut Context<Self>) {
        if self.tooling.extension_questions.asked.is_empty() {
            return;
        }
        let closed: Vec<u64> = self
            .tooling
            .extension_questions
            .asked
            .iter()
            .filter(|(_, question)| {
                let entry = self.notices.notifications.get(question.notification);
                entry.is_none_or(|entry| entry.closed)
            })
            .map(|(question, _)| *question)
            .collect();
        for question in closed {
            if let Some(question) = self.tooling.extension_questions.asked.remove(&question) {
                self.notices
                    .notifications
                    .take_buttons(question.notification);
                cx.notify();
            }
        }
    }

    /// Shows an extension's pick list, in place of another one.
    pub(crate) fn show_extension_pick(
        &mut self,
        extension: String,
        title: String,
        items: Vec<PickItem>,
        answer: Answer<Option<u32>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popup(window, cx);
        self.close_extension_pick(window, cx);
        let return_focus = window.focused(cx);
        let animate = self.options.animate;
        let pick = ExtensionPick::new(extension, glint_ui::locale(cx), title, items, answer);
        let picker = cx.new(|cx| {
            let picker = Picker::new(pick, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_extension_pick(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.tooling.extension_questions.pick = Some(OpenPick {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the extension's pick list; without an item picked, the extension hears so.
    fn close_extension_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pick) = self.tooling.extension_questions.pick.take() {
            match pick.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open pick list of an extension (tests).
    pub fn extension_pick(&self) -> Option<&Entity<Picker<ExtensionPick>>> {
        self.tooling
            .extension_questions
            .pick
            .as_ref()
            .map(|pick| &pick.picker)
    }

    /// The extension's pick list over the workspace, when open.
    pub(super) fn render_extension_pick(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.extension_pick()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_extension_pick(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    /// Opens `path` for an extension, with the caret at `place` (row and byte column).
    pub(crate) fn open_for_extension(
        &mut self,
        path: &Path,
        place: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match place {
            Some(place) => self.on_request(
                None,
                Request::OpenRange {
                    path: path.to_path_buf(),
                    start: place,
                    end: place,
                    preview: false,
                },
                window,
                cx,
            ),
            None => self.open_path(path, OpenMode::Permanent, None, window, cx),
        }
    }

    /// Adds the handler of extensions' commands to the workspace's root element.
    pub(super) fn extension_code_listeners(
        &self,
        root: gpui_kit::Stateful<gpui_kit::Div>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        use gpui_kit::InteractiveElement as _;
        root.on_action(
            cx.listener(|this, action: &RunExtensionCommand, window, cx| {
                this.run_extension_code(action, window, cx)
            }),
        )
    }
}

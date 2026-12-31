//! A project window around a chat's dev servers: the palette's Preview commands, which act on the
//! chat in front, else on the project, and the pick of a server when there are several. The servers
//! themselves are [`glint_tabs::preview`]'s.

use std::rc::Rc;

use glint_agent_ui::agent::AgentView;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, DismissEvent, Entity, IntoElement as _, Window,
};

use super::Workspace;
use super::windows::WorkspaceWindow;
use glint_base::notifications::Notification;
use glint_tabs::items::terminal::TerminalTool;
use glint_tabs::preview::{Host, PreviewPicker, ServerWindow, Target};

impl ServerWindow for WorkspaceWindow {
    fn add_tab(&self, tab: Entity<TerminalTool>, window: &mut Window, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| {
                workspace.add_program_tab(tab, false, window, cx)
            })
            .ok();
    }

    fn show_tab(&self, tab: &Entity<TerminalTool>, window: &mut Window, cx: &mut App) {
        let id = tab.entity_id();
        self.0
            .update(cx, |workspace, cx| workspace.focus_item(id, window, cx))
            .ok();
    }

    fn reveal_tab(&self, tab: &Entity<TerminalTool>, cx: &mut App) {
        let id = tab.entity_id();
        self.0
            .update(cx, |workspace, cx| workspace.reveal_item(id, cx))
            .ok();
    }

    fn pick(&self, picker: PreviewPicker, window: &mut Window, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| {
                workspace.open_preview_picker(picker, window, cx)
            })
            .ok();
    }

    fn notify(&self, notification: Notification, cx: &mut App) {
        self.0
            .update(cx, |workspace, cx| workspace.notify(notification, cx))
            .ok();
    }
}

impl Workspace {
    /// Runs a Preview command of the palette: on the chat in front's folder (its worktree,
    /// when it has one), else on the project. Set Up with the Agent asks that chat, else the
    /// one ⌘L shows (the first, or a new one), brought into sight. A chat with no folder works
    /// in the home folder, which is no project's: it hides its Preview button, and here it
    /// counts as no chat. So does one whose agent works on another machine, or is to.
    pub(crate) fn run_preview_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_a_folder = |chat: &Entity<AgentView>, cx: &App| {
            let chat = chat.read(cx);
            chat.root().is_some() && !chat.runs_elsewhere()
        };
        let in_front = self
            .chat_in_front(false, window, cx)
            .filter(|item| in_a_folder(item.read(cx).tool(), cx));
        if id == "glint.preview.setUp" {
            let chat = match in_front {
                Some(item) => {
                    self.uncover_item(item.entity_id(), cx);
                    Some(item.read(cx).tool().clone())
                }
                // Shown at once, so that the message goes to it in this same call.
                None if self.root(cx).is_some() => self
                    .chat_for_this_folder(window, cx)
                    .map(|item| item.read(cx).tool().clone())
                    .filter(|chat| chat.read(cx).root().is_some()),
                None => None,
            };
            match chat {
                Some(chat) => chat.update(cx, |chat, cx| {
                    chat.focus_prompt(window, cx);
                    chat.set_up_preview(cx);
                }),
                None => self.say_a_server_needs_a_folder(cx),
            }
            return;
        }
        let target = match in_front {
            Some(item) => {
                let chat = item.read(cx).tool().read(cx);
                Some(Target {
                    folder: chat.preview_folder().to_path_buf(),
                    project: chat.root().map(std::path::Path::to_path_buf),
                })
            }
            None => self.root(cx).map(|root| Target {
                folder: root.clone(),
                project: Some(root),
            }),
        };
        let Some(target) = target else {
            self.say_a_server_needs_a_folder(cx);
            return;
        };
        let host: Host = Rc::new(WorkspaceWindow(cx.entity().downgrade()));
        glint_tabs::preview::run_command(id, target, host, window, cx);
    }

    /// A Preview command found no folder to act on.
    fn say_a_server_needs_a_folder(&mut self, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let why = glint_l10n::tr!(locale, "A dev server runs in a project's folder.");
        self.say_open_a_folder(why, cx);
    }

    /// A command that needs a project's folder ran without one: `why` it does.
    pub(super) fn say_open_a_folder(&mut self, why: &'static str, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        self.notify(
            glint_base::notifications::Notification::info(glint_l10n::tr!(
                locale,
                "Open a folder first"
            ))
            .message(why),
            cx,
        );
    }

    /// Offers dev servers to pick from (a Preview command found several).
    pub(crate) fn open_preview_picker(
        &mut self,
        delegate: PreviewPicker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popup(window, cx);
        self.close_preview_picker(window, cx);
        let return_focus = window.focused(cx);
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = glint_ui::picker::Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let closed = cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
            this.close_preview_picker(window, cx)
        });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.preview_picker = Some((picker, return_focus, closed));
        cx.notify();
    }

    /// Closes the pick of a dev server, the keyboard back where it was.
    pub(crate) fn close_preview_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, return_focus, _)) = self.popups.preview_picker.take() {
            if let Some(handle) = return_focus {
                window.focus(&handle, cx);
            }
            cx.notify();
        }
    }

    /// The pick of a dev server, while it shows (tests).
    pub fn preview_picker(&self) -> Option<&Entity<glint_ui::picker::Picker<PreviewPicker>>> {
        self.popups
            .preview_picker
            .as_ref()
            .map(|(picker, _, _)| picker)
    }

    /// The pick of a dev server over the window, while it shows.
    pub(super) fn render_preview_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (picker, _, _) = self.popups.preview_picker.as_ref()?;
        let workspace = cx.entity().downgrade();
        Some(
            glint_ui::picker::PickerOverlay::new(picker.clone())
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_preview_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }
}

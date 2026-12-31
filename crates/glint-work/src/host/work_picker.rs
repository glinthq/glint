//! The pickers of the Work tool: Link Chat… lists this project's chats for a task, Link to Task…
//! (and "Work: Link Chat to Task…") lists the tasks for a chat. A pick changes only the machine's
//! links.

use glint_agent_ui::agent::chats_list::Row;
use glint_l10n::tr;
use glint_ui::picker::{KeyHint, Picker, PickerDelegate, PickerOverlay, PickerRow};
use glint_ui::{HighlightedLabel, IconName, icon};
use glint_work_ui::ChatKey;
use gpui_kit::{
    AnyElement, AppContext as _, Context, DismissEvent, Entity, FocusHandle, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::work_asks::*;

/// What a picker picks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The person chooses a stage for this task.
    StageFor(u32),
    /// A chat to link to this task.
    ChatFor(u32),
    /// A task to link this chat to.
    TaskFor(ChatKey),
    /// A chat of no task to make a task of (the board's empty state).
    LooseChat,
    /// A task for a schedule command: the command's id. Run Now, Pause and Resume list the
    /// templates; Make Recurring… the other tasks.
    ForCommand(&'static str),
    /// Where the task runs: Run On… (`false`) or Move to… (`true`).
    MachineFor(u32, bool),
    /// A done task whose worktree stayed, to look at.
    KeptWorktree,
}

/// One row of a picker.
#[derive(Clone)]
enum Choice {
    Stage(glint_tasks::Stage, String),
    Task(u32, String),
    /// A task with why its worktree stayed.
    Kept(u32, String, String),
    Chat(Box<Row>),
    /// A machine.
    Machine(super::work_send::MachineChoiceRow),
}

impl Choice {
    fn label(&self) -> String {
        match self {
            Choice::Stage(_, label) => label.clone(),
            Choice::Task(number, title) | Choice::Kept(number, title, _) => {
                format!("{} {title}", glint_tasks::format_number(*number))
            }
            Choice::Chat(row) => row.title.clone(),
            Choice::Machine(row) => row.label.clone(),
        }
    }
}

/// The [`PickerDelegate`] of Link Chat… and Link to Task….
pub struct WorkPicker<W> {
    workspace: WeakEntity<W>,
    pick: Pick,
    all: Vec<Choice>,
    rows: Vec<Choice>,
    selected: usize,
    locale: glint_l10n::Locale,
}

impl<W: WorkWindow> WorkPicker<W> {
    /// The rows as drawn (tests).
    pub fn row_labels(&self) -> Vec<String> {
        self.rows.iter().map(Choice::label).collect()
    }

    fn rebuild(&mut self, query: &str) {
        self.rows = self
            .all
            .iter()
            .filter(|c| glint_agent::history::title_matches(&c.label(), query))
            .cloned()
            .collect();
        self.selected = 0;
    }
}

impl<W: WorkWindow> PickerDelegate for WorkPicker<W> {
    fn placeholder(&self) -> SharedString {
        match self.pick {
            Pick::StageFor(_) => tr!(self.locale, "Set Stage…").into(),
            Pick::ChatFor(_) => tr!(self.locale, "Pick a chat to link").into(),
            Pick::TaskFor(_) => tr!(self.locale, "Pick a task").into(),
            Pick::LooseChat => tr!(self.locale, "Pick a chat to make a task of").into(),
            Pick::ForCommand("glint.work.makeRecurring") => {
                tr!(self.locale, "Pick a task to make recurring").into()
            }
            Pick::ForCommand(_) => tr!(self.locale, "Pick a template").into(),
            Pick::MachineFor(_, false) => tr!(self.locale, "Run the task on…").into(),
            Pick::MachineFor(_, true) => tr!(self.locale, "Move the task to…").into(),
            Pick::KeptWorktree => tr!(self.locale, "Worktrees that stayed").into(),
        }
    }

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = ix;
    }

    fn update_matches(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.rebuild(query);
        Task::ready(())
    }

    fn is_disabled(&self, ix: usize) -> bool {
        matches!(self.rows.get(ix), Some(Choice::Machine(row)) if row.cannot.is_some())
    }

    fn render_match(
        &self,
        ix: usize,
        _selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx);
        let Some(choice) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let leading = match choice {
            Choice::Stage(..) | Choice::Task(..) | Choice::Kept(..) => {
                icon(IconName::ListTodo, px(14.), t.text.primary).into_any_element()
            }
            Choice::Chat(row) => {
                glint_tools::agents::mark(row.agent, px(14.), cx).into_any_element()
            }
            Choice::Machine(..) => {
                icon(IconName::Server, px(14.), t.text.primary).into_any_element()
            }
        };
        let row =
            PickerRow::new(HighlightedLabel::new(choice.label(), Vec::new())).leading(leading);
        match choice {
            Choice::Machine(machine) => div()
                .flex()
                .flex_1()
                .min_w_0()
                .when(machine.cannot.is_some(), |row| row.opacity(0.5))
                .child(row.detail(machine.detail.clone()))
                .into_any_element(),
            Choice::Kept(_, _, detail) => row.detail(detail.clone()).into_any_element(),
            _ => row.into_any_element(),
        }
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(choice) = self.rows.get(self.selected).cloned() else {
            return;
        };
        cx.emit(DismissEvent);
        if let (Pick::StageFor(n), Choice::Stage(stage, _)) = (&self.pick, &choice) {
            let (n, stage, ws) = (*n, *stage, self.workspace.clone());
            window.defer(cx, move |window, cx| {
                ws.update(cx, |ws, cx| {
                    ws.on_work_event(glint_work_ui::WorkEvent::Move(n, stage), window, cx)
                })
                .ok();
            });
            return;
        }
        if let Choice::Kept(number, ..) = &choice {
            let (workspace, number) = (self.workspace.clone(), *number);
            window.defer(cx, move |window, cx| {
                workspace
                    .update(cx, |workspace, cx| workspace.show_task(number, window, cx))
                    .ok();
            });
            return;
        }
        if let (Pick::LooseChat, Choice::Chat(row)) = (&self.pick, &choice) {
            let workspace = self.workspace.clone();
            let row = (**row).clone();
            window.defer(cx, move |window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.make_task_from_chat(&row, window, cx)
                    })
                    .ok();
            });
            return;
        }
        if let (Pick::MachineFor(number, _), Choice::Machine(row)) = (&self.pick, &choice) {
            let workspace = self.workspace.clone();
            let (number, value) = (*number, row.value.clone());
            window.defer(cx, move |_, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.set_task_machine(number, value, cx)
                    })
                    .ok();
            });
            return;
        }
        if let (Pick::ForCommand(command), Choice::Task(number, _)) = (&self.pick, &choice) {
            let workspace = self.workspace.clone();
            let (command, number) = (*command, *number);
            window.defer(cx, move |window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.schedule_command_on(command, number, window, cx)
                    })
                    .ok();
            });
            return;
        }
        let (chat, task) = match (&self.pick, choice) {
            (Pick::ChatFor(task), Choice::Chat(row)) => match glint_work_ui::chat_key(&row) {
                Some(key) => (key, *task),
                None => return,
            },
            (Pick::TaskFor(key), Choice::Task(number, _)) => (key.clone(), number),
            _ => return,
        };
        let workspace = self.workspace.clone();
        window.defer(cx, move |_, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.link_chat(&chat, Some(task), cx)
                })
                .ok();
        });
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        match self.pick {
            Pick::LooseChat => vec![KeyHint::new("enter", tr!(self.locale, "make a task"))],
            Pick::KeptWorktree => vec![KeyHint::new("enter", tr!(self.locale, "open the task"))],
            Pick::StageFor(_) | Pick::ForCommand(_) | Pick::MachineFor(..) => {
                vec![KeyHint::new("enter", tr!(self.locale, "pick"))]
            }
            _ => vec![KeyHint::new("enter", tr!(self.locale, "link"))],
        }
    }

    fn empty_text(&self) -> SharedString {
        match self.pick {
            Pick::ChatFor(_) => tr!(self.locale, "No chat to link").into(),
            Pick::TaskFor(_) => tr!(self.locale, "No task in this project yet").into(),
            Pick::LooseChat => tr!(self.locale, "No chats to make a task from.").into(),
            Pick::ForCommand(_) => tr!(self.locale, "No template in this project").into(),
            Pick::StageFor(_) => tr!(self.locale, "Set Stage…").into(),
            Pick::MachineFor(..) => tr!(self.locale, "No other machine is set up").into(),
            Pick::KeptWorktree => tr!(self.locale, "No worktree stayed").into(),
        }
    }
}

/// The open picker.
pub struct WorkPickerState<W: WorkWindow> {
    picker: Entity<Picker<WorkPicker<W>>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

/// What the window asks of Work about the pickers of tasks, chats and stages.
pub trait WorkPickers: WorkWindow {
    /// The open picker (tests).
    fn work_picker(&self) -> Option<&Entity<Picker<WorkPicker<Self>>>> {
        self.work_popups().work_picker.as_ref().map(|s| &s.picker)
    }

    /// The open picker of Work over the window.
    fn render_work_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.work_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_work_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }
}

impl<W: WorkWindow> WorkPickers for W {}

/// What Work's own files share of the pickers of tasks, chats and stages.
pub(super) trait WorkPickersParts: WorkWindow {
    /// Opens Link Chat… (`Pick::ChatFor`) or Link to Task… (`Pick::TaskFor`).
    fn open_work_picker(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.close_work_picker(window, cx);
        self.close_popup(window, cx);
        let all = match &pick {
            Pick::ChatFor(task) => self
                .work_chat_choices(*task, cx)
                .into_iter()
                .map(|row| Choice::Chat(Box::new(row)))
                .collect(),
            Pick::TaskFor(_) => self
                .work_task_choices()
                .into_iter()
                .map(|(n, title)| Choice::Task(n, title))
                .collect(),
            Pick::LooseChat => self
                .work_loose_chat_choices(cx)
                .into_iter()
                .map(|row| Choice::Chat(Box::new(row)))
                .collect(),
            Pick::ForCommand(command) => {
                let templates = *command != "glint.work.makeRecurring";
                self.work_snapshot()
                    .tasks
                    .iter()
                    .filter(|t| t.writable() && t.is_template() == templates)
                    .map(|t| Choice::Task(t.number(), t.task.title.clone()))
                    .collect()
            }
            Pick::KeptWorktree => self
                .kept_worktrees()
                .into_iter()
                .map(|(number, title, why)| Choice::Kept(number, title, why))
                .collect(),
            Pick::StageFor(_) => glint_tasks::Stage::ALL
                .into_iter()
                .map(|s| {
                    Choice::Stage(s, glint_work_ui::stage_name(s, glint_ui::locale(cx)).into())
                })
                .collect(),
            Pick::MachineFor(number, moving) => self
                .machine_choices(Some(*number), *moving, cx)
                .into_iter()
                .map(Choice::Machine)
                .collect(),
        };
        let mut delegate = WorkPicker {
            workspace: cx.entity().downgrade(),
            pick,
            all,
            rows: Vec::new(),
            selected: 0,
            locale: glint_ui::locale(cx),
        };
        delegate.rebuild("");
        let animate = self.animates();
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
                this.close_work_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.work_popups_mut().work_picker = Some(WorkPickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the picker, giving the focus back.
    fn close_work_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.work_popups_mut().work_picker.take() {
            if let Some(handle) = state.return_focus {
                window.focus(&handle, cx);
            }
            cx.notify();
        }
    }
}

impl<W: WorkWindow> WorkPickersParts for W {}

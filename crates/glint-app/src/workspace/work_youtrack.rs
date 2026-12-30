//! YouTrack in Work: connecting, taking issues, a pasted link in New Task, and what became of the
//! issues that are tasks already.
//!
//! Everything here reads YouTrack and writes the task's folder; nothing is sent to YouTrack,
//! and nothing it says moves a task to another stage.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use glint_l10n::tr;
use glint_settings::settings::GlintSettings;
use glint_tasks::Stage;
use glint_tasks::issue::{self, Link, Now, Taken};
use glint_ui::picker::{Picker, PickerOverlay};
use glint_work_ui::IssueNote;
use glint_work_ui::assemble::IssueText;
use glint_work_ui::disk::{self, NewTask};
use glint_work_ui::new_task::{IssueNotRead, NewTaskDialog, Step};
use glint_youtrack::{Address, Asked, Error, IssueRow, Token};
use gpui_kit::{
    AnyElement, AppContext as _, Context, DismissEvent, Entity, FocusHandle, IntoElement,
    Subscription, Task, Window,
};

use super::work_asks::*;
use super::youtrack_form::{YouTrackForm, YouTrackFormEvent};
use super::youtrack_picker::YouTrackPicker;
use crate::youtrack::{self, Connection, Failure, apart};
use glint_base::config;
use glint_base::notifications::Notification;
use glint_tabs::items::work::{BoardItem, TaskItem, WorkItem};

/// How often it is looked at whether the issues are due to be asked about.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// What a Work host knows of its issues beyond the tasks' files.
#[derive(Default)]
pub(crate) struct Issues {
    /// When the server was last asked about them.
    asked_at: Option<Instant>,
    asking: Option<Task<()>>,
    /// Looks again every [`LOOK_EVERY`].
    looking: Option<Task<()>>,
    /// Why the last question to a server had no answer.
    problem: Option<(String, Failure)>,
    /// The tasks its answer could not be written into.
    not_written: HashMap<u32, Failure>,
    /// The tasks whose copy is being replaced.
    updating: HashSet<u32>,
}

/// The issue New Task is made from, as read; its files are downloaded on Create.
pub(super) struct ReadIssue {
    connection: Connection,
    issue: glint_youtrack::Issue,
}

/// The open Take from YouTrack….
pub struct YouTrackPickerState<W: WorkWindow> {
    picker: Entity<Picker<YouTrackPicker<W>>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

/// The open Connect form.
pub struct YouTrackFormState {
    form: Entity<YouTrackForm>,
    /// Take from YouTrack… opens after it.
    then_take: bool,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

/// What the window asks of Work about the YouTrack issues of the tasks.
pub trait WorkYouTrack: WorkWindow {
    // ----- connecting -----

    /// Closes the Connect form, giving the keyboard back. Whether it was open.
    fn close_youtrack_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(state) = self.work_popups_mut().youtrack_form.take() else {
            return false;
        };
        if let Some(handle) = state.return_focus {
            window.focus(&handle, cx);
        }
        cx.notify();
        true
    }

    /// The open Connect form.
    fn youtrack_form(&self) -> Option<&Entity<YouTrackForm>> {
        self.work_popups()
            .youtrack_form
            .as_ref()
            .map(|state| &state.form)
    }

    // ----- taking issues -----

    /// The open Take from YouTrack….
    fn youtrack_picker(&self) -> Option<&Entity<Picker<YouTrackPicker<Self>>>> {
        self.work_popups()
            .youtrack_picker
            .as_ref()
            .map(|state| &state.picker)
    }

    /// The open picker of issues over the window.
    fn render_youtrack_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.youtrack_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_youtrack_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }
}

impl<W: WorkWindow> WorkYouTrack for W {}

/// What Work's own files share of the YouTrack issues of the tasks.
pub(super) trait WorkYouTrackParts: WorkWindow {
    fn youtrack_connection(&self, cx: &mut Context<Self>) -> Option<Connection> {
        let address = youtrack::address_of(&self.work_settings(cx).glint)?;
        Some(Connection::to(address, cx))
    }

    /// The tasks made of issues of the server at `address`, by the issue's database id.
    fn issues_in_work(&self, address: &Address) -> HashMap<String, u32> {
        let server = address.to_string();
        self.work()
            .snapshot
            .tasks
            .iter()
            .filter_map(|entry| {
                let link = entry.issue().filter(|link| link.server == server)?;
                Some((link.entity, entry.number()))
            })
            .collect()
    }

    // ----- connecting -----

    /// Work: Connect YouTrack…; `then_take`: Take from YouTrack… opens once connected.
    fn open_youtrack_form(&mut self, then_take: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_youtrack_picker(window, cx);
        self.close_youtrack_form(window, cx);
        self.close_popup(window, cx);
        let known = youtrack::address_of(&self.work_settings(cx).glint);
        let form = cx.new(|cx| YouTrackForm::new(known.as_ref(), window, cx));
        let return_focus = window.focused(cx);
        let subscription = cx.subscribe_in(
            &form,
            window,
            |this, _, event: &YouTrackFormEvent, window, cx| match event {
                YouTrackFormEvent::Cancelled => {
                    this.close_youtrack_form(window, cx);
                }
                YouTrackFormEvent::Connected {
                    address,
                    name,
                    token,
                } => this.youtrack_connected(address, name, token, window, cx),
            },
        );
        form.update(cx, |form, cx| form.take_focus(window, cx));
        self.work_popups_mut().youtrack_form = Some(YouTrackFormState {
            form,
            then_take,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn youtrack_connected(
        &mut self,
        address: &Address,
        name: &str,
        token: &Token,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let locale = glint_ui::locale(cx);
        let before = youtrack::address_of(&self.work_settings(cx).glint);
        let written = config::write_user_setting(
            "glint.youtrack.url",
            serde_json::Value::String(address.to_string()),
            cx,
        );
        if let Err(error) = written {
            if let Some(state) = &self.work_popups().youtrack_form {
                let why = tr!(
                    locale,
                    "Could not write your settings: {why}",
                    why = format!("{error:#}")
                );
                state.form.update(cx, |form, cx| form.failed(why, cx));
            }
            return;
        }
        let connection = Connection::to(address.clone(), cx);
        connection.hold(Some(token.clone()));
        self.settle_youtrack_token(connection, cx);
        // One server at a time: the token of the one before is of no use any more.
        if let Some(before) = before.filter(|before| before != address) {
            self.forget_youtrack_token(before, cx);
        }
        let then_take = self
            .work_popups()
            .youtrack_form
            .as_ref()
            .is_some_and(|s| s.then_take);
        self.close_youtrack_form(window, cx);
        self.notify(
            Notification::success(tr!(locale, "Connected as {name}", name = name)),
            cx,
        );
        // What was asked with the token before says nothing now.
        self.work_mut().issues.asked_at = None;
        self.work_mut().issues.problem = None;
        self.work_mut().issues.not_written.clear();
        if let Some(state) = &self.work().new_task {
            let address = address.clone();
            state
                .dialog
                .update(cx, |dialog, _| dialog.set_youtrack(Some(address)));
        }
        if then_take {
            self.take_from_youtrack(window, cx);
        }
        self.sync_task(cx);
    }

    /// Work: Disconnect YouTrack: the address and the token go, the tasks stay.
    fn disconnect_youtrack(&mut self, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let Some(address) = youtrack::address_of(&self.work_settings(cx).glint) else {
            self.notify(
                Notification::info(tr!(locale, "YouTrack is not connected.")),
                cx,
            );
            return;
        };
        if let Err(error) = config::remove_user_setting("glint.youtrack.url", cx) {
            self.notify(
                Notification::error(tr!(
                    locale,
                    "Could not write your settings: {why}",
                    why = format!("{error:#}")
                )),
                cx,
            );
            return;
        }
        self.work_mut().issues.asking = None;
        self.work_mut().issues.problem = None;
        self.work_mut().issues.not_written.clear();
        if let Some(state) = &self.work().new_task {
            state
                .dialog
                .update(cx, |dialog, _| dialog.set_youtrack(None));
        }
        self.forget_youtrack_token(address, cx);
        self.notify(
            Notification::info(tr!(locale, "YouTrack is disconnected"))
                .message(tr!(locale, "The tasks taken from it stay.")),
            cx,
        );
        self.sync_task(cx);
    }

    /// Writes the token just given to the keychain, and says so when that fails.
    fn settle_youtrack_token(&mut self, connection: Connection, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Err(why) = apart(move || connection.settle()).await else {
                return;
            };
            this.update(cx, |this, cx| {
                let locale = glint_ui::locale(cx);
                this.notify(
                    Notification::warning(tr!(
                        locale,
                        "The token could not be kept in the keychain"
                    ))
                    .message(format!(
                        "{} {}",
                        why.text(locale),
                        tr!(locale, "Glint will ask for it again after a restart.")
                    )),
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    fn forget_youtrack_token(&mut self, address: Address, cx: &mut Context<Self>) {
        let connection = Connection::to(address, cx);
        connection.hold(None);
        cx.spawn(async move |this, cx| {
            let Err(why) = apart(move || connection.settle()).await else {
                return;
            };
            this.update(cx, |this, cx| {
                let locale = glint_ui::locale(cx);
                this.notify(
                    Notification::warning(tr!(locale, "YouTrack's token is still in the keychain"))
                        .message(why.text(locale)),
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    // ----- taking issues -----

    /// Work: Take from YouTrack…: the picker, or the Connect form first.
    fn take_from_youtrack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        if self.work_root(cx).is_none() {
            self.notify(
                Notification::info(tr!(locale, "Open a folder to make tasks in.")),
                cx,
            );
            return;
        }
        // An empty New Task is not worth coming back to; one with words in it waits under
        // the picker.
        let empty = self.work().new_task.as_ref().is_some_and(|state| {
            let dialog = state.dialog.read(cx);
            dialog.step() == Step::Text
                && dialog.problem(cx).trim().is_empty()
                && dialog.attachments().is_empty()
        });
        if empty {
            self.close_new_task(window, cx);
        }
        let Some(connection) = self.youtrack_connection(cx) else {
            return self.open_youtrack_form(true, window, cx);
        };
        self.close_youtrack_picker(window, cx);
        self.close_work_picker(window, cx);
        self.close_popup(window, cx);
        let query = self.work_settings(cx).glint.youtrack_query.clone();
        let in_work = self.issues_in_work(connection.address());
        let delegate = YouTrackPicker::new(
            cx.entity().downgrade(),
            self.work().id,
            connection,
            query,
            in_work,
            locale,
        );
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
                this.close_youtrack_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.work_popups_mut().youtrack_picker = Some(YouTrackPickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes Take from YouTrack…, giving the keyboard back. Issues being taken still become
    /// tasks.
    fn close_youtrack_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.work_popups_mut().youtrack_picker.take() {
            if let Some(handle) = state.return_focus {
                window.focus(&handle, cx);
            }
            cx.notify();
        }
    }

    /// Opens the task of an issue chosen in the picker. A New Task with words in it was
    /// waiting under the picker, and keeps them and the keyboard.
    fn open_task_of_issue(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.close_youtrack_picker(window, cx);
        let waiting = self.work().new_task.is_some().then(|| window.focused(cx));
        self.open_task(number, window, cx);
        if let Some(handle) = waiting.flatten() {
            window.focus(&handle, cx);
        }
    }

    /// Opens `glint.youtrack.query` where it is set: in the project's settings when they have
    /// it, for then the person's own is not the one asked with.
    fn open_youtrack_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const KEY: &str = "glint.youtrack.query";
        let own = self.root(cx).is_some_and(|root| {
            std::fs::read_to_string(glint_settings::paths::project_settings_path(&root))
                .is_ok_and(|text| text.contains(&format!("\"{KEY}\"")))
        });
        self.open_settings_json(own, Some(KEY), window, cx);
    }

    /// Tells the picker, when it lists issues for Work host `work_id`, what became of one.
    fn tell_youtrack_picker(
        &self,
        work_id: u64,
        cx: &mut Context<Self>,
        tell: impl FnOnce(&mut YouTrackPicker<Self>),
    ) -> bool {
        let Some(picker) = self
            .youtrack_picker()
            .filter(|picker| picker.read(cx).delegate.work_id() == work_id)
        else {
            return false;
        };
        picker.clone().update(cx, |picker, cx| {
            tell(&mut picker.delegate);
            cx.notify();
        });
        true
    }

    /// Makes a task of each of `rows` in Work host `work_id`, one after another, so their
    /// numbers follow the list.
    fn take_issues(&mut self, work_id: u64, rows: Vec<IssueRow>, cx: &mut Context<Self>) {
        let place = self.with_work(work_id, cx, |this, cx| {
            let connection = this.youtrack_connection(cx)?;
            Some((connection, this.work_root(cx)?, this.work_config(cx)))
        });
        let Some((connection, root, config)) = place.flatten() else {
            // Disconnected in another window, or the folder closed.
            self.tell_youtrack_picker(work_id, cx, |picker| picker.no_connection(&rows));
            return;
        };
        cx.spawn(async move |this, cx| {
            for (at, row) in rows.iter().enumerate() {
                let (connection, root) = (connection.clone(), root.clone());
                let (config, entity) = (config.clone(), row.entity.clone());
                let taken =
                    apart(move || youtrack::take(&connection, &root, &config, &entity)).await;
                // The server answers no other issue either.
                let stop = taken.as_ref().is_err_and(|why| !why.is_of_one_issue());
                let left = if stop { &rows[at + 1..] } else { &[] };
                let told = this.update(cx, |this, cx| {
                    this.issue_taken(work_id, row, taken, left, cx)
                });
                if told.is_err() || stop {
                    return;
                }
            }
        })
        .detach();
    }

    /// What became of `row`; `left` are the issues not tried any more because of it.
    fn issue_taken(
        &mut self,
        work_id: u64,
        row: &IssueRow,
        taken: Result<Taken, Failure>,
        left: &[IssueRow],
        cx: &mut Context<Self>,
    ) {
        match taken {
            Ok(taken) => {
                self.with_work(work_id, cx, |this, cx| this.read_work(cx));
                self.tell_youtrack_picker(work_id, cx, |picker| {
                    picker.taken(&row.entity, taken.number())
                });
            }
            Err(why) => {
                let told = self.tell_youtrack_picker(work_id, cx, |picker| {
                    picker.not_taken(row, why.clone());
                    picker.given_up(left);
                });
                if !told {
                    let locale = glint_ui::locale(cx);
                    let ids: Vec<&str> = std::iter::once(row)
                        .chain(left)
                        .map(|row| row.id.as_str())
                        .collect();
                    self.notify(
                        Notification::error(tr!(
                            locale,
                            "Could not take {id}",
                            id = ids.join(", ")
                        ))
                        .message(why.text(locale)),
                        cx,
                    );
                }
            }
        }
    }

    // ----- a link in New Task -----

    /// Reads the issue a text in New Task links to, for the dialog.
    fn read_new_task_issue(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.youtrack_connection(cx).zip(self.work_root(cx));
        let Some(state) = self.work_mut().new_task.as_mut() else {
            return;
        };
        let Some((connection, root)) = place else {
            // Disconnected in another window or in the settings file since the dialog opened.
            let locale = glint_ui::locale(cx);
            let why = tr!(
                locale,
                "{id} could not be read: {why}",
                id = id,
                why = tr!(locale, "YouTrack is not connected.")
            );
            let dialog = state.dialog.clone();
            dialog.update(cx, |dialog, cx| {
                dialog.issue_read(Err(IssueNotRead(why)), window, cx)
            });
            return;
        };
        state.issue = None;
        let dialog = state.dialog.clone();
        let tasks = root.join(self.work_config(cx).folder);
        let work_id = self.work().id;
        let read = {
            let (connection, id) = (connection.clone(), id.clone());
            apart(move || {
                let issue = connection.client()?.issue(&id)?;
                let server = connection.address().to_string();
                let has_it = issue::find(&tasks, &server, &issue.row.entity);
                Ok((issue, has_it))
            })
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |this, window, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    let locale = glint_ui::locale(cx);
                    let Some(state) = this
                        .work_mut()
                        .new_task
                        .as_mut()
                        .filter(|state| state.dialog == dialog)
                    else {
                        return;
                    };
                    let answer = match read {
                        Ok((issue, has_it)) => {
                            let text = IssueText {
                                id: issue.row.id.clone(),
                                title: issue.row.title.clone(),
                                description: issue.description.clone(),
                                url: issue.url.clone(),
                                copied: has_it.is_none(),
                            };
                            let note = has_it.map(|number| {
                                tr!(
                                    locale,
                                    "{id} is in Work already as {number}, so this task is not \
                                     linked to it.",
                                    id = text.id,
                                    number = glint_tasks::format_number(number)
                                )
                            });
                            if has_it.is_none() {
                                state.issue = Some(ReadIssue { connection, issue });
                            }
                            Ok((text, note))
                        }
                        Err(why) => Err(IssueNotRead(tr!(
                            locale,
                            "{id} could not be read: {why}",
                            id = id,
                            why = why.text(locale)
                        ))),
                    };
                    dialog.update(cx, |dialog, cx| dialog.issue_read(answer, window, cx));
                })
            })
            .ok();
        });
        if let Some(state) = self.work_mut().new_task.as_mut() {
            state.assembling = Some(task);
        }
    }

    /// Makes New Task's task: of its issue, whose files are downloaded first, when the form
    /// still has one.
    fn make_new_task(
        &mut self,
        root: std::path::PathBuf,
        config: glint_tasks::Config,
        new: NewTask,
        dialog: &Entity<NewTaskDialog>,
        cx: &mut Context<Self>,
    ) -> Task<anyhow::Result<u32>> {
        let locale = glint_ui::locale(cx);
        let linked = dialog.read(cx).issue().is_some_and(|issue| issue.copied);
        let read = self
            .work()
            .new_task
            .as_ref()
            .and_then(|state| state.issue.as_ref())
            .filter(|_| linked)
            .map(|read| (read.connection.clone(), read.issue.clone()));
        let Some((connection, issue)) = read else {
            return cx.background_spawn(async move {
                Ok(disk::make_task_of(&root, &config, &new, None)?.0)
            });
        };
        let made = apart(move || {
            let client = connection.client()?;
            let kept = youtrack::issue_of(connection.address(), &issue);
            let copy = issue::copy(
                &root.join(&config.folder),
                &kept,
                &mut youtrack::fetch(&client, &issue.attachments),
            )
            .map_err(|error| Failure::Task(error.to_string()))?;
            Ok(disk::make_task_of(&root, &config, &new, Some(&copy)))
        });
        cx.background_spawn(async move {
            match made.await {
                Ok(Ok((number, _))) => Ok(number),
                Ok(Err(disk::NotMade::InWork { issue, number })) => Err(anyhow::Error::msg(tr!(
                    locale,
                    "{id} is in Work already as {number}.",
                    id = issue,
                    number = glint_tasks::format_number(number)
                ))),
                Ok(Err(why)) => Err(why.into()),
                Err(why) => Err(anyhow::Error::msg(why.text(locale))),
            }
        })
    }

    // ----- what became of them -----

    /// Whether the Work tool or a board is on the screen.
    fn work_is_seen(&self, cx: &gpui_kit::App) -> bool {
        self.items_of::<WorkItem>(cx)
            .iter()
            .any(|item| self.is_in_sight(item.entity_id(), cx))
            || self
                .items_of::<BoardItem>(cx)
                .iter()
                .any(|item| self.is_in_sight(item.entity_id(), cx))
    }

    /// Asks the server about the issues of the tasks that are not done, when it is due and
    /// Work is on the screen, and keeps the answer in the tasks' files.
    fn ask_about_issues(&mut self, settings: &GlintSettings, cx: &mut Context<Self>) {
        let minutes = settings.youtrack_refresh_minutes;
        let Some(address) = youtrack::address_of(settings).filter(|_| minutes > 0) else {
            self.work_mut().issues.looking = None;
            return;
        };
        if !self.work().read_once {
            return;
        }
        let work_id = self.work().id;
        if self.work().issues.looking.is_none() {
            self.work_mut().issues.looking = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LOOK_EVERY).await;
                    let looked = this.update(cx, |this, cx| {
                        this.with_work(work_id, cx, |this, cx| {
                            let settings = this.work_settings(cx);
                            this.ask_about_issues(&settings.glint, cx);
                        })
                    });
                    if !matches!(looked, Ok(Some(()))) {
                        return;
                    }
                }
            }));
        }
        let every = Duration::from_secs(u64::from(minutes) * 60);
        let now = cx.background_executor().now();
        let due = self
            .work()
            .issues
            .asked_at
            .is_none_or(|at| now.saturating_duration_since(at) >= every);
        if !due || self.work().issues.asking.is_some() || !self.work_is_seen(cx) {
            return;
        }
        let server = address.to_string();
        let linked: Vec<(u32, std::path::PathBuf, Link)> = self
            .work()
            .snapshot
            .tasks
            .iter()
            .filter(|entry| entry.stage() != Stage::Done && entry.writable())
            .filter_map(|entry| {
                let link = entry.issue().filter(|link| link.server == server)?;
                Some((entry.number(), entry.folder.clone()?, link))
            })
            .collect();
        if linked.is_empty() {
            return;
        }
        self.work_mut().issues.asked_at = Some(now);
        let connection = Connection::to(address, cx);
        let asked = apart(move || {
            let client = connection.client()?;
            let ids: Vec<Asked> = linked
                .iter()
                .map(|(_, _, link)| Asked {
                    entity: link.entity.clone(),
                    id: link.id.clone(),
                })
                .collect();
            let answers = client.linked(&ids)?;
            let mut changed = false;
            let mut not_written = HashMap::new();
            for (number, folder, link) in &linked {
                let Some(answer) = answers.iter().find(|a| a.entity == link.entity) else {
                    continue;
                };
                match keep(client.address(), folder, link, answer.now.as_ref()) {
                    Ok(new) => changed |= new,
                    Err(why) => {
                        not_written.insert(*number, why);
                    }
                }
            }
            Ok((changed, not_written))
        });
        self.work_mut().issues.asking = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().issues.asking = None;
                    match answer {
                        Ok((changed, not_written)) => {
                            this.work_mut().issues.problem = None;
                            this.work_mut().issues.not_written = not_written;
                            if changed {
                                this.read_work(cx);
                            }
                        }
                        Err(why) => this.work_mut().issues.problem = Some((server, why)),
                    }
                    this.sync_task(cx);
                })
            })
            .ok();
        }));
    }

    /// The panel's note under the YouTrack row, and what the picker says is in Work.
    fn sync_issues(&mut self, number: Option<u32>, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let issues = &self.work().issues;
        // A server's failure says nothing of a task taken from another one.
        let server = number
            .and_then(|n| self.work().snapshot.task(n)?.issue())
            .map(|link| link.server);
        let problem = number.and_then(|n| issues.not_written.get(&n)).or_else(|| {
            let (asked, why) = issues.problem.as_ref()?;
            (server.as_ref() == Some(asked)).then_some(why)
        });
        let note = IssueNote {
            updating: number.is_some_and(|n| issues.updating.contains(&n)),
            problem: problem.map(|why| why.text(locale)),
        };
        for item in self.items_of::<TaskItem>(cx) {
            let panel = item.read(cx).panel().clone();
            let note = note.clone();
            panel.update(cx, |panel, cx| panel.set_issue_note(note, cx));
        }
    }

    /// The tasks were read: the picker marks the issues that are in Work.
    fn mark_issues_in_work(&mut self, cx: &mut Context<Self>) {
        let Some(address) = youtrack::address_of(&self.work_settings(cx).glint) else {
            return;
        };
        let tasks = self.issues_in_work(&address);
        self.tell_youtrack_picker(self.work().id, cx, |picker| picker.set_in_work(tasks));
    }

    /// Update: the copy of the task's issue is replaced with what YouTrack has now. The
    /// title, the description, the notes and the stage stay.
    fn update_issue(&mut self, number: u32, cx: &mut Context<Self>) {
        let locale = glint_ui::locale(cx);
        let entry = self.work().snapshot.task(number);
        let Some((folder, link)) = entry
            .filter(|entry| entry.writable())
            .and_then(|entry| Some((entry.folder.clone()?, entry.issue()?)))
        else {
            self.notify(
                Notification::info(tr!(locale, "The task was not taken from YouTrack.")),
                cx,
            );
            return;
        };
        let connection = self
            .youtrack_connection(cx)
            .filter(|connection| connection.address().to_string() == link.server);
        let Some(connection) = connection else {
            self.notify(
                Notification::info(tr!(
                    locale,
                    "Glint is not connected to {server}.",
                    server = link.server
                ))
                .action(
                    tr!(locale, "Connect YouTrack…"),
                    "glint.work.connectYouTrack",
                ),
                cx,
            );
            return;
        };
        if !self.work_mut().issues.updating.insert(number) {
            return;
        }
        self.sync_task(cx);
        let work_id = self.work().id;
        let id = link.id.clone();
        let updated = apart(move || {
            let client = connection.client()?;
            let issue = match client.issue(&link.entity) {
                Ok(issue) => issue,
                Err(error) => {
                    if matches!(error, Error::NoIssue { .. }) {
                        keep(client.address(), &folder, &link, None)?;
                    }
                    return Err(error.into());
                }
            };
            let kept = youtrack::issue_of(client.address(), &issue);
            issue::update(
                &folder,
                &kept,
                &mut youtrack::fetch(&client, &issue.attachments),
            )
            .map_err(|error| Failure::Task(error.to_string()))
        });
        cx.spawn(async move |this, cx| {
            let updated = updated.await;
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().issues.updating.remove(&number);
                    match updated {
                        Ok(failed) => {
                            this.work_mut().issues.problem = None;
                            this.work_mut().issues.not_written.remove(&number);
                            if failed > 0 {
                                let locale = glint_ui::locale(cx);
                                this.notify(
                                    Notification::warning(tr!(
                                        locale,
                                        "Not every file of {id} was downloaded",
                                        id = id
                                    ))
                                    .message(tr!(
                                        locale,
                                        "youtrack.md names them. Update tries again."
                                    )),
                                    cx,
                                );
                            }
                        }
                        Err(why) => {
                            let locale = glint_ui::locale(cx);
                            this.notify(
                                Notification::error(tr!(locale, "Could not update {id}", id = id))
                                    .message(why.text(locale)),
                                cx,
                            )
                        }
                    }
                    this.read_work(cx);
                    this.sync_task(cx);
                })
            })
            .ok();
        })
        .detach();
    }

    /// The YouTrack commands. Whether `id` is one.
    fn run_youtrack_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match id {
            "glint.work.connectYouTrack" => self.open_youtrack_form(false, window, cx),
            "glint.work.disconnectYouTrack" => self.disconnect_youtrack(cx),
            "glint.work.takeFromYouTrack" => self.take_from_youtrack(window, cx),
            "glint.work.updateFromYouTrack" => match self.task_in_front(cx).or(self.work().shown) {
                Some(number) => self.update_issue(number, cx),
                None => {
                    let why = tr!(glint_ui::locale(cx), "This tab is not part of a task.");
                    self.notify(Notification::info(why), cx)
                }
            },
            _ => return false,
        }
        true
    }
}

impl<W: WorkWindow> WorkYouTrackParts for W {}

/// Writes what the server says of a task's issue into the task, when it is something new.
fn keep(
    address: &Address,
    folder: &std::path::Path,
    link: &Link,
    row: Option<&IssueRow>,
) -> Result<bool, Failure> {
    let now = row.map(|row| Now {
        id: row.id.clone(),
        url: address.issue_url(&row.id),
        state: row.state.clone(),
        resolved: row.resolved,
        updated: row.updated,
    });
    let known = match &now {
        None => link.gone,
        Some(now) => {
            !link.gone
                && link.id == now.id
                && link.url == now.url
                && link.state == now.state
                && link.resolved == now.resolved
                && link.updated == now.updated.max(link.seen)
        }
    };
    if known {
        return Ok(false);
    }
    issue::record(folder, &link.server, &link.entity, now.as_ref())
        .map_err(|error| Failure::Task(error.to_string()))?;
    Ok(true)
}

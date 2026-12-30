//! The tasks' activity: each time the window's view of its tasks changes, what each task is now
//! goes to `glint_tasks::activity`, which writes down what changed since it was last seen, and the
//! shown task's events go to the task panel.
//!
//! It watches what the Work tool already knows (the tasks, their role chats, the runner's
//! notes) rather than the places that change them, so a change made by an agent in its own
//! chat, by hand in `task.md` or by another window is written down the same way.

use std::collections::HashMap;
use std::path::PathBuf;

use glint_tasks::Stage;
use glint_tasks::activity::{Activity, Event, Seen};
use glint_work_ui::{RoleChats, Snapshot};
use gpui_kit::{AppContext as _, Context, Task};

use super::work_asks::*;

/// What the window knows of its tasks' activity.
#[derive(Default)]
pub(crate) struct Watch {
    /// Each task's events, oldest first, as last read.
    pub(super) events: HashMap<u32, Vec<Event>>,
    /// The write in progress.
    writing: Option<Task<()>>,
    /// The tasks changed again while writing: look once more when it is done.
    again: bool,
}

/// What each task of `snapshot` is now, as the activity log takes it. `roles` are the role
/// chats as the machine's links keep them (the same in every window of the repository), not
/// the snapshot's: a fresh read of the tasks has none until the runner fills them in, and
/// a window without the runner never does. A failure is the runner's, so only the window
/// that runs it knows it; another window's "none" says nothing (see `Activity::observe`).
pub(crate) fn seen_of(
    snapshot: &Snapshot,
    roles: &HashMap<u32, RoleChats>,
    failed: &HashMap<u32, String>,
) -> Vec<(u32, Seen)> {
    snapshot
        .tasks
        .iter()
        .map(|entry| {
            let number = entry.number();
            let fields = &entry.task.file.fields;
            let mut seen = Seen::new(fields.stage);
            seen.ready = fields.ready;
            seen.reviewed = fields.reviewed;
            if let Some(roles) = roles.get(&number) {
                for role in glint_tasks::Role::ALL {
                    if let Some((agent, session)) = roles.chat(role) {
                        seen.set_chat(role, agent, session);
                    }
                }
                seen.sent_back = roles.sent_back;
            }
            seen.failed = failed.get(&number).cloned();
            // Stop Task turns Autostart off on a task an agent had taken, as the runner's
            // "stopped" note says; read from the task, so every window agrees.
            seen.stopped = !fields.autostart
                && fields.branch.is_some()
                && matches!(fields.stage, Stage::Plan | Stage::InProgress);
            (number, seen)
        })
        .collect()
}

/// What Work's own files share of the tasks' activity.
pub(super) trait WorkActivityParts: WorkWindow {
    /// Writes down what changed in the tasks since they were last seen, then hands the
    /// panel the shown task's events. One write at a time; changes while one runs are
    /// looked at once it is done.
    fn observe_activity(&mut self, cx: &mut Context<Self>) {
        if self.work().activity.writing.is_some() {
            self.work_mut().activity.again = true;
            return;
        }
        let Some(path) = self.work().links.as_ref().map(|l| l.path().to_path_buf()) else {
            return;
        };
        let roles = self.role_chats();
        let mut seen = seen_of(&self.work().snapshot, &roles, self.runner_failures());
        let mut recorded = HashMap::new();
        let mut updates = Vec::new();
        seen.retain(|(number, _)| {
            let Some(v) = self
                .work()
                .snapshot
                .task(*number)
                .and_then(|e| e.task.file.document.as_ref())
            else {
                return true;
            };
            let events: Vec<Event> = v["activity"]["events"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| serde_json::from_value(e.clone()).ok())
                .collect();
            if let Some(entry) = self.work().snapshot.task(*number)
                && let Some(dir) = entry.folder.clone()
                && entry.task.problems.is_empty()
            {
                let pull = self
                    .work()
                    .snapshot
                    .reviews
                    .get(number)
                    .and_then(|r| r.pull_request.as_ref());
                let mut patch = serde_json::json!({});
                if let Some(pr) = pull {
                    patch = serde_json::json!(pr);
                    if let Some(checks) = entry.branch.as_ref().and_then(|b| b.checks) {
                        patch["checks"] = serde_json::json!(checks);
                    }
                }
                if patch
                    .as_object()
                    .is_some_and(|obj| obj.iter().any(|(k, x)| v["pull_request"][k] != *x))
                {
                    updates.push((dir, patch, v["branch"].clone()));
                }
            }
            recorded.insert(*number, events);
            false
        });
        if !updates.is_empty() {
            cx.background_spawn(async move {
                for (dir, patch, branch) in updates {
                    if let Err(e) = glint_tasks::json::update(&dir, |v| {
                        if v["branch"] != branch {
                            return Ok(());
                        }
                        if let Some(fields) = patch.as_object()
                            && (v["pull_request"].is_object() || v["pull_request"].is_null())
                        {
                            for (k, value) in fields {
                                v["pull_request"][k] = value.clone();
                            }
                        }
                        Ok(())
                    }) {
                        log::warn!("{e}");
                    }
                }
            })
            .detach();
        }
        if seen.is_empty() {
            self.work_mut().activity.events = recorded;
            self.show_activity(cx);
            return;
        }
        let write = cx.background_spawn(async move { observe(path, seen) });
        let work_id = self.work().id;
        self.work_mut().activity.writing = Some(cx.spawn(async move |this, cx| {
            let mut events = write.await;
            events.extend(recorded);
            this.update(cx, |this, cx| {
                this.with_work(work_id, cx, |this, cx| {
                    this.work_mut().activity.writing = None;
                    this.work_mut().activity.events = events;
                    this.show_activity(cx);
                    if std::mem::take(&mut this.work_mut().activity.again) {
                        this.observe_activity(cx);
                    }
                })
            })
            .ok();
        }));
    }

    /// Hands every task panel the events of the task it shows.
    fn show_activity(&mut self, cx: &mut Context<Self>) {
        let events = self
            .work()
            .shown
            .and_then(|n| self.work().activity.events.get(&n).cloned())
            .unwrap_or_default();
        if let Some(entry) = self.work().shown.and_then(|n| self.work().snapshot.task(n))
            && let (Some(dir), Some(v)) = (entry.folder.clone(), entry.task.file.document.as_ref())
            && let Some(at) = events.last().map(|e| e.at)
            && at > v["activity"]["seen"].as_u64().unwrap_or_default()
        {
            cx.background_spawn(async move {
                if let Err(e) = glint_tasks::json::update(&dir, |doc| {
                    if at > doc["activity"]["seen"].as_u64().unwrap_or_default() {
                        doc["activity"]["seen"] = serde_json::json!(at);
                    }
                    Ok(())
                }) {
                    log::warn!("{e}");
                }
            })
            .detach();
        }
        for item in self.items_of::<glint_tabs::items::work::TaskItem>(cx) {
            let panel = item.read(cx).panel().clone();
            let events = events.clone();
            panel.update(cx, |panel, cx| panel.set_activity(events, cx));
        }
    }
}

impl<W: WorkWindow> WorkActivityParts for W {}

/// Takes `seen` into the activity log beside the links file `links`, and gives back each
/// task's events. A log that cannot be written is said in the log and changes nothing shown.
fn observe(links: PathBuf, seen: Vec<(u32, Seen)>) -> HashMap<u32, Vec<Event>> {
    let mut activity = Activity::beside(&links);
    if let Err(err) = activity.observe(&seen, glint_tasks::activity::now()) {
        log::warn!(
            "the task activity could not be written to {}: {err}",
            activity.path().display()
        );
    }
    seen.iter()
        .map(|(number, _)| (*number, activity.of(*number)))
        .filter(|(_, events)| !events.is_empty())
        .collect()
}

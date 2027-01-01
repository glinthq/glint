//! One stream of events per installed panel. Never run guest code on the
//! foreground executor, and never publish a view built against a revoked source.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use glint_agent_ui::agent::{
    chats_list,
    panel::{Answer, Question},
};
use glint_base::{
    config, extensions,
    notifications::Notification,
    panel::{Mailbox, SourcesChanged, StateFile},
};
use glint_extensions::glint::{
    Installed,
    manifest::{PanelAccess, PanelContribution},
    panel::View,
};
use glint_l10n::{Locale, tr};
use glint_project_host::extension_host;
use glint_tabs::items::extension_panel::{Content, Gesture, Interaction, Sending};
use glint_tasks::schedule::{LocalZone, Zone as _};
use glint_work::host::work_asks::{WorkRunner as _, WorkTasks as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EntityId, Subscription, Task,
};
use serde_json::{Value, json};

use super::{
    super::windows,
    StatusChanged,
    sources::{ChatChanges, Owner, Sources, milliseconds},
};

/// A reply that waits for its time to go.
struct SendLater {
    window: AnyWindowHandle,
    host: u64,
    target: String,
    question: Question,
    answers: Vec<Answer>,
    _timer: Task<()>,
}

/// Why a reply or another gesture came to nothing. The person reads it until their next
/// gesture: the extension's next view, milliseconds later, must not wipe it off.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// The request is answered, withdrawn or no longer this window's.
    Gone,
    /// The agent's input took no more. It lasts until a reply is written or Refresh.
    NotWritten,
}

/// One controller for all the windows of this panel.
pub(super) struct Session {
    extension: String,
    name: String,
    installed: Installed,
    panel: PanelContribution,
    display: Entity<Content>,
    active: bool,
    stopped: bool,
    events: Mailbox,
    scheduled: bool,
    busy: bool,
    snapshot: Arc<()>,
    in_flight: Option<Value>,
    read: bool,
    seen: Option<Sources>,
    saved: Value,
    memory: Value,
    file: Option<StateFile>,
    wake: Option<Task<()>>,
    /// The replies that can still be taken back, the latest at the end, one for a target.
    sends: Vec<SendLater>,
    notified: Option<Instant>,
    announced_failure: bool,
    refusal: Option<Refusal>,
    /// What went wrong in the extension or with its state, until it draws a view again.
    failure: Option<String>,
    /// The folders the view and the failure on the screen can say something about.
    shown: HashSet<PathBuf>,
    /// Whether the view on the screen is made from only a part of the sources.
    partial: bool,
    _subscriptions: Vec<Subscription>,
    listening: HashMap<EntityId, Subscription>,
}

impl Session {
    pub fn new(
        installed: &Installed,
        panel: PanelContribution,
        display: Entity<Content>,
        cx: &mut Context<Self>,
    ) -> Self {
        let access = &panel.access;
        let extension = installed.manifest.id.clone();
        let file = if access.contains(&PanelAccess::Storage) {
            extensions::glint_extensions_dir(cx)
                .and_then(|dir| StateFile::new(dir.parent()?, &extension, &panel.id))
        } else {
            None
        };
        let subscriptions = vec![cx.subscribe(&display, |this, _, gesture: &Gesture, cx| {
            this.act(gesture, cx)
        })];
        Self {
            extension,
            name: installed.manifest.name.clone(),
            installed: installed.clone(),
            panel,
            display,
            read: false,
            active: false,
            stopped: false,
            scheduled: false,
            busy: false,
            snapshot: Arc::new(()),
            in_flight: None,
            events: Mailbox::default(),
            seen: None,
            saved: Value::Null,
            memory: Value::Null,
            file,
            wake: None,
            sends: Vec::new(),
            notified: None,
            announced_failure: false,
            refusal: None,
            failure: None,
            shown: HashSet::new(),
            partial: false,
            _subscriptions: subscriptions,
            listening: HashMap::new(),
        }
    }

    pub fn same_install(&self, installed: &Installed) -> bool {
        &self.installed == installed
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.stopped = true;
        self.snapshot = Arc::new(());
        self.sends.clear();
        self.wake = None;
        self.listening.clear();
        self._subscriptions.clear();
        self.seen = None;
        self.refusal = None;
        self.memory = Value::Null;
        self.saved = Value::Null;
        self.display.update(cx, |v, cx| {
            *v = Content {
                stopped: true,
                ..Content::default()
            };
            cx.notify()
        });
        cx.set_global(StatusChanged);
    }

    fn runtime_stopped(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.stopped && extension_host::is_off(&self.extension, cx) {
            self.stop(cx);
            self.problem(
                tr!(
                    glint_ui::locale(cx),
                    "This extension stopped after repeated errors. Restart Glint to try again."
                )
                .to_owned(),
                cx,
            );
        }
        self.stopped
    }

    pub fn open(&mut self, cx: &mut Context<Self>) {
        if self.active {
            self.enqueue(json!({"type":"open"}), cx);
        } else if self.panel.access.is_empty() {
            self.activate(cx);
        }
    }

    fn activate(&mut self, cx: &mut Context<Self>) {
        if self.active || self.stopped {
            return;
        }
        self.active = true;
        self.display.update(cx, |v, cx| {
            v.permissions.clear();
            cx.notify()
        });
        self._subscriptions
            .push(cx.observe_global::<SourcesChanged>(|this, cx| this.schedule(cx)));
        self._subscriptions
            .push(cx.observe_global::<config::AppConfig>(|this, cx| {
                this.enqueue(json!({"type":"settings"}), cx)
            }));
        if self.panel.access.contains(&PanelAccess::Chats) {
            let chats = chats_list::chats(cx);
            self._subscriptions
                .push(cx.observe(&chats, |this, _, cx| this.schedule(cx)));
        }
        self.enqueue(json!({"type":"open"}), cx);
    }

    fn enqueue(&mut self, event: Value, cx: &mut Context<Self>) {
        if !self.events.push(event) {
            self.problem(
                tr!(glint_ui::locale(cx), "The panel is busy. Try again.").to_owned(),
                cx,
            );
        }
        self.schedule(cx);
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        if self.scheduled || self.stopped || !self.active {
            return;
        }
        self.scheduled = true;
        // Work or a chat may still be updating. Only look at them once
        // their owning entity has put back the current value.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            this.update(cx, |this, cx| {
                this.scheduled = false;
                this.refresh(cx);
            })
            .ok();
        });
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.runtime_stopped(cx) || !self.active {
            return;
        }
        let sources = Sources::collect(&self.extension, &self.panel, cx);
        if self.panel.access.contains(&PanelAccess::Tasks) {
            for (handle, ws) in windows::open_windows(cx) {
                let work = &ws.read(cx).work;
                if sources.windows.contains_key(&handle)
                    && (work.panel_snapshot_expired()
                        || (sources.loading && work.panel_snapshot().is_none()))
                {
                    ws.update(cx, |ws, cx| ws.read_panel_tasks(cx));
                }
            }
        }
        let changed = self
            .seen
            .as_ref()
            .is_none_or(|prior| !prior.matches(&sources));
        if changed {
            self.snapshot = Arc::new(());
            let gone = self.sends.iter().filter(|pending| {
                sources.windows.get(&pending.window) != Some(&pending.host)
                    || !sources.may_answer(&pending.target, &pending.question)
            });
            let gone: Vec<_> = gone.map(|pending| pending.target.clone()).collect();
            for target in &gone {
                self.take_back(target, cx);
                self.unavailable(cx);
            }
            // A revision fences old controls, including a request replaced
            // by an identical one. Removing a source clears its visible data. A folder's last
            // chat can go before the folder does, and leave its words in the view until then.
            let old = self.seen.as_ref();
            let removed = old.is_some_and(|old| {
                old.targets
                    .iter()
                    .any(|(k, v)| sources.targets.get(k).is_none_or(|t| !t.same(v)))
            });
            let left = sources.windows.is_empty() || !self.shown.is_subset(&sources.projects);
            let shown = &self.shown;
            self.display.update(cx, |display, cx| {
                display.revision = display.revision.wrapping_add(1);
                if removed || left {
                    // The tab can keep a local draft for a different,
                    // unchanged ticket.
                    display.targets.retain(|id, old| {
                        sources.targets.get(id).is_some_and(|new| {
                            match (&old.question, &new.target.question) {
                                (Some(a), Some(b)) => a.same_request(b),
                                (None, None) => true,
                                _ => false,
                            }
                        })
                    });
                    // Without its folder's access the old guest text goes at
                    // once. Otherwise only the rows of what is gone do: the
                    // person may be typing in another one.
                    match (&mut display.view, old) {
                        (Some(view), Some(old)) if sources.keep_view_of(old, shown) => {
                            sources.take_out_gone(Arc::make_mut(view), old)
                        }
                        (view, _) => *view = None,
                    }
                    cx.set_global(StatusChanged);
                    cx.notify();
                }
            });
            // What was wrong with a view goes with it, and with its folder what the extension
            // said: that can name the folder's chats and tasks too.
            if self.display.read(cx).view.is_none() {
                let partial = std::mem::take(&mut self.partial);
                if left {
                    self.shown.clear();
                }
                if (left && self.failure.take().is_some()) || partial {
                    self.show_standing(cx);
                }
            }
            self.observe_requests(&sources, cx);
            self.seen = Some(sources);
            self.events.changed();
        }
        let Some(input) = &self.seen else { return };
        if input.windows.is_empty() {
            self.wake = None;
            self.events = Mailbox::default();
            self.in_flight = None;
            self.memory = Value::Null;
            return;
        }
        // Never present a project with a pending first read as an empty one.
        if self.busy || (input.loading && self.display.read(cx).view.is_none()) {
            return;
        }
        // Publishing a response commits the gesture. If another source
        // changed while it ran, keep the gesture ahead of later ones and
        // apply it once to the latest snapshot.
        let Some(event) = self.in_flight.take().or_else(|| self.events.take()) else {
            return;
        };
        self.in_flight = Some(event.clone());
        self.busy = true;
        let revision = self.display.read(cx).revision;
        let file = (!self.read).then(|| self.file.clone()).flatten();
        let previous = self.saved.clone();
        let memory = self.memory.clone();
        let locale = if glint_ui::locale(cx) == Locale::Ru {
            "ru"
        } else {
            "en"
        };
        let chats = input.chats.clone();
        let tasks = input.tasks.clone();
        let partial = input.partial;
        let panel = self.panel.clone();
        let targets: HashMap<String, bool> = input
            .targets
            .iter()
            .map(|(id, ep)| (id.clone(), ep.target.question.is_some()))
            .collect();
        let load = cx.background_spawn(async move {
            let state = match file {
                Some(file) => file.read()?,
                None => previous,
            };
            let now = milliseconds(SystemTime::now());
            let offset = LocalZone.offset_at(i64::try_from(now / 1000).unwrap_or_default());
            let request = json!({
                "version": 1, "now": now, "offsetSeconds": offset, "locale": locale,
                "event": event, "memory": memory, "state": state,
                "chats": chats, "tasks": tasks, "partial": partial
            });
            Ok::<_, glint_base::panel::StateError>(request)
        });
        cx.spawn(async move |this, cx| {
            let request = load.await;
            let result = this.update(cx, |this, cx| {
                // Loading state can outlive a project's permission. The
                // guest must not receive a snapshot from before the edit.
                if this.stopped
                    || this.display.read(cx).revision != revision
                    || this
                        .seen
                        .as_ref()
                        .is_none_or(|sources| !sources.still_allowed(&this.extension, cx))
                {
                    this.busy = false;
                    this.schedule(cx);
                    return None;
                }
                // An unreadable state may contain the only copy of the
                // person's preferences. Never overwrite it with defaults.
                let request = match request {
                    Ok(request) => request,
                    Err(error) => {
                        this.publish(revision, Err(error.into()), cx);
                        return None;
                    }
                };
                this.read = true;
                this.saved = request["state"].clone();
                Some(extension_host::update_panel(
                    &this.extension,
                    &this.name,
                    &panel.id,
                    request,
                    Arc::downgrade(&this.snapshot),
                    cx,
                ))
            });
            let Ok(Some(job)) = result else { return };
            let returned = job.await;
            let validated = cx
                .background_spawn(async move {
                    let value = returned?;
                    View::read(value, &panel, |id| targets.get(id).copied())
                        .map_err(anyhow::Error::from)
                })
                .await;
            this.update(cx, |this, cx| this.publish(revision, validated, cx))
                .ok();
        })
        .detach();
    }

    fn observe_requests(&mut self, sources: &Sources, cx: &mut Context<Self>) {
        let mut listening = HashMap::new();
        for endpoint in sources.targets.values() {
            let Owner::Chat(chat) = &endpoint.owner else {
                continue;
            };
            let Some(live) = chat.upgrade() else { continue };
            let id = live.entity_id();
            listening.entry(id).or_insert_with(|| {
                self.listening.remove(&id).unwrap_or_else(|| {
                    // Replacing a question or updating a PR can leave the
                    // activity (and hence the tab badge) exactly as it was.
                    let mut last = ChatChanges::of(live.read(cx));
                    cx.observe(&live, move |this, chat, cx| {
                        let now = ChatChanges::of(chat.read(cx));
                        if last != now {
                            last = now;
                            this.schedule(cx);
                        }
                    })
                })
            });
        }
        self.listening = listening;
    }

    fn problem(&mut self, message: String, cx: &mut App) {
        self.failure = Some(message);
        self.display.update(cx, |data, _| {
            if let Some(view) = &mut data.view {
                Arc::make_mut(view).status = None;
            }
        });
        self.show_standing(cx);
        cx.set_global(StatusChanged);
    }

    fn unavailable(&mut self, cx: &mut App) {
        self.refuse(Refusal::Gone, cx)
    }

    fn refuse(&mut self, why: Refusal, cx: &mut App) {
        self.refusal = Some(why);
        self.show_standing(cx)
    }

    /// The person's next gesture: they have read why the last one came to nothing.
    fn forget_refusal(&mut self, cx: &mut App) {
        if self.refusal.take().is_some() {
            self.show_standing(cx)
        }
    }

    fn show_standing(&self, cx: &mut App) {
        let standing = self.standing(cx);
        self.display.update(cx, |display, cx| {
            display.error = standing;
            cx.notify()
        });
    }

    /// What stands above the rows: what came of the person's own gesture, and below it what is
    /// wrong with the extension. Neither may hide the other.
    fn standing(&self, cx: &App) -> Option<String> {
        let locale = glint_ui::locale(cx);
        let refusal = self.refusal.map(|why| match why {
            Refusal::Gone => tr!(locale, "This request is no longer available."),
            Refusal::NotWritten => tr!(locale, "Could not write the reply to the agent."),
        });
        match (refusal, &self.failure) {
            (Some(refusal), Some(failure)) => Some(format!("{refusal}\n{failure}")),
            (Some(refusal), None) => Some(refusal.to_owned()),
            (None, Some(failure)) => Some(failure.clone()),
            (None, None) => self
                .partial
                .then(|| tr!(locale, "Some sources are unavailable.").to_owned()),
        }
    }

    fn publish(&mut self, revision: u64, view: anyhow::Result<View>, cx: &mut Context<Self>) {
        if self.runtime_stopped(cx) {
            return;
        }
        self.busy = false;
        if self.display.read(cx).revision != revision {
            self.schedule(cx);
            return;
        }
        let Some(sources) = &self.seen else { return };
        let fresh = Sources::collect(&self.extension, &self.panel, cx);
        if !sources.matches(&fresh) || sources.windows.is_empty() {
            self.schedule(cx);
            return;
        }
        self.in_flight = None;
        let view = match view {
            Ok(view) => view,
            Err(error) => {
                if !self.announced_failure
                    && let Some((_, ws)) = windows::open_windows(cx)
                        .into_iter()
                        .find(|(w, _)| sources.windows.contains_key(w))
                {
                    self.announced_failure = true;
                    let title = format!("{} · {}", self.name, self.panel.id);
                    ws.update(cx, |ws, cx| {
                        ws.notify(Notification::error(title).message(error.to_string()), cx)
                    });
                }
                self.shown.extend(sources.told_of());
                self.problem(error.to_string(), cx);
                if self.events.has_work() {
                    self.schedule(cx);
                }
                return;
            }
        };
        self.announced_failure = false;
        let targets = sources
            .targets
            .iter()
            .map(|(key, e)| (key.clone(), e.target.clone()))
            .collect();
        let view = Arc::new(view);
        self.memory = view.memory.clone();
        self.failure = None;
        self.shown = sources.told_of();
        self.partial = sources.partial;
        let standing = self.standing(cx);
        self.display.update(cx, |data, cx| {
            data.view = Some(view.clone());
            data.targets = targets;
            data.error = standing;
            cx.notify()
        });
        cx.set_global(StatusChanged);
        if let Some(message) = &view.notify
            && self
                .notified
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            let windows = windows::open_windows(cx);
            if let Some((_, ws)) = windows
                .into_iter()
                .find(|(w, _)| sources.windows.contains_key(w))
            {
                self.notified = Some(Instant::now());
                ws.update(cx, |ws, cx| {
                    ws.notify(
                        Notification::info(self.name.clone()).message(message.clone()),
                        cx,
                    )
                });
            }
        }
        self.wake = view.wake_at.map(|at| {
            let wait = Duration::from_millis(
                at.saturating_sub(milliseconds(SystemTime::now()))
                    .clamp(1000, 86_400_000),
            );
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update(cx, |this, cx| this.enqueue(json!({"type":"timer"}), cx))
                    .ok();
            })
        });
        if let Some(file) = self.file.clone()
            && self.saved != view.state
        {
            self.busy = true;
            let save = cx.background_spawn(async move { file.save(&view.state).map(|()| view) });
            cx.spawn(async move |this, cx| {
                let result = save.await;
                this.update(cx, |this, cx| {
                    this.busy = false;
                    match result {
                        Ok(saved) => this.saved = saved.state.clone(),
                        Err(error) => this.problem(error.to_string(), cx),
                    }
                    if this.events.has_work() {
                        this.schedule(cx)
                    }
                })
                .ok();
            })
            .detach();
        } else if self.events.has_work() {
            self.schedule(cx)
        }
    }
    fn act(&mut self, gesture: &Gesture, cx: &mut Context<Self>) {
        if self.runtime_stopped(cx) {
            return;
        }
        if matches!(gesture.action, Interaction::Grant) {
            // Check just the requesting window. No projection before consent.
            let allowed = windows::open_windows(cx).into_iter().any(|(w, ws)| {
                w == gesture.window && super::sources::allowed(ws.read(cx), &self.extension, cx)
            });
            if allowed {
                self.activate(cx);
            }
            return;
        }
        let fresh = Sources::collect(&self.extension, &self.panel, cx);
        let Some(&host) = fresh.windows.get(&gesture.window) else {
            return;
        };
        if !self.active {
            return;
        }
        if let Interaction::Undo(target) = &gesture.action {
            let latest = || Some(self.sends.last()?.target.clone());
            if let Some(target) = target.clone().or_else(latest) {
                self.take_back(&target, cx);
            }
            return;
        }
        if self.refusal == Some(Refusal::Gone) {
            self.forget_refusal(cx);
        }
        if self.display.read(cx).revision != gesture.revision {
            self.unavailable(cx);
            return;
        }
        match &gesture.action {
            Interaction::Grant | Interaction::Undo(_) => {}
            Interaction::Event(event) => {
                if event["type"] == "refresh" {
                    self.forget_refusal(cx);
                    if self.panel.access.contains(&PanelAccess::Tasks) {
                        for (handle, ws) in windows::open_windows(cx) {
                            if fresh.windows.contains_key(&handle) {
                                ws.update(cx, |ws, _| ws.work.expire_panel_snapshot());
                            }
                        }
                    }
                }
                self.enqueue(event.clone(), cx)
            }
            Interaction::Open(id) => {
                let Some(old) = self.seen.as_ref().and_then(|seen| seen.targets.get(id)) else {
                    self.unavailable(cx);
                    return;
                };
                let Some(live) = fresh.targets.get(id).filter(|live| live.same(old)) else {
                    self.unavailable(cx);
                    return;
                };
                match &live.owner {
                    Owner::Chat(chat) => {
                        if let Some(chat) = chat.upgrade() {
                            windows::bring_chat_to_front(chat, cx);
                        }
                    }
                    Owner::Task {
                        window,
                        workspace,
                        host,
                        folder,
                        number,
                    } => {
                        let folder = folder.clone();
                        let (handle, ws, host, number) =
                            (*window, workspace.clone(), *host, *number);
                        let extension = self.extension.clone();
                        cx.defer(move |cx| {
                            handle
                                .update(cx, |_, window, cx| {
                                    ws.update(cx, |ws, cx| {
                                        if super::sources::allowed(ws, &extension, cx)
                                            && ws.work.id() == host
                                            && ws.work.panel_snapshot().is_some_and(|s| {
                                                s.folder == folder && s.task(number).is_some()
                                            })
                                        {
                                            window.activate_window();
                                            ws.start_work(cx);
                                            ws.show_task(number, window, cx);
                                        }
                                    })
                                    .ok();
                                })
                                .ok();
                        });
                    }
                }
            }
            Interaction::Answer {
                target,
                question,
                answers,
                undo_ms,
            } => {
                let visible = self.display.read(cx).view.as_ref().is_some_and(|view| {
                    view.sections.iter().flat_map(|s| &s.rows).any(|row| {
                        row.target.as_ref() == Some(target)
                            && row.reply.as_ref().is_some_and(|r| r.undo_ms == *undo_ms)
                    })
                });
                // One reply to a question at a time, from whichever window: also one that went and
                // that the agent has not read yet.
                let answered = self.display.read(cx).reply_to(target).is_some();
                if !visible
                    || answered
                    || !fresh.may_answer(target, question)
                    || !self.panel.access.contains(&PanelAccess::Reply)
                    || *undo_ms > 60_000
                {
                    self.unavailable(cx);
                    return;
                }
                let wait = Duration::from_millis(*undo_ms);
                let to = target.clone();
                let timer = cx.spawn(async move |this, cx| {
                    if !wait.is_zero() {
                        cx.background_executor().timer(wait).await;
                    }
                    this.update(cx, |this, cx| this.deliver(&to, cx)).ok();
                });
                self.sends.push(SendLater {
                    window: gesture.window,
                    host,
                    target: target.clone(),
                    question: (**question).clone(),
                    answers: answers.clone(),
                    _timer: timer,
                });
                self.display.update(cx, |display, cx| {
                    // Those that went and whose question is gone with them.
                    let targets = &display.targets;
                    display
                        .replies
                        .retain(|reply| reply.undo || targets.contains_key(&reply.target));
                    display.replies.push(Sending {
                        window: gesture.window,
                        target: target.clone(),
                        answer: question.said(answers),
                        undo: !wait.is_zero(),
                    });
                    cx.notify();
                });
            }
        }
    }

    /// The pending reply to `target` does not go: the person took it back, or it has no one to go
    /// to.
    fn take_back(&mut self, target: &str, cx: &mut App) {
        let count = self.sends.len();
        self.sends.retain(|send| send.target != target);
        // One that is being written already cannot be taken back.
        if self.sends.len() < count {
            self.not_sent(target, cx);
        }
    }

    /// The reply to `target` did not go after all.
    fn not_sent(&self, target: &str, cx: &mut App) {
        self.display.update(cx, |display, cx| {
            display.replies.retain(|reply| reply.target != target);
            cx.notify()
        })
    }

    fn deliver(&mut self, target: &str, cx: &mut Context<Self>) {
        if self.runtime_stopped(cx) {
            return;
        }
        let Some(at) = self.sends.iter().position(|send| send.target == target) else {
            return;
        };
        let send = self.sends.remove(at);
        self.display.update(cx, |display, cx| {
            let mut replies = display.replies.iter_mut();
            if let Some(reply) = replies.find(|reply| reply.target == target) {
                reply.undo = false;
            }
            cx.notify()
        });
        let current = Sources::collect(&self.extension, &self.panel, cx);
        let valid = extension_host::running_for_reply(&self.extension, cx)
            && current.windows.get(&send.window) == Some(&send.host)
            && current.may_answer(&send.target, &send.question);
        let pending = current
            .targets
            .get(&send.target)
            .filter(|_| valid)
            .and_then(|ep| {
                let Owner::Chat(chat) = &ep.owner else {
                    return None;
                };
                chat.update(cx, |chat, cx| {
                    chat.send_panel_answer(&send.question, &send.answers, cx)
                })
                .ok()
                .flatten()
            });
        let Some(write) = pending else {
            self.not_sent(&send.target, cx);
            self.unavailable(cx);
            self.enqueue(json!({"type":"reply","id":send.target,"sent":false}), cx);
            return;
        };
        cx.spawn(async move |this, cx| {
            let sent = write.await;
            this.update(cx, |this, cx| {
                if this.runtime_stopped(cx) {
                    return;
                }
                if sent {
                    this.forget_refusal(cx);
                } else {
                    this.not_sent(&send.target, cx);
                    this.refuse(Refusal::NotWritten, cx);
                }
                this.enqueue(json!({"type":"reply","id":send.target,"sent":sent}), cx);
            })
            .ok();
        })
        .detach();
    }
}

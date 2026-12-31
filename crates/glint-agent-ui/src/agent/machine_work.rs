//! What a chat did on another machine, taken from there: read for the bar, shown in a Changes tab,
//! its conflicts resolved there, its worktree removed there. The cards are a worktree chat's
//! ([`super::worktree`]); what git does is [`super::branch`]'s.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use glint_agent::history::SessionSummary;
use glint_agent::remote_chat::{Head, Over, Record, There};
use glint_platform::remote::Machine;
use glint_project::git::merge::MergeBase;
use glint_project::git::worktree::Loss;
use gpui_kit::{AppContext as _, Context};

use super::AgentView;
use super::branch::{At, ChatBranch, Far, Unread};
use super::paired::{self, Refused, machines_of};
use super::worktree::{Card, Ended, WorktreeCardText, removal_words};

/// The work of a chat on another machine, for a Changes tab: its commits are in the project here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkThere {
    /// The project here.
    pub project: PathBuf,
    /// Which chat it is of, as a tab keeps it: no folder of this computer.
    pub key: PathBuf,
    /// The chat's branch.
    pub branch: String,
    /// The branch its merge goes into, as a person reads it.
    pub base_label: String,
    /// The commit it is compared with.
    pub since: String,
    /// The commit with every file as it was there when it was read, uncommitted ones included.
    pub commit: String,
}

impl WorkThere {
    /// The name of its tab: the branch without the folder part of its name.
    pub fn name(&self) -> String {
        let name = self.branch.rsplit('/').next();
        name.unwrap_or(&self.branch).to_owned()
    }
}

/// The branch of the chat of `record` on `machine`; its project is `project` here.
fn branch_there(
    project: PathBuf,
    there: &There,
    record: &Record,
    machine: Machine,
    one_at_a_time: Arc<Mutex<()>>,
) -> ChatBranch {
    ChatBranch {
        project,
        name: there.branch.clone(),
        base: MergeBase {
            branch: Some(there.base.clone()),
            commit: there.start.clone(),
        },
        at: At::There(Box::new(Far {
            id: there.machine.clone(),
            machine,
            name: there.name.clone(),
            clone: there.project.clone(),
            worktree: there.worktree.clone(),
            chat: record.id().to_owned(),
            one_at_a_time,
        })),
    }
}

/// A worktree on another machine that is to go: this chat's, or a past chat's.
#[derive(Clone)]
pub(super) struct RemovalThere {
    branch: ChatBranch,
    /// What goes with it, as the person was told; `None`: the machine does not answer, so nothing
    /// can be removed there.
    loss: Option<Loss>,
    /// The past chat that goes too.
    trash: Option<SessionSummary>,
    /// Its agent was at work when Glint saw it last.
    at_work: bool,
}

impl RemovalThere {
    /// The worktree of the open chat that works on `branch`.
    pub(super) fn of(branch: ChatBranch) -> Self {
        Self {
            branch,
            loss: None,
            trash: None,
            at_work: false,
        }
    }

    /// The question before it goes.
    pub(super) fn card(&self) -> WorktreeCardText {
        let name = &self.branch.name;
        let text = match (&self.loss, self.branch.far()) {
            (Some(loss), _) => removal_words(name, loss, ""),
            (None, Some(far)) => format!(
                "Remove the worktree {name}? {} does not answer: the folder {} stays there.",
                far.name, far.worktree
            ),
            (None, None) => format!("Remove the worktree {name}?"),
        };
        let (title, rest) = text.split_once('?').unwrap_or((&text, ""));
        let mut lines = vec![rest.trim().to_owned()];
        if self.at_work {
            lines.insert(0, "Its agent may still be working there.".to_owned());
        }
        lines.retain(|line| !line.is_empty());
        WorktreeCardText {
            title: format!("{title}?"),
            lines,
            buttons: vec!["Remove".to_owned(), "Cancel".to_owned()],
        }
    }
}

/// How the worktree of a chat on another machine ended; `None` while the chat works in it.
pub(super) fn ended_there(there: &There) -> Option<Ended> {
    let folder = there.worktree.clone();
    Some(match there.over? {
        Over::Removed => Ended::Removed,
        Over::Gone => Ended::Gone(folder),
        Over::Left => Ended::LeftThere {
            machine: there.name.clone(),
            folder,
        },
    })
}

impl AgentView {
    /// Whether the chat works on a branch of its own, in a worktree here or on another machine.
    pub(super) fn has_branch(&self) -> bool {
        self.worktree.worktree.is_some() || self.works_there()
    }

    /// The branch the chat works on, when it has one of its own. `None` too for a chat whose
    /// machine is no longer one of Glint's: nothing can be done with that branch.
    pub(super) fn chat_branch(&self) -> Option<ChatBranch> {
        if let Some(worktree) = &self.worktree.worktree {
            return Some(ChatBranch {
                project: worktree.project.clone(),
                name: worktree.branch.clone(),
                base: worktree.base.clone(),
                at: At::Here(worktree.path.clone()),
            });
        }
        let (there, record) = (self.session.there()?, self.session.record()?);
        let machine = self.session.remote()?.machine.clone();
        let one_at_a_time = self.machine.one_at_a_time.clone();
        let project = self.project_root();
        Some(branch_there(project, there, record, machine, one_at_a_time))
    }

    /// Why nothing can be done on the chat's machine now: it does not answer.
    pub(super) fn machine_silent(&self) -> Option<String> {
        self.session.machine_away()?;
        // Fixed words, as every reason in a menu: those are drawn in the interface's language.
        Some(glint_l10n::en!("The machine does not answer.").to_owned())
    }

    // ----- the bar -----

    /// Whether the bar may be read now. From another machine one read ends before the next starts,
    /// however long it takes, and none starts while the machine does not answer.
    pub(super) fn may_read_there(&mut self, branch: &ChatBranch) -> bool {
        if branch.far().is_none() {
            return true;
        }
        if self.session.machine_away().is_some() || self.machine.reading {
            self.machine.read_again = true;
            return false;
        }
        self.machine.reading = true;
        self.machine.read_again = false;
        true
    }

    /// A read of the bar ended: another one was asked for meanwhile, or none.
    pub(super) fn read_there_ends(&mut self, cx: &mut Context<Self>) {
        self.machine.reading = false;
        self.read_there_again(cx);
    }

    /// Reads the bar if that waited: for the read before it, or for the machine.
    pub(super) fn read_there_again(&mut self, cx: &mut Context<Self>) {
        if self.machine.read_again && !self.machine.reading && self.session.machine_away().is_none()
        {
            self.read_worktree_state(cx);
        }
    }

    /// This computer's git changed: what the chat did there, as it was read last, beside the
    /// branch it goes into as that is now. The machine is not asked.
    pub(super) fn read_work_again(&mut self, cx: &mut Context<Self>) {
        let (Some(branch), Some(work)) = (self.chat_branch(), self.machine.work.clone()) else {
            return;
        };
        let git = self.worktree.options.git.clone();
        let read = cx.background_spawn(async move { branch.read_work(&git, work) });
        self.machine._read_here = Some(cx.spawn(async move |this, cx| {
            let Ok(state) = read.await else {
                return;
            };
            this.update(cx, |this, cx| {
                // Newer work came from there meanwhile, with its own.
                if state.work == this.machine.work {
                    this.show_preview(state.preview);
                    this.pull_publish_read(state.publish, cx);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// What the chat did on its machine, as it was read last; `None` until it was read.
    pub fn work_there(&self) -> Option<WorkThere> {
        let work = self.machine.work.as_ref()?;
        let branch = self.chat_branch()?;
        Some(WorkThere {
            key: self.branch_key()?,
            base_label: branch.base_label(),
            branch: branch.name,
            project: branch.project,
            since: work.base.clone(),
            commit: work.commit.clone(),
        })
    }

    /// What a Changes tab knows the chat's branch by: its worktree's folder, or a name for the one
    /// on another machine.
    pub fn branch_key(&self) -> Option<PathBuf> {
        if let Some(worktree) = &self.worktree.worktree {
            return Some(worktree.path.clone());
        }
        // The record's id is no path of this computer, and no other chat has it.
        self.session.there()?;
        let record = self.session.record()?;
        Some(PathBuf::from(format!("glint-chat-{}", record.id())))
    }

    // ----- a conflict -----

    /// Resolve in Chat for a chat on another machine: that one is given the base as it is here,
    /// which `origin` may not have yet, and then the agent is asked to merge it.
    pub(super) fn resolve_there(&mut self, branch: ChatBranch, cx: &mut Context<Self>) {
        let Some(work) = self.machine.work.clone() else {
            return;
        };
        let git = self.worktree.options.git.clone();
        let label = branch.base_label();
        let sent = cx.background_spawn(async move { branch.send_base(&git, &work) });
        self.machine._resolve = Some(cx.spawn(async move |this, cx| {
            let sent = sent.await;
            this.update(cx, |this, cx| {
                match sent {
                    Ok(commit) => {
                        let commit = glint_project::git::worktree::short_id(&commit);
                        this.ask_to_resolve(&format!("{label} ({commit})"), cx);
                    }
                    // The card stays: the person may ask again.
                    Err(error) => {
                        this.session
                            .note_error(format!("Could not ask to resolve the conflicts: {error}"));
                        this.sync(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    // ----- removing -----

    /// The chat's worktree on the other machine is over, now and when the chat is opened again.
    pub(super) fn over_there(&mut self, over: Over) {
        self.session.worktree_there_is(over);
        self.worktree.ended = self.session.there().and_then(ended_there);
        self.worktree.preview = None;
        self.worktree.card = None;
    }

    /// Asks before removing a worktree on another machine; with nothing to lose there, and nobody
    /// at work, it goes at once.
    pub(super) fn ask_remove_there(&mut self, removal: RemovalThere, cx: &mut Context<Self>) {
        if self.not_removed_now(&removal.branch, cx) {
            return;
        }
        let git = self.worktree.options.git.clone();
        let read = cx.background_spawn({
            let branch = removal.branch.clone();
            async move { branch.loss(&git) }
        });
        cx.spawn(async move |this, cx| {
            let loss = read.await;
            this.update(cx, |this, cx| {
                // It answers again, and its agent is at work still; or this chat merges by now, and
                // the question would take that card's place.
                if this.not_removed_now(&removal.branch, cx) {
                    return;
                }
                let loss = match loss {
                    Ok(loss) => Some(loss),
                    Err(Unread::Away) => None,
                    // Somebody removed it there already.
                    Err(Unread::Gone) => {
                        return this.removed_there(&removal.branch, removal.trash, cx);
                    }
                    Err(Unread::Refused(why)) => {
                        return this.say(format!("Could not remove the worktree: {why}"), cx);
                    }
                };
                let unasked = !removal.at_work && loss.as_ref().is_some_and(Loss::is_nothing);
                let removal = RemovalThere { loss, ..removal };
                if unasked {
                    return this.remove_there(removal, cx);
                }
                this.worktree.card = Some(Card::RemoveThere(Box::new(removal)));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Says `what` went wrong in the chat.
    fn say(&mut self, what: String, cx: &mut Context<Self>) {
        self.session.note_error(what);
        self.sync(cx);
        cx.notify();
    }

    /// Says why the worktree of `branch` cannot be removed now; `false`: it can.
    fn not_removed_now(&mut self, branch: &ChatBranch, cx: &mut Context<Self>) -> bool {
        let ours = self.is_our_branch(branch);
        if ours && self.worktree.removing {
            return true;
        }
        let why = if ours {
            self.remove_blocked()
        } else {
            // A past chat's question would take the place of this one's merge card.
            self.merging()
                .then(|| format!("Remove {} when the merge is done.", branch.name))
        };
        let blocked = why.is_some();
        if let Some(why) = why {
            self.say(why, cx);
        }
        blocked
    }

    /// A past chat on another machine to the Trash, with its worktree there. One whose machine is no
    /// longer among Glint's goes alone, as does one whose worktree is gone already.
    pub(super) fn trash_there(&mut self, summary: SessionSummary, cx: &mut Context<Self>) {
        if self.is_our_record(&summary.id) {
            if self.worktree.ended.is_some() {
                return self.trash_conversation(summary, cx);
            }
            if let Some(branch) = self.chat_branch() {
                let removal = RemovalThere {
                    trash: Some(summary),
                    ..RemovalThere::of(branch)
                };
                return self.ask_remove_there(removal, cx);
            }
        }
        let app = machines_of(cx);
        let machines = self.worktree.options.machines.clone();
        let (file, folder) = (summary.path.clone(), summary.folder.clone());
        let read = cx.background_spawn(async move {
            let record = Record::of(&file)?;
            let Head { there, busy, .. } = record.head().ok()?;
            if matches!(there.over, Some(Over::Removed | Over::Gone)) {
                return None;
            }
            let machine = machines
                .iter()
                .find(|machine| machine.id == there.machine)?;
            let remote = app?.remote(machine).ok()?;
            let one_at_a_time = Arc::default();
            let branch = branch_there(folder, &there, &record, remote.machine, one_at_a_time);
            Some(RemovalThere {
                at_work: busy,
                ..RemovalThere::of(branch)
            })
        });
        cx.spawn(async move |this, cx| {
            let removal = read.await;
            this.update(cx, |this, cx| match removal {
                Some(mut removal) => {
                    removal.trash = Some(summary);
                    this.ask_remove_there(removal, cx);
                }
                None => this.trash_conversation(summary, cx),
            })
            .ok();
        })
        .detach();
    }

    fn is_our_record(&self, id: &str) -> bool {
        self.session
            .record()
            .is_some_and(|record| record.id() == id)
    }

    fn is_our_branch(&self, branch: &ChatBranch) -> bool {
        branch
            .far()
            .is_some_and(|far| self.is_our_record(&far.chat))
    }

    /// Removes the worktree there, its agent first. Without a `loss` the machine did not answer: the
    /// folder stays there, and the chat says where.
    pub(super) fn remove_there(&mut self, removal: RemovalThere, cx: &mut Context<Self>) {
        let ours = self.is_our_branch(&removal.branch);
        if ours && (self.merging() || self.worktree.pull.running()) {
            return;
        }
        if ours {
            self.session.end_agent();
        }
        let Some(told) = removal.loss.clone() else {
            return self.left_there(&removal.branch, removal.trash, cx);
        };
        if ours {
            self.worktree.removing = true;
        }
        let git = self.worktree.options.git.clone();
        let app = machines_of(cx);
        let machine = self.machine_of(&removal.branch);
        let branch = removal.branch.clone();
        let done = cx.background_spawn(async move {
            // Windows keeps a folder a program runs in.
            if let (Some(app), Some(machine), Some(far)) = (app, machine, branch.far()) {
                app.end_chat(&machine, &far.chat).map_err(|refused| {
                    let name = &far.name;
                    match refused {
                        Refused::Away => Unread::Away,
                        why => Unread::Refused(why.text(name, glint_l10n::Locale::En)),
                    }
                })?;
            }
            // The agent may have worked on since the person was told what goes.
            let now = match branch.loss(&git) {
                Ok(now) => Some(now),
                Err(Unread::Refused(why)) => {
                    log::warn!("agent chat: what a removed worktree has is not known: {why}");
                    None
                }
                Err(error) => return Err(error),
            };
            if told.is_nothing() && now.as_ref().is_some_and(|now| !now.is_nothing()) {
                return Ok(now);
            }
            // A branch whose commits the base may not have stays there.
            let merged = now.is_some_and(|now| now.unmerged_commits == 0);
            branch.remove_there(&git, merged).map(|()| None)
        });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                if ours {
                    this.worktree.removing = false;
                }
                let loss = match done {
                    Ok(None) | Err(Unread::Gone) => {
                        return this.removed_there(&removal.branch, removal.trash, cx);
                    }
                    // Nothing was to be lost and something is, or the machine went away since it was
                    // asked: the person decides anew.
                    Ok(now) => now,
                    Err(Unread::Away) => None,
                    Err(Unread::Refused(why)) => {
                        return this.say(format!("Could not remove the worktree: {why}"), cx);
                    }
                };
                let removal = RemovalThere {
                    loss,
                    at_work: false,
                    ..removal
                };
                this.worktree.card = Some(Card::RemoveThere(Box::new(removal)));
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The settings of the machine `branch` is on.
    fn machine_of(&self, branch: &ChatBranch) -> Option<glint_settings::settings::MachineSettings> {
        let id = &branch.far()?.id;
        let machines = &self.worktree.options.machines;
        machines.iter().find(|machine| machine.id == *id).cloned()
    }

    /// The worktree there is gone.
    fn removed_there(
        &mut self,
        branch: &ChatBranch,
        trash: Option<SessionSummary>,
        cx: &mut Context<Self>,
    ) {
        if self.is_our_branch(branch) {
            self.over_there(Over::Removed);
        }
        if let Some(watch) = paired::watch(cx)
            && let Some(far) = branch.far()
        {
            watch.update(cx, |watch, _| watch.changed(&far.id));
        }
        if let Some(summary) = trash {
            self.trash_conversation(summary, cx);
        }
        cx.notify();
    }

    /// The machine does not answer, and the person removes the chat's worktree all the same: only
    /// what is here of it goes.
    fn left_there(
        &mut self,
        branch: &ChatBranch,
        trash: Option<SessionSummary>,
        cx: &mut Context<Self>,
    ) {
        if let Some(far) = branch.far() {
            if self.is_our_branch(branch) {
                self.over_there(Over::Left);
            } else {
                let (name, folder) = (&far.name, &far.worktree);
                self.session.note_error(format!(
                    "{name} did not answer: the folder {folder} is still there."
                ));
                self.sync(cx);
            }
        }
        let git = self.worktree.options.git.clone();
        let branch = branch.clone();
        cx.background_spawn(async move { branch.forget(&git) })
            .detach();
        if let Some(summary) = trash {
            self.trash_conversation(summary, cx);
        }
        cx.notify();
    }
}

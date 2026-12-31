//! What a chat did on another machine, taken from there: read for the bar, shown in a Changes tab,
//! its conflicts resolved there, its worktree removed there. The cards are a worktree chat's
//! ([`super::worktree`]); what git does is [`super::branch`]'s.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use glint_agent::history::SessionSummary;
use glint_agent::remote_chat::{Record, There};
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

/// The question before a worktree on another machine goes. No `loss`: the machine does not answer,
/// so nothing can be removed there.
pub(super) fn removal_card(branch: &ChatBranch, loss: Option<&Loss>) -> WorktreeCardText {
    let text = match (loss, branch.far()) {
        (Some(loss), _) => removal_words(&branch.name, loss, ""),
        (None, Some(far)) => format!(
            "Remove the worktree {}? {} does not answer: the folder {} stays there.",
            branch.name, far.name, far.worktree
        ),
        (None, None) => format!("Remove the worktree {}?", branch.name),
    };
    let (title, rest) = text.split_once('?').unwrap_or((&text, ""));
    WorktreeCardText {
        title: format!("{title}?"),
        lines: vec![rest.trim().to_owned()],
        buttons: vec!["Remove".to_owned(), "Cancel".to_owned()],
    }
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
        let name = self.machine_name()?;
        Some(format!("{name} does not answer"))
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

    /// Asks before removing the worktree on another machine (this chat's, or a past chat's); with
    /// nothing to lose there it goes at once. `trash`: the past chat goes too.
    pub(super) fn ask_remove_there(
        &mut self,
        branch: ChatBranch,
        trash: Option<SessionSummary>,
        cx: &mut Context<Self>,
    ) {
        let ours = self.is_our_branch(&branch);
        if ours && self.remove_blocked().is_some() {
            return;
        }
        let git = self.worktree.options.git.clone();
        let read = cx.background_spawn({
            let branch = branch.clone();
            async move { branch.loss(&git) }
        });
        cx.spawn(async move |this, cx| {
            let loss = read.await;
            this.update(cx, |this, cx| {
                let loss = match loss {
                    Ok(loss) if loss.is_nothing() => {
                        return this.remove_there(branch, Some(loss), trash, cx);
                    }
                    Ok(loss) => Some(loss),
                    Err(Unread::Away) => None,
                    // Somebody removed it there already.
                    Err(Unread::Gone) => return this.removed_there(&branch, trash, cx),
                    Err(Unread::Refused(why)) => {
                        this.session
                            .note_error(format!("Could not remove the worktree: {why}"));
                        this.sync(cx);
                        cx.notify();
                        return;
                    }
                };
                this.worktree.card = Some(Card::RemoveThere {
                    branch: Box::new(branch),
                    loss,
                    trash: trash.map(Box::new),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A past chat on another machine to the Trash, with its worktree there. One whose machine is no
    /// longer among Glint's goes alone.
    pub(super) fn trash_there(&mut self, summary: SessionSummary, cx: &mut Context<Self>) {
        if self.is_our_record(&summary.id)
            && let Some(branch) = self.chat_branch()
        {
            return self.ask_remove_there(branch, Some(summary), cx);
        }
        let app = machines_of(cx);
        let machines = self.worktree.options.machines.clone();
        let (file, folder) = (summary.path.clone(), summary.folder.clone());
        let read = cx.background_spawn(async move {
            let record = Record::of(&file)?;
            let there = record.head().ok()?.there;
            let machine = machines
                .iter()
                .find(|machine| machine.id == there.machine)?;
            let remote = app?.remote(machine).ok()?;
            Some(branch_there(
                folder,
                &there,
                &record,
                remote.machine,
                Arc::default(),
            ))
        });
        cx.spawn(async move |this, cx| {
            let branch = read.await;
            this.update(cx, |this, cx| match branch {
                Some(branch) => this.ask_remove_there(branch, Some(summary), cx),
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
    pub(super) fn remove_there(
        &mut self,
        branch: ChatBranch,
        loss: Option<Loss>,
        trash: Option<SessionSummary>,
        cx: &mut Context<Self>,
    ) {
        let ours = self.is_our_branch(&branch);
        if ours && (self.merging() || self.worktree.pull.running()) {
            return;
        }
        if ours {
            self.session.end_agent();
        }
        let Some(loss) = loss else {
            return self.left_there(&branch, trash, cx);
        };
        if ours {
            self.worktree.removing = true;
        }
        let merged = loss.unmerged_commits == 0;
        let git = self.worktree.options.git.clone();
        let app = machines_of(cx);
        let machine = self.machine_of(&branch);
        let done = cx.background_spawn({
            let branch = branch.clone();
            async move {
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
                branch.remove_there(&git, merged)
            }
        });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                if ours {
                    this.worktree.removing = false;
                }
                match done {
                    Ok(()) | Err(Unread::Gone) => this.removed_there(&branch, trash, cx),
                    // It went away since it was asked: the person decides anew.
                    Err(Unread::Away) => {
                        this.worktree.card = Some(Card::RemoveThere {
                            branch: Box::new(branch),
                            loss: None,
                            trash: trash.map(Box::new),
                        });
                    }
                    Err(Unread::Refused(why)) => {
                        this.session
                            .note_error(format!("Could not remove the worktree: {why}"));
                        this.sync(cx);
                    }
                }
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
            self.worktree.ended = Some(Ended::Removed);
            self.worktree.preview = None;
            self.worktree.card = None;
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
                self.worktree.ended = Some(Ended::LeftThere {
                    machine: far.name.clone(),
                    folder: far.worktree.clone(),
                });
                self.worktree.preview = None;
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

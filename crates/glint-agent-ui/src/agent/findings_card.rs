//! Find Issues in a chat: the request, sent as the person; reading the findings when the request's
//! turn ends; the Issues card drawn in place of a reply's `glint-findings` block; and Fix, Fix All,
//! Dismiss and Show in Changes.
//!
//! What a folder's findings are, and how a block is read, is
//! [`glint_git_ui::diff::findings`]. A chat asks about its own folder: its worktree, or the
//! repository its folder is in.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glint_agent::{EntryId, EntryKind};
use glint_kit::button::Button;
use glint_kit::link::Link;
use glint_l10n::{tr, trn};
use glint_project::git::Repository;
use gpui_kit::base::text::{MarkdownExtensions, MarkdownNode, markdown_ast as mdast};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FontWeight,
    InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Subscription, Task,
    WeakEntity, div, prelude::FluentBuilder as _, px,
};

use super::{AgentEvent, AgentView};
use glint_git_ui::diff::findings::{self, Block, Findings, Scope, Severity, State};

/// The name of the Markdown node a findings block becomes.
const NODE: &str = "glint-findings";

/// The findings block's parser takes nothing from the chat: the parsed reply is kept
/// from frame to frame (see `MarkdownExtensions::parser_revision`).
const PARSER_REVISION: u64 = 40;

/// Find Issues of one chat.
#[derive(Default)]
pub(super) struct ChatFindings {
    /// The request waiting for its turn's end.
    asking: Option<Asking>,
    /// Another Find Issues came while one was asking: it goes once that one's findings
    /// are in.
    again: bool,
    /// Reading an ended turn's findings (git, and the files' lines).
    reading: Option<Task<()>>,
    /// The repository the chat's folder is in, once found.
    repository: Option<PathBuf>,
    /// The transcript has a Find Issues request: its cards look their findings up.
    requested: bool,
    /// How many of the transcript's entries were looked at for a request.
    scanned: usize,
    /// The findings the chat's cards show, and the watch that redraws them.
    watched: Option<(PathBuf, Subscription)>,
}

/// A request waiting for its turn's end.
struct Asking {
    /// What is sent: the person's message it is.
    text: String,
    /// The folder whose findings it gives.
    folder: PathBuf,
    /// What the folder's changes are compared with (`None`: what is not committed).
    base: Option<String>,
    /// It was sent. A request made while a turn runs waits for that turn's end: its
    /// answer is then the next turn's, whatever an agent does with a message that comes
    /// while it works (Claude Code reads it after the turn, Codex takes it into the turn).
    sent: bool,
    /// The request in the thread, once it went: the turn it started is the one read. A
    /// request sent before the agent can start waits for it outside the thread (see
    /// [`AgentView::request_went`]).
    entry: Option<EntryId>,
}

impl AgentView {
    /// The folder Find Issues reviews: the chat's worktree, else the repository its
    /// folder is in. `None`: there is no repository, the chat's worktree is being made or has
    /// ended, or the chat works on another machine or is to go to one.
    pub fn findings_folder(&mut self) -> Option<PathBuf> {
        if self.worktree_ended().is_some() {
            return None;
        }
        if let Some(worktree) = self.chat_worktree() {
            return Some(worktree.path.clone());
        }
        if self.has_worktree() || self.runs_elsewhere() {
            return None;
        }
        if let Some(found) = &self.findings.repository {
            return Some(found.clone());
        }
        // Only a repository found is kept: a folder that is none yet may become one (the
        // person runs `git init`), and looking costs a few file checks.
        let git = self.worktree.options.git.clone();
        let found = Repository::discover_with(self.session.cwd(), git)
            .ok()
            .flatten()
            .map(|repo| repo.work_dir().to_path_buf());
        self.findings.repository.clone_from(&found);
        found
    }

    /// The name a review of this chat is kept under: its session's id (a chat with none
    /// yet has a name for the run of the app).
    fn findings_chat(&self, cx: &Context<Self>) -> String {
        findings_name(self.known_session(), cx.entity_id())
    }

    /// The name `chat`'s reviews are kept under ([`findings::Review::chat`]): a host finds
    /// the chat that found a finding by it.
    pub fn findings_name(chat: &Entity<AgentView>, cx: &App) -> String {
        findings_name(chat.read(cx).known_session(), chat.entity_id())
    }

    /// Find Issues (`glint.review.findIssues`): asks the chat's agent, as the person, to
    /// review the changes (its worktree's branch since it left its base with what is not
    /// committed, or what is not committed) and to end its reply with a findings block,
    /// read when the turn ends. A request while one waits goes once that one's findings
    /// are in. `false`: the chat cannot ask (no repository, its worktree ended).
    pub fn find_issues(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(folder) = self.findings_folder() else {
            return false;
        };
        if self.findings.asking.is_some() {
            self.findings.again = true;
            return true;
        }
        let (scope, base) = match self.chat_worktree() {
            Some(worktree) => (
                Scope::Branch {
                    branch: worktree.branch.clone(),
                    base: worktree.base_label(),
                },
                Some(
                    worktree
                        .base
                        .branch
                        .clone()
                        .unwrap_or_else(|| worktree.base.commit.clone()),
                ),
            ),
            None => (Scope::Uncommitted, None),
        };
        self.findings.asking = Some(Asking {
            text: findings::request(&scope, glint_ui::locale(cx)),
            folder: folder.clone(),
            base,
            sent: false,
            entry: None,
        });
        self.findings.requested = true;
        let store = self.watch_findings(&folder, cx);
        let chat = cx.entity();
        store.update(cx, |store, cx| store.set_asking(&chat, true, cx));
        self.send_request(cx);
        cx.notify();
        true
    }

    /// Sends the request that waits, once no turn runs.
    fn send_request(&mut self, cx: &mut Context<Self>) {
        let running = self.session.thread().is_running();
        let Some(asking) = &mut self.findings.asking else {
            return;
        };
        if asking.sent || running {
            return;
        }
        asking.sent = true;
        let text = asking.text.clone();
        self.send_about_folder(&text, cx);
    }

    /// Sends `text`, about the chat's own folder (Find Issues, Fix): a blank chat starts in
    /// the project for it, where the changes are, not in a worktree its first message would
    /// make.
    pub(crate) fn send_about_folder(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.chat_worktree().is_none() {
            self.start_in_project();
        }
        self.send_text(text, cx);
    }

    /// Where the message `text` went, once the chat sent it (every message comes by here):
    /// a Find Issues request that is now in the thread is read when the turn it started
    /// ends; one held until the agent can start goes later, and comes by here again; one
    /// that went nowhere (it is back in the field, or the chat takes no messages) gets no
    /// answer, and the chat is no longer finding issues.
    pub(super) fn request_went(&mut self, text: &str, cx: &mut Context<Self>) {
        let waiting = self
            .findings
            .asking
            .as_ref()
            .is_some_and(|asking| asking.sent && asking.entry.is_none() && asking.text == text);
        if !waiting {
            return;
        }
        let thread = self.session.thread();
        // A message that goes starts a turn (none ran: the request waits for the last
        // one's end), and is the thread's last message.
        let entry = thread
            .is_running()
            .then(|| {
                thread
                    .entries()
                    .iter()
                    .rev()
                    .find_map(|entry| match &entry.kind {
                        EntryKind::User { text: said, .. } => {
                            // Without what came of started chats, which went with it.
                            let said = glint_agent::children::letters::said(said);
                            Some((entry.id, said.is_some_and(|said| said == text)))
                        }
                        _ => None,
                    })
            })
            .flatten()
            .filter(|(_, request)| *request)
            .map(|(id, _)| id);
        match entry {
            Some(entry) => {
                if let Some(asking) = &mut self.findings.asking {
                    asking.entry = Some(entry);
                }
            }
            None if self.holds_message(text) => {}
            None => self.drop_request(cx),
        }
    }

    /// The chat's thread was replaced (another agent picked, a chat opened in its place):
    /// a request that went, or that went back to the field, gets no answer from it.
    pub(super) fn findings_thread_replaced(&mut self, cx: &mut Context<Self>) {
        let gone = self.findings.asking.as_ref().is_some_and(|asking| {
            asking.sent && (asking.entry.is_some() || !self.holds_message(&asking.text))
        });
        if gone {
            self.drop_request(cx);
        }
        // The new thread is looked at from its start: a request in it (a chat read back
        // after a restart, or from Past Chats) makes its cards look their findings up.
        self.findings.requested = false;
        self.findings.scanned = 0;
        self.scan_for_requests();
    }

    /// Looks for a Find Issues request in what the thread took in since it was last looked
    /// at.
    fn scan_for_requests(&mut self) {
        let entries = self.session.thread().entries();
        if entries.len() < self.findings.scanned {
            self.findings.scanned = 0;
        }
        if !self.findings.requested {
            self.findings.requested = entries[self.findings.scanned..].iter().any(|entry| {
                matches!(&entry.kind, EntryKind::User { text, .. } if findings::is_request(text))
            });
        }
        self.findings.scanned = entries.len();
    }

    /// The request gets no answer (its turn ended with no end of its own, it went back
    /// to the field, or its thread was replaced): the button comes back and nothing is
    /// replaced. The chat says why; a request that waited for this one is not sent.
    fn drop_request(&mut self, cx: &mut Context<Self>) {
        self.findings.again = false;
        self.stop_asking(cx);
    }

    /// Whether a Find Issues request waits for its turn's end: the bar's button says
    /// "Finding issues…", dimmed.
    pub fn finding_issues(&self) -> bool {
        self.findings.asking.is_some()
    }

    /// The findings of `folder`, watched: the chat's cards are drawn again as they change.
    fn watch_findings(&mut self, folder: &Path, cx: &mut Context<Self>) -> Entity<Findings> {
        let store = findings::findings_of(folder, cx);
        let watching = self
            .findings
            .watched
            .as_ref()
            .is_some_and(|(watched, _)| watched == folder);
        if !watching {
            let watch = cx.observe(&store, |_, _, cx| cx.notify());
            self.findings.watched = Some((folder.to_path_buf(), watch));
        }
        store
    }

    /// The thread changed: a request in it (a chat read back after a restart) makes its
    /// cards look their findings up, and the request waiting for its turn's end is read
    /// once that turn ended.
    pub(super) fn sync_findings(&mut self, cx: &mut Context<Self>) {
        self.scan_for_requests();
        let held = self
            .findings
            .asking
            .as_ref()
            .is_some_and(|asking| !asking.sent);
        if held && !self.session.thread().is_running() {
            // Not from inside the thread's change: the request goes once it is taken in.
            let chat = cx.entity().downgrade();
            cx.defer(move |cx| {
                chat.update(cx, |chat, cx| chat.send_request(cx)).ok();
            });
        }
        self.read_findings(cx);
    }

    /// Once the request's turn ended, reads the last findings block of its replies, keeps
    /// the findings on files the changes have (off the main thread: git, the files'
    /// lines), and gives them to the folder: they replace the chat's last review there. A
    /// turn stopped or failed before it wrote a block replaces nothing, nor does one that
    /// ended with no end of its own (the agent exited, or could not start).
    fn read_findings(&mut self, cx: &mut Context<Self>) {
        if self.findings.reading.is_some() {
            return;
        }
        let Some(asking) = self.findings.asking.as_ref() else {
            return;
        };
        // Not in the thread yet: it waits for a turn's end, or for the agent.
        let Some(request) = asking.entry.filter(|_| asking.sent) else {
            return;
        };
        let thread = self.session.thread();
        let entries = thread.entries();
        let Some(at) = entries.iter().position(|entry| entry.id == request) else {
            self.drop_request(cx);
            return;
        };
        let Some((start, end)) = request_turn(thread, at) else {
            if !thread.is_running() {
                self.drop_request(cx);
            }
            return;
        };
        if self.is_working() {
            // The request became a workflow: its issues come with the turn Claude Code takes when
            // it ends.
            return;
        }
        let workflow = entries[start..end]
            .iter()
            .any(|entry| matches!(&entry.kind, EntryKind::Tool(tool) if tool.workflow.is_some()));
        let end = if workflow {
            // Claude Code told what the workflow found in a turn of its own, maybe with the
            // person's messages between.
            entries
                .iter()
                .rposition(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
                .unwrap_or(end)
        } else {
            end
        };
        let cut_short = matches!(&entries[end].kind,
            EntryKind::TurnEnd(summary) if summary.stopped || summary.error.is_some());
        let block = entries[start..end]
            .iter()
            .rev()
            .filter_map(|entry| match &entry.kind {
                EntryKind::Text { text, .. } => findings::last_block(text),
                _ => None,
            })
            .next()
            .map(|text| findings::read_block(&text));
        // A workflow that brought no block was stopped or failed: that is no review either.
        if block.is_none() && (cut_short || workflow) {
            self.stop_asking(cx);
            return;
        }
        let (folder, base) = (asking.folder.clone(), asking.base.clone());
        let chat = self.findings_chat(cx);
        let agent = self.agent().as_str();
        let git = self.worktree.options.git.clone();
        let place_in = folder.clone();
        self.findings.reading = Some(cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    block.map(|block| {
                        let (placed, unreadable) =
                            findings::place(&place_in, base.as_deref(), &block, &git);
                        (block.id, placed, unreadable)
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                let (block, placed, unreadable) = match read {
                    Some((id, placed, unreadable)) => (Some(id), placed, unreadable),
                    None => (None, Vec::new(), 0),
                };
                let store = this.watch_findings(&folder, cx);
                store.update(cx, |store, cx| {
                    store.replace(&chat, agent, block, placed, unreadable, cx);
                });
                this.findings.reading = None;
                this.stop_asking(cx);
            })
            .ok();
        }));
    }

    /// The request's findings are in (or it ended without any): the bar's button comes
    /// back, and a request that waited goes.
    fn stop_asking(&mut self, cx: &mut Context<Self>) {
        let Some(asking) = self.findings.asking.take() else {
            return;
        };
        let chat = cx.entity();
        findings::findings_of(&asking.folder, cx)
            .update(cx, |store, cx| store.set_asking(&chat, false, cx));
        if std::mem::take(&mut self.findings.again) {
            self.find_issues(cx);
        }
        cx.notify();
    }

    /// Fix (a finding's card) and Fix All: gives the open findings among `ids`, of the
    /// chat's own folder, to the chat as one message, as the person's, and marks them sent
    /// (see [`findings::fix_all_message`]). `false`: nothing went (none of them is open,
    /// or the chat takes no messages).
    pub fn fix_findings(&mut self, ids: &[u64], cx: &mut Context<Self>) -> bool {
        let Some(folder) = self.findings_folder() else {
            return false;
        };
        let store = findings::findings_of(&folder, cx);
        let open = store.read(cx).open_among(ids);
        if open.is_empty() {
            return false;
        }
        let message =
            findings::fix_all_message(&open.iter().collect::<Vec<_>>(), glint_ui::locale(cx));
        self.send_about_folder(&message, cx);
        let sent: Vec<u64> = open.iter().map(|finding| finding.id).collect();
        store.update(cx, |store, cx| store.mark(&sent, State::Sent, cx));
        true
    }

    /// Fix All Issues (`glint.review.fixAllFindings`): every open finding of the chat's last
    /// Find Issues, in one message, in Changes' order (by file, then line). `false`: none is
    /// open.
    pub fn fix_all_findings(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(folder) = self.findings_folder() else {
            return false;
        };
        let name = self.findings_chat(cx);
        let store = findings::findings_of(&folder, cx);
        let ids: Vec<u64> = {
            let store = store.read(cx);
            let Some(review) = store.review_of_chat(&name) else {
                return false;
            };
            let own: Vec<u64> = review.findings.iter().map(|finding| finding.id).collect();
            store
                .open()
                .into_iter()
                .filter(|finding| own.contains(&finding.id))
                .map(|finding| finding.id)
                .collect()
        };
        self.fix_findings(&ids, cx)
    }

    /// The open findings of the chat's folder, any chat's, and that folder: what the
    /// palette's Fix All Issues gives, as a diff's Fix does, when this chat found none.
    /// `None`: there are none.
    pub fn folder_open_findings(&mut self, cx: &App) -> Option<(PathBuf, Vec<u64>)> {
        let folder = self.findings_folder()?;
        let store = findings::existing_findings(&folder, cx)?;
        let ids: Vec<u64> = store
            .read(cx)
            .open()
            .iter()
            .map(|finding| finding.id)
            .collect();
        (!ids.is_empty()).then_some((folder, ids))
    }

    /// Dismiss (a finding's card): the finding leaves the diffs, and the card says so.
    pub fn dismiss_finding(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(folder) = self.findings_folder() {
            findings::findings_of(&folder, cx)
                .update(cx, |store, cx| store.mark(&[id], State::Dismissed, cx));
        }
    }

    /// Show in Changes: the host opens the chat's Changes at the first open finding.
    pub fn show_findings(&mut self, cx: &mut Context<Self>) {
        if let Some(folder) = self.findings_folder() {
            cx.emit(AgentEvent::ShowFindings { folder });
        }
    }

    /// What a reply's Markdown is drawn with: a findings block becomes the Issues card,
    /// its findings as the chat's folder has them now.
    pub(super) fn findings_extensions(&mut self, cx: &mut Context<Self>) -> MarkdownExtensions {
        let card = self.card_context(cx);
        MarkdownExtensions::default()
            .parser_revision(PARSER_REVISION)
            .block_parser(parse_block)
            .block_renderer(NODE, move |node, _window, cx| match node.data::<Block>() {
                Some(block) => render_card(&issues_card(block, &card, cx), &card, cx),
                None => div().into_any_element(),
            })
    }

    /// What the chat's cards need of it as it is drawn. Its folder's findings are looked
    /// up, and watched, once its transcript has a request.
    fn card_context(&mut self, cx: &mut Context<Self>) -> CardContext {
        let folder = if self.findings.requested {
            self.findings_folder()
        } else {
            None
        };
        if let Some(folder) = &folder {
            self.watch_findings(folder, cx);
        }
        CardContext {
            chat: cx.entity().downgrade(),
            name: self.findings_chat(cx),
            folder,
            open: self.worktree_ended().is_none(),
        }
    }

    /// The Issues cards the reply `entry` is drawn with, one for each of its findings
    /// blocks, as they read now (tests).
    pub fn issues_cards(&mut self, entry: EntryId, cx: &mut Context<Self>) -> Vec<IssuesCard> {
        let text = self
            .session
            .thread()
            .entries()
            .iter()
            .find_map(|candidate| match &candidate.kind {
                EntryKind::Text { text, .. } if candidate.id == entry => Some(text.clone()),
                _ => None,
            });
        let Some(text) = text else {
            return Vec::new();
        };
        let card = self.card_context(cx);
        findings::blocks(&text)
            .iter()
            .map(|block| issues_card(&findings::read_block(block), &card, cx))
            .collect()
    }

    /// What the chat says under the turn's end `end`: "No issues found" when the turn
    /// answered a Find Issues request with no words and no block, and was neither stopped
    /// nor failed.
    pub fn no_issues_found(&self, end: EntryId, cx: &App) -> Option<String> {
        if !self.findings.requested {
            return None;
        }
        let entries = self.session.thread().entries();
        let at = entries.iter().position(|entry| entry.id == end)?;
        let EntryKind::TurnEnd(summary) = &entries[at].kind else {
            return None;
        };
        if summary.stopped || summary.error.is_some() {
            return None;
        }
        let thread = self.session.thread();
        let user = if summary.answered.is_empty() {
            // An agent that does not say which messages a turn answered: the last one
            // before its end.
            entries[..at]
                .iter()
                .rposition(|entry| matches!(entry.kind, EntryKind::User { .. }))?
        } else {
            // The request among the messages the turn answered (Claude Code may answer a
            // message the person sent meanwhile in a turn of its own).
            entries[..at].iter().rposition(|entry| {
                matches!(&entry.kind, EntryKind::User { text, .. } if findings::is_request(text))
                    && thread
                        .message_uuid(entry.id)
                        .is_some_and(|uuid| summary.answered.iter().any(|named| named == uuid))
            })?
        };
        let asked = matches!(&entries[user].kind,
            EntryKind::User { text, .. } if findings::is_request(text));
        // What the turn said: after the request, and after the turn before it ended.
        let from = entries[..at]
            .iter()
            .rposition(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
            .map_or(0, |before| before + 1)
            .max(user + 1);
        let said = entries[from..at].iter().any(
            |entry| matches!(&entry.kind, EntryKind::Text { text, .. } if !text.trim().is_empty()),
        );
        (asked && !said).then(|| tr!(glint_ui::locale(cx), "No issues found").to_string())
    }

    /// Under a turn's end: the "No issues found" card (see [`Self::no_issues_found`]).
    pub(super) fn render_no_issues(&self, end: EntryId, cx: &App) -> Option<AnyElement> {
        let said = self.no_issues_found(end, cx)?;
        let t = glint_theme::theme(cx);
        Some(
            card_frame(end.0, t)
                .debug_selector(move || format!("agent-no-issues-{}", end.0))
                .child(header(&said, t))
                .into_any_element(),
        )
    }

    /// What copying the whole reply `entry` in `window` puts on the clipboard: what Select
    /// All and Copy give there (tests). `None`: the reply is not drawn in that window.
    pub fn copied_reply(
        &mut self,
        window: AnyWindowHandle,
        entry: EntryId,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let surface = self
            .surfaces
            .iter()
            .find(|surface| surface.window == window)?;
        let view = surface.replies.get(&entry)?.view.clone();
        Some(view.update(cx, |view, cx| {
            view.select_all(cx);
            let copied = view.selected_text();
            view.clear_selection(cx);
            copied
        }))
    }
}

/// The turn that answers the request at `at` in `thread`: where its replies start and the
/// index of its end. A turn whose result names the messages it answered and leaves the
/// request out answered another one (Claude Code answers a message the person sent while a
/// turn ran in a turn of its own, which may come after the request went): its replies are
/// not the request's. `None`: the request's turn has not ended.
fn request_turn(thread: &glint_agent::Thread, at: usize) -> Option<(usize, usize)> {
    let entries = thread.entries();
    let uuid = thread.message_uuid(entries[at].id);
    let mut start = at + 1;
    for (index, entry) in entries.iter().enumerate().skip(at + 1) {
        let EntryKind::TurnEnd(summary) = &entry.kind else {
            continue;
        };
        let another = uuid.is_some_and(|uuid| {
            !summary.answered.is_empty() && !summary.answered.iter().any(|named| named == uuid)
        });
        if !another {
            return Some((start, index));
        }
        start = index + 1;
    }
    None
}

/// The Issues card of a findings block, in words: what [`render_card`] draws, and what
/// tests read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuesCard {
    /// The block's id: the card's selector is `agent-findings-{block}`.
    pub block: u64,
    /// Its first line: "Issues · 3 in 2 files", "No issues found", or "No issues could be
    /// shown" when no line of the block could be read.
    pub title: String,
    /// How many of the block's lines are not findings: "2 lines could not be read".
    pub unreadable: Option<String>,
    /// The findings by file, in the order of their paths.
    pub files: Vec<IssuesFile>,
    /// Its buttons act: the block is the chat's last review of its folder, and the chat
    /// takes messages. A card that does not only lists what its block said.
    pub live: bool,
}

impl IssuesCard {
    /// Every finding of the card, file by file.
    pub fn rows(&self) -> impl Iterator<Item = &IssueRow> {
        self.files.iter().flat_map(|file| &file.rows)
    }

    /// The ids of the open findings: what Fix All sends.
    pub fn open(&self) -> Vec<u64> {
        self.rows()
            .filter(|row| row.state == State::Open)
            .filter_map(|row| row.id)
            .collect()
    }
}

/// A file of an Issues card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuesFile {
    /// Its path in the repository.
    pub path: PathBuf,
    /// Its findings, by line.
    pub rows: Vec<IssueRow>,
}

/// A finding of an Issues card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueRow {
    /// Its id in the folder's findings (`None` on a card that only lists).
    pub id: Option<u64>,
    /// Its place in the block, from 0.
    pub index: usize,
    /// Bug, risk or nit.
    pub severity: Severity,
    /// What the agent called it.
    pub title: String,
    /// Its line now, from 1: a link that opens the file there.
    pub line: u32,
    /// Open (Fix and Dismiss on hover), or what became of it (said at the row's end).
    pub state: State,
}

/// What a card needs of its chat, taken as the chat is drawn.
struct CardContext {
    chat: WeakEntity<AgentView>,
    /// The name the chat's reviews are kept under.
    name: String,
    /// The chat's folder, when its transcript has a request.
    folder: Option<PathBuf>,
    /// The chat can take messages (its worktree did not end).
    open: bool,
}

/// The name a chat's reviews are kept under: its session's id, else (no session yet) one
/// for the run of the app.
fn findings_name(session: Option<&str>, chat: gpui_kit::EntityId) -> String {
    session
        .map(str::to_owned)
        .unwrap_or_else(|| format!("glint-chat-{chat}"))
}

/// A findings block of a reply becomes a node the card draws: what the block says, and
/// its text as the agent wrote it (copied with the reply).
fn parse_block(
    node: &mdast::Node,
    parse: &gpui_kit::base::text::MarkdownParseContext<'_>,
) -> Option<MarkdownNode> {
    let mdast::Node::Code(code) = node else {
        return None;
    };
    let lang = code.lang.as_deref()?;
    if lang != findings::LANG {
        return None;
    }
    let source = parse
        .node_source(node)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("```{}\n{}\n```", findings::LANG, code.value));
    Some(
        MarkdownNode::new(NODE, findings::read_block(&code.value))
            .text(source.clone())
            .markdown(source),
    )
}

/// The Issues card of `block` as the chat's folder has its findings now: the chat's
/// review of that block, or what the block said when it is not the chat's last review
/// there (or the folder's findings are not looked up).
fn issues_card(block: &Block, card: &CardContext, cx: &App) -> IssuesCard {
    let locale = glint_ui::locale(cx);
    let review = card
        .folder
        .as_deref()
        .and_then(|folder| findings::existing_findings(folder, cx))
        .and_then(|store| store.read(cx).review(&card.name, block.id).cloned());
    let mut files: BTreeMap<PathBuf, Vec<IssueRow>> = BTreeMap::new();
    let unreadable = match &review {
        Some(review) => {
            for finding in &review.findings {
                files
                    .entry(finding.path.clone())
                    .or_default()
                    .push(IssueRow {
                        id: Some(finding.id),
                        index: finding.index,
                        severity: finding.severity,
                        title: finding.title.clone(),
                        line: finding.row + 1,
                        state: finding.state,
                    });
            }
            review.unreadable
        }
        None => {
            for written in &block.findings {
                files
                    .entry(written.file.clone())
                    .or_default()
                    .push(IssueRow {
                        id: None,
                        index: written.index,
                        severity: written.severity,
                        title: written.title.clone(),
                        line: written.line,
                        state: State::Open,
                    });
            }
            block.unreadable
        }
    };
    let count: usize = files.values().map(Vec::len).sum();
    // A block whose every line went unread did not say the folder is clean: it said
    // nothing that could be shown.
    let title = if count == 0 && unreadable > 0 {
        tr!(locale, "No issues could be shown").to_string()
    } else if count == 0 {
        tr!(locale, "No issues found").to_string()
    } else {
        trn!(
            locale,
            files.len(),
            "Issues · {count} in {n} file",
            "Issues · {count} in {n} files",
            count = count
        )
    };
    let unreadable = (unreadable > 0).then(|| {
        trn!(
            locale,
            unreadable,
            "{n} line could not be read",
            "{n} lines could not be read"
        )
    });
    IssuesCard {
        block: block.id,
        title,
        unreadable,
        files: files
            .into_iter()
            .map(|(path, mut rows)| {
                rows.sort_by_key(|row| (row.line, row.index));
                IssuesFile { path, rows }
            })
            .collect(),
        live: review.is_some() && card.open,
    }
}

/// The card's frame: a rounded, raised box as wide as the reply.
fn card_frame(key: u64, t: &glint_theme::Theme) -> glint_ui::Card {
    glint_ui::Card::new(("agent-findings-card", key))
        .my(px(4.))
        .font_family(t.font.ui_family.clone())
        .text_size(t.font.ui_size)
        .whitespace_normal()
}

/// The card's first line: its icon and what it says.
fn header(text: &str, t: &glint_theme::Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_color(t.text.primary)
        .font_weight(FontWeight::MEDIUM)
        .child(glint_ui::icon(
            glint_ui::IconName::Bug,
            px(14.),
            t.text.secondary,
        ))
        .child(SharedString::from(text.to_string()))
        .into_any_element()
}

/// Draws an Issues card: its title, the findings by file (each with its severity, title
/// and line, Fix and Dismiss on hover, or what became of it), the lines that could not be
/// read, then Fix All and Show in Changes while the card is live.
fn render_card(issues: &IssuesCard, card: &CardContext, cx: &mut App) -> AnyElement {
    let t = glint_theme::theme(cx).clone();
    let locale = glint_ui::locale(cx);
    let key = issues.block;
    let mut frame = card_frame(key, &t)
        .debug_selector(move || format!("agent-findings-{key}"))
        .child(header(&issues.title, &t));
    for file in &issues.files {
        let label = file
            .path
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let mut section = div().flex().flex_col().gap(px(2.)).child(
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .truncate()
                .child(SharedString::from(label)),
        );
        for row in &file.rows {
            section = section.child(render_row(row, &file.path, key, card, issues.live, &t, cx));
        }
        frame = frame.child(section);
    }
    // What could not be read comes after what could, the way a list ends with what it left
    // out.
    if let Some(unreadable) = &issues.unreadable {
        frame = frame.child(
            div()
                .debug_selector(move || format!("agent-findings-unreadable-{key}"))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .child(SharedString::from(unreadable.clone())),
        );
    }
    if issues.live && issues.rows().next().is_some() {
        let open = issues.open();
        let (fix_chat, show_chat) = (card.chat.clone(), card.chat.clone());
        let none_open = open.is_empty();
        frame = frame.child(
            div()
                .flex()
                .gap(px(8.))
                .pt(px(4.))
                .child(
                    div()
                        .debug_selector(move || format!("agent-findings-fix-all-{key}"))
                        .child(
                            Button::new(("agent-findings-fix-all", key))
                                .primary()
                                .small()
                                .label(tr!(locale, "Fix All"))
                                .disabled(none_open)
                                .on_click(move |_, _, cx| {
                                    fix_chat
                                        .update(cx, |chat, cx| chat.fix_findings(&open, cx))
                                        .ok();
                                }),
                        ),
                )
                .child(
                    div()
                        .debug_selector(move || format!("agent-findings-show-{key}"))
                        .child(
                            Button::new(("agent-findings-show", key))
                                .outline()
                                .small()
                                .label(tr!(locale, "Show in Changes"))
                                .on_click(move |_, _, cx| {
                                    show_chat.update(cx, |chat, cx| chat.show_findings(cx)).ok();
                                }),
                        ),
                ),
        );
    }
    frame.into_any_element()
}

/// One finding of the card: its severity, title and line; Fix and Dismiss on hover while
/// it is open, else what became of it.
fn render_row(
    row: &IssueRow,
    path: &Path,
    key: u64,
    card: &CardContext,
    live: bool,
    t: &glint_theme::Theme,
    cx: &App,
) -> AnyElement {
    let locale = glint_ui::locale(cx);
    let selector = match row.id {
        Some(id) => format!("agent-finding-{id}"),
        None => format!("agent-finding-{key}-{}", row.index),
    };
    let group = SharedString::from(selector.clone());
    let element = row.id.unwrap_or(row.index as u64);
    let done = row.state != State::Open;
    let line_link = {
        let chat = card.chat.clone();
        let path = card
            .folder
            .as_ref()
            .map(|folder| folder.join(path))
            .unwrap_or_else(|| path.to_path_buf());
        let line = row.line;
        let selector_line = format!("{selector}-line");
        div()
            .debug_selector(move || selector_line)
            .flex_none()
            .child(
                Link::new(("agent-finding-line", element))
                    .inline(true)
                    .text_size(t.font.ui_size_sm)
                    .child(format!(":{line}"))
                    .on_click(move |_, _, cx| {
                        let path = path.clone();
                        chat.update(cx, |_, cx| {
                            cx.emit(AgentEvent::OpenFile {
                                path,
                                line: Some(line),
                            })
                        })
                        .ok();
                    }),
            )
    };
    // Fix and Dismiss show under the pointer, drawn over the end of the title: hidden, they
    // take no room from it, and the line link stays where it is.
    let actions = match (row.id, row.state) {
        (Some(id), State::Open) if live => {
            let (fix, dismiss) = (card.chat.clone(), card.chat.clone());
            let selector_fix = format!("{selector}-fix");
            let selector_dismiss = format!("{selector}-dismiss");
            Some(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(6.))
                    .bg(t.surface.elevated_hover)
                    .invisible()
                    .group_hover(group.clone(), |style| style.visible())
                    .child(
                        div().debug_selector(move || selector_fix).child(
                            Button::new(("agent-finding-fix", id))
                                .ghost()
                                .xsmall()
                                .label(tr!(locale, "Fix"))
                                .on_click(move |_, _, cx| {
                                    fix.update(cx, |chat, cx| chat.fix_findings(&[id], cx)).ok();
                                }),
                        ),
                    )
                    .child(
                        div().debug_selector(move || selector_dismiss).child(
                            Button::new(("agent-finding-dismiss", id))
                                .ghost()
                                .xsmall()
                                .label(tr!(locale, "Dismiss"))
                                .on_click(move |_, _, cx| {
                                    dismiss
                                        .update(cx, |chat, cx| chat.dismiss_finding(id, cx))
                                        .ok();
                                }),
                        ),
                    ),
            )
        }
        _ => None,
    };
    let state = match row.state {
        State::Sent => Some(state_word(tr!(locale, "Sent", in "finding"), &selector, t)),
        State::Dismissed => Some(state_word(tr!(locale, "Dismissed"), &selector, t)),
        State::Open => None,
    };
    // The severity column is as wide as the widest of the three words in the language
    // drawn, so the titles start in line: the three are laid out unseen, with no height.
    let widest = div()
        .h(px(0.))
        .min_h(px(0.))
        .overflow_hidden()
        .invisible()
        .flex()
        .flex_col()
        .children(
            [Severity::Bug, Severity::Risk, Severity::Nit]
                .map(|severity| div().whitespace_nowrap().child(severity.label(locale))),
        );
    let severity = div()
        .debug_selector({
            let selector = format!("{selector}-severity");
            move || selector
        })
        .flex_none()
        .flex()
        .flex_col()
        .text_size(t.font.ui_size_xs)
        .font_weight(FontWeight::MEDIUM)
        .child(widest)
        .child(
            div()
                .whitespace_nowrap()
                .text_color(row.severity.color(t))
                .child(row.severity.label(locale)),
        );
    let title = div()
        .flex_1()
        .min_w_0()
        .relative()
        .child(
            div()
                .debug_selector({
                    let selector = format!("{selector}-title");
                    move || selector
                })
                .truncate()
                .text_color(if done { t.text.faint } else { t.text.primary })
                .when(row.state == State::Dismissed, |title| title.line_through())
                .child(findings::with_code(&row.title, cx)),
        )
        .children(actions);
    let debug = selector;
    div()
        .id(SharedString::from(format!(
            "agent-finding-row-{key}-{}",
            row.index
        )))
        .debug_selector(move || debug)
        .group(group)
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(24.))
        .px(px(4.))
        .rounded(t.radius.sm)
        .hover(|style| style.bg(t.surface.elevated_hover))
        .child(severity)
        .child(title)
        .child(line_link)
        .children(state)
        .into_any_element()
}

/// What became of a finding, in faint words at the row's end.
fn state_word(word: &str, selector: &str, t: &glint_theme::Theme) -> AnyElement {
    let selector = format!("{selector}-state");
    div()
        .flex_none()
        .debug_selector(move || selector)
        .text_size(t.font.ui_size_sm)
        .text_color(t.text.faint)
        .child(SharedString::from(word.to_string()))
        .into_any_element()
}

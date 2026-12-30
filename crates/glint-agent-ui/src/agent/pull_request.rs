//! A pull request from a chat's worktree. Beside Merge, Pull Request opens a card above the field.
//! The chat's agent writes the title and description in a turn shown in the thread, and Create
//! commits the chat's work, pushes its branch with git's own credentials and opens the pull request
//! on GitHub. Then the bar follows it: its number, Push to #N while there is something to push, and
//! Remove Worktree… once it is merged.
//!
//! Glint stores nothing of it. The branch's pull request is the newest one GitHub has for the
//! branch, read when the chat comes into sight, when a turn ends, after Create or Push, and
//! once a minute while the chat is in sight in an active window. A hidden chat asks nothing.
//!
//! The GitHub sign-in is the app's: the host hands it over ([`GitHubLink`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, bail};
use glint_agent::{EntryId, EntryKind, Level};
use glint_github::{
    Client, CreateError, Error as ApiError, NewPullRequest, Permissions, PullRequest, PullState,
    ReadOnly, Remedy, Repo, Scopes, TOKEN_SETTINGS_URL, read_only, repo_from_url,
};
use glint_kit::button::Button;
use glint_kit::checkbox::Checkbox;
use glint_kit::input::Input;
use glint_kit::shimmer::ShimmerText;
use glint_kit::textarea::Textarea;
use glint_project::git::merge::{self, Obstacle};
use glint_project::git::publish::{self, Publish};
use glint_project::git::{GitOptions, Repository};
use glint_tools::errors::in_git_words;
use glint_ui::Says as _;
use glint_ui::{IconName, icon};
use gpui_kit::base::input::{InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};

use super::worktree::{Card, Note, WorktreeCardText, changes_text};
use super::{AgentEvent, AgentView};

/// How often the branch's pull request is read again while its chat is in sight in an active
/// window.
pub const PULL_EVERY: Duration = Duration::from_secs(60);

/// GitHub as the chat reaches it: the app's signed-in client, handed over by the host.
#[derive(Clone, Default)]
pub struct GitHubLink {
    /// The signed-in account's client; `None` when nobody is signed in.
    pub client: Option<Arc<Client>>,
    /// The sign-in is the GitHub CLI's (a missing scope is fixed with `gh auth refresh`).
    pub cli: bool,
}

/// What the place of Pull Request shows: on the changes bar, and in the header of the
/// worktree's Changes tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullPlace {
    /// Pull Request: opens the card. Dimmed with why, when it cannot act.
    Open {
        /// Why it cannot act now.
        dimmed: Option<String>,
    },
    /// "#42": the pull request is open and has everything; it opens on GitHub.
    View {
        /// Its number.
        number: u64,
    },
    /// "Push to #42": there is work the pull request does not have yet.
    Push {
        /// Its number.
        number: u64,
        /// Why it cannot act now.
        dimmed: Option<String>,
    },
    /// "Pull request #42 was merged.", with Remove Worktree….
    Merged {
        /// Its number.
        number: u64,
    },
}

impl PullPlace {
    /// What it says.
    pub fn label(&self) -> String {
        match self {
            PullPlace::Open { .. } => "Pull Request".to_owned(),
            PullPlace::View { number } => format!("#{number}"),
            PullPlace::Push { number, .. } => format!("Push to #{number}"),
            PullPlace::Merged { number } => format!("Pull request #{number} was merged."),
        }
    }

    /// Why it cannot act now, if it cannot.
    pub fn dimmed(&self) -> Option<&str> {
        match self {
            PullPlace::Open { dimmed } | PullPlace::Push { dimmed, .. } => dimmed.as_deref(),
            _ => None,
        }
    }
}

/// The step Create or Push is at: its button says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Committing,
    Pushing,
    Opening,
}

impl Step {
    fn label(self) -> &'static str {
        match self {
            Step::Committing => "Committing…",
            Step::Pushing => "Pushing…",
            Step::Opening => "Opening…",
        }
    }
}

/// What fills the card's fields at its next draw: a field is set through the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Fill {
    title: Option<String>,
    body: Option<String>,
}

/// The pull-request card, or its push form.
pub(super) struct PullCard {
    /// The push form of this pull request; `None`: a new one.
    push: Option<PullRequest>,
    /// The commit message, when something is uncommitted.
    message: Entity<InputState>,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    draft: bool,
    /// The request to the agent, while its turn runs.
    request: Option<EntryId>,
    /// The request was sent (or the card is a push form, which sends none).
    asked: bool,
    /// The agent's turn ended without a title and description.
    not_written: bool,
    /// What the next draw puts in the fields.
    fill: Option<Fill>,
    step: Option<Step>,
    /// Why the last Create or Push did not go, in git's or GitHub's words.
    error: Option<String>,
}

/// The pull-request card's fields, as tests read them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequestFields {
    /// The Title field.
    pub title: String,
    /// The Description field.
    pub description: String,
    /// The commit message, when the card shows one.
    pub message: Option<String>,
    /// Draft is ticked.
    pub draft: bool,
    /// The agent is writing the title and description.
    pub writing: bool,
    /// The faint line under the fields.
    pub note: Option<String>,
}

/// What a chat knows of its branch's pull request.
#[derive(Default)]
pub(super) struct PullChat {
    pub(super) github: GitHubLink,
    /// `glint.agent.pullRequestDraft`: what a new card's Draft starts with.
    draft: bool,
    /// What git says of the remote, read with the bar.
    pub(super) publish: Option<Publish>,
    /// The commits' subjects and the repository's template, once read for an open card.
    template: Option<PathBuf>,
    /// The branch's pull request as GitHub last told it.
    pub(super) found: Option<PullRequest>,
    /// The repository the last read was of: another one is read at once.
    read_of: Option<Repo>,
    /// The chat is in sight, in an active window: in one of `sight`.
    pub(super) in_sight: bool,
    /// The windows the chat is in sight in, each as its host said last (a chat can be drawn in a
    /// project window and in the Agents window).
    sight: Vec<gpui_kit::AnyWindowHandle>,
    /// The sign-in's role in the repository and its token's scopes, once asked.
    access: Option<(Option<Permissions>, Scopes)>,
    /// GitHub refused to open a pull request for a missing permission.
    write_refused: bool,
    /// GitHub's rate limit is used up until then: the reads wait, as the Actions tool's do.
    limited_until: Option<glint_github::Timestamp>,
    /// A Create or a Push runs, whatever its card shows.
    running: bool,
    /// The pull request's checks, and what the chat does about them.
    pub(super) checks: super::checks::ChecksChat,
    _read: Option<gpui_kit::Task<()>>,
    /// The next read, once a minute, while the chat is in sight or watches its checks.
    pub(super) _timer: Option<gpui_kit::Task<()>>,
    _access: Option<gpui_kit::Task<()>>,
    _prepare: Option<gpui_kit::Task<()>>,
    _job: Option<gpui_kit::Task<()>>,
}

impl PullChat {
    /// Whether a Create or a Push runs (or Auto-fix's push): nothing else commits, merges
    /// or removes the worktree meanwhile.
    pub(super) fn running(&self) -> bool {
        self.running
    }

    /// A push to GitHub starts or ends (Auto-fix's).
    pub(super) fn set_running(&mut self, running: bool) {
        self.running = running;
    }

    /// The push that runs: the one slot Create and Push use too.
    pub(super) fn set_job(&mut self, job: gpui_kit::Task<()>) {
        self._job = Some(job);
    }

    /// The sign-in's role in the repository and its token's scopes, once asked.
    pub(super) fn access(&self) -> Option<&(Option<Permissions>, Scopes)> {
        self.access.as_ref()
    }

    /// A read met `error`: GitHub's rate limit makes the reads wait until it lifts.
    pub(super) fn note_limit(&mut self, error: &ApiError) {
        if let ApiError::Limited { until } = error {
            self.limited_until = Some(*until);
        }
    }

    /// Whether GitHub's rate limit is used up now.
    fn limited(&self) -> bool {
        self.limited_until
            .is_some_and(|until| glint_github::Timestamp::now() < until)
    }
}

/// What stands in the way of a pull request, and what the card offers about it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Blocker {
    text: String,
    fix: Option<Fix>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fix {
    SignIn,
    TokenSettings,
    OpenGit,
}

impl Fix {
    fn label(self) -> &'static str {
        match self {
            Fix::SignIn => "Sign In",
            Fix::TokenSettings => "Token Settings",
            Fix::OpenGit => "Open Git",
        }
    }
}

/// The title and description in the agent's reply: its first non-empty line without a
/// leading `#`, `**` or "Title:", and the rest, trimmed. `None` for an empty reply.
pub fn split_reply(reply: &str) -> Option<(String, String)> {
    let mut lines = reply.lines();
    let first = lines.by_ref().find(|line| !line.trim().is_empty())?;
    let mut title = first.trim();
    loop {
        let before = title;
        title = title.trim_start_matches('#').trim_start();
        title = title.trim_start_matches("**").trim_start();
        if title
            .get(..6)
            .is_some_and(|head| head.eq_ignore_ascii_case("title:"))
        {
            title = title[6..].trim_start();
        }
        if title == before {
            break;
        }
    }
    let title = title.trim_end_matches("**").trim().to_owned();
    if title.is_empty() {
        return None;
    }
    let rest = lines.collect::<Vec<_>>().join("\n").trim().to_owned();
    Some((title, rest))
}

/// The agent's last reply after the person's message `request`, if its turn ended with one:
/// `None` when it was stopped, failed, or wrote nothing.
fn reply_after(entries: &[glint_agent::Entry], request: EntryId) -> Option<String> {
    let at = entries.iter().position(|entry| entry.id == request)?;
    let mut reply = None;
    for entry in &entries[at + 1..] {
        match &entry.kind {
            EntryKind::Text { text, .. } => reply = Some(text.clone()),
            EntryKind::TurnEnd(end) if end.stopped || end.error.is_some() => return None,
            EntryKind::TurnEnd(_) => break,
            EntryKind::Notice {
                level: Level::Error,
                ..
            } => return None,
            _ => {}
        }
    }
    reply.filter(|text| !text.trim().is_empty())
}

/// The description Glint fills in: the commits' subjects as a list.
fn subjects_list(subjects: &[String]) -> String {
    subjects
        .iter()
        .map(|subject| format!("- {subject}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The worktree's repository, in the background.
pub(super) fn open_repo(path: &Path, git: GitOptions) -> anyhow::Result<Repository> {
    Repository::discover_with(path, git)
        .map_err(in_git_words)?
        .context("The worktree is not there any more.")
}

/// `git push -u <remote> <branch>` from the worktree, with git's own credentials, as the Git
/// tool's Publish pushes. A refusal is git's words.
pub(super) fn push(repo: &Repository, remote: &str, branch: &str) -> anyhow::Result<()> {
    if remote.starts_with('-') || branch.starts_with('-') {
        bail!("{remote} {branch} cannot be pushed");
    }
    repo.run(["push", "-q", "-u", remote, branch])
        .map(drop)
        .map_err(in_git_words)
}

impl PullCard {
    /// The commit message field, shown when something is uncommitted.
    pub(super) fn message(&self) -> &Entity<InputState> {
        &self.message
    }
}

impl AgentView {
    // ----- what the host hands over -----

    /// The app's GitHub sign-in: the card's checks and the pull request's state follow it.
    pub fn set_github(&mut self, link: GitHubLink, cx: &mut Context<Self>) {
        let was_in = self.worktree.pull.github.client.is_some();
        self.worktree.pull.github = link;
        self.worktree.pull.access = None;
        self.worktree.pull.write_refused = false;
        self.worktree.pull.checks.sign_in_changed();
        if self.worktree.pull.github.client.is_none() {
            // Nothing is known of a pull request without a sign-in.
            self.worktree.pull.found = None;
            self.worktree.pull.read_of = None;
            self.worktree.pull.checks.forget();
        } else if !was_in || self.worktree.pull.found.is_none() {
            self.read_pull_request(cx);
        }
        if matches!(
            self.worktree.card,
            Some(Card::PullRequest(_) | Card::MergePullRequest(_))
        ) {
            self.check_access(cx);
        }
        cx.notify();
    }

    /// `glint.agent.pullRequestDraft`: whether a new card's Draft starts ticked.
    pub fn set_pull_request_draft(&mut self, draft: bool) {
        self.worktree.pull.draft = draft;
    }

    /// Whether the chat is in sight in `window`, an active window (its host tells, as it
    /// lays the window out): its pull request is read when it comes into sight in any, and
    /// once a minute while it stays so.
    pub fn set_in_sight_in(
        &mut self,
        window: gpui_kit::AnyWindowHandle,
        in_sight: bool,
        cx: &mut Context<Self>,
    ) {
        let sight = &mut self.worktree.pull.sight;
        if sight.contains(&window) == in_sight {
            return;
        }
        if in_sight {
            sight.push(window);
        } else {
            sight.retain(|shown| *shown != window);
        }
        let any = !sight.is_empty();
        self.set_in_sight(any, cx);
    }

    /// Whether `window`'s host said last that the chat is in sight there.
    pub fn in_sight_in(&self, window: gpui_kit::AnyWindowHandle) -> bool {
        self.worktree.pull.sight.contains(&window)
    }

    fn set_in_sight(&mut self, in_sight: bool, cx: &mut Context<Self>) {
        if self.worktree.pull.in_sight == in_sight {
            return;
        }
        self.worktree.pull.in_sight = in_sight;
        if in_sight {
            self.read_pull_request(cx);
            // The minute starts now.
            self.worktree.pull._timer = None;
        }
        self.keep_reading(cx);
    }

    /// Whether the chat is in sight in an active window, as the hosts said last.
    pub fn in_sight(&self) -> bool {
        self.worktree.pull.in_sight
    }

    // ----- what the chat shows -----

    /// The branch's pull request, as GitHub told it last.
    pub fn pull_request(&self) -> Option<&PullRequest> {
        self.worktree.pull.found.as_ref()
    }

    /// The repository on GitHub the branch would be proposed to, once git has been read.
    pub(super) fn pull_repo(&self) -> Option<Repo> {
        self.worktree
            .pull
            .publish
            .as_ref()?
            .url
            .as_deref()
            .and_then(repo_from_url)
    }

    /// Whether the branch has work its open pull request does not: uncommitted changes, or
    /// commits not on the remote.
    pub(super) fn has_to_push(&self) -> bool {
        let uncommitted = self
            .worktree
            .preview
            .as_ref()
            .is_some_and(|preview| preview.uncommitted);
        let unpushed = self
            .worktree
            .pull
            .publish
            .as_ref()
            .is_some_and(|publish| publish.unpushed > 0);
        uncommitted || unpushed
    }

    /// Why Pull Request (or Push) cannot act now, if it cannot: a turn running, a worktree
    /// being removed or merged, a project that is not on GitHub.
    fn pull_blocked(&self) -> Option<String> {
        if self.is_working() || self.messages_wait() {
            return Some(format!(
                "Open a pull request when {} is done.",
                self.session.agent().product()
            ));
        }
        if self.worktree.pull.running {
            return Some("A push to GitHub is running.".to_owned());
        }
        if let Some(reason) = self.worktree_busy() {
            return Some(reason);
        }
        if self.worktree.pull.publish.is_some() && self.pull_repo().is_none() {
            return Some("This project has no GitHub remote.".to_owned());
        }
        None
    }

    /// What the place of Pull Request shows, for a worktree chat.
    pub fn pull_place(&self) -> Option<PullPlace> {
        self.worktree.worktree.as_ref()?;
        if self.worktree.ended.is_some() {
            return None;
        }
        Some(match &self.worktree.pull.found {
            Some(pull) if pull.state == PullState::Merged => PullPlace::Merged {
                number: pull.number,
            },
            Some(pull) if pull.state.is_open() => {
                if self.has_to_push() {
                    PullPlace::Push {
                        number: pull.number,
                        dimmed: self.pull_blocked(),
                    }
                } else {
                    PullPlace::View {
                        number: pull.number,
                    }
                }
            }
            _ => PullPlace::Open {
                dimmed: self.pull_blocked(),
            },
        })
    }

    /// The bar's (or the Changes header's) Pull Request place was clicked.
    pub fn click_pull_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.pull_place() {
            Some(PullPlace::Open { dimmed: None }) => self.open_pull_request(window, cx),
            Some(PullPlace::Push { dimmed: None, .. }) => self.open_push_form(window, cx),
            Some(PullPlace::View { .. } | PullPlace::Merged { .. }) => self.view_pull_request(cx),
            _ => {}
        }
    }

    /// Opens the branch's pull request on GitHub (`glint.agent.viewPullRequest`).
    pub fn view_pull_request(&mut self, cx: &mut Context<Self>) {
        if let Some(pull) = &self.worktree.pull.found {
            cx.open_url(&pull.html_url);
        }
    }

    // ----- reading the pull request -----

    /// Reads the branch's pull request, when the chat is in sight (or watches its checks), signed
    /// in and on GitHub; with it, the checks of its head commit, and its own read while a merge
    /// waits or the merge card is open.
    pub(super) fn read_pull_request(&mut self, cx: &mut Context<Self>) {
        if !(self.worktree.pull.in_sight || self.checks_watching()) || self.worktree.ended.is_some()
        {
            return;
        }
        // The minute's reads go on while the chat is in sight or watches its checks, also after a
        // read that failed.
        self.keep_reading(cx);
        // Nothing is asked before GitHub's limit lifts; the last state stays.
        if self.worktree.pull.limited() {
            return;
        }
        let Some(worktree) = self.worktree.worktree.as_ref() else {
            return;
        };
        let Some(client) = self.worktree.pull.github.client.clone() else {
            return;
        };
        let Some(repo) = self.pull_repo() else {
            return;
        };
        self.worktree.pull.read_of = Some(repo.clone());
        let branch = worktree.branch.clone();
        let details = self.wants_details();
        let read = cx.background_spawn(async move {
            let found = client.branch_pull_request(&repo, &branch);
            let checks = match &found {
                Ok(pull) => super::checks::read_checks(&client, &repo, pull.as_ref(), details),
                Err(_) => (None, None),
            };
            (found, checks)
        });
        self.worktree.pull._read = Some(cx.spawn(async move |this, cx| {
            let (read, checks) = read.await;
            this.update(cx, |this, cx| {
                match read {
                    Ok(found) => {
                        this.worktree.pull.found = found;
                        this.worktree.pull.limited_until = None;
                        this.checks_read(checks, cx);
                    }
                    // GitHub refused the sign-in: the app signs out, as the GitHub tool
                    // does.
                    Err(ApiError::SignedOut) => cx.emit(AgentEvent::GitHubSignedOut),
                    // Anything else (the network, the limit) keeps what was last known; the
                    // reads wait for the limit to lift.
                    Err(err) => {
                        this.worktree.pull.note_limit(&err);
                        log::debug!("pull request: {err}");
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// git was read with the bar: the remote and what it has. A repository not read yet is
    /// read at once.
    pub(super) fn pull_publish_read(&mut self, publish: Option<Publish>, cx: &mut Context<Self>) {
        self.worktree.pull.publish = publish;
        let repo = self.pull_repo();
        if repo.is_some() && repo != self.worktree.pull.read_of {
            self.read_pull_request(cx);
        }
        // A card that opened before git named the repository asks what the sign-in may
        // do now.
        if repo.is_some()
            && self.worktree.pull.access.is_none()
            && self.worktree.pull._access.is_none()
            && matches!(
                self.worktree.card,
                Some(Card::PullRequest(_) | Card::MergePullRequest(_))
            )
        {
            self.check_access(cx);
        }
        // Auto-fix acts on what git says now.
        self.checks_state_read(cx);
    }

    /// A turn ended: the agent's title and description go into the card, a card that
    /// waited for the turn asks now, and the pull request is read again.
    pub(super) fn pull_turn_ended(&mut self, cx: &mut Context<Self>) {
        let mut ask = false;
        if let Some(Card::PullRequest(card)) = &mut self.worktree.card {
            if let Some(request) = card.request.take() {
                let reply = reply_after(self.session.thread().entries(), request);
                match reply.as_deref().and_then(split_reply) {
                    Some((title, body)) => {
                        let fill = card.fill.get_or_insert_with(Fill::default);
                        fill.title = Some(title);
                        fill.body = Some(body);
                        card.not_written = false;
                    }
                    None => card.not_written = true,
                }
            } else if !card.asked {
                ask = true;
            }
        }
        if ask {
            // Not from inside the turn's end (the chat's sync): the new turn must be seen
            // starting, or its end would be missed.
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                this.update(cx, |this, cx| this.ask_agent(cx)).ok();
            });
        }
        // Fix CI's request that waited, and Auto-fix's push.
        self.checks_turn_ended(cx);
        self.read_pull_request(cx);
        cx.notify();
    }

    // ----- the card -----

    /// Opens the card (`glint.agent.openPullRequest`, the bar, the Changes tab's
    /// header), or the push form while the branch's pull request is open.
    pub fn open_pull_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.worktree.worktree.is_none() || self.worktree.ended.is_some() {
            return;
        }
        if self
            .worktree
            .pull
            .found
            .as_ref()
            .is_some_and(|pull| pull.state.is_open())
        {
            self.open_push_form(window, cx);
            return;
        }
        if let Some(Card::PullRequest(card)) = &self.worktree.card
            && card.push.is_none()
        {
            cx.notify();
            return;
        }
        let title = self.title().unwrap_or_default();
        let card = self.new_pull_card(None, &title, window, cx);
        self.worktree.card = Some(Card::PullRequest(Box::new(card)));
        self.read_worktree_state(cx);
        self.check_access(cx);
        self.prepare_card(cx);
        cx.notify();
    }

    /// The push form of the branch's open pull request (`glint.agent.pushToPullRequest`).
    pub fn open_push_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.worktree.worktree.is_none() || self.worktree.ended.is_some() {
            return;
        }
        let Some(pull) = self
            .worktree
            .pull
            .found
            .clone()
            .filter(|pull| pull.state.is_open())
        else {
            return;
        };
        if let Some(Card::PullRequest(card)) = &self.worktree.card
            && card.push.as_ref().map(|shown| shown.number) == Some(pull.number)
        {
            return;
        }
        let title = self.title().unwrap_or_default();
        let mut card = self.new_pull_card(Some(pull), &title, window, cx);
        card.asked = true;
        self.worktree.card = Some(Card::PullRequest(Box::new(card)));
        self.read_worktree_state(cx);
        cx.notify();
    }

    fn new_pull_card(
        &mut self,
        push: Option<PullRequest>,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PullCard {
        let message = cx.new(|cx| {
            let mut state = InputState::new(window, cx)
                .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Commit message"));
            state.set_value(title.to_owned(), window, cx);
            state
        });
        let title_field = cx.new(|cx| {
            let mut state = InputState::new(window, cx)
                .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Title"));
            state.set_value(title.to_owned(), window, cx);
            state
        });
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(glint_l10n::tr!(
                    glint_ui::locale(cx),
                    "Description (Markdown)"
                ))
                .auto_grow(3, 10)
        });
        PullCard {
            push,
            message,
            title: title_field,
            body,
            draft: self.worktree.pull.draft,
            request: None,
            asked: false,
            not_written: false,
            fill: None,
            step: None,
            error: None,
        }
    }

    /// Reads, in the background, the commits' subjects (the description's prefill) and the
    /// repository's template, then asks the agent.
    fn prepare_card(&mut self, cx: &mut Context<Self>) {
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        let git = self.worktree.options.git.clone();
        let read = cx.background_spawn(async move {
            let subjects = open_repo(&worktree.path, git)
                .ok()
                .and_then(|repo| publish::subjects(&repo, &worktree.base.commit).ok())
                .unwrap_or_default();
            (subjects, glint_github::template(&worktree.path))
        });
        self.worktree.pull._prepare = Some(cx.spawn(async move |this, cx| {
            let (subjects, template) = read.await;
            this.update(cx, |this, cx| {
                this.worktree.pull.template = template;
                if let Some(Card::PullRequest(card)) = &mut this.worktree.card
                    && card.push.is_none()
                {
                    // The request goes after this: nothing the agent wrote is replaced.
                    let fill = card.fill.get_or_insert_with(Fill::default);
                    if fill.body.is_none() {
                        fill.body = Some(subjects_list(&subjects));
                    }
                    if !card.asked {
                        this.ask_agent(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// The request to the agent, in the interface's language.
    pub fn pull_request_message(&self, cx: &App) -> Option<String> {
        let worktree = self.worktree.worktree.as_ref()?;
        let locale = glint_ui::locale(cx);
        let mut text = glint_l10n::tr!(
            locale,
            "Write a title and a description for a pull request of this branch ({branch}) into {base}. Reply with the title on the first line, then an empty line, then the description in Markdown: what changed and why, and how it was checked. Do not change files or run commands.",
            branch = worktree.branch,
            base = worktree.base_label(),
        );
        if let Some(template) = &self.worktree.pull.template {
            text.push(' ');
            text.push_str(&glint_l10n::tr!(
                locale,
                "Follow the template in {path}.",
                path = merge::path_text(template),
            ));
        }
        Some(text)
    }

    /// Sends the request as the person's message, unless a turn runs: then it goes when
    /// that turn ends.
    fn ask_agent(&mut self, cx: &mut Context<Self>) {
        if self.session.thread().is_running() || self.messages_wait() {
            return;
        }
        let Some(text) = self.pull_request_message(cx) else {
            return;
        };
        let Some(Card::PullRequest(card)) = &mut self.worktree.card else {
            return;
        };
        if card.asked || card.push.is_some() {
            return;
        }
        card.asked = true;
        card.not_written = false;
        let before = self.session.thread().entries().len();
        // The request goes alone: what the person attached in the field stays there.
        let attachments = std::mem::take(&mut self.attachments);
        self.send(&text, cx);
        self.attachments = attachments;
        let request = self
            .session
            .thread()
            .entries()
            .iter()
            .skip(before.saturating_sub(1))
            .rev()
            .find(|entry| matches!(entry.kind, EntryKind::User { .. }))
            .map(|entry| entry.id);
        // A message that waits for a snapshot of the worktree goes after it: its turn's end still
        // fills the card.
        let went = self.message_went(&text);
        if let Some(Card::PullRequest(card)) = &mut self.worktree.card {
            card.request = request.filter(|_| went);
        }
    }

    /// Asks GitHub what the sign-in may do in the repository: the person's role and the token's
    /// scopes; and how the repository merges.
    pub(super) fn check_access(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.worktree.pull.github.client.clone() else {
            return;
        };
        let Some(repo) = self.pull_repo() else {
            return;
        };
        let ask = cx.background_spawn(async move {
            (
                client.repository(&repo),
                client.user_and_scopes().map(|(_, scopes)| scopes),
            )
        });
        self.worktree.pull._access = Some(cx.spawn(async move |this, cx| {
            let (repository, scopes) = ask.await;
            this.update(cx, |this, cx| {
                if matches!(repository, Err(ApiError::SignedOut))
                    || matches!(scopes, Err(ApiError::SignedOut))
                {
                    cx.emit(AgentEvent::GitHubSignedOut);
                }
                let role = match repository {
                    Ok(repository) => {
                        this.worktree
                            .pull
                            .checks
                            .set_methods(repository.merge_methods());
                        repository.permissions
                    }
                    Err(_) => None,
                };
                this.worktree.pull.access = Some((role, scopes.ok().flatten()));
                cx.notify();
            })
            .ok();
        }));
    }

    /// The Draft checkbox.
    pub fn set_pull_request_draft_ticked(&mut self, draft: bool, cx: &mut Context<Self>) {
        if let Some(Card::PullRequest(card)) = &mut self.worktree.card {
            card.draft = draft;
            cx.notify();
        }
    }

    /// Puts `title` and `description` in the card's fields (tests, as the person types).
    pub fn edit_pull_request(
        &mut self,
        title: &str,
        description: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_pull_fill(window, cx);
        if let Some(Card::PullRequest(card)) = &mut self.worktree.card {
            card.title.update(cx, |state, cx| {
                state.set_value(title.to_owned(), window, cx)
            });
            card.body.update(cx, |state, cx| {
                state.set_value(description.to_owned(), window, cx)
            });
            cx.notify();
        }
    }

    /// Puts what came in (the agent's reply, the commits) into the card's fields: setting a
    /// field needs the window, so this runs as the chat is drawn.
    pub(super) fn apply_pull_fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Card::PullRequest(card)) = &mut self.worktree.card else {
            return;
        };
        let Some(fill) = card.fill.take() else {
            return;
        };
        if let Some(title) = fill.title {
            card.title
                .update(cx, |state, cx| state.set_value(title, window, cx));
        }
        if let Some(body) = fill.body {
            card.body
                .update(cx, |state, cx| state.set_value(body, window, cx));
        }
    }

    /// What stands in the way of the card's Create (or Push), the first that holds; `None`
    /// also while git has not been read yet.
    fn pull_blocker(&self, card: &PullCard) -> Option<Blocker> {
        let worktree = self.worktree.worktree.as_ref()?;
        let blocker = |text: String, fix: Option<Fix>| Some(Blocker { text, fix });
        let pull = &self.worktree.pull;
        let preview = self.worktree.preview.as_ref();
        // The worktree in the middle of an operation, or with conflicts: Merge's words.
        let in_the_middle = preview.and_then(|preview| {
            preview
                .obstacles
                .iter()
                .find_map(|obstacle| match obstacle {
                    Obstacle::WorktreeInProgress(_) | Obstacle::WorktreeConflicts { .. } => {
                        Some(obstacle.message())
                    }
                    _ => None,
                })
        });
        if let Some(pushed_to) = &card.push {
            if let Some(text) = in_the_middle {
                return blocker(text, None);
            }
            if pull.publish.is_some() && preview.is_some() && !self.has_to_push() {
                return blocker(
                    format!(
                        "Nothing to push: #{} has everything on {}.",
                        pushed_to.number, worktree.branch
                    ),
                    None,
                );
            }
            return None;
        }
        if pull.github.client.is_none() {
            return blocker(
                "Sign in to GitHub to open a pull request.".to_owned(),
                Some(Fix::SignIn),
            );
        }
        let publish = pull.publish.as_ref()?;
        let repo = publish.url.as_deref().and_then(repo_from_url);
        if let Some(repo) = &repo {
            let (role, scopes) = match &pull.access {
                Some((role, scopes)) => (role.as_ref(), scopes.as_deref()),
                None => (None, None),
            };
            if let Some(reason) = read_only(role, scopes, pull.write_refused) {
                let fix = match reason.remedy() {
                    Remedy::None => None,
                    Remedy::SignIn => Some(Fix::SignIn),
                    Remedy::TokenSettings => Some(Fix::TokenSettings),
                };
                return blocker(reason.pull_request_sentence(repo, pull.github.cli), fix);
            }
        }
        if repo.is_none() {
            return blocker("This project has no GitHub remote.".to_owned(), None);
        }
        let Some(base) = &worktree.base.branch else {
            return blocker(
                "This chat started from a commit, not a branch: there is nothing to open a pull request into."
                    .to_owned(),
                None,
            );
        };
        if !publish.base_on_remote {
            return blocker(
                format!("{base} is not on GitHub yet. Push it first."),
                Some(Fix::OpenGit),
            );
        }
        if let Some(text) = in_the_middle {
            return blocker(text, None);
        }
        let preview = preview?;
        if preview.files.is_empty() && preview.commits == 0 {
            return blocker(
                format!(
                    "Nothing to propose: {} has no changes against {base}.",
                    worktree.branch
                ),
                None,
            );
        }
        None
    }

    /// Why Create (or Push) is dimmed: the agent writing, a step running, git not read yet.
    fn pull_card_dimmed(&self, card: &PullCard) -> Option<String> {
        if card.request.is_some() || self.is_working() {
            let action = if card.push.is_some() {
                "Push"
            } else {
                "Create"
            };
            return Some(format!(
                "{action} when {} is done.",
                self.session.agent().product()
            ));
        }
        if let Some(step) = card.step {
            return Some(step.label().to_owned());
        }
        if self.worktree.pull.running {
            return Some("A push to GitHub is running.".to_owned());
        }
        if self.worktree.pull.publish.is_none() || self.worktree.preview.is_none() {
            return Some("Reading the branch…".to_owned());
        }
        None
    }

    /// The card's fields, as tests read them.
    pub fn pull_request_fields(&self, cx: &App) -> Option<PullRequestFields> {
        let Some(Card::PullRequest(card)) = &self.worktree.card else {
            return None;
        };
        let fill = card.fill.clone().unwrap_or_default();
        let uncommitted = self
            .worktree
            .preview
            .as_ref()
            .is_some_and(|preview| preview.uncommitted);
        Some(PullRequestFields {
            title: fill
                .title
                .unwrap_or_else(|| card.title.read(cx).value().to_string()),
            description: fill
                .body
                .unwrap_or_else(|| card.body.read(cx).value().to_string()),
            message: uncommitted.then(|| card.message.read(cx).value().to_string()),
            draft: card.draft,
            writing: card.request.is_some(),
            note: card.not_written.then(|| self.not_written_note()),
        })
    }

    fn not_written_note(&self) -> String {
        format!(
            "{} did not write it. The chat's title and commits are filled in.",
            self.session.agent().product()
        )
    }

    /// The card as text: its title, its lines and its buttons.
    pub(super) fn pull_card_text(&self, card: &PullCard, cx: &App) -> Option<WorktreeCardText> {
        let worktree = self.worktree.worktree.as_ref()?;
        let title = match &card.push {
            Some(pull) => format!("Push to #{} · {}", pull.number, pull.title),
            None => format!(
                "Open a pull request from {} into {}",
                worktree.branch,
                worktree.base_label()
            ),
        };
        let mut lines = Vec::new();
        if card.push.is_none()
            && let Some(repo) = self.pull_repo()
        {
            lines.push(repo.to_string());
        }
        if let Some(preview) = &self.worktree.preview {
            lines.push(format!(
                "{} · {} commit{}",
                changes_text(preview),
                preview.commits,
                if preview.commits == 1 { "" } else { "s" }
            ));
            if preview.uncommitted {
                lines.push(format!("Commit message: {}", card.message.read(cx).value()));
            }
        }
        let primary = if card.push.is_some() {
            "Push"
        } else {
            "Create Pull Request"
        };
        let mut buttons = Vec::new();
        match self.pull_blocker(card) {
            Some(blocker) => {
                lines.push(blocker.text);
                buttons.extend(blocker.fix.map(|fix| fix.label().to_owned()));
            }
            None => {
                if card.not_written {
                    lines.push(self.not_written_note());
                }
                buttons.push(match (self.pull_card_dimmed(card), card.step) {
                    (_, Some(step)) => format!("{} (dimmed)", step.label()),
                    (Some(_), None) => format!("{primary} (dimmed)"),
                    (None, None) => primary.to_owned(),
                });
            }
        }
        if let Some(error) = &card.error {
            lines.push(error.clone());
        }
        buttons.push("Cancel".to_owned());
        Some(WorktreeCardText {
            title,
            lines,
            buttons,
        })
    }

    // ----- Create and Push -----

    /// The card's Create: commits what is uncommitted, pushes the branch and opens the pull
    /// request, one step after another, off the UI thread.
    pub fn create_pull_request(&mut self, cx: &mut Context<Self>) {
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        let (Some(client), Some(publish), Some(repo)) = (
            self.worktree.pull.github.client.clone(),
            self.worktree.pull.publish.clone(),
            self.pull_repo(),
        ) else {
            return;
        };
        let (Some(remote), Some(base)) = (publish.remote.clone(), publish.base) else {
            return;
        };
        let uncommitted = self
            .worktree
            .preview
            .as_ref()
            .is_some_and(|preview| preview.uncommitted);
        let Some(Card::PullRequest(card)) = &self.worktree.card else {
            return;
        };
        if card.push.is_some()
            || self.pull_blocker(card).is_some()
            || self.pull_card_dimmed(card).is_some()
        {
            return;
        }
        let title = card.title.read(cx).value().trim().to_string();
        let body = card.body.read(cx).value().trim().to_string();
        let message = card.message.read(cx).value().trim().to_string();
        let draft = card.draft;
        let Some(Card::PullRequest(card)) = &mut self.worktree.card else {
            return;
        };
        if title.is_empty() {
            card.error = Some("Write a title first.".to_owned());
            cx.notify();
            return;
        }
        card.error = None;
        card.step = Some(if uncommitted {
            Step::Committing
        } else {
            Step::Pushing
        });
        self.worktree.pull.running = true;
        // The next card starts with this choice.
        self.worktree.pull.draft = draft;
        cx.emit(AgentEvent::PullRequestDraftPicked { draft });
        let git = self.worktree.options.git.clone();
        let new = NewPullRequest {
            title,
            body,
            head: worktree.branch.clone(),
            base,
            draft,
        };
        self.worktree.pull._job = Some(cx.spawn(async move |this, cx| {
            let path = worktree.path.clone();
            if uncommitted {
                let (path, git) = (path.clone(), git.clone());
                let committed = cx
                    .background_executor()
                    .spawn(async move {
                        let repo = open_repo(&path, git)?;
                        merge::commit_work(&repo, &message).map_err(in_git_words)
                    })
                    .await;
                if let Err(error) = committed {
                    this.update(cx, |this, cx| this.pull_failed(error.to_string(), cx))
                        .ok();
                    return;
                }
                this.update(cx, |this, cx| this.pull_step(Step::Pushing, cx))
                    .ok();
            }
            let branch = worktree.branch.clone();
            let pushed = cx
                .background_executor()
                .spawn(async move {
                    let repo = open_repo(&path, git)?;
                    push(&repo, &remote, &branch)
                })
                .await;
            if let Err(error) = pushed {
                this.update(cx, |this, cx| this.pull_failed(error.to_string(), cx))
                    .ok();
                return;
            }
            this.update(cx, |this, cx| this.pull_step(Step::Opening, cx))
                .ok();
            let opened = cx
                .background_executor()
                .spawn(async move {
                    let opened = client.create_pull_request(&repo, &new);
                    (opened, repo)
                })
                .await;
            this.update(cx, |this, cx| this.pull_opened(opened, cx))
                .ok();
        }));
        cx.notify();
    }

    fn pull_step(&mut self, step: Step, cx: &mut Context<Self>) {
        if let Some(Card::PullRequest(card)) = &mut self.worktree.card {
            card.step = Some(step);
        }
        self.read_worktree_state(cx);
        cx.notify();
    }

    /// A step refused: the card stays with the reason in red, and nothing else changes.
    fn pull_failed(&mut self, words: String, cx: &mut Context<Self>) {
        self.worktree.pull.running = false;
        match &mut self.worktree.card {
            Some(Card::PullRequest(card)) => {
                card.step = None;
                card.error = Some(words);
            }
            _ => {
                self.session
                    .note_error(format!("The push to GitHub did not go: {words}"));
                self.sync(cx);
            }
        }
        self.read_worktree_state(cx);
        cx.notify();
    }

    fn pull_opened(
        &mut self,
        (opened, repo): (Result<PullRequest, CreateError>, Repo),
        cx: &mut Context<Self>,
    ) {
        self.worktree.pull.running = false;
        let card_open =
            matches!(&self.worktree.card, Some(Card::PullRequest(card)) if card.push.is_none());
        match opened {
            Ok(pull) => {
                if card_open {
                    self.worktree.card = None;
                }
                let note = self.session.push_note(
                    Level::Info,
                    format!("Opened pull request #{} · {}", pull.number, pull.title),
                );
                self.worktree.notes.insert(
                    note,
                    Note::PullRequest {
                        url: pull.html_url.clone(),
                    },
                );
                self.worktree.pull.found = Some(pull);
                self.sync(cx);
                self.read_pull_request(cx);
            }
            // GitHub has one already: the bar shows that one.
            Err(CreateError::Exists) => {
                if card_open {
                    self.worktree.card = None;
                }
                self.read_pull_request(cx);
            }
            // GitHub refused the sign-in: the app signs out, as the GitHub tool does, and
            // the card asks to sign in again.
            Err(CreateError::Api(ApiError::SignedOut)) => {
                if let Some(Card::PullRequest(card)) = &mut self.worktree.card {
                    card.step = None;
                }
                cx.emit(AgentEvent::GitHubSignedOut);
            }
            // The token may not write pull requests: the card says so, with its settings.
            Err(CreateError::Api(ApiError::CannotWrite)) => {
                self.worktree.pull.write_refused = true;
                if let Some(Card::PullRequest(card)) = &mut self.worktree.card {
                    card.step = None;
                } else {
                    self.session.note_error(
                        ReadOnly::Token.pull_request_sentence(&repo, self.worktree.pull.github.cli),
                    );
                    self.sync(cx);
                }
            }
            Err(CreateError::Api(error)) => {
                let words = match error {
                    ApiError::NoAccess | ApiError::Moved => error.describe(&repo),
                    other => other.to_string(),
                };
                self.pull_failed(words, cx);
                return;
            }
        }
        self.read_worktree_state(cx);
        cx.notify();
    }

    /// The push form's Push: commits what is uncommitted and pushes the branch to its pull
    /// request.
    pub fn push_to_pull_request(&mut self, cx: &mut Context<Self>) {
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        let Some(publish) = self.worktree.pull.publish.clone() else {
            return;
        };
        let Some(remote) = publish.remote else {
            return;
        };
        let uncommitted = self
            .worktree
            .preview
            .as_ref()
            .is_some_and(|preview| preview.uncommitted);
        let Some(Card::PullRequest(card)) = &self.worktree.card else {
            return;
        };
        let Some(pull) = card.push.clone() else {
            return;
        };
        if self.pull_blocker(card).is_some() || self.pull_card_dimmed(card).is_some() {
            return;
        }
        let message = card.message.read(cx).value().trim().to_string();
        let Some(Card::PullRequest(card)) = &mut self.worktree.card else {
            return;
        };
        card.error = None;
        card.step = Some(if uncommitted {
            Step::Committing
        } else {
            Step::Pushing
        });
        self.worktree.pull.running = true;
        let git = self.worktree.options.git.clone();
        let since = worktree.base.commit.clone();
        let base = worktree.base.branch.clone();
        self.worktree.pull._job = Some(cx.spawn(async move |this, cx| {
            let path = worktree.path.clone();
            let branch = worktree.branch.clone();
            if uncommitted {
                let (path, git) = (path.clone(), git.clone());
                let committed = cx
                    .background_executor()
                    .spawn(async move {
                        let repo = open_repo(&path, git)?;
                        merge::commit_work(&repo, &message).map_err(in_git_words)
                    })
                    .await;
                if let Err(error) = committed {
                    this.update(cx, |this, cx| this.pull_failed(error.to_string(), cx))
                        .ok();
                    return;
                }
                this.update(cx, |this, cx| this.pull_step(Step::Pushing, cx))
                    .ok();
            }
            let pushed = cx
                .background_executor()
                .spawn(async move {
                    let repo = open_repo(&path, git)?;
                    let count = publish::publish_state(&repo, &branch, base.as_deref(), &since)
                        .map(|state| state.unpushed)
                        .unwrap_or(0);
                    push(&repo, &remote, &branch).map(|()| count)
                })
                .await;
            this.update(cx, |this, cx| match pushed {
                Ok(count) => this.pushed(&pull, count, cx),
                Err(error) => this.pull_failed(error.to_string(), cx),
            })
            .ok();
        }));
        cx.notify();
    }

    fn pushed(&mut self, pull: &PullRequest, count: u32, cx: &mut Context<Self>) {
        self.worktree.pull.running = false;
        // The person pushed: Auto-fix may act again.
        self.checks_person_pushed();
        if matches!(&self.worktree.card, Some(Card::PullRequest(card)) if card.push.is_some()) {
            self.worktree.card = None;
        }
        let note = self.session.push_note(
            Level::Info,
            format!(
                "Pushed {count} commit{} to #{}",
                if count == 1 { "" } else { "s" },
                pull.number
            ),
        );
        self.worktree.notes.insert(
            note,
            Note::PullRequest {
                url: pull.html_url.clone(),
            },
        );
        self.sync(cx);
        self.read_worktree_state(cx);
        self.read_pull_request(cx);
        cx.notify();
    }

    /// The card's Sign In: the GitHub tool's sign-in (the host opens it).
    pub fn sign_in_to_github(&mut self, cx: &mut Context<Self>) {
        cx.emit(AgentEvent::SignInToGitHub);
    }

    /// The card's Sign In, Token Settings and Open Git.
    fn pull_fix(&mut self, fix: Fix, cx: &mut Context<Self>) {
        match fix {
            Fix::SignIn => self.sign_in_to_github(cx),
            Fix::TokenSettings => cx.open_url(TOKEN_SETTINGS_URL),
            Fix::OpenGit => self.open_git(cx),
        }
    }

    // ----- drawing -----

    /// The card above the field.
    pub(super) fn render_pull_card(&self, card: &PullCard, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let text = self.pull_card_text(card, cx).unwrap_or_default();
        let blocker = self.pull_blocker(card);
        let tint = if blocker.is_some() {
            t.status.warning
        } else {
            t.accent.primary
        };
        let writing = card.request.is_some();
        let product = self.session.agent().product().to_owned();
        let label = |words: &str| {
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(SharedString::from(words.to_owned()))
        };
        // Where a field is while the agent writes it: its height, shimmering.
        let shimmer = |id: &'static str, height: f32| {
            div()
                .debug_selector(move || id.to_owned())
                .w_full()
                .h(px(height))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(t.radius.md)
                .border_1()
                .border_color(t.border.subtle)
                .bg(t.surface.editor)
                .child(ShimmerText::new(format!("{product} is writing…")).text_color(t.text.muted))
        };
        let mut body = glint_ui::Card::new("agent-pull-request-card")
            .debug_selector(|| "agent-worktree-card".into())
            .tinted(tint)
            .title(
                icon(IconName::GitPullRequest, px(14.), tint),
                text.title.clone(),
            );
        let uncommitted = self
            .worktree
            .preview
            .as_ref()
            .is_some_and(|preview| preview.uncommitted);
        // The repository and what goes, as the lines begin.
        let leading = usize::from(card.push.is_none() && self.pull_repo().is_some())
            + usize::from(self.worktree.preview.is_some());
        for line in text.lines.iter().take(leading) {
            body = body.child(label(line));
        }
        if uncommitted {
            body = body
                .child(label("Commit message"))
                .child(self.render_card_message(&card.message, cx));
        }
        if card.push.is_none() {
            body = body.child(label("Title"));
            body = if writing {
                body.child(shimmer("agent-pull-request-title-writing", 26.))
            } else {
                body.child(Input::new(&card.title))
            };
            body = body.child(label("Description"));
            body = if writing {
                body.child(shimmer("agent-pull-request-body-writing", 64.))
            } else {
                body.child(Textarea::new(&card.body))
            };
            let draft = card.draft;
            body = body.child(
                div().child(
                    Checkbox::new("agent-pull-request-draft")
                        .checked(draft)
                        .label("Draft")
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_pull_request_draft_ticked(*checked, cx)
                        })),
                ),
            );
        }
        // The rest: what stands in the way (amber), the faint note, the error (red).
        let skip = leading + usize::from(uncommitted);
        for line in text.lines.iter().skip(skip) {
            let color = if card.error.as_deref() == Some(line.as_str()) {
                t.status.error
            } else if card.not_written && blocker.is_none() && *line == self.not_written_note() {
                t.text.faint
            } else {
                t.text.secondary
            };
            body = body.child(
                div()
                    .text_size(t.font.ui_size_sm)
                    .text_color(color)
                    .child(SharedString::from(line.clone())),
            );
        }
        let dimmed_reason = self.pull_card_dimmed(card);
        let mut buttons = Vec::new();
        for (index, label) in text.buttons.iter().enumerate() {
            let dimmed = label.ends_with(" (dimmed)");
            let label = label.trim_end_matches(" (dimmed)").to_owned();
            let id = SharedString::from(format!("agent-pull-request-card-{index}"));
            let mut button = Button::new(id)
                .outline()
                .small()
                .label(label.clone())
                .disabled(dimmed);
            button = match label.as_str() {
                "Cancel" => button.ghost(),
                _ if index == 0 => button.primary(),
                _ => button.outline(),
            };
            if dimmed && let Some(reason) = dimmed_reason.clone() {
                button = button.says(reason);
            }
            let action = label;
            button = button.on_click(cx.listener(move |this, _, _, cx| match action.as_str() {
                "Create Pull Request" => this.create_pull_request(cx),
                "Push" => this.push_to_pull_request(cx),
                "Cancel" => this.cancel_worktree_card(cx),
                "Sign In" => this.pull_fix(Fix::SignIn, cx),
                "Token Settings" => this.pull_fix(Fix::TokenSettings, cx),
                "Open Git" => this.pull_fix(Fix::OpenGit, cx),
                _ => {}
            }));
            buttons.push(button);
        }
        body.actions(buttons).into_any_element()
    }

    /// The bar's Pull Request place, after Merge.
    pub(super) fn pull_place_action(&self, cx: &mut Context<Self>) -> Option<glint_ui::RowAction> {
        let place = self.pull_place()?;
        let icon = match &place {
            PullPlace::Open { .. } => IconName::GitPullRequest,
            PullPlace::View { .. } => IconName::ExternalLink,
            PullPlace::Push { .. } => IconName::ArrowUp,
            PullPlace::Merged { .. } => return None,
        };
        let this = cx.entity().downgrade();
        Some(
            glint_ui::RowAction::new(
                "agent-worktree-pull-request",
                icon,
                place.label(),
                move |_, window, cx| {
                    this.update(cx, |this, cx| this.click_pull_place(window, cx))
                        .ok();
                },
            )
            .disabled_because(place.dimmed().map(str::to_owned)),
        )
    }

    /// The bar once the pull request is merged: it says so, with Remove Worktree….
    pub(super) fn render_merged_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(PullPlace::Merged { number }) = self.pull_place() else {
            return None;
        };
        let t = glint_theme::theme(cx).clone();
        self.worktree.worktree.as_ref()?;
        // The worktree's removal, with its reason when it cannot act.
        let blocked = self.remove_blocked();
        Some(
            crate::agent::tab_bar("agent-worktree-bar", &t)
                .child(icon(
                    IconName::GitPullRequest,
                    px(12.),
                    t.terminal.normal[5],
                ))
                .child(
                    div()
                        .debug_selector(|| "agent-worktree-merged-link".into())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(
                            glint_kit::link::Link::new("agent-worktree-merged-link")
                                .inline(true)
                                .child(format!("Pull request #{number} was merged."))
                                .on_click(cx.listener(|this, _, _, cx| this.view_pull_request(cx))),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "agent-worktree-remove-merged".into())
                        .flex_none()
                        .child(
                            Button::new("agent-worktree-remove-merged")
                                .outline()
                                .xsmall()
                                .icon(IconName::Trash)
                                .label("Remove Worktree…")
                                .disabled(blocked.is_some())
                                .when_some(blocked, |button, reason| button.says(reason))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.ask_remove_worktree(cx)),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reply_gives_the_title_and_the_description() {
        assert_eq!(
            split_reply("Keep the caret solid\n\nIt blinks after a pause.\n\n- checked by hand\n"),
            Some((
                "Keep the caret solid".to_owned(),
                "It blinks after a pause.\n\n- checked by hand".to_owned()
            ))
        );
        for first in [
            "# Keep the caret solid",
            "## Keep the caret solid",
            "**Keep the caret solid**",
            "Title: Keep the caret solid",
            "**Title:** Keep the caret solid",
            "# Title: Keep the caret solid",
            "\n\n  title: Keep the caret solid  ",
        ] {
            let (title, rest) = split_reply(&format!("{first}\n\nBody")).expect("a title");
            assert_eq!(title, "Keep the caret solid", "{first:?}");
            assert_eq!(rest, "Body");
        }
        assert_eq!(split_reply(""), None);
        assert_eq!(split_reply("\n  \n"), None);
        assert_eq!(
            split_reply("Only a title"),
            Some(("Only a title".to_owned(), String::new()))
        );
    }

    /// Everything that can stand in the way of a pull request does at once. The card names the
    /// first and the way out of it, and once that is gone the next.
    #[gpui_kit::test]
    fn the_card_names_what_stands_in_the_way(cx: &mut gpui_kit::TestAppContext) {
        type Lift = fn(&mut AgentView);
        fn publish(chat: &mut AgentView) -> &mut Publish {
            chat.worktree.pull.publish.get_or_insert_default()
        }
        fn preview(chat: &mut AgentView) -> &mut merge::Preview {
            let preview = chat.worktree.preview.as_mut();
            preview.expect("what a merge would bring")
        }
        const MERGING: Obstacle = Obstacle::WorktreeInProgress(merge::Operation::Merge);

        // The view looks for the agents' programs on a thread of its own, which wakes its tasks.
        cx.executor().allow_parking();
        let (window, chat) = glint_tools::test_support::views::open(cx, |window, cx| {
            AgentView::new(None, "/nonexistent/claude", window, cx)
        });
        chat.update(cx, |chat, _| {
            chat.worktree.worktree = Some(super::super::worktree::WorktreeInfo {
                project: "/project".into(),
                path: "/worktree".into(),
                cwd: "/worktree".into(),
                branch: "glint/fix".into(),
                base: merge::MergeBase {
                    branch: None,
                    commit: "c0ffee".into(),
                },
                made_by_glint: true,
            });
            chat.worktree.preview = Some(merge::Preview {
                branch: "glint/fix".into(),
                files: Vec::new(),
                commits: 0,
                uncommitted: false,
                obstacles: vec![MERGING],
            });
            publish(chat);
            let why = "This project has no GitHub remote.".to_owned();
            let place = PullPlace::Open { dimmed: Some(why) };
            assert_eq!(chat.pull_place(), Some(place));
            chat.worktree.pull.access = Some((Some(Permissions::default()), None));
            chat.worktree.pull.write_refused = true;
        });
        let mut check = |push: Option<PullRequest>, rows: &[(Lift, &str, &str)]| {
            cx.update_window(window, |_, window, cx| {
                chat.update(cx, |chat, cx| {
                    let card = chat.new_pull_card(push, "Fix the caret", window, cx);
                    chat.worktree.card = Some(Card::PullRequest(Box::new(card)));
                })
            })
            .expect("the window");
            for (lift, line, button) in rows {
                let card = chat.update(cx, |chat, cx| {
                    lift(chat);
                    chat.worktree_card(cx).expect("the card")
                });
                assert_eq!(card.lines.last().map(String::as_str), Some(*line));
                assert_eq!(card.buttons[0], *button, "{line}");
            }
        };
        #[rustfmt::skip]
        check(None, &[
            (|_| {}, "Sign in to GitHub to open a pull request.", "Sign In"),
            (|chat| {
                let token = glint_github::Token::new("a-token").expect("a token");
                chat.worktree.pull.github.client = Some(Arc::new(Client::new(token)));
            }, "This project has no GitHub remote.", "Cancel"),
            (|chat| publish(chat).url = Some("https://github.com/glinthq/glint.git".into()),
             "Your account can read glinthq/glint but not write to it, so it cannot open pull requests.", "Cancel"),
            (|chat| chat.worktree.pull.access = None,
             "This token cannot open pull requests in glinthq/glint. Give it Read and write access to Pull \
              requests in its settings, then try again.", "Token Settings"),
            (|chat| chat.worktree.pull.write_refused = false,
             "This chat started from a commit, not a branch: there is nothing to open a pull request into.",
             "Cancel"),
            (|chat| {
                let worktree = chat.worktree.worktree.as_mut().expect("the worktree");
                worktree.base.branch = Some("main".into());
            }, "main is not on GitHub yet. Push it first.", "Open Git"),
            (|chat| publish(chat).base_on_remote = true,
             "The chat's worktree is in the middle of a merge. Finish it there first.", "Cancel"),
            // What holds up a merge alone is not in the way.
            (|chat| preview(chat).obstacles = vec![Obstacle::LocalChanges { files: vec!["a.rs".into()] }],
             "Nothing to propose: glint/fix has no changes against main.", "Cancel"),
            (|chat| preview(chat).commits = 1, "0 files changed +0 −0 · 1 commit", "Create Pull Request"),
        ]);
        // A push to an open pull request needs git alone.
        let pull = PullRequest {
            number: 42,
            title: "Fix the caret".into(),
            html_url: "https://github.com/glinthq/glint/pull/42".into(),
            state: PullState::Open,
            head_sha: "c0ffee".into(),
            base: "main".into(),
        };
        #[rustfmt::skip]
        check(Some(pull), &[
            (|chat| {
                chat.worktree.pull.github.client = None;
                preview(chat).obstacles = vec![MERGING];
            }, "The chat's worktree is in the middle of a merge. Finish it there first.", "Cancel"),
            (|chat| preview(chat).obstacles.clear(),
             "Nothing to push: #42 has everything on glint/fix.", "Cancel"),
            (|chat| publish(chat).unpushed = 1, "0 files changed +0 −0 · 1 commit", "Push"),
        ]);
    }
}

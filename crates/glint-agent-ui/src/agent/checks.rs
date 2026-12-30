//! A pull request's checks in its chat. The checks of the pull request's head commit are read with
//! the pull request, at the same moments, and the bar shows what they sum to. Fix CI hands the
//! failed checks to the chat's agent as the person's message, with the end of each failed step's
//! log. Auto-fix does that by itself when the checks fail, then commits and pushes the agent's fix,
//! at most three times in a row. A merge when ready waits for the checks to pass and merges the
//! pull request on GitHub, while Glint is open; the request is kept with the chat's state.
//!
//! While Auto-fix or a merge when ready is on, the chat reads its pull request once a minute
//! wherever it is open, in sight or not: what it waits for happens on GitHub.

use std::collections::HashSet;

use glint_agent::{Entry, EntryId, EntryKind, Level};
use glint_github::{
    Check, CheckSource, Checks, Client, Error as ApiError, FailedStep, MergeError, MergeMethod,
    PullDetails, PullRequest, PullState, ReadOnly, Remedy, Repo, Sum, TOKEN_SETTINGS_URL,
    read_only,
};
use glint_kit::button::Button;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::PopupMenuItem;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::Locale;
use glint_project::git::Head;
use glint_project::git::merge;
use glint_project::git::publish;
use glint_project::git::worktree::short_id;
use glint_tools::errors::in_git_words;
use glint_ui::Says as _;
use glint_ui::{IconName, icon};
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, px,
};

use super::pull_request::{PULL_EVERY, open_repo, push};
use super::worktree::{Card, Note, WorktreeCardText};
use super::{AgentEvent, AgentView};

/// How many of a failed step's last lines Fix CI gives the agent.
pub const FIX_LOG_LINES: usize = 100;
/// How many failed Actions jobs give their logs; the others are named with their pages.
pub const FIX_JOBS_WITH_LOGS: usize = 3;
/// How many lines of another app's summary Fix CI gives.
pub const FIX_SUMMARY_LINES: usize = 30;
/// How many auto-fixed commits in a row may fail again before Auto-fix stops.
pub const AUTO_FIX_TRIES: u32 = 3;
/// The longest subject of Auto-fix's commit, in characters.
const FIX_SUBJECT: usize = 72;

/// A merge when ready that waits: the pull request and how it is merged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MergeWait {
    /// The pull request's number.
    pub number: u64,
    /// How it is merged.
    pub method: MergeMethod,
}

/// Fix CI as the bar, the chat's row menu and the palette offer it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixCi {
    /// Why it cannot act now, if it cannot.
    pub dimmed: Option<String>,
    /// The failed jobs' logs are being read: the button shows a spinner.
    pub reading: bool,
}

/// What the bar shows of the checks: the sum's icon and its tooltip's lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipChecks {
    /// What the checks sum to.
    pub sum: Sum,
    /// The tooltip's lines.
    pub tooltip: Vec<String>,
}

/// Why a failed job's log is not in Fix CI's request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// The job has not ended: its log is not whole.
    Running,
    /// Its log has no lines.
    Empty,
    /// GitHub did not give it, in GitHub's (or Glint's) words.
    Refused(String),
}

impl Unread {
    /// The sentence the request gives, in the interface's language.
    fn sentence(&self, locale: Locale) -> String {
        let reason = match self {
            Unread::Running => glint_l10n::tr!(locale, "the job still runs").to_owned(),
            Unread::Empty => glint_l10n::tr!(locale, "it has no lines").to_owned(),
            Unread::Refused(words) => words.trim_end_matches('.').to_owned(),
        };
        glint_l10n::tr!(
            locale,
            "Its log could not be read: {reason}.",
            reason = reason
        )
    }
}

/// What Fix CI tells the agent of one failed check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// An Actions job, with the end of each failed step's log.
    Logs {
        /// The job's name.
        name: String,
        /// Its failed steps.
        steps: Vec<FailedStep>,
    },
    /// An Actions job named with its page: past the third, or with a log Glint could not
    /// read (`why`).
    Page {
        /// The job's name.
        name: String,
        /// Its page.
        url: String,
        /// Why its log is not here, when Glint tried to read it.
        why: Option<Unread>,
    },
    /// Another app's check run: its output's title and summary, and its page.
    App {
        /// The check's name.
        name: String,
        /// Its output's title.
        title: String,
        /// Its output's summary (Markdown).
        summary: String,
        /// Its page.
        url: String,
    },
    /// A commit status: its context, description and page.
    Status {
        /// Its context.
        name: String,
        /// Its description.
        description: String,
        /// Its `target_url`.
        url: String,
    },
}

impl Failure {
    /// The check's name.
    pub fn name(&self) -> &str {
        match self {
            Failure::Logs { name, .. }
            | Failure::Page { name, .. }
            | Failure::App { name, .. }
            | Failure::Status { name, .. } => name,
        }
    }
}

/// `text` in a fenced block whose fence is longer than any run of backticks in it.
fn fenced(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{text}\n{fence}")
}

/// The first `count` lines of `text`, trimmed at the end.
fn first_lines(text: &str, count: usize) -> String {
    text.lines()
        .take(count)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_owned()
}

/// Fix CI's request, in the interface's language: what failed on which commit of pull
/// request `number`, then each failed check in GitHub's order.
pub fn fix_message(locale: Locale, number: u64, sha: &str, failures: &[Failure]) -> String {
    let names = failures
        .iter()
        .map(Failure::name)
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = glint_l10n::tr!(
        locale,
        "The checks of pull request #{number} failed on {sha}: {names}. Find the cause and fix it in this worktree. Do not push: Glint pushes the fix.",
        number = number,
        sha = sha,
        names = names,
    );
    for failure in failures {
        text.push_str("\n\n### ");
        text.push_str(failure.name());
        match failure {
            Failure::Logs { steps, .. } => {
                for step in steps {
                    text.push_str("\n\n");
                    text.push_str(&step.name);
                    text.push_str(":\n");
                    text.push_str(&fenced(&step.lines.join("\n")));
                }
            }
            Failure::Page { url, why, .. } => {
                if let Some(why) = why {
                    text.push('\n');
                    text.push_str(&why.sentence(locale));
                }
                if !url.is_empty() {
                    text.push('\n');
                    text.push_str(url);
                }
            }
            Failure::App {
                title,
                summary,
                url,
                ..
            } => {
                if !title.is_empty() {
                    text.push('\n');
                    text.push_str(title);
                }
                let summary = first_lines(summary, FIX_SUMMARY_LINES);
                if !summary.is_empty() {
                    text.push_str("\n\n");
                    text.push_str(&summary);
                }
                if !url.is_empty() {
                    text.push_str("\n\n");
                    text.push_str(url);
                }
            }
            Failure::Status {
                description, url, ..
            } => {
                if !description.is_empty() {
                    text.push('\n');
                    text.push_str(description);
                }
                if !url.is_empty() {
                    text.push('\n');
                    text.push_str(url);
                }
            }
        }
    }
    text
}

/// Auto-fix's commit subject: "Fix CI: " and the failed checks' names, cut at 72
/// characters.
pub fn fix_subject(names: &[String]) -> String {
    let subject = format!("Fix CI: {}", names.join(", "));
    if subject.chars().count() <= FIX_SUBJECT {
        return subject;
    }
    let mut cut: String = subject.chars().take(FIX_SUBJECT - 1).collect();
    cut = cut.trim_end().to_owned();
    cut.push('…');
    cut
}

/// What Fix CI tells of `failed`, in the background: the end of each failed step's log of
/// the first three Actions jobs, the rest as they are. Only a sign-in GitHub refused stops
/// it; any other refusal names the job's page with why.
fn read_failures(
    client: &Client,
    repo: &Repo,
    failed: Vec<Check>,
) -> Result<Vec<Failure>, ApiError> {
    let mut with_logs = 0;
    let mut failures = Vec::new();
    for check in failed {
        let Check {
            name, url, source, ..
        } = check;
        failures.push(match source {
            CheckSource::Actions { job, .. } if with_logs < FIX_JOBS_WITH_LOGS => {
                with_logs += 1;
                match client.job_failures(repo, job, FIX_LOG_LINES) {
                    Ok(Some(steps)) if !steps.is_empty() => Failure::Logs { name, steps },
                    Ok(Some(_)) => Failure::Page {
                        name,
                        url,
                        why: Some(Unread::Empty),
                    },
                    Ok(None) => Failure::Page {
                        name,
                        url,
                        why: Some(Unread::Running),
                    },
                    Err(ApiError::SignedOut) => return Err(ApiError::SignedOut),
                    Err(error) => Failure::Page {
                        name,
                        url,
                        why: Some(Unread::Refused(error.describe(repo))),
                    },
                }
            }
            CheckSource::Actions { .. } => Failure::Page {
                name,
                url,
                why: None,
            },
            CheckSource::App { title, summary } => Failure::App {
                name,
                title,
                summary,
                url,
            },
            CheckSource::Status { description } => Failure::Status {
                name,
                description,
                url,
            },
        });
    }
    Ok(failures)
}

/// How the turn after the person's message `request` ended: `None` while it has not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TurnEnded {
    Done,
    Stopped,
    Failed,
}

fn turn_end_after(entries: &[Entry], request: EntryId) -> Option<TurnEnded> {
    let at = entries.iter().position(|entry| entry.id == request)?;
    let mut failed = false;
    for entry in &entries[at + 1..] {
        match &entry.kind {
            EntryKind::TurnEnd(end) if end.stopped => return Some(TurnEnded::Stopped),
            EntryKind::TurnEnd(end) if end.error.is_some() || failed => {
                return Some(TurnEnded::Failed);
            }
            EntryKind::TurnEnd(_) => return Some(TurnEnded::Done),
            EntryKind::Notice {
                level: Level::Error,
                ..
            } => failed = true,
            _ => {}
        }
    }
    None
}

/// Auto-fix's request while its turn runs: what it pushes when the turn ends.
#[derive(Clone, Debug)]
struct AutoRequest {
    entry: EntryId,
    names: Vec<String>,
    number: u64,
    url: String,
    /// The turn ended with its changes to push: they go after the read the turn's end
    /// starts, once it says the pull request is still open.
    done: bool,
}

/// Auto-fix, for one chat.
#[derive(Default)]
struct AutoFix {
    on: bool,
    /// The head commits it asked the agent about (or the person did, with Fix CI).
    asked: HashSet<String>,
    /// The commits it pushed.
    pushed: HashSet<String>,
    /// Of those, the ones whose checks failed again, each counted once.
    counted: HashSet<String>,
    /// Auto-fixed commits in a row whose checks failed again.
    failed_again: u32,
    /// It stopped after [`AUTO_FIX_TRIES`]; until a sum that passed, the person's Fix CI or
    /// Push, or a toggle.
    stopped: bool,
    /// Its request, while the turn runs.
    request: Option<AutoRequest>,
}

impl AutoFix {
    /// It may act again: after a sum that passed, the person's Fix CI or Push.
    fn act_again(&mut self) {
        self.counted.clear();
        self.failed_again = 0;
        self.stopped = false;
    }
}

/// A row of a pull request's checks in the menu of the chat's row in Chats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChecksRow {
    /// Fix CI, while the checks failed.
    FixChecks,
    /// Auto-Fix CI, ticked while it is on.
    ToggleAutoFix,
    /// Merge #N When Ready…: the merge card.
    MergeWhenReady,
    /// Cancel Auto-Merge of #N, while a merge when ready waits.
    CancelAutoMerge,
}

/// The card that merges the pull request, now or when its checks pass.
pub(super) struct MergeCard {
    number: u64,
    /// The method picked on the card; `None`: as the setting says.
    picked: Option<MergeMethod>,
}

/// What stands in the way of a merge, and what the card offers about it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Blocker {
    text: String,
    fix: Option<MergeFix>,
}

/// The merge card's lines, each by what it is, and its buttons.
struct MergeCardParts {
    title: String,
    repo: Option<String>,
    /// The checks' line; none signed out.
    checks: Option<String>,
    method: MergeMethod,
    blocker: Option<Blocker>,
    buttons: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MergeFix {
    SignIn,
    TokenSettings,
    ViewOnGitHub,
    Push(u64),
}

impl MergeFix {
    fn label(self) -> String {
        match self {
            MergeFix::SignIn => "Sign In".to_owned(),
            MergeFix::TokenSettings => "Token Settings".to_owned(),
            MergeFix::ViewOnGitHub => "View on GitHub".to_owned(),
            MergeFix::Push(number) => format!("Push to #{number}"),
        }
    }
}

/// What a chat knows of its pull request's checks, and what it does about them.
#[derive(Default)]
pub(super) struct ChecksChat {
    /// The checks of the pull request's head commit, as GitHub last told them, with the
    /// number of the pull request they were read for.
    found: Option<(u64, Checks)>,
    /// The pull request's own read (whether GitHub can merge it), while a merge waits or
    /// its card is open.
    details: Option<PullDetails>,
    auto: AutoFix,
    /// A merge when ready that waits.
    waiting: Option<MergeWait>,
    /// `glint.agent.pullRequestMergeMethod`: the card's first method.
    method: MergeMethod,
    /// The merge methods the repository allows, once read.
    methods: Option<Vec<MergeMethod>>,
    /// GitHub refused a merge for a missing permission.
    merge_refused: bool,
    /// Fix CI reads the failed jobs' logs.
    reading: bool,
    /// A merge is asked of GitHub.
    merging: bool,
    /// The person's Fix CI request, ready while a turn ran: it goes when that turn ends.
    queued: Option<String>,
    /// The thread's revision the worktree's state was last read for, and whether a read
    /// runs: Auto-fix acts only on what git says now.
    state_of: Option<u64>,
    state_reading: bool,
    _fix: Option<gpui_kit::Task<()>>,
    _merge: Option<gpui_kit::Task<()>>,
}

impl ChecksChat {
    /// Forgets what was read of GitHub (signed out).
    pub(super) fn forget(&mut self) {
        self.found = None;
        self.details = None;
        self.methods = None;
        self.merge_refused = false;
    }

    /// Another sign-in (or the same token again): GitHub's refusal of a merge is asked again.
    pub(super) fn sign_in_changed(&mut self) {
        self.merge_refused = false;
    }

    /// The merge methods the repository allows, once read.
    pub(super) fn set_methods(&mut self, methods: Vec<MergeMethod>) {
        self.methods = Some(methods);
    }

    /// A read of the worktree's state starts, for the thread's `revision`.
    pub(super) fn state_read_starts(&mut self) {
        self.state_reading = true;
    }

    /// A read of the worktree's state that started at the thread's `revision` ended.
    pub(super) fn state_read_ends(&mut self, revision: Option<u64>) {
        self.state_reading = false;
        if revision.is_some() {
            self.state_of = revision;
        }
    }
}

/// The pull request, its checks and its own read, as a background read of the branch
/// gives them.
pub(super) type ChecksRead = (
    Option<Result<Checks, ApiError>>,
    Option<Result<PullDetails, ApiError>>,
);

/// Reads, in the background, the checks of `pull`'s head commit, and its own read when
/// `details`. Nothing for a pull request that is not open.
pub(super) fn read_checks(
    client: &Client,
    repo: &Repo,
    pull: Option<&PullRequest>,
    details: bool,
) -> ChecksRead {
    let Some(pull) = pull.filter(|pull| pull.state.is_open()) else {
        return (None, None);
    };
    let checks = client.checks(repo, &pull.head_sha);
    let details = details.then(|| client.pull_request(repo, pull.number));
    (Some(checks), details)
}

impl AgentView {
    // ----- what the host hands over -----

    /// `glint.agent.pullRequestAutoFix`: whether Auto-fix starts on in this chat.
    pub fn set_pull_request_auto_fix(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.worktree.pull.checks.auto.on != on {
            self.set_auto_fix(on, cx);
        }
    }

    /// `glint.agent.pullRequestMergeMethod`: the merge card's first method.
    pub fn set_pull_request_merge_method(&mut self, method: MergeMethod) {
        self.worktree.pull.checks.method = method;
    }

    // ----- what the chat shows -----

    /// The rows of the checks, while the branch's pull request is open: Fix CI while they
    /// failed, Auto-Fix CI, then Merge When Ready… or, while one waits, Cancel Auto-Merge. With
    /// each whether it is ticked, and why it cannot act now.
    pub fn checks_rows(&self) -> Vec<(ChecksRow, bool, Option<String>)> {
        let Some(pull) = self.open_pull() else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        if let Some(fix) = self.fix_ci() {
            rows.push((ChecksRow::FixChecks, false, fix.dimmed));
        }
        rows.push((ChecksRow::ToggleAutoFix, self.auto_fix(), None));
        let merge = match self.auto_merge() {
            Some(wait) if wait.number == pull.number => ChecksRow::CancelAutoMerge,
            _ => ChecksRow::MergeWhenReady,
        };
        rows.push((merge, false, None));
        rows
    }

    /// Runs a row of the checks, as a click on it does.
    pub fn run_checks_row(&mut self, row: ChecksRow, cx: &mut Context<Self>) {
        match row {
            ChecksRow::FixChecks => self.fix_checks(cx),
            ChecksRow::ToggleAutoFix => self.toggle_auto_fix(cx),
            ChecksRow::MergeWhenReady => self.open_merge_pull_request(cx),
            ChecksRow::CancelAutoMerge => self.cancel_auto_merge(cx),
        }
    }

    /// The checks of the open pull request's head commit, as GitHub last told them (the
    /// last ones read, when a later read failed).
    pub fn checks(&self) -> Option<&Checks> {
        let pull = self.open_pull()?;
        let (number, checks) = self.worktree.pull.checks.found.as_ref()?;
        (*number == pull.number).then_some(checks)
    }

    /// The checks of the head commit the pull request has now, or `None` while they have
    /// not been read: what Auto-fix and a merge act on.
    fn current_checks(&self) -> Option<&Checks> {
        let pull = self.open_pull()?;
        self.checks().filter(|checks| checks.sha == pull.head_sha)
    }

    /// The pull request's own read, when it is of its head now.
    fn current_details(&self) -> Option<&PullDetails> {
        let pull = self.open_pull()?;
        self.worktree
            .pull
            .checks
            .details
            .as_ref()
            .filter(|details| {
                details.pull.number == pull.number && details.pull.head_sha == pull.head_sha
            })
    }

    /// The branch's pull request while it is open, for a worktree chat that is not over.
    fn open_pull(&self) -> Option<&PullRequest> {
        if self.worktree.worktree.is_none() || self.worktree.ended.is_some() {
            return None;
        }
        self.worktree
            .pull
            .found
            .as_ref()
            .filter(|pull| pull.state.is_open())
    }

    /// What the bar shows of the checks: `None` without checks, signed out, or for a
    /// pull request that is not open.
    pub fn chip_checks(&self) -> Option<ChipChecks> {
        self.worktree.pull.github.client.as_ref()?;
        let checks = self.checks()?;
        let sum = checks.sum()?;
        let mut tooltip = vec![checks.line()];
        tooltip.extend(checks.failed_line());
        if self.worktree.pull.checks.auto.on {
            tooltip.push("Auto-fix is on.".to_owned());
        }
        tooltip.extend(self.auto_merge_line());
        tooltip.extend(checks.token_lines().into_iter().map(str::to_owned));
        Some(ChipChecks { sum, tooltip })
    }

    /// The merge when ready that waits, if one does.
    pub fn auto_merge(&self) -> Option<MergeWait> {
        self.worktree.pull.checks.waiting
    }

    /// What the bar's "Auto-merge" says on hover, while a merge when ready waits.
    pub fn auto_merge_line(&self) -> Option<String> {
        let wait = self.worktree.pull.checks.waiting?;
        let base = self
            .worktree
            .pull
            .found
            .as_ref()
            .filter(|pull| pull.number == wait.number)
            .map(|pull| pull.base.clone())
            .or_else(|| {
                self.worktree
                    .worktree
                    .as_ref()
                    .map(|worktree| worktree.base_label())
            })
            .unwrap_or_default();
        Some(format!(
            "Glint merges #{} into {base} ({}) when its checks pass, while Glint is open.",
            wait.number,
            wait.method.words()
        ))
    }

    /// Whether Auto-fix is on in this chat.
    pub fn auto_fix(&self) -> bool {
        self.worktree.pull.checks.auto.on
    }

    /// Whether the chat reads its pull request while out of sight: a merge when ready
    /// waits, or Auto-fix is on for an open pull request, or for one not known yet (after a
    /// restart or a sign-in nothing is: the read finds it).
    pub(super) fn checks_watching(&self) -> bool {
        let checks = &self.worktree.pull.checks;
        if self.worktree.worktree.is_none() || self.worktree.ended.is_some() {
            return false;
        }
        checks.waiting.is_some()
            || (checks.auto.on
                && self
                    .worktree
                    .pull
                    .found
                    .as_ref()
                    .is_none_or(|pull| pull.state.is_open()))
    }

    /// Whether the next read asks for the pull request's own read: a merge waits, or the
    /// merge card is open.
    pub(super) fn wants_details(&self) -> bool {
        self.worktree.pull.checks.waiting.is_some()
            || matches!(self.worktree.card, Some(Card::MergePullRequest(_)))
    }

    /// Reads the pull request once a minute while the chat is in sight, or while it
    /// watches its checks; stops when neither holds.
    pub(super) fn keep_reading(&mut self, cx: &mut Context<Self>) {
        if !self.worktree.pull.in_sight && !self.checks_watching() {
            self.worktree.pull._timer = None;
            return;
        }
        if self.worktree.pull._timer.is_some() {
            return;
        }
        self.worktree.pull._timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PULL_EVERY).await;
                if this
                    .update(cx, |this, cx| this.read_pull_request(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    // ----- what a read brings -----

    /// The checks (and the pull request's own read) came with a read of the pull request:
    /// they are kept, and Auto-fix and a waiting merge look at them.
    pub(super) fn checks_read(&mut self, (checks, details): ChecksRead, cx: &mut Context<Self>) {
        let number = self
            .worktree
            .pull
            .found
            .as_ref()
            .filter(|pull| pull.state.is_open())
            .map(|pull| pull.number);
        let Some(number) = number else {
            // No open pull request: nothing of its checks is known.
            self.worktree.pull.checks.found = None;
            self.worktree.pull.checks.details = None;
            self.checks_changed(cx);
            return;
        };
        let mut signed_out = false;
        match checks {
            Some(Ok(checks)) => self.worktree.pull.checks.found = Some((number, checks)),
            Some(Err(ApiError::SignedOut)) => signed_out = true,
            // Anything else (the network, the limit) keeps the last sum; the reads wait for
            // the limit to lift.
            Some(Err(error)) => {
                self.worktree.pull.note_limit(&error);
                log::debug!("checks: {error}");
            }
            None => {}
        }
        match details {
            Some(Ok(details)) => self.worktree.pull.checks.details = Some(details),
            Some(Err(ApiError::SignedOut)) => signed_out = true,
            Some(Err(error)) => {
                self.worktree.pull.note_limit(&error);
                log::debug!("pull request: {error}");
            }
            None => {}
        }
        if signed_out {
            cx.emit(AgentEvent::GitHubSignedOut);
        }
        self.checks_changed(cx);
    }

    /// What the pull request and its checks are now: Auto-fix and a waiting merge look, the
    /// merge card goes with a pull request that is not open any more, and the reads go on
    /// as long as something watches.
    fn checks_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(Card::MergePullRequest(card)) = &self.worktree.card {
            let open = self
                .worktree
                .pull
                .found
                .as_ref()
                .is_some_and(|pull| pull.number == card.number && pull.state.is_open());
            if !open && self.worktree.pull.github.client.is_some() && !self.merging_now() {
                self.worktree.card = None;
            }
        }
        self.merge_check(cx);
        self.auto_fix_after_turn(cx);
        self.auto_fix_check(cx);
        self.keep_reading(cx);
        cx.notify();
    }

    /// git was read with the bar: Auto-fix may act now that it knows what is uncommitted
    /// and unpushed.
    pub(super) fn checks_state_read(&mut self, cx: &mut Context<Self>) {
        self.auto_fix_check(cx);
    }

    /// Whether the worktree's state was read for the thread as it is now.
    fn state_fresh(&self) -> bool {
        let checks = &self.worktree.pull.checks;
        !checks.state_reading && checks.state_of == Some(self.session.thread().revision())
    }

    // ----- Fix CI -----

    /// Fix CI, while the checks failed: dimmed with why while it cannot act.
    pub fn fix_ci(&self) -> Option<FixCi> {
        self.worktree.pull.github.client.as_ref()?;
        let checks = self.checks()?;
        if checks.sum() != Some(Sum::Failed) {
            return None;
        }
        let dimmed = if self.is_working() || self.messages_wait() {
            Some(format!(
                "Fix CI when {} is done.",
                self.session.agent().product()
            ))
        } else if self.worktree.pull.running() {
            Some("A push to GitHub is running.".to_owned())
        } else if self.worktree.pull.checks.auto.request.is_some() {
            Some("Auto-fix is pushing its fix.".to_owned())
        } else {
            self.worktree_busy()
        };
        Some(FixCi {
            dimmed,
            reading: self.worktree.pull.checks.reading,
        })
    }

    /// Fix CI (the bar, the chat's row menu, `glint.agent.fixChecks`): the failed checks go to
    /// the agent as the person's message. Auto-fix leaves this commit to it, and may act
    /// again after it.
    pub fn fix_checks(&mut self, cx: &mut Context<Self>) {
        let Some(fix) = self.fix_ci() else {
            return;
        };
        if fix.dimmed.is_some() || fix.reading {
            return;
        }
        let sha = self.checks().map(|checks| checks.sha.clone());
        let auto = &mut self.worktree.pull.checks.auto;
        auto.act_again();
        auto.asked.extend(sha);
        self.start_fix(false, cx);
    }

    /// Reads what failed, in the background, then sends the request: the person's, or
    /// Auto-fix's (`auto`).
    fn start_fix(&mut self, auto: bool, cx: &mut Context<Self>) {
        let (Some(client), Some(repo), Some(pull)) = (
            self.worktree.pull.github.client.clone(),
            self.pull_repo(),
            self.open_pull().cloned(),
        ) else {
            return;
        };
        let Some(checks) = self.checks().cloned() else {
            return;
        };
        let failed: Vec<Check> = checks.failed().cloned().collect();
        if failed.is_empty() {
            return;
        }
        let names: Vec<String> = failed.iter().map(|check| check.name.clone()).collect();
        let sha = checks.short_sha();
        self.worktree.pull.checks.reading = true;
        let read = cx.background_spawn(async move { read_failures(&client, &repo, failed) });
        self.worktree.pull.checks._fix = Some(cx.spawn(async move |this, cx| {
            let failures = read.await;
            this.update(cx, |this, cx| {
                this.fix_read(failures, &pull, &sha, names, auto, cx)
            })
            .ok();
        }));
        cx.notify();
    }

    fn fix_read(
        &mut self,
        failures: Result<Vec<Failure>, ApiError>,
        pull: &PullRequest,
        sha: &str,
        names: Vec<String>,
        auto: bool,
        cx: &mut Context<Self>,
    ) {
        self.worktree.pull.checks.reading = false;
        let failures = match failures {
            Ok(failures) => failures,
            Err(ApiError::SignedOut) => {
                // Nothing was asked of the agent: once signed in again, Auto-fix asks about
                // this head commit.
                self.worktree.pull.checks.auto.asked.remove(&pull.head_sha);
                cx.emit(AgentEvent::GitHubSignedOut);
                cx.notify();
                return;
            }
            Err(error) => {
                log::debug!("fix ci: {error}");
                cx.notify();
                return;
            }
        };
        let text = fix_message(glint_ui::locale(cx), pull.number, sha, &failures);
        let busy = self.session.thread().is_running() || self.messages_wait();
        if auto {
            // Something began meanwhile: Auto-fix looks again when it ends.
            if busy || self.auto_fix_waits().is_some() {
                if let Some(checks) = self.checks() {
                    let sha = checks.sha.clone();
                    self.worktree.pull.checks.auto.asked.remove(&sha);
                }
                cx.notify();
                return;
            }
            let entry = self.send_as_person(&text, cx);
            if let Some(entry) = entry.filter(|_| self.message_went(&text)) {
                self.worktree.pull.checks.auto.request = Some(AutoRequest {
                    entry,
                    names,
                    number: pull.number,
                    url: pull.html_url.clone(),
                    done: false,
                });
            }
        } else if busy {
            // The person sent something meanwhile: the request goes when that turn ends.
            self.worktree.pull.checks.queued = Some(text);
        } else {
            self.send_as_person(&text, cx);
        }
        cx.notify();
    }

    /// Sends `text` as the person's message, leaving what is attached in the field; the
    /// message's entry.
    fn send_as_person(&mut self, text: &str, cx: &mut Context<Self>) -> Option<EntryId> {
        let before = self.session.thread().entries().len();
        self.send_text(text, cx);
        self.session
            .thread()
            .entries()
            .iter()
            .skip(before.saturating_sub(1))
            .rev()
            .find(|entry| matches!(entry.kind, EntryKind::User { .. }))
            .map(|entry| entry.id)
    }

    // ----- Auto-fix -----

    /// Auto-Fix CI (the chat's row menu, `glint.agent.toggleAutoFix`): on or off for this chat;
    /// the choice is kept for the next chats.
    pub fn toggle_auto_fix(&mut self, cx: &mut Context<Self>) {
        // It acts on an open pull request, and is offered only then.
        if self.open_pull().is_none() {
            return;
        }
        let on = !self.worktree.pull.checks.auto.on;
        self.set_auto_fix(on, cx);
        cx.emit(AgentEvent::PullRequestAutoFixPicked { on });
    }

    fn set_auto_fix(&mut self, on: bool, cx: &mut Context<Self>) {
        let auto = &mut self.worktree.pull.checks.auto;
        auto.on = on;
        // Toggled: it acts again, also on a commit it asked about before.
        auto.act_again();
        auto.asked.clear();
        if !on {
            // Off while its turn runs: what the turn changes waits for the person's Push, as
            // Fix CI's does.
            auto.request = None;
        }
        self.keep_reading(cx);
        if on {
            self.read_pull_request(cx);
        }
        cx.notify();
    }

    /// Why Auto-fix waits now, if it does.
    fn auto_fix_waits(&self) -> Option<&'static str> {
        let checks = &self.worktree.pull.checks;
        if self.is_working() || self.messages_wait() {
            return Some("a turn runs");
        }
        if self.worktree.card.is_some() {
            return Some("a card is open");
        }
        if self.worktree.pull.running() || self.worktree_busy().is_some() || checks.merging {
            return Some("a push or a merge runs");
        }
        if checks.reading || checks.auto.request.is_some() || checks.queued.is_some() {
            return Some("a request is under way");
        }
        if !self.state_fresh() || self.worktree.pull.publish.is_none() {
            return Some("git is being read");
        }
        if !matches!(self.pull_place(), Some(super::PullPlace::View { .. })) {
            return Some("the pull request does not have everything");
        }
        None
    }

    /// At a read: with Auto-fix on and the checks of the head failed, the agent is asked,
    /// once per head commit, when nothing stands in the way; after three auto-fixed commits
    /// in a row failed again, it stops and says so.
    fn auto_fix_check(&mut self, cx: &mut Context<Self>) {
        if !self.worktree.pull.checks.auto.on {
            return;
        }
        let Some(pull) = self.open_pull().cloned() else {
            return;
        };
        let Some(checks) = self.current_checks().cloned() else {
            return;
        };
        let auto = &mut self.worktree.pull.checks.auto;
        match checks.sum() {
            Some(Sum::Passed) => {
                auto.act_again();
                return;
            }
            Some(Sum::Failed) => {}
            _ => return,
        }
        if auto.pushed.contains(&checks.sha) && auto.counted.insert(checks.sha.clone()) {
            auto.failed_again += 1;
            if auto.failed_again >= AUTO_FIX_TRIES && !auto.stopped {
                auto.stopped = true;
                let note = self.session.push_note(
                    Level::Info,
                    format!(
                        "Auto-fix stopped after {AUTO_FIX_TRIES} tries: the checks of #{} still fail.",
                        pull.number
                    ),
                );
                self.worktree.notes.insert(
                    note,
                    Note::PullRequest {
                        url: format!("{}/checks", pull.html_url),
                    },
                );
                self.sync(cx);
            }
        }
        let auto = &self.worktree.pull.checks.auto;
        if auto.stopped || auto.asked.contains(&checks.sha) {
            return;
        }
        if let Some(why) = self.auto_fix_waits() {
            log::debug!("auto-fix waits: {why}");
            return;
        }
        self.worktree.pull.checks.auto.asked.insert(checks.sha);
        self.start_fix(true, cx);
    }

    /// A turn ended: the person's waiting Fix CI request goes, and Auto-fix's turn has its
    /// fix committed and pushed.
    pub(super) fn checks_turn_ended(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.worktree.pull.checks.queued.take() {
            // Not from inside the turn's end (the chat's sync): the new turn must be seen
            // starting, or its end would be missed.
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                this.update(cx, |this, cx| {
                    this.send_as_person(&text, cx);
                })
                .ok();
            });
        }
        let Some(request) = self.worktree.pull.checks.auto.request.as_mut() else {
            return;
        };
        if request.done {
            return;
        }
        let Some(ended) = turn_end_after(self.session.thread().entries(), request.entry) else {
            return;
        };
        if ended == TurnEnded::Done {
            // Pushed once the read the turn's end starts says the pull request is still
            // open: one merged or closed meanwhile takes nothing (`auto_fix_after_turn`).
            request.done = true;
            return;
        }
        let request = request.clone();
        self.worktree.pull.checks.auto.request = None;
        let text = if ended == TurnEnded::Stopped {
            "Auto-fix pushed nothing: the turn was stopped."
        } else {
            "Auto-fix pushed nothing: the turn failed."
        };
        self.auto_fix_note(text, &request);
        // Shown with the chat's next sync, not from inside this one (the turn's end).
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            this.update(cx, |this, cx| this.sync(cx)).ok();
        });
    }

    /// The read after Auto-fix's turn: its changes are committed and pushed while Auto-fix
    /// is on (turned off, it has no request) and the pull request it fixed is open; else
    /// they wait for the person, and the thread says why.
    fn auto_fix_after_turn(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self
            .worktree
            .pull
            .checks
            .auto
            .request
            .clone()
            .filter(|request| request.done)
        else {
            return;
        };
        self.worktree.pull.checks.auto.request = None;
        let state = self
            .worktree
            .pull
            .found
            .as_ref()
            .filter(|pull| pull.number == request.number)
            .map(|pull| pull.state);
        let open = self
            .open_pull()
            .is_some_and(|pull| pull.number == request.number);
        if open {
            self.auto_fix_push(request, cx);
            return;
        }
        let why = match state {
            Some(PullState::Merged) => format!("#{} was merged", request.number),
            Some(PullState::Closed) => format!("#{} was closed", request.number),
            _ => format!("#{} is not open", request.number),
        };
        self.auto_fix_note(&format!("Auto-fix pushed nothing: {why}."), &request);
        self.sync(cx);
    }

    fn auto_fix_note(&mut self, text: &str, request: &AutoRequest) {
        let note = self.session.push_note(Level::Info, text.to_owned());
        self.worktree.notes.insert(
            note,
            Note::PullRequest {
                url: request.url.clone(),
            },
        );
    }

    /// Commits what Auto-fix's turn changed with "Fix CI: <names>" and pushes it, as Push to
    /// #N does.
    fn auto_fix_push(&mut self, request: AutoRequest, cx: &mut Context<Self>) {
        let Some(worktree) = self.worktree.worktree.clone() else {
            return;
        };
        let Some(remote) = self
            .worktree
            .pull
            .publish
            .as_ref()
            .and_then(|publish| publish.remote.clone())
        else {
            return;
        };
        let subject = fix_subject(&request.names);
        let git = self.worktree.options.git.clone();
        let since = worktree.base.commit.clone();
        let base = worktree.base.branch.clone();
        self.worktree.pull.set_running(true);
        let done = cx.background_spawn(async move {
            let repo = open_repo(&worktree.path, git)?;
            merge::commit_work(&repo, &subject).map_err(in_git_words)?;
            let count = publish::publish_state(&repo, &worktree.branch, base.as_deref(), &since)
                .map(|state| state.unpushed)
                .map_err(in_git_words)?;
            if count == 0 {
                return Ok(None);
            }
            push(&repo, &remote, &worktree.branch)?;
            let head = match repo.head() {
                Ok(Head::Branch { oid, .. }) | Ok(Head::Detached { oid }) => Some(oid),
                _ => None,
            };
            Ok(Some((count, head)))
        });
        self.worktree.pull.set_job(cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| this.auto_fix_pushed(done, request, cx))
                .ok();
        }));
        cx.notify();
    }

    fn auto_fix_pushed(
        &mut self,
        done: anyhow::Result<Option<(u32, Option<String>)>>,
        request: AutoRequest,
        cx: &mut Context<Self>,
    ) {
        self.worktree.pull.set_running(false);
        match done {
            Ok(Some((count, head))) => {
                let note = self.session.push_note(
                    Level::Info,
                    format!(
                        "Pushed {count} commit{} to #{} (Auto-fix)",
                        if count == 1 { "" } else { "s" },
                        request.number
                    ),
                );
                self.worktree.notes.insert(
                    note,
                    Note::PullRequest {
                        url: request.url.clone(),
                    },
                );
                self.worktree.pull.checks.auto.pushed.extend(head);
            }
            Ok(None) => {
                let text = format!(
                    "Auto-fix pushed nothing: {} changed no files.",
                    self.session.agent().product()
                );
                self.auto_fix_note(&text, &request);
            }
            Err(words) => {
                let note = self
                    .session
                    .push_note(Level::Error, format!("Auto-fix could not push: {words}"));
                self.worktree.notes.insert(note, Note::Failed);
            }
        }
        self.sync(cx);
        self.read_worktree_state(cx);
        self.read_pull_request(cx);
        cx.notify();
    }

    /// The person pushed to the pull request: Auto-fix may act again.
    pub(super) fn checks_person_pushed(&mut self) {
        self.worktree.pull.checks.auto.act_again();
    }

    // ----- merging -----

    /// Whether a merge is asked of GitHub now.
    pub(super) fn merging_now(&self) -> bool {
        self.worktree.pull.checks.merging
    }

    /// The methods the repository allows, in GitHub's order (all three until it is read).
    fn merge_methods(&self) -> Vec<MergeMethod> {
        self.worktree
            .pull
            .checks
            .methods
            .clone()
            .filter(|methods| !methods.is_empty())
            .unwrap_or_else(|| MergeMethod::ALL.to_vec())
    }

    /// The card's method: the one picked on it, else the setting's, else the first the
    /// repository allows.
    fn card_method(&self, card: &MergeCard) -> MergeMethod {
        let methods = self.merge_methods();
        card.picked
            .filter(|method| methods.contains(method))
            .or_else(|| {
                Some(self.worktree.pull.checks.method).filter(|method| methods.contains(method))
            })
            .or_else(|| methods.first().copied())
            .unwrap_or_default()
    }

    /// The merge card's methods and the one it shows, while it is open.
    pub fn merge_card_methods(&self) -> Option<(Vec<MergeMethod>, MergeMethod)> {
        let Some(Card::MergePullRequest(card)) = &self.worktree.card else {
            return None;
        };
        Some((self.merge_methods(), self.card_method(card)))
    }

    /// Picks the card's method.
    pub fn pick_merge_method(&mut self, method: MergeMethod, cx: &mut Context<Self>) {
        if let Some(Card::MergePullRequest(card)) = &mut self.worktree.card {
            card.picked = Some(method);
            cx.notify();
        }
    }

    /// Opens the merge card (the chat's row menu, `glint.agent.mergePullRequest`), while the
    /// pull request is open.
    pub fn open_merge_pull_request(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.open_pull().cloned() else {
            return;
        };
        if let Some(Card::MergePullRequest(card)) = &self.worktree.card
            && card.number == pull.number
        {
            cx.notify();
            return;
        }
        self.worktree.card = Some(Card::MergePullRequest(Box::new(MergeCard {
            number: pull.number,
            picked: None,
        })));
        self.read_worktree_state(cx);
        self.check_access(cx);
        self.read_pull_request(cx);
        cx.notify();
    }

    /// Whether GitHub can merge the pull request now: its checks passed or there are none,
    /// and GitHub says it can.
    fn can_merge_now(&self) -> bool {
        let Some(checks) = self.current_checks() else {
            return false;
        };
        if !matches!(checks.sum(), None | Some(Sum::Passed)) {
            return false;
        }
        self.current_details().is_some_and(|details| {
            details.mergeable == Some(true)
                && !matches!(
                    details.mergeable_state.as_str(),
                    "dirty" | "blocked" | "draft"
                )
        })
    }

    /// What stands in the way of the card's merge, the first that holds.
    fn merge_blocker(&self, card: &MergeCard) -> Option<Blocker> {
        let pull = &self.worktree.pull;
        let blocker = |text: String, fix: Option<MergeFix>| Some(Blocker { text, fix });
        if pull.github.client.is_none() {
            return blocker(
                format!("Sign in to GitHub to merge #{}.", card.number),
                Some(MergeFix::SignIn),
            );
        }
        if let Some(repo) = self.pull_repo() {
            let (role, scopes) = match pull.access() {
                Some((role, scopes)) => (role.as_ref(), scopes.as_deref()),
                None => (None, None),
            };
            if let Some(reason) = read_only(role, scopes, pull.checks.merge_refused) {
                let fix = match reason.remedy() {
                    Remedy::None => None,
                    Remedy::SignIn => Some(MergeFix::SignIn),
                    Remedy::TokenSettings => Some(MergeFix::TokenSettings),
                };
                return blocker(reason.merge_sentence(&repo, pull.github.cli), fix);
            }
        }
        let found = self.open_pull()?;
        if found.state == PullState::Draft {
            return blocker(
                format!(
                    "#{} is a draft. Mark it ready for review on GitHub first.",
                    found.number
                ),
                Some(MergeFix::ViewOnGitHub),
            );
        }
        if self
            .current_details()
            .is_some_and(|details| details.mergeable_state == "dirty")
        {
            return blocker(
                format!("#{} has conflicts with {}.", found.number, found.base),
                Some(MergeFix::ViewOnGitHub),
            );
        }
        if self.has_to_push() {
            return blocker(
                format!(
                    "Push to #{} first: the merge takes what GitHub has.",
                    found.number
                ),
                Some(MergeFix::Push(found.number)),
            );
        }
        None
    }

    /// The merge card as text: its title, its lines (the repository, the checks, the
    /// method, what stands in the way) and its buttons.
    pub(super) fn merge_card_text(&self, card: &MergeCard) -> WorktreeCardText {
        let parts = self.merge_card_parts(card);
        let lines = parts
            .repo
            .into_iter()
            .chain(parts.checks)
            .chain([format!("Method: {}", parts.method.words())])
            .chain(parts.blocker.map(|blocker| blocker.text))
            .collect();
        WorktreeCardText {
            title: parts.title,
            lines,
            buttons: parts.buttons,
        }
    }

    /// What the merge card says, each line by what it is: the text and the drawn card
    /// read the same.
    fn merge_card_parts(&self, card: &MergeCard) -> MergeCardParts {
        let pull = self
            .worktree
            .pull
            .found
            .as_ref()
            .filter(|pull| pull.number == card.number);
        let base = pull
            .map(|pull| pull.base.clone())
            .or_else(|| {
                self.worktree
                    .worktree
                    .as_ref()
                    .map(|worktree| worktree.base_label())
            })
            .unwrap_or_default();
        let now = self.can_merge_now();
        let title = if now {
            format!("Merge #{} into {base}", card.number)
        } else {
            format!("Merge #{} into {base} when its checks pass", card.number)
        };
        let checks = self.current_checks();
        // Signed out, nothing is read: the card says what to do instead.
        let checks_line = self
            .worktree
            .pull
            .github
            .client
            .is_some()
            .then(|| match checks {
                Some(checks) => checks.line(),
                None => "Reading the checks…".to_owned(),
            });
        let blocker = self.merge_blocker(card);
        let mut buttons = Vec::new();
        match &blocker {
            Some(blocker) => {
                buttons.extend(blocker.fix.map(MergeFix::label));
            }
            None if self.merging_now() => buttons.push("Merging… (dimmed)".to_owned()),
            None if checks.is_none() => buttons.push("Merge When Ready (dimmed)".to_owned()),
            None if now => buttons.push("Merge".to_owned()),
            None => {
                buttons.push("Merge When Ready".to_owned());
                if checks
                    .and_then(Checks::sum)
                    .is_some_and(|sum| sum != Sum::Passed)
                {
                    buttons.push("Merge Now".to_owned());
                }
            }
        }
        buttons.push("Cancel".to_owned());
        MergeCardParts {
            title,
            repo: self.pull_repo().map(|repo| repo.to_string()),
            checks: checks_line,
            method: self.card_method(card),
            blocker,
            buttons,
        }
    }

    /// The card's Merge When Ready: Glint merges the pull request when its checks pass,
    /// while it is open.
    pub fn merge_when_ready(&mut self, cx: &mut Context<Self>) {
        let Some(Card::MergePullRequest(card)) = &self.worktree.card else {
            return;
        };
        if self.merge_blocker(card).is_some() || self.merging_now() {
            return;
        }
        let Some(pull) = self.open_pull().cloned() else {
            return;
        };
        let method = self.card_method(card);
        self.keep_method(method, cx);
        self.worktree.card = None;
        self.worktree.pull.checks.waiting = Some(MergeWait {
            number: pull.number,
            method,
        });
        let note = self.session.push_note(
            Level::Info,
            format!("Auto-merge is on for #{}.", pull.number),
        );
        self.worktree
            .notes
            .insert(note, Note::PullRequest { url: pull.html_url });
        self.sync(cx);
        self.keep_reading(cx);
        self.read_pull_request(cx);
        cx.notify();
    }

    /// The card's Merge and Merge Now: the pull request is merged at once.
    pub fn merge_pull_request_now(&mut self, cx: &mut Context<Self>) {
        let Some(Card::MergePullRequest(card)) = &self.worktree.card else {
            return;
        };
        if self.merge_blocker(card).is_some() || self.merging_now() {
            return;
        }
        let Some(pull) = self.open_pull().cloned() else {
            return;
        };
        let method = self.card_method(card);
        self.keep_method(method, cx);
        self.start_merge(
            MergeWait {
                number: pull.number,
                method,
            },
            pull.head_sha,
            cx,
        );
    }

    /// The card's buttons keep its method for the next card.
    fn keep_method(&mut self, method: MergeMethod, cx: &mut Context<Self>) {
        self.worktree.pull.checks.method = method;
        cx.emit(AgentEvent::PullRequestMergeMethodPicked { method });
    }

    /// Cancel Auto-Merge (the chat's row menu, `glint.agent.cancelAutoMerge`).
    pub fn cancel_auto_merge(&mut self, cx: &mut Context<Self>) {
        let Some(wait) = self.worktree.pull.checks.waiting.take() else {
            return;
        };
        let url = self
            .worktree
            .pull
            .found
            .as_ref()
            .map(|pull| pull.html_url.clone())
            .unwrap_or_default();
        let note = self.session.push_note(
            Level::Info,
            format!("Auto-merge of #{} is off.", wait.number),
        );
        self.worktree.notes.insert(note, Note::PullRequest { url });
        self.sync(cx);
        self.keep_reading(cx);
        cx.notify();
    }

    /// A waiting merge kept with the chat's state comes back (a restart): it waits again.
    pub(super) fn restore_auto_merge(&mut self, wait: MergeWait, cx: &mut Context<Self>) {
        self.worktree.pull.checks.waiting = Some(wait);
        self.keep_reading(cx);
        self.read_pull_request(cx);
    }

    /// At a read where a merge waits: a pull request merged or closed elsewhere ends it;
    /// checks that passed on the head, with GitHub saying it can merge, merge it.
    fn merge_check(&mut self, cx: &mut Context<Self>) {
        let Some(wait) = self.worktree.pull.checks.waiting else {
            return;
        };
        let Some(pull) = self.worktree.pull.found.clone() else {
            return;
        };
        if pull.number != wait.number || !pull.state.is_open() {
            // Merged or closed elsewhere, or another pull request of the branch: the bar
            // shows what there is.
            self.worktree.pull.checks.waiting = None;
            return;
        }
        if self.merging_now() || pull.state == PullState::Draft {
            return;
        }
        let Some(checks) = self.current_checks() else {
            return;
        };
        if checks.sum() != Some(Sum::Passed) {
            return;
        }
        let sha = checks.sha.clone();
        let mergeable = self.current_details().is_some_and(|details| {
            details.mergeable == Some(true)
                && !matches!(
                    details.mergeable_state.as_str(),
                    "dirty" | "blocked" | "draft"
                )
        });
        if mergeable {
            self.start_merge(wait, sha, cx);
        }
    }

    /// Asks GitHub to merge the pull request with `sha` as its head.
    fn start_merge(&mut self, wait: MergeWait, sha: String, cx: &mut Context<Self>) {
        let (Some(client), Some(repo)) =
            (self.worktree.pull.github.client.clone(), self.pull_repo())
        else {
            return;
        };
        self.worktree.pull.checks.merging = true;
        let ask_repo = repo.clone();
        let merged = cx.background_spawn(async move {
            client.merge_pull_request(&ask_repo, wait.number, wait.method, &sha)
        });
        self.worktree.pull.checks._merge = Some(cx.spawn(async move |this, cx| {
            let merged = merged.await;
            this.update(cx, |this, cx| this.pull_merge_done(merged, wait, &repo, cx))
                .ok();
        }));
        cx.notify();
    }

    fn pull_merge_done(
        &mut self,
        merged: Result<String, MergeError>,
        wait: MergeWait,
        repo: &Repo,
        cx: &mut Context<Self>,
    ) {
        self.worktree.pull.checks.merging = false;
        let waiting = self.worktree.pull.checks.waiting == Some(wait);
        let pull = self
            .worktree
            .pull
            .found
            .clone()
            .filter(|pull| pull.number == wait.number);
        let base = pull
            .as_ref()
            .map(|pull| pull.base.clone())
            .unwrap_or_default();
        let url = pull
            .as_ref()
            .map(|pull| pull.html_url.clone())
            .unwrap_or_default();
        let card_open = matches!(&self.worktree.card, Some(Card::MergePullRequest(card)) if card.number == wait.number);
        let refused = |this: &mut Self, words: String| {
            if this.worktree.pull.checks.waiting == Some(wait) {
                this.worktree.pull.checks.waiting = None;
            }
            if card_open {
                this.worktree.card = None;
            }
            let note = this.session.push_note(
                Level::Error,
                format!("Glint could not merge #{}: {words}", wait.number),
            );
            this.worktree.notes.insert(note, Note::Failed);
        };
        match merged {
            Ok(commit) => {
                if waiting {
                    self.worktree.pull.checks.waiting = None;
                }
                if card_open {
                    self.worktree.card = None;
                }
                let note = self.session.push_note(
                    Level::Info,
                    format!(
                        "Merged pull request #{} into {base} · {}",
                        wait.number,
                        short_id(&commit)
                    ),
                );
                self.worktree.notes.insert(note, Note::PullRequest { url });
                self.sync(cx);
                self.read_pull_request(cx);
            }
            // The head moved since its checks were read: a waiting merge waits for the new
            // head's checks, read at the next read. Not at once: a read that still names the
            // old head would ask again, and again.
            Err(MergeError::HeadChanged) if waiting => log::debug!("merge: the head moved"),
            // GitHub refused the sign-in: the app signs out; a waiting merge waits.
            Err(MergeError::Api(ApiError::SignedOut)) => {
                if card_open {
                    self.worktree.card = None;
                }
                cx.emit(AgentEvent::GitHubSignedOut);
            }
            // The network or the limit: a waiting merge tries again at the next read.
            Err(MergeError::Api(error @ (ApiError::Network(_) | ApiError::Limited { .. })))
                if waiting =>
            {
                log::debug!("merge: {error}");
            }
            Err(MergeError::Api(ApiError::CannotWrite)) => {
                self.worktree.pull.checks.merge_refused = true;
                let words = ReadOnly::Token.merge_sentence(repo, self.worktree.pull.github.cli);
                refused(self, words);
                self.sync(cx);
            }
            Err(MergeError::Api(error @ (ApiError::NoAccess | ApiError::Moved))) => {
                refused(self, error.describe(repo));
                self.sync(cx);
            }
            Err(error) => {
                refused(self, error.to_string());
                self.sync(cx);
            }
        }
        self.keep_reading(cx);
        cx.notify();
    }

    /// The card's Sign In, Token Settings, View on GitHub and Push to #N.
    fn merge_fix(&mut self, fix: MergeFix, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        match fix {
            MergeFix::SignIn => self.sign_in_to_github(cx),
            MergeFix::TokenSettings => cx.open_url(TOKEN_SETTINGS_URL),
            MergeFix::ViewOnGitHub => self.view_pull_request(cx),
            MergeFix::Push(_) => self.open_push_form(window, cx),
        }
    }

    /// Opens the pull request's checks on GitHub (a click on the bar's icon).
    pub fn view_checks(&mut self, cx: &mut Context<Self>) {
        if let Some(pull) = self.open_pull() {
            cx.open_url(&format!("{}/checks", pull.html_url));
        }
    }

    // ----- drawing -----

    /// The bar's checks icon, after "#42", and "Auto-merge" while one waits. Each with the
    /// width it takes, for the bar's [`glint_ui::FitRow`].
    pub(super) fn render_checks_state(
        &self,
        cx: &mut Context<Self>,
    ) -> Vec<(AnyElement, gpui_kit::Pixels)> {
        let t = glint_theme::theme(cx).clone();
        let mut shown = Vec::new();
        if let Some(chip) = self.chip_checks() {
            let (name, color) = glint_tools::actions::outcome_style(chip.sum.outcome(), &t);
            let lines = chip.tooltip;
            shown.push((
                // Kit's ghost button; the checks' lines go in a tooltip of their own, one
                // line each, which a kit button's single-line tooltip cannot hold.
                div()
                    .id("agent-worktree-checks")
                    .debug_selector(|| "agent-worktree-checks".into())
                    .flex_none()
                    .child(
                        Button::new("agent-worktree-checks-button")
                            .ghost()
                            .xsmall()
                            .p_0()
                            .child(icon(name, px(12.), color))
                            .on_click(cx.listener(|this, _, _, cx| this.view_checks(cx))),
                    )
                    .tip(move |_, _| {
                        let lines = lines.clone();
                        glint_ui::tooltip_element(move |_, _| {
                            div().flex().flex_col().children(
                                lines
                                    .iter()
                                    .map(|line| div().child(SharedString::from(line.clone()))),
                            )
                        })
                    })
                    .into_any_element(),
                // A ghost xsmall button with no padding around a 12px icon.
                px(20.),
            ));
        }
        if let Some(line) = self.auto_merge_line() {
            shown.push((
                div()
                    .id("agent-worktree-auto-merge")
                    .debug_selector(|| "agent-worktree-auto-merge".into())
                    .flex_none()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child("Auto-merge")
                    .tip(move |_, _| glint_ui::tooltip(line.clone()))
                    .into_any_element(),
                // "Auto-merge" at the bar's 11px.
                px(62.),
            ));
        }
        shown
    }

    /// Fix CI in the bar, after the pull request's place, while the checks failed.
    pub(super) fn fix_ci_action(&self, cx: &mut Context<Self>) -> Option<glint_ui::RowAction> {
        let fix = self.fix_ci()?;
        let this = cx.entity().downgrade();
        Some(
            glint_ui::RowAction::new(
                "agent-worktree-fix-ci",
                IconName::Wrench,
                "Fix CI",
                move |_, _, cx| {
                    this.update(cx, |this, cx| this.fix_checks(cx)).ok();
                },
            )
            .loading(fix.reading)
            .disabled_because(fix.dimmed),
        )
    }

    /// The merge card above the field.
    pub(super) fn render_merge_card(&self, card: &MergeCard, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let parts = self.merge_card_parts(card);
        let blocker = parts.blocker.clone();
        let tint = if blocker.is_some() {
            t.status.warning
        } else {
            t.accent.primary
        };
        let label = |words: String| {
            div()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(SharedString::from(words))
        };
        let mut body = glint_ui::Card::new("agent-merge-pull-request-card")
            .debug_selector(|| "agent-worktree-card".into())
            .tinted(tint)
            .title(icon(IconName::GitMerge, px(14.), tint), parts.title.clone());
        // The repository and the checks, as the lines begin; then the method's menu.
        if let Some(repo) = parts.repo.clone() {
            body = body.child(label(repo));
        }
        if let Some(checks) = parts.checks.clone() {
            body = body.child(label(checks).debug_selector(|| "agent-merge-card-checks".into()));
        }
        let methods = self.merge_methods();
        let picked = parts.method;
        let this = cx.entity().downgrade();
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(label("Method".to_owned()))
                .child(
                    div()
                        .debug_selector(|| "agent-merge-method".into())
                        .min_w_0()
                        .child(
                            Button::new("agent-merge-method")
                                .outline()
                                .small()
                                .label(picked.words())
                                .dropdown_caret(true)
                                .dropdown_menu_with_anchor(
                                    gpui_kit::Anchor::TopLeft,
                                    move |mut menu, _, _| {
                                        for method in methods.clone() {
                                            let this = this.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(method.words())
                                                    .checked(method == picked)
                                                    .on_click(move |_, _, cx| {
                                                        this.update(cx, |this, cx| {
                                                            this.pick_merge_method(method, cx)
                                                        })
                                                        .ok();
                                                    }),
                                            );
                                        }
                                        menu
                                    },
                                ),
                        ),
                ),
        );
        // What stands in the way, after the method's line.
        if let Some(blocker) = &blocker {
            body = body.child(
                div()
                    .debug_selector(|| "agent-merge-card-blocker".into())
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.secondary)
                    .child(SharedString::from(blocker.text.clone())),
            );
        }
        let dimmed_reason = if self.merging_now() {
            Some("Merging…".to_owned())
        } else {
            Some("Reading the checks…".to_owned())
        };
        let mut buttons = div().flex().flex_wrap().items_center().gap(px(6.));
        for (index, label) in parts.buttons.iter().enumerate() {
            let dimmed = label.ends_with(" (dimmed)");
            let label = label.trim_end_matches(" (dimmed)").to_owned();
            let id = SharedString::from(format!("agent-merge-pull-request-card-{index}"));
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
            let fix = blocker.as_ref().and_then(|blocker| blocker.fix);
            let action = label;
            button = button.on_click(cx.listener(
                move |this, _, window, cx| match action.as_str() {
                    "Merge When Ready" => this.merge_when_ready(cx),
                    "Merge" | "Merge Now" => this.merge_pull_request_now(cx),
                    "Cancel" => this.cancel_worktree_card(cx),
                    _ => {
                        if let Some(fix) = fix {
                            this.merge_fix(fix, window, cx);
                        }
                    }
                },
            ));
            buttons = buttons.child(button);
        }
        body.child(buttons).into_any_element()
    }
}

/// The checks' read for the app's tests: a bare `Checks` sum without GitHub.
#[cfg(test)]
mod tests {
    use glint_github::CheckState;
    use glint_github::fake::{Reply, Server, answers};

    use super::*;

    fn check(name: &str, state: CheckState, source: CheckSource) -> Check {
        Check {
            name: name.to_owned(),
            state,
            url: format!("https://checks.example.com/{name}"),
            source,
        }
    }

    /// The agent is told of each check that failed, in the interface's language. Of the first three
    /// Actions jobs it gets the last 100 lines of each failed step's log, or why there are none. Of
    /// the others it gets what they say themselves and their page.
    #[test]
    fn the_request_holds_the_failures() {
        let server = Server::github();
        let token = glint_github::Token::new("a-token").expect("a token");
        let client = Client::with_api(server.url(), token);
        let repo = Repo {
            owner: answers::OWNER.into(),
            name: answers::REPO.into(),
        };
        let jobs: serde_json::Value = serde_json::from_str(answers::JOBS).expect("the jobs");
        // An Actions job whose step "Run cargo test --workspace" failed, unless `changed`.
        let job = |id: u64, name: &str, log: Reply, changed: fn(&mut serde_json::Value)| {
            let mut job = jobs["jobs"][1].clone();
            job["id"] = id.into();
            changed(&mut job);
            server.route(&answers::job_path(id), Reply::json(200, &job.to_string()));
            server.route(&answers::log_path(id), log);
            let source = CheckSource::Actions { run: 9001, job: id };
            check(name, CheckState::Failed, source)
        };
        let lines = |of: std::ops::RangeInclusive<usize>, each: &str| -> String {
            of.map(|line| format!("{each} {line}\n")).collect()
        };
        let log = lines(1..=150, "2026-11-29T10:00:20.0000000Z failure");
        let fence = "2026-11-29T10:00:20.0000000Z ```\n2026-11-29T10:00:21.0000000Z `x`\n";
        let app = CheckSource::App {
            title: "40 lines are too long".into(),
            summary: lines(1..=40, "too long:"),
        };
        let status = CheckSource::Status {
            description: "It could not be deployed".into(),
        };
        let failed = vec![
            job(1, "linux", Reply::text(200, &log), |_| {}),
            job(2, "macos", Reply::text(200, fence), |_| {}),
            job(3, "windows", Reply::text(410, "Gone"), |_| {}),
            job(4, "android", Reply::text(200, &log), |_| {}),
            check("Lint", CheckState::Failed, app),
            check("deploy", CheckState::Failed, status),
        ];
        let failures = read_failures(&client, &repo, failed).expect("the failures");
        let text = fix_message(Locale::En, 42, "a1b2c3d", &failures);
        let expected = format!(
            "The checks of pull request #42 failed on a1b2c3d: linux, macos, windows, android, \
             Lint, deploy. Find the cause and fix it in this worktree. Do not push: Glint pushes \
             the fix.\n\n\
             ### linux\n\nRun cargo test --workspace:\n```\n{}```\n\n\
             ### macos\n\nRun cargo test --workspace:\n````\n```\n`x`\n````\n\n\
             ### windows\nIts log could not be read: GitHub has no log for this job any more (logs \
             are kept for a limited time).\nhttps://checks.example.com/windows\n\n\
             ### android\nhttps://checks.example.com/android\n\n\
             ### Lint\n40 lines are too long\n\n{}\nhttps://checks.example.com/Lint\n\n\
             ### deploy\nIt could not be deployed\nhttps://checks.example.com/deploy",
            lines(51..=150, "failure"),
            lines(1..=30, "too long:"),
        );
        assert_eq!(text, expected);
        let read = server.requests_to("GET", &answers::log_path(4));
        assert!(read.is_empty(), "the log of the fourth job");

        let failed = vec![
            job(5, "build", Reply::text(200, &log), |job| {
                job["status"] = "in_progress".into()
            }),
            job(6, "docs", Reply::text(200, ""), |job| {
                job["steps"] = serde_json::json!([])
            }),
        ];
        let failures = read_failures(&client, &repo, failed).expect("the failures");
        let text = fix_message(Locale::Ru, 42, "a1b2c3d", &failures);
        let expected = "Проверки pull request #42 не прошли на a1b2c3d: build, docs. Найди причину \
                        и исправь её в этом рабочем дереве. Не делай push: Glint отправит \
                        исправление сам.\n\n### build\n\
                        Его лог прочитать не удалось: задание ещё выполняется.\n\
                        https://checks.example.com/build\n\n### docs\n\
                        Его лог прочитать не удалось: в нём нет строк.\n\
                        https://checks.example.com/docs";
        assert_eq!(text, expected);
    }

    /// Auto-fix asks once about a commit whose checks failed. When three commits of its own in a
    /// row failed again it says so and stops, until checks pass.
    #[gpui_kit::test]
    fn auto_fix_stops_after_three_tries_in_a_row(cx: &mut gpui_kit::TestAppContext) {
        use CheckState::{Failed, Passed};

        // The view looks for the agents' programs on a thread of its own, which wakes its tasks.
        cx.executor().allow_parking();
        let (_, chat) = glint_tools::test_support::views::open(cx, |window, cx| {
            AgentView::new(None, "/nonexistent/claude", window, cx)
        });
        chat.update(cx, |chat, _| {
            chat.worktree.worktree = Some(super::super::worktree::WorktreeInfo {
                project: "/project".into(),
                path: "/worktree".into(),
                cwd: "/worktree".into(),
                branch: "glint/fix".into(),
                base: merge::MergeBase {
                    branch: Some("main".into()),
                    commit: "c0ffee".into(),
                },
                made_by_glint: true,
            });
            chat.worktree.pull.publish = Some(Default::default());
            chat.worktree.pull.checks.auto.on = true;
        });
        // The checks of each commit, whether Auto-fix pushed it, and whether it asks the agent.
        #[rustfmt::skip]
        let reads = [
            ("one", true, Failed, true),
            // Read again, it is the same commit.
            ("one", true, Failed, false),
            ("two", true, Failed, true),
            ("good", true, Passed, false),
            ("three", true, Failed, true),
            ("a commit of the person", false, Failed, true),
            ("four", true, Failed, true),
            ("five", true, Failed, false),
            ("six", true, Failed, false),
            ("good again", true, Passed, false),
            ("seven", true, Failed, true),
        ];
        for (sha, its_own, state, asks) in reads {
            let asked = chat.update(cx, |chat, cx| {
                let revision = chat.session.thread().revision();
                let pull = &mut chat.worktree.pull;
                pull.found = Some(PullRequest {
                    number: 42,
                    title: "Keep the caret solid".into(),
                    html_url: "https://github.com/glinthq/glint/pull/42".into(),
                    state: PullState::Open,
                    head_sha: sha.into(),
                    base: "main".into(),
                });
                let status = CheckSource::Status {
                    description: String::new(),
                };
                let checks = Checks {
                    sha: sha.into(),
                    checks: vec![check("build", state, status)],
                    actions_only: false,
                    no_statuses: false,
                };
                pull.checks.found = Some((42, checks));
                pull.checks.state_read_ends(Some(revision));
                if its_own {
                    pull.checks.auto.pushed.insert(sha.into());
                }
                let before = pull.checks.auto.asked.len();
                chat.auto_fix_check(cx);
                chat.worktree.pull.checks.auto.asked.len() > before
            });
            assert_eq!(asked, asks, "{sha}");
        }
        let notes = chat.read_with(cx, |chat, _| {
            let entries = chat.session.thread().entries().iter();
            let notes = entries.filter_map(|entry| match &entry.kind {
                EntryKind::Notice { text, .. } => Some(text.clone()),
                _ => None,
            });
            notes.collect::<Vec<_>>()
        });
        let stopped = "Auto-fix stopped after 3 tries: the checks of #42 still fail.";
        assert_eq!(notes, [stopped]);
    }

    #[test]
    fn the_subject_is_cut_at_72_characters() {
        assert_eq!(fix_subject(&["Lint".to_owned()]), "Fix CI: Lint".to_owned());
        let long: Vec<String> = (0..10).map(|i| format!("test (platform-{i})")).collect();
        let subject = fix_subject(&long);
        assert_eq!(subject.chars().count(), 72, "{subject}");
        assert!(subject.ends_with('…'));
    }
}

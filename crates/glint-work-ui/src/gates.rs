//! The loop's two gates in the task panel and the queue on the cards.
//!
//! - **Gate 1**, approve the plan: a task whose plan agent set `ready: true` waits on the Next
//!   step card with Approve, Open Spec and Back to Research ([`plan_gate_text`]).
//! - **Review**: a task in review shows its pull request, its checks, the agent's findings
//!   and the card "Ready to merge" with one sentence of what is left, then Merge into main
//!   and Send Back to the Agent ([`review_part`]).
//! - **The queue**: what the runner says of a task that waits, stopped or failed
//!   ([`RunNote`]), which a card's footer shows.
//!
//! The host works out [`RunNote`]s and [`ReviewData`] and hands them in with the snapshot.
//! A card's words for a [`RunNote`] are [`crate::turn`]'s; this module words the rest, and [`crate::panel`]
//! draws it.

use glint_l10n::{Locale, tr};
use glint_tasks::Stage;
use glint_tasks::runner::Wait;

use super::{TaskChecks, TaskEntry};

/// What the runner says of a task on its card, after what the task needs and its running
/// agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunNote {
    /// It would start, but waits: why.
    Queued(Wait),
    /// Stop Task stopped it: the runner leaves it alone until Start Task.
    Stopped,
    /// Taking it failed: why, in red. Its autostart was turned off.
    Failed(String),
    /// The reviewer sent it back to its builder this many times.
    SentBack(u32),
    /// The reviewer sent it back as many times as `glint.work.reviewRounds` allows: it waits for
    /// the owner.
    OutOfRounds(u32),
    /// Its machine does not answer: the runner tries again every minute. The machine's name.
    WaitingFor(String),
    /// The task is on this machine, which does not answer: what is shown is as of `as_of`, the last
    /// time the two were brought together ("14:20").
    NoAnswer {
        /// The machine's name.
        machine: String,
        /// When; `None` when they never were.
        as_of: Option<std::time::SystemTime>,
    },
    /// It is on another machine that answers, and what happened there cannot be brought here.
    NotRead {
        /// The machine's name.
        machine: String,
        /// Why.
        why: String,
        /// When the task and its copy there were last brought together.
        as_of: Option<std::time::SystemTime>,
    },
    /// It runs only on this machine, or cannot run on the one it names, and why.
    HereOnly(String),
    /// Auto would send it to this machine, which is busy or in use: its name.
    Busy(String),
}

/// What a card and the panel say of a task shown as it was last seen on its machine: "Home PC does
/// not answer · as of 14:20", or why it cannot be read.
pub fn no_answer(note: &RunNote, locale: Locale) -> Option<String> {
    let (words, as_of) = match note {
        RunNote::NoAnswer { machine, as_of } => (
            tr!(locale, "{machine} does not answer", machine = machine),
            as_of,
        ),
        RunNote::NotRead {
            machine,
            why,
            as_of,
        } => (
            tr!(
                locale,
                "What happened on {machine} cannot be read: {why}",
                machine = machine,
                why = why
            ),
            as_of,
        ),
        _ => return None,
    };
    Some(match as_of {
        Some(at) => format!(
            "{words} · {}",
            tr!(
                locale,
                "as of {time}",
                time = super::age::when(*at, std::time::SystemTime::now(), locale)
            )
        ),
        None => words,
    })
}

/// Where a failed step's fixer stands, beside the task's `RunNote::Failed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixNote {
    /// No fixer works on it: Fix… on the task opens one (`glint.work.fixer: ask`, or a
    /// failure from before this Glint started).
    Offered(Box<glint_tasks::fix::Failure>),
    /// Its fixer chat works on it.
    Fixing(Box<glint_tasks::fix::Failure>),
    /// Its fixer stopped without a retry, or used its rounds.
    CouldntFix(Box<glint_tasks::fix::Failure>),
    /// Its fixer waits for the person (a permission, a question): the agent's name.
    Asks(Box<glint_tasks::fix::Failure>, String),
}

/// Where a step failed, in `locale`: "clone on Home PC".
pub fn fix_where(failure: &glint_tasks::fix::Failure, locale: Locale) -> String {
    let step = failure.step.id();
    if failure.machine_name.is_empty() && (failure.machine == "local" || failure.machine.is_empty())
    {
        return match glint_platform::Platform::native() {
            glint_platform::Platform::Mac => tr!(locale, "{step} on this Mac", step = step),
            glint_platform::Platform::Windows => tr!(locale, "{step} on this PC", step = step),
            glint_platform::Platform::Linux => {
                tr!(locale, "{step} on this computer", step = step)
            }
        };
    }
    tr!(
        locale,
        "{step} on {machine}",
        step = failure.step.id(),
        machine = failure.machine_shown()
    )
}

/// A failure's line on a card, in `locale`: "clone on Home PC: Host key verification failed." A
/// failure an earlier version wrote is its own sentence.
pub fn fix_summary(failure: &glint_tasks::fix::Failure, locale: Locale) -> String {
    if failure.step == glint_tasks::fix::Step::Unknown {
        return failure.first_line().to_owned();
    }
    format!("{}: {}", fix_where(failure, locale), failure.first_line())
}

impl FixNote {
    /// The failure it is about.
    pub fn failure(&self) -> &glint_tasks::fix::Failure {
        match self {
            FixNote::Offered(failure)
            | FixNote::Fixing(failure)
            | FixNote::CouldntFix(failure)
            | FixNote::Asks(failure, _) => failure,
        }
    }

    /// The words on a card, in `locale`: what failed, "fixing clone on Home PC" or
    /// "couldn't fix clone on Home PC".
    pub fn text(&self, locale: Locale) -> String {
        match self {
            FixNote::Offered(failure) => fix_summary(failure, locale),
            FixNote::Fixing(failure) | FixNote::Asks(failure, _) => {
                tr!(locale, "fixing {step}", step = fix_where(failure, locale))
            }
            FixNote::CouldntFix(failure) => {
                tr!(
                    locale,
                    "couldn't fix {step}",
                    step = fix_where(failure, locale)
                )
            }
        }
    }
}

/// The plan gate card's sentence.
pub fn plan_gate_text(agent: &str, locale: Locale) -> String {
    tr!(
        locale,
        "Once you approve, the task joins the queue in In Progress and {agent} starts it in its worktree as soon as there is room.",
        agent = agent
    )
}

/// A task's pull request, as the review shows it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PullRequestInfo {
    /// Its number.
    pub number: u64,
    /// Its page.
    pub url: String,
    /// Open, a draft, merged or closed.
    pub state: PullRequestState,
}

/// Where a pull request stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PullRequestState {
    /// Open.
    Open,
    /// Open as a draft.
    Draft,
    /// Merged.
    Merged,
    /// Closed without merging.
    Closed,
}

impl PullRequestState {
    /// The status next to the pull request number in Work.
    pub fn label(self, locale: Locale) -> &'static str {
        match self {
            Self::Open => tr!(locale,"open",in "pull request"),
            Self::Draft => tr!(locale,"draft",in "pull request"),
            Self::Merged => tr!(locale,"merged",in "pull request"),
            Self::Closed => tr!(locale,"closed",in "pull request"),
        }
    }
}

/// A finding of the agent's review (Find Issues), as the review lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewFinding {
    /// What it is.
    pub title: String,
    /// Its file and line, `src/a.rs:12`.
    pub place: String,
    /// It waits: not sent to the agent nor dismissed.
    pub open: bool,
}

/// How the merge of a task goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MergeProgress {
    /// Nothing asked yet.
    #[default]
    Idle,
    /// Merging now.
    Merging,
    /// Merge When Ready: GitHub merges it once its checks pass.
    WhenReady,
    /// The merge failed: why.
    Failed(String),
}

/// What the host knows of a task in review, beyond the snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewData {
    /// Its pull request, once there is one.
    pub pull_request: Option<PullRequestInfo>,
    /// The findings of the review of its worktree.
    pub findings: Vec<ReviewFinding>,
    /// How its merge goes.
    pub merge: MergeProgress,
    /// The reviewer agent's rounds; `None` with `glint.work.reviewer` off.
    pub reviewer: Option<ReviewerRounds>,
}

/// Where a task's reviewer agent stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewerRounds {
    /// The round now, from 1.
    pub round: u32,
    /// Rounds that sent the task back.
    pub sent_back: u32,
    /// `glint.work.reviewRounds`.
    pub limit: u32,
    /// The reviewer's chat works now.
    pub working: bool,
    /// The findings that were open when the task was last sent back: a `fixed:` line among
    /// them was fixed by the builder.
    pub sent_open: Vec<String>,
}

/// Who fixed a line of `## Review`, or that it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewLineState {
    /// The reviewer fixed it in its round.
    FixedByReviewer,
    /// It waits for the builder.
    Open,
    /// It was sent back open and the builder fixed it.
    FixedByBuilder,
    /// Open, and only the owner can close it (`owner:`).
    OwnerOnly,
    /// The owner moved it to a task of its own (`moved:`).
    Moved,
}

/// A line of `## Review`, as the review lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewLine {
    /// What it says.
    pub text: String,
    /// Fixed by whom, or open.
    pub state: ReviewLineState,
}

/// The reviewer's part of the review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewerPart {
    /// The round now, from 1.
    pub round: u32,
    /// `## Review`'s lines.
    pub lines: Vec<ReviewLine>,
    /// The lines the branch adds to the lessons file.
    pub lessons: Vec<String>,
    /// The reviewer approved (`reviewed: true`).
    pub approved: bool,
    /// The reviewer works now.
    pub working: bool,
    /// The rounds ran out: how many sent it back.
    pub out_of_rounds: Option<u32>,
}

/// The reviewer's part of `entry`'s review with `rounds` known of it.
pub fn reviewer_part(entry: &TaskEntry, rounds: &ReviewerRounds) -> ReviewerPart {
    use glint_tasks::roles::{FindingState, findings};
    let lines = findings(&entry.task.file)
        .into_iter()
        .map(|finding| ReviewLine {
            state: match finding.state {
                FindingState::Open => ReviewLineState::Open,
                FindingState::Fixed if rounds.sent_open.contains(&finding.text) => {
                    ReviewLineState::FixedByBuilder
                }
                FindingState::Fixed => ReviewLineState::FixedByReviewer,
                FindingState::OwnerOnly => ReviewLineState::OwnerOnly,
                FindingState::Moved => ReviewLineState::Moved,
            },
            text: finding.text,
        })
        .collect();
    let approved = entry.task.file.fields.reviewed;
    ReviewerPart {
        round: rounds.round.max(1),
        lines,
        lessons: entry
            .branch
            .as_ref()
            .map(|b| b.lessons.clone())
            .unwrap_or_default(),
        approved,
        working: rounds.working,
        out_of_rounds: (!approved && rounds.sent_back >= rounds.limit.max(1))
            .then_some(rounds.sent_back),
    }
}

/// What the Review part of the Overview shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewPart {
    /// The pull request, when there is one.
    pub pull_request: Option<PullRequestInfo>,
    /// Its checks; `None` while unknown.
    pub checks: Option<TaskChecks>,
    /// The findings.
    pub findings: Vec<ReviewFinding>,
    /// The base branch the merge goes into (`main`).
    pub base: String,
    /// The "Ready to merge" card's sentence: what is left.
    pub sentence: String,
    /// How the merge goes.
    pub merge: MergeProgress,
    /// The reviewer agent's part, when it reviews.
    pub reviewer: Option<ReviewerPart>,
}

/// The Review part of `entry`, while it is in review and can be written.
pub fn review_part(
    entry: &TaskEntry,
    data: Option<&ReviewData>,
    locale: Locale,
) -> Option<ReviewPart> {
    if entry.stage() != Stage::Review || !entry.writable() {
        return None;
    }
    let data = data.cloned().unwrap_or_default();
    let checks = entry.branch.as_ref().and_then(|b| b.checks);
    let base = entry
        .branch
        .as_ref()
        .and_then(|b| b.base.clone())
        .unwrap_or_else(|| "main".to_owned());
    let open = data.findings.iter().filter(|f| f.open).count();
    let reviewer = data.reviewer.as_ref().map(|r| reviewer_part(entry, r));
    let sentence = match &reviewer {
        Some(part) => reviewer_sentence(checks, part, locale),
        None => ready_sentence(checks, open, locale),
    };
    Some(ReviewPart {
        sentence,
        pull_request: data.pull_request,
        checks,
        findings: data.findings,
        base,
        merge: data.merge,
        reviewer,
    })
}

/// What is left before a merge when a reviewer agent reviews, in one sentence: "Checks
/// passed. The reviewer fixed 2 and added 1 lesson."
pub fn reviewer_sentence(
    checks: Option<TaskChecks>,
    part: &ReviewerPart,
    locale: Locale,
) -> String {
    let open = part
        .lines
        .iter()
        .filter(|l| l.state == ReviewLineState::Open)
        .count();
    if let Some(rounds) = part.out_of_rounds {
        return glint_l10n::trn!(
            locale,
            rounds as usize,
            "The reviewer sent it back {n} time and stopped: send it back with what to do, or merge as is.",
            "The reviewer sent it back {n} times and stopped: send it back with what to do, or merge as is."
        );
    }
    if !part.approved {
        return if part.working {
            tr!(
                locale,
                "The reviewer checks the work in a chat of its own. The pull request opens once it approves."
            )
            .to_string()
        } else if open > 0 {
            glint_l10n::trn!(
                locale,
                open,
                "{n} finding is open: the builder fixes it, then a new reviewer looks again.",
                "{n} findings are open: the builder fixes them, then a new reviewer looks again."
            )
        } else {
            tr!(
                locale,
                "The reviewer stopped without approving: send it back with what to do, or merge as is."
            )
            .to_string()
        };
    }
    let fixed = part
        .lines
        .iter()
        .filter(|l| l.state == ReviewLineState::FixedByReviewer)
        .count();
    let checks_part = match checks {
        Some(TaskChecks::Running) => tr!(
            locale,
            "Checks are still running: Merge When Ready merges once they pass."
        )
        .to_string(),
        Some(TaskChecks::Failing(n)) => tr!(locale, "{n} checks failed.", n = n),
        Some(TaskChecks::Done { .. }) => tr!(locale, "Checks passed.").to_string(),
        _ => String::new(),
    };
    let lessons = part.lessons.len();
    let lessons_text = glint_l10n::trn!(locale, lessons, "{n} lesson", "{n} lessons");
    let reviewer = match (fixed, lessons) {
        (0, 0) => tr!(locale, "The reviewer found nothing to fix.").to_string(),
        (fixed, 0) => tr!(locale, "The reviewer fixed {n}.", n = fixed),
        (0, _) => tr!(
            locale,
            "The reviewer fixed nothing and added {lessons}.",
            lessons = lessons_text
        ),
        (fixed, _) => tr!(
            locale,
            "The reviewer fixed {n} and added {lessons}.",
            n = fixed,
            lessons = lessons_text
        ),
    };
    if checks_part.is_empty() {
        reviewer
    } else {
        format!("{checks_part} {reviewer}")
    }
}

/// What is left before a merge, in one sentence.
pub fn ready_sentence(checks: Option<TaskChecks>, open: usize, locale: Locale) -> String {
    let checks_part = match checks {
        Some(TaskChecks::Running) => {
            return tr!(
                locale,
                "Checks are still running: Merge When Ready merges once they pass."
            )
            .to_string();
        }
        Some(TaskChecks::Failing(n)) => {
            return tr!(
                locale,
                "{n} checks failed: you can send it back to the agent or merge as is.",
                n = n
            );
        }
        Some(TaskChecks::Done { .. }) => tr!(locale, "Checks passed.").to_string(),
        _ => String::new(),
    };
    let findings_part = match open {
        0 => tr!(locale, "Nothing is open: it is ready to merge.").to_string(),
        1 => tr!(
            locale,
            "One finding is open: you can send it back to the agent or merge as is."
        )
        .to_string(),
        n => tr!(
            locale,
            "{n} findings are open: you can send them back to the agent or merge as is.",
            n = n
        ),
    };
    if checks_part.is_empty() {
        findings_part
    } else {
        format!("{checks_part} {findings_part}")
    }
}

/// Which gate field is open under a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateField {
    /// Back to Research: what goes into the plan chat.
    BackToResearch,
    /// Send Back to the Agent: what goes into the build chat.
    SendBack,
}

#[cfg(test)]
mod tests {
    use super::ReviewLineState::{FixedByBuilder, FixedByReviewer, Open, OwnerOnly};
    use super::*;

    const PASSED: Option<TaskChecks> = Some(TaskChecks::Done {
        passed: 3,
        total: 3,
    });
    const RUNNING: Option<TaskChecks> = Some(TaskChecks::Running);
    const FAILING: Option<TaskChecks> = Some(TaskChecks::Failing(2));

    #[test]
    fn what_is_left_before_a_merge() {
        #[rustfmt::skip]
        let cases = [
            (None, 0, "Nothing is open: it is ready to merge."),
            (PASSED, 0, "Checks passed. Nothing is open: it is ready to merge."),
            (PASSED, 1, "Checks passed. One finding is open: you can send it back to the agent or merge as is."),
            (None, 2, "2 findings are open: you can send them back to the agent or merge as is."),
            (RUNNING, 2, "Checks are still running: Merge When Ready merges once they pass."),
            (FAILING, 0, "2 checks failed: you can send it back to the agent or merge as is."),
        ];
        for (checks, open, says) in cases {
            assert_eq!(ready_sentence(checks, open, Locale::En), says);
        }
    }

    #[test]
    fn what_the_reviewer_left() {
        let part = |lines: &[ReviewLineState], lessons| ReviewerPart {
            round: 1,
            lines: lines
                .iter()
                .map(|&state| ReviewLine {
                    text: String::new(),
                    state,
                })
                .collect(),
            lessons: vec![String::new(); lessons],
            approved: true,
            working: false,
            out_of_rounds: None,
        };
        let mut open = part(&[Open, OwnerOnly], 0);
        open.approved = false;
        let mut two = part(&[Open, FixedByBuilder, Open], 0);
        two.approved = false;
        let mut stopped = part(&[FixedByReviewer, OwnerOnly], 1);
        stopped.approved = false;
        let mut working = open.clone();
        working.working = true;
        let mut out = working.clone();
        out.out_of_rounds = Some(3);
        let mut out_at_once = open.clone();
        out_at_once.out_of_rounds = Some(1);
        #[rustfmt::skip]
        let cases = [
            (out, None, "The reviewer sent it back 3 times and stopped: send it back with what to do, or merge as is."),
            (out_at_once, None, "The reviewer sent it back 1 time and stopped: send it back with what to do, or merge as is."),
            (working, PASSED,
                "The reviewer checks the work in a chat of its own. The pull request opens once it approves."),
            (open, PASSED, "1 finding is open: the builder fixes it, then a new reviewer looks again."),
            (two, None, "2 findings are open: the builder fixes them, then a new reviewer looks again."),
            (stopped, None, "The reviewer stopped without approving: send it back with what to do, or merge as is."),
            (part(&[FixedByBuilder], 0), None, "The reviewer found nothing to fix."),
            (part(&[FixedByReviewer, FixedByBuilder, FixedByReviewer], 0), PASSED,
                "Checks passed. The reviewer fixed 2."),
            (part(&[], 1), FAILING, "2 checks failed. The reviewer fixed nothing and added 1 lesson."),
            (part(&[FixedByReviewer], 2), RUNNING,
                "Checks are still running: Merge When Ready merges once they pass. The reviewer fixed 1 and added 2 lessons."),
        ];
        for (part, checks, says) in cases {
            assert_eq!(reviewer_sentence(checks, &part, Locale::En), says);
        }
    }
}

//! What a done task's Overview says of its worktree: why it is still there, that it is being
//! removed, or the question before a removal that would lose something.

use std::path::PathBuf;

use glint_l10n::{Locale, tr, trn};
use glint_tasks::cleanup::{Busy, Kept};

/// The files a question names before "… 12 more files".
const NAMED_FILES: usize = 5;

/// What a removal would lose, as the person was shown it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loses {
    /// The worktree's branch; `None` when none is checked out.
    pub branch: Option<String>,
    /// The files that are not committed.
    pub files: Vec<PathBuf>,
    /// The commits that are on no branch.
    pub loose_commits: u32,
    /// The commits the base does not have, which stay on the branch.
    pub unmerged_commits: u32,
    /// The base ("main").
    pub base: String,
}

/// Where a done task's worktree stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeNote {
    /// It is still there, and nothing was asked of it: the task was done before.
    OnDisk,
    /// It stays, and why.
    Kept(Kept),
    /// It goes once this ends.
    Waiting(Busy),
    /// It is being removed.
    Removing,
    /// The person asked to remove it, and this would be lost.
    Asking(Loses),
    /// A cleanup command failed: why, and the end of its output.
    CleanupFailed {
        /// "npm run down exited with code 1".
        why: String,
        /// The end of what the commands printed.
        lines: Vec<String>,
    },
    /// The removal failed, in git's words.
    Failed(String),
}

/// A button of a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeAction {
    /// Remove Worktree… and Try Again: asks when something would be lost.
    Remove,
    /// The question's Remove.
    Confirm,
    /// The question's Cancel.
    Cancel,
    /// Remove Anyway, though its cleanup failed.
    RemoveAnyway,
    /// Keep Worktree after a failed cleanup.
    Keep,
}

/// A note as the Overview shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreePart {
    /// The line, or the card's title.
    pub text: String,
    /// The lines under a card's title.
    pub lines: Vec<String>,
    /// A red card, not a faint line.
    pub card: bool,
    /// The lines are a program's output.
    pub output: bool,
    /// Its buttons, the first the one that acts.
    pub buttons: Vec<(String, WorktreeAction)>,
}

impl WorktreeNote {
    /// The note as the Overview shows it.
    pub fn part(&self, locale: Locale) -> WorktreePart {
        let remove = || {
            vec![(
                tr!(locale, "Remove Worktree…").to_owned(),
                WorktreeAction::Remove,
            )]
        };
        let line = |text: String, buttons| WorktreePart {
            text,
            buttons,
            ..WorktreePart::default()
        };
        match self {
            WorktreeNote::OnDisk => line(
                tr!(locale, "Its worktree is still on disk.").to_owned(),
                remove(),
            ),
            WorktreeNote::Kept(Kept::Uncommitted(files)) => line(
                trn!(
                    locale,
                    *files,
                    "Worktree kept: {n} changed file is not committed.",
                    "Worktree kept: {n} changed files are not committed."
                ),
                remove(),
            ),
            WorktreeNote::Kept(Kept::LooseCommits(commits)) => line(
                trn!(
                    locale,
                    *commits,
                    "Worktree kept: {n} commit is on no branch.",
                    "Worktree kept: {n} commits are on no branch."
                ),
                remove(),
            ),
            WorktreeNote::Kept(Kept::TaskInside) => line(
                tr!(locale, "Worktree kept: the task's own file is in it.").to_owned(),
                Vec::new(),
            ),
            WorktreeNote::Kept(Kept::Shared) => line(
                tr!(locale, "Worktree kept: another task works in it.").to_owned(),
                Vec::new(),
            ),
            WorktreeNote::Kept(Kept::OutsideGlint) => line(
                tr!(locale, "Made outside Glint. Remove it where it was made.").to_owned(),
                Vec::new(),
            ),
            WorktreeNote::Kept(Kept::Setting | Kept::CleanupFailed) => line(
                tr!(locale, "Its worktree is still on disk.").to_owned(),
                remove(),
            ),
            WorktreeNote::Waiting(busy) => line(
                match busy {
                    Busy::Agent => tr!(locale, "Worktree goes when the agent stops."),
                    Busy::Setup => tr!(locale, "Worktree goes when its setup ends."),
                    Busy::Merge => tr!(locale, "Worktree goes when the merge is done."),
                }
                .to_owned(),
                Vec::new(),
            ),
            WorktreeNote::Removing => {
                line(tr!(locale, "Removing the worktree…").to_owned(), Vec::new())
            }
            WorktreeNote::Failed(why) => line(
                tr!(locale, "Could not remove the worktree: {why}", why = why),
                vec![(tr!(locale, "Try Again").to_owned(), WorktreeAction::Remove)],
            ),
            WorktreeNote::CleanupFailed { why, lines } => WorktreePart {
                text: tr!(locale, "Cleanup failed: {reason}", reason = why),
                lines: lines.clone(),
                card: true,
                output: true,
                buttons: vec![
                    (
                        tr!(locale, "Remove Anyway").to_owned(),
                        WorktreeAction::RemoveAnyway,
                    ),
                    (
                        tr!(locale, "Keep Worktree").to_owned(),
                        WorktreeAction::Keep,
                    ),
                ],
            },
            WorktreeNote::Asking(loses) => WorktreePart {
                text: match &loses.branch {
                    Some(branch) => {
                        tr!(locale, "Remove the worktree {branch}?", branch = branch)
                    }
                    None => tr!(locale, "Remove the worktree?").to_owned(),
                },
                lines: loses.lines(locale),
                card: true,
                output: false,
                buttons: vec![
                    (tr!(locale, "Remove").to_owned(), WorktreeAction::Confirm),
                    (tr!(locale, "Cancel").to_owned(), WorktreeAction::Cancel),
                ],
            },
        }
    }
}

impl Loses {
    /// What the question says is lost, and what stays.
    fn lines(&self, locale: Locale) -> Vec<String> {
        let mut lines = Vec::new();
        if !self.files.is_empty() {
            lines.push(trn!(
                locale,
                self.files.len(),
                "{n} changed file that is not committed will be lost, with the files copied from .worktreeinclude:",
                "{n} changed files that are not committed will be lost, with the files copied from .worktreeinclude:"
            ));
            lines.extend(
                self.files
                    .iter()
                    .take(NAMED_FILES)
                    .map(|file| file.display().to_string()),
            );
            let more = self.files.len().saturating_sub(NAMED_FILES);
            if more > 0 {
                lines.push(trn!(locale, more, "… {n} more file", "… {n} more files"));
            }
        }
        if self.loose_commits > 0 {
            lines.push(trn!(
                locale,
                self.loose_commits,
                "{n} commit that is on no branch will be lost.",
                "{n} commits that are on no branch will be lost."
            ));
        } else if let Some(branch) = self.branch.as_ref().filter(|_| self.unmerged_commits > 0) {
            lines.push(trn!(
                locale,
                self.unmerged_commits,
                "{n} commit not merged into {base} stays on the branch {branch}.",
                "{n} commits not merged into {base} stay on the branch {branch}.",
                base = self.base,
                branch = branch
            ));
        }
        lines
    }
}

/// Why a worktree stayed, for the summary of "Remove Done Worktrees" and its list: what the
/// task has ("3 uncommitted files", "an agent working").
pub fn kept_reason(note: &WorktreeNote, locale: Locale) -> String {
    match note {
        WorktreeNote::Kept(Kept::Uncommitted(files)) => {
            trn!(
                locale,
                *files,
                "{n} uncommitted file",
                "{n} uncommitted files"
            )
        }
        WorktreeNote::Kept(Kept::LooseCommits(commits)) => trn!(
            locale,
            *commits,
            "{n} commit on no branch",
            "{n} commits on no branch"
        ),
        WorktreeNote::Kept(Kept::TaskInside) => {
            tr!(locale, "its own file in the worktree").to_owned()
        }
        WorktreeNote::Kept(Kept::Shared) => {
            tr!(locale, "a worktree another task works in").to_owned()
        }
        WorktreeNote::Kept(Kept::OutsideGlint) => {
            tr!(locale, "a worktree made outside Glint").to_owned()
        }
        WorktreeNote::Kept(Kept::CleanupFailed) | WorktreeNote::CleanupFailed { .. } => {
            tr!(locale, "a failed cleanup").to_owned()
        }
        WorktreeNote::Waiting(Busy::Agent) => tr!(locale, "an agent working").to_owned(),
        WorktreeNote::Waiting(Busy::Setup) => tr!(locale, "its setup running").to_owned(),
        WorktreeNote::Waiting(Busy::Merge) => tr!(locale, "a merge running").to_owned(),
        WorktreeNote::OnDisk
        | WorktreeNote::Kept(Kept::Setting)
        | WorktreeNote::Removing
        | WorktreeNote::Asking(_)
        | WorktreeNote::Failed(_) => tr!(locale, "a removal that failed").to_owned(),
    }
}

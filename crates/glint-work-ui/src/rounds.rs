//! A task that works in rounds until its check passes, as the board, the Next step card and the
//! panel say it. The loop itself, its record and its rules are [`glint_tasks::rounds`]'s; the host
//! says what it does right now ([`LoopNote`]).

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use glint_l10n::{Locale, tr, trn};
use glint_tasks::Stage;
use glint_tasks::rounds::{KEPT_OUTPUTS, Loop, Round, State, Unreadable, Why, output_file};

use super::TaskEntry;

/// How many rounds the panel lists before Show All.
pub const ROUNDS_SHOWN: usize = 5;

/// What a loop does now. The host says it of the loops it runs; what the record alone says
/// (stopped by the person) is worked out from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoopNote {
    /// A round's chat works, or the next round begins.
    Working,
    /// The check runs.
    Checking,
    /// The person's Check Now runs, on a loop that stands: no round follows it.
    CheckingNow,
    /// The plan's limit is spent: the round goes on at this time.
    ResetsAt(SystemTime),
    /// The turn failed (why): it is tried again at this time.
    TriesAgainAt(SystemTime, String),
    /// Glint was closed since the loop was started: nothing begins until Continue.
    Paused,
    /// The person stopped it.
    Stopped,
}

/// A loop as a task's turn shows it: its record, and what it does now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Looping {
    /// The record.
    pub run: Loop,
    /// What it does now.
    pub note: LoopNote,
}

/// What the panel has to know from the host about loops in this project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoopSetup {
    /// The folder is trusted, so its commands may run.
    pub trusted: bool,
    /// The rounds a new loop gets (`glint.work.loopRounds`); 0 is no limit.
    pub rounds: u32,
    /// The builder's agent, by its name, when it asks before it acts.
    pub asks: Option<String>,
}

/// The loop of `entry`: `None` when it has none, or it is of a kind that cannot have one (a
/// template, a `task.md` task, one on another machine); an error when its record cannot be read.
pub fn loop_of(entry: &TaskEntry) -> Option<Result<Loop, Unreadable>> {
    if !can_loop(entry) {
        return None;
    }
    Loop::of(entry.task.file.document.as_ref()?)
}

/// Whether `entry` may work in rounds: a task in the new format, on this machine, that is no
/// template.
pub fn can_loop(entry: &TaskEntry) -> bool {
    entry.is_json() && !entry.is_template() && entry.machine().is_none()
}

/// Whether a loop decides when `entry` is done, so that a chat that ended its turn says
/// nothing about it.
pub fn decides(entry: &TaskEntry) -> bool {
    entry.stage() == Stage::InProgress
        && loop_of(entry).is_some_and(|l| l.map_or(true, |l| l.is_on()))
}

/// Why a loop stopped, in `locale`, as Activity, the Next step card and a notification say it.
pub fn why_text(why: &Why, locale: Locale) -> String {
    match why {
        Why::Stopped => tr!(locale, "You stopped the loop").to_string(),
        Why::RoundsUsed { rounds } => trn!(
            locale,
            *rounds as usize,
            "{n} round, the check still fails",
            "{n} rounds, the check still fails"
        ),
        Why::NoProgress { rounds } => trn!(
            locale,
            *rounds as usize,
            "No progress in {n} round",
            "No progress in {n} rounds"
        ),
        Why::Blocked { words } => words.clone(),
        Why::CheckChanged => tr!(locale, "The check was changed outside Glint").to_string(),
        Why::CannotRun { reason } => {
            tr!(locale, "The check cannot run: {reason}", reason = reason)
        }
        Why::LimitUnknown => tr!(
            locale,
            "The plan's limit is used up, and nobody knows when it resets"
        )
        .to_string(),
        Why::Failed { words } => {
            tr!(
                locale,
                "The agent failed again and again: {why}",
                why = words
            )
        }
        Why::AlreadyPasses => tr!(locale, "The check already passes").to_string(),
        Why::Off => tr!(locale, "The loop was turned off").to_string(),
        Why::Moved => tr!(locale, "The task was moved out of In Progress").to_string(),
    }
}

/// The same as a chip has room for, for a loop that stopped by itself: the person's turn.
pub fn why_chip(why: &Why, locale: Locale) -> String {
    match why {
        Why::RoundsUsed { rounds } => trn!(
            locale,
            *rounds as usize,
            "You: {n} round used",
            "You: {n} rounds used"
        ),
        Why::NoProgress { rounds } => trn!(
            locale,
            *rounds as usize,
            "You: no progress in {n} round",
            "You: no progress in {n} rounds"
        ),
        Why::Blocked { .. } => tr!(locale, "You: the agent is stuck").to_string(),
        Why::CheckChanged => tr!(locale, "You: the check was changed").to_string(),
        Why::CannotRun { .. } => tr!(locale, "You: the check cannot run").to_string(),
        Why::LimitUnknown => tr!(locale, "You: the limit is used up").to_string(),
        Why::Failed { .. } => tr!(locale, "You: the agent keeps failing").to_string(),
        Why::AlreadyPasses => tr!(locale, "You: the check already passes").to_string(),
        Why::Stopped | Why::Off | Why::Moved => tr!(locale, "Stopped").to_string(),
    }
}

impl Looping {
    /// The round it is in, else the one that begins next.
    fn round(&self) -> u32 {
        self.run
            .open()
            .map_or_else(|| self.run.next_round(), |round| round.n)
    }

    /// Whether its time moves: a round goes on.
    pub fn moves(&self) -> bool {
        self.note == LoopNote::Working && self.run.open().is_some()
    }

    /// What its chip says at `now`: "Round 7 of 20 · 2h", "Checking · round 7", "Resets
    /// 18:40", "Loop paused · round 7".
    pub fn text(&self, now: SystemTime, locale: Locale) -> String {
        match &self.note {
            LoopNote::Working | LoopNote::TriesAgainAt(..) => {
                let round = self.round();
                let place = match self.run.last_round() {
                    Some(last) => tr!(
                        locale,
                        "Round {round} of {last}",
                        round = round,
                        last = last.max(round)
                    ),
                    None => tr!(locale, "Round {round}", round = round),
                };
                match worked(&self.run, now) {
                    Some(time) => format!("{place} · {}", super::age::duration(time, locale)),
                    None => place,
                }
            }
            // The check before the first round is no round's.
            LoopNote::Checking if self.run.log.is_empty() => {
                tr!(locale, "Checking", in "loop").to_string()
            }
            LoopNote::CheckingNow => tr!(locale, "Checking", in "loop").to_string(),
            LoopNote::Checking => tr!(locale, "Checking · round {round}", round = self.run.round()),
            LoopNote::ResetsAt(at) => tr!(
                locale,
                "Resets {time}",
                time = glint_agent_ui::agent::usage::when(*at, now, locale)
            ),
            LoopNote::Paused if self.run.log.is_empty() => tr!(locale, "Loop paused").to_string(),
            LoopNote::Paused => tr!(
                locale,
                "Loop paused · round {round}",
                round = self.run.round()
            ),
            LoopNote::Stopped => tr!(locale, "Stopped").to_string(),
        }
    }

    /// Why it stands where it does, for the Next step card.
    pub fn sentence(&self, now: SystemTime, locale: Locale) -> String {
        match &self.note {
            LoopNote::Working | LoopNote::Checking => tr!(
                locale,
                "Each round is a new chat in the task's worktree. It goes on until “{check}” passes.",
                check = self.run.check
            ),
            LoopNote::CheckingNow => tr!(
                locale,
                "“{check}” runs once, because you asked for it. No round follows it.",
                check = self.run.check
            ),
            LoopNote::ResetsAt(at) => tr!(
                locale,
                "The plan's limit is used up. The round goes on when it resets, at {time}.",
                time = glint_agent_ui::agent::usage::when(*at, now, locale)
            ),
            LoopNote::TriesAgainAt(at, why) => tr!(
                locale,
                "The agent's turn failed: {why}. It is tried again at {time}.",
                why = why.trim_end_matches('.'),
                time = glint_agent_ui::agent::usage::when(*at, now, locale)
            ),
            LoopNote::Paused => tr!(
                locale,
                "Glint was closed, so the loop waits. Nothing starts until you continue it with its check, “{check}”.",
                check = self.run.check
            ),
            LoopNote::Stopped => tr!(
                locale,
                "You stopped the loop. What its rounds committed is on the branch."
            )
            .to_string(),
        }
    }
}

/// The time a loop worked, once it is a minute or more.
fn worked(l: &Loop, now: SystemTime) -> Option<Duration> {
    let now: chrono::DateTime<chrono::Local> = now.into();
    Some(l.worked(now.fixed_offset())).filter(|time| time.as_secs() >= 60)
}

/// The last line of the check's output, for the card of a task whose loop decides.
pub fn last_line(entry: &TaskEntry, locale: Locale) -> Option<String> {
    let l = loop_of(entry)?.ok()?;
    if !decides(entry) {
        return None;
    }
    let (line, late) = l.last_line()?;
    match late {
        Some(secs) => Some(late_text(secs, locale)),
        None => Some(line.to_owned()).filter(|line| !line.is_empty()),
    }
}

/// "The check ran longer than 30m".
fn late_text(secs: u64, locale: Locale) -> String {
    let time = if secs < 60 {
        tr!(locale, "{n}s", n = secs)
    } else {
        super::age::duration(Duration::from_secs(secs), locale)
    };
    tr!(locale, "The check ran longer than {time}", time = time)
}

/// One round in the panel's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoundRow {
    /// Its number.
    pub n: u32,
    /// "Passed", "Not yet", "No progress", "Stopped", "Working".
    pub how: String,
    /// It passed.
    pub passed: bool,
    /// How long it took and what it committed: "14m · 2 commits".
    pub about: String,
    /// The check's last line.
    pub last: String,
    /// Its chat, by its id in the task's `chats`.
    pub chat: Option<String>,
    /// What its check printed, while that is kept.
    pub output: Option<PathBuf>,
}

/// The panel's Loop part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoopPart {
    /// The task has a loop that is on.
    pub on: bool,
    /// Its check may be changed: no round goes on.
    pub editable: bool,
    /// The button that starts it: "Start Loop", "Loop After Approval" or "Continue"; none while
    /// it goes, or when the task is past the work.
    pub start: Option<String>,
    /// Check Now is offered.
    pub check_now: bool,
    /// The builder's agent asks before it acts: what that means here.
    pub asks: Option<String>,
    /// Why its record cannot be read.
    pub unreadable: Option<String>,
    /// The latest check that no round ended with: how it ended, its last line and its output.
    pub checked: Option<(String, String, PathBuf)>,
    /// Its rounds, newest first.
    pub rounds: Vec<RoundRow>,
}

/// The Loop part of `entry`, or `None` for a task that cannot have one. `running`: the host has a
/// round or a check of it at work now. `at` is the time now.
pub fn loop_part(
    entry: &TaskEntry,
    note: Option<&LoopNote>,
    setup: &LoopSetup,
    at: SystemTime,
    locale: Locale,
) -> Option<LoopPart> {
    if !can_loop(entry) || !setup.trusted {
        return None;
    }
    let past = matches!(entry.stage(), Stage::Review | Stage::Done);
    let asks = setup
        .asks
        .as_ref()
        .filter(|_| !past && entry.writable())
        .map(|agent| {
            tr!(
                locale,
                "{agent} asks before acting here, so the loop will wait for you.",
                agent = agent
            )
        });
    let start = || {
        if entry.stage() == Stage::InProgress {
            tr!(locale, "Start Loop").to_string()
        } else {
            tr!(locale, "Loop After Approval").to_string()
        }
    };
    let l = match loop_of(entry) {
        // The work is over and had no loop: there is nothing to show or to start.
        None if past => return None,
        Some(Ok(l)) if past && !l.is_on() && l.log.is_empty() => return None,
        None => {
            return Some(LoopPart {
                editable: entry.writable() && !past,
                start: (entry.writable() && !past).then(start),
                asks,
                ..LoopPart::default()
            });
        }
        Some(Err(reason)) => {
            return Some(LoopPart {
                on: true,
                unreadable: Some(tr!(
                    locale,
                    "The loop in task.json cannot be read, so nothing starts: {reason}",
                    reason = reason
                )),
                ..LoopPart::default()
            });
        }
        Some(Ok(l)) => l,
    };
    let busy = matches!(
        note,
        Some(
            LoopNote::Working
                | LoopNote::Checking
                | LoopNote::CheckingNow
                | LoopNote::ResetsAt(_)
                | LoopNote::TriesAgainAt(..)
        )
    );
    // A loop that runs in the file and that no Glint works on waits for Continue (paused), for
    // its turn, or for the plan's approval.
    let waits = l.is_running() && note != Some(&LoopNote::Paused);
    let can_start = entry.writable() && !past && !busy && !waits;
    let folder = entry.folder.clone().unwrap_or_default();
    let newest = l.round();
    let rounds = l
        .log
        .iter()
        .rev()
        .map(|round| row(round, &l, newest, &folder, at, locale))
        .collect();
    let checked = l.latest_check().map(|checked| {
        (
            if checked.exit == Some(0) && checked.late.is_none() {
                tr!(locale, "Passed", in "check").to_string()
            } else {
                tr!(locale, "Not yet", in "check").to_string()
            },
            checked
                .late
                .map_or_else(|| checked.last.clone(), |secs| late_text(secs, locale)),
            output_file(&folder, None),
        )
    });
    Some(LoopPart {
        on: l.is_on(),
        editable: can_start,
        start: can_start.then(|| {
            if l.is_on() && !l.log.is_empty() || note == Some(&LoopNote::Paused) {
                tr!(locale, "Continue", in "loop").to_string()
            } else {
                start()
            }
        }),
        check_now: entry.writable()
            && l.is_on()
            && !busy
            && entry
                .branch
                .as_ref()
                .is_some_and(|branch| branch.worktree.is_some()),
        asks: asks.filter(|_| l.state != State::Passed),
        unreadable: None,
        checked,
        rounds,
    })
}

fn row(
    round: &Round,
    l: &Loop,
    newest: u32,
    folder: &std::path::Path,
    at: SystemTime,
    locale: Locale,
) -> RoundRow {
    let ended = round.ended.is_some();
    let passed = round.exit == Some(0) && round.late.is_none() && !round.stopped && ended;
    let how = if !ended {
        tr!(locale, "Now", in "round")
    } else if round.stopped {
        tr!(locale, "Stopped", in "round")
    } else if passed && !round.dirty {
        tr!(locale, "Passed", in "check")
    } else if passed || round.progress {
        tr!(locale, "Not yet", in "check")
    } else {
        tr!(locale, "No progress")
    };
    // One round's time is the time of a loop that has only it.
    let alone = Loop {
        log: vec![round.clone()],
        ..l.clone()
    };
    let mut about: Vec<String> = worked(&alone, at)
        .map(|time| super::age::duration(time, locale))
        .into_iter()
        .collect();
    if ended && !round.stopped {
        about.push(trn!(
            locale,
            round.commits as usize,
            "{n} commit",
            "{n} commits"
        ));
    }
    let last = match round.late {
        Some(secs) => late_text(secs, locale),
        None if passed && round.dirty => tr!(locale, "It passed over uncommitted work").to_string(),
        None => round.last.clone(),
    };
    RoundRow {
        n: round.n,
        how: how.to_string(),
        passed: passed && !round.dirty,
        about: about.join(" · "),
        last,
        chat: round.chat.clone(),
        output: (ended && !round.stopped && round.n.saturating_add(KEPT_OUTPUTS) > newest)
            .then(|| output_file(folder, Some(round.n))),
    }
}

//! A task that works in rounds until its check passes: the loop's record in `task.json` and the
//! rules of what follows a round.
//!
//! The record is the key `loop` ([`Loop`]), written only by Glint. A round is a chat of its
//! own in the task's worktree; when its turn has ended Glint runs the check
//! ([`crate::loop_check`]), and [`Loop::what_comes_next`] says whether the loop is done,
//! stops, or goes round again. What a check printed is a file beside the task (`loop/7.txt`),
//! the last [`KEPT_OUTPUTS`] of them. [`crate::loop_file`] writes both in the task's folder.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::DateTime;
use glint_platform::error::Shared;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Error, Result, Stage};

/// How many rounds keep the output of their check.
pub const KEPT_OUTPUTS: u32 = 20;

/// The folder of the outputs in the task's own.
pub(crate) const OUTPUTS: &str = "loop";

/// The output of a check that no round ended with: the one before the first round, and
/// Check Now.
pub(crate) const CHECK_OUTPUT: &str = "check.txt";

/// Why a task's loop cannot be read: a newer Glint wrote it, or a hand did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// The key `loop` of `task.json` is not a loop's record.
    Record(Shared<serde_json::Error>),
    /// It names no command.
    NoCheck,
}

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unreadable::Record(error) => write!(f, "{error}"),
            Unreadable::NoCheck => f.write_str("the check is empty"),
        }
    }
}

impl std::error::Error for Unreadable {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Unreadable::Record(error) => Some(error),
            Unreadable::NoCheck => None,
        }
    }
}

/// Whether the loop goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// It goes round, or will when the task reaches In Progress.
    Running,
    /// It stopped: [`Loop::why`] says why.
    Stopped,
    /// The check passed and the task went to Review.
    Passed,
}

/// Why a loop stopped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Why {
    /// The person stopped it.
    Stopped,
    /// All its rounds are used and the check still fails.
    RoundsUsed {
        /// How many it had.
        rounds: u32,
    },
    /// This many rounds in a row made no progress.
    NoProgress {
        /// How many.
        rounds: u32,
    },
    /// The agent said that only the person can help.
    Blocked {
        /// Its words.
        words: String,
    },
    /// `task.json` names another command than the one the person gave in Glint.
    CheckChanged,
    /// The check could not run.
    CannotRun {
        /// What the system or the shell said.
        reason: String,
    },
    /// The plan's limit is spent, and nobody knows when it resets.
    LimitUnknown,
    /// The turn failed again and again.
    Failed {
        /// The error.
        words: String,
    },
    /// The check passed before any round: there is nothing to do.
    AlreadyPasses,
    /// The person turned the loop off: the task goes on as an ordinary one.
    Off,
    /// The person moved the task out of In Progress.
    Moved,
}

/// One round.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Round {
    /// Its number, from 1.
    pub n: u32,
    /// The task's chat it worked in, by its id in `chats`.
    #[serde(default)]
    pub chat: Option<String>,
    /// When it began (RFC 3339).
    pub started: String,
    /// When its check ended; `None` while it goes.
    #[serde(default)]
    pub ended: Option<String>,
    /// The commits it made.
    #[serde(default)]
    pub commits: u32,
    /// How its check ended; `None` when it was ended for running too long, or by a signal.
    #[serde(default)]
    pub exit: Option<i32>,
    /// The last line of the check's output that is not empty.
    #[serde(default)]
    pub last: String,
    /// Whether it changed anything: it committed, and the check said something else.
    #[serde(default)]
    pub progress: bool,
    /// It was stopped before its check ended: it is not counted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stopped: bool,
    /// The check ran longer than this many seconds and was ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late: Option<u64>,
    /// Work was left uncommitted, so a check that passed does not count.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dirty: bool,
    /// The seconds it stood waiting for a limit to reset or for another try.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub waited: u64,
}

/// A check that no round ended with: the one before the first round, or Check Now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    /// When it ended (RFC 3339).
    pub at: String,
    /// How it ended, as [`Round::exit`].
    #[serde(default)]
    pub exit: Option<i32>,
    /// As [`Round::last`].
    #[serde(default)]
    pub last: String,
    /// As [`Round::late`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late: Option<u64>,
}

/// A task's loop, as `task.json` keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loop {
    /// The command that says whether the work is done.
    pub check: String,
    /// The most rounds; 0 is no limit.
    #[serde(default)]
    pub rounds: u32,
    /// Whether it goes.
    pub state: State,
    /// Why it stopped, when it did.
    #[serde(default)]
    pub why: Option<Why>,
    /// Every round, oldest first.
    #[serde(default)]
    pub log: Vec<Round>,
    /// The rounds up to this one do not count towards [`Loop::rounds`].
    #[serde(default, skip_serializing_if = "is_none")]
    pub counted_from: u32,
    /// The rounds up to this one do not count as rounds without progress.
    #[serde(default, skip_serializing_if = "is_none")]
    pub stuck_from: u32,
    /// The check runs before the next round: nothing has run it yet, or it was changed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub check_first: bool,
    /// The setup of the task's worktree began and has not ended: Stop or Glint's end cut it
    /// off, so it runs again before anything else does.
    #[serde(default, skip_serializing_if = "is_false")]
    pub unprepared: bool,
    /// The latest check that no round ended with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<Checked>,
    /// The file in `loop/` with what the check printed last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// What the person wrote when they sent the task back, for the next round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    /// Keys a newer Glint wrote, kept as they are.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

fn is_none(value: &u32) -> bool {
    *value == 0
}

/// What follows a round, or the check before the first one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// The check passed over committed work: the task goes to Review.
    Passed,
    /// The loop stops.
    Stop(Why),
    /// Another round.
    Round,
}

impl Loop {
    /// A loop that has not gone round yet.
    pub fn new(check: impl Into<String>, rounds: u32) -> Loop {
        Loop {
            check: check.into(),
            rounds,
            state: State::Running,
            why: None,
            log: Vec::new(),
            counted_from: 0,
            stuck_from: 0,
            check_first: true,
            unprepared: false,
            checked: None,
            output: None,
            words: None,
            other: Map::new(),
        }
    }

    /// The loop of a task's document: `None` without one, and an error with the reason when
    /// Glint cannot read it.
    pub fn of(document: &Value) -> Option<Result<Loop, Unreadable>> {
        let value = document.get("loop").filter(|v| !v.is_null())?;
        Some(
            Loop::deserialize(value)
                .map_err(|e| Unreadable::Record(e.into()))
                .and_then(|l| {
                    if l.check.trim().is_empty() {
                        Err(Unreadable::NoCheck)
                    } else {
                        Ok(l)
                    }
                }),
        )
    }

    /// Whether the task is worked on in rounds: not when the person turned the loop off.
    pub fn is_on(&self) -> bool {
        self.why != Some(Why::Off)
    }

    /// Whether it goes, or waits only for the task to reach In Progress.
    pub fn is_running(&self) -> bool {
        self.state == State::Running
    }

    /// The round that goes on, if one does.
    pub fn open(&self) -> Option<&Round> {
        self.log.last().filter(|r| r.ended.is_none())
    }

    /// The round that is shown: the one that goes on, else the last one that began.
    pub fn round(&self) -> u32 {
        self.log.last().map_or(0, |r| r.n)
    }

    /// The number the next round gets. A round that was cut off by Glint's end is begun
    /// anew under its own number; one that was stopped keeps it.
    pub fn next_round(&self) -> u32 {
        self.log
            .iter()
            .rev()
            .find(|r| r.ended.is_some())
            .map_or(0, |r| r.n)
            .saturating_add(1)
    }

    fn counted(&self, from: u32) -> impl Iterator<Item = &Round> {
        self.log
            .iter()
            .filter(move |r| r.n > from && r.ended.is_some() && !r.stopped)
    }

    /// The rounds used of [`Loop::rounds`].
    pub fn used(&self) -> u32 {
        u32::try_from(self.counted(self.counted_from).count()).unwrap_or(u32::MAX)
    }

    /// The most rounds the numbers go to, for "Round 7 of 20": the ones before the count
    /// began, and those it has. `None` without a limit.
    pub fn last_round(&self) -> Option<u32> {
        if self.rounds == 0 {
            return None;
        }
        // Rounds that were stopped took a number and are not counted.
        let stopped = self
            .log
            .iter()
            .filter(|r| r.n > self.counted_from && r.stopped)
            .count();
        Some(
            self.counted_from
                .saturating_add(self.rounds)
                .saturating_add(u32::try_from(stopped).unwrap_or(u32::MAX)),
        )
    }

    /// The rounds in a row, up to the last, that made no progress.
    pub fn without_progress(&self) -> u32 {
        let from = self.stuck_from;
        let row = self
            .log
            .iter()
            .rev()
            .filter(|r| r.n > from && r.ended.is_some() && !r.stopped)
            .take_while(|r| !r.progress)
            .count();
        u32::try_from(row).unwrap_or(u32::MAX)
    }

    /// The time of the rounds and their checks together, without the pauses between them and
    /// the waits inside them. The round that goes on counts up to `now`.
    pub fn worked(&self, now: DateTime<chrono::FixedOffset>) -> Duration {
        self.log
            .iter()
            .map(|round| {
                let time = |text: &str| DateTime::parse_from_rfc3339(text).ok();
                let Some(started) = time(&round.started) else {
                    return Duration::ZERO;
                };
                let ended = match &round.ended {
                    Some(ended) => time(ended).unwrap_or(started),
                    None => now,
                };
                (ended - started)
                    .to_std()
                    .unwrap_or_default()
                    .saturating_sub(Duration::from_secs(round.waited))
            })
            .sum()
    }

    /// The last line the check printed, by the latest check of any kind, and how that check
    /// ran too long, when it did.
    pub fn last_line(&self) -> Option<(&str, Option<u64>)> {
        if let Some(checked) = self.latest_check() {
            return Some((checked.last.as_str(), checked.late));
        }
        self.log
            .iter()
            .rev()
            .find(|r| r.ended.is_some() && !r.stopped)
            .map(|r| (r.last.as_str(), r.late))
    }

    /// The check that no round ended with, while no later round has run it again: after one
    /// has, it says nothing about how the work stands.
    pub fn latest_check(&self) -> Option<&Checked> {
        self.checked
            .as_ref()
            .filter(|_| self.output.as_deref() == Some(CHECK_OUTPUT))
    }

    /// Begins a round in the chat `chat`, at `now`, and returns its number. One that was cut
    /// off by Glint's end goes: it is not counted, and what it committed stays.
    pub fn begin(&mut self, chat: Option<&str>, now: &str) -> u32 {
        self.log.retain(|r| r.ended.is_some());
        let n = self.next_round();
        self.log.push(Round {
            n,
            chat: chat.map(str::to_owned),
            started: now.to_owned(),
            ended: None,
            commits: 0,
            exit: None,
            last: String::new(),
            progress: false,
            stopped: false,
            late: None,
            dirty: false,
            waited: 0,
        });
        n
    }

    /// What follows the round that ended last, when `stuck` rounds in a row without progress
    /// stop the loop.
    pub fn what_comes_next(&self, stuck: u32) -> Next {
        if let Some(round) = self
            .log
            .iter()
            .rev()
            .find(|r| r.ended.is_some() && !r.stopped)
            && round.exit == Some(0)
            && round.late.is_none()
            && !round.dirty
        {
            return Next::Passed;
        }
        let row = self.without_progress();
        if row >= stuck.max(1) {
            return Next::Stop(Why::NoProgress { rounds: row });
        }
        if self.rounds > 0 && self.used() >= self.rounds {
            return Next::Stop(Why::RoundsUsed {
                rounds: self.used(),
            });
        }
        Next::Round
    }

    /// Stops it, with the round that goes on, which is then not counted.
    pub fn stop(&mut self, why: Why, now: &str) {
        if let Some(round) = self.log.last_mut().filter(|r| r.ended.is_none()) {
            round.ended = Some(now.to_owned());
            round.stopped = true;
        }
        self.state = State::Stopped;
        self.why = Some(why);
    }

    /// Goes on after a stop. A loop that used up its rounds, or went in circles, is counted
    /// anew; one whose check could not run, or was changed, runs it first, and so does one whose task
    /// was worked on without it.
    pub fn go_on(&mut self) {
        match self.why {
            Some(Why::RoundsUsed { .. } | Why::NoProgress { .. }) => self.count_anew(),
            Some(
                Why::CannotRun { .. }
                | Why::CheckChanged
                | Why::AlreadyPasses
                | Why::Off
                | Why::Moved,
            ) => {
                self.check_first = true;
            }
            _ => {}
        }
        self.state = State::Running;
        self.why = None;
    }

    pub(crate) fn count_anew(&mut self) {
        let last = self.next_round() - 1;
        self.counted_from = last;
        self.stuck_from = last;
    }

    /// Goes on after the review sent the task back: with its rounds counted anew, and a round
    /// before the check, which passed before.
    fn sent_back(&mut self) {
        self.count_anew();
        self.state = State::Running;
        self.why = None;
        self.check_first = false;
    }
}

/// Writes `stage`'s part in the loop into a task's document, whose stage was `from`: a loop
/// ends when its task leaves In Progress, and goes on when the task comes back there: from the
/// review, or after it has passed, with a round; else with its check.
pub(crate) fn moved(document: &mut Value, from: Option<Stage>, to: Stage) {
    let Some(Ok(mut l)) = Loop::of(document) else {
        return;
    };
    if !l.is_on() {
        return;
    }
    if to == Stage::InProgress {
        let left = l.why == Some(Why::Moved);
        // One that passed has nothing to check: whoever takes it back wants more of it.
        if l.state == State::Passed || (left && from == Some(Stage::Review)) {
            l.sent_back();
        } else if left {
            l.go_on();
        } else {
            return;
        }
    } else {
        let left = from == Some(Stage::InProgress) || matches!(to, Stage::Review | Stage::Done);
        if !left || l.state == State::Passed {
            return;
        }
        l.stop(Why::Moved, &now());
    }
    put(document, &l);
}

/// Whether the loop of a task's document decides when it is done, so its builder may not say
/// so.
pub(crate) fn decides(document: &Value) -> bool {
    document["stage"] == Stage::InProgress.as_str()
        && matches!(Loop::of(document), Some(Ok(l)) if l.is_on())
}

/// `Glint task blocked "why"`: the agent stops the loop, since only the person can help.
pub(crate) fn blocked(document: &mut Value, words: &str) -> Result<()> {
    let running = |l: &Loop| l.is_running() && document["stage"] == Stage::InProgress.as_str();
    match Loop::of(document) {
        Some(Ok(mut l)) if running(&l) => {
            let why = Why::Blocked {
                words: words.trim().to_owned(),
            };
            l.stop(why.clone(), &now());
            put(document, &l);
            stop_event(document, &why);
            Ok(())
        }
        _ => Err(Error::Refused(
            "This task has no loop that is running: use `task question` instead".into(),
        )),
    }
}

/// Autostart turned on or off by the person: Stop and Continue of a loop.
pub(crate) fn autostart(document: &mut Value, on: bool) {
    let Some(Ok(mut l)) = Loop::of(document) else {
        return;
    };
    match (l.state, on) {
        (State::Running, false) => l.stop(Why::Stopped, &now()),
        (State::Stopped, true) if l.is_on() => l.go_on(),
        _ => return,
    }
    put(document, &l);
}

pub(crate) fn put(document: &mut Value, l: &Loop) {
    match serde_json::to_value(l) {
        Ok(value) => document["loop"] = value,
        // A struct of strings and numbers has no way to fail.
        Err(err) => log::error!("a loop could not be written: {err}"),
    }
}

pub(crate) fn now() -> String {
    chrono::Local::now().to_rfc3339()
}

pub(crate) fn event(document: &mut Value, mut event: Value) {
    event["task"] = document["number"].clone();
    event["at"] = json!(chrono::Utc::now().timestamp().max(0));
    event["actor"] = json!("Glint");
    if document["activity"]["events"].is_null() {
        document["activity"]["events"] = json!([]);
    }
    if let Some(events) = document["activity"]["events"].as_array_mut() {
        events.push(event);
    }
}

pub(crate) fn stop_event(document: &mut Value, why: &Why) {
    event(document, json!({"kind":"loop-stopped","why":why}));
}

pub(crate) fn output_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(OUTPUTS).join(name)
}

/// The path of what the check of round `n` printed, in the task's folder, or of the check
/// that no round ended with (`None`). The file may be gone: only the last are kept.
pub fn output_file(dir: &Path, round: Option<u32>) -> PathBuf {
    match round {
        Some(n) => output_path(dir, &format!("{n}.txt")),
        None => output_path(dir, CHECK_OUTPUT),
    }
}

/// Whether a file of the task's folder (its path there, with `/`) is a kept output, which the
/// panel shows with its round and not among the task's files.
pub(crate) fn is_output(path: &str) -> bool {
    path.strip_prefix("loop/")
        .and_then(|name| name.strip_suffix(".txt"))
        .is_some_and(|name| name == "check" || name.parse::<u32>().is_ok())
}

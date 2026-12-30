//! What changes the loop of a task in its folder: the record in `task.json`, whose rules are
//! [`crate::rounds`]'s, and the outputs of its checks beside it.
//!
//! Every function that takes a task's folder is one transaction of [`crate::json::update`]:
//! a round that ends and the move to Review it causes are written together, so a reader never
//! sees a loop that passed with its task still in progress.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::loop_check::{CheckEnd, last_line, the_same_output};
use crate::rounds::{
    CHECK_OUTPUT, Checked, KEPT_OUTPUTS, Loop, Next, OUTPUTS, State, Why, event, is_output, now,
    output_path, put, stop_event,
};
use crate::{Error, Result, Stage, json as document};

/// Changes the loop of the task in `dir`; refused when there is none, or it cannot be read.
fn change<T>(dir: &Path, edit: impl FnOnce(&mut Value, &mut Loop) -> Result<T>) -> Result<T> {
    let mut out = None;
    document::update(dir, |v| {
        let mut l = match Loop::of(v) {
            Some(Ok(l)) => l,
            Some(Err(reason)) => {
                return Err(Error::Refused(format!(
                    "task.json: the loop cannot be read: {reason}"
                )));
            }
            None => return Err(Error::Refused("This task has no loop".into())),
        };
        out = Some(edit(v, &mut l)?);
        put(v, &l);
        Ok(())
    })?;
    out.ok_or_else(|| Error::Refused("The loop was not changed".into()))
}

/// Starts a loop on the task in `dir`, or gives a stopped one this check and these rounds
/// (0 is no limit) and goes on. The task starts by itself from here, as with Start Task.
pub fn start(dir: &Path, check: &str, rounds: u32) -> Result<()> {
    let check = check.trim();
    if check.is_empty() {
        return Err(Error::Refused("A loop needs a check".into()));
    }
    document::update(dir, |v| {
        let l = match Loop::of(v) {
            Some(Ok(mut old)) => {
                let other = old.check != check;
                old.go_on();
                if other || old.output.is_none() {
                    old.check_first = true;
                }
                old.count_anew();
                check.clone_into(&mut old.check);
                old.rounds = rounds;
                old
            }
            None => Loop::new(check, rounds),
            Some(Err(reason)) => {
                return Err(Error::Refused(format!(
                    "task.json: the loop cannot be read: {reason}"
                )));
            }
        };
        put(v, &l);
        v["autostart"] = json!(true);
        v["run"]["stopped"] = json!(false);
        v["run"]["failed"] = Value::Null;
        if let Some(run) = v["run"].as_object_mut() {
            run.remove("retry");
        }
        event(v, json!({"kind":"loop-started"}));
        Ok(())
    })
}

/// Changes the most rounds of the loop in `dir` (0 is no limit).
pub fn set_rounds(dir: &Path, rounds: u32) -> Result<()> {
    change(dir, |_, l| {
        l.rounds = rounds;
        Ok(())
    })
}

/// Goes on with a stopped loop, as Start Task does.
pub fn go_on(dir: &Path) -> Result<()> {
    document::change(
        dir,
        &crate::Change::Field("autostart".into(), crate::format::FieldValue::Bool(true)),
    )
}

/// Stops the loop in `dir`: `why` is not the person's Stop, which is Stop Task. A loop that
/// does not run stays as it is.
pub fn stop(dir: &Path, why: &Why) -> Result<()> {
    change(dir, |v, l| {
        if l.is_running() {
            l.stop(why.clone(), &now());
            stop_event(v, why);
        }
        Ok(())
    })
}

/// Turns the loop off: its rounds stay, and the task goes on as an ordinary one.
pub fn turn_off(dir: &Path) -> Result<()> {
    change(dir, |v, l| {
        if l.is_on() {
            l.stop(Why::Off, &now());
            stop_event(v, &Why::Off);
        }
        Ok(())
    })
}

/// Keeps what the person wrote when they sent the task back, for the next round.
pub fn say(dir: &Path, words: &str) -> Result<()> {
    change(dir, |_, l| {
        l.words = Some(words.trim().to_owned()).filter(|w| !w.is_empty());
        Ok(())
    })
}

/// Begins a round of the loop in `dir`, whose check the person gave as `check`, in the task's
/// chat `chat`. `None` when the loop does not run any more, or stops here because the file
/// names another check.
pub fn begin(dir: &Path, check: &str, chat: Option<&str>) -> Result<Option<u32>> {
    change(dir, |v, l| {
        if !goes(v, l, check) {
            return Ok(None);
        }
        Ok(Some(l.begin(chat, &now())))
    })
}

/// Whether the loop still runs with the check the person gave; one that names another stops.
fn goes(v: &mut Value, l: &mut Loop, check: &str) -> bool {
    if !l.is_running() {
        return false;
    }
    if l.check != check {
        l.stop(Why::CheckChanged, &now());
        stop_event(v, &Why::CheckChanged);
        return false;
    }
    true
}

/// Writes down that the setup of the task's worktree began (`true`) or has ended.
pub fn preparing(dir: &Path, begins: bool) -> Result<()> {
    change(dir, |_, l| {
        l.unprepared = begins;
        Ok(())
    })
}

/// Adds to the time the last round stood waiting, when it goes on or was stopped in the wait.
pub fn waited(dir: &Path, time: Duration) -> Result<()> {
    change(dir, |_, l| {
        if let Some(round) = l.log.last_mut().filter(|r| r.ended.is_none() || r.stopped) {
            round.waited = round.waited.saturating_add(time.as_secs());
        }
        Ok(())
    })
}

/// What a round left when its turn had ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Left {
    /// The commits it made.
    pub commits: u32,
    /// Whether work is still uncommitted.
    pub dirty: bool,
}

/// Ends the round that goes on in `dir` with its check, and says what follows, which is
/// written with it: a loop that passed takes the task to Review. `stuck` rounds in a row
/// without progress stop it. `None` when the loop had been stopped meanwhile, or stops here
/// because the file names another check than `check`.
pub fn end_round(
    dir: &Path,
    check: &str,
    left: Left,
    end: &CheckEnd,
    stuck: u32,
) -> Result<Option<Next>> {
    change(dir, |v, l| {
        if !goes(v, l, check) {
            return Ok(None);
        }
        let Some(n) = l.open().map(|r| r.n) else {
            return Ok(None);
        };
        if let CheckEnd::CannotRun(reason) = end {
            let why = Why::CannotRun {
                reason: reason.clone(),
            };
            l.stop(why.clone(), &now());
            stop_event(v, &why);
            return Ok(Some(Next::Stop(why)));
        }
        let Some((exit, late, text)) = end.kept() else {
            return Ok(None);
        };
        let before = l.output.as_deref().and_then(|name| read_output(dir, name));
        let same = before.is_some_and(|before| the_same_output(&before, &text));
        let name = format!("{n}.txt");
        write_output(dir, &name, &text)?;
        forget_outputs(dir, n);
        l.output = Some(name);
        l.words = None;
        if let Some(round) = l.log.last_mut() {
            round.ended = Some(now());
            round.commits = left.commits;
            round.dirty = left.dirty;
            round.exit = exit;
            round.late = late;
            round.last = last_line(&text);
            round.progress = left.commits > 0 && !same;
        }
        let next = l.what_comes_next(stuck);
        settle(v, l, &next);
        Ok(Some(next))
    })
}

/// Writes what follows into the loop and the task.
fn settle(v: &mut Value, l: &mut Loop, next: &Next) {
    match next {
        Next::Round => {}
        Next::Stop(why) => {
            l.stop(why.clone(), &now());
            stop_event(v, why);
        }
        Next::Passed => {
            l.state = State::Passed;
            l.why = None;
            let rounds = l.used();
            event(v, json!({"kind":"loop-passed","rounds":rounds}));
            // The loop is not in the document yet: `change` puts it there after this.
            document::to_stage(v, Stage::Review);
        }
    }
}

/// Writes down the check that ran before a round (`opening`) or by Check Now, in `dir`. The
/// first says what follows: a check that passes before any round leaves the task where it is,
/// and one that passes after some (it could not run then) ends the loop, unless work is
/// uncommitted (`dirty`). Check Now changes nothing but the record.
pub fn end_check(
    dir: &Path,
    check: &str,
    end: &CheckEnd,
    dirty: bool,
    opening: bool,
) -> Result<Option<Next>> {
    change(dir, |v, l| {
        if opening && !goes(v, l, check) {
            return Ok(None);
        }
        if let Some((exit, late, text)) = end.kept() {
            write_output(dir, CHECK_OUTPUT, &text)?;
            l.output = Some(CHECK_OUTPUT.into());
            l.checked = Some(Checked {
                at: now(),
                exit,
                last: last_line(&text),
                late,
            });
        }
        if !opening {
            return Ok(None);
        }
        let next = match end {
            CheckEnd::Stopped => return Ok(None),
            CheckEnd::CannotRun(reason) => Next::Stop(Why::CannotRun {
                reason: reason.clone(),
            }),
            end if !end.passed() || dirty && !l.log.is_empty() => Next::Round,
            _ if l.log.is_empty() => Next::Stop(Why::AlreadyPasses),
            _ => Next::Passed,
        };
        if next == Next::Round {
            l.check_first = false;
        }
        settle(v, l, &next);
        Ok(Some(next))
    })
}

fn read_output(dir: &Path, name: &str) -> Option<String> {
    // The name comes from a file others can write: only a kept output is read.
    if !is_output(&format!("{OUTPUTS}/{name}")) {
        return None;
    }
    std::fs::read_to_string(output_path(dir, name)).ok()
}

/// What the check printed last, for the next round's first message.
pub fn last_output(dir: &Path, l: &Loop) -> String {
    l.output
        .as_deref()
        .and_then(|name| read_output(dir, name))
        .unwrap_or_default()
}

fn write_output(dir: &Path, name: &str, text: &str) -> Result<()> {
    let folder = dir.join(OUTPUTS);
    if folder.is_symlink() {
        return Err(Error::Refused("Invalid task folder".into()));
    }
    std::fs::create_dir_all(&folder).map_err(|e| Error::File(folder.clone(), e))?;
    document::atomic(&folder.join(name), text.as_bytes())
}

/// Removes the outputs of rounds more than [`KEPT_OUTPUTS`] before `n`, and of a longer loop
/// before this one.
fn forget_outputs(dir: &Path, n: u32) {
    let Ok(entries) = std::fs::read_dir(dir.join(OUTPUTS)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let round = name
            .to_str()
            .and_then(|name| name.strip_suffix(".txt"))
            .and_then(|name| name.parse::<u32>().ok());
        if round.is_some_and(|round| round > n || round.saturating_add(KEPT_OUTPUTS) <= n)
            && let Err(err) = std::fs::remove_file(entry.path())
        {
            log::warn!("could not remove {}: {err}", entry.path().display());
        }
    }
}

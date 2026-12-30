//! The check of a task that works in rounds: how it is run through the system's shell, what is kept
//! of what it prints, and when two of them said the same.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use glint_platform::Platform;
use glint_platform::process::Spawn as _;

use crate::shell::{self, Stopper, Waited};

/// The lines of a check's output that are kept, shown and given to the next round: its last.
pub const OUTPUT_LINES: usize = 200;

/// The most of a check's output that is kept, in bytes: 200 lines of a minified file are not
/// something to give an agent.
const OUTPUT_BYTES: usize = 64 * 1024;

/// How long the output is waited for once the check itself has ended: a server it left
/// running holds the pipe for as long as it lives.
const LEFTOVER: Duration = Duration::from_secs(2);

/// How a check ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckEnd {
    /// It ran and ended.
    Ended {
        /// Its exit code; `None` when a signal ended it.
        exit: Option<i32>,
        /// What it printed, stdout and stderr as they came.
        output: String,
    },
    /// It ran longer than it was given, and was ended.
    TooLong {
        /// How long it was given.
        given: Duration,
        /// What it had printed.
        output: String,
    },
    /// The shell could not start, or did not find the command.
    CannotRun(String),
    /// Stop ended it.
    Stopped,
}

impl CheckEnd {
    /// The exit, the time it was given when that ran out, and the text kept; `None` for a
    /// check that did not run to an end.
    pub(crate) fn kept(&self) -> Option<(Option<i32>, Option<u64>, String)> {
        match self {
            CheckEnd::Ended { exit, output } => Some((*exit, None, tail(output))),
            CheckEnd::TooLong { given, output } => {
                let late = format!("The check ran longer than {}", time_in_words(*given));
                let output = tail(output);
                let text = if output.is_empty() {
                    late
                } else {
                    format!("{output}\n{late}")
                };
                Some((None, Some(given.as_secs()), text))
            }
            CheckEnd::CannotRun(_) | CheckEnd::Stopped => None,
        }
    }

    /// Whether it says that the work is done.
    pub fn passed(&self) -> bool {
        matches!(self, CheckEnd::Ended { exit: Some(0), .. })
    }
}

/// "45 s", "30 min", "1 h 30 min".
fn time_in_words(time: Duration) -> String {
    let secs = time.as_secs();
    if secs < 60 || !secs.is_multiple_of(60) && secs < 600 {
        return format!("{secs} s");
    }
    match (secs / 3600, secs / 60 % 60) {
        (0, min) => format!("{min} min"),
        (h, 0) => format!("{h} h"),
        (h, min) => format!("{h} h {min} min"),
    }
}

/// Runs the check `command` through the system's shell in `folder`, the task's worktree, for
/// at most `timeout`. `env` is what the project's terminal adds to the environment, and
/// `GLINT_TASK` names the task's folder, `task`. `stopper` ends it from outside, with
/// everything it started. Blocking: run it off the UI thread.
pub fn run_check(
    command: &str,
    folder: &Path,
    task: &Path,
    env: &BTreeMap<String, Option<String>>,
    timeout: Duration,
    stopper: &Stopper,
) -> CheckEnd {
    if stopper.is_stopped() {
        return CheckEnd::Stopped;
    }
    if Platform::native().command_not_found().is_none()
        && let Some(word) = missing_command(command, folder, env)
    {
        return CheckEnd::CannotRun(format!("{word}: command not found"));
    }
    let cannot = |err: std::io::Error| CheckEnd::CannotRun(err.to_string());
    let mut child_command = shell::command(command, folder, env);
    child_command.env("GLINT_TASK", task).stdin(Stdio::null());
    // One pipe for both, so the lines stay in the order they were printed.
    let mut pipe = match std::io::pipe().and_then(|(read, write)| {
        child_command.stdout(write.try_clone()?).stderr(write);
        Ok(read)
    }) {
        Ok(pipe) => pipe,
        Err(err) => return cannot(err),
    };
    let started = child_command.spawn_alone();
    // It holds the pipe's other end, which would never close.
    drop(child_command);
    let mut child = match started {
        Ok(child) => child,
        Err(err) => return cannot(err),
    };
    let text: Arc<Mutex<Vec<u8>>> = Arc::default();
    let (done, ended) = mpsc::channel::<()>();
    let printed = text.clone();
    std::thread::spawn(move || {
        let _done = done;
        let mut buffer = [0; 8 * 1024];
        while let Ok(n @ 1..) = pipe.read(&mut buffer) {
            let mut text = printed.lock().unwrap_or_else(PoisonError::into_inner);
            text.extend_from_slice(&buffer[..n]);
            if text.len() > 4 * OUTPUT_BYTES {
                let from = text.len() - 2 * OUTPUT_BYTES;
                text.drain(..from);
            }
        }
    });
    let waited = shell::wait(&mut child, timeout, stopper);
    // The channel closes when the pipe does; a program the check left running keeps it open.
    if ended.recv_timeout(LEFTOVER) == Err(mpsc::RecvTimeoutError::Timeout) {
        log::info!("a check ended and left something running that holds its output");
    }
    let output = {
        let text = text.lock().unwrap_or_else(PoisonError::into_inner);
        tail(&String::from_utf8_lossy(&text))
    };
    match waited {
        Waited::Stopped => CheckEnd::Stopped,
        Waited::TooLong => CheckEnd::TooLong {
            given: timeout,
            output,
        },
        Waited::Failed(err) => cannot(err),
        Waited::Ended(status) => {
            let exit = status.code();
            let not_found = Platform::native().command_not_found().unwrap_or_default();
            if exit.is_some_and(|code| not_found.contains(&code)) {
                let reason = last_line(&output);
                return CheckEnd::CannotRun(if reason.is_empty() {
                    format!("{command}: command not found")
                } else {
                    reason
                });
            }
            CheckEnd::Ended { exit, output }
        }
    }
}

/// The program `command` starts with, when it is nowhere: for a shell that ends the same way
/// for a command it does not find as for one that failed.
fn missing_command(
    command: &str,
    folder: &Path,
    env: &BTreeMap<String, Option<String>>,
) -> Option<String> {
    let var = |name: &str| {
        env.iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map_or_else(
                || std::env::var(name).ok(),
                |(_, value)| value.as_ref().cloned(),
            )
    };
    let path = var("PATH").unwrap_or_default();
    let endings = var("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
    let folders: Vec<PathBuf> = std::iter::once(folder.to_path_buf())
        .chain(std::env::split_paths(&path))
        .collect();
    let endings: Vec<&str> = endings.split(';').collect();
    first_word_missing(command, &folders, &endings)
}

/// What `cmd.exe` runs itself, without a program.
const CMD_WORDS: &[&str] = &[
    "assoc", "break", "call", "cd", "chdir", "cls", "color", "copy", "date", "del", "dir", "echo",
    "endlocal", "erase", "exit", "for", "ftype", "goto", "if", "md", "mkdir", "mklink", "move",
    "path", "pause", "popd", "prompt", "pushd", "rd", "rem", "ren", "rename", "rmdir", "set",
    "setlocal", "shift", "start", "time", "title", "type", "ver", "verify", "vol",
];

/// The first word of `command` when none of `folders` has a program of that name, with one of
/// `endings` or its own. A word that is not plainly a program's name (a variable, a bracket)
/// is taken to be there.
pub fn first_word_missing(command: &str, folders: &[PathBuf], endings: &[&str]) -> Option<String> {
    let command = command.trim_start();
    let word = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => command
            .split(|c: char| c.is_whitespace() || "&|<>".contains(c))
            .next()?,
    };
    let plain = |c: char| c.is_alphanumeric() || " _-./\\:+".contains(c);
    if word.is_empty() || !word.chars().all(plain) {
        return None;
    }
    if CMD_WORDS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(word))
    {
        return None;
    }
    let there = folders.iter().any(|folder| {
        let file = folder.join(word);
        file.is_file()
            || endings
                .iter()
                .any(|ending| folder.join(format!("{word}{ending}")).is_file())
    });
    (!there).then(|| word.to_owned())
}

/// The end of a check's output as it is kept: without colours, a line that was written over
/// (a progress bar) as it stood last, at most [`OUTPUT_LINES`] lines.
fn tail(text: &str) -> String {
    let plain = without_colours(text);
    let lines: Vec<&str> = plain
        .trim_end()
        .lines()
        .map(|line| {
            line.rsplit('\r')
                .find(|part| !part.trim().is_empty())
                .unwrap_or_default()
                .trim_end()
        })
        .collect();
    let mut kept = lines[lines.len().saturating_sub(OUTPUT_LINES)..].join("\n");
    if kept.len() > OUTPUT_BYTES {
        let mut from = kept.len() - OUTPUT_BYTES;
        while !kept.is_char_boundary(from) {
            from += 1;
        }
        kept.drain(..from);
    }
    kept
}

/// Whether two checks said the same. Colours, dates, times and durations are taken out and
/// the lines are sorted, since tests report in any order and never in the same time.
pub fn the_same_output(a: &str, b: &str) -> bool {
    comparable(a) == comparable(b)
}

/// The last line of `text` that is not empty, trimmed.
pub(crate) fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// `text` without the sequences a terminal takes as orders: colours, links, titles.
fn without_colours(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if !c.is_control() || matches!(c, '\n' | '\r' | '\t') {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            // `ESC [ … letter`
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            // `ESC ] … BEL`, or `ESC ] … ESC \`
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            // `ESC ( B` and the like name a character set with one more character.
            Some('(' | ')' | '#') => {
                chars.next();
            }
            _ => {}
        }
    }
    out
}

fn comparable(text: &str) -> Vec<String> {
    let plain = without_colours(text);
    let mut lines: Vec<String> = plain
        .lines()
        .map(|line| {
            without_times(line)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|line| !line.is_empty())
        .collect();
    lines.sort_unstable();
    lines
}

/// `line` with each date, clock time and duration taken out.
fn without_times(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let before = out.chars().next_back();
        let starts = c.is_ascii_digit()
            && !before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | '/'));
        // `main.rs:12:34` is a place in a file, not a time.
        let time = || clock(rest).filter(|_| before != Some(':'));
        if starts && let Some(length) = date(rest).or_else(time).or_else(|| lasted(rest)) {
            out.push('~');
            rest = &rest[length..];
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// How many digits `text` starts with.
fn digits(text: &str) -> usize {
    text.bytes().take_while(u8::is_ascii_digit).count()
}

/// The end of a word: what follows is not a part of it.
fn ends(text: &str) -> bool {
    !text
        .chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// The length of the date `text` starts with, `2026-12-26`, and of the time joined to it by
/// `T`.
fn date(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let shape = bytes.len() >= 10
        && bytes[..10].iter().enumerate().all(|(i, b)| match i {
            4 | 7 => matches!(b, b'-' | b'/'),
            _ => b.is_ascii_digit(),
        });
    if !shape {
        return None;
    }
    let rest = &text[10..];
    if let Some(time) = rest.strip_prefix('T')
        && let Some(length) = clock(time)
    {
        return Some(11 + length);
    }
    ends(rest).then_some(10)
}

/// The length of the clock time `text` starts with: `9:05`, `09:05:33`, `09:05:33.120`, with
/// its zone (`Z`, `+02:00`) when it has one.
fn clock(text: &str) -> Option<usize> {
    let part = |from: usize, most: u32| {
        let two = text.get(from..from + 2)?;
        (digits(two) == 2 && two.parse::<u32>().ok()? < most).then_some(from + 2)
    };
    let hours = digits(text);
    if !(1..=2).contains(&hours) || text[..hours].parse::<u32>().ok()? > 23 {
        return None;
    }
    let colon = |at: usize| text[at..].starts_with(':');
    if !colon(hours) {
        return None;
    }
    let mut end = part(hours + 1, 60)?;
    if colon(end) {
        end = part(end + 1, 61)?;
        if text[end..].starts_with(['.', ',']) {
            let fraction = digits(&text[end + 1..]);
            if fraction > 0 {
                end += 1 + fraction;
            }
        }
    }
    if text[end..].starts_with('Z') {
        end += 1;
    } else if text[end..].starts_with(['+', '-'])
        && let Some(zone) = part(end + 1, 24)
    {
        let minutes = zone + usize::from(colon(zone));
        if let Some(after) = part(minutes, 60) {
            end = after;
        }
    }
    (ends(&text[end..]) && !text[end..].starts_with(':')).then_some(end)
}

/// The length of the duration `text` starts with: `12ms`, `0.53s`, `1m23s`, `1h 2m`, `3.2 s`,
/// `5 seconds`.
fn lasted(text: &str) -> Option<usize> {
    let mut end = 0;
    loop {
        // A second part may stand after a space: `1m 23s`.
        let from = if end > 0 && text[end..].starts_with(' ') {
            end + 1
        } else {
            end
        };
        let Some(length) = one_lasted(&text[from..]) else {
            break;
        };
        end = from + length;
        if text[end..].starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        if !ends(&text[end..]) {
            return None;
        }
    }
    (end > 0 && ends(&text[end..])).then_some(end)
}

/// The length of a number and its unit of time.
fn one_lasted(text: &str) -> Option<usize> {
    const JOINED: &[&str] = &["ms", "µs", "μs", "us", "ns", "s", "m", "h"];
    const APART: &[&str] = &[
        "ms", "µs", "μs", "us", "ns", "s", "sec", "secs", "second", "seconds", "min", "mins",
        "minute", "minutes", "hour", "hours",
    ];
    let mut number = digits(text);
    if number == 0 {
        return None;
    }
    if text[number..].starts_with(['.', ',']) {
        let fraction = digits(&text[number + 1..]);
        if fraction > 0 {
            number += 1 + fraction;
        }
    }
    let rest = &text[number..];
    let (space, units) = match rest.strip_prefix(' ') {
        Some(rest) => ((1, rest), &[APART][..]),
        None => ((0, rest), &[JOINED, APART][..]),
    };
    let (skipped, rest) = space;
    let unit = units
        .iter()
        .flat_map(|list| list.iter())
        .filter(|unit| {
            rest.strip_prefix(**unit)
                .is_some_and(|after| ends(after) || after.starts_with(|c: char| c.is_ascii_digit()))
        })
        .map(|unit| unit.len())
        .max()?;
    Some(number + skipped + unit)
}

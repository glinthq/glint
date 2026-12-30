//! Runs of a template: the run task made from a template, and the template's `## Runs` section, one
//! line per run.
//!
//! A run's line is `- 2026-12-17 09:00: run 112`, with ` (by hand)` or
//! ` (caught up, 3 missed)` after the number, and `, nothing changed` once a run that changed
//! nothing closed itself. The time is local and is the due time the run was made for.

use std::path::Path;

use crate::format::{self, FieldValue, TaskFile};
use crate::schedule::{Zone, parse_local};
use crate::{Config, Result, TASK_FILE, folder_name, format_number, slug_of};

/// The heading of a template's runs.
pub const RUNS_HEADING: &str = "Runs";

/// How much of a gate's output goes into a run, in characters.
pub const GATE_OUTPUT_LIMIT: usize = 4_000;

/// The keys a run does not take from its template.
pub const NOT_COPIED: &[&str] = &[
    "every",
    "gate",
    "paused",
    "stage",
    "ready",
    "branch",
    "created",
    "from",
    "autostart",
];

/// The keys of a `task.json` that tell of one task, its work and its place: a run has its own.
const OF_ONE_TASK: &[&str] = &[
    "version",
    "number",
    "title",
    "docs",
    "steps",
    "review",
    "reviewed",
    "chats",
    "activity",
    "run",
    "loop",
    "issue",
    "position",
    "done",
    "branch_start",
    "pull_request",
    "rounds_sent_back",
    "sent_open",
    "unlinked",
];

/// The spec in a task's folder.
const SPEC_FILE: &str = "spec.md";

/// How a run came to be made, for its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// Its due time came.
    OnTime,
    /// Run Now.
    ByHand,
    /// Several due times passed while Glint was closed or the computer slept: this many.
    CaughtUp(u32),
}

/// A line of `## Runs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunLine {
    /// The local time as written, `2026-12-17 09:00`.
    pub when: String,
    /// The run's number, when the line names one.
    pub run: Option<u32>,
    /// Made by Run Now: its time is not a due time.
    pub by_hand: bool,
    /// The run changed nothing and closed itself.
    pub nothing_changed: bool,
    /// The line's whole text, without the `- `.
    pub text: String,
}

impl RunLine {
    /// Reads one item of `## Runs`; `None` when it does not start with a time.
    pub fn parse(item: &str) -> Option<RunLine> {
        let item = item.trim();
        // `YYYY-MM-DD HH:MM` is 16 characters, then `:`.
        let when = item.get(..16)?;
        if !item[16..].starts_with(':')
            || chrono::NaiveDateTime::parse_from_str(when, "%Y-%m-%d %H:%M").is_err()
        {
            return None;
        }
        let rest = item[17..].trim();
        let run = rest
            .strip_prefix("run ")
            .map(|r| r.bytes().take_while(u8::is_ascii_digit).collect::<Vec<_>>())
            .and_then(|digits| String::from_utf8(digits).ok())
            .and_then(|digits| digits.parse().ok());
        Some(RunLine {
            when: when.to_owned(),
            run,
            by_hand: rest.contains("(by hand)"),
            nothing_changed: rest.contains(", nothing changed"),
            text: item.to_owned(),
        })
    }
}

/// The line for a new run: `2026-12-17 09:00: run 112 (by hand)`.
pub fn run_line(when: &str, run: u32, made: Made) -> String {
    let made = match made {
        Made::OnTime => String::new(),
        Made::ByHand => " (by hand)".to_owned(),
        Made::CaughtUp(missed) => format!(" (caught up, {missed} missed)"),
    };
    format!("{when}: run {}{made}", format_number(run))
}

/// The lines of a template's `## Runs`, oldest first.
pub fn runs_lines(file: &TaskFile) -> Vec<RunLine> {
    let Some(section) = file
        .sections
        .iter()
        .find(|s| s.heading.eq_ignore_ascii_case(RUNS_HEADING))
    else {
        return Vec::new();
    };
    section
        .body
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let item = line
                .strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))?;
            RunLine::parse(item)
        })
        .collect()
}

/// The last time the schedule was due: the latest of the last `## Runs` line made on time or
/// by a catch-up (a line made by hand is no due time) and `kept`, the time this machine
/// keeps for a gate that said "nothing to do" or a template it first saw or resumed.
pub fn last_due(lines: &[RunLine], kept: Option<i64>, zone: &dyn Zone) -> Option<i64> {
    let from_lines = lines
        .iter()
        .rev()
        .find(|line| !line.by_hand)
        .and_then(|line| parse_local(&line.when, zone));
    match (from_lines, kept) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// `text` with `line` added at the end of `## Runs`, which is made at the end of the file
/// when it is missing.
pub fn add_run_line(text: &str, line: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let line = line.trim().replace(['\r', '\n'], " ");
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let Some((start, end)) = section_range(&lines) else {
        let mut out = text.to_owned();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(newline);
        }
        if !out.trim().is_empty() && !out.ends_with(&format!("{newline}{newline}")) {
            out.push_str(newline);
        }
        out.push_str(&format!(
            "## {RUNS_HEADING}{newline}{newline}- {line}{newline}"
        ));
        return out;
    };
    let last = (start + 1..end)
        .rev()
        .find(|&i| !lines[i].trim().is_empty());
    let at = last.unwrap_or(start) + 1;
    let mut out = String::with_capacity(text.len() + line.len() + 4);
    lines[..at].iter().for_each(|l| out.push_str(l));
    if !out.ends_with('\n') {
        out.push_str(newline);
    }
    if last.is_none() {
        out.push_str(newline);
    }
    out.push_str(&format!("- {line}{newline}"));
    if at < lines.len() && !lines[at].trim().is_empty() {
        out.push_str(newline);
    }
    lines[at..].iter().for_each(|l| out.push_str(l));
    out
}

/// `text` with the `## Runs` line of the run `run` replaced by `line`; unchanged when no
/// line names it.
pub fn set_run_line(text: &str, run: u32, line: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let Some((start, end)) = section_range(&lines) else {
        return text.to_owned();
    };
    let found = (start + 1..end).rev().find(|&i| {
        let item = lines[i].trim();
        item.strip_prefix("- ")
            .and_then(RunLine::parse)
            .is_some_and(|parsed| parsed.run == Some(run))
    });
    let Some(at) = found else {
        return text.to_owned();
    };
    let ending = if lines[at].ends_with("\r\n") {
        "\r\n"
    } else if lines[at].ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let mut out = String::with_capacity(text.len() + line.len());
    lines[..at].iter().for_each(|l| out.push_str(l));
    out.push_str(&format!("- {}{ending}", line.trim()));
    lines[at + 1..].iter().for_each(|l| out.push_str(l));
    out
}

/// The line of a run that closed itself: its line with `, nothing changed`, and the first
/// line of the run's last decision when it has one.
pub fn nothing_changed_line(line: &RunLine, decision: Option<&str>) -> String {
    let mut text = format!("{}, nothing changed", line.text.trim());
    if let Some(decision) = decision.and_then(|d| d.lines().next()).map(str::trim)
        && !decision.is_empty()
    {
        text.push_str(": ");
        text.push_str(decision);
    }
    text
}

/// The `## Runs` heading's line and the line its section ends at.
fn section_range(lines: &[&str]) -> Option<(usize, usize)> {
    let is_heading = |line: &str| {
        let t = line.trim_end_matches(['\n', '\r']);
        t.starts_with("# ") || t.starts_with("## ")
    };
    let mut fence = false;
    let mut start = None;
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence || !is_heading(line) {
            continue;
        }
        if let Some(start) = start {
            return Some((start, i));
        }
        let heading = line.trim_end_matches(['\n', '\r']);
        if heading
            .strip_prefix("## ")
            .is_some_and(|h| h.trim().eq_ignore_ascii_case(RUNS_HEADING))
        {
            start = Some(i);
        }
    }
    start.map(|start| (start, lines.len()))
}

/// The `task.md` of a run of the template `template` (its number), whose `task.md` is
/// `template_text`: the template's title and `date`, its description, the gate's output under
/// `## Gate output`, every front matter key but [`NOT_COPIED`], then `from`,
/// `stage: in-progress`, `autostart: true` and `created`, and the three sections empty.
pub fn make_run(
    template_text: &str,
    template: u32,
    gate_output: Option<&str>,
    date: &str,
) -> String {
    let file = TaskFile::parse(template_text);
    let newline = "\n";
    // The front matter as written, without the keys a run does not take.
    let mut front = front_matter_of(template_text);
    for key in NOT_COPIED {
        front = format::remove_field(&front, key);
    }
    front = format::set_field(&front, "from", &FieldValue::Text(format_number(template)));
    front = format::set_field(&front, "stage", &FieldValue::Text("in-progress".into()));
    front = format::set_field(&front, "autostart", &FieldValue::Bool(true));
    front = format::set_field(&front, "created", &FieldValue::Text(date.to_owned()));
    let front = front.replace("\r\n", "\n");

    let title = file.title_or_slug("");
    let mut out = front;
    out.push_str(&format!("# {title} — {date}{newline}"));
    if !file.description.is_empty() {
        out.push_str(newline);
        out.push_str(&file.description.replace("\r\n", "\n"));
        out.push_str(newline);
    }
    if let Some(output) = gate_output
        .map(str::trim_end)
        .filter(|o| !o.trim().is_empty())
    {
        out.push_str(&format!(
            "{newline}## Gate output{newline}{newline}```{newline}"
        ));
        let cut: String = output.chars().take(GATE_OUTPUT_LIMIT).collect();
        out.push_str(cut.trim_end());
        out.push_str(&format!("{newline}```{newline}"));
        if output.chars().count() > GATE_OUTPUT_LIMIT {
            out.push_str(&format!(
                "{newline}(The output was cut at {} characters.){newline}",
                GATE_OUTPUT_LIMIT
            ));
        }
    }
    for kind in format::SectionKind::ALL {
        out.push_str(&format!("{newline}## {}{newline}", kind.heading()));
    }
    out
}

/// The front matter of `text`, its `---` lines included; an empty block when it has none.
fn front_matter_of(text: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let first = lines
        .first()
        .map(|l| l.trim_start_matches('\u{feff}').trim_end());
    if first != Some("---") {
        return "---\n---\n".to_owned();
    }
    let Some(close) = (1..lines.len()).find(|&i| matches!(lines[i].trim_end(), "---" | "..."))
    else {
        return "---\n---\n".to_owned();
    };
    let mut out: String = lines[..=close].concat();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.trim_start_matches('\u{feff}').to_owned()
}

/// The folder of a run numbered `number` of the template whose folder is `template_name`:
/// `112-nightly-deps`.
pub fn run_folder(number: u32, template_name: &str) -> String {
    let slug = slug_of(template_name);
    if slug.is_empty() {
        folder_name(number, "run")
    } else {
        format!("{}-{slug}", format_number(number))
    }
}

/// Makes a run of the template `template` (its number and folder name, and its `task.md`) in the
/// main checkout `project`, with the next number. Gives the run's number and folder name. Blocking:
/// the number is looked for over every branch.
pub fn write_run(
    project: &Path,
    config: &Config,
    template: (u32, &str),
    template_text: &str,
    gate_output: Option<&str>,
    date: &str,
) -> Result<(u32, String)> {
    // Two templates due at the same minute write their runs at once: the number is taken and
    // its folder made under one lock, so they cannot take the same number.
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _writing = WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let number = crate::next_number(project, config)?;
    let name = run_folder(number, template.1);
    let folder = project.join(&config.folder).join(&name);
    std::fs::create_dir_all(&folder)?;
    let source = project.join(&config.folder).join(template.1);
    if source.join(crate::json::FILE).is_file() {
        let doc = crate::json::read(&source)?;
        let file = crate::json::task(&source);
        let text = make_run(
            &format!(
                "# {}\n\n{}",
                file.title_or_slug(template.1),
                file.description
            ),
            template.0,
            gate_output,
            date,
        );
        crate::json::create(&folder, number, &text, None)?;
        crate::json::update(&folder, |v| {
            // Keys Glint does not know come along, as they do from a `task.md`.
            let known = |key: &str| NOT_COPIED.contains(&key) || OF_ONE_TASK.contains(&key);
            for (key, value) in doc.as_object().into_iter().flatten() {
                if !known(key) {
                    v[key] = value.clone();
                }
            }
            // The run's folder is beside the template's: a link out of one is the same link in
            // the other, and the template's own `spec.md` stays where it is.
            // A template that names none may have it in its folder all the same.
            let beside = source.join(SPEC_FILE).is_file().then_some(SPEC_FILE);
            if let Some(spec) = doc["docs"]["spec"].as_str().or(beside) {
                v["docs"]["spec"] = if spec.starts_with("../") {
                    serde_json::json!(spec)
                } else {
                    serde_json::json!(format!("../{}/{spec}", template.1))
                };
            }
            Ok(())
        })?;
        return Ok((number, name));
    }
    let mut text = make_run(template_text, template.0, gate_output, date);
    if TaskFile::parse(&text).fields.spec.is_none() && source.join(SPEC_FILE).is_file() {
        // From the project's root, as a `spec:` line is read, with `/` on every system.
        let spec = config.folder.join(template.1).join(SPEC_FILE);
        let spec = spec.to_string_lossy().replace('\\', "/");
        text = format::set_field(&text, "spec", &FieldValue::Text(spec));
    }
    std::fs::write(folder.join(TASK_FILE), text)?;
    crate::ensure_readme(project, config).ok();
    Ok((number, name))
}

/// How a template's gate ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateEnd {
    /// Exit 0: make the run, with what the gate printed.
    Run(String),
    /// Exit 1: nothing to do.
    NothingToDo,
    /// Any other exit, a time-out, or a command that could not start: what happened, in a
    /// line, with the first line of its errors.
    Failed(String),
}

/// Runs the gate `command` through the system's shell in `folder` (the main checkout), with
/// `GLINT_TASK` set to `template` and at most `timeout`. `env` is what the project's terminal
/// adds to the environment (`terminal.integrated.env.*`; `None` takes a variable out).
/// Blocking: run it off the UI thread.
pub fn run_gate(
    command: &str,
    folder: &Path,
    template: u32,
    env: &std::collections::BTreeMap<String, Option<String>>,
    timeout: std::time::Duration,
) -> GateEnd {
    use std::io::Read as _;
    use std::process::Stdio;

    use glint_platform::process::Spawn as _;

    let mut child_command = crate::shell::command(command, folder, env);
    child_command
        .env("GLINT_TASK", format_number(template))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match child_command.spawn_alone() {
        Ok(child) => child,
        Err(err) => return GateEnd::Failed(format!("the gate could not start: {err}")),
    };
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut pipe) = pipe {
                pipe.read_to_end(&mut text).ok();
            }
            String::from_utf8_lossy(&text).into_owned()
        })
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    );
    let status = match crate::shell::wait(&mut child, timeout, &crate::shell::Stopper::default()) {
        crate::shell::Waited::Ended(status) => Some(status),
        crate::shell::Waited::TooLong | crate::shell::Waited::Stopped => None,
        crate::shell::Waited::Failed(err) => {
            return GateEnd::Failed(format!("the gate could not be waited for: {err}"));
        }
    };
    let out = stdout.join().unwrap_or_default();
    let err = stderr.join().unwrap_or_default();
    let first_error = err
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| format!(": {l}"))
        .unwrap_or_default();
    match status.map(|s| s.code()) {
        None => GateEnd::Failed(format!("the gate ran longer than {} s", timeout.as_secs())),
        Some(Some(0)) => GateEnd::Run(out),
        Some(Some(1)) => GateEnd::NothingToDo,
        // `sh` says 127 for a command it can't find.
        Some(Some(code)) => GateEnd::Failed(format!("the gate exited with {code}{first_error}")),
        Some(None) => GateEnd::Failed(format!("the gate was stopped{first_error}")),
    }
}

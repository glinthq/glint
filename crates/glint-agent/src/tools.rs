//! How a tool call reads in the chat: one sentence that says what happened
//! ("Read src/main.rs", "Running cargo test", "Failed to edit lib.rs"), a short
//! detail ("+4 −2", "12 results"), and the body shown when the line is expanded
//! (a command's output, an edit's diff, a to-do list).

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_platform::Platform;
use glint_platform::num::saturate;
use serde_json::Value;

pub use crate::amounts::format_duration;
use crate::paths;
use crate::protocol::AGENT_STEP;
use crate::thread::{Entry, EntryKind, ToolCall, ToolStatus};
use crate::workflow::{self, WORKFLOW_TOOL, WorkflowState};

/// The step a picture Codex makes shows as.
pub(crate) const PICTURE: &str = "MadePicture";

/// The step a review of Codex's shows as.
pub(crate) const REVIEW: &str = "Review";

/// What kind of step a tool call is (the UI picks the icon).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Edit,
    Write,
    Command,
    Search,
    Find,
    Fetch,
    WebSearch,
    Agent,
    /// A Workflow run of Claude Code's: its block follows the run.
    Workflow,
    Todos,
    Plan,
    Question,
    Skill,
    /// A picture the agent made.
    Picture,
    /// A review by the agent's own reviewer.
    Review,
    Other,
}

/// A line of an edit's diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Context,
    Added,
    Removed,
    /// A gap between hunks.
    Gap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    pub text: String,
    pub state: TodoState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodoState {
    Pending,
    InProgress,
    Done,
}

/// What an expanded tool line shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolBody {
    None,
    /// A shell command and what it printed.
    Command {
        command: String,
        output: String,
    },
    Diff(Vec<DiffLine>),
    /// Plain output (file contents, search hits, an error).
    Text(String),
    Todos(Vec<Todo>),
    /// Markdown (a plan, a subagent's report).
    Markdown(String),
    /// A picture the agent made: its file, or none when only its bytes came ([`picture_bytes`]).
    Picture(Option<String>),
}

/// The plan's limit on pictures, which a picture was not made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PictureLimit {
    /// When it goes, in seconds since 1970, if the agent said.
    pub resets_at: Option<u64>,
}

impl PictureLimit {
    /// When the limit goes.
    pub fn resets(&self) -> Option<SystemTime> {
        UNIX_EPOCH.checked_add(Duration::from_secs(self.resets_at?))
    }

    /// What the step says, in English.
    pub(crate) fn text(&self) -> String {
        let used_up = "The plan's limit for pictures is used up.";
        match self.resets() {
            Some(at) => format!(
                "{used_up} It resets at {}.",
                crate::usage::LocalTime::of(at).clock()
            ),
            None => used_up.into(),
        }
    }
}

/// Why `call`, a picture, failed, when it was the plan's limit.
pub fn picture_limit(call: &ToolCall) -> Option<PictureLimit> {
    let structured = call.result.as_ref()?.structured.as_ref()?;
    (call.name == PICTURE && structured.get("limit").is_some()).then(|| PictureLimit {
        resets_at: structured.get("resetsAt").and_then(Value::as_u64),
    })
}

/// The bytes of the picture `call` made, as base64, when Codex saved no file.
pub fn picture_bytes(call: &ToolCall) -> Option<&str> {
    let structured = call.result.as_ref()?.structured.as_ref()?;
    (call.name == PICTURE)
        .then(|| structured.get("data")?.as_str())
        .flatten()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolView {
    pub kind: ToolKind,
    /// The whole sentence, status included.
    pub title: String,
    /// Secondary text after the title.
    pub detail: Option<String>,
    /// The file the step is about, absolute (a click opens it).
    pub path: Option<String>,
    /// The lines of that file the body shows, 1-based and inclusive: what an
    /// edit's hunks span in the changed file, a written file's whole length.
    pub lines: Option<(u32, u32)>,
    pub body: ToolBody,
}

fn str_field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// `path` as the chat shows it: relative to the project, `~` for home (`~/…`,
/// on Windows `~\…`).
pub fn display_path(path: &str, root: Option<&Path>) -> String {
    let root = root.map(Path::to_string_lossy);
    let home = dirs::home_dir();
    display_path_on(
        path,
        root.as_deref(),
        home.as_deref().and_then(Path::to_str),
        writes(root.as_deref().unwrap_or(path)),
    )
}

/// The system that writes `path`: a chat on a paired machine names the files there, and that
/// machine may be Windows while this one is a Mac. A path that says nothing is this system's.
fn writes(path: &str) -> Platform {
    if paths::starts_with_drive(path) || path.starts_with(r"\\") {
        Platform::Windows
    } else if path.starts_with('/') && Platform::native().is_windows() {
        Platform::Linux
    } else {
        Platform::native()
    }
}

/// The name of the file at `path`, which this machine or a paired one wrote.
pub fn file_name(path: &str) -> &str {
    let name = match writes(path).is_windows() {
        true => path.rsplit(['/', '\\']).next(),
        false => path.rsplit('/').next(),
    };
    name.filter(|name| !name.is_empty()).unwrap_or(path)
}

/// [`display_path`] by `platform`'s rules, with the home folder given.
fn display_path_on(
    path: &str,
    root: Option<&str>,
    home: Option<&str>,
    platform: Platform,
) -> String {
    // A path the app made with `canonicalize` starts with `\\?\` on Windows;
    // the ones a CLI reports never do. Compared without it, a file of the
    // project is told relative to the project either way.
    let path = paths::strip_verbatim(path, platform);
    if let Some(root) = root
        && let Some(relative) =
            paths::below(&path, &paths::strip_verbatim(root, platform), platform)
    {
        return if relative.is_empty() {
            ".".into()
        } else {
            relative.to_string()
        };
    }
    if let Some(home) = home
        && let Some(relative) =
            paths::below(&path, &paths::strip_verbatim(home, platform), platform)
    {
        return format!("~{}{relative}", platform.path_separator());
    }
    path.into_owned()
}

/// The first line of `text`, cut to `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    if line.chars().count() > max {
        let cut: String = line.chars().take(max.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    } else {
        line.to_string()
    }
}

/// "Read" / "Reading" / "Failed to read" + the subject.
fn sentence(status: ToolStatus, done: &str, running: &str, failed: &str, subject: &str) -> String {
    let verb = match status {
        ToolStatus::Preparing | ToolStatus::Running => running,
        ToolStatus::Done => done,
        ToolStatus::Failed => failed,
        ToolStatus::Denied => {
            return format!("Declined: {} {subject}", infinitive(failed))
                .trim()
                .to_string();
        }
        ToolStatus::Stopped => {
            return format!("Stopped: {} {subject}", infinitive(failed))
                .trim()
                .to_string();
        }
    };
    format!("{verb} {subject}").trim().to_string()
}

/// "Failed to read" → "read".
fn infinitive(failed: &str) -> &str {
    failed.strip_prefix("Failed to ").unwrap_or(failed)
}

fn line_count(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.lines().count()
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The diff of an edit: the CLI's structured patch when it has arrived, else
/// the call's own old and new text. With it, the lines it spans in the changed
/// file (see [`ToolView::lines`]), when they are known.
fn edit_diff(call: &ToolCall) -> (Vec<DiffLine>, Option<(u32, u32)>) {
    // Codex names an edit by its hunks from the start (the call's `patch`).
    let hunks = call
        .result
        .as_ref()
        .and_then(|result| result.structured.as_ref())
        .and_then(|structured| structured.get("structuredPatch"))
        .or_else(|| call.input.get("patch"))
        .and_then(Value::as_array)
        .filter(|hunks| !hunks.is_empty());
    if let Some(hunks) = hunks {
        let mut lines = Vec::new();
        let mut span: Option<(u32, u32)> = None;
        for (index, hunk) in hunks.iter().enumerate() {
            let number = |key: &str| hunk.get(key).and_then(Value::as_u64).map(saturate::<u32>);
            if let Some(start) = number("newStart").filter(|start| *start > 0) {
                // A hunk that only removes lines still points at one.
                let end = start.saturating_add(number("newLines").unwrap_or(1).max(1) - 1);
                span = Some(match span {
                    Some((first, last)) => (first.min(start), last.max(end)),
                    None => (start, end),
                });
            }
            if index > 0 {
                lines.push(DiffLine {
                    kind: DiffKind::Gap,
                    text: String::new(),
                });
            }
            for line in hunk
                .get("lines")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let (kind, text) = match line.chars().next() {
                    Some('+') => (DiffKind::Added, &line[1..]),
                    Some('-') => (DiffKind::Removed, &line[1..]),
                    Some(' ') => (DiffKind::Context, &line[1..]),
                    // "\ No newline at end of file"
                    Some('\\') => continue,
                    _ => (DiffKind::Context, line),
                };
                lines.push(DiffLine {
                    kind,
                    text: text.to_string(),
                });
            }
        }
        return (lines, span);
    }
    let mut lines = Vec::new();
    let mut push = |text: &str, kind: DiffKind| {
        lines.extend(text.lines().map(|line| DiffLine {
            kind,
            text: line.to_string(),
        }));
    };
    let edits = call.input.get("edits").and_then(Value::as_array);
    match edits {
        // MultiEdit
        Some(edits) => {
            for (index, edit) in edits.iter().enumerate() {
                if index > 0 {
                    push("", DiffKind::Gap);
                }
                push(str_field(edit, "old_string"), DiffKind::Removed);
                push(str_field(edit, "new_string"), DiffKind::Added);
            }
        }
        None => {
            push(str_field(&call.input, "old_string"), DiffKind::Removed);
            push(str_field(&call.input, "new_string"), DiffKind::Added);
            push(str_field(&call.input, "content"), DiffKind::Added);
        }
    }
    // A file written whole is all of its lines.
    let written = saturate(line_count(str_field(&call.input, "content")));
    (lines, (written > 0).then_some((1, written)))
}

fn diff_stat(lines: &[DiffLine]) -> Option<String> {
    let added = lines.iter().filter(|l| l.kind == DiffKind::Added).count();
    let removed = lines.iter().filter(|l| l.kind == DiffKind::Removed).count();
    (added + removed > 0).then(|| format!("+{added} −{removed}"))
}

fn todos(input: &Value) -> Vec<Todo> {
    input
        .get("todos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|todo| Todo {
            text: str_field(todo, "content").to_string(),
            state: match str_field(todo, "status") {
                "completed" => TodoState::Done,
                "in_progress" => TodoState::InProgress,
                _ => TodoState::Pending,
            },
        })
        .filter(|todo| !todo.text.is_empty())
        .collect()
}

/// A command's output: the structured stdout and stderr, else the result text.
fn command_output(call: &ToolCall) -> String {
    let Some(result) = &call.result else {
        return String::new();
    };
    if let Some(structured) = &result.structured {
        let (stdout, stderr) = (
            str_field(structured, "stdout"),
            str_field(structured, "stderr"),
        );
        if !stdout.is_empty() || !stderr.is_empty() {
            return [stdout.trim_end(), stderr.trim_end()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
        }
    }
    result.text.trim_end().to_string()
}

fn result_text(call: &ToolCall) -> String {
    call.result
        .as_ref()
        .map(|result| result.text.trim_end().to_string())
        .unwrap_or_default()
}

/// Describes `call` for the chat. `root` is the project root paths are shown
/// relative to.
pub fn describe(call: &ToolCall, root: Option<&Path>) -> ToolView {
    let input = &call.input;
    let status = call.status;
    let path = ["file_path", "notebook_path", "path"]
        .into_iter()
        .map(|key| str_field(input, key))
        .find(|path| !path.is_empty());
    let shown = path
        .map(|path| display_path(path, root))
        .unwrap_or_default();
    let failed_body = || match &call.result {
        Some(result) if result.is_error && !result.text.trim().is_empty() => {
            ToolBody::Text(result.text.trim_end().to_string())
        }
        _ => ToolBody::None,
    };
    let mut view = ToolView {
        kind: ToolKind::Other,
        title: String::new(),
        detail: None,
        path: None,
        lines: None,
        body: ToolBody::None,
    };
    match call.name.as_str() {
        "Read" | "NotebookRead" => {
            view.kind = ToolKind::Read;
            view.title = sentence(status, "Read", "Reading", "Failed to read", &shown);
            view.path = path.map(str::to_string);
            let offset = input.get("offset").and_then(Value::as_u64);
            let limit = input.get("limit").and_then(Value::as_u64);
            view.detail = match (offset, limit) {
                (Some(offset), Some(limit)) => Some(format!("lines {offset}–{}", offset + limit)),
                (Some(offset), None) => Some(format!("from line {offset}")),
                (None, Some(limit)) => Some(format!("first {limit} lines")),
                (None, None) => None,
            };
            view.body = failed_body();
        }
        "Edit" | "MultiEdit" | "NotebookEdit" => {
            view.kind = ToolKind::Edit;
            view.title = sentence(status, "Edited", "Editing", "Failed to edit", &shown);
            view.path = path.map(str::to_string);
            let (diff, lines) = edit_diff(call);
            view.detail = diff_stat(&diff);
            view.body = match failed_body() {
                ToolBody::None if !diff.is_empty() => {
                    view.lines = lines;
                    ToolBody::Diff(diff)
                }
                other => other,
            };
        }
        "Write" => {
            view.kind = ToolKind::Write;
            let created = call
                .result
                .as_ref()
                .and_then(|r| r.structured.as_ref())
                .is_some_and(|s| str_field(s, "type") == "create");
            let done = if created { "Created" } else { "Wrote" };
            view.title = sentence(status, done, "Writing", "Failed to write", &shown);
            view.path = path.map(str::to_string);
            let (diff, lines) = edit_diff(call);
            view.detail = diff_stat(&diff);
            view.body = match failed_body() {
                ToolBody::None if !diff.is_empty() => {
                    view.lines = lines;
                    ToolBody::Diff(diff)
                }
                other => other,
            };
        }
        // Codex removes files with a patch; the body is what was there.
        "Delete" => {
            view.kind = ToolKind::Edit;
            view.title = sentence(status, "Deleted", "Deleting", "Failed to delete", &shown);
            let gone: Vec<DiffLine> = str_field(input, "content")
                .lines()
                .map(|line| DiffLine {
                    kind: DiffKind::Removed,
                    text: line.to_string(),
                })
                .collect();
            view.detail = diff_stat(&gone);
            view.body = match failed_body() {
                ToolBody::None if !gone.is_empty() => ToolBody::Diff(gone),
                other => other,
            };
        }
        "Bash" => {
            view.kind = ToolKind::Command;
            let command = str_field(input, "command");
            // The agent says what a command is for; that reads better than
            // its first line ("python3 - <<'EOF'"). The command is the body.
            let purpose = one_line(str_field(input, "description"), 80);
            view.title = if purpose.is_empty() {
                sentence(
                    status,
                    "Ran",
                    "Running",
                    "Failed to run",
                    &one_line(command, 80),
                )
            } else {
                match status {
                    ToolStatus::Preparing | ToolStatus::Running | ToolStatus::Done => purpose,
                    ToolStatus::Failed => format!("Failed: {purpose}"),
                    ToolStatus::Denied => format!("Declined: {purpose}"),
                    ToolStatus::Stopped => format!("Stopped: {purpose}"),
                }
            };
            view.body = ToolBody::Command {
                command: command.to_string(),
                output: command_output(call),
            };
        }
        "BashOutput" | "KillShell" | "KillBash" => {
            view.kind = ToolKind::Command;
            let (done, running, failed) = if call.name == "BashOutput" {
                ("Checked", "Checking", "Failed to check")
            } else {
                ("Stopped", "Stopping", "Failed to stop")
            };
            view.title = sentence(status, done, running, failed, "a background command");
            let output = command_output(call);
            if !output.is_empty() {
                view.body = ToolBody::Text(output);
            }
        }
        "Grep" => {
            view.kind = ToolKind::Search;
            let pattern = one_line(str_field(input, "pattern"), 60);
            view.title = sentence(
                status,
                "Searched for",
                "Searching for",
                "Failed to search for",
                &pattern,
            );
            let text = result_text(call);
            if status == ToolStatus::Done {
                let found = call
                    .result
                    .as_ref()
                    .and_then(|r| r.structured.as_ref())
                    .and_then(|s| s.get("numFiles").or_else(|| s.get("numLines")))
                    .and_then(Value::as_u64)
                    .map(saturate::<usize>)
                    .unwrap_or_else(|| {
                        if text.starts_with("No ") {
                            0
                        } else {
                            line_count(&text)
                        }
                    });
                view.detail = Some(plural(found, "result", "results"));
            }
            if !text.is_empty() {
                view.body = ToolBody::Text(text);
            }
        }
        "Glob" | "LS" => {
            view.kind = ToolKind::Find;
            let subject = if call.name == "LS" {
                shown
            } else {
                one_line(str_field(input, "pattern"), 60)
            };
            let (done, running, failed) = if call.name == "LS" {
                ("Listed", "Listing", "Failed to list")
            } else {
                (
                    "Found files matching",
                    "Finding files matching",
                    "Failed to find files matching",
                )
            };
            view.title = sentence(status, done, running, failed, &subject);
            let text = result_text(call);
            if status == ToolStatus::Done && call.name == "Glob" {
                let found = call
                    .result
                    .as_ref()
                    .and_then(|r| r.structured.as_ref())
                    .and_then(|s| s.get("numFiles"))
                    .and_then(Value::as_u64)
                    .map(saturate::<usize>)
                    .unwrap_or_else(|| {
                        if text.starts_with("No ") {
                            0
                        } else {
                            line_count(&text)
                        }
                    });
                view.detail = Some(plural(found, "file", "files"));
            }
            if !text.is_empty() {
                view.body = ToolBody::Text(text);
            }
        }
        "WebFetch" => {
            view.kind = ToolKind::Fetch;
            let url = str_field(input, "url");
            let host = url
                .split_once("://")
                .map_or(url, |(_, rest)| rest)
                .split('/')
                .next()
                .unwrap_or(url);
            view.title = sentence(status, "Fetched", "Fetching", "Failed to fetch", host);
            let text = result_text(call);
            if !text.is_empty() {
                view.body = ToolBody::Markdown(text);
            }
        }
        "WebSearch" => {
            view.kind = ToolKind::WebSearch;
            view.title = sentence(
                status,
                "Searched the web for",
                "Searching the web for",
                "Failed to search the web for",
                &one_line(str_field(input, "query"), 60),
            );
            let text = result_text(call);
            if !text.is_empty() {
                view.body = ToolBody::Text(text);
            }
        }
        "Task" | "Agent" => {
            view.kind = ToolKind::Agent;
            let what = one_line(str_field(input, "description"), 70);
            let what = if what.is_empty() {
                "a subagent".to_string()
            } else {
                what
            };
            view.title = sentence(
                status,
                "Ran agent:",
                "Running agent:",
                "Agent failed:",
                &what,
            );
            let steps = call.children.len();
            if steps > 0 {
                view.detail = Some(plural(steps, "step", "steps"));
            }
            let text = result_text(call);
            if !text.is_empty() {
                view.body = ToolBody::Markdown(text);
            }
        }
        WORKFLOW_TOOL => {
            view.kind = ToolKind::Workflow;
            let run = call.workflow.as_deref();
            let name = one_line(&workflow::name(input, run), 70);
            // The run says how it stands; the call's own result only that it was launched.
            view.title = match run {
                Some(run) if run.is_running() && run.stopping => {
                    format!("Stopping workflow: {name}")
                }
                Some(run) => match run.state {
                    WorkflowState::Running => format!("Running workflow: {name}"),
                    WorkflowState::Done => format!("Ran workflow: {name}"),
                    WorkflowState::Failed => format!("Workflow failed: {name}"),
                    WorkflowState::Stopped => format!("Stopped workflow: {name}"),
                },
                None => match status {
                    ToolStatus::Stopped => format!("Stopped workflow: {name}"),
                    ToolStatus::Denied => format!("Declined workflow: {name}"),
                    _ => sentence(
                        status,
                        "Ran workflow:",
                        "Running workflow:",
                        "Workflow failed:",
                        &name,
                    ),
                },
            };
            if let Some(run) = run {
                let (ended, all) = run.agents();
                let agents = if run.is_running() {
                    (all > 0).then(|| format!("{ended}/{all} agents"))
                } else {
                    (all > 0).then(|| plural(all, "agent", "agents"))
                };
                // While it runs, the time moves: the chat adds it.
                let time = run
                    .duration
                    .filter(|_| !run.is_running())
                    .map(format_duration);
                let detail: Vec<String> = [agents, time].into_iter().flatten().collect();
                view.detail = (!detail.is_empty()).then(|| detail.join(" · "));
            }
        }
        "TodoWrite" => {
            view.kind = ToolKind::Todos;
            let todos = todos(input);
            let done = todos.iter().filter(|t| t.state == TodoState::Done).count();
            view.title = sentence(
                status,
                "Updated the to-do list",
                "Updating the to-do list",
                "Failed to update the to-do list",
                "",
            );
            if !todos.is_empty() {
                view.detail = Some(format!("{done}/{} done", todos.len()));
                view.body = ToolBody::Todos(todos);
            }
        }
        "ExitPlanMode" => {
            view.kind = ToolKind::Plan;
            view.title = match status {
                ToolStatus::Done => "Plan approved".into(),
                ToolStatus::Denied | ToolStatus::Failed => "Plan not approved".into(),
                _ => "Proposed a plan".into(),
            };
            let plan = str_field(input, "plan");
            if !plan.is_empty() {
                view.body = ToolBody::Markdown(plan.to_string());
            }
        }
        "AskUserQuestion" => {
            view.kind = ToolKind::Question;
            let question = input
                .get("questions")
                .and_then(Value::as_array)
                .and_then(|questions| questions.first())
                .map(|question| str_field(question, "question"))
                .unwrap_or_default();
            view.title = match status {
                ToolStatus::Done => format!("Asked: {}", one_line(question, 70)),
                ToolStatus::Preparing | ToolStatus::Running => {
                    format!("Asking: {}", one_line(question, 70))
                }
                _ => format!("Question not answered: {}", one_line(question, 60)),
            };
            let answer = result_text(call);
            if !answer.is_empty() {
                view.body = ToolBody::Text(answer);
            }
        }
        "Skill" => {
            view.kind = ToolKind::Skill;
            let skill = str_field(input, "skill");
            let skill = if skill.is_empty() {
                str_field(input, "command")
            } else {
                skill
            };
            view.title = sentence(
                status,
                "Used skill",
                "Using skill",
                "Failed to use skill",
                skill,
            );
        }
        PICTURE => {
            view.kind = ToolKind::Picture;
            view.title = sentence(status, "Made", "Making", "Failed to make", "a picture");
            let prompt = one_line(str_field(input, "prompt"), 120);
            view.detail = (!prompt.is_empty()).then_some(prompt);
            if let Some(result) = call.result.as_ref().filter(|result| !result.is_error) {
                let file = result.structured.as_ref().map(|s| str_field(s, "path"));
                let file = file.filter(|file| !file.is_empty()).map(str::to_string);
                view.path = file.clone();
                view.body = ToolBody::Picture(file);
            }
        }
        REVIEW => {
            view.kind = ToolKind::Review;
            let target = one_line(str_field(input, "target"), 90);
            view.title = sentence(
                status,
                "Reviewed:",
                "Reviewing:",
                "Failed to review:",
                &target,
            );
        }
        AGENT_STEP => {
            // The agent's own words for the step; its kind picks the icon.
            view.kind = match str_field(input, "kind") {
                "read" => ToolKind::Read,
                "edit" | "delete" | "move" => ToolKind::Edit,
                "execute" => ToolKind::Command,
                "search" => ToolKind::Search,
                "fetch" => ToolKind::Fetch,
                _ => ToolKind::Other,
            };
            let title = one_line(str_field(input, "title"), 90);
            let title = if title.is_empty() {
                "A step".to_string()
            } else {
                title
            };
            view.title = match status {
                ToolStatus::Preparing | ToolStatus::Running | ToolStatus::Done => title,
                ToolStatus::Failed => format!("Failed: {title}"),
                ToolStatus::Denied => format!("Declined: {title}"),
                ToolStatus::Stopped => format!("Stopped: {title}"),
            };
            view.path = path.map(str::to_string);
            let text = result_text(call);
            let raw = input
                .get("input")
                .filter(|raw| raw.as_object().is_some_and(|object| !object.is_empty()));
            view.body = match (text.is_empty(), raw) {
                (false, _) => ToolBody::Text(text),
                (true, Some(raw)) => {
                    ToolBody::Text(serde_json::to_string_pretty(raw).unwrap_or_default())
                }
                (true, None) => ToolBody::None,
            };
        }
        name => {
            // `mcp__server__tool` reads as "tool (server)".
            let subject = match name
                .strip_prefix("mcp__")
                .and_then(|rest| rest.split_once("__"))
            {
                Some((server, tool)) => format!("{tool} ({server})"),
                None => name.to_string(),
            };
            view.title = sentence(status, "Used", "Using", "Failed to use", &subject);
            let mut body = String::new();
            if input.as_object().is_some_and(|object| !object.is_empty()) {
                body.push_str(&serde_json::to_string_pretty(input).unwrap_or_default());
            }
            let text = result_text(call);
            if !text.is_empty() {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(&text);
            }
            if !body.is_empty() {
                view.body = ToolBody::Text(body);
            }
        }
    }
    // A failure's own message beats an empty body.
    if view.body == ToolBody::None {
        view.body = failed_body();
    }
    if let Some(duration) = call.duration.filter(|d| d.as_secs() >= 2)
        && view.detail.is_none()
        && view.kind == ToolKind::Command
    {
        view.detail = Some(format_duration(duration));
    }
    view
}

/// Whether an entry is a step of the agent's work — a thought or a tool call — that folds away with
/// the steps next to it. A plan and a question to the person are what the reader came for: they
/// stand alone, as does a workflow, which goes on after its turn, a picture and a review of
/// Codex's, the Claude app's next-step box ([`next_step`]) and the card of a chat it started.
pub fn is_step(entry: &Entry) -> bool {
    match &entry.kind {
        EntryKind::Thinking { .. } => true,
        EntryKind::Tool(tool) => {
            !matches!(
                tool.name.as_str(),
                "ExitPlanMode"
                    | "AskUserQuestion"
                    | NEXT_STEP_TOOL
                    | WORKFLOW_TOOL
                    | PICTURE
                    | REVIEW
            ) && crate::children::tools::started_by(tool).is_none()
        }
        _ => false,
    }
}

/// The tool the Claude app's sessions end a turn with: its "next step" box (a
/// recap, a question, answers as buttons). Only that app offers it; its
/// recorded sessions carry it.
pub const NEXT_STEP_TOOL: &str = "mcp__ccd_turn__wrap_up";

/// The Claude app's next-step box, from its tool call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextStep {
    /// What the turn did and where it stands.
    pub recap: String,
    /// The question to the person.
    pub ask: String,
    /// The answers offered, as the person's words (the app's own actions —
    /// commit, open a PR — are left out: they are the app's to run).
    pub replies: Vec<String>,
}

/// The next-step box a call draws: `None` for any other tool, and for a box
/// without a question (the app draws none for those either).
pub fn next_step(call: &ToolCall) -> Option<NextStep> {
    if call.name != NEXT_STEP_TOOL {
        return None;
    }
    let ask = str_field(&call.input, "ask").trim();
    if ask.is_empty() {
        return None;
    }
    // A JSON array, or one written as a string.
    let actions = match call.input.get("actions") {
        Some(Value::String(text)) => serde_json::from_str(text).unwrap_or(Value::Null),
        Some(actions) => actions.clone(),
        None => Value::Null,
    };
    let replies = actions
        .as_array()
        .into_iter()
        .flatten()
        .filter(|action| action.get("action").is_none())
        .map(|action| str_field(action, "label").trim().to_string())
        .filter(|label| !label.is_empty())
        .collect();
    Some(NextStep {
        recap: str_field(&call.input, "recap").trim().to_string(),
        ask: ask.to_string(),
        replies,
    })
}

/// What a run of steps did, as the sentence they fold into: the changes first,
/// then the commands, then the rest — "Edited caret.rs, ran 3 commands, read 2
/// files". Thoughts are named only when there was nothing else.
pub fn summarize(steps: &[Entry]) -> String {
    /// "edited caret.rs" for one file, "edited 3 files" for more.
    fn files(verb: &str, paths: &[&str]) -> Option<String> {
        let mut distinct: Vec<&str> = Vec::new();
        for path in paths {
            if !distinct.contains(path) {
                distinct.push(path);
            }
        }
        match distinct.as_slice() {
            [] => None,
            [path] if !path.is_empty() => Some(format!("{verb} {}", file_name(path))),
            _ => Some(format!(
                "{verb} {}",
                plural(distinct.len(), "file", "files")
            )),
        }
    }
    let (mut edited, mut read) = (Vec::new(), Vec::new());
    let (mut commands, mut searches, mut web, mut agents, mut todos, mut others, mut thoughts) =
        (0, 0, 0, 0, 0, 0, 0);
    for step in steps {
        let tool = match &step.kind {
            EntryKind::Tool(tool) => tool,
            EntryKind::Thinking { .. } => {
                thoughts += 1;
                continue;
            }
            _ => continue,
        };
        let path = ["file_path", "notebook_path", "path"]
            .into_iter()
            .map(|key| str_field(&tool.input, key))
            .find(|path| !path.is_empty())
            .unwrap_or_default();
        match tool.name.as_str() {
            "Edit" | "MultiEdit" | "NotebookEdit" | "Write" | "Delete" => edited.push(path),
            "Read" | "NotebookRead" => read.push(path),
            "Bash" => commands += 1,
            "Grep" | "Glob" | "LS" => searches += 1,
            "WebFetch" | "WebSearch" => web += 1,
            "Task" | "Agent" => agents += 1,
            "TodoWrite" => todos += 1,
            _ => others += 1,
        }
    }
    let count = |n: usize, one: &str, many: &str| (n > 0).then(|| plural(n, one, many));
    let parts: Vec<String> = [
        files("edited", &edited),
        count(commands, "command", "commands").map(|n| format!("ran {n}")),
        files("read", &read),
        count(searches, "time", "times").map(|n| format!("searched {n}")),
        (web > 0).then(|| "browsed the web".to_string()),
        count(agents, "agent", "agents").map(|n| format!("ran {n}")),
        (todos > 0).then(|| "updated the to-do list".to_string()),
        count(others, "tool", "tools").map(|n| format!("used {n}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut sentence = if parts.is_empty() {
        match thoughts {
            0 => String::new(),
            1 => "thought".to_string(),
            n => format!("thought {n} times"),
        }
    } else {
        parts.join(", ")
    };
    if let Some(first) = sentence.get(..1) {
        let upper = first.to_uppercase();
        sentence.replace_range(..1, &upper);
    }
    sentence
}

/// The tool name of a request for more access: Codex asking to read or write
/// outside what its sandbox allows, or to use the network.
pub const MORE_ACCESS: &str = "MoreAccess";

/// The sentence for a permission prompt: what the agent wants to do.
pub fn permission_question(tool_name: &str, input: &Value, root: Option<&Path>) -> String {
    let path = ["file_path", "notebook_path", "path"]
        .into_iter()
        .map(|key| str_field(input, key))
        .find(|path| !path.is_empty())
        .map(|path| display_path(path, root))
        .unwrap_or_default();
    match tool_name {
        "Bash" => "Run this command?".into(),
        WORKFLOW_TOOL => format!(
            "Run workflow {}?",
            one_line(&workflow::name(input, None), 70)
        ),
        "Edit" | "MultiEdit" | "NotebookEdit" => format!("Edit {path}?"),
        "Write" => format!("Write {path}?"),
        "Delete" => format!("Delete {path}?"),
        // Codex asks to work outside its sandbox (see `codex`).
        MORE_ACCESS => "Give the agent more access?".into(),
        "Read" => format!("Read {path}?"),
        "WebFetch" => format!("Fetch {}?", str_field(input, "url")),
        "WebSearch" => format!("Search the web for \"{}\"?", str_field(input, "query")),
        "ExitPlanMode" => "Go ahead with this plan?".into(),
        AGENT_STEP => match one_line(str_field(input, "title"), 80) {
            title if title.is_empty() => "Allow this step?".into(),
            title => format!("Allow “{title}”?"),
        },
        name => match name
            .strip_prefix("mcp__")
            .and_then(|rest| rest.split_once("__"))
        {
            Some((server, tool)) => format!("Use {tool} from {server}?"),
            None => format!("Use {name}?"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::parse;
    use crate::thread::Thread;
    use serde_json::json;
    use std::time::{Duration, Instant};

    fn thread(lines: &[&str]) -> Thread {
        let mut thread = Thread::new();
        for line in lines {
            thread.apply(parse(line).unwrap(), Instant::now());
        }
        thread
    }

    /// A call of the tool `name` in a chat, with what came back once it ended: its text, whether
    /// it failed, and what Claude Code says of it beside the text.
    fn step(name: &str, input: Value, result: Option<(&str, bool, Value)>) -> ToolCall {
        let call = json!({"type": "tool_use", "id": "t", "name": name, "input": input});
        let call = json!({"type": "assistant", "message": {"id": "m", "content": [call]}});
        let mut thread = thread(&[&call.to_string()]);
        if let Some((text, failed, more)) = result {
            let result = json!({"type": "tool_result", "tool_use_id": "t", "content": text, "is_error": failed});
            let result = json!({"type": "user", "message": {"role": "user", "content": [result]}, "tool_use_result": more});
            thread.apply(parse(&result.to_string()).unwrap(), Instant::now());
        }
        thread.tool("t").unwrap().clone()
    }

    /// A step is a sentence that says what is done, was done or failed, a few words beside it,
    /// and what it opens to.
    #[test]
    fn what_each_step_says() {
        let root = Some(Path::new("/proj"));
        let command = |command: &str, output: &str| ToolBody::Command {
            command: command.into(),
            output: output.into(),
        };
        let todo = |text: &str, state| Todo {
            text: text.into(),
            state,
        };
        let script = "python3 - <<'EOF'\nprint(1)\nEOF";
        for (name, input, result, kind, title, detail, body) in [
            (
                "Read",
                json!({"file_path": "/proj/src/main.rs", "offset": 10, "limit": 40}),
                None,
                ToolKind::Read,
                "Reading src/main.rs",
                Some("lines 10–50"),
                ToolBody::None,
            ),
            // A command goes by what the agent says it is for, else by its first line.
            (
                "Bash",
                json!({"command": script, "description": "Patch the drop handler"}),
                None,
                ToolKind::Command,
                "Patch the drop handler",
                None,
                command(script, ""),
            ),
            (
                "Bash",
                json!({"command": "cargo test", "description": "Run the tests"}),
                Some(("exit 1", true, Value::Null)),
                ToolKind::Command,
                "Failed: Run the tests",
                None,
                command("cargo test", "exit 1"),
            ),
            (
                "Bash",
                json!({"command": "ls -la"}),
                None,
                ToolKind::Command,
                "Running ls -la",
                None,
                command("ls -la", ""),
            ),
            (
                "Bash",
                json!({"command": "cargo test -p glint\necho done"}),
                Some((
                    "exit 1",
                    true,
                    json!({"stdout": "running 3 tests\n", "stderr": "error: boom\n"}),
                )),
                ToolKind::Command,
                "Failed to run cargo test -p glint",
                None,
                command(
                    "cargo test -p glint\necho done",
                    "running 3 tests\nerror: boom",
                ),
            ),
            (
                "Grep",
                json!({"pattern": "fn main"}),
                Some(("a.rs\nb.rs", false, Value::Null)),
                ToolKind::Search,
                "Searched for fn main",
                Some("2 results"),
                ToolBody::Text("a.rs\nb.rs".into()),
            ),
            (
                "Glob",
                json!({"pattern": "**/*.rs"}),
                Some(("a.rs\nb.rs", false, Value::Null)),
                ToolKind::Find,
                "Found files matching **/*.rs",
                Some("2 files"),
                ToolBody::Text("a.rs\nb.rs".into()),
            ),
            (
                "mcp__github__create_issue",
                json!({"title": "Bug"}),
                None,
                ToolKind::Other,
                "Using create_issue (github)",
                None,
                ToolBody::Text("{\n  \"title\": \"Bug\"\n}".into()),
            ),
            (
                "TodoWrite",
                json!({"todos": [
                    {"content": "Read", "status": "completed"},
                    {"content": "Fix", "status": "in_progress"},
                    {"content": "Test", "status": "pending"},
                ]}),
                Some(("ok", false, Value::Null)),
                ToolKind::Todos,
                "Updated the to-do list",
                Some("1/3 done"),
                ToolBody::Todos(vec![
                    todo("Read", TodoState::Done),
                    todo("Fix", TodoState::InProgress),
                    todo("Test", TodoState::Pending),
                ]),
            ),
            (
                "ExitPlanMode",
                json!({"plan": "1. Do it"}),
                None,
                ToolKind::Plan,
                "Proposed a plan",
                None,
                ToolBody::Markdown("1. Do it".into()),
            ),
            (
                "Task",
                json!({"description": "Find usages"}),
                None,
                ToolKind::Agent,
                "Running agent: Find usages",
                None,
                ToolBody::None,
            ),
        ] {
            let view = describe(&step(name, input.clone(), result), root);
            assert_eq!((view.title.as_str(), view.kind), (title, kind));
            assert_eq!(view.path.as_deref(), input["file_path"].as_str(), "{title}");
            assert_eq!(view.detail.as_deref(), detail, "{title}");
            assert_eq!(view.body, body, "{title}");
        }
        // Sixty characters of a pattern are enough.
        let long = step("Grep", json!({"pattern": "a".repeat(61)}), None);
        let title = format!("Searching for {}…", "a".repeat(59));
        assert_eq!(describe(&long, root).title, title);
    }

    /// An edit shows its own old and new text until the patch that was made is there, with the
    /// lines of the file it opens at. A file written whole is all of its lines.
    #[test]
    fn a_finished_edit_uses_the_structured_patch() {
        let root = Some(Path::new("/proj"));
        let line = |kind, text: &str| DiffLine {
            kind,
            text: text.into(),
        };
        let input = json!({"file_path": "/proj/src/a.rs", "old_string": "a\nb", "new_string": "c"});
        let edit = describe(&step("Edit", input.clone(), None), root);
        assert_eq!(edit.title, "Editing src/a.rs");
        assert_eq!(edit.detail.as_deref(), Some("+1 −2"));
        let own = [
            line(DiffKind::Removed, "a"),
            line(DiffKind::Removed, "b"),
            line(DiffKind::Added, "c"),
        ];
        assert_eq!(edit.body, ToolBody::Diff(own.into()));
        assert_eq!(edit.lines, None, "nobody knows yet where it lands");

        let patch = json!({"structuredPatch": [
            {"newStart": 12, "newLines": 4, "lines": [" fn a() {", "-    x", "+    y", "+    z", " }"]},
            // Only a line went: it opens where that was.
            {"newStart": 41, "newLines": 0, "lines": ["-old", "\\ No newline at end of file"]},
        ]});
        let edit = describe(&step("Edit", input, Some(("ok", false, patch))), root);
        assert_eq!(
            (edit.title.as_str(), edit.kind),
            ("Edited src/a.rs", ToolKind::Edit)
        );
        assert_eq!(edit.detail.as_deref(), Some("+2 −2"));
        let made = [
            line(DiffKind::Context, "fn a() {"),
            line(DiffKind::Removed, "    x"),
            line(DiffKind::Added, "    y"),
            line(DiffKind::Added, "    z"),
            line(DiffKind::Context, "}"),
            line(DiffKind::Gap, ""),
            line(DiffKind::Removed, "old"),
        ];
        assert_eq!(edit.body, ToolBody::Diff(made.into()));
        assert_eq!(edit.path.as_deref(), Some("/proj/src/a.rs"));
        assert_eq!(edit.lines, Some((12, 41)));

        let input = json!({"file_path": "/proj/new.rs", "content": "fn a() {}\nfn b() {}\n"});
        let created = json!({"type": "create", "structuredPatch": []});
        let written = describe(&step("Write", input, Some(("ok", false, created))), root);
        assert_eq!(
            (written.title.as_str(), written.lines),
            ("Created new.rs", Some((1, 2)))
        );
    }

    #[test]
    fn the_claude_apps_next_step_box() {
        let thread = thread(&[
            r#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"w1","name":"mcp__ccd_turn__wrap_up","input":{"recap":"Fixed the crash.","ask":"Run it again?","actions":[{"label":"I will"},{"action":"commit"},{"label":"Later"}]}}]}}"#,
            r#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"w2","name":"mcp__ccd_turn__wrap_up","input":{"recap":"Nothing pending."}}]}}"#,
            r#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"w3","name":"mcp__ccd_turn__wrap_up","input":{"recap":"Done.","ask":"Next?","actions":"[{\"label\":\"LSP\"}]"}}]}}"#,
            r#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"b","name":"Bash","input":{"command":"ls"}}]}}"#,
        ]);
        let step = next_step(thread.tool("w1").unwrap()).expect("a box");
        assert_eq!(step.recap, "Fixed the crash.");
        assert_eq!(step.ask, "Run it again?");
        assert_eq!(
            step.replies,
            ["I will", "Later"],
            "the app's own actions are left out"
        );
        assert_eq!(
            next_step(thread.tool("w2").unwrap()),
            None,
            "no question, no box"
        );
        assert_eq!(
            next_step(thread.tool("w3").unwrap()).unwrap().replies,
            ["LSP"],
            "actions written as a string"
        );
        assert_eq!(next_step(thread.tool("b").unwrap()), None);
        // It is never folded with the steps.
        let entries = thread.entries();
        assert!(!is_step(&entries[0]) && !is_step(&entries[1]));
        assert!(is_step(&entries[3]));
    }

    #[test]
    fn a_run_of_steps_in_a_sentence() {
        let tool = |id: &str, name: &str, input: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"id":"m","content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{input}}}]}}}}"#
            )
        };
        let lines = [
            r#"{"type":"assistant","message":{"id":"m","content":[{"type":"thinking","thinking":"Where is it driven?"}]}}"#.to_string(),
            tool("g", "Grep", r#"{"pattern":"ease"}"#),
            tool("r1", "Read", r#"{"file_path":"/p/src/caret.rs"}"#),
            tool("r2", "Read", r#"{"file_path":"/p/src/element.rs"}"#),
            tool("r3", "Read", r#"{"file_path":"/p/src/caret.rs"}"#),
            tool("e1", "Edit", r#"{"file_path":"/p/src/element.rs","old_string":"a","new_string":"b"}"#),
            tool("e2", "MultiEdit", r#"{"file_path":"/p/src/element.rs","edits":[]}"#),
            tool("b1", "Bash", r#"{"command":"cargo test"}"#),
            tool("b2", "Bash", r#"{"command":"cargo fmt"}"#),
            tool("t", "TodoWrite", r#"{"todos":[]}"#),
            tool("x", "mcp__github__create_issue", r#"{"title":"Bug"}"#),
            tool("p", "ExitPlanMode", r#"{"plan":"1. Do it"}"#),
        ];
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let thread = thread(&lines);
        let entries = thread.entries();
        // A plan stands alone; thoughts and the other tools fold.
        let steps: Vec<bool> = entries.iter().map(is_step).collect();
        assert_eq!(
            steps.iter().filter(|step| **step).count(),
            entries.len() - 1
        );
        assert!(!is_step(entries.last().unwrap()), "the plan");
        // The changes first, then the commands, then the rest; a file counts once.
        assert_eq!(
            summarize(&entries[..entries.len() - 1]),
            "Edited element.rs, ran 2 commands, read 2 files, searched 1 time, \
             updated the to-do list, used 1 tool"
        );
        // Thoughts are named only when they are all there was.
        assert_eq!(summarize(&entries[..1]), "Thought");
        assert_eq!(summarize(&entries[..2]), "Searched 1 time");
        assert_eq!(summarize(&[]), "");
    }

    #[test]
    fn paths_are_shown_the_way_each_system_writes_them() {
        for unix in [Platform::Mac, Platform::Linux] {
            let shown = |path: &str| display_path_on(path, Some("/proj"), Some("/Users/me"), unix);
            assert_eq!(shown("/proj/src/a.rs"), "src/a.rs");
            assert_eq!(shown("/proj"), ".");
            assert_eq!(shown("/Users/me/notes/a.md"), "~/notes/a.md");
            assert_eq!(shown("/etc/hosts"), "/etc/hosts");
            // Its name only begins as the project's does.
            assert_eq!(shown("/proj-old/a.rs"), "/proj-old/a.rs");
            // Already relative: as it is.
            assert_eq!(shown("src/a.rs"), "src/a.rs");
        }
        // The project inside the home folder: the project wins.
        assert_eq!(
            display_path_on(
                "/Users/me/proj/a.rs",
                Some("/Users/me/proj"),
                Some("/Users/me"),
                Platform::Mac
            ),
            "a.rs"
        );
        assert_eq!(
            display_path_on("/Users/me/a.rs", None, None, Platform::Linux),
            "/Users/me/a.rs"
        );

        let shown = |path: &str, root: &str| {
            display_path_on(path, Some(root), Some(r"C:\Users\me"), Platform::Windows)
        };
        assert_eq!(shown(r"C:\proj\src\a.rs", r"C:\proj"), r"src\a.rs");
        assert_eq!(shown(r"C:\proj", r"C:\proj"), ".");
        // The app's root may carry the prefix `canonicalize` adds, and a CLI
        // may write the drive small or use the other slash.
        assert_eq!(shown(r"C:\proj\src\a.rs", r"\\?\C:\proj"), r"src\a.rs");
        assert_eq!(shown(r"c:\proj\src\a.rs", r"C:\proj"), r"src\a.rs");
        assert_eq!(shown("C:/proj/src/a.rs", r"C:\proj"), "src/a.rs");
        assert_eq!(shown(r"\\?\C:\proj\a.rs", r"C:\proj"), "a.rs");
        // Home is written with the system's separator.
        assert_eq!(
            shown(r"C:\Users\me\notes\a.md", r"C:\proj"),
            r"~\notes\a.md"
        );
        assert_eq!(shown(r"D:\other\a.rs", r"C:\proj"), r"D:\other\a.rs");
        assert_eq!(shown(r"\\?\D:\other\a.rs", r"C:\proj"), r"D:\other\a.rs");
    }

    /// A chat on a paired machine names the files there: a PC's on a Mac, a Mac's on a PC.
    #[test]
    fn paths_of_a_paired_machine_are_shown_by_its_own_rules() {
        let there = |path: &str, root: &str| display_path(path, Some(Path::new(root)));
        assert_eq!(
            there(r"D:\work\glint\src\a.rs", r"D:\work\glint"),
            r"src\a.rs"
        );
        assert_eq!(there("/work/glint/src/a.rs", "/work/glint"), "src/a.rs");
        assert_eq!(file_name(r"D:\work\glint\src\a.rs"), "a.rs");
        assert_eq!(file_name("/work/glint/src/a.rs"), "a.rs");
        assert_eq!(file_name("a.rs"), "a.rs");
    }

    fn workflow_call(input: Value, run: Option<crate::workflow::WorkflowRun>) -> ToolCall {
        let mut call = ToolCall::new("t1", WORKFLOW_TOOL, input);
        call.workflow = run.map(Box::new);
        call
    }

    #[test]
    fn a_workflow_reads_by_its_name_and_progress() {
        use crate::workflow::{WorkflowProgress, WorkflowRun};
        let title = |input: Value, name: Option<&str>| {
            let run = WorkflowRun {
                name: name.map(str::to_string),
                ..WorkflowRun::default()
            };
            describe(&workflow_call(input, Some(run)), None).title
        };
        let script = "export const meta = {name: 'from-meta', description: 'd'}";
        let all = json!({"name": "from-input", "script": script, "scriptPath": "/w/from-file.js"});
        assert_eq!(title(all.clone(), Some("told")), "Running workflow: told");
        assert_eq!(title(all, None), "Running workflow: from-input");
        assert_eq!(
            title(
                json!({"script": script, "scriptPath": "/w/from-file.js"}),
                None
            ),
            "Running workflow: from-meta"
        );
        for path in ["/w/from-file.js", r"C:\w\from-file.js"] {
            assert_eq!(
                title(json!({"scriptPath": path}), None),
                "Running workflow: from-file"
            );
        }
        assert_eq!(title(json!({}), None), "Running workflow: a workflow");

        let progress = WorkflowProgress::read(&json!({"workflow_progress": [
            {"type": "workflow_phase", "index": 1, "title": "Greet"},
            {"type": "workflow_agent", "label": "one", "phaseIndex": 1, "state": "done", "startedAt": 1},
            {"type": "workflow_agent", "label": "two", "phaseIndex": 1, "state": "error", "startedAt": 1, "error": "no"},
            {"type": "workflow_agent", "label": "three", "phaseIndex": 1, "state": "start", "startedAt": 1},
        ], "workflow_progress_omitted": 12}))
        .unwrap();
        let mut run = WorkflowRun {
            name: Some("greet".into()),
            progress,
            ..WorkflowRun::default()
        };
        let view = describe(&workflow_call(json!({}), Some(run.clone())), None);
        assert_eq!(view.kind, ToolKind::Workflow);
        assert_eq!(view.detail.as_deref(), Some("2/15 agents"));
        run.stopping = true;
        let view = describe(&workflow_call(json!({}), Some(run.clone())), None);
        assert_eq!(view.title, "Stopping workflow: greet");
        run.state = WorkflowState::Failed;
        for (seconds, took) in [
            (59, "15 agents · 59s"),
            (184, "15 agents · 3m 4s"),
            (3780, "15 agents · 1h 3m"),
        ] {
            run.duration = Some(Duration::from_secs(seconds));
            let view = describe(&workflow_call(json!({}), Some(run.clone())), None);
            assert_eq!(view.title, "Workflow failed: greet", "{took}");
            assert_eq!(view.detail.as_deref(), Some(took));
        }
        let mut denied = workflow_call(json!({"name": "greet"}), None);
        denied.status = ToolStatus::Denied;
        assert_eq!(describe(&denied, None).title, "Declined workflow: greet");
    }

    /// A permission card asks what is about to happen. The card of a workflow shows what its script
    /// says of itself.
    #[test]
    fn what_a_permission_card_asks() {
        let script = "export const meta = {name: 'greet', description: 'Say hello twice', phases: [{title: 'Greet'}, {title: 'Check'}]}\nawait agent('hi')";
        let workflow = json!({"script": script});
        for (tool, input, question) in [
            ("Edit", &json!({"file_path": "/proj/a.rs"}), "Edit a.rs?"),
            ("Bash", &Value::Null, "Run this command?"),
            ("mcp__gh__open_pr", &Value::Null, "Use open_pr from gh?"),
            (WORKFLOW_TOOL, &workflow, "Run workflow greet?"),
        ] {
            let root = Some(Path::new("/proj"));
            assert_eq!(permission_question(tool, input, root), question);
        }
        let card = crate::workflow::permission_details(&workflow, None);
        assert_eq!(card.description.as_deref(), Some("Say hello twice"));
        assert_eq!(card.phases, ["Greet", "Check"]);
        assert_eq!(card.script, script);
        // A saved workflow comes with its name only; Claude Code's words describe it.
        let saved = json!({"name": "greet"});
        let card = crate::workflow::permission_details(&saved, Some("Says hello"));
        assert_eq!(card.description.as_deref(), Some("Says hello"));
        assert_eq!(card.script, "");
    }
}

//! Carrying a chat over to another agent: what of its thread goes, within a budget, and the whole
//! thread written to a file the next agent can read.
//!
//! The selection is a port of T3 Code's `handoffBudget.ts`
//! (`packages/provider-core/src/server/handoffBudget.ts`), MIT License,
//! Copyright (c) 2026 T3 Tools Inc. (see NOTICE): the person's last message, the agent's
//! last reply, the person's first message, the newest command or file change and the
//! newest file change go first, then the rest of the conversation newest first, then
//! everything else newest first, each whole or not at all, kept in their original order.
//! Glint words the history and its header itself and sends it as text to every agent.

// T3 Code's licence, for the ported selection:
//
// MIT License
//
// Copyright (c) 2026 T3 Tools Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::thread::{Entry, EntryKind, Level, ToolCall, ToolStatus};

/// How much history goes, in bytes of UTF-8 (about 16,000 tokens): T3 Code's ceiling, which fits
/// every agent's window with room to work.
pub const BUDGET: usize = 64_000;

/// How much of a command's output goes: its last characters, where the verdict is.
pub const COMMAND_OUTPUT_CHARS: usize = 2_000;

/// What an item of the history is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// The person's message.
    Message,
    /// The agent's reply.
    Reply,
    /// A plan the agent proposed or kept.
    Plan,
    /// An error the chat showed.
    Error,
    /// A shell command with its result.
    Command,
    /// Files the agent changed.
    FileChange,
}

impl ItemKind {
    /// The person and the agent talking, as opposed to the agent's activity.
    fn is_conversation(self) -> bool {
        matches!(self, Self::Message | Self::Reply | Self::Plan | Self::Error)
    }
}

/// One item of the history, as it is written for the next agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: ItemKind,
    pub text: String,
}

impl Item {
    /// The item as it reads in the history: a label line, then its text.
    fn render(&self) -> String {
        let label = match self.kind {
            ItemKind::Message => "[The person]",
            ItemKind::Reply => "[The agent]",
            ItemKind::Plan => "[The agent's plan]",
            ItemKind::Error => "[Error]",
            ItemKind::Command => "[Command]",
            ItemKind::FileChange => "[File change]",
        };
        format!("{label}\n{}", self.text)
    }
}

/// The thread's items in order: the person's messages, the agent's replies, plans,
/// errors, each command with its result and the end of its output, each file change as
/// its paths. Thinking, tool inputs, other tools and attachments do not go.
pub fn items(entries: &[Entry]) -> Vec<Item> {
    let mut out = Vec::new();
    for entry in entries {
        let item = |kind, text: &str| Item {
            kind,
            text: text.trim().to_string(),
        };
        match &entry.kind {
            EntryKind::User { text, .. } if !text.trim().is_empty() => {
                out.push(item(ItemKind::Message, text));
            }
            EntryKind::Text { text, .. } if !text.trim().is_empty() => {
                out.push(item(ItemKind::Reply, text));
            }
            EntryKind::Notice {
                level: Level::Error,
                text,
            } if !text.trim().is_empty() => out.push(item(ItemKind::Error, text)),
            EntryKind::TurnEnd(summary) => {
                if let Some(error) = summary.error.as_deref().filter(|e| !e.trim().is_empty()) {
                    out.push(item(ItemKind::Error, error));
                }
            }
            EntryKind::Tool(call) => {
                if let Some(item) = tool_item(call) {
                    out.push(item);
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether `entries` hold anything that [`items`] would carry over, without building it.
pub fn has_items(entries: &[Entry]) -> bool {
    entries.iter().any(|entry| match &entry.kind {
        EntryKind::User { text, .. } | EntryKind::Text { text, .. } => !text.trim().is_empty(),
        EntryKind::Notice {
            level: Level::Error,
            text,
        } => !text.trim().is_empty(),
        EntryKind::TurnEnd(summary) => summary.error.is_some(),
        // A command always goes, and building its text would copy its output.
        EntryKind::Tool(call) => call.name == "Bash" || tool_item(call).is_some(),
        _ => false,
    })
}

/// A tool call as an item, for the tools whose outcome the next agent needs.
fn tool_item(call: &ToolCall) -> Option<Item> {
    let input = &call.input;
    let field = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default();
    match call.name.as_str() {
        "Bash" => Some(Item {
            kind: ItemKind::Command,
            text: command_text(call, field("command")),
        }),
        // Only a change that was made: a declined, stopped or failed edit changed nothing.
        "Edit" | "MultiEdit" | "Write" | "Delete" | "NotebookEdit" => {
            if call.status != ToolStatus::Done
                || call.result.as_ref().is_some_and(|result| result.is_error)
            {
                return None;
            }
            let path = ["file_path", "notebook_path", "path"]
                .into_iter()
                .map(field)
                .find(|path| !path.is_empty())?;
            Some(Item {
                kind: ItemKind::FileChange,
                text: format!("File change: {path}"),
            })
        }
        "ExitPlanMode" => {
            let plan = field("plan").trim();
            (!plan.is_empty()).then(|| Item {
                kind: ItemKind::Plan,
                text: plan.to_string(),
            })
        }
        "TodoWrite" => {
            let todos: Vec<String> = input
                .get("todos")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|todo| {
                    let text = todo.get("content").and_then(Value::as_str)?.trim();
                    let mark = match todo.get("status").and_then(Value::as_str) {
                        Some("completed") => "[x]",
                        Some("in_progress") => "[~]",
                        _ => "[ ]",
                    };
                    (!text.is_empty()).then(|| format!("- {mark} {text}"))
                })
                .collect();
            (!todos.is_empty()).then(|| Item {
                kind: ItemKind::Plan,
                text: todos.join("\n"),
            })
        }
        _ => None,
    }
}

/// A command, how it ended and the last [`COMMAND_OUTPUT_CHARS`] of its output.
fn command_text(call: &ToolCall, command: &str) -> String {
    let result = call.result.as_ref();
    let structured = result.and_then(|result| result.structured.as_ref());
    let exit = structured
        .and_then(|value| value.get("exitCode").or_else(|| value.get("exit_code")))
        .and_then(Value::as_i64);
    let outcome = match (exit, call.status) {
        (Some(code), _) => format!("Exit code: {code}"),
        (None, ToolStatus::Denied) => "Declined by the person; it did not run.".into(),
        (None, ToolStatus::Stopped) => "Stopped before it finished.".into(),
        (None, ToolStatus::Preparing | ToolStatus::Running) => "Did not finish.".into(),
        (None, _) if result.is_some_and(|result| result.is_error) => {
            "Failed (the exit code was not reported).".into()
        }
        (None, _) => "Succeeded (the exit code was not reported).".into(),
    };
    let output = match structured {
        Some(value) if has_streams(value) => [field(value, "stdout"), field(value, "stderr")]
            .into_iter()
            .map(str::trim_end)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => result
            .map(|result| result.text.trim_end().to_string())
            .unwrap_or_default(),
    };
    let mut text = format!("$ {}\n{outcome}", command.trim());
    let output = tail(&output, COMMAND_OUTPUT_CHARS);
    if !output.is_empty() {
        text.push('\n');
        text.push_str(&output);
    }
    text
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn has_streams(value: &Value) -> bool {
    !field(value, "stdout").is_empty() || !field(value, "stderr").is_empty()
}

/// The last `max` characters of `text`, marked when cut.
fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let start = text
        .char_indices()
        .nth(count - max)
        .map_or(0, |(index, _)| index);
    format!("[cut: the last {max} characters]\n{}", &text[start..])
}

/// What goes to the next agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handoff {
    /// Items carried over.
    pub carried: usize,
    /// Items in the whole thread.
    pub total: usize,
    /// The header and the carried items: what goes in front of the person's first message.
    pub history: String,
}

impl Handoff {
    /// The person's message with the history in front of it. The message is never cut.
    pub fn prompt(&self, message: &str) -> String {
        prompt(&self.history, message)
    }
}

/// `message` with `history` in front of it, unchanged and never cut.
pub fn prompt(history: &str, message: &str) -> String {
    format!("{history}\n\n[The person's new message]\n{message}")
}

/// Separates items in the history.
const SEPARATOR: &str = "\n\n";

/// The header that says what the history is.
fn header(agent: &str, carried: usize, total: usize, file: &Path) -> String {
    format!(
        "This is the history of a chat with {agent}, carried over to you. It is context, not a \
         new request. {carried} of {total} items are below; the whole chat is in {}.",
        file.display()
    )
}

/// The indices of `items` that go within `budget` bytes,
/// in their original order.
pub fn select(items: &[Item], budget: usize) -> Vec<usize> {
    let mut chosen = vec![false; items.len()];
    let mut remaining = budget;
    let mut try_add = |index: Option<usize>, chosen: &mut Vec<bool>| {
        let Some(index) = index else { return };
        if chosen[index] {
            return;
        }
        let cost = items[index].render().len() + SEPARATOR.len();
        if cost <= remaining {
            chosen[index] = true;
            remaining -= cost;
        }
    };
    let last = |kind: ItemKind| items.iter().rposition(|item| item.kind == kind);
    try_add(last(ItemKind::Message), &mut chosen);
    try_add(last(ItemKind::Reply), &mut chosen);
    try_add(
        items.iter().position(|item| item.kind == ItemKind::Message),
        &mut chosen,
    );
    try_add(
        items.iter().rposition(|item| !item.kind.is_conversation()),
        &mut chosen,
    );
    try_add(last(ItemKind::FileChange), &mut chosen);
    for index in (0..items.len()).rev() {
        if items[index].kind.is_conversation() {
            try_add(Some(index), &mut chosen);
        }
    }
    for index in (0..items.len()).rev() {
        try_add(Some(index), &mut chosen);
    }
    (0..items.len()).filter(|&index| chosen[index]).collect()
}

/// The history of `entries` for the next agent: a header naming `agent` (the chat's
/// agent), the count and `file`, then what fits in [`BUDGET`].
pub fn prepare(entries: &[Entry], agent: &str, file: &Path) -> Handoff {
    prepare_within(entries, agent, file, BUDGET)
}

fn prepare_within(entries: &[Entry], agent: &str, file: &Path, budget: usize) -> Handoff {
    let items = items(entries);
    let total = items.len();
    // The header at its widest (every item carried) is reserved first, so the history
    // with its real counts never passes the budget.
    let widest = header(agent, total, total, file).len();
    let chosen = select(&items, budget.saturating_sub(widest));
    let mut history = header(agent, chosen.len(), total, file);
    for index in &chosen {
        history.push_str(SEPARATOR);
        history.push_str(&items[*index].render());
    }
    Handoff {
        carried: chosen.len(),
        total,
        history,
    }
}

/// The whole thread as Markdown, for the file the next agent may read.
pub fn transcript(entries: &[Entry], agent: &str, title: &str) -> String {
    let mut out = format!(
        "# {}\n\nA chat with {agent}, carried over to another agent.\n",
        title.trim()
    );
    for item in items(entries) {
        let heading = match item.kind {
            ItemKind::Message => "The person",
            ItemKind::Reply => "The agent",
            ItemKind::Plan => "The agent's plan",
            ItemKind::Error => "Error",
            ItemKind::Command => "Command",
            ItemKind::FileChange => "File change",
        };
        out.push_str(&format!("\n## {heading}\n\n"));
        if item.kind == ItemKind::Command {
            // A command's output may hold Markdown of its own; fenced, it reads as it was.
            out.push_str(&format!("````text\n{}\n````\n", item.text));
        } else {
            out.push_str(&item.text);
            out.push('\n');
        }
    }
    out
}

/// The folder carried-over chats are written to: under the system's temporary folder.
pub fn folder() -> PathBuf {
    std::env::temp_dir().join("glint-chats")
}

/// Where the chat `id`'s whole thread is written in `folder`: `chat-<id>.md`, its id
/// stripped of anything that is not a letter, a digit or `-`.
pub fn file_in(folder: &Path, id: &str) -> PathBuf {
    let id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    folder.join(format!("chat-{id}.md"))
}

/// Writes `transcript` to `file`, making its folder. The temporary folder may be shared
/// with other people (Linux's `/tmp`): the folder and the file are the person's alone
/// there, and a file already at the path (a link someone planted, say) is replaced, not
/// written through.
pub fn write(file: &Path, transcript: &str) -> io::Result<()> {
    use std::io::Write as _;
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
        private_folder(parent)?;
    }
    match std::fs::remove_file(file) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    private_file(&mut options);
    options.open(file)?.write_all(transcript.as_bytes())
}

// Who may read a file is the system's own API: Unix's modes; elsewhere the temporary
// folder is the person's own already.
#[cfg(unix)]
fn private_folder(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_folder(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn private_file(options: &mut std::fs::OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt as _;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn private_file(_: &mut std::fs::OpenOptions) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_chat::Folder;
    use crate::thread::{EntryId, ToolResult, TurnSummary};
    use serde_json::json;

    fn entry(id: u64, kind: EntryKind) -> Entry {
        Entry {
            id: EntryId(id),
            kind,
        }
    }

    fn user(id: u64, text: &str) -> Entry {
        entry(
            id,
            EntryKind::User {
                text: text.into(),
                attachments: Vec::new(),
            },
        )
    }

    fn reply(id: u64, text: &str) -> Entry {
        entry(
            id,
            EntryKind::Text {
                text: text.into(),
                streaming: false,
            },
        )
    }

    fn tool(id: u64, name: &str, input: Value, result: Option<ToolResult>) -> Entry {
        let mut call = ToolCall::new(&format!("t{id}"), name, input);
        call.result = result;
        entry(id, EntryKind::Tool(call))
    }

    fn command(id: u64, cmd: &str, output: &str, exit: Option<i64>) -> Entry {
        tool(
            id,
            "Bash",
            json!({ "command": cmd, "description": "secret purpose" }),
            Some(ToolResult {
                text: output.into(),
                images: 0,
                structured: exit.map(|code| json!({ "exitCode": code })),
                is_error: exit.is_some_and(|code| code != 0),
            }),
        )
    }

    fn edit(id: u64, path: &str) -> Entry {
        tool(
            id,
            "Edit",
            json!({ "file_path": path, "old_string": "old body", "new_string": "new body" }),
            None,
        )
    }

    fn file() -> PathBuf {
        PathBuf::from("chats").join("chat-1.md")
    }

    /// What goes to the next agent, in the chat's order: what was said, plans, errors, each
    /// command with how it ended, and the paths of the changes that were made. Thinking,
    /// attachments, what a tool was given, other tools and changes not made stay behind.
    #[test]
    fn what_of_a_thread_goes_and_in_what_order() {
        let picture = crate::attachment::Attachment::from_path(Path::new("/p/secret-picture.png"));
        let mut declined = ToolCall::new("t9", "Edit", json!({ "file_path": "/p/declined.rs" }));
        declined.status = ToolStatus::Denied;
        let notice = |level, text: &str| EntryKind::Notice {
            level,
            text: text.into(),
        };
        let entries = vec![
            entry(
                1,
                EntryKind::User {
                    text: "Fix the parser".into(),
                    attachments: vec![picture],
                },
            ),
            entry(
                2,
                EntryKind::Thinking {
                    text: "hidden reasoning".into(),
                    streaming: false,
                    duration: None,
                },
            ),
            reply(3, "Looking."),
            tool(4, "Read", json!({ "file_path": "/p/read-only.rs" }), None),
            tool(
                5,
                "TodoWrite",
                json!({ "todos": [
                    { "content": "Read", "status": "completed" },
                    { "content": "Fix", "status": "in_progress" },
                    { "content": "Test", "status": "pending" },
                ] }),
                None,
            ),
            tool(6, "ExitPlanMode", json!({ "plan": "1. Fix it" }), None),
            command(7, "cargo test", "ok", Some(0)),
            edit(8, "/p/src/lib.rs"),
            entry(9, EntryKind::Tool(declined)),
            entry(10, notice(Level::Info, "Model: opus")),
            entry(11, notice(Level::Error, "No network")),
            reply(12, "Done."),
            entry(
                13,
                EntryKind::TurnEnd(TurnSummary {
                    duration: std::time::Duration::ZERO,
                    cost_usd: None,
                    session_cost_usd: None,
                    stopped: false,
                    error: Some("Overloaded".into()),
                    answered: Vec::new(),
                }),
            ),
        ];
        let handoff = prepare(&entries, "Claude Code", &file());
        assert_eq!((handoff.carried, handoff.total), (9, 9));
        let (_, told) = handoff.history.split_once(SEPARATOR).expect("a header");
        let expected = "[The person]\nFix the parser\n\n\
            [The agent]\nLooking.\n\n\
            [The agent's plan]\n- [x] Read\n- [~] Fix\n- [ ] Test\n\n\
            [The agent's plan]\n1. Fix it\n\n\
            [Command]\n$ cargo test\nExit code: 0\nok\n\n\
            [File change]\nFile change: /p/src/lib.rs\n\n\
            [Error]\nNo network\n\n\
            [The agent]\nDone.\n\n\
            [Error]\nOverloaded";
        assert_eq!(told, expected);
        for one in &entries {
            let one = std::slice::from_ref(one);
            assert_eq!(has_items(one), !items(one).is_empty(), "{one:?}");
        }
    }

    #[test]
    fn the_order_of_choice() {
        let big = |c: char| c.to_string().repeat(1_000);
        let items: Vec<Item> = vec![
            (ItemKind::Message, "first"),
            (ItemKind::Reply, "old reply"),
            (ItemKind::FileChange, "File change: a"),
            (ItemKind::Message, "middle"),
            (ItemKind::Command, "$ newest command"),
            (ItemKind::Reply, "last reply"),
            (ItemKind::Message, "last message"),
        ]
        .into_iter()
        .map(|(kind, text)| Item {
            kind,
            text: format!("{text} {}", big('x')),
        })
        .collect();
        let cost = |index: usize| items[index].render().len() + SEPARATOR.len();
        // Room for exactly the first five picks: last message, last reply, first
        // message, newest activity (the command), newest file change.
        let budget = [6, 5, 0, 4, 2].into_iter().map(cost).sum::<usize>();
        assert_eq!(select(&items, budget), vec![0, 2, 4, 5, 6]);
        // One more item's room goes to the newest conversation not yet chosen.
        assert_eq!(select(&items, budget + cost(3)), vec![0, 2, 3, 4, 5, 6]);
        // Then the rest of the conversation, before older activity.
        let all_but_none = budget + cost(3) + cost(1);
        assert_eq!(select(&items, all_but_none), vec![0, 1, 2, 3, 4, 5, 6]);
        // With room for three, only the first three picks go, in their original order.
        let three = [6, 5, 0].into_iter().map(cost).sum::<usize>();
        assert_eq!(select(&items, three), vec![0, 5, 6]);
    }

    /// A long chat stays within the budget, in its own order, with its first and its newest
    /// words; the person's new message goes after it whole, however long.
    #[test]
    fn a_long_thread_stays_within_the_budget_and_the_message_is_never_cut() {
        let mut entries = Vec::new();
        for n in 0..400u64 {
            entries.push(user(n * 3, &format!("message {n} {}", "m".repeat(300))));
            entries.push(reply(n * 3 + 1, &format!("reply {n} {}", "r".repeat(500))));
            entries.push(command(n * 3 + 2, "make", &"o".repeat(5_000), Some(0)));
        }
        let handoff = prepare(&entries, "Claude Code", &file());
        let history = &handoff.history;
        assert!(history.len() <= BUDGET, "{}", history.len());
        assert!(handoff.carried < handoff.total);
        assert_eq!(handoff.total, 1_200);
        let at = |words: &str| history.find(words).unwrap_or_else(|| panic!("no {words}"));
        assert!(at("message 0 ") < at("message 399 "));
        assert!(at("message 399 ") < at("reply 399 "));
        let message = "M".repeat(100_000);
        let prompt = handoff.prompt(&message);
        assert!(prompt.starts_with(history.as_str()));
        assert!(prompt.ends_with(&format!("\n{message}")));
    }

    #[test]
    fn command_output_is_cut() {
        let output = format!("{}{}", "a".repeat(3_000), "TAIL".repeat(10));
        let item = &items(&[command(1, "cargo build", &output, Some(101))])[0];
        assert_eq!(item.kind, ItemKind::Command);
        assert!(item.text.contains("Exit code: 101"), "{}", item.text);
        assert!(item.text.ends_with(&"TAIL".repeat(10)));
        let output = item.text.rsplit("characters]\n").next().unwrap_or_default();
        let kept = output.matches('a').count();
        assert_eq!(kept + 40, COMMAND_OUTPUT_CHARS);
        // A short output goes whole.
        let short = &items(&[command(1, "ls", "one\ntwo", Some(0))])[0];
        assert!(
            short.text.ends_with("Exit code: 0\none\ntwo"),
            "{}",
            short.text
        );
    }

    /// The history names the chat's agent, how much of it is there and the file with the
    /// rest, which only the person can read.
    #[test]
    fn the_header_and_the_file() {
        let entries = vec![user(1, "Fix it"), reply(2, "Fixed.")];
        let root = Folder::new("handoff");
        let file = file_in(&root.join("chats"), "abc/../1");
        assert_eq!(file, root.join("chats").join("chat-abc1.md"));
        let handoff = prepare(&entries, "Claude Code", &file);
        assert!(handoff.history.starts_with(&format!(
            "This is the history of a chat with Claude Code, carried over to you. It is \
             context, not a new request. 2 of 2 items are below; the whole chat is in {}.",
            file.display()
        )));
        let whole = transcript(&entries, "Claude Code", "Parser bug");
        write(&file, &whole).unwrap_or_else(|error| panic!("{error}"));
        let written = std::fs::read_to_string(&file).unwrap_or_default();
        assert!(written.starts_with("# Parser bug"));
        assert!(written.contains("Fix it") && written.contains("Fixed."));
        #[cfg(unix)]
        for (path, mode) in [(&*root.join("chats"), 0o700), (&*file, 0o600)] {
            use std::os::unix::fs::PermissionsExt as _;
            let found = std::fs::metadata(path).expect("written").permissions();
            assert_eq!(found.mode() & 0o777, mode, "{}", path.display());
        }
    }
}

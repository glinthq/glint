//! A long chat for the tests: an agent whose first turn leaves `rounds` rounds of a reply, an edit
//! and a command in the chat (three entries and more each), and whose second turn streams a reply
//! in groups of small deltas. Each group waits at a gate of its own, and leaves a mark file once it
//! is written, so a test applies the stream as it chooses.
//!
//! Included by the tests that use it (`#[path]`), not by `common`, so the other tests do not
//! carry it unused. The agent is a shell script: the tests run on Unix only.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::AgentView;
use glint_platform::timing::HANG_GUARD;
use glint_tools::test_support::TempDir;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Entity, TestAppContext, Window, px, size,
};
use serde_json::{Value, json};

use crate::common::show_chat;

/// The window's size: a chat panel of an ordinary window.
pub const WIDTH: f32 = 700.;
pub const HEIGHT: f32 = 900.;

/// A chat made by `build` in a new window.
pub fn chat_window(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut Context<AgentView>) -> AgentView,
) -> (AnyWindowHandle, Entity<AgentView>) {
    let shown = show_chat(cx, size(px(WIDTH), px(HEIGHT)), |window, cx| {
        cx.new(|cx| build(window, cx))
    });
    cx.run_until_parked();
    shown
}

/// One reply of the first turn: a heading, a list and a code block, as agents write.
pub fn reply(round: usize) -> String {
    format!(
        "## Step {round}\n\nI looked at `reports.rs` and the **header** sizes. Here is what changes:\n\n\
         - the title keeps its size\n- the inverse tone gets darker\n- the summary splits in two\n\n\
         ```rust\nfn header_{round}(cx: &mut App) -> Div {{\n    div().child(\"Reports\")\n}}\n```\n\n\
         Then I ran the tests again; {round} of them pass now."
    )
}

/// The edit of a round: twelve lines changed.
fn edit(round: usize) -> Value {
    let old: String = (0..12).map(|n| format!("    let a{n} = {n};\n")).collect();
    let new: String = (0..12)
        .map(|n| format!("    let a{n} = {n} + {round};\n"))
        .collect();
    json!({"file_path": format!("/p/src/file{round}.rs"), "old_string": old, "new_string": new})
}

/// What the command of a round printed: thirty lines.
fn output() -> String {
    (0..30).map(|n| format!("test case_{n} ... ok\n")).collect()
}

/// The `n`-th delta of the streamed reply: a few words, and a new paragraph now and then.
pub fn delta(n: usize) -> String {
    if n % 12 == 11 {
        "\n\n".to_string()
    } else {
        format!("word{n} and `code` ")
    }
}

/// The streamed reply in full after its first `deltas` deltas.
pub fn streamed(deltas: usize) -> String {
    (0..deltas).map(delta).collect()
}

fn say(line: Value) -> Step {
    Step::Say(line.to_string())
}

fn result() -> Step {
    say(json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": 5}))
}

/// The gate after the last group: the streamed reply ends, and the turn with it.
pub const END: &str = "end";

/// The gate of group `group` of the streamed reply.
pub fn gate(group: usize) -> String {
    format!("group-{group}")
}

/// The mark file group `group` leaves once it is written.
pub fn mark(group: usize) -> String {
    format!("written-{group}")
}

/// The stand-in agent: its first turn leaves `rounds` rounds in the chat, its second
/// streams a group of as many deltas as each of `groups` says, `pause` milliseconds apart after
/// the first group. Returns the program to run.
pub fn agent(dir: &Path, rounds: usize, groups: &[usize], pause: u64) -> String {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started("long-chat"),
        Step::Read,
    ];
    for round in 0..rounds {
        let id = format!("m{round}");
        let message = |content: Value| {
            say(json!({"type": "assistant", "message": {"id": id, "content": [content]}}))
        };
        let answer = |tool: String, text: String| {
            say(json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": tool, "content": text}]}}))
        };
        steps.push(message(json!({"type": "text", "text": reply(round)})));
        steps.push(message(
            json!({"type": "tool_use", "id": format!("e{round}"),
            "name": "Edit", "input": edit(round)}),
        ));
        steps.push(answer(format!("e{round}"), "ok".into()));
        steps.push(message(
            json!({"type": "tool_use", "id": format!("b{round}"),
            "name": "Bash", "input": {"command": "cargo test"}}),
        ));
        steps.push(answer(format!("b{round}"), output()));
    }
    steps.push(result());
    // The second turn: a reply streamed in small deltas.
    steps.push(Step::Read);
    let stream = |event: Value| say(json!({"type": "stream_event", "event": event}));
    steps.push(stream(
        json!({"type": "message_start", "message": {"id": "streamed"}}),
    ));
    steps.push(stream(json!({"type": "content_block_start", "index": 0,
        "content_block": {"type": "text", "text": ""}})));
    let mut deltas = 0..;
    for (group, count) in groups.iter().enumerate() {
        steps.push(Step::Wait(gate(group)));
        for n in deltas.by_ref().take(*count) {
            steps.push(stream(json!({"type": "content_block_delta", "index": 0,
                "delta": {"type": "text_delta", "text": delta(n)}})));
            if group > 0 && pause > 0 {
                steps.push(Step::Sleep(pause));
            }
        }
        steps.push(Step::Write {
            path: dir.join(mark(group)).display().to_string(),
            text: "written".into(),
        });
    }
    // The reply ends when the test says so: until then the turn runs.
    steps.push(Step::Wait(END.into()));
    steps.push(stream(json!({"type": "content_block_stop", "index": 0})));
    steps.push(result());
    fake::write(dir, &steps)
        .expect("the agent's script")
        .display()
        .to_string()
}

/// A Claude Code transcript of `rounds` rounds: a message, a reply with a command, and
/// what the command printed (three entries each, read back).
pub fn transcript(rounds: usize) -> String {
    let mut lines = Vec::new();
    for round in 0..rounds {
        lines.push(json!({"type": "user", "message": {"role": "user",
            "content": format!("Round {round}: make the header smaller")}}));
        lines.push(
            json!({"type": "assistant", "message": {"id": format!("m{round}"),
            "role": "assistant", "content": [
                {"type": "text", "text": reply(round)},
                {"type": "tool_use", "id": format!("b{round}"), "name": "Bash",
                    "input": {"command": "cargo test"}}]}}),
        );
        lines.push(
            json!({"type": "user", "message": {"role": "user", "content": [
            {"tool_use_id": format!("b{round}"), "type": "tool_result",
                "content": "test result: ok. 30 passed"}]}}),
        );
    }
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// What Past Chats lists for the Claude Code transcript at `path`.
pub fn summary(path: PathBuf, folder: &Path) -> glint_agent::history::SessionSummary {
    glint_agent::history::SessionSummary {
        id: "long".into(),
        title: String::new(),
        modified: std::time::SystemTime::now(),
        path,
        agent: glint_agent::Agent::Claude,
        folder: folder.to_path_buf(),
        branch: None,
        profile: None,
        machine: None,
    }
}

/// A chat with the stand-in agent of [`agent`], its first turn over.
pub struct LongChat {
    pub dir: TempDir,
    pub window: AnyWindowHandle,
    pub view: Entity<AgentView>,
    groups: Vec<usize>,
}

impl LongChat {
    /// Opens the chat and runs its first turn to its end.
    pub fn open(cx: &mut TestAppContext, rounds: usize, groups: &[usize]) -> Self {
        Self::paced(cx, rounds, groups, 0)
    }

    /// [`Self::open`], the deltas after the first group `pause` milliseconds apart.
    pub fn paced(cx: &mut TestAppContext, rounds: usize, groups: &[usize], pause: u64) -> Self {
        let dir = TempDir::new("long-chat").expect("a folder");
        let program = agent(dir.path(), rounds, groups, pause);
        let (window, view) =
            chat_window(cx, |window, cx| AgentView::new(None, &program, window, cx));
        let chat = Self {
            dir,
            window,
            view,
            groups: groups.to_vec(),
        };
        chat.send(cx, "Make the header smaller");
        chat.turn_over(cx);
        chat
    }

    /// Sends `text`, as the person does.
    pub fn send(&self, cx: &mut TestAppContext, text: &str) {
        cx.update(|cx| self.view.update(cx, |view, cx| view.send(text, cx)));
    }

    /// Applies what the agent reports until its turn is over.
    pub fn turn_over(&self, cx: &mut TestAppContext) {
        let started = Instant::now();
        while cx.update(|cx| {
            self.view.update(cx, |view, cx| {
                view.pump(cx);
                view.session().thread().is_running()
            })
        }) {
            assert!(started.elapsed() < HANG_GUARD, "the turn never ended");
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }
        cx.run_until_parked();
    }

    /// Lets group `group` of the streamed reply go, and does not wait for it.
    pub fn start(&self, group: usize) {
        fake::open_gate(self.dir.path(), &gate(group)).expect("the gate");
    }

    /// Whether the agent has written group `group`.
    pub fn written(&self, group: usize) -> bool {
        self.dir.path().join(mark(group)).exists()
    }

    /// Lets group `group` of the streamed reply go, and waits until all of it has reached the
    /// chat, which has applied none of it yet: the app does not run meanwhile.
    pub fn release(&self, cx: &mut TestAppContext, group: usize) {
        let waiting =
            |cx: &mut TestAppContext| cx.update(|cx| self.view.read(cx).session().waiting());
        let whole = waiting(cx) + self.groups[group];
        fake::open_gate(self.dir.path(), &gate(group)).expect("the gate");
        let started = Instant::now();
        while waiting(cx) < whole {
            assert!(
                started.elapsed() < HANG_GUARD,
                "the group never reached the chat"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Lets the streamed reply end, and the turn with it.
    pub fn finish(&self) {
        fake::open_gate(self.dir.path(), END).expect("the gate");
    }

    /// The last reply as the thread holds it: the streamed one, once it started.
    pub fn reply(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| {
            let thread = self.view.read(cx).session().thread();
            thread
                .entries()
                .iter()
                .rev()
                .find_map(|entry| match &entry.kind {
                    glint_agent::EntryKind::Text { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .unwrap_or_default()
        })
    }
}

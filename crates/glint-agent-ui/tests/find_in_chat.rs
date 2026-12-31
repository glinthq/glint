//! Find in a chat: ⌘F opens a bar over the conversation that finds what the person and the agent
//! said, as the editor's find bar finds in a file. Every match is painted, the current one stronger
//! and in view; Enter and ⌘G go round them.
//!
//! The conversations are Claude Code transcripts the chat reads back, as Past Chats opens
//! a chat. A reply that streams comes from a stand-in Claude Code (Unix).
//!
//! The chat is drawn as a pane draws it, as a cached view under the app's own root, so a
//! redraw asked for the wrong way never comes, as in the app.

use crate::common;

#[cfg(unix)]
use std::time::Instant;
use std::time::{Duration, SystemTime};

use common::{frame, press, setup, type_text};
use glint_agent::Agent;
use glint_agent::history::SessionSummary;
use glint_agent::thread::{EntryId, EntryKind};
use glint_agent_ui::agent::AgentView;
#[cfg(unix)]
use glint_platform::timing::HANG_GUARD;
use glint_tools::test_support::TempDir;
use gpui_kit::base::TextSelection;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Hsla, Modifiers, MouseButton, Pixels, Point,
    ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size,
};
use serde_json::{Value, json};

/// A chat whose agent is not there: nothing is sent anywhere.
const NO_AGENT: &str = "/nonexistent/claude";

/// A line of the chat's text: its 12 px text with a 19 px line.
const LINE: f32 = 19.;

/// How far above the conversation's bottom the jump-to-latest button reaches while it shows:
/// gpui-component's message scroller centres a 2 rem button 1 rem above the bottom.
const JUMP_BUTTON_TOP: f32 = 16. + 32.;

/// A chat in a window of its own, and the folder of its transcript or its agent.
struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    dir: TempDir,
}

impl Chat {
    /// A chat with the agent `program` in `dir`, in a 900×700 window under the app's own root.
    fn with_agent(cx: &mut TestAppContext, dir: TempDir, program: &str) -> Self {
        setup(cx);
        cx.executor().allow_parking();
        let (window, view) = common::show_chat(cx, size(px(900.), px(700.)), |window, cx| {
            cx.new(|cx| AgentView::new(None, program, window, cx))
        });
        cx.run_until_parked();
        Self { window, view, dir }
    }

    /// A chat that shows the conversation `lines`, read back from a transcript as Past Chats
    /// opens a chat, at its end.
    fn of(cx: &mut TestAppContext, lines: Vec<Value>) -> Self {
        let dir = TempDir::new("find-in-chat").expect("a folder");
        let path = dir.path().join("find.jsonl");
        let transcript: String = lines.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(&path, transcript).expect("the transcript");
        let summary = SessionSummary {
            id: "find".into(),
            title: String::new(),
            modified: SystemTime::now(),
            path,
            agent: Agent::Claude,
            folder: dir.path().to_path_buf(),
            branch: None,
            profile: None,
            machine: None,
        };
        let chat = Self::with_agent(cx, dir, NO_AGENT);
        let view = chat.view.clone();
        cx.update(|cx| view.update(cx, |view, cx| view.open_session(&summary, cx)));
        chat.settle(cx);
        chat
    }

    /// Lets the app run and draws a few frames.
    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..4 {
            cx.run_until_parked();
            frame(cx, self.window);
        }
    }

    /// Presses `keys` and lets the app draw what that asked for.
    fn key(&self, cx: &mut TestAppContext, keys: &str) {
        press(cx, self.window, keys);
        self.settle(cx);
    }

    /// ⌘F with the keyboard in the chat's message field.
    fn open_bar(&self, cx: &mut TestAppContext) {
        common::with_window(cx, self.window, &self.view, |view, window, cx| {
            view.focus_prompt(window, cx)
        });
        self.settle(cx);
        self.key(cx, "cmd-f");
    }

    /// Types `text` in the field with the keyboard, in place of what it holds.
    fn find(&self, cx: &mut TestAppContext, text: &str) {
        // The kit's field selects all with the key of the system the tests run on, whatever
        // keys the app's own commands take.
        let select_all = if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        };
        press(cx, self.window, select_all);
        if text.is_empty() {
            press(cx, self.window, "backspace");
        } else {
            type_text(cx, self.window, text);
        }
        self.settle(cx);
    }

    /// What the bar says beside its field: "1 of 5", "No results", nothing.
    fn count(&self, cx: &mut TestAppContext) -> String {
        let count = cx.read(|cx| self.view.read(cx).find_count(self.window, cx));
        count.unwrap_or_default()
    }

    /// The number of the current match and how many there are, from "3 of 12".
    fn place(&self, cx: &mut TestAppContext) -> (usize, String) {
        let count = self.count(cx);
        let (current, total) = count.split_once(" of ").expect("\"N of M\"");
        (current.parse().expect("a number"), total.to_string())
    }

    fn query(&self, cx: &mut TestAppContext) -> String {
        cx.read(|cx| self.view.read(cx).find_query(self.window, cx))
    }

    fn current(&self, cx: &mut TestAppContext) -> Option<EntryId> {
        cx.read(|cx| self.view.read(cx).find_current(self.window))
    }

    /// The colors the matches of `entry` are painted in, in order.
    fn painted(&self, cx: &mut TestAppContext, entry: EntryId) -> Vec<Hsla> {
        cx.read(|cx| self.view.read(cx).find_painted(self.window, entry, cx))
    }

    /// Whether the bar is open and drawn, with the keyboard in its field; else the keyboard is
    /// in the chat's message field.
    fn finds(&self, cx: &mut TestAppContext) -> bool {
        let (open, in_bar, in_field) =
            common::with_window(cx, self.window, &self.view, |view, window, cx| {
                (
                    view.is_find_open(window.window_handle()),
                    view.is_find_focused(window, cx),
                    view.is_prompt_focused(window, cx),
                )
            });
        assert_eq!((in_bar, in_field), (open, !open));
        assert_eq!(self.bounds(cx, "agent-find-bar".into()).is_some(), open);
        open
    }

    fn bounds(&self, cx: &mut TestAppContext, selector: String) -> Option<Bounds<Pixels>> {
        VisualTestContext::from_window(self.window, cx)
            .debug_bounds(Box::leak(selector.into_boxed_str()))
    }

    /// The message or the reply `id`, drawn: where its text is.
    fn text_of(&self, cx: &mut TestAppContext, id: EntryId) -> Option<Bounds<Pixels>> {
        let message = self.bounds(cx, format!("agent-message-text-{}", id.0));
        message.or_else(|| self.bounds(cx, format!("agent-reply-{}", id.0)))
    }

    /// Where the conversation is drawn.
    fn conversation(&self, cx: &mut TestAppContext) -> Bounds<Pixels> {
        let conversation = self.bounds(cx, "agent-conversation".into());
        conversation.expect("the conversation")
    }

    /// Whether the line that starts at `top` is in sight in the conversation.
    fn in_sight(&self, cx: &mut TestAppContext, top: Pixels) -> bool {
        let shown = self.conversation(cx);
        top >= shown.top() - px(0.5) && top + px(LINE) <= shown.bottom() + px(0.5)
    }

    /// Whether the first line of `id` is in sight.
    fn starts_in_sight(&self, cx: &mut TestAppContext, id: EntryId) -> bool {
        let text = self.text_of(cx, id);
        text.is_some_and(|text| self.in_sight(cx, text.top()))
    }

    /// Whether the line that starts at `top` is drawn clear of the bar, below its card.
    fn clear_of_the_bar(&self, cx: &mut TestAppContext, top: Pixels) -> bool {
        let bar = self.bounds(cx, "agent-find-bar".into()).expect("the bar");
        top >= bar.bottom()
    }

    /// The person's messages, or the agent's replies.
    fn entries(&self, cx: &mut TestAppContext, replies: bool) -> Vec<EntryId> {
        cx.read(|cx| {
            let entries = self.view.read(cx).session().thread().entries().iter();
            let of_the_kind = entries.filter(|entry| match entry.kind {
                EntryKind::Text { .. } => replies,
                EntryKind::User { .. } => !replies,
                _ => false,
            });
            of_the_kind.map(|entry| entry.id).collect()
        })
    }

    /// Drags from `from` to `to` and returns the text the window has selected then.
    fn drag(&self, cx: &mut TestAppContext, from: Point<Pixels>, to: Point<Pixels>) -> String {
        let mut visual = VisualTestContext::from_window(self.window, cx);
        visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        for step in 1..=4 {
            let part = step as f32 / 4.;
            let at = point(
                from.x + (to.x - from.x) * part,
                from.y + (to.y - from.y) * part,
            );
            visual.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::default());
            visual.update(|window, _| window.refresh());
            visual.run_until_parked();
        }
        visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        self.settle(cx);
        cx.update_window(self.window, |_, window, cx| {
            TextSelection::selected_text(window, cx)
        })
        .expect("window")
    }
}

/// `editor.find_match` and `editor.find_match_active`.
fn match_colors(cx: &mut TestAppContext) -> (Hsla, Hsla) {
    cx.update(|cx| {
        let t = glint_theme::theme(cx);
        (t.editor.find_match, t.editor.find_match_active)
    })
}

/// What the person typed, as a transcript records it.
fn person(text: &str) -> Value {
    json!({"type": "user", "message": {"role": "user", "content": text}})
}

/// A reply of the agent's, as a transcript records it.
fn agent(id: &str, text: &str) -> Value {
    json!({"type": "assistant", "message": {"id": id, "role": "assistant",
        "content": [{"type": "text", "text": text}]}})
}

/// The agent's steps: its thinking, a command, and what the command printed.
fn steps(id: &str, thinking: &str, command: &str, output: &str) -> Vec<Value> {
    let tool = format!("{id}-tool");
    vec![
        json!({"type": "assistant", "message": {"id": id, "role": "assistant", "content": [
            {"type": "thinking", "thinking": thinking},
            {"type": "tool_use", "id": tool, "name": "Bash", "input": {"command": command}}]}}),
        json!({"type": "user", "message": {"role": "user", "content": [
            {"tool_use_id": tool, "type": "tool_result", "content": output}]}}),
    ]
}

/// What the person and the agent said about the parser: "parser" seven times in messages and
/// replies, twice of them in a picture's description or its file's name, and three times more in
/// the agent's steps.
fn parser_chat() -> Vec<Value> {
    let mut lines = vec![person("Make the parser faster")];
    lines.extend(steps(
        "m1",
        "Pondering the parser in thinking",
        "grep -c parser src",
        "parser.rs: 12 matches",
    ));
    lines.push(agent("m2", "I'll profile the **parser** first."));
    lines.push(agent(
        "m3",
        "The parser spends its time in `lex()`:\n\n```rust\nfn parser() {}\n```",
    ));
    lines.push(person("Thanks, ship the parser change"));
    lines.push(agent("m4", "ALPHA BRAVO\n\nCHARLIE DELTA"));
    lines.push(agent(
        "m5",
        "Before: ![how the parser\nworks](https://pictures.example/1.png), \
         after: ![](https://pictures.example/parser-2.png).",
    ));
    lines
}

/// Twelve turns, each a question and a reply that starts with "needle N", with lines
/// under it: taller than the window, so going to a needle scrolls.
fn needles() -> Vec<Value> {
    let filler = (1..=6)
        .map(|n| format!("Line {n} of the answer, which says nothing more."))
        .collect::<Vec<_>>()
        .join("\n\n");
    (1..=12)
        .flat_map(|n| {
            [
                person(&format!("Question {n}")),
                agent(&format!("r{n}"), &format!("needle {n}\n\n{filler}")),
            ]
        })
        .collect()
}

/// ⌘F with the keyboard in a chat's field or in its conversation opens its bar with the keyboard in
/// the bar's field; text selected in the conversation becomes the query, its first line.
#[gpui_kit::test]
fn cmd_f_opens_the_bar(cx: &mut TestAppContext) {
    let chat = Chat::of(cx, parser_chat());
    chat.open_bar(cx);
    assert!(chat.finds(cx));
    chat.key(cx, "escape");
    assert!(!chat.finds(cx));

    // The keyboard in the chat itself, as a click in its conversation puts it.
    common::with_window(cx, chat.window, &chat.view, |view, window, cx| {
        let handle = gpui_kit::Focusable::focus_handle(view, cx);
        window.focus(&handle, cx);
    });
    chat.settle(cx);
    chat.key(cx, "cmd-f");
    assert!(chat.finds(cx));
    chat.key(cx, "escape");

    // A selection that runs from a reply's first line into its second paragraph: its
    // first line is the query.
    let reply = chat.entries(cx, true)[2];
    let shown = chat.text_of(cx, reply).expect("the reply");
    let from = shown.origin + point(px(1.), px(LINE / 2.));
    let to = point(shown.left() + px(40.), shown.bottom() - px(LINE / 2.));
    let selected = chat.drag(cx, from, to);
    assert!(selected.starts_with("ALPHA BRAVO\n"), "{selected:?}");
    chat.key(cx, "cmd-f");
    assert!(chat.finds(cx));
    assert_eq!(chat.query(cx), "ALPHA BRAVO");
    assert_eq!(chat.count(cx), "1 of 1");
}

/// Typing counts the matches in the person's messages and the agent's replies, as they are shown:
/// in any case, a run of spaces as one, without Markdown's marks, a picture as the link it is drawn
/// as. The agent's steps are not searched.
#[gpui_kit::test]
fn the_count_and_what_is_searched(cx: &mut TestAppContext) {
    let chat = Chat::of(cx, parser_chat());
    let pictures = chat.entries(cx, true)[3];
    chat.open_bar(cx);
    assert_eq!(chat.count(cx), "", "an empty field has no count");
    for (query, count, in_the_pictures) in [
        ("parser", "1 of 7", 2),
        ("PARSER", "1 of 7", 2),
        ("parser   spends", "1 of 1", 0),
        ("parser works", "1 of 1", 1),
        ("**parser**", "No results", 0),
        // The thinking, the command and its output.
        ("pondering", "No results", 0),
        ("grep -c", "No results", 0),
        ("12 matches", "No results", 0),
        ("", "", 0),
    ] {
        chat.find(cx, query);
        assert_eq!(chat.count(cx), count, "{query:?}");
        let painted = chat.painted(cx, pictures).len();
        assert_eq!(painted, in_the_pictures, "{query:?}");
    }
}

/// The current match in the first message of a short chat is drawn clear of the bar, which makes
/// room above it. Escape and × close the bar, take the paint and that room away and put the
/// keyboard in the chat's field. ⌘F again shows the kept query, selected: Enter and ⇧Enter step and
/// leave it, and what is typed takes its place.
#[gpui_kit::test]
fn the_find_bar(cx: &mut TestAppContext) {
    let chat = Chat::of(cx, parser_chat());
    let (first, spends) = (chat.entries(cx, false)[0], chat.entries(cx, true)[1]);
    chat.open_bar(cx);
    chat.find(cx, "parser");
    assert_eq!(chat.count(cx), "1 of 7");
    assert_eq!(chat.current(cx), Some(first));
    let line = chat.text_of(cx, first).expect("the first message").top();
    assert!(chat.clear_of_the_bar(cx, line) && chat.in_sight(cx, line));
    assert_eq!(chat.painted(cx, spends).len(), 2);

    chat.key(cx, "escape");
    assert!(!chat.finds(cx));
    assert_eq!(chat.painted(cx, spends), []);
    let closed = chat.text_of(cx, first).expect("the first message").top();
    assert!(closed < line, "{closed:?} then {line:?}");

    chat.key(cx, "cmd-f");
    for (key, count) in [("enter", "2 of 7"), ("shift-enter", "1 of 7")] {
        chat.key(cx, key);
        assert_eq!((&*chat.query(cx), &*chat.count(cx)), ("parser", count));
    }
    assert_eq!(chat.painted(cx, spends).len(), 2);
    type_text(cx, chat.window, "lex");
    chat.settle(cx);
    assert_eq!(chat.query(cx), "lex");
    assert_eq!(chat.painted(cx, spends).len(), 1);
    let close = chat.bounds(cx, "agent-find-close".into()).expect("×");
    VisualTestContext::from_window(chat.window, cx)
        .simulate_click(close.center(), Modifiers::none());
    chat.settle(cx);
    assert!(!chat.finds(cx));
    assert_eq!(chat.painted(cx, spends), []);
}

/// Enter, ⇧Enter, ⌘G and ⇧⌘G (F3 and ⇧F3 on Windows and Linux) go round the matches of a long chat;
/// the current one is painted stronger and scrolled into view, in the first message clear of the
/// bar.
#[gpui_kit::test]
fn stepping_round_the_matches(cx: &mut TestAppContext) {
    let mut lines = vec![person("Where is the needle?")];
    lines.extend(needles());
    let chat = Chat::of(cx, lines);
    let mut matches = vec![chat.entries(cx, false)[0]];
    matches.extend(chat.entries(cx, true));
    let (normal, active) = match_colors(cx);
    chat.open_bar(cx);
    chat.find(cx, "needle");
    let (at, total) = chat.place(cx);
    assert_eq!(total, "13");
    assert!(at > 1, "the chat opened at its end: {at}");

    // Down to the last, and round to the first.
    let mut was = matches[at - 1];
    let steps = (at + 1..=13).chain([1]).map(|to| ("enter", to));
    // Back to the last, and on: up through replies not drawn before, whose text is read only then.
    let more = [("shift-enter", 13), ("cmd-g", 1), ("shift-cmd-g", 13)];
    let up = [12, 11, 10].map(|to| ("shift-cmd-g", to));
    for (key, to) in steps.chain(more).chain(up) {
        chat.key(cx, key);
        assert_eq!(chat.place(cx).0, to, "{key}");
        let now = matches[to - 1];
        assert_eq!(chat.current(cx), Some(now));
        assert!(chat.starts_in_sight(cx, now), "{key} to {to}");
        assert_eq!(chat.painted(cx, now), [active], "{key} to {to}");
        if chat.starts_in_sight(cx, was) {
            assert_eq!(chat.painted(cx, was), [normal], "{key} to {to}");
        }
        if to == 1 {
            let line = chat.text_of(cx, now).expect("the first message").top();
            assert!(chat.clear_of_the_bar(cx, line));
        }
        was = now;
    }

    // The keys of Windows and Linux.
    cx.update(|cx| {
        glint_theme::set_platform(glint_theme::Platform::Windows, cx);
        cx.bind_keys(glint_agent_ui::agent::key_bindings(
            glint_theme::Platform::Windows,
        ));
    });
    for (key, to) in [("f3", 11), ("shift-f3", 10)] {
        chat.key(cx, key);
        assert_eq!(chat.place(cx).0, to, "{key}");
    }
}

/// In a reply taller than the window every match comes into sight, clear of the bar and, scrolled
/// up from below, of the jump-to-latest button that shows while the conversation is held above its
/// end. So does one in a reply that was not drawn yet, and a picture's description.
#[gpui_kit::test]
fn every_match_of_a_long_reply_comes_into_sight(cx: &mut TestAppContext) {
    let picture = |words: &str| format!("![{words}](https://pictures.example/p.png)");
    let lines: String = (1..=60).map(|n| format!("\n\nLine {n}.")).collect();
    let early = format!("{}{lines}", picture("the early needle"));
    let paragraphs = (2..=40).map(|n| match n % 4 {
        0 => picture(&format!("needle {n}")),
        _ => format!("needle {n} of the answer, which says nothing more."),
    });
    let late = paragraphs.collect::<Vec<_>>().join("\n\n");
    let conversation = [
        person("Explain it"),
        agent("r1", &early),
        person("And the rest"),
        agent("r2", &late),
    ];
    let chat = Chat::of(cx, conversation.to_vec());
    let replies = chat.entries(cx, true);
    chat.open_bar(cx);
    chat.find(cx, "needle");
    // Round past the last needle to the first, at the first reply's top.
    let (mut at, total) = chat.place(cx);
    assert_eq!(total, "40");
    while at != 1 {
        chat.key(cx, "enter");
        at = chat.place(cx).0;
    }
    let lowest = chat.conversation(cx).bottom() - px(JUMP_BUTTON_TOP);
    let mut under_the_button = 0;
    loop {
        let reply = replies[usize::from(at > 1)];
        assert_eq!(chat.current(cx), Some(reply), "needle {at}");
        let line = cx.read(|cx| chat.view.read(cx).find_current_line(chat.window));
        let line = line.expect("the current match's line");
        assert!(chat.clear_of_the_bar(cx, line.top()), "needle {at}");
        assert!(chat.in_sight(cx, line.top()), "needle {at}");
        if at == 40 {
            break;
        }
        // At the conversation's end the button is gone, and the last lines cannot rise.
        let held = cx.read(|cx| chat.view.read(cx).is_scrolled_up(chat.window, cx));
        if held {
            under_the_button += 1;
            assert!(line.bottom() <= lowest, "needle {at}: {line:?}, {lowest:?}");
        }
        chat.key(cx, "enter");
        at += 1;
    }
    assert!(under_the_button > 20, "{under_the_button}");
}

/// Typing makes the first match at or below the top of what is in sight the current one, as the
/// editor starts from its caret.
#[gpui_kit::test]
fn typing_starts_where_the_person_reads(cx: &mut TestAppContext) {
    let chat = Chat::of(cx, needles());
    let replies = chat.entries(cx, true);
    // Up into the middle of the chat, as the wheel scrolls it, until the top cuts a reply under its
    // needle. How far that is depends on the font, so on the system.
    let shown = chat.conversation(cx);
    let scroll = |cx: &mut TestAppContext, by: f32| {
        VisualTestContext::from_window(chat.window, cx).simulate_event(ScrollEvent {
            position: shown.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(by))),
            ..Default::default()
        });
        chat.settle(cx);
    };
    let cuts = |cx: &mut TestAppContext, id: EntryId| {
        let text = chat.text_of(cx, id);
        text.is_some_and(|text| text.top() < shown.top() - px(LINE) && text.bottom() > shown.top())
    };
    scroll(cx, 1000.);
    let cut = (0..20).find_map(|_| {
        let cut = replies.iter().position(|id| cuts(cx, *id));
        if cut.is_none() {
            scroll(cx, 20.);
        }
        cut
    });
    let first = cut.expect("a reply that the top cuts") + 1;
    assert!((1..11).contains(&first), "in its middle: {}", first + 1);
    let next = chat.text_of(cx, replies[first]).expect("the next reply");
    assert!(next.top() >= shown.top(), "{next:?} in {shown:?}");

    chat.open_bar(cx);
    chat.find(cx, "needle");
    assert_eq!(chat.current(cx), Some(replies[first]));
    assert_eq!(chat.place(cx).0, first + 1);
}

/// A long message folded at its twelfth line opens (as Show more) when its current match is in the
/// part that is folded; a match in the part in sight leaves it folded.
#[gpui_kit::test]
fn a_folded_message_opens_at_its_match(cx: &mut TestAppContext) {
    let log = (1..=40).map(|n| match n {
        2 => format!("error[E0{n:03}]: build step {n} failed early"),
        30 => format!("error[E0{n:03}]: build step {n} failed with a needle"),
        _ => format!("error[E0{n:03}]: build step {n} failed"),
    });
    let log = log.collect::<Vec<_>>().join("\n");
    let conversation = [
        person(&log),
        agent("m1", "Looking at it."),
        person("And then?"),
    ];
    let chat = Chat::of(cx, conversation.to_vec());
    let message = chat.entries(cx, false)[0];
    let more = format!("agent-message-more-{}", message.0);
    assert!(chat.bounds(cx, more).is_some(), "the log is folded");
    chat.open_bar(cx);
    // It stays open as the search moves on.
    for (query, open) in [("early", false), ("needle", true), ("early", true)] {
        chat.find(cx, query);
        assert_eq!(chat.count(cx), "1 of 1", "{query}");
        let is_open = cx.read(|cx| chat.view.read(cx).is_message_open(message));
        assert_eq!(is_open, open, "{query}");
        if query == "needle" {
            let text = chat.text_of(cx, message).expect("its text");
            assert!(chat.in_sight(cx, text.top() + px(LINE * 29.)));
            let (_, active) = match_colors(cx);
            assert_eq!(chat.painted(cx, message), [active]);
        }
    }
}

/// A reply that streams gains matches as it comes, and the current match stays the one it was;
/// while the bar is open with a match, the conversation does not follow the reply's end down.
#[cfg(unix)]
#[gpui_kit::test]
fn a_streaming_reply(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, Step};
    let event =
        |event: Value| Step::Say(json!({"type": "stream_event", "event": event}).to_string());
    let delta = |text: &str| {
        event(json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": text}}))
    };
    let more = |n| format!("\n\nLine {n} of what the agent goes on to say.");
    let rest = format!("{}\n\nneedle two", (1..=60).map(more).collect::<String>());
    let whole = json!({"type": "assistant", "message": {"id": "m1", "content": [
        {"type": "text", "text": format!("needle one{rest}")}]}});
    let end = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
    let steps = [
        Step::Read,
        fake::initialized(),
        fake::session_started("find-stream"),
        Step::Read,
        event(json!({"type": "message_start", "message": {"id": "m1"}})),
        event(json!({"type": "content_block_start", "index": 0,
            "content_block": {"type": "text", "text": ""}})),
        delta("needle one"),
        Step::Wait("more".into()),
        delta(&rest),
        Step::Wait("end".into()),
        event(json!({"type": "content_block_stop", "index": 0})),
        Step::Say(whole.to_string()),
        Step::Say(end.into()),
    ];
    let dir = TempDir::new("find-in-chat-stream").expect("a folder");
    let program = fake::write(dir.path(), &steps).expect("the stand-in");
    let chat = Chat::with_agent(cx, dir, &program.display().to_string());
    let until = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&AgentView) -> bool| {
        let started = Instant::now();
        while !cx.update(|cx| {
            chat.view.update(cx, |view, cx| {
                view.pump(cx);
                done(view)
            })
        }) {
            assert!(started.elapsed() < HANG_GUARD, "{what} never came");
            std::thread::sleep(Duration::from_millis(1));
            cx.run_until_parked();
        }
        chat.settle(cx);
    };
    let says = |view: &AgentView, words: &str| {
        let entries = view.session().thread().entries();
        entries.iter().any(
            |entry| matches!(&entry.kind, EntryKind::Text { text, .. } if text.contains(words)),
        )
    };

    cx.update(|cx| chat.view.update(cx, |view, cx| view.send("Go on", cx)));
    until(cx, "the reply's first part", &|view| {
        says(view, "needle one")
    });
    let reply = chat.entries(cx, true)[0];
    chat.open_bar(cx);
    chat.find(cx, "needle");
    // Its first part, its second part, and the turn's end.
    for (gate, count) in [("", "1 of 1"), ("more", "1 of 2"), ("end", "1 of 2")] {
        if !gate.is_empty() {
            fake::open_gate(chat.dir.path(), gate).expect("the gate");
            until(cx, gate, &|view| match gate {
                "more" => says(view, "needle two"),
                _ => !view.session().thread().is_running(),
            });
        }
        assert_eq!(chat.count(cx), count, "{gate:?}");
        assert_eq!(chat.current(cx), Some(reply), "{gate:?}");
        assert!(chat.starts_in_sight(cx, reply), "{gate:?}");
    }
}

/// A chat shown in two windows has a find bar in each, with its own query and its own current
/// match. Closed in one, the bar stays open in the other.
#[gpui_kit::test]
fn a_chat_in_two_windows_has_a_bar_in_each(cx: &mut TestAppContext) {
    let here = Chat::of(cx, parser_chat());
    let shared = here.view.clone();
    let (window, view) = common::show_chat(cx, size(px(900.), px(700.)), |_, _| shared);
    let dir = TempDir::new("find-in-chat-there").expect("a folder");
    let there = Chat { window, view, dir };
    let says = |chat: &Chat, cx: &mut TestAppContext| (chat.query(cx), chat.count(cx));

    here.open_bar(cx);
    here.find(cx, "parser");
    there.open_bar(cx);
    there.find(cx, "ship");
    let first = here.current(cx);
    assert_eq!(says(&here, cx), ("parser".into(), "1 of 7".into()));
    assert_eq!(says(&there, cx), ("ship".into(), "1 of 1".into()));
    assert_ne!(there.current(cx), first);

    there.find(cx, "parser");
    there.key(cx, "enter");
    assert_eq!(says(&there, cx), ("parser".into(), "2 of 7".into()));
    assert_eq!(says(&here, cx), ("parser".into(), "1 of 7".into()));
    assert_eq!(here.current(cx), first);

    there.key(cx, "escape");
    assert!(!there.finds(cx));
    assert!(here.finds(cx));
    assert_eq!(says(&here, cx), ("parser".into(), "1 of 7".into()));
}

/// More than a thousand matches count as "1000+", and the chat stays responsive.
///
/// Budget (`cargo perf-test`): a key in the bar, and the frame that shows what it found, take less
/// than the 100 ms a person takes for instant. One iteration a process: the window is the test's
/// own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn a_thousand_matches(cx: &mut TestAppContext) {
    let many = (1..=1500)
        .map(|n| format!("match {n}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let chat = Chat::of(cx, vec![person("Print them"), agent("m1", &many)]);
    chat.open_bar(cx);
    chat.find(cx, "match");
    assert_eq!(chat.place(cx).1, "1000+");

    // One key, "match" to "matc" and back, both found more than a thousand times, and the
    // frame that draws each.
    cx.update_window(chat.window, |_, window, cx| {
        window.dispatch_keystroke(gpui_kit::Keystroke::parse("backspace").expect("a key"), cx)
    })
    .expect("window");
    frame(cx, chat.window);
    type_text(cx, chat.window, "h");
    frame(cx, chat.window);
    chat.settle(cx);
    assert_eq!(chat.place(cx).1, "1000+");
}

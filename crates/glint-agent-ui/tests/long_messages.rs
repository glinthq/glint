//! A long message the person sent folds, as in the Claude app. Past twelve lines of the
//! chat's text
//! the bubble shows only those, fading out, with Show more under them; Show more shows all
//! of it and becomes Show less. Whether a message is long goes by its text as laid out at
//! the bubble's width, so the same message in a chat wide enough for it shows no button.
//! The agent's replies never fold.
//!
//! The chat is drawn here as a pane draws it, as a cached view, and what is drawn is looked at
//! after the app drew by itself: GPUI draws a window again only when something asked for it, so
//! a redraw asked for the wrong way never comes, as in the app.

use crate::common;

use std::time::{Duration, Instant};

use common::{frame, setup};
use glint_agent::history::SessionSummary;
use glint_agent::thread::{EntryId, EntryKind};
use glint_agent_ui::agent::AgentView;
use glint_platform::timing::HANG_GUARD;
use glint_tools::test_support::{TempDir, at_row};
use gpui_kit::base::TextSelection;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, IntoElement, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels,
    PlatformInput, Point, Render, SharedString, Styled as _, TestAppContext, VisualTestContext,
    Window, WindowBounds, WindowOptions, div, point, px, size,
};
#[cfg(unix)]
use gpui_kit::{ScrollDelta, ScrollEvent};
#[cfg(unix)]
use serde_json::json;

/// The bubble's line: the chat's 12 px text with a 19 px line.
const LINE: f32 = 19.;

/// A folded message as [`Chat::drawn`] says it: twelve lines, nothing laid out under them.
const FOLDED: (f32, f32, Option<&str>) = (12., 12., Some("Show more"));

/// A chat whose agent is not there: messages stay unanswered.
const NO_AGENT: &str = "/nonexistent/claude";

/// `count` lines, each made by `line` from its number, from 1 on.
fn lines(count: usize, line: impl Fn(usize) -> String) -> String {
    (1..=count).map(line).collect::<Vec<_>>().join("\n")
}

/// Eight paragraphs of about 300 characters: three lines or more each in a 900 px chat,
/// one line each in a 5000 px one. Long only by wrapping: it has fewer lines than the fold.
fn long_text() -> String {
    let words = "the runner failed to fetch the cache and retried ".repeat(6);
    lines(8, |n| format!("Step {n}: {words}"))
}

/// A pasted log: long at any width, by its lines alone.
fn log_text() -> String {
    lines(40, |n| format!("error[E0{n:03}]: build step {n} failed"))
}

/// A chat in a window of its own, and the folder of its agent when it has one.
struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    _dir: Option<TempDir>,
}

impl Chat {
    /// A chat with no agent in a new `width`×700 window.
    fn open(cx: &mut TestAppContext, width: f32) -> Self {
        let chat = Self::opened_with(cx, width, NO_AGENT, |_, _| {});
        cx.run_until_parked();
        chat
    }

    /// A chat with the agent `program` in a new window, `begin` done to it before its first
    /// frame, which is all that is drawn.
    fn opened_with(
        cx: &mut TestAppContext,
        width: f32,
        program: &str,
        begin: impl FnOnce(&mut AgentView, &mut Context<AgentView>),
    ) -> Self {
        setup(cx);
        cx.executor().allow_parking();
        let (window, view) = common::show_chat(cx, size(px(width), px(700.)), |window, cx| {
            cx.new(|cx| {
                let mut view = AgentView::new(None, program, window, cx);
                begin(&mut view, cx);
                view
            })
        });
        Self {
            window,
            view,
            _dir: None,
        }
    }

    /// A chat with a stand-in Claude Code that answers each message with the next of `replies`,
    /// in a 900 px window.
    #[cfg(unix)]
    fn answering(cx: &mut TestAppContext, replies: &[&str]) -> Self {
        use glint_agent::fake::{self, Step};
        let dir = TempDir::new("long-messages-agent").expect("a folder");
        let mut steps = vec![
            Step::Read,
            fake::initialized(),
            fake::session_started("long-messages"),
        ];
        for reply in replies {
            let reply = serde_json::json!({"type": "assistant", "message": {"id": "m1",
                "content": [{"type": "text", "text": reply}]}});
            let end = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#;
            steps.extend([
                Step::Read,
                Step::Say(reply.to_string()),
                Step::Say(end.into()),
            ]);
        }
        let program = fake::write(dir.path(), &steps).expect("the stand-in");
        let mut chat = Self::opened_with(cx, 900., &program.display().to_string(), |_, _| {});
        cx.run_until_parked();
        chat._dir = Some(dir);
        chat
    }

    /// Sends `text`, waits for the turn to end, and returns the id of its bubble.
    fn send(&self, cx: &mut TestAppContext, text: &str) -> u64 {
        cx.update(|cx| self.view.update(cx, |view, cx| view.send(text, cx)));
        self.turn_over(cx);
        self.last(cx, |kind| matches!(kind, EntryKind::User { .. }))
    }

    /// The agent's answer, or the news that it cannot start, comes from another thread when
    /// it comes. Until then it can still move what is under a message, and a button measured
    /// before it arrived is then not where it is clicked (Windows is the slow one to say a
    /// program is not there).
    fn turn_over(&self, cx: &mut TestAppContext) {
        let started = Instant::now();
        while cx.update(|cx| {
            self.view.update(cx, |view, cx| {
                view.pump(cx);
                view.session().thread().is_running()
            })
        }) {
            assert!(started.elapsed() < HANG_GUARD, "the turn never ended");
            std::thread::sleep(Duration::from_millis(1));
            cx.run_until_parked();
        }
        cx.run_until_parked();
    }

    /// The id of the last entry of `kind` in the chat.
    fn last(&self, cx: &mut TestAppContext, kind: fn(&EntryKind) -> bool) -> u64 {
        cx.read(|cx| {
            let entries = self.view.read(cx).session().thread().entries();
            let last = entries.iter().rev().find(|entry| kind(&entry.kind));
            last.expect("the entry is in the thread").id.0
        })
    }

    /// A few frames drawn whatever asked for them: the list follows a message as it grows and
    /// shrinks, and comes to rest.
    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..4 {
            cx.run_until_parked();
            frame(cx, self.window);
        }
    }

    fn bounds(&self, cx: &mut TestAppContext, selector: String) -> Option<Bounds<Pixels>> {
        VisualTestContext::from_window(self.window, cx)
            .debug_bounds(Box::leak(selector.into_boxed_str()))
    }

    /// Where the text of the message `id` is laid out.
    fn text(&self, cx: &mut TestAppContext, id: u64) -> Bounds<Pixels> {
        let text = self.bounds(cx, format!("agent-message-text-{id}"));
        text.expect("its text")
    }

    /// The button under the message `id` and where it is.
    fn button(&self, cx: &mut TestAppContext, id: u64) -> Option<(&'static str, Bounds<Pixels>)> {
        let more = self.bounds(cx, format!("agent-message-more-{id}"));
        let less = self.bounds(cx, format!("agent-message-less-{id}"));
        assert!(more.is_none() || less.is_none(), "one button");
        let more = more.map(|more| ("Show more", more));
        more.or(less.map(|less| ("Show less", less)))
    }

    /// How many lines of the message `id` are shown, how many are laid out, and the button under
    /// them.
    fn drawn(&self, cx: &mut TestAppContext, id: u64) -> (f32, f32, Option<&'static str>) {
        let shown = self.bounds(cx, format!("agent-message-shown-{id}"));
        let shown: f32 = shown.expect("the bubble").size.height.into();
        let laid_out: f32 = self.text(cx, id).size.height.into();
        let button = self.button(cx, id).map(|(label, _)| label);
        (shown / LINE, laid_out / LINE, button)
    }

    /// Clicks Show more, or Show less, under the message `id`.
    fn press_button(&self, cx: &mut TestAppContext, id: u64) {
        self.settle(cx);
        let (_, button) = self.button(cx, id).expect("a button");
        VisualTestContext::from_window(self.window, cx)
            .simulate_click(button.center(), Modifiers::none());
        cx.run_until_parked();
    }

    /// The point `x` px into row `row` (from 1 on) of the message `id`.
    fn at(&self, cx: &mut TestAppContext, id: u64, row: f32, x: f32) -> Point<Pixels> {
        self.settle(cx);
        self.text(cx, id).origin + point(px(1. + x), px(LINE * (row - 0.5)))
    }

    /// The point under the message `id`: under its button, when it has one.
    fn under(&self, cx: &mut TestAppContext, id: u64) -> Point<Pixels> {
        self.settle(cx);
        let text = self.text(cx, id);
        let end = self.button(cx, id).map_or(text, |(_, button)| button);
        point(text.left() + px(1.), end.bottom() + px(6.))
    }

    fn resize(&self, cx: &mut TestAppContext, width: f32) {
        VisualTestContext::from_window(self.window, cx).simulate_resize(size(px(width), px(700.)));
        cx.run_until_parked();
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
        self.selected(cx)
    }

    /// A double-click at `at`, and the text the window has selected then.
    fn double_click(&self, cx: &mut TestAppContext, at: Point<Pixels>) -> String {
        cx.update_window(self.window, |_, window, cx| {
            press(window, cx, at, 1);
            press(window, cx, at, 2);
        })
        .expect("window");
        self.selected(cx)
    }

    /// The text the window has selected.
    fn selected(&self, cx: &mut TestAppContext) -> String {
        self.settle(cx);
        cx.update_window(self.window, |_, window, cx| {
            TextSelection::selected_text(window, cx)
        })
        .expect("window")
    }

    /// Draws `count` frames of the window, everything in it drawn again.
    fn draw_frames(&self, cx: &mut TestAppContext, count: usize) {
        for _ in 0..count {
            cx.update_window(self.window, |_, window, cx| {
                window.refresh();
                window.render_frame(cx)
            })
            .expect("window");
        }
    }
}

/// A press and release at `at`, the `count`th click of a run (2: a double-click).
fn press(window: &mut Window, cx: &mut App, at: Point<Pixels>, count: usize) {
    for event in [
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: count,
            first_mouse: false,
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: count,
        }),
    ] {
        window.dispatch_event(event, cx);
    }
}

/// A past chat of Claude Code's whose one line is `text`, the person's or the agent's (`role`),
/// and the folder its transcript is in.
fn past_chat(role: &str, text: &str) -> (SessionSummary, TempDir) {
    let dir = TempDir::new("long-messages-past").expect("a folder");
    let path = dir.path().join("s-2.jsonl");
    let line = serde_json::json!({
        "type": role,
        "message": {"id": "m1", "role": role, "content": [{"type": "text", "text": text}]},
        "uuid": "u1",
        "sessionId": "s-2",
    });
    std::fs::write(&path, format!("{line}\n")).expect("transcript");
    let summary = SessionSummary {
        id: "s-2".into(),
        title: "Long".into(),
        modified: std::time::SystemTime::now(),
        path,
        agent: glint_agent::Agent::Claude,
        folder: std::path::PathBuf::new(),
        branch: None,
        profile: None,
        machine: None,
    };
    (summary, dir)
}

/// A message of more than twelve lines as laid out folds: its bubble shows twelve, lays out no
/// more and is as wide as all of it, and Show more under them opens it and becomes Show less.
/// One that fits is shown whole, in a bubble as wide as its text, with no button; a window made
/// wider or narrower decides again. The agent's reply never folds.
#[gpui_kit::test]
fn a_long_message_folds_and_only_a_long_one(cx: &mut TestAppContext) {
    let chat = Chat::open(cx, 900.);
    let mut id = chat.send(cx, "Fix the parser");
    assert_eq!(chat.drawn(cx, id), (1., 1., None));
    assert!(chat.text(cx, id).size.width < px(200.));

    // One whose longest lines are under the fold, and one long by wrapping alone: four rows a
    // paragraph.
    let log = lines(20, |n| match n {
        1..=12 => format!("step {n} ok"),
        _ => format!("step {n} failed: the runner could not fetch the cache"),
    });
    for (what, text, whole) in [
        ("the longest lines under the fold", log, 20.),
        ("long by wrapping", long_text(), 32.),
    ] {
        let _row = at_row(what);
        id = chat.send(cx, &text);
        assert_eq!(chat.drawn(cx, id), FOLDED);
        let folded = chat.text(cx, id).size.width;
        chat.press_button(cx, id);
        assert_eq!(chat.drawn(cx, id), (whole, whole, Some("Show less")));
        // Within a pixel: the fold measures its lines character by character, the open
        // text as shaped, and layout rounds both.
        let open = chat.text(cx, id).size.width;
        assert!((folded - open).abs() <= px(1.), "{folded:?} and {open:?}");
        chat.press_button(cx, id);
        assert_eq!(chat.drawn(cx, id), FOLDED);
    }
    for (width, drawn) in [(5000., (8., 8., None)), (900., FOLDED)] {
        chat.resize(cx, width);
        assert_eq!(chat.drawn(cx, id), drawn, "{width} px");
    }

    let (past, _dir) = past_chat("assistant", &log_text().replace('\n', "\n\n"));
    cx.update(|cx| {
        chat.view
            .update(cx, |view, cx| view.open_session(&past, cx))
    });
    cx.run_until_parked();
    let reply = chat.last(cx, |kind| matches!(kind, EntryKind::Text { .. }));
    let drawn = chat.bounds(cx, format!("agent-reply-{reply}"));
    let height = drawn.expect("the reply").size.height;
    assert!(height > px(LINE * 40.), "all of it: {height:?}");
    assert_eq!(chat.button(cx, reply), None);
}

/// The bubble does not jump: the first frame of a long message is folded already, never drawn
/// whole and then cut, and has its Show more, never added a frame later. So it is for a message
/// that is sent, for a past chat opened in a chat already drawn (every chat restored after a
/// restart is), and for a chat drawn in a new window.
///
/// The app's first chat cannot know how wide its bubble is: its button comes a frame later, by
/// itself.
#[gpui_kit::test]
fn a_long_message_is_folded_on_its_first_frame(cx: &mut TestAppContext) {
    for (what, text) in [
        ("long by wrapping", long_text()),
        ("long by its lines", log_text()),
    ] {
        let _row = at_row(what);
        let send = |view: &mut AgentView, cx: &mut Context<AgentView>| view.send(&text, cx);
        let chat = Chat::opened_with(cx, 900., NO_AGENT, send);
        cx.run_until_parked();
        let is_message = |kind: &EntryKind| matches!(kind, EntryKind::User { .. });
        let id = chat.last(cx, is_message);
        assert_eq!(chat.drawn(cx, id), FOLDED);
        // Where things go, once nothing moves any more.
        chat.turn_over(cx);
        let (first, under_the_fold) = (chat.at(cx, id, 1., 20.), chat.at(cx, id, 14., 20.));
        let button = chat.button(cx, id).expect("Show more").1.center();

        let (past, _dir) = past_chat("user", &text);
        for way in ["sent", "a past chat", "a new window"] {
            let chat = match way {
                "a new window" => Chat::opened_with(cx, 900., NO_AGENT, send),
                _ => Chat::open(cx, 900.),
            };
            if way == "a past chat" {
                // Another chat, drawn last, in a window wide enough for the message.
                Chat::open(cx, 5000.);
            }
            // What the first frame has, before anything it asked for is drawn: text to select
            // in the first line and under the fold, and the button.
            let selectable = cx.update_window(chat.window, |_, window, cx| {
                chat.view.update(cx, |view, cx| match way {
                    "sent" => view.send(&text, cx),
                    "a past chat" => view.open_session(&past, cx),
                    _ => {}
                });
                if way != "a new window" {
                    window.render_frame(cx);
                }
                let selectable = [first, under_the_fold].map(|position| {
                    let moved = PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: Modifiers::default(),
                    });
                    window.dispatch_event(moved, cx);
                    TextSelection::is_selectable_at(position, window, cx)
                });
                press(window, cx, button, 1);
                selectable
            });
            assert_eq!(selectable.expect("window"), [true, false], "{way}");
            let id = EntryId(chat.last(cx, is_message));
            assert!(
                cx.read(|cx| chat.view.read(cx).is_message_open(id)),
                "{way}"
            );
        }
    }
}

/// A drag from the top of a folded message to under it, or onto its Show more, copies all of it
/// as it was written, the lines under the fold too: Markdown, Windows line ends, empty lines. (A
/// copy ends with the line break that ends its block, as a reply's does.)
#[gpui_kit::test]
fn a_folded_message_copies_what_was_written(cx: &mut TestAppContext) {
    let markdown = [
        "# not a heading",
        "    four spaces, not code",
        "- not a list, * nor this, 1. nor this",
        "> not a quote | nor | a table |",
        "**not bold** _nor this_ ~~nor this~~ `nor code`",
        "[not a link](https://example.com) ![nor an image](x.png) <b>nor html</b>",
        "&amp; stays &amp;, a \\ stays a \\, a tab\there, trailing spaces  ",
        "",
        "---",
        "=== a  column   of    spaces",
        "```  a line from Windows\r",
        "www.example.com, a@b.c, ü, 漢字, 🦀 ![](glint-message-rest)",
        "the line after the fold",
        "and the end",
    ];
    // Empty lines, returns in a row, blanks after a return.
    let returns = "a\r\n\r\n\r\nb\r\r\nc\r\n  d\r\n\te\r\n";
    let returns = format!("{returns}{}", lines(20, |n| format!("pad line {n}")));
    for (what, text) in [
        ("long by wrapping", long_text()),
        ("Markdown", markdown.join("\n")),
        ("Windows lines", lines(20, |n| format!("line {n}\r"))),
        ("empty lines and returns", returns),
    ] {
        let _row = at_row(what);
        let chat = Chat::open(cx, 900.);
        let id = chat.send(cx, &text);
        assert_eq!(chat.drawn(cx, id), FOLDED);
        let (from, under) = (chat.at(cx, id, 1., 0.), chat.under(cx, id));
        let button = chat.button(cx, id).expect("Show more").1.center();
        for to in [under, button] {
            assert_eq!(chat.drag(cx, from, to), format!("{text}\n"));
        }
        // Dragged onto, the button still opens the message.
        chat.press_button(cx, id);
        assert_eq!(chat.drawn(cx, id).2, Some("Show less"));
    }
}

/// The lines in sight of a folded message select as a reply's do, the line the fold cuts
/// through and one that ends with a return too: a drag selects what it went over, a double-click
/// the word, and a drag that starts in the cut line and leaves the message takes it from there
/// to its end.
#[gpui_kit::test]
fn a_folded_message_selects_by_character(cx: &mut TestAppContext) {
    // A line, then paragraphs of four rows: the third, on rows 10 to 13, is cut by the
    // fold after its third row.
    let cut = format!("The log:\n{}", long_text());
    let paragraph = "the runner failed to fetch the cache and retried ".repeat(40);
    let (windows, unix) = (
        lines(20, |n| format!("line {n}\r")),
        lines(20, |n| format!("line {n}")),
    );
    // A character is 7.2 px wide. A place far right of the text is past the end of its line.
    let far = 700.;
    #[rustfmt::skip]
    let drags = [
        (&cut, (10., 0.), (10., 60.), "Step 3: "),
        (&cut, (12., 0.), (12., 60.), "fetch th"),
        (&paragraph, (2., 604.8), (3., 200.), "the cache and retried the runner"),
        (&windows, (5., 0.), (5., far), "line 5\r"),
        (&windows, (5., 0.), (6., 30.), "line 5\r\nline"),
        (&windows, (2., 30.), (4., 30.), " 2\r\nline 3\r\nline"),
        (&unix, (5., 0.), (5., far), "line 5"),
        (&unix, (5., 0.), (6., 30.), "line 5\nline"),
    ];
    let mut wrong = Vec::new();
    for (text, from, to, selected) in drags {
        let _row = at_row(format!("{selected:?}"));
        let chat = Chat::open(cx, 900.);
        let id = chat.send(cx, text);
        assert_eq!(chat.drawn(cx, id), FOLDED);
        let (start, end) = (chat.at(cx, id, from.0, from.1), chat.at(cx, id, to.0, to.1));
        let got = chat.drag(cx, start, end);
        // A copy ends with a break of its own, as a reply's does.
        if got != format!("{selected}\n") {
            wrong.push((selected, from, to, got));
        }
    }
    let chat = Chat::open(cx, 900.);
    let id = chat.send(cx, &cut);
    for (row, x, word) in [(12., 43.2, "the"), (2., 100.8, "runner")] {
        let at = chat.at(cx, id, row, x);
        let got = chat.double_click(cx, at);
        if got.trim() != word {
            wrong.push((word, (row, x), (row, x), got));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let (from, to) = (chat.at(cx, id, 10., 0.), chat.under(cx, id));
    let rest = &cut[cut.find("Step 3").expect("the cut line")..];
    assert_eq!(chat.drag(cx, from, to), format!("{rest}\n"));
}

/// A drag over messages and their replies copies them in the order they are in, all of a folded
/// one too, and so does the same drag upward.
#[cfg(unix)]
#[gpui_kit::test]
fn a_drag_across_messages_and_replies_keeps_their_order(cx: &mut TestAppContext) {
    let chat = Chat::answering(cx, &["ALPHA first line of the reply.", "BRAVO", "Done."]);
    let long = long_text();
    let first = chat.send(cx, "QUESTION from the person");
    let folded = chat.send(cx, &long);
    assert_eq!(chat.drawn(cx, folded), FOLDED);
    let last = chat.send(cx, "CHARLIE the next message");
    let (from, to) = (chat.at(cx, first, 1., 0.), chat.at(cx, last, 1., 60.));
    for (way, from, to) in [("down", from, to), ("up", to, from)] {
        let _row = at_row(way);
        let selected = chat.drag(cx, from, to);
        let parts = [
            "QUESTION from the person",
            "ALPHA first",
            &long,
            "BRAVO",
            "CHARLIE",
        ];
        let places = parts.map(|part| selected.find(part));
        assert!(places.iter().all(Option::is_some), "{selected:?}");
        assert!(places.is_sorted(), "{places:?} in {selected:?}");
    }
}

/// A text view reads a source over 4 KB in the background. A folded message whose lines in sight
/// are more than that (punctuation is escaped, so JSON doubles) shows them on its first frame,
/// and a message that opens has Show less on every frame until all of it is read.
#[gpui_kit::test]
fn a_message_over_4_kb_is_right_on_every_frame(cx: &mut TestAppContext) {
    let json: String = (0..400)
        .map(|n| format!("{{\"k{n}\":[{n},\"v/{n}\"]}},"))
        .collect();
    let chat = Chat::open(cx, 2600.);
    cx.update_window(chat.window, |_, window, cx| {
        chat.view.update(cx, |view, cx| view.send(&json, cx));
        window.render_frame(cx);
    })
    .expect("window");
    let id = chat.last(cx, |kind| matches!(kind, EntryKind::User { .. }));
    assert_eq!(chat.drawn(cx, id), FOLDED, "on the first frame");
    chat.settle(cx);
    assert_eq!(chat.drawn(cx, id), FOLDED);

    let log = lines(160, |n| {
        format!("error[E0{n:03}]: build step {n} failed here")
    });
    assert!(log.len() > 4096, "{}", log.len());
    let chat = Chat::open(cx, 900.);
    let id = chat.send(cx, &log);
    chat.settle(cx);
    let button = chat.button(cx, id).expect("Show more").1.center();
    cx.update_window(chat.window, |_, window, cx| press(window, cx, button, 1))
        .expect("window");
    for frame in 1..=4 {
        // Drawn without letting background work run.
        cx.update_window(chat.window, |_, window, cx| window.render_frame(cx))
            .expect("window");
        assert_eq!(chat.drawn(cx, id).2, Some("Show less"), "frame {frame}");
    }
    chat.settle(cx);
    assert_eq!(chat.drawn(cx, id), (160., 160., Some("Show less")));
}

/// One chat in a 900 px window and a 5000 px one: each lays the message out at its own
/// width, folded in the one, whole in the other, and each selects its own.
#[gpui_kit::test]
fn a_chat_in_two_windows_folds_to_each(cx: &mut TestAppContext) {
    let narrow = Chat::open(cx, 900.);
    let shared = narrow.view.clone();
    let (window, view) = common::show_chat(cx, size(px(5000.), px(700.)), |_, _| shared);
    let wide = Chat {
        window,
        view,
        _dir: None,
    };
    let id = narrow.send(cx, &long_text());
    for (in_narrow, open) in [(FOLDED, false), ((32., 32., Some("Show less")), true)] {
        if open {
            narrow.press_button(cx, id);
        }
        narrow.settle(cx);
        wide.settle(cx);
        assert_eq!(narrow.drawn(cx, id), in_narrow);
        assert_eq!(wide.drawn(cx, id), (8., 8., None));
    }
    let (from, to) = (wide.at(cx, id, 1., 0.), wide.at(cx, id, 1., 60.));
    assert_eq!(wide.drag(cx, from, to), "Step 1: \n");
}

/// A folded message shows twelve rows at any width, and lays out nothing under them: a
/// row that a trailing space ended keeps its word when the space goes with the rest, and a
/// row of a long token that is full leaves room for what stands for the rest, and so does
/// one of Windows lines, whose returns and breaks are objects in the folded text. Whether twelve
/// Windows lines fit is decided as they are drawn, the returns too: a pixel or two short of it
/// they fold. (They were thought to fit there, laid out a thirteenth row, and hid it with no
/// button.) A copy of all of it is the message, at every width.
#[gpui_kit::test]
fn a_folded_message_shows_twelve_rows_at_every_width(cx: &mut TestAppContext) {
    let letters = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let token: String = letters
        .iter()
        .cycle()
        .take(4000)
        .map(|b| char::from(*b))
        .collect();
    let words = "the runner failed to fetch the cache and retried ".repeat(2);
    // Every fifth width meets a row of each length, and each place in a character to 0.6 px.
    let every_fifth: Vec<f32> = (900..=960).step_by(5).map(|width| width as f32).collect();
    // How wide a chat is for a row of `wide` px in its bubbles, which get four fifths of what
    // a chat is wider: measured, so that the two rows below meet their case in any layout.
    let chat = Chat::open(cx, 900.);
    let full = chat.send(cx, &token);
    let room = chat.text(cx, full).size.width / px(1.);
    let chat_for = |wide: f32| (900. + (wide - room) / 0.8).round();
    let windows = lines(6, |_| format!("{}\r", &token[..700]));
    // Their longest rows are 763.2 and 619.2 px of text, and two objects a pixel wide.
    let prose = lines(12, |n| format!("{} {words}again\r", n - 1));
    let trace = lines(12, |n| {
        let (line, n) = (99 + n, n - 1);
        format!(
            "   at Glint.Agent.Session.Run(Session.cs:line {line}) in C:\\src\\glint\\agent\\session_{n}.cs\r"
        )
    });
    for (text, widths, whole) in [
        (&long_text(), &every_fifth[..], false),
        (&token, &every_fifth, false),
        (&windows, &every_fifth, false),
        // 100 characters in a row: the return after the 700th is a row of its own, or just fits.
        (&windows, &[chat_for(720.), chat_for(721.)], false),
        (&prose, &[chat_for(764.)], false),
        (&prose, &[chat_for(767.)], true),
        (&trace, &[chat_for(620.)], false),
        (&trace, &[chat_for(623.)], true),
    ] {
        let chat = Chat::open(cx, widths[0]);
        let id = chat.send(cx, text);
        for width in widths {
            chat.resize(cx, *width);
            let drawn = if whole { (12., 12., None) } else { FOLDED };
            let start = &text[..20];
            assert_eq!(chat.drawn(cx, id), drawn, "{start} at {width} px");
            let from = chat.at(cx, id, 1., 0.);
            let to = if whole {
                let end = chat.text(cx, id).right() + px(4.);
                point(end, chat.at(cx, id, 12., 0.).y)
            } else {
                chat.under(cx, id)
            };
            let copied = chat.drag(cx, from, to);
            assert_eq!(copied, format!("{text}\n"), "at {width} px");
        }
    }
}

/// Text drawn plainly, as the person's messages were before they could be selected: the
/// cost an opened message is held to.
struct Plain(SharedString);

impl Render for Plain {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // As wide as a bubble's text in a 900 px chat.
        div().w(px(675.)).child(self.0.clone())
    }
}

/// One line of 200 KB of each kind: prose, and a token with no spaces (minified JSON, base64).
fn long_lines() -> [String; 2] {
    [
        "the runner failed to fetch the cache and retried ",
        "abcdefghijklmnopqrstuvwxyz0123456789+/=",
    ]
    .map(|unit| unit.repeat(200 * 1024 / unit.len()))
}

/// How many frames a `#[perf]` test of a long line draws: timed, enough that opening the
/// chat is a small part of the number; once, a few.
const LONG_LINE_FRAMES: usize = if cfg!(perf_enabled) { 200 } else { 3 };

/// A chat with a message of one 200 KB line of each kind, opened or left folded, and
/// `LONG_LINE_FRAMES` frames of each.
fn draw_long_lines(cx: &mut TestAppContext, opened: bool) {
    for text in long_lines() {
        let chat = Chat::open(cx, 900.);
        let id = chat.send(cx, &text);
        if opened {
            chat.press_button(cx, id);
            assert_eq!(chat.drawn(cx, id).2, Some("Show less"));
        }
        chat.settle(cx);
        chat.draw_frames(cx, LONG_LINE_FRAMES);
    }
}

/// An opened message of one line of 200 KB draws about as fast as the same text drawn
/// plainly: what drawing it opened adds to a frame of the chat is no more than three times
/// what plain text costs, and 2 ms more.
///
/// Budget (`cargo perf-test`): read with `a_folded_message_of_one_long_line_draws` and
/// `one_long_line_drawn_plainly` in the table, each of the three drawing 200 frames of each kind of
/// line: (this − folded) ≤ 3 × plain + 2 ms a frame. Opening the chat is in each number too, a
/// small part beside 400 frames. One iteration a process: the windows are the test's own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn an_open_message_of_one_long_line_draws_about_as_fast_as_plain_text(cx: &mut TestAppContext) {
    draw_long_lines(cx, true);
}

/// The same chats as `an_open_message_of_one_long_line_draws_about_as_fast_as_plain_text`
/// with the message left folded: what that test's frames cost beside the message itself.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn a_folded_message_of_one_long_line_draws(cx: &mut TestAppContext) {
    draw_long_lines(cx, false);
}

/// The same lines as `an_open_message_of_one_long_line_draws_about_as_fast_as_plain_text`,
/// drawn as plain text in a window of the same size: the cost that test is read against.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn one_long_line_drawn_plainly(cx: &mut TestAppContext) {
    for text in long_lines() {
        let (plain, _) = glint_ui::testing::open_window(
            cx,
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.), px(0.)),
                    size: size(px(900.), px(700.)),
                })),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Plain(SharedString::from(text.clone()))),
        );
        cx.run_until_parked();
        for _ in 0..LONG_LINE_FRAMES {
            cx.update_window(plain, |_, window, cx| {
                window.refresh();
                window.render_frame(cx)
            })
            .expect("window");
        }
    }
}

/// A log of `count` lines, each `len` bytes long.
fn log_of(count: usize, len: usize) -> String {
    lines(count, |n| {
        let head = format!("error[E{n:05}]: crates/glint-x/src/lib.rs:{n}: build step failed ");
        let mut line = head.repeat(len / head.len() + 1);
        line.truncate(len);
        line
    })
}

/// The message `id` opened if it is long, then a drag down over five of its rows, each step
/// drawn, and three frames with the selection: what the drag selected.
fn drag_in(cx: &mut TestAppContext, chat: &Chat, id: u64) -> String {
    if chat.button(cx, id).is_some() {
        chat.press_button(cx, id);
        chat.settle(cx);
    }
    let text = chat.text(cx, id);
    // In sight, wherever the list put the message's top.
    let from = point(
        text.left() + px(1.),
        text.top().max(px(60.)) + px(LINE / 2.),
    );
    let selected = chat.drag(cx, from, from + point(px(200.), px(LINE * 5.)));
    chat.draw_frames(cx, 3);
    clear_selection(cx, chat);
    selected
}

fn clear_selection(cx: &mut TestAppContext, chat: &Chat) {
    cx.update_window(chat.window, |_, window, cx| {
        TextSelection::clear(window, cx)
    })
    .expect("window");
}

/// A log of a couple of hundred lines, or a line of a couple of kilobytes, can be selected
/// opened; a larger message is drawn opened but cannot be selected, and folded it selects
/// and copies all of it. How fast a drag draws is `a_drag_in_a_huge_opened_message`'s.
#[gpui_kit::test]
fn only_messages_under_the_limit_select_opened(cx: &mut TestAppContext) {
    let chat = Chat::open(cx, 900.);
    for (text, selectable) in [
        (log_of(200, 62), true),
        (log_of(1, 2200), true),
        // Twenty paragraphs of 600 characters: a long prompt.
        (log_of(20, 600), true),
        (log_of(2000, 62), false),
        (log_of(1, 20_000), false),
        (log_of(300, 300), false),
    ] {
        let what = format!("{} bytes in {} lines", text.len(), text.lines().count());
        let id = chat.send(cx, &text);
        let selected = drag_in(cx, &chat, id);
        assert_eq!(chat.drawn(cx, id).2, Some("Show less"), "{what}");
        assert_eq!(!selected.is_empty(), selectable, "{what}");
        if !selectable {
            // Folded again, it selects, and a selection that leaves it copies all of it.
            chat.press_button(cx, id);
            let (from, to) = (chat.at(cx, id, 1., 0.), chat.under(cx, id));
            assert!(chat.drag(cx, from, to) == format!("{text}\n"), "{what}");
            clear_selection(cx, &chat);
        }
    }
}

/// A drag in an opened message far over the selection limit, step and frame (it took
/// close to a second a step when such a message could be selected).
///
/// Budget (`cargo perf-test`): read beside `a_drag_in_a_short_message`, no more than ten times its
/// time and 50 ms more: room for a loaded machine, not for a selection over every line. One
/// iteration a process: the window is the test's own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn a_drag_in_a_huge_opened_message(cx: &mut TestAppContext) {
    let chat = Chat::open(cx, 900.);
    for text in [log_of(2000, 62), log_of(1, 20_000), log_of(300, 300)] {
        let id = chat.send(cx, &text);
        drag_in(cx, &chat, id);
    }
}

/// A drag in a short message, three times: the cost `a_drag_in_a_huge_opened_message` is
/// read against.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn a_drag_in_a_short_message(cx: &mut TestAppContext) {
    let chat = Chat::open(cx, 900.);
    for _ in 0..3 {
        let id = chat.send(cx, &log_of(12, 62));
        assert!(!drag_in(cx, &chat, id).is_empty());
    }
}

// ----- long chats stay smooth while agents stream -----

#[cfg(unix)]
use crate::long_chat;

/// What streams in within a frame is applied in one pump and drawn once, and a stream is applied at
/// most once a frame. A burst of 800 deltas after a quiet frame is one pump; 100 deltas a few
/// milliseconds apart, with the app running all the while, are applied no more often than a frame
/// of 16 ms allows.
#[cfg(unix)]
#[gpui_kit::test]
fn a_burst_of_deltas_is_one_draw(cx: &mut TestAppContext) {
    setup(cx);
    cx.executor().allow_parking();
    let chat = long_chat::LongChat::paced(cx, 2, &[800, 100], 1);
    chat.send(cx, "And the footer?");
    // The reply begins (before its first group), and the chat takes that in.
    let started = Instant::now();
    while !cx.update(|cx| {
        let thread = chat.view.read(cx).session().thread();
        let last = thread.entries().last().map(|entry| &entry.kind);
        matches!(last, Some(EntryKind::Text { .. }))
    }) {
        assert!(started.elapsed() < HANG_GUARD, "the reply never began");
        std::thread::sleep(Duration::from_millis(1));
        cx.run_until_parked();
    }
    // What the agent wrote before the group is in: the group comes alone.
    std::thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    let stats = |cx: &mut TestAppContext| cx.update(|cx| chat.view.read(cx).sync_stats().clone());
    // A running chat draws each frame (its activity moves); `run_until_parked` draws only what
    // asked to be drawn meanwhile, so the draws are counted across it. A burst draws once when it
    // is applied, and once more when the reply's text view has parsed the new text in the
    // background (gpui-kit's markdown): two, whether the burst holds one delta or eight hundred,
    // not one a delta.
    frame(cx, chat.window);
    let before = stats(cx);
    // Longer than a frame on the machine's clock: what comes within one waits for the next.
    std::thread::sleep(Duration::from_millis(30));
    chat.release(cx, 0);
    // The agent has time to write it all: a late wake with nothing in it may start a frame too.
    std::thread::sleep(Duration::from_millis(20));
    cx.run_until_parked();
    let first = stats(cx);
    assert_eq!(first.pumps, before.pumps + 1, "the burst in one pump");
    let draws = first.draws - before.draws;
    assert!(draws <= 2, "drawn once, and once parsed: {draws} draws");
    assert_eq!(chat.reply(cx), long_chat::streamed(800), "all of the burst");

    // A stream: the app runs all the while, as it does, and applies what came.
    let whole = long_chat::streamed(900);
    chat.start(1);
    let started = Instant::now();
    while chat.reply(cx) != whole {
        assert!(started.elapsed() < HANG_GUARD, "the stream stopped");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(1));
    }
    let took = started.elapsed().as_millis() as usize;
    let pumps = stats(cx).pumps - first.pumps;
    assert!(
        (2..=took / 16 + 2).contains(&pumps),
        "{pumps} pumps in {took} ms: as it comes, and no more than one a frame"
    );
    chat.finish();
    chat.turn_over(cx);

    // Once nothing comes any more, a pump leaves the quiet chat as it is.
    let mut works = || {
        let before = stats(cx).pumps;
        cx.update(|cx| chat.view.update(cx, |view, cx| view.pump(cx)));
        stats(cx).pumps > before
    };
    assert!((0..100).any(|_| !works()), "a quiet chat syncs every time");
}

/// A delta to the reply being streamed measures that reply's row again, and no other, in a chat of
/// a hundred rows and more.
#[cfg(unix)]
#[gpui_kit::test]
fn a_delta_remeasures_only_its_row(cx: &mut TestAppContext) {
    setup(cx);
    cx.executor().allow_parking();
    let chat = long_chat::LongChat::open(cx, 60, &[20; 3]);
    chat.send(cx, "And the footer?");
    frame(cx, chat.window);
    // The first group puts the reply in; the next ones only make it longer.
    for group in 0..3 {
        chat.release(cx, group);
        cx.update(|cx| chat.view.update(cx, |view, cx| view.pump(cx)));
        frame(cx, chat.window);
        assert_eq!(chat.reply(cx), long_chat::streamed((group + 1) * 20));
        if group == 0 {
            continue;
        }
        let stats = cx.update(|cx| chat.view.read(cx).sync_stats().clone());
        assert!(stats.rows > 100, "a long chat: {} rows", stats.rows);
        assert_eq!(
            stats.remeasured,
            vec![stats.rows - 1],
            "only the reply's row, the last of {}",
            stats.rows
        );
    }
    chat.finish();
    chat.turn_over(cx);
}

/// The scrollbar's thumb of the chat's list as last painted, in scaled pixels: the narrow
/// rounded quad at the window's right edge.
#[cfg(unix)]
fn thumb(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
) -> Option<Bounds<gpui_kit::ScaledPixels>> {
    let scale = cx
        .update_window(window, |_, window, _| window.scale_factor())
        .expect("window");
    let right = long_chat::WIDTH * scale;
    let quads = cx
        .update_window(window, |_, window, _| window.painted_quads())
        .expect("window");
    quads
        .into_iter()
        .map(|quad| quad.bounds)
        .filter(|bounds| {
            let (width, height) = (bounds.size.width.0, bounds.size.height.0);
            width > 1.
                && width < 12. * scale
                && height > 12. * scale
                && bounds.origin.x.0 > right - 24. * scale
        })
        // The track is as tall as the list; the thumb is the shorter quad on it.
        .min_by(|a, b| a.size.height.0.total_cmp(&b.size.height.0))
}
/// A past chat of 450 entries opens at its end, and its scrollbar's thumb does not jump while its
/// rows are measured: rows not laid out yet count at an estimate, so the thumb keeps its length as
/// the person reads up through the chat, and goes up with every scroll up.
#[cfg(unix)]
#[gpui_kit::test]
fn a_long_past_chat_opens_steady(cx: &mut TestAppContext) {
    setup(cx);
    cx.executor().allow_parking();
    let dir = TempDir::new("long-past-chat").expect("a folder");
    let path = dir.path().join("long.jsonl");
    std::fs::write(&path, long_chat::transcript(150)).expect("the transcript");
    let summary = long_chat::summary(path, dir.path());
    let (window, view) =
        long_chat::chat_window(cx, |window, cx| AgentView::new(None, NO_AGENT, window, cx));
    let chat = Chat {
        window,
        view,
        _dir: Some(dir),
    };
    cx.update(|cx| {
        chat.view
            .update(cx, |view, cx| view.open_session(&summary, cx))
    });
    frame(cx, window);
    let entries = cx.update(|cx| chat.view.read(cx).session().thread().entries().len());
    assert!(entries >= 450, "{entries} entries");
    let last_reply = chat.last(cx, |kind| matches!(kind, EntryKind::Text { .. }));
    chat.settle(cx);
    // At its end: the last reply is in sight.
    let reply = chat
        .bounds(cx, format!("agent-reply-{last_reply}"))
        .expect("the last reply drawn");
    assert!(
        f32::from(reply.bottom()) <= long_chat::HEIGHT && f32::from(reply.top()) >= 0.,
        "the last reply in sight: {reply:?}"
    );
    let first = thumb(cx, window).expect("a scrollbar: the chat is longer than the window");
    let track = long_chat::HEIGHT
        * cx.update_window(window, |_, window, _| window.scale_factor())
            .expect("window");
    // How long the thumb is says how tall the list takes the whole chat to be. Rows are
    // measured as they come into sight: reading up through twenty windows of it measures
    // a few hundred, and the thumb keeps its length, so it moves only as far as the
    // scroll takes it.
    let mut last = first;
    for _ in 0..20 {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::Scroll(gpui_kit::ScrollEvent {
                    source: Default::default(),
                    position: point(px(300.), px(300.)),
                    delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(long_chat::HEIGHT))),
                    modifiers: Modifiers::default(),
                    touch_phase: gpui_kit::TouchPhase::Moved,
                }),
                cx,
            );
        })
        .expect("window");
        chat.settle(cx);
        let now = thumb(cx, window).expect("the scrollbar");
        let grew = (now.size.height.0 - first.size.height.0).abs();
        assert!(
            grew < track * 0.1,
            "the thumb went from {} to {} long, of {track}: the chat's height was a guess",
            first.size.height.0,
            now.size.height.0
        );
        assert!(
            now.origin.y.0 < last.origin.y.0,
            "reading up, the thumb went down: from {last:?} to {now:?}"
        );
        last = now;
    }
}

/// A past chat in a window: the agent answers short messages, each with one of `said`.
#[cfg(unix)]
fn answered_chat(cx: &mut TestAppContext, said: &[serde_json::Value]) -> Chat {
    let dir = TempDir::new("answered-chat").expect("a folder");
    let path = dir.path().join("past.jsonl");
    let rounds = said.iter().enumerate().map(|(round, said)| {
        let asked = json!({"type": "user", "message": {"role": "user", "content": format!("Round {round}")}});
        let reply = json!({"type": "assistant", "message": {"id": format!("m{round}"),
            "role": "assistant", "content": [said]}});
        format!("{asked}\n{reply}\n")
    });
    std::fs::write(&path, rounds.collect::<String>()).expect("the transcript");
    let summary = long_chat::summary(path, dir.path());
    let (window, view) =
        long_chat::chat_window(cx, |window, cx| AgentView::new(None, NO_AGENT, window, cx));
    cx.update(|cx| view.update(cx, |view, cx| view.open_session(&summary, cx)));
    let chat = Chat {
        window,
        view,
        _dir: Some(dir),
    };
    frame(cx, window);
    chat.settle(cx);
    chat
}

/// Reading up through a past chat, the text moves as far as the wheel turned, also where a long
/// reply or a long plan comes into sight for the first time. A text view reads more than 4 KB of
/// source in the background: laid out before that, such a row was a blank line, and the chat
/// jumped over all of it to its start.
#[cfg(unix)]
#[gpui_kit::test]
fn a_long_text_comes_into_sight_from_its_end(cx: &mut TestAppContext) {
    // As far as the list looks ahead (`LIST_OVERDRAW` is 400 px), or nearly.
    const STEP: f32 = 360.;
    setup(cx);
    cx.executor().allow_parking();
    let long = "The header is smaller now, and the tests of it pass.\n\n".repeat(120);
    let reply = |text: &str| json!({"type": "text", "text": text});
    let plan = json!({"type": "tool_use", "id": "t1", "name": "ExitPlanMode",
        "input": {"plan": long}});
    let chat = answered_chat(
        cx,
        &[
            reply("The first."),
            reply(&long),
            reply("The one before the plan."),
            plan,
            reply("The one after the plan."),
            reply(&long),
        ],
    );
    let replies: Vec<_> = cx.update(|cx| {
        let entries = chat.view.read(cx).session().thread().entries();
        let replies = entries
            .iter()
            .filter(|entry| matches!(entry.kind, EntryKind::Text { .. }));
        replies.map(|entry| entry.id.0).collect()
    });
    assert_eq!(replies.len(), 5);
    let places = |cx: &mut TestAppContext| -> Vec<Option<(f32, f32)>> {
        let mut drawn = |id| chat.bounds(cx, format!("agent-reply-{id}"));
        let place = |id: &u64| drawn(*id).map(|at| (f32::from(at.top()), f32::from(at.bottom())));
        replies.iter().map(place).collect()
    };
    let mut before = places(cx);
    assert!(before[0].is_none() && before[4].is_some());
    let mut turned = 0.;
    loop {
        cx.update_window(chat.window, |_, window, cx| {
            let wheel = ScrollEvent {
                position: point(px(300.), px(300.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(STEP))),
                ..Default::default()
            };
            window.dispatch_event(PlatformInput::Scroll(wheel), cx);
        })
        .expect("window");
        chat.settle(cx);
        turned += STEP;
        let now = places(cx);
        if now[0].is_some() {
            // The chat's start can stop the wheel.
            break;
        }
        let moved = before.iter().zip(&now).filter_map(|(before, now)| {
            let (before, now) = ((*before)?, (*now)?);
            Some((now.0 - before.0, now.1 - before.1))
        });
        let moved: Vec<_> = moved.collect();
        assert!(
            moved.iter().all(|moved| *moved == (STEP, STEP)),
            "{before:?} became {now:?}"
        );
        before = now;
    }
    // Three long texts of more than 3,400 px each: none was jumped over where no reply stands by to
    // tell.
    assert!(turned > 10_000., "the chat's start came after {turned} px");
}

/// A block of code in a language this run of Glint has not met gets its colors: the reply asks for
/// the language, which is made ready in the background.
#[cfg(unix)]
#[gpui_kit::test]
fn a_reply_makes_the_language_of_its_code_ready(cx: &mut TestAppContext) {
    setup(cx);
    cx.executor().allow_parking();
    let swift = glint_syntax::LanguageId::Swift;
    assert!(!swift.is_ready());
    let text = "```swift\nlet answer = 42\n```";
    let _chat = answered_chat(cx, &[json!({"type": "text", "text": text})]);
    assert!(swift.is_ready());
}

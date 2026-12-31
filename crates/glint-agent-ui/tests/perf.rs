//! Rough timings of the chat's expensive paths (run with `--nocapture` to print them): searching
//! what many chats said, streaming into a long chat and replaying one. `cargo test` checks what
//! they do; `cargo perf-test -p glint-agent-ui` times the `#[perf]` ones against the budgets in
//! their doc comments.

extern crate gpui_kit as gpui;

use crate::common;

use std::time::{Duration, Instant};

use common::*;
use glint_tools::test_support::TempDir;
use gpui_kit::TestAppContext;

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Searching what 1,000 chats of about 50 KB each said. Nine chats in ten do not say the query, so
/// their whole text is looked through.
///
/// Budget (`cargo perf-test`): under 500 ms.
#[glint_perf_macros::perf]
fn searching_a_thousand_chats() {
    use std::sync::Arc;

    use glint_agent::Agent;
    use glint_agent::history::SessionSummary;
    use glint_agent::search::{self, Indexed, Part, Query, Record};

    thread_local! {
        /// The chats, made once a process: an iteration times the search.
        static CHATS: Vec<Arc<Indexed>> = thousand_chats();
    }

    fn thousand_chats() -> Vec<Arc<Indexed>> {
        (0..1000)
            .map(|n| {
                let mut parts = Vec::new();
                let mut size = 0;
                for turn in 0.. {
                    if size >= 50_000 {
                        break;
                    }
                    let text = format!(
                        "Turn {turn} of chat {n}: the lexer hands its tokens on, and the tree is \
                     built from them as they come. Nothing in this line is what the search \
                     looks for, so all of it is read."
                    );
                    size += text.len();
                    parts.push(match turn % 2 {
                        0 => Part::person(text),
                        _ => Part::agent(text),
                    });
                }
                if n % 10 == 0 {
                    parts.push(Part::agent("Done: the Parser reads the new name."));
                }
                let summary = SessionSummary {
                    id: format!("chat-{n}"),
                    title: format!("Chat {n}"),
                    modified: std::time::SystemTime::now(),
                    path: format!("chat-{n}.jsonl").into(),
                    agent: Agent::Claude,
                    folder: "project".into(),
                    branch: None,
                    profile: None,
                    machine: None,
                };
                Arc::new(Indexed::of(Record::of(&summary, None, parts)))
            })
            .collect()
    }

    let query = Query::new("parser reads").expect("a query");
    let hits = CHATS.with(|chats| search::search(chats, &query));
    assert_eq!(hits.len(), 100);
}

#[cfg(unix)]
use crate::long_chat;

/// What streaming costs in a chat of `rounds` rounds: the time spent applying and drawing
/// `groups` groups of `PER_GROUP` deltas, each group applied in one pump and one frame, as
/// the chat does once a frame. Returns the time per delta, in milliseconds, and the rows
/// the chat has.
#[cfg(unix)]
fn streaming_cost(cx: &mut TestAppContext, rounds: usize, groups: usize) -> (f64, usize) {
    const PER_GROUP: usize = 20;
    let chat = long_chat::LongChat::open(cx, rounds, &vec![PER_GROUP; groups]);
    chat.send(cx, "And the footer?");
    frame(cx, chat.window);
    let mut spent = Duration::ZERO;
    for group in 0..groups {
        chat.release(cx, group);
        let started = Instant::now();
        cx.update(|cx| chat.view.update(cx, |view, cx| view.pump(cx)));
        frame(cx, chat.window);
        spent += started.elapsed();
        // What the text views parse in the background is gpui-kit's markdown, the same in a
        // short chat and a long one: it is left out of the time.
        cx.run_until_parked();
    }
    assert_eq!(chat.reply(cx), long_chat::streamed(groups * PER_GROUP));
    chat.finish();
    chat.turn_over(cx);
    let rows = cx.update(|cx| chat.view.read(cx).sync_stats().rows);
    (ms(spent) / (groups * PER_GROUP) as f64, rows)
}

/// Budget (`cargo perf-test`): the work of a streamed delta does not grow with the chat. 800 deltas
/// cost the same, within 20%, in a chat of about ten entries and in one of 450. As a test it only
/// checks that a few of them arrive whole.
#[cfg(unix)]
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn streaming_cost_does_not_grow_with_the_chat(cx: &mut TestAppContext) {
    setup(cx);
    cx.executor().allow_parking();
    let (rounds, groups) = if cfg!(perf_enabled) {
        (150, 40)
    } else {
        (4, 2)
    };
    let (short, short_rows) = streaming_cost(cx, 2, groups);
    let (long, long_rows) = streaming_cost(cx, rounds, groups);
    eprintln!(
        "streaming: {short:.3} ms a delta in {short_rows} rows, {long:.3} ms in {long_rows} rows"
    );
    if cfg!(perf_enabled) {
        assert!(
            long_rows > 10 * short_rows,
            "{long_rows} rows against {short_rows}"
        );
        assert!(
            long <= short * 1.2,
            "a delta costs {long:.3} ms in a long chat, {short:.3} ms in a short one"
        );
    }
}

/// Budget (`cargo perf-test`): a long past chat opens, and reads up through twenty windows of it,
/// in under 2 s. It replays the Claude Code transcript named by `GLINT_TRANSCRIPT` (one of the
/// owner's long chats), or else a written one of 450 entries.
#[cfg(unix)]
#[glint_perf_macros::perf(iterations = 1)]
#[gpui_kit::test]
fn a_long_transcript_replays(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    setup(cx);
    cx.executor().allow_parking();
    let dir = TempDir::new("perf-transcript").expect("a folder");
    let path = match std::env::var_os("GLINT_TRANSCRIPT") {
        Some(path) => std::path::PathBuf::from(path),
        None => {
            let path = dir.path().join("long.jsonl");
            std::fs::write(&path, long_chat::transcript(150)).expect("the transcript");
            path
        }
    };
    let summary = long_chat::summary(path, dir.path());
    let started = Instant::now();
    let (window, view) = long_chat::chat_window(cx, |window, cx| {
        glint_agent_ui::agent::AgentView::new(None, "/nonexistent/claude", window, cx)
    });
    cx.update(|cx| view.update(cx, |view, cx| view.open_session(&summary, cx)));
    settle(cx, window);
    let opened = started.elapsed();
    let entries = cx.update(|cx| view.read(cx).session().thread().entries().len());
    let reading = Instant::now();
    for _ in 0..20 {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::Scroll(gpui_kit::ScrollEvent {
                    source: Default::default(),
                    position: gpui_kit::point(gpui_kit::px(300.), gpui_kit::px(300.)),
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                        gpui_kit::px(0.),
                        gpui_kit::px(long_chat::HEIGHT),
                    )),
                    modifiers: gpui_kit::Modifiers::default(),
                    touch_phase: gpui_kit::TouchPhase::Moved,
                }),
                cx,
            );
        })
        .expect("window");
        settle(cx, window);
    }
    eprintln!(
        "transcript: {entries} entries open in {:.0} ms, twenty windows read up in {:.0} ms",
        ms(opened),
        ms(reading.elapsed())
    );
    assert!(entries > 0, "the transcript was read");
}

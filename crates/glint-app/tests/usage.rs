//! How much is left of the plan's limits, and how full a chat's context is: the meter and the ring
//! by the message field, the popover, the card of a limit with Retry at the reset, the offer to
//! compact, every account's item in the status bar, and `off`.
//!
//! The agent is a stand-in Claude Code (`glint_agent::fake`) that says the lines the real one
//! says: `rate_limit_event`, an assistant message's `usage`, a result's `modelUsage`. Glint's own
//! questions to the services stay unasked in the app's tests; they are only counted.
#![cfg(unix)]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_agent::fake::{self, Step, codex as server};
use glint_agent::usage::{LimitStatus, LocalTime, Source, Tone, Window, WindowKind};
use glint_agent::{Agent, EntryId, EntryKind};
use glint_agent_ui::agent::{AgentView, usage};
use glint_app::workspace::Workspace;
use glint_tabs::items::tools::AgentItem;
use glint_tools::agents;
use gpui_kit::{
    App, AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext, px,
    size,
};
use serde_json::json;

use crate::common::{self, Project, click, frame, keys, options, run, settings, until};

const HOUR: Duration = Duration::from_secs(60 * 60);

/// The numbers that the chats bring, and an offer to ask the services too.
const FROM_CHATS: &str = r#"{ "glint.agent.usageLimits": "fromChats" }"#;

/// A chat, and the folder of its stand-in agent.
struct Chat {
    view: Entity<AgentView>,
    workspace: Entity<Workspace>,
    agent: Project,
    project: Project,
}

impl Chat {
    /// In a window on a project. Its Claude Code answers each message with the next lines.
    fn open<'a>(
        settings: &str,
        turns: &[Vec<String>],
        cx: &'a mut TestAppContext,
    ) -> (Self, &'a mut VisualTestContext) {
        cx.executor().allow_parking();
        let (project, agent) = (Project::rust(), Project::new(&[]));
        let (workspace, cx) = common::window(Some(project.root()), options(), cx);
        common::settings(settings, cx);
        run("workbench.action.chat.open", &workspace, cx);
        let chats = cx.update(|_, cx| workspace.read(cx).items_of::<AgentItem>(cx));
        let view = cx.update(|_, cx| chats[0].read(cx).tool().clone());
        let chat = Self {
            view,
            workspace,
            agent,
            project,
        };
        let start = [
            Step::Read,
            fake::initialized(),
            fake::session_started("usage"),
        ];
        let turns = turns.iter().flat_map(|lines| {
            std::iter::once(Step::Read).chain(lines.iter().cloned().map(Step::Say))
        });
        let program = chat.stand_in(start.into_iter().chain(turns).collect());
        cx.update(|window, cx| {
            chat.view
                .update(cx, |view, cx| view.set_program(&program, window, cx))
        });
        (chat, cx)
    }

    fn stand_in(&self, steps: Vec<Step>) -> String {
        let program = fake::write(self.agent.root(), &steps).expect("the stand-in");
        program.display().to_string()
    }

    fn look<T>(&self, cx: &mut VisualTestContext, of: impl FnOnce(&AgentView, &App) -> T) -> T {
        cx.update(|_, cx| of(self.view.read(cx), cx))
    }

    /// What of its thread `of` takes.
    fn entries<T>(
        &self,
        cx: &mut VisualTestContext,
        of: impl Fn(EntryId, &EntryKind) -> Option<T>,
    ) -> Vec<T> {
        self.look(cx, |view, _| {
            let entries = view.session().thread().entries().iter();
            entries
                .filter_map(|entry| of(entry.id, &entry.kind))
                .collect()
        })
    }

    /// The ends of its turns.
    fn ends(&self, cx: &mut VisualTestContext) -> Vec<EntryId> {
        self.entries(cx, |id, kind| {
            matches!(kind, EntryKind::TurnEnd(_)).then_some(id)
        })
    }

    fn until_ended(&self, turns: usize, cx: &mut VisualTestContext) {
        until(cx, "the turn's end", |cx| {
            cx.update(|_, cx| self.view.update(cx, |view, cx| view.pump(cx)));
            self.ends(cx).len() == turns
        });
        frame(cx);
    }

    /// Sends a message, and waits for the end of its turn.
    fn turn(&self, message: &str, cx: &mut VisualTestContext) {
        let turns = self.ends(cx).len() + 1;
        cx.update(|_, cx| self.view.update(cx, |view, cx| view.send(message, cx)));
        self.until_ended(turns, cx);
    }
}

/// When a limit resets: an hour from now, at a whole second.
fn in_an_hour() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.expect("after 1970").as_secs() + HOUR.as_secs()
}

fn at(unix: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(unix)
}

fn clock(unix: u64) -> String {
    LocalTime::of(at(unix)).clock()
}

fn limit(kind: &str, status: &str, used: Option<f64>, resets: u64) -> String {
    let mut info = json!({ "status": status, "resetsAt": resets, "rateLimitType": kind });
    if let Some(used) = used {
        info["utilization"] = json!(used);
    }
    json!({ "type": "rate_limit_event", "rate_limit_info": info }).to_string()
}

/// The end of a turn, in a model whose context is this long.
fn done(error: Option<&str>, context: Option<u64>) -> String {
    let mut result = json!({ "type": "result", "subtype": "success", "is_error": error.is_some(),
        "result": error.unwrap_or("ok"), "duration_ms": 64_000,
        // Of all its requests together: not what the context holds.
        "usage": { "input_tokens": 999_999 } });
    if let Some(context) = context {
        result["modelUsage"] = json!({ "claude-opus": { "contextWindow": context } });
    }
    result.to_string()
}

/// A reply after which the chat's context holds this many tokens.
fn reply(tokens: u64) -> String {
    json!({ "type": "assistant", "message": { "id": format!("m{tokens}"),
        "content": [{ "type": "text", "text": "I'll run the tests next." }],
        "usage": { "input_tokens": 5, "cache_read_input_tokens": tokens - 5,
            "cache_creation_input_tokens": 0 } } })
    .to_string()
}

/// How Claude Code ends a turn that a limit stops: the limit, an error in place of a reply, and
/// the result with the same words.
fn stopped(used: Option<f64>, resets: u64, context: Option<u64>) -> Vec<String> {
    let error = format!("Claude AI usage limit reached|{resets}");
    let reply = json!({ "type": "assistant", "error": "rate_limit",
        "message": { "id": "e1", "content": [{ "type": "text", "text": error }] } });
    vec![
        limit("five_hour", "rejected", used, resets),
        reply.to_string(),
        done(Some(&error), context),
    ]
}

fn bounds(selector: &'static str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    frame(cx);
    cx.debug_bounds(selector)
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    bounds(selector, cx).is_some()
}

fn click_at(selector: &'static str, cx: &mut VisualTestContext) {
    let at = bounds(selector, cx).expect(selector).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

/// The meter shows the limit that is used the most, amber from 80%, and red with the time of the
/// reset once it is used up. Every chat of the agent shows the same.
#[gpui_kit::test]
fn the_meter_shows_the_tightest_window(cx: &mut TestAppContext) {
    let resets = in_an_hour();
    let five_hours = |status, used| limit("five_hour", status, used, resets);
    let week = limit("seven_day", "allowed", Some(0.62), resets + 3 * 86_400);
    let done = || done(None, None);
    let turns = [
        vec![five_hours("allowed_warning", None), done()],
        vec![five_hours("allowed", Some(0.42)), week, done()],
        vec![five_hours("allowed", Some(0.85)), done()],
        vec![five_hours("rejected", Some(1.0)), done()],
    ];
    let (chat, cx) = Chat::open(FROM_CHATS, &turns, cx);
    let meter = |cx: &mut VisualTestContext| chat.look(cx, AgentView::usage_meter);

    // With no number the popover says so, and offers to ask the service.
    run("glint.agent.showUsage", &chat.workspace, cx);
    assert!(drawn("agent-usage-none", cx) && drawn("agent-usage-ask", cx));
    keys("escape", cx);
    chat.turn("One", cx);
    assert_eq!(meter(cx), None, "a status alone is no number");
    assert!(!drawn("agent-usage-meter", cx));

    chat.turn("Two", cx);
    let tightest = meter(cx).expect("a meter");
    let words = "Claude Code: 62% of the weekly limit used, resets at ";
    assert!(tightest.tooltip.starts_with(words), "{tightest:?}");
    assert_eq!(
        (tightest.text.as_str(), tightest.tone),
        ("62%", Tone::Normal)
    );
    assert!((tightest.share - 0.62).abs() < 1e-3, "{tightest:?}");
    assert!(drawn("agent-usage-meter", cx));
    let root = chat.project.root().to_path_buf();
    let other = cx.update(|window, cx| cx.new(|cx| AgentView::new(Some(root), "", window, cx)));
    let theirs = cx.update(|_, cx| other.read(cx).usage_meter(cx));
    assert_eq!(theirs, Some(tightest));

    let used_up = format!("resets {}", clock(resets));
    for (message, text, tone) in [("Three", "85%", Tone::Amber), ("Four", &used_up, Tone::Red)] {
        chat.turn(message, cx);
        let meter = meter(cx).expect("a meter");
        assert_eq!((meter.text.as_str(), meter.tone), (text, tone));
        assert!(drawn("agent-usage-meter", cx));
    }
}

/// The popover lists each agent's limits, Claude Code's first, in an order that their numbers do not
/// change, with when they reset and where the numbers are from.
#[gpui_kit::test]
fn the_popover_lists_every_window(cx: &mut TestAppContext) {
    let resets = in_an_hour();
    let turn = vec![
        limit("five_hour", "allowed", Some(0.30), resets),
        limit("seven_day_opus", "allowed", Some(0.55), resets),
        done(None, None),
    ];
    let (chat, cx) = Chat::open(FROM_CHATS, &[turn], cx);
    chat.turn("Hello", cx);
    record(Agent::Codex, None, WindowKind::Weekly, 0.2, resets, cx);
    record(Agent::Codex, None, WindowKind::FiveHour, 0.9, resets, cx);
    let agents = chat.look(cx, AgentView::usage_rows);
    let rows: Vec<_> = agents
        .iter()
        .map(|agent| {
            let windows = agent.windows.iter();
            let windows = windows.map(|window| (&*window.name, &*window.used, window.tone));
            (agent.agent, windows.collect::<Vec<_>>())
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                Agent::Claude,
                vec![
                    ("5-hour", "30%", Tone::Normal),
                    ("Weekly, Opus", "55%", Tone::Normal)
                ]
            ),
            (
                Agent::Codex,
                vec![
                    ("5-hour", "90%", Tone::Amber),
                    ("Weekly", "20%", Tone::Normal)
                ]
            ),
        ]
    );
    let reset = agents[0].windows[0].reset.as_deref();
    assert!(matches!(reset, Some("in 1h" | "in 59m")), "{reset:?}");
    assert_eq!(agents[0].source, "From the last turn, just now");

    run("glint.agent.showUsage", &chat.workspace, cx);
    // Every account, not only the chat's own.
    for part in [
        "agent-usage-popover",
        "agent-usage-ask",
        "agent-usage-account-claude-code-default",
        "agent-usage-account-codex-default",
    ] {
        assert!(drawn(part, cx), "{part}");
    }
    // The foot is one: Agent Profiles…, then the way to numbers between turns.
    let [codex, profiles, ask] = [
        "agent-usage-account-codex-default",
        "agent-usage-profiles",
        "agent-usage-ask",
    ]
    .map(|part| bounds(part, cx).expect(part));
    assert!(codex.bottom() < profiles.top() && profiles.bottom() < ask.top());
}

/// Where a limit stopped the turn a card says when it resets, in place of Claude Code's error. Its
/// Retry sends the message again then, unless Stop comes first.
#[gpui_kit::test]
fn a_limit_card_replaces_the_error(cx: &mut TestAppContext) {
    let resets = in_an_hour();
    let turns = [stopped(None, resets, None), vec![done(None, None)]];
    let (chat, cx) = Chat::open("{}", &turns, cx);
    chat.turn("Fix the lexer", cx);
    let end = chat.ends(cx)[0];
    let card = chat.look(cx, |view, cx| view.limit_card_at(end, cx));
    let card = card.expect("the card");
    let (at, clock) = (at(resets), clock(resets));
    assert_eq!(
        card.text,
        format!("Claude Code's 5-hour limit is used up. It resets at {clock}.")
    );
    assert_eq!(card.retry, Some(format!("Retry at {clock}")));
    let error = chat.look(cx, |view, _| {
        view.session().thread().limit_stops()[0].notice
    });
    let error = error.expect("Claude Code's error");
    assert!(chat.look(cx, |view, cx| view.limit_card_at(error, cx).is_some()));

    let retry = ("agent-limit-retry", end.0);
    let waits_for = |cx: &mut VisualTestContext| chat.look(cx, |view, _| view.retry_waiting());
    let sent = |cx: &mut VisualTestContext| {
        chat.entries(cx, |_, kind| match kind {
            EntryKind::User { text, .. } => Some(text.clone()),
            _ => None,
        })
    };
    click(retry, cx);
    assert_eq!(waits_for(cx), Some(at));
    // Stop, though no turn runs.
    cx.update(|window, cx| {
        chat.view
            .update(cx, |view, cx| view.focus_prompt(window, cx))
    });
    keys("escape", cx);
    assert_eq!(waits_for(cx), None);
    let after = HOUR + Duration::from_secs(60);
    cx.executor().advance_clock(after);
    cx.run_until_parked();
    assert_eq!(sent(cx), ["Fix the lexer"]);

    click(retry, cx);
    assert_eq!(waits_for(cx), Some(at));
    assert_eq!(sent(cx), ["Fix the lexer"]);
    cx.executor().advance_clock(after);
    chat.until_ended(2, cx);
    assert_eq!(sent(cx), ["Fix the lexer", "Fix the lexer"]);
    assert_eq!(waits_for(cx), None);
}

/// `off` shows no meter, no ring, no limits, no card and no item in the status bar, and leaves
/// Claude Code's own error.
#[gpui_kit::test]
fn off_shows_nothing(cx: &mut TestAppContext) {
    let resets = in_an_hour();
    let mut turn = vec![
        limit("seven_day", "allowed", Some(0.5), resets),
        reply(190_000),
    ];
    turn.extend(stopped(None, resets, Some(200_000)));
    let (chat, cx) = Chat::open(r#"{ "glint.agent.usageLimits": "off" }"#, &[turn], cx);
    chat.turn("Hello", cx);
    record(Agent::Claude, None, WindowKind::FiveHour, 0.4, resets, cx);
    let end = chat.ends(cx)[0];
    chat.look(cx, |view, cx| {
        assert_eq!(view.usage_meter(cx), None);
        assert_eq!(view.context_ring(cx), None);
        assert!(view.usage_rows(cx).is_empty());
        assert_eq!(view.limit_card_at(end, cx), None);
    });
    for part in [
        "agent-usage-meter",
        "agent-context-ring",
        "agent-nearly-full",
        "status-usage",
    ] {
        assert!(!drawn(part, cx), "{part}");
    }
    let errors = chat.entries(cx, |_, kind| match kind {
        EntryKind::Notice { text, .. } => Some(text.contains("usage limit reached")),
        _ => None,
    });
    assert_eq!(errors, [true]);
}

/// The ring shows how full the chat's context is, amber from 80%, once its size is known. From 90%
/// a line offers Compact, once a chat.
#[gpui_kit::test]
fn the_context_ring(cx: &mut TestAppContext) {
    let turn = |tokens, context| vec![reply(tokens), done(None, context)];
    let size = Some(200_000);
    let turns = [
        turn(48_000, None),
        turn(96_000, size),
        turn(170_000, size),
        turn(185_000, size),
        vec![done(None, None)],
        turn(190_000, size),
    ];
    let (chat, cx) = Chat::open("{}", &turns, cx);
    let ring = |cx: &mut VisualTestContext| chat.look(cx, AgentView::context_ring);
    chat.turn("One", cx);
    assert_eq!(ring(cx), None);
    assert!(!drawn("agent-context-ring", cx));

    let words = "of 200k tokens in this chat's context";
    for (message, share, amber, tooltip) in [
        ("Two", 0.48, false, format!("96k {words}")),
        (
            "Three",
            0.85,
            true,
            format!("170k {words}. The agent will compact soon"),
        ),
    ] {
        chat.turn(message, cx);
        let ring = ring(cx).expect("a ring");
        assert!((ring.share - share).abs() < 1e-3, "{ring:?}");
        assert_eq!((ring.amber, ring.tooltip), (amber, tooltip));
        assert!(drawn("agent-context-ring", cx));
        assert!(!drawn("agent-nearly-full", cx));
    }

    chat.turn("Four", cx);
    assert!(drawn("agent-nearly-full", cx));
    click("agent-nearly-full-compact", cx);
    chat.until_ended(5, cx);
    let heard = fake::received(chat.agent.root());
    assert!(
        heard.iter().any(|line| line.contains("/compact")),
        "{heard:?}"
    );
    assert!(!drawn("agent-nearly-full", cx));
    chat.turn("Six", cx);
    assert!(!drawn("agent-nearly-full", cx), "it was offered");
}

/// In a Codex chat Compact, and `/compact` typed, ask Codex to compact; neither is a message to it.
#[gpui_kit::test]
fn codex_compacts(cx: &mut TestAppContext) {
    let (chat, cx) = Chat::open("{}", &[], cx);
    let mut steps = server::handshake(true);
    steps.push(server::request_of("thread/start"));
    steps.push(server::answer_last(
        r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
    ));
    steps.extend(server::next_turn("turn-1"));
    let tokens = json!({ "totalTokens": 190_000, "inputTokens": 190_000, "cachedInputTokens": 0,
        "outputTokens": 0, "reasoningOutputTokens": 0 });
    let usage = json!({ "threadId": "th-1", "turnId": "turn-1", "tokenUsage": {
        "modelContextWindow": 200_000, "last": tokens, "total": tokens } });
    steps.push(server::notify(
        "thread/tokenUsage/updated",
        &usage.to_string(),
    ));
    steps.extend(server::turn_ended("turn-1"));
    steps.extend(server::compacts("turn-2"));
    steps.extend(server::compacts("turn-3"));
    steps.push(Step::Read);
    let program = chat.stand_in(steps);
    cx.update(|window, cx| {
        chat.view.update(cx, |view, cx| {
            view.set_codex_program(&program, window, cx);
            view.set_agent(Agent::Codex, window, cx);
        })
    });
    chat.turn("One", cx);
    click("agent-nearly-full-compact", cx);
    chat.until_ended(2, cx);
    chat.turn("/compact", cx);
    let notices = chat.entries(cx, |_, kind| match kind {
        EntryKind::Notice { text, .. } => Some(text.clone()),
        _ => None,
    });
    assert_eq!(notices, ["Compacted on request", "Compacted on request"]);
    let heard = fake::received(chat.agent.root());
    let times = |method: &str| {
        let method = format!(r#""method":"{method}""#);
        heard.iter().filter(|line| line.contains(&method)).count()
    };
    assert_eq!((times("thread/compact/start"), times("turn/start")), (2, 1));
}

/// A used-up limit's words are longer than a percent. In a narrow chat the model's menu and the
/// meter stay on the line they had, the mode's menu stays where it was, beside them or in "…",
/// and the ring is not cut off by the send button.
#[gpui_kit::test]
fn the_red_meter_keeps_its_line(cx: &mut TestAppContext) {
    let resets = in_an_hour();
    let size = Some(200_000);
    let mut over = vec![reply(64_000)];
    over.extend(stopped(Some(1.0), resets, size));
    let turns = [
        vec![
            reply(64_000),
            limit("five_hour", "allowed", Some(0.42), resets),
            done(None, size),
        ],
        over,
    ];
    let (chat, cx) = Chat::open("{}", &turns, cx);
    let line = |cx: &mut VisualTestContext| {
        let mode = bounds("agent-row-mode", cx);
        let [model, meter, ring, send] = [
            "agent-row-model",
            "agent-usage-meter",
            "agent-context-ring",
            "agent-send",
        ]
        .map(|part| bounds(part, cx).expect(part));
        assert!(ring.right() <= send.left(), "{ring:?} {send:?}");
        let beside = meter.top() < model.bottom() && meter.bottom() > model.top();
        assert!(beside, "{meter:?} {model:?}");
        match mode {
            Some(mode) => assert_eq!(mode.top(), model.top()),
            None => assert!(drawn("agent-row-more", cx)),
        }
        (model.top(), mode.is_some())
    };
    chat.turn("One", cx);
    let at_42 = line(cx);
    chat.turn("Two", cx);
    let meter = chat.look(cx, AgentView::usage_meter).expect("a meter");
    assert_eq!(meter.tone, Tone::Red);
    assert_eq!(line(cx), at_42);
}

/// Claude Code's profile `work` and Codex's profile `team`.
const PROFILES: &str = r#"{ "glint.agent.codexPath": "/nonexistent/codex",
    "glint.agent.profiles": [
        { "id": "work", "name": "Claude · work", "agent": "claude" },
        { "id": "team", "name": "Team", "agent": "codex" }
    ] }"#;

/// Takes in how much an account has used of a limit, as a chat of it brings it.
fn record(
    agent: Agent,
    profile: Option<&str>,
    kind: WindowKind,
    used: f32,
    resets: u64,
    cx: &mut VisualTestContext,
) {
    let status = if used < 1. {
        LimitStatus::Allowed
    } else {
        LimitStatus::Rejected
    };
    let window = Window {
        kind,
        status,
        used: Some(used),
        resets_at: Some(at(resets)),
        seen_at: SystemTime::now(),
        source: Source::Chat,
    };
    cx.update(|_, cx| usage::record_as(agent, profile, vec![window], cx));
    cx.run_until_parked();
}

/// The status bar has an item for every account with a number, Claude Code's before Codex's: its
/// agent's mark, an added account's name, and one number, which says of which limit it is once that
/// is near. The hover says it all. `workbench.statusBar.usage` hides them.
#[gpui_kit::test]
fn the_bar_has_an_item_per_account(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (_, cx) = common::window(Some(project.root()), options(), cx);
    settings(PROFILES, cx);
    assert!(!drawn("status-usage", cx), "no account has a number");
    let resets = in_an_hour();
    let used_up = format!("until {}", clock(resets));
    let codex = ("status-usage-codex-default", None, "12%", Tone::Normal);
    let claude = "status-usage-claude-code-default";
    // An added account has its name also when it is alone: a mark alone is the default one.
    let work = (
        "status-usage-claude-code-work",
        Some("work"),
        "72%",
        Tone::Normal,
    );
    #[rustfmt::skip]
    let numbers = [
        (Agent::Codex, None, 0.12, vec![codex]),
        (Agent::Claude, Some("work"), 0.72, vec![work, codex]),
        (Agent::Claude, None, 0.4, vec![(claude, None, "40%", Tone::Normal), work, codex]),
        (Agent::Claude, None, 0.85, vec![(claude, None, "85% 5h", Tone::Amber), work, codex]),
        (Agent::Claude, None, 1.0, vec![(claude, None, &used_up, Tone::Red), work, codex]),
    ];
    for (agent, profile, used, expected) in numbers {
        record(agent, profile, WindowKind::FiveHour, used, resets, cx);
        let items = cx.update(|_, cx| {
            usage::bar_items(
                &usage::usage(cx),
                &agents::profiles(cx),
                &agents::default_names(cx),
                usage::mode(cx),
                SystemTime::now(),
                glint_ui::locale(cx),
            )
        });
        let said: Vec<_> = items
            .iter()
            .map(|item| (item.name.as_deref(), &*item.text, item.meter.tone))
            .collect();
        let expected_words = expected
            .iter()
            .map(|(_, name, text, tone)| (*name, *text, *tone));
        assert_eq!(said, expected_words.collect::<Vec<_>>());
        for (selector, ..) in expected {
            assert!(drawn(selector, cx), "{selector} of {said:?}");
        }
        for item in items.iter().filter(|item| item.profile.is_some()) {
            let words = "Claude Code · work: 72% of the 5-hour limit used";
            assert!(item.meter.tooltip.starts_with(words), "{item:?}");
        }
    }
    assert!(!drawn("status-usage-codex-team", cx), "it has no number");

    for width in [1200., 560.] {
        cx.simulate_resize(size(px(width), px(800.)));
        for item in [claude, work.0, codex.0] {
            let item = bounds(item, cx).expect(item);
            assert!(item.size.width > px(20.), "{width}: {item:?}");
        }
    }
    settings(r#"{ "workbench.statusBar.usage": false }"#, cx);
    assert!(!drawn("status-usage", cx));
}

/// A click on an item opens its account's limits alone, with Refresh, which asks at most twice a
/// minute, and Agent Profiles…. In a narrow window it opens every account's.
#[gpui_kit::test]
fn a_bar_item_opens_the_popover(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = common::window(Some(project.root()), options(), cx);
    settings(PROFILES, cx);
    let resets = in_an_hour();
    for (agent, profile, used) in [
        (Agent::Claude, None, 0.05),
        (Agent::Claude, Some("work"), 0.8),
        (Agent::Codex, None, 0.44),
    ] {
        record(agent, profile, WindowKind::FiveHour, used, resets, cx);
    }
    let accounts = [
        "agent-usage-account-claude-code-default",
        "agent-usage-account-claude-code-work",
        "agent-usage-account-codex-default",
    ];
    let shown = |cx: &mut VisualTestContext| accounts.map(|account| drawn(account, cx));
    let asked = |cx: &mut VisualTestContext| cx.update(|_, cx| usage::rounds(cx));

    click_at("status-usage-claude-code-work", cx);
    assert_eq!(shown(cx), [false, true, false]);
    assert!(!drawn("agent-usage-ask", cx), "Glint asks by itself");
    let before = asked(cx);
    assert!(before > 0);
    click("agent-usage-refresh", cx);
    assert_eq!(asked(cx), before, "it asked less than 30 seconds ago");
    // Another item, with the popover open.
    click_at("status-usage-codex-default", cx);
    assert_eq!(shown(cx), [false, false, true]);
    keys("escape", cx);
    assert!(!drawn("agent-usage-popover", cx));

    cx.simulate_resize(size(px(560.), px(800.)));
    click_at("status-usage-codex-default", cx);
    assert_eq!(shown(cx), [true, true, true]);
    click_at("agent-usage-profiles", cx);
    assert!(!drawn("agent-usage-popover", cx));
    let page = cx.update(|_, cx| workspace.read(cx).profiles_picker().is_some());
    assert!(page);
}

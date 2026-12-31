//! A chat going on with the next profile when a usage limit runs out.
//!
//! The agent is a stand-in Claude Code (`glint_agent::fake`). Each test's first process
//! stops at a gate after taking the message, so the test can write the script the second
//! process (the next profile's) runs before the limit's lines come; that one notes the
//! `CLAUDE_CONFIG_DIR` it was started with.
#![cfg(unix)]

use crate::common;

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::until;
use glint_agent::fake::{self, Step};
use glint_agent::usage::{LimitStatus, Source, Window as UsageWindow, WindowKind};
use glint_agent::{Agent, EntryKind, Profile};
use glint_agent_ui::agent::{AgentView, switch, usage};
use glint_platform::timing::HANG_GUARD;
use glint_settings::settings::SwitchOnLimit;
use glint_tools::agents::{self, Agents};
use glint_tools::test_support::at_row;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

/// One test's folders: the project, the stand-in's, the profiles'.
struct World {
    root: PathBuf,
    bin: PathBuf,
    personal: Profile,
    work: Profile,
}

fn world(name: &str) -> World {
    let base = glint_platform::temp::run_dir("glint-tools-switch").join(name);
    if base.exists() {
        std::fs::remove_dir_all(&base).expect("clean");
    }
    let root = base.join("project");
    std::fs::create_dir_all(&root).expect("project");
    let profile = |id: &str| Profile {
        id: id.into(),
        name: format!("Claude · {id}"),
        agent: Agent::Claude,
        folder: base.join(format!("claude-{id}")),
        model: None,
    };
    World {
        root,
        bin: base.join("bin"),
        personal: profile("personal"),
        work: profile("work"),
    }
}

/// A chat on `world`'s `personal` profile, `profiles` this machine's, with `mode`.
fn open_chat(
    cx: &mut TestAppContext,
    world: &World,
    profiles: Vec<Profile>,
    mode: SwitchOnLimit,
) -> (AnyWindowHandle, Entity<AgentView>) {
    open_chat_on(cx, world, profiles, mode, Some(world.personal.clone()))
}

/// A chat on `on` (`None`: Claude Code's default profile).
fn open_chat_on(
    cx: &mut TestAppContext,
    world: &World,
    profiles: Vec<Profile>,
    mode: SwitchOnLimit,
    on: Option<Profile>,
) -> (AnyWindowHandle, Entity<AgentView>) {
    cx.executor().allow_parking();
    let root = world.root.clone();
    let program = world.bin.join("fake-claude").display().to_string();
    let (window, view) = common::open(cx, move |window, cx| {
        agents::set_agents(
            Agents {
                added: Vec::new(),
                folders: None,
                registry: String::new(),
                profiles,
            },
            cx,
        );
        switch::set_mode(mode, cx);
        AgentView::new(Some(root), &program, window, cx)
    });
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.set_default_pick(
                agents::Pick {
                    agent: Agent::Claude,
                    profile: on,
                },
                cx,
            )
        })
    });
    (window, view)
}

/// The first process, with the session `id`: takes the message, waits at the gate, then says
/// `lines`.
fn first_script(world: &World, id: &str, lines: impl IntoIterator<Item = String>) {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started(id),
        Step::Read,
        Step::Wait("go".into()),
    ];
    steps.extend(lines.into_iter().map(Step::Say));
    fake::write(&world.bin, &steps).expect("the first script");
}

/// Notes the account folder the process was started with, unless it is asked for its sign-in.
fn notes_account(world: &World) -> Step {
    let log = world.bin.join("env.log");
    Step::Shell(format!(
        "[ \"$1\" = auth ] || printf '%s\\n' \"$CLAUDE_CONFIG_DIR\" >> '{}'",
        log.display()
    ))
}

/// The second process: notes its account folder, takes the message, ends the turn well.
fn second_script(world: &World) {
    second_says(world, None);
}

/// [`second_script`] with `line` said before the turn ends.
fn second_says(world: &World, line: Option<String>) {
    let mut steps = vec![
        notes_account(world),
        Step::Read,
        fake::initialized(),
        fake::session_started("s1"),
        Step::Read,
    ];
    steps.extend(line.into_iter().chain([result()]).map(Step::Say));
    fake::write(&world.bin, &steps).expect("the second script");
}

/// Sends `text`, lets the first process take it, gives the second its script (`second`) and
/// lets the first go on.
fn send_then(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AgentView>,
    world: &World,
    text: &str,
    second: impl FnOnce(&World),
) {
    cx.update(|cx| view.update(cx, |view, cx| view.send(text, cx)));
    let bin = world.bin.clone();
    until(
        cx,
        window,
        view,
        "the first process takes the message",
        move |_, _| fake::received(&bin).len() >= 2,
    );
    second(world);
    fake::open_gate(&world.bin, "go").expect("the gate");
}

fn turn_ends(view: &AgentView) -> usize {
    view.session()
        .thread()
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
        .count()
}

fn notes(view: &AgentView) -> Vec<String> {
    view.session()
        .thread()
        .entries()
        .iter()
        .filter_map(|entry| match &entry.kind {
            EntryKind::Notice { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn messages(view: &AgentView) -> Vec<String> {
    view.session()
        .thread()
        .entries()
        .iter()
        .filter_map(|entry| match &entry.kind {
            EntryKind::User { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn in_an_hour() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
        + 3600
}

fn clock(unix: u64) -> String {
    glint_agent::usage::LocalTime::of(UNIX_EPOCH + Duration::from_secs(unix)).clock()
}

fn result() -> String {
    r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"result":"ok"}"#
        .to_string()
}

/// An account that is not at its limit says how much of it is used.
fn used(resets: u64, share: f32) -> String {
    format!(
        r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"allowed_warning","resetsAt":{resets},"rateLimitType":"five_hour","utilization":{share}}}}}"#
    )
}

/// The limit's lines: a `rejected` window, Claude Code's synthetic error, a failed result.
fn limit(resets: u64) -> Vec<String> {
    vec![
        format!(
            r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","resetsAt":{resets},"rateLimitType":"five_hour"}}}}"#
        ),
        format!(
            r#"{{"type":"assistant","error":"rate_limit","message":{{"id":"x","content":[{{"type":"text","text":"Claude AI usage limit reached|{resets}"}}]}}}}"#
        ),
        format!(
            r#"{{"type":"result","subtype":"success","is_error":true,"result":"Claude AI usage limit reached|{resets}"}}"#
        ),
    ]
}

/// A reply before the limit: the turn did something.
fn reply() -> String {
    r#"{"type":"assistant","message":{"id":"a","content":[{"type":"text","text":"Working on the lexer"}]}}"#
        .to_string()
}

/// Puts the transcript of the session `id` in `personal`'s folder, as Claude Code keeps it.
fn transcript(world: &World, id: &str) {
    let path = glint_agent::switch::claude_transcript(Some(&world.personal), &world.root, id)
        .expect("the transcript's place");
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(&path, "{\"type\":\"user\"}\n").expect("transcript");
}

fn env_log(world: &World) -> Vec<String> {
    std::fs::read_to_string(world.bin.join("env.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// A window of `profile` over its limit until `resets`.
fn spent(profile: Option<&str>, resets: u64, cx: &mut gpui_kit::App) {
    let at = UNIX_EPOCH + Duration::from_secs(resets);
    usage::record_as(
        Agent::Claude,
        profile,
        vec![UsageWindow {
            kind: WindowKind::FiveHour,
            status: LimitStatus::Rejected,
            used: Some(1.0),
            resets_at: Some(at),
            seen_at: SystemTime::now(),
            source: Source::Chat,
        }],
        cx,
    );
}

/// The text of each message the stand-in in `dir` was sent.
fn sent(dir: &std::path::Path) -> Vec<String> {
    let lines = fake::received(dir).into_iter();
    let lines = lines.filter_map(|line| serde_json::from_str::<serde_json::Value>(&line).ok());
    let content = lines.filter(|line| line["type"] == "user");
    let content = content.map(|line| line["message"]["content"].clone());
    let text = |content: serde_json::Value| match content.as_str() {
        Some(text) => Some(text.to_owned()),
        None => content[0]["text"].as_str().map(str::to_owned),
    };
    content.filter_map(text).collect()
}

/// Both of `world`'s profiles, in their order.
fn both(world: &World) -> Vec<Profile> {
    vec![world.personal.clone(), world.work.clone()]
}

/// With `on`, a limit puts a line in the thread instead of its card, and the chat goes on with the
/// next profile, whose name and saved state it has now: its session is resumed there from a copy of
/// its transcript. A turn that did nothing before the limit sends its message again; one that did
/// something gets the note to go on, which the thread shows as a system line.
#[gpui_kit::test]
fn a_limit_moves_the_chat_to_the_next_profile(cx: &mut TestAppContext) {
    for (name, replied, next, meter) in [
        ("empty", None, "Fix the lexer", None),
        ("cut", Some(reply()), switch::CONTINUE_NOTE, Some("20%")),
    ] {
        let _row = at_row(name);
        // An app of its own: one remembers which profile is spent.
        let cx = &mut cx.new_app();
        let world = world(name);
        let (window, view) = open_chat(cx, &world, both(&world), SwitchOnLimit::On);
        transcript(&world, "s1");
        let resets = in_an_hour();
        first_script(&world, "s1", replied.into_iter().chain(limit(resets)));
        send_then(cx, window, &view, &world, "Fix the lexer", |world| {
            second_says(world, meter.map(|_| used(resets, 0.2)))
        });
        until(cx, window, &view, "the turn on work", |view, _| {
            turn_ends(view) == 2
        });
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.pick().id(), "work");
            assert_eq!(view.pick().label(cx), "Claude · work");
            assert_eq!(view.saved_state()["profile"], "work");
            // The limit is the left account's alone: the next one's is what it says itself.
            let shown = view.usage_meter(cx).map(|meter| meter.text);
            assert_eq!(shown.as_deref(), meter);
            let line = format!(
                "Claude · personal limit used up (resets {}). Continuing on Claude · work.",
                clock(resets)
            );
            assert!(notes(view).contains(&line), "{:?}", notes(view));
            let thread = view.session().thread();
            let end = thread.limit_stops()[0].turn_end;
            assert!(view.limit_card_at(end, cx).is_none(), "the line, not both");
            assert_eq!(messages(view), ["Fix the lexer", next]);
            let last = thread.last_message().expect("a message");
            assert_eq!(view.is_continue_note(last), next == switch::CONTINUE_NOTE);
        });
        assert_eq!(sent(&world.bin), [next]);
        assert_eq!(env_log(&world), [world.work.folder.display().to_string()]);
        let args = fake::args(&world.bin);
        assert!(args.contains("--resume\ns1"), "{args}");
        let copied = glint_agent::switch::claude_transcript(Some(&world.work), &world.root, "s1");
        assert!(copied.is_some_and(|path| path.is_file()));
    }
}

/// When the session cannot go on with the new profile, the chat does with its written history in
/// front of the message, and the line says so: nothing to copy the transcript from, Claude Code
/// cannot find the session and exits (what a real CLI does), or its turn ends with an error and
/// nothing done. The whole chat's file that the history names is written.
#[gpui_kit::test]
fn a_failed_resume_carries_history(cx: &mut TestAppContext) {
    for name in ["not-copied", "exits", "errs"] {
        // An app of its own: one remembers which profile is spent.
        let cx = &mut cx.new_app();
        let world = world(name);
        let id = format!("resume-{name}");
        let (window, view) = open_chat(cx, &world, both(&world), SwitchOnLimit::On);
        if name != "not-copied" {
            transcript(&world, &id);
        }
        let resets = in_an_hour();
        first_script(&world, &id, limit(resets));
        // The process of the fresh session, ready in a folder of its own. The one that is to
        // resume puts it in its place before it fails, so the next start is the fresh one.
        let fresh = world.bin.join("fresh");
        let steps = [
            Step::Read,
            fake::initialized(),
            fake::session_started("fresh"),
            Step::Read,
            Step::Say(result()),
        ];
        let ready = fake::write(&fresh, &steps).expect("the fresh session's script");
        let next = world.bin.join("fake-claude");
        let swap = format!(
            "cp '{ready}' '{next}.new' && mv '{next}.new' '{next}'",
            ready = ready.display(),
            next = next.display()
        );
        let failed = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"No conversation found"}"#;
        let resumes = match name {
            "exits" => vec![
                Step::Read,
                // A step runs in a subshell: it ends the stand-in through its pid.
                Step::Shell(format!("{swap}; kill $$")),
            ],
            _ => vec![
                Step::Read,
                fake::initialized(),
                fake::session_started(&id),
                Step::Read,
                Step::Shell(swap),
                Step::Say(failed.into()),
            ],
        };
        let message = format!("Fix the {name} lexer");
        send_then(cx, window, &view, &world, &message, |world| {
            if name == "not-copied" {
                // By a rename, as `fake::write` does: the first process still reads the old file.
                let new = next.with_extension("new");
                std::fs::copy(&ready, &new).expect("the fresh session's script");
                std::fs::rename(&new, &next).expect("the script in its place");
            } else {
                let noted = [vec![notes_account(world)], resumes.clone()].concat();
                fake::write(&world.bin, &noted).expect("the script that is to resume");
            }
        });
        let tries = if name == "not-copied" { 2 } else { 3 };
        until(cx, window, &view, "the carried turn", |view, _| {
            messages(view).len() == tries && !view.session().thread().is_running()
        });
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.pick().id(), "work", "{name}");
            let line = format!(
                "Claude · personal limit used up (resets {}). Continuing on Claude · work with the conversation carried over.",
                clock(resets)
            );
            assert!(notes(view).contains(&line), "{name}: {:?}", notes(view));
        });
        let args = fake::args(&fresh);
        assert!(!args.contains("--resume"), "{name}: {args}");
        let carried = sent(&fresh);
        assert_eq!(carried.len(), 1, "{name}: {carried:?}");
        let history = carried[0].strip_suffix(&message);
        assert!(
            history.is_some_and(|history| history.contains(&message)),
            "{name}: the conversation, then the message: {carried:?}"
        );
        let file = glint_agent::handoff::file_in(&glint_agent::handoff::folder(), &id);
        let started = Instant::now();
        while !std::fs::read_to_string(&file).is_ok_and(|text| text.contains(&message)) {
            assert!(started.elapsed() < HANG_GUARD, "{name}: {file:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The chat stays on its profile after a warning or an error that is no limit, with every profile
/// spent (the limit card stays, and its Retry names the earliest reset and its profile), with
/// `off`, and with no other profile whatever the key says (the card as it was).
#[gpui_kit::test]
fn the_chat_stays_on_its_profile(cx: &mut TestAppContext) {
    let resets = in_an_hour();
    let soon = resets - 1800;
    let warning = used(resets, 0.85);
    let overloaded = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Overloaded"}"#;
    let at_reset = (format!("Retry at {}", clock(resets)), resets);
    let on_work = (format!("Retry at {} on Claude · work", clock(soon)), soon);
    let (on, off) = (SwitchOnLimit::On, SwitchOnLimit::Off);
    for (name, mode, lines, card) in [
        ("no limit", on, vec![warning, overloaded.into()], None),
        ("all spent", on, limit(resets), Some(on_work)),
        ("off", off, limit(resets), Some(at_reset.clone())),
        ("no other profile", on, limit(resets), Some(at_reset)),
    ] {
        // An app of its own: one remembers which profile is spent.
        let cx = &mut cx.new_app();
        let world = world(name);
        let (window, view) = match name {
            "no other profile" => open_chat_on(cx, &world, Vec::new(), mode, None),
            _ => open_chat(cx, &world, both(&world), mode),
        };
        let own = cx.read(|cx| view.read(cx).pick().id().to_owned());
        if name == "all spent" {
            cx.update(|cx| {
                spent(None, resets + 600, cx);
                spent(Some("work"), soon, cx);
            });
        }
        transcript(&world, "s1");
        first_script(&world, "s1", lines);
        send_then(cx, window, &view, &world, "Fix the lexer", second_script);
        until(cx, window, &view, "the turn's end", |view, _| {
            turn_ends(view) == 1
        });
        // A moment for a switch that should not come.
        for _ in 0..5 {
            cx.run_until_parked();
            cx.update(|cx| view.update(cx, |view, cx| view.pump(cx)));
        }
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.pick().id(), own, "{name}");
            assert!(!view.switching(), "{name}");
            assert_eq!(messages(view), ["Fix the lexer"], "{name}");
            let stop = view.session().thread().limit_stops().first();
            let shown = stop.and_then(|stop| view.limit_card_at(stop.turn_end, cx));
            let shown = shown.map(|card| (card.retry, card.resets_at, card.continue_on));
            let at = |unix| Some(UNIX_EPOCH + Duration::from_secs(unix));
            let card = card.map(|(retry, unix)| (Some(retry), at(unix), None));
            assert_eq!(shown, card, "{name}");
        });
        assert!(env_log(&world).is_empty(), "{name}");
    }
}

/// `ask` puts Continue on <profile> on the card, which switches as `on` does. The default profile
/// comes after the last one.
#[gpui_kit::test]
fn ask_offers_the_button(cx: &mut TestAppContext) {
    for (on, button, next) in [
        ("personal", "Continue on Claude · work", "work"),
        ("work", "Continue on Claude Code", "claude"),
    ] {
        let _row = at_row(on);
        // An app of its own: one remembers which profile is spent.
        let cx = &mut cx.new_app();
        let world = world(&format!("ask-{on}"));
        let profiles = both(&world);
        let named = |id: &str| profiles.iter().find(|profile| profile.id == id).cloned();
        let (window, view) =
            open_chat_on(cx, &world, profiles.clone(), SwitchOnLimit::Ask, named(on));
        transcript(&world, "s1");
        first_script(&world, "s1", limit(in_an_hour()));
        send_then(cx, window, &view, &world, "Fix the lexer", second_script);
        until(cx, window, &view, "the limit", |view, _| {
            turn_ends(view) == 1
        });
        let end = cx.update(|cx| {
            let view = view.read(cx);
            assert_eq!(view.pick().id(), on, "ask waits for the click");
            let end = view.session().thread().limit_stops()[0].turn_end;
            let card = view.limit_card_at(end, cx).expect("the card");
            assert_eq!(card.continue_on.as_deref(), Some(button));
            end
        });
        cx.update(|cx| view.update(cx, |view, cx| view.continue_on_next(end, cx)));
        until(
            cx,
            window,
            &view,
            "the turn on the next profile",
            |view, _| turn_ends(view) == 2,
        );
        cx.update(|cx| assert_eq!(view.read(cx).pick().id(), next));
        // Of its default profile Claude Code is told nothing.
        let folder = named(next).map(|profile| profile.folder.display().to_string());
        let folder = folder.or_else(|| std::env::var("CLAUDE_CONFIG_DIR").ok());
        assert_eq!(env_log(&world), [folder.unwrap_or_default()]);
    }
}

/// A profile is signed in on another machine on its own: a limit there moves the chat there, and the
/// account of this machine is not taken for used up.
#[gpui_kit::test]
fn a_limit_there_is_not_one_here(cx: &mut TestAppContext) {
    use glint_platform::remote::{Carrier, Machine, Shell};
    let world = world("there");
    let (window, view) = open_chat(cx, &world, both(&world), SwitchOnLimit::On);
    let remote = glint_agent::remote::Remote {
        machine: Machine {
            ssh: world.bin.join("fake-claude"),
            target: "pc".into(),
            platform: glint_platform::Platform::Linux,
            shell: Shell::Posix,
            carrier: Carrier::Ssh,
        },
        id: "pc".into(),
        name: "Home PC".into(),
        cwd: "work".into(),
        folder: "work".into(),
        claude: "claude".into(),
        codex: String::new(),
        session: None,
        max: 0,
        chat: false,
    };
    cx.update(|cx| view.update(cx, |view, cx| view.set_machine(remote, cx)));
    first_script(&world, "s1", limit(in_an_hour()));
    send_then(cx, window, &view, &world, "Fix the lexer", |world| {
        second_script(world)
    });
    until(cx, window, &view, "the turn on work", |view, _| {
        view.pick().id() == "work"
    });
    cx.read(|cx| {
        let known = switch::known(cx);
        for id in ["personal", "work"] {
            let key = glint_agent::switch::Key::new(Agent::Claude, Some(id));
            let until = known.spent_until(&key, &usage::usage(cx), SystemTime::now());
            assert_eq!(until, None, "{id}");
        }
    });
}

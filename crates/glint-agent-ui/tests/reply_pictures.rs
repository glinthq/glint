//! A picture in what an agent wrote is a link: drawing a chat asks the network for nothing, and a
//! click opens the picture in the browser, or in Glint when it is a file.
//!
//! The chats are read back from transcripts, as Past Chats opens them, so these run on every
//! system; the one whose reply streams runs a stand-in agent.

use crate::common;

use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use common::{open, record, settle};
use glint_agent::Agent;
use glint_agent::children::letters::{self, Came, Told};
use glint_agent::history::SessionSummary;
use glint_agent::thread::{EntryId, EntryKind};
use glint_agent_ui::agent::{AgentEvent, AgentView};
use glint_tools::test_support::TempDir;
use gpui_kit::http_client::{FakeHttpClient, Response};
use gpui_kit::{
    AnyWindowHandle, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext, point,
    px,
};
use serde_json::{Value, json};

/// A chat whose agent is not there: it only shows what was said.
const NO_AGENT: &str = "/nonexistent/claude";

fn person(text: &str) -> Value {
    json!({"type": "user", "message": {"role": "user", "content": text}})
}

fn agent(id: &str, text: &str) -> Value {
    json!({"type": "assistant", "message": {"id": id, "role": "assistant",
        "content": [{"type": "text", "text": text}]}})
}

struct Chat {
    window: AnyWindowHandle,
    view: Entity<AgentView>,
    /// The addresses the app was asked to fetch.
    asked: Arc<Mutex<Vec<String>>>,
    /// Its folder, removed when the chat goes.
    dir: TempDir,
}

/// A chat with nothing said in it, its agent the program that `agent` writes to its folder, which
/// holds `out/plot.png`.
fn chat(cx: &mut TestAppContext, agent: impl FnOnce(&std::path::Path) -> String) -> Chat {
    cx.executor().allow_parking();
    let dir = TempDir::new("reply-pictures").expect("a folder");
    std::fs::create_dir_all(dir.path().join("out")).expect("a folder");
    std::fs::write(dir.path().join("out/plot.png"), "a plot").expect("the plot");
    let (root, program) = (dir.path().to_path_buf(), agent(dir.path()));
    let (window, view) = open(cx, move |window, cx| {
        AgentView::new(Some(root), &program, window, cx)
    });
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    let client = FakeHttpClient::create(move |request| {
        log.lock().expect("the log").push(request.uri().to_string());
        let missing = Response::builder().status(404).body(Default::default());
        std::future::ready(missing.map_err(Into::into))
    });
    cx.update(|cx| cx.set_http_client(client));
    Chat {
        window,
        view,
        asked,
        dir,
    }
}

/// The conversation `lines`, drawn.
fn chat_of(cx: &mut TestAppContext, lines: &[Value]) -> Chat {
    let chat = chat(cx, |_| NO_AGENT.into());
    let path = chat.dir.path().join("chat.jsonl");
    let transcript: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(&path, transcript).expect("the transcript");
    let summary = SessionSummary {
        id: "pictures".into(),
        title: String::new(),
        modified: SystemTime::now(),
        path,
        agent: Agent::Claude,
        folder: chat.dir.path().to_path_buf(),
        branch: None,
        profile: None,
        machine: None,
    };
    cx.update(|cx| {
        chat.view
            .update(cx, |view, cx| view.open_session(&summary, cx))
    });
    settle(cx, chat.window);
    chat
}

impl Chat {
    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("the log").clone()
    }

    /// The ids of the entries `is` picks, in order.
    fn entries(&self, cx: &mut TestAppContext, is: fn(&EntryKind) -> bool) -> Vec<EntryId> {
        cx.update(|cx| {
            let entries = self.view.read(cx).session().thread().entries();
            let picked = entries.iter().filter(|entry| is(&entry.kind));
            picked.map(|entry| entry.id).collect()
        })
    }

    fn bounds(&self, cx: &mut TestAppContext, name: String) -> Bounds<Pixels> {
        let bounds = VisualTestContext::from_window(self.window, cx).debug_bounds(name.leak());
        bounds.expect("it is drawn")
    }

    fn click(&self, cx: &mut TestAppContext, x: Pixels, y: Pixels) {
        VisualTestContext::from_window(self.window, cx)
            .simulate_click(point(x, y), Modifiers::none());
        settle(cx, self.window);
    }

    /// Clicks the first word of the reply `id`.
    fn click_reply(&self, cx: &mut TestAppContext, id: EntryId) {
        let reply = self.bounds(cx, format!("agent-reply-{}", id.0));
        self.click(cx, reply.left() + px(4.), reply.top() + px(8.));
    }
}

fn is_reply(kind: &EntryKind) -> bool {
    matches!(kind, EntryKind::Text { .. })
}

/// The person's message, a page the agent fetched, a reply and the reply of a chat the agent
/// started, in the card of what came of it, each name pictures on the web, and drawing them asks
/// for none. A click on one opens it in the browser, on one that is a file in Glint, as a link to
/// it does.
#[gpui_kit::test]
fn drawing_a_chat_asks_the_network_for_nothing(cx: &mut TestAppContext) {
    let page = "![banner](https://pictures.example/banner.png)\n\n# The page";
    let told = Told {
        chat: "review".into(),
        title: "Review the plan".into(),
        agent: "Claude Code".into(),
        came: Came::Finished,
        about: String::new(),
        place: String::new(),
        reply: "![Reviewed](https://pictures.example/reviewed.png)".into(),
        whole: None,
        newest: true,
    };
    let chat = chat_of(
        cx,
        &[
            person("Look at ![mine](https://pictures.example/mine.png) and at the page"),
            json!({"type": "assistant", "message": {"id": "fetch", "role": "assistant", "content": [
                {"type": "tool_use", "id": "fetch", "name": "WebFetch",
                    "input": {"url": "https://docs.example/page"}}]}}),
            json!({"type": "user", "message": {"role": "user", "content": [
                {"tool_use_id": "fetch", "type": "tool_result", "content": page}]}}),
            agent(
                "reply",
                "![The plan](https://pictures.example/plan.png?d=the-key) and \
                 ![an old one](http://pictures.example/old.png).\n\n\
                 <img src=\"https://pictures.example/tag.png\" alt=\"a tag\">\n\n\
                 ![by name][picture]\n\n[picture]: https://pictures.example/reference.png",
            ),
            person("Draw it"),
            agent("drawn", "![the plot](out/plot.png)"),
            person(&letters::results(&[told])),
        ],
    );
    assert_eq!(cx.opened_url(), None, "nothing opens by itself");
    let events = record::<AgentView, AgentEvent>(cx, &chat.view);
    let replies = chat.entries(cx, is_reply);
    let tool = chat.entries(cx, |kind| matches!(kind, EntryKind::Tool(_)))[0];
    let is_card = |kind: &EntryKind| matches!(kind, EntryKind::User { text, .. } if letters::read_results(text).is_some());
    let card = chat.entries(cx, is_card)[0];
    // Each is closed until the person opens it.
    cx.update(|cx| {
        chat.view.update(cx, |view, cx| {
            view.toggle_tool("fetch", cx);
            view.toggle_result(card, 0, cx);
        })
    });
    settle(cx, chat.window);

    // Its first word: under the tool's line, whose text is in a frame of its own; in the card.
    for (drawn, x, y, url) in [
        (
            format!("agent-reply-{}", replies[0].0),
            4.,
            8.,
            "plan.png?d=the-key",
        ),
        (format!("agent-line-{}", tool.0), 40., 42., "banner.png"),
        (
            format!("agent-result-text-{}-0", card.0),
            16.,
            8.,
            "reviewed.png",
        ),
    ] {
        let drawn = chat.bounds(cx, drawn);
        chat.click(cx, drawn.left() + px(x), drawn.top() + px(y));
        let url = format!("https://pictures.example/{url}");
        assert_eq!(cx.opened_url(), Some(url));
    }
    let files = |events: &[AgentEvent]| {
        let file = |event: &AgentEvent| match event {
            AgentEvent::OpenFile { path, .. } => Some(path.clone()),
            _ => None,
        };
        events.iter().filter_map(file).collect::<Vec<_>>()
    };
    assert!(files(&events.borrow()).is_empty());
    let drawn = chat.bounds(cx, format!("agent-reply-{}", replies[1].0));
    chat.click(cx, drawn.left() + px(4.), drawn.top() + px(8.));
    let opened = files(&events.borrow());
    assert!(
        matches!(&opened[..], [path] if path.ends_with("out/plot.png")),
        "{opened:?}"
    );
    let last = cx.opened_url();
    assert!(last.is_some_and(|url| url.ends_with("reviewed.png")));
    assert_eq!(chat.asked(), Vec::<String>::new());
}

/// A reply that comes in pieces, cut inside a picture's address, asks for nothing on the way, and
/// its picture is a link once it is whole.
#[cfg(unix)]
#[gpui_kit::test]
fn a_picture_that_comes_in_pieces(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, Step};
    let pieces = [
        "![the ",
        "plan](https://pictures.exa",
        "mple/plan.png) is new.",
        "\n\nSee ![",
        "the old one][old].\n\n[old]: https://pictures.example/old.png",
    ];
    let chat = chat(cx, |dir| {
        let event =
            |event: Value| Step::Say(json!({"type": "stream_event", "event": event}).to_string());
        let mut steps = vec![
            Step::Read,
            fake::initialized(),
            fake::session_started("pictures"),
            Step::Read,
            event(json!({"type": "message_start", "message": {"id": "m1"}})),
            event(json!({"type": "content_block_start", "index": 0,
                "content_block": {"type": "text", "text": ""}})),
        ];
        for (at, piece) in pieces.iter().enumerate() {
            steps.push(event(json!({"type": "content_block_delta", "index": 0,
                "delta": {"type": "text_delta", "text": piece}})));
            steps.push(Step::Wait(format!("piece-{at}")));
        }
        let program = fake::write(dir, &steps).expect("the stand-in");
        program.display().to_string()
    });
    cx.update(|cx| chat.view.update(cx, |view, cx| view.send("Draw it", cx)));
    for at in 0..pieces.len() {
        let so_far = pieces[..=at].concat();
        let started = std::time::Instant::now();
        while !cx.update(|cx| {
            chat.view.update(cx, |view, cx| {
                view.pump(cx);
                view.session().thread().entries().iter().any(
                    |entry| matches!(&entry.kind, EntryKind::Text { text, .. } if *text == so_far),
                )
            })
        }) {
            assert!(
                started.elapsed() < glint_platform::timing::HANG_GUARD,
                "{so_far:?} never came"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.run_until_parked();
        }
        settle(cx, chat.window);
        assert_eq!(chat.asked(), Vec::<String>::new(), "{so_far:?}");
        fake::open_gate(chat.dir.path(), &format!("piece-{at}")).expect("the gate");
    }
    let reply = chat.entries(cx, is_reply)[0];
    chat.click_reply(cx, reply);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://pictures.example/plan.png")
    );
}

/// A picture Codex made is drawn under its step, small and never larger than it is; a click opens
/// its file, where it has one; bytes that are no picture say so.
#[cfg(unix)]
#[gpui_kit::test]
fn a_picture_codex_made(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, codex as server};
    let png = |width: u32, height: u32| {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(width, height, image::Rgba([200, 80, 20, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("a picture");
        bytes.into_inner()
    };
    let chat = chat(cx, |_| NO_AGENT.into());
    let file = |name: &str, bytes: &[u8]| {
        let path = chat.dir.path().join("out").join(name);
        std::fs::write(&path, bytes).expect("a file");
        path.display().to_string()
    };
    let data = |bytes: &[u8]| glint_agent::attachment::base64(bytes);
    let nothing = chat.dir.path().join("out/gone.png").display().to_string();
    // What Codex tells of each, and what is drawn: its size, and whether a click opens it.
    let wide = file("wide.png", &png(1024, 512));
    let cases = [
        ("wide", json!({"savedPath": wide}), Some((320., 160.)), true),
        (
            "tall",
            json!({"savedPath": file("tall.png", &png(100, 640))}),
            Some((50., 320.)),
            true,
        ),
        (
            "small",
            json!({"savedPath": file("small.png", &png(40, 20))}),
            Some((40., 20.)),
            true,
        ),
        (
            "bytes",
            json!({"savedPath": nothing, "result": data(&png(640, 640))}),
            Some((320., 320.)),
            false,
        ),
        (
            "no picture",
            json!({"savedPath": file("words.png", b"not a picture")}),
            None,
            false,
        ),
        ("no bytes", json!({"result": "%%%"}), None, false),
        (
            "cut",
            json!({"result": data(&png(64, 64)[..40])}),
            None,
            false,
        ),
    ];
    let mut steps = server::handshake(true);
    steps.push(server::request_of("thread/start"));
    steps.push(server::answer_last(
        r#"{"thread":{"id":"th-1"},"model":"gpt-6-luna","modelProvider":"openai"}"#,
    ));
    for (at, (name, told, ..)) in cases.iter().enumerate() {
        let id = format!("turn-{at}");
        let mut item = json!({"type": "imageGeneration", "id": format!("picture-{at}"),
            "status": "completed", "revisedPrompt": name, "failure": null, "result": ""});
        for (key, value) in told.as_object().expect("an object") {
            item[key] = value.clone();
        }
        steps.extend(server::next_turn(&id));
        steps.push(server::item("completed", &item.to_string()));
        steps.extend(server::turn_ended(&id));
    }
    steps.push(fake::Step::Read);
    let program = fake::write(&chat.dir.path().join("bin"), &steps).expect("the stand-in");
    let program = program.display().to_string();
    common::with_window(cx, chat.window, &chat.view, move |view, window, cx| {
        view.set_codex_program(&program, window, cx);
        view.set_agent(Agent::Codex, window, cx);
    });
    let events = record::<AgentView, AgentEvent>(cx, &chat.view);
    let is_tool = |kind: &EntryKind| matches!(kind, EntryKind::Tool(_));
    for (at, (name, _, size, opens)) in cases.iter().enumerate() {
        cx.update(|cx| chat.view.update(cx, |view, cx| view.send(name, cx)));
        let started = std::time::Instant::now();
        let drawn = loop {
            cx.run_until_parked();
            cx.update(|cx| chat.view.update(cx, |view, cx| view.pump(cx)));
            settle(cx, chat.window);
            let id = chat.entries(cx, is_tool).get(at).copied();
            let mut window = VisualTestContext::from_window(chat.window, cx);
            let mut bounds = |what: &str| {
                let id = id?;
                window.debug_bounds(format!("agent-{what}-{}", id.0).leak())
            };
            let picture = bounds("picture");
            let broken = bounds("picture-broken").is_some();
            // The step is drawn before its turn ends, and the stand-in takes one message a turn:
            // the next one must not go into this turn.
            let running = cx.update(|cx| chat.view.read(cx).session().thread().is_running());
            if (picture.is_some() || broken) && !running {
                break picture;
            }
            assert!(
                started.elapsed() < glint_platform::timing::HANG_GUARD,
                "{name}: nothing is drawn"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let drawn_size =
            drawn.map(|drawn| (f32::from(drawn.size.width), f32::from(drawn.size.height)));
        assert_eq!(drawn_size, *size, "{name}");
        events.borrow_mut().clear();
        if let Some(drawn) = drawn {
            chat.click(cx, drawn.left() + px(4.), drawn.top() + px(4.));
        }
        let opened = events
            .borrow()
            .iter()
            .filter(|event| matches!(event, AgentEvent::OpenFile { path, .. } if path.is_file()))
            .count();
        assert_eq!(opened, usize::from(*opens), "{name}: what a click opens");
    }
    assert_eq!(chat.asked(), Vec::<String>::new());
}

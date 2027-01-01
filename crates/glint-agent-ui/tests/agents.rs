//! The chat with the agents a person added: a blank chat's cards, what an agent lacks, its
//! download, signing in, its modes, Past Chats and chats that come back after a restart.
//!
//! The stand-in agents are shell scripts, so the tests that talk to one run on
//! macOS and Linux. The registry is a copy kept on disk, read just now, so
//! nothing asks the network; downloads come from a server on 127.0.0.1.

use crate::common;

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use common::{frame, open, record, until};
use glint_agent::Agent;
use glint_agent::acp::launch::{self, Missing, ServerEntry};
use glint_agent::acp::prepare::Folders;
use glint_agent::history::SessionSummary;
use glint_agent::registry;
use glint_agent::thread::EntryKind;
use glint_agent_ui::agent::chat_search;
use glint_agent_ui::agent::preview::{
    self, ChipTone, DevServer, PreviewMenu, PreviewRequest, PreviewRow, ServerState, setup_message,
};
use glint_agent_ui::agent::worktree::MenuRow;
use glint_agent_ui::agent::{
    AcpSignInState, AgentEvent, AgentView, CardText, FolderChats, Place as WorksIn, WorktreeOptions,
};
use glint_l10n::Locale;
use glint_platform::timing::HANG_GUARD;
use glint_tools::agents::{self, AgentInfo, Agents};
use glint_tools::test_support::{at_row, git, git_options, init_repo, write};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext, px,
};
use serde_json::{Value, json};

/// A registry address that is never asked: the copy kept is fresh.
const REGISTRY: &str = "http://127.0.0.1:9/registry.json";

/// A folder of the test's own: the project, and Glint's folders for agents.
struct Place {
    root: PathBuf,
    folders: Folders,
}

fn place(name: &str) -> Place {
    let root = glint_platform::temp::run_dir(&format!("glint-agents-{name}"));
    std::fs::remove_dir_all(&root).ok();
    std::fs::create_dir_all(&root).expect("the test's folder");
    let folders = Folders {
        cache: root.join("cache").join("agents"),
        state: root.join("state").join("agents"),
    };
    Place { root, folders }
}

impl Place {
    /// Keeps `entries` (the registry's agents, as JSON) as the registry's
    /// copy, read just now.
    fn keep_registry(&self, entries: &[String]) {
        std::fs::create_dir_all(&self.folders.cache).expect("the cache");
        std::fs::write(
            self.folders.cache.join("registry.json"),
            format!(
                r#"{{"version":"1.0.0","agents":[{}],"extensions":[]}}"#,
                entries.join(",")
            ),
        )
        .expect("the registry's copy");
    }
}

/// A registry entry with `distribution` (JSON).
fn entry(id: &str, name: &str, distribution: &str) -> String {
    format!(
        r#"{{"id":"{id}","name":"{name}","version":"1.0.0","description":"A stand-in","authors":["Tests"],"license":"MIT","website":"https://example.com/{id}","distribution":{distribution}}}"#
    )
}

/// A build for this system from `archive`, run as `./agent acp`.
fn build_here(archive: &str) -> String {
    let key = registry::this_system().expect("a system the registry names");
    format!(r#"{{"binary":{{"{key}":{{"archive":"{archive}","cmd":"./agent","args":["acp"]}}}}}}"#)
}

/// An agent the person added: by its own program (`command`), or as the
/// registry says (`None`).
fn added(id: &str, name: &str, command: Option<&Path>) -> AgentInfo {
    AgentInfo::added(
        Agent::added(id, name),
        None,
        agents::monogram(name),
        ServerEntry {
            name: Some(name.into()),
            command: command.map(|path| path.display().to_string()),
            ..ServerEntry::default()
        },
    )
}

/// A blank chat in `place`, with `added` after Glint's own three.
fn open_chat(
    cx: &mut TestAppContext,
    place: &Place,
    added: Vec<AgentInfo>,
) -> (AnyWindowHandle, Entity<AgentView>) {
    cx.executor().allow_parking();
    let (root, folders) = (place.root.clone(), place.folders.clone());
    open(cx, move |window, cx| {
        agents::set_agents(
            Agents {
                added,
                folders: Some(folders),
                registry: REGISTRY.into(),
                profiles: Vec::new(),
            },
            cx,
        );
        AgentView::new(Some(root), "", window, cx)
    })
}

/// Picks `agent` for the chat, as its card does.
fn pick(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AgentView>, agent: Agent) {
    common::with_window(cx, window, view, |view, window, cx| {
        view.set_agent(agent, window, cx)
    });
    frame(cx, window);
}

/// Sends `text`, as Enter in the field does.
fn send(cx: &mut TestAppContext, view: &Entity<AgentView>, text: &str) {
    cx.update(|cx| view.update(cx, |view, cx| view.send(text, cx)));
}

/// Whether the agent's reply says `text`.
fn says(view: &AgentView, text: &str) -> bool {
    let entries = view.session().thread().entries();
    let said =
        |kind: &EntryKind| matches!(kind, EntryKind::Text { text: reply, .. } if reply == text);
    entries.iter().any(|entry| said(&entry.kind))
}

/// What the card about the chat's added agent says now.
fn card(cx: &mut TestAppContext, view: &Entity<AgentView>) -> Option<CardText> {
    cx.update(|cx| view.read(cx).ready_card().cloned())
}

/// Clicks the button `id`.
fn click_id(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    cx.update_window(window, |_, window, cx| window.click(id, cx))
        .expect("the window");
}

/// Clicks the element drawn as `selector`.
fn click(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &'static str) {
    let mut visual = VisualTestContext::from_window(window, cx);
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    visual.simulate_click(bounds.center(), Modifiers::none());
}

/// A gate a server's thread waits at until the test opens it: a download held open
/// for as long as the test needs to see it, where a pause between chunks is a window
/// a busy machine misses.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    /// Opens the gate, for good.
    fn open(&self) {
        let (open, opened) = &*self.0;
        *open.lock().unwrap_or_else(PoisonError::into_inner) = true;
        opened.notify_all();
    }

    /// Waits until the gate is open.
    fn wait(&self) {
        let (open, opened) = &*self.0;
        let mut is_open = open.lock().unwrap_or_else(PoisonError::into_inner);
        while !*is_open {
            is_open = opened.wait(is_open).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// A server on 127.0.0.1 that answers every request with `body`, a chunk of
/// 16 KiB every `pace`, and counts the requests.
struct Server {
    address: String,
    /// The GET requests: a download (a HEAD asking the size is not one).
    asked: Arc<AtomicUsize>,
    /// Holds every answer before its last chunk until it opens ([`serve_held`]).
    hold: Option<Gate>,
}

impl Server {
    /// Lets the held answers finish ([`serve_held`]).
    fn release(&self) {
        if let Some(hold) = &self.hold {
            hold.open();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.release();
    }
}

fn serve(body: Vec<u8>, pace: Duration) -> Server {
    serve_with(200, body, pace, None)
}

/// A server whose downloads stay unfinished until the test calls
/// [`Server::release`]: every answer stops before its last chunk.
fn serve_held(body: Vec<u8>) -> Server {
    serve_with(200, body, Duration::ZERO, Some(Gate::default()))
}

/// [`serve`], answering with `status`, holding each answer at `hold`.
fn serve_with(status: u16, body: Vec<u8>, pace: Duration, hold: Option<Gate>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let held = hold.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let (body, counted, held) = (body.clone(), counted.clone(), held.clone());
            std::thread::spawn(move || {
                let mut request = [0u8; 4096];
                let read = stream.read(&mut request).unwrap_or(0);
                let head = request[..read].starts_with(b"HEAD ");
                if !head {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .ok();
                if head || status != 200 {
                    return;
                }
                let chunks: Vec<&[u8]> = body.chunks(16 * 1024).collect();
                for (ix, chunk) in chunks.iter().enumerate() {
                    if ix + 1 == chunks.len()
                        && let Some(held) = &held
                    {
                        stream.flush().ok();
                        held.wait();
                    }
                    if stream.write_all(chunk).is_err() {
                        return;
                    }
                    std::thread::sleep(pace);
                }
            });
        }
    });
    Server {
        address,
        asked,
        hold,
    }
}

// ----- the stand-in agents -----

/// `initialize`'s answer: sessions loaded and listed, no sign-in method.
const LISTS: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true},"sessionCapabilities":{"list":{}}},"authMethods":[]}"#;

/// `initialize`'s answer of an agent that neither lists nor loads.
const QUIET: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":false,"promptCapabilities":{}},"authMethods":[]}"#;

/// A turn: a reply, then its end.
const TURN: (&str, &[&str], &str) = (
    "session/prompt",
    &[r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hello."}}"#],
    r#"{"stopReason":"end_turn"}"#,
);

/// A stand-in ACP agent in `dir`: `initialize` is answered with `init`, each
/// method of `answers` with its `session/update`s, then its result (written
/// `{"error": …}`: that error). With `gated`, `session/new` is refused for
/// want of a sign-in until `dir/signed-in` exists; `authenticate` creates it.
/// What it read goes to `dir/received`, a line each.
#[cfg(unix)]
fn stand_in(dir: &Path, init: &str, answers: &[(&str, &[&str], &str)], gated: bool) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).expect("the agent's folder");
    std::fs::remove_file(dir.join("received")).ok();
    std::fs::remove_file(dir.join("signed-in")).ok();
    std::fs::write(dir.join("init.json"), init).expect("init");
    let mut cases = String::new();
    for (index, (method, updates, result)) in answers.iter().enumerate() {
        let replay: String = updates
            .iter()
            .map(|update| {
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"s-1\",\"update\":{update}}}}}\n"
                )
            })
            .collect();
        std::fs::write(dir.join(format!("updates-{index}")), replay).expect("updates");
        let tail = match result.strip_prefix('{') {
            Some(rest) if result.starts_with(r#"{"error""#) => rest.to_string(),
            _ => format!("\"result\":{result}}}"),
        };
        std::fs::write(dir.join(format!("answer-{index}")), tail).expect("answer");
        let answer = format!(
            "cat \"$dir/updates-{index}\"; printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,' \"$id\"; cat \"$dir/answer-{index}\"; printf '\\n'"
        );
        let answer = if *method == "session/new" && gated {
            format!(
                "if [ -f \"$dir/signed-in\" ]; then {answer}; else printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"error\":{{\"code\":-32000,\"message\":\"Authentication required\"}}}}\\n' \"$id\"; fi"
            )
        } else {
            answer
        };
        cases.push_str(&format!("    *'\"method\":\"{method}\"'*) {answer} ;;\n"));
    }
    let script = format!(
        "#!/bin/sh\ndir='{dir}'\nwhile IFS= read -r line; do\n  printf '%s\\n' \"$line\" >> \"$dir/received\"\n  id=$(printf '%s' \"$line\" | sed -n 's/.*\"id\":\\([0-9][0-9]*\\).*/\\1/p')\n  [ -z \"$id\" ] && continue\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":' \"$id\"; cat \"$dir/init.json\"; printf '}}\\n' ;;\n{cases}    *'\"method\":\"authenticate\"'*) : > \"$dir/signed-in\"; printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n    *) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"error\":{{\"code\":-32601,\"message\":\"not scripted\"}}}}\\n' \"$id\" ;;\n  esac\ndone\n",
        dir = dir.display(),
    );
    let path = dir.join("agent");
    std::fs::write(&path, script).expect("the script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("executable");
    path
}

/// The methods the stand-in in `dir` was asked, in order.
fn asked(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("received"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|message| message["method"].as_str().map(str::to_string))
        .collect()
}

// ----- the cards of a blank chat -----

/// A blank chat shows a card for each agent in the list's order, three in a
/// row, then Add Agent; an added agent's card picks it, and its model select
/// picks it and opens its models in one click.
#[gpui_kit::test]
fn a_card_for_every_agent(cx: &mut TestAppContext) {
    let place = place("cards");
    // A program that is there on every system: the test itself.
    let program = std::env::current_exe().expect("the test's program");
    let gemini = added("gemini", "Gemini CLI", Some(&program));
    let mine = added("my-agent", "My Agent", Some(&program));
    let (window, view) = open_chat(cx, &place, vec![gemini.clone(), mine.clone()]);
    until(
        cx,
        window,
        &view,
        "the added agents looked at",
        |view, _| view.card_label(gemini.agent).is_none() && view.card_label(mine.agent).is_none(),
    );
    assert!(cx.update(|cx| view.read(cx).shows_agent_cards()));
    let mut visual = VisualTestContext::from_window(window, cx);
    let bounds: Vec<_> = [
        "agent-card-claude",
        "agent-card-codex",
        "agent-card-cursor",
        "agent-card-gemini",
        "agent-card-my-agent",
        "agent-card-add",
    ]
    .into_iter()
    .map(|card| {
        visual
            .debug_bounds(card)
            .unwrap_or_else(|| panic!("{card}"))
    })
    .collect();
    // Three in a row, in the list's order, Add Agent last.
    assert!(bounds[0].origin.x < bounds[1].origin.x && bounds[1].origin.x < bounds[2].origin.x);
    assert_eq!(bounds[0].origin.y, bounds[2].origin.y);
    assert!(
        bounds[3].origin.y > bounds[0].origin.y,
        "Gemini CLI starts the second row"
    );
    assert_eq!(bounds[3].origin.y, bounds[5].origin.y);
    assert!(bounds[4].origin.x < bounds[5].origin.x);

    click(cx, window, "agent-card-gemini");
    frame(cx, window);
    assert_eq!(cx.update(|cx| view.read(cx).agent()), gemini.agent);

    // My Agent's model select: one click makes it the chat's.
    click(cx, window, "agent-card-model-my-agent");
    frame(cx, window);
    assert_eq!(cx.update(|cx| view.read(cx).agent()), mine.agent);
    // …and its models are open.
    let open = VisualTestContext::from_window(window, cx).debug_bounds("agent-model-menu-default");
    assert!(open.is_some(), "its model menu");

    // Add Agent asks the host for the registry's tab.
    let events = record::<AgentView, AgentEvent>(cx, &view);
    click(cx, window, "agent-card-add");
    assert_eq!(events.borrow().as_slice(), [AgentEvent::AddAgent]);
}

/// A card says what its agent lacks, in place of its model: its program,
/// a build not downloaded, no build for this system; an agent the registry
/// does not list has its card's own words (below the field).
#[gpui_kit::test]
fn what_is_missing_on_the_card(cx: &mut TestAppContext) {
    let place = place("lacking");
    let server = serve(b"never asked".to_vec(), Duration::ZERO);
    let elsewhere = if registry::this_system() == Some("windows-x86_64") {
        "linux-x86_64"
    } else {
        "windows-x86_64"
    };
    place.keep_registry(&[
        entry("built", "Built", &build_here(&format!("{}/agent", server.address))),
        entry(
            "elsewhere",
            "Elsewhere",
            &format!(
                r#"{{"binary":{{"{elsewhere}":{{"archive":"https://example.com/a.zip","cmd":"./a"}}}}}}"#
            ),
        ),
    ]);
    let lost = added(
        "lost",
        "Lost",
        Some(Path::new("/nowhere/agent-that-is-not-there")),
    );
    let built = added("built", "Built", None);
    let elsewhere = added("elsewhere", "Elsewhere", None);
    let nobody = added("nobody", "Nobody", None);
    let (window, view) = open_chat(
        cx,
        &place,
        vec![
            lost.clone(),
            built.clone(),
            elsewhere.clone(),
            nobody.clone(),
        ],
    );
    until(cx, window, &view, "what each lacks", |view, _| {
        view.card_label(lost.agent).is_some()
            && view.card_label(built.agent).is_some()
            && view.card_label(elsewhere.agent).is_some()
    });
    cx.update(|cx| {
        let view = view.read(cx);
        assert_eq!(view.card_label(lost.agent), Some("Not installed"));
        assert_eq!(view.card_label(built.agent), Some("Not downloaded"));
        assert_eq!(
            view.card_label(elsewhere.agent),
            Some("No build for this system")
        );
        assert_eq!(view.card_label(nobody.agent), None);
    });
    assert_eq!(
        server.asked.load(Ordering::SeqCst),
        0,
        "a card downloads nothing"
    );

    // Picked, the agent the registry does not list says so above the field.
    pick(cx, window, &view, nobody.agent);
    until(cx, window, &view, "Nobody's card", |view, _| {
        view.ready_card().is_some()
    });
    let said = card(cx, &view).expect("a card");
    assert_eq!(said.title, "Nobody is not in the ACP registry");
    assert!(said.says("glint.agent.servers.nobody"), "{said:?}");
}

// ----- the cards for what is missing -----

/// The cards for what an agent lacks: what each says, its buttons, and what a click does. One that
/// is there now, looked for again, needs no card.
#[gpui_kit::test]
fn the_cards_for_what_is_missing(cx: &mut TestAppContext) {
    let place = place("missing-cards");
    let agent = added("gemini", "Gemini CLI", Some(Path::new("/nowhere/gemini")));
    let (window, view) = open_chat(cx, &place, vec![agent.clone()]);
    pick(cx, window, &view, agent.agent);
    until(cx, window, &view, "its program not found", |view, _| {
        matches!(view.lacks(), Some(Missing::Program { .. }))
    });
    let said = card(cx, &view).expect("the program's card");
    assert_eq!(said.title, "Install Gemini CLI");
    assert_eq!(
        said.lines,
        ["\"/nowhere/gemini\" (glint.agent.servers.gemini.command) was not found."]
    );
    assert_eq!(said.buttons, ["Check Again"]);

    let runs = |cx: &mut TestAppContext, command: Option<&Path>, registry: &str| {
        let list = Agents {
            added: vec![added("gemini", "Gemini CLI", command)],
            folders: Some(place.folders.clone()),
            registry: registry.into(),
            profiles: Vec::new(),
        };
        cx.update(|cx| agents::set_agents(list, cx));
    };
    // An agent of the registry, which is switched off: nothing to try again.
    runs(cx, None, "");
    click(cx, window, "agent-ready-button-Check Again");
    until(cx, window, &view, "the registry is off", |view, _| {
        matches!(view.lacks(), Some(Missing::Registry))
    });
    let said = card(cx, &view).expect("the registry's card");
    assert_eq!(said.title, "The ACP registry");
    assert_eq!(
        said.lines,
        ["The ACP registry is off (glint.agent.registry)."]
    );
    assert!(said.buttons.is_empty(), "{said:?}");
    // Installed meanwhile. (A program that is there on every system: the test itself.)
    let installed = std::env::current_exe().expect("the test's program");
    runs(cx, Some(&installed), REGISTRY);
    cx.update(|cx| view.update(cx, |view, cx| view.check_again(cx)));
    until(cx, window, &view, "found", |view, _| {
        view.lacks().is_none() && view.session().can_start()
    });

    let events = record::<AgentView, AgentEvent>(cx, &view);
    let uv = launch::uv_install_command(glint_theme::Platform::Mac);
    let page = "https://example.com/gemini";
    let website = Some(page.to_string());
    let package = |name: &str| registry::Origin::Npm(name.into());
    // What is missing; the card's title, lines and buttons; a button and the page it opens.
    #[rustfmt::skip]
    let cards = [
        (
            Missing::Node, "Install Node.js",
            vec!["Gemini CLI runs through npx, which comes with Node.js. Node.js is not installed on this Mac."],
            vec!["Install Guide", "Check Again"], Some(("agent-ready-button-Install Guide", launch::NODE_GUIDE)),
        ),
        (
            Missing::Uv, "Install uv",
            vec!["Gemini CLI runs through uvx, which comes with uv. uv is not installed on this Mac.", uv],
            vec!["Install Guide", "Run in Terminal", "Check Again"], Some(("agent-ready-button-Install Guide", launch::UV_GUIDE)),
        ),
        (
            Missing::NoBuild { system: Some("Windows on x86-64".into()), website: website.clone() },
            "Gemini CLI has no build for Windows on x86-64",
            vec!["The ACP registry lists no build of Gemini CLI for this Mac."],
            vec!["Website"], Some(("agent-ready-button-Website", page)),
        ),
        (
            Missing::Unpackable { format: "7z", website }, "Gemini CLI cannot be unpacked",
            vec!["Glint cannot unpack .7z archives yet."],
            vec!["Website"], Some(("agent-ready-button-Website", page)),
        ),
        (
            Missing::Registry, "The ACP registry",
            vec!["Glint could not read the ACP registry: no copy of it was read yet."],
            vec!["Try Again"], None,
        ),
        (
            Missing::Moved(registry::Moved { from: package("@google/gemini"), to: package("@other/gemini") }),
            "Gemini CLI moved",
            vec!["Gemini CLI now comes from npm package @other/gemini in the ACP registry. Add it again to use that."],
            vec![], None,
        ),
    ];
    for (missing, title, lines, buttons, opens) in cards {
        let _row = at_row(title);
        cx.update(|cx| view.update(cx, |view, cx| view.show_lacking(missing, cx)));
        frame(cx, window);
        let said = card(cx, &view).expect("a card");
        assert_eq!(said.title, title);
        assert_eq!(said.lines, lines, "{title}");
        assert_eq!(said.buttons, buttons, "{title}");
        if let Some((button, page)) = opens {
            click(cx, window, button);
            assert_eq!(cx.opened_url().as_deref(), Some(page), "{title}");
        }
        if buttons.contains(&"Run in Terminal") {
            click(cx, window, "agent-ready-button-Run in Terminal");
            let command = uv.to_string();
            assert_eq!(
                events.borrow().as_slice(),
                [AgentEvent::RunInTerminal { command }]
            );
        }
    }

    // A download that fails says why; Try Again downloads again.
    let refusing = serve_with(404, Vec::new(), Duration::ZERO, None);
    let build = registry::Build {
        archive: format!("{}/agent", refusing.address),
        sha256: None,
        cmd: "./agent".into(),
        args: Vec::new(),
        env: Default::default(),
    };
    let missing = Missing::Download {
        version: "1.0.0".into(),
        build: Box::new(build),
    };
    cx.update(|cx| view.update(cx, |view, cx| view.show_lacking(missing, cx)));
    frame(cx, window);
    click(cx, window, "agent-ready-button-Download");
    until(cx, window, &view, "the download failed", |view, _| {
        let card = view.ready_card();
        card.is_some_and(|card| card.id == "agent-ready-failed")
    });
    let said = card(cx, &view).expect("the failed download's card");
    assert_eq!(said.title, "Download Gemini CLI");
    assert_eq!(said.buttons, ["Try Again"]);
    let tried = refusing.asked.load(Ordering::SeqCst);
    click(cx, window, "agent-ready-button-Try Again");
    until(cx, window, &view, "downloaded again", |_, _| {
        refusing.asked.load(Ordering::SeqCst) > tried
    });
}

/// Picking an agent whose build is not there downloads nothing: its card
/// names the file, its size and its host. Download starts it, with its
/// progress and Stop; done, the agent is ready. A message sent starts it too,
/// and goes once the build is there.
#[cfg(unix)]
#[gpui_kit::test]
fn the_download_card(cx: &mut TestAppContext) {
    let place = place("download");
    // The build is a stand-in that takes a turn.
    let program = stand_in(
        &place.root.join("built-agent"),
        LISTS,
        &[("session/new", &[], r#"{"sessionId":"s-1"}"#), TURN],
        false,
    );
    let body = std::fs::read(&program).expect("the stand-in");
    // Downloads stay unfinished until the test has seen them: every answer stops
    // before its last chunk until the server is released.
    let mut padded = body.clone();
    padded.resize(body.len().max(64 * 1024), b'\n');
    let server = serve_held(padded);
    place.keep_registry(&[entry(
        "opencode",
        "OpenCode",
        &build_here(&format!("{}/agent", server.address)),
    )]);
    let agent = added("opencode", "OpenCode", None);
    let (window, view) = open_chat(cx, &place, vec![agent.clone()]);
    pick(cx, window, &view, agent.agent);
    until(cx, window, &view, "the download card", |view, _| {
        matches!(view.lacks(), Some(Missing::Download { .. }))
    });
    let said = card(cx, &view).expect("the download card");
    assert_eq!(said.title, "Download OpenCode");
    // The size as the server gives it (asked, not downloaded).
    until(cx, window, &view, "its size", |view, _| {
        view.ready_card()
            .is_some_and(|card| card.says("agent, 64 KB, from 127.0.0.1."))
    });
    let said = card(cx, &view).expect("the download card");
    assert_eq!(said.buttons, ["Download"]);
    assert_eq!(
        server.asked.load(Ordering::SeqCst),
        0,
        "picking downloads nothing"
    );

    click(cx, window, "agent-ready-button-Download");
    until(cx, window, &view, "downloading", |view, _| {
        view.ready_card()
            .is_some_and(|card| card.id == "agent-ready-download")
    });
    // Its progress, once the server said how much there is.
    until(cx, window, &view, "the progress", |view, _| {
        view.ready_card().is_some_and(|card| card.says(" of 1 MB"))
    });
    let said = card(cx, &view).expect("the progress card");
    assert_eq!(said.title, "Downloading OpenCode 1.0.0");
    assert_eq!(said.buttons, ["Stop"]);
    // Stop leaves the build missing.
    click(cx, window, "agent-ready-button-Stop");
    frame(cx, window);
    assert!(!cx.update(|cx| view.read(cx).is_downloading()));
    // A message sent asks for it again, and says it waits; Stop keeps it.
    cx.update(|cx| view.update(cx, |view, cx| view.send("hi", cx)));
    assert_eq!(
        cx.update(|cx| view.read(cx).waiting_message().map(str::to_string)),
        Some("hi".into())
    );
    until(
        cx,
        window,
        &view,
        "downloading for the message",
        |view, _| {
            view.ready_card().is_some_and(|card| {
                card.id == "agent-ready-download"
                    && card.says("Your message goes once OpenCode is ready.")
            })
        },
    );
    click(cx, window, "agent-ready-button-Stop");
    frame(cx, window);
    assert_eq!(
        cx.update(|cx| view.read(cx).waiting_message().map(str::to_string)),
        Some("hi".into()),
        "Stop keeps the message"
    );
    // Another message waits too; picking another agent puts both back in
    // the field, and picking this one again keeps them there.
    cx.update(|cx| view.update(cx, |view, cx| view.send("and this", cx)));
    pick(cx, window, &view, Agent::Codex);
    assert_eq!(
        cx.update(|cx| view.read(cx).waiting_message().map(str::to_string)),
        None
    );
    assert_eq!(cx.update(|cx| view.read(cx).draft(cx)), "hi\n\nand this");
    pick(cx, window, &view, agent.agent);
    cx.update(|cx| view.update(cx, |view, cx| view.send("hi", cx)));
    server.release();
    until(cx, window, &view, "downloaded and ready", |view, _| {
        view.lacks().is_none() && !view.is_downloading() && view.session().can_start()
    });
    let folder = place.folders.cache.join("opencode").join("1.0.0");
    assert!(
        folder.join("agent").is_file(),
        "the build in its version's folder"
    );
    // The message that waited reaches the agent, and it answers.
    until(
        cx,
        window,
        &view,
        "the waiting message answered",
        |view, _| {
            view.waiting_message().is_none()
            && view.session().thread().entries().iter().any(|entry| {
                matches!(&entry.kind, glint_agent::EntryKind::Text { text, .. } if text == "Hello.")
            })
        },
    );
}

// ----- signing in -----

/// The stand-ins' ways to sign in: one the agent does by itself, one in a terminal.
#[cfg(unix)]
const BROWSER: &str =
    r#"{"id":"google","name":"Log in with Google","description":"Opens the browser"}"#;
#[cfg(unix)]
const TERMINAL: &str = r#"{"id":"terminal","name":"Log in from the terminal","type":"terminal","args":["--login"],"env":{"ACP_INTERACTIVE_LOGIN":"1"}}"#;

/// `initialize`'s answer of an agent that wants a sign-in by one of `methods`.
#[cfg(unix)]
fn signs_in_by(methods: &[&str]) -> String {
    format!(
        r#"{{"protocolVersion":1,"agentCapabilities":{{"loadSession":true,"promptCapabilities":{{}}}},"authMethods":[{}]}}"#,
        methods.join(",")
    )
}

/// The first line of Gemini CLI's sign-in card.
#[cfg(unix)]
const NEEDS_YOU: &str = "Gemini CLI needs you to sign in. Gemini CLI keeps its own sign-in; Glint stores no password or key.";

/// What the sign-in card says, line by line, as drawn now.
#[cfg(unix)]
fn sign_in_card(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AgentView>,
) -> Vec<String> {
    frame(cx, window);
    cx.update(|cx| view.read(cx).sign_in_card().to_vec())
}

/// One chat's sign-in: its card lists each method and what it does, and nothing is sent until a
/// button is pressed. The agent's own method waits for the agent, with Cancel, and says why it was
/// turned down. The other one asks the host for a terminal; one that ends badly says so, one that
/// ends well starts the agent again and sends the message again.
#[cfg(unix)]
#[gpui_kit::test]
fn the_sign_in_card(cx: &mut TestAppContext) {
    let place = place("sign-in");
    let dir = place.root.join("gemini");
    let denied = r#"{"error":{"code":-32000,"message":"Denied by the account"}}"#;
    let answers = [
        ("session/new", &[][..], r#"{"sessionId":"s-1"}"#),
        ("authenticate", &[], denied),
        TURN,
    ];
    let program = stand_in(&dir, &signs_in_by(&[BROWSER, TERMINAL]), &answers, true);
    let agent = added("gemini", "Gemini CLI", Some(&program));
    let (window, view) = open_chat(cx, &place, vec![agent.clone()]);
    pick(cx, window, &view, agent.agent);
    send(cx, &view, "hi");
    until(cx, window, &view, "asked to sign in", |view, _| {
        view.offers_sign_in()
    });
    let state = |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).acp_sign_in_state());
    let methods = [
        NEEDS_YOU,
        "Log in with Google",
        "Opens the browser",
        "Log in from the terminal",
        "In the terminal: agent --login",
        "It sets ACP_INTERACTIVE_LOGIN.",
    ];
    assert_eq!(sign_in_card(cx, window, &view), methods);
    assert_eq!(asked(&dir), ["initialize", "session/new"], "nothing yet");
    // Two methods: neither is the primary button.
    let primary = VisualTestContext::from_window(window, cx).debug_bounds("agent-sign-in-primary");
    assert!(primary.is_none());

    // The agent's own method, given up: what the agent says after that is nobody's.
    click_id(cx, window, "agent-sign-in-0");
    assert_eq!(state(cx), AcpSignInState::Waiting);
    let waits = [NEEDS_YOU, "Waiting for Gemini CLI…"];
    assert_eq!(sign_in_card(cx, window, &view), waits);
    click_id(cx, window, "agent-sign-in-cancel");
    until(cx, window, &view, "the agent's answer", |view, _| {
        view.session().sign_in_failure().is_some()
    });
    assert_eq!(state(cx), AcpSignInState::Methods);
    assert_eq!(sign_in_card(cx, window, &view), methods);
    // Turned down: why, in the agent's words, with the methods again.
    click_id(cx, window, "agent-sign-in-0");
    until(cx, window, &view, "turned down", |view, _| {
        view.acp_sign_in_state() != AcpSignInState::Waiting
    });
    let why = "Gemini CLI did not sign you in: Denied by the account";
    assert_eq!(state(cx), AcpSignInState::Failed(why.into()));
    let mut lines = methods.to_vec();
    lines.insert(1, why);
    assert_eq!(sign_in_card(cx, window, &view), lines);

    // In a terminal: the host runs the agent with the method's arguments and variables.
    let events = record::<AgentView, AgentEvent>(cx, &view);
    click_id(cx, window, "agent-sign-in-1");
    assert_eq!(
        state(cx),
        AcpSignInState::InTerminal("agent --login".into())
    );
    let finish = "Finish signing in in the terminal";
    assert_eq!(
        sign_in_card(cx, window, &view),
        [NEEDS_YOU, finish, "It sets ACP_INTERACTIVE_LOGIN."]
    );
    assert_eq!(
        events.borrow().as_slice(),
        [AgentEvent::SignInInTerminal {
            title: "Sign in · Gemini CLI".into(),
            program,
            args: vec!["--login".into()],
            env: vec![("ACP_INTERACTIVE_LOGIN".into(), "1".into())],
            cwd: place.root.clone(),
        }]
    );
    let ends = |cx: &mut TestAppContext, code: i32| {
        cx.update(|cx| view.update(cx, |view, cx| view.terminal_sign_in_ended(Some(code), cx)));
    };
    ends(cx, 1);
    let why = "The sign-in did not finish (exit code 1).";
    assert_eq!(state(cx), AcpSignInState::Failed(why.into()));
    frame(cx, window);
    click_id(cx, window, "agent-sign-in-1");
    // What the terminal does: the agent keeps its new sign-in.
    std::fs::write(dir.join("signed-in"), "").expect("signed in");
    ends(cx, 0);
    until(cx, window, &view, "the message sent again", |view, _| {
        says(view, "Hello.") && !view.session().thread().is_running()
    });
    #[rustfmt::skip]
    let all = ["initialize", "session/new", "authenticate", "authenticate", "initialize", "session/new", "session/prompt"];
    assert_eq!(asked(&dir), all, "started again, the message sent once");
}

/// A blank chat keeps its mode through agents that lack it: each runs the nearest it has, and the
/// one that has the mode gets it back, also in a chat made after this one or after a restart. A
/// mode set meanwhile is the chat's from then on.
#[gpui_kit::test]
fn a_mode_comes_back_with_the_agent_that_has_it(cx: &mut TestAppContext) {
    use glint_agent::PermissionMode::{self, AcceptEdits, Ask, Auto, Plan};
    let place = place("mode-kept");
    let gemini = added("gemini", "Gemini CLI", None);
    let (window, view) = open_chat(cx, &place, vec![gemini.clone()]);
    let set = |cx: &mut TestAppContext, mode: PermissionMode| {
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                let offered = PermissionMode::offered(view.agent());
                let index = offered.iter().position(|offered| *offered == mode);
                view.pick_mode(index.expect("offered"), cx)
            })
        });
    };
    let runs = |cx: &mut TestAppContext, agent: Agent| {
        pick(cx, window, &view, agent);
        cx.update(|cx| view.read(cx).session().mode())
    };

    set(cx, Auto);
    let with = [Agent::Codex, Agent::Cursor, gemini.agent, Agent::Claude];
    assert_eq!(
        with.map(|agent| runs(cx, agent)),
        [AcceptEdits, Ask, Ask, Auto]
    );
    assert_eq!(runs(cx, Agent::Codex), AcceptEdits);
    let (preferences, state) = cx.update(|cx| {
        let view = view.read(cx);
        (view.preferences(), view.saved_state())
    });
    for how in ["made after it", "after a restart"] {
        let (window, next) = open_chat(cx, &place, Vec::new());
        cx.update(|cx| {
            next.update(cx, |next, cx| match how {
                "made after it" => next.set_preferences(&preferences, cx),
                _ => next.restore_state(&state, cx),
            })
        });
        let mode = |cx: &mut TestAppContext| {
            cx.update(|cx| (next.read(cx).agent(), next.read(cx).session().mode()))
        };
        assert_eq!(mode(cx), (Agent::Codex, AcceptEdits), "{how}");
        pick(cx, window, &next, Agent::Claude);
        assert_eq!(mode(cx), (Agent::Claude, Auto), "{how}");
    }

    set(cx, Plan);
    assert_eq!(runs(cx, Agent::Claude), Plan, "picked in Codex");
    set(cx, Auto);
    assert_eq!(runs(cx, Agent::Cursor), Ask);
    cx.update(|cx| view.update(cx, |view, cx| view.ask_before_acting(cx)));
    assert_eq!(runs(cx, Agent::Claude), Ask, "a fixer chat's");
}

/// A terminal sign-in through a batch file (`npx.cmd` on Windows) is shown to copy, with the
/// variables to set first, and never run; Check Again starts the agent again and sends the message
/// again. An agent's one method is the card's primary button.
#[cfg(unix)]
#[gpui_kit::test]
fn a_batch_file_sign_in_is_shown_to_copy(cx: &mut TestAppContext) {
    let place = place("batch-sign-in");
    let dir = place.root.join("gemini");
    let answers = [("session/new", &[][..], r#"{"sessionId":"s-1"}"#), TURN];
    let script = stand_in(&dir, &signs_in_by(&[TERMINAL]), &answers, true);
    // A batch file by its name, as Windows runs npx: the same stand-in.
    let program = dir.join("agent.cmd");
    std::fs::rename(&script, &program).expect("agent.cmd");
    let agent = added("gemini", "Gemini CLI", Some(&program));
    let (window, view) = open_chat(cx, &place, vec![agent.clone()]);
    pick(cx, window, &view, agent.agent);
    send(cx, &view, "Run the tests");
    until(cx, window, &view, "asked to sign in", |view, _| {
        view.offers_sign_in()
    });
    let events = record::<AgentView, AgentEvent>(cx, &view);
    click(cx, window, "agent-sign-in-primary");
    let command = "agent.cmd --login";
    assert_eq!(
        cx.update(|cx| view.read(cx).acp_sign_in_state()),
        AcpSignInState::ByHand(command.into())
    );
    let run = "Run this in a terminal, then Check Again.";
    let set = "Set ACP_INTERACTIVE_LOGIN=1 in that terminal first.";
    assert_eq!(
        sign_in_card(cx, window, &view),
        [NEEDS_YOU, run, set, command]
    );
    assert!(events.borrow().is_empty(), "not run");
    // What the person runs by hand; then Check Again.
    std::fs::write(dir.join("signed-in"), "").expect("signed in");
    click(cx, window, "agent-sign-in-check");
    until(cx, window, &view, "the message sent again", |view, _| {
        says(view, "Hello.")
    });
}

// ----- the menus -----

/// The mode and model menus of an added agent: its modes, efforts and Fast mode by its own names,
/// each as the agent has it now, which may not be what was picked, and Run everything last. One
/// without them has Default and Run everything alone.
#[cfg(unix)]
#[gpui_kit::test]
fn the_menus_of_an_acp_agent(cx: &mut TestAppContext) {
    let place = place("menus");
    let modes = r#"{"currentModeId":"default","availableModes":[{"id":"default","name":"Default","description":"Asks before edits"},{"id":"yolo","name":"YOLO","description":"Never asks"}]}"#;
    let options = |effort: &str| {
        format!(
            r#""configOptions":[{{"id":"effort","name":"Thinking","category":"thought_level","type":"select","currentValue":"{effort}","options":[{{"value":"minimal","name":"Minimal"}},{{"value":"deep","name":"Deep"}}]}},{{"id":"fast","name":"Fast","category":"speed","type":"boolean","currentValue":false}}]"#
        )
    };
    let session = format!(
        r#"{{"sessionId":"s-1","modes":{modes},{}}}"#,
        options("deep")
    );
    // The agent switches both by itself while it works.
    let effort = format!(
        r#"{{"sessionUpdate":"config_option_update",{}}}"#,
        options("minimal")
    );
    let mode = r#"{"sessionUpdate":"current_mode_update","currentModeId":"yolo"}"#;
    let dir = place.root.join("gemini");
    let gemini = [
        ("session/new", &[][..], session.as_str()),
        (TURN.0, &[TURN.1[0], mode, &effort], TURN.2),
        ("session/set_mode", &[], "{}"),
        ("session/set_config_option", &[], "{}"),
    ];
    let gemini = stand_in(&dir, LISTS, &gemini, false);
    let plain = [("session/new", &[][..], r#"{"sessionId":"s-1"}"#), TURN];
    let plain = stand_in(&place.root.join("plain"), LISTS, &plain, false);
    let gemini = added("gemini", "Gemini CLI", Some(&gemini));
    let plain = added("plain", "Plain", Some(&plain));
    let (window, view) = open_chat(cx, &place, vec![gemini.clone(), plain.clone()]);

    // A turn with `agent`, with an effort and Fast mode picked before it: whether the model
    // button shows them, then what the menus offer and which effort is chosen.
    let turn_with = |cx: &mut TestAppContext, agent: Agent| {
        let marks = |cx: &mut TestAppContext| {
            let mut cx = VisualTestContext::from_window(window, cx);
            ["agent-model-effort", "agent-model-fast"].map(|mark| cx.debug_bounds(mark).is_some())
        };
        pick(cx, window, &view, agent);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.set_effort(Some("deep"), cx);
                view.set_fast(true, cx);
            })
        });
        cx.run_until_parked();
        assert_eq!(marks(cx), [true, true], "as picked");
        send(cx, &view, "hi");
        until(cx, window, &view, "the turn", |view, _| {
            says(view, "Hello.") && !view.session().thread().is_running()
        });
        cx.run_until_parked();
        let shown = marks(cx);
        common::with_window(cx, window, &view, |view, window, cx| {
            view.append_to_prompt("/effort ", window, cx)
        });
        cx.update(|cx| {
            let view = view.read(cx);
            let sections = view.slash_sections(cx);
            let rows = glint_agent_ui::agent::slash::rows(&sections);
            let chosen = rows.iter().find(|row| row.checked);
            let chosen = chosen.map(|row| row.title.clone());
            (shown, view.model_menu_extras(cx), chosen)
        })
    };
    let modes = |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).mode_menu());
    let pick_mode = |cx: &mut TestAppContext, row: usize| {
        cx.update(|cx| view.update(cx, |view, cx| view.pick_mode(row, cx)));
    };

    let efforts = vec!["Minimal".to_string(), "Deep".into()];
    assert_eq!(
        turn_with(cx, gemini.agent),
        (
            [true, false],
            (Some(efforts), Some(false)),
            Some("Minimal".to_string())
        ),
        "as the agent has them"
    );
    let row = |name: &str, says: &str, ticked: bool| (name.to_string(), says.to_string(), ticked);
    let everything = "Allows everything Gemini CLI asks, without showing it";
    assert_eq!(
        modes(cx),
        (
            "YOLO".to_string(),
            vec![
                row("Default", "Asks before edits", false),
                row("YOLO", "Never asks", true),
                row("Run everything", everything, false),
            ]
        ),
        "the agent's own switch moved the tick"
    );
    // The button under the field names the chat's agent, whichever it is.
    let name = VisualTestContext::from_window(window, cx).debug_bounds("agent-agent-name");
    assert!(name.is_some(), "the name under the field");
    pick_mode(cx, 0);
    until(cx, window, &view, "the mode sent", |_, _| {
        asked(&dir).contains(&"session/set_mode".to_string())
    });
    pick_mode(cx, 2);
    let (label, rows) = modes(cx);
    assert_eq!(label, "Run everything");
    let ticks: Vec<bool> = rows.iter().map(|row| row.2).collect();
    assert_eq!(ticks, [false, false, true]);

    // Back to the agent's Default, then a blank chat with the other agent.
    pick_mode(cx, 0);
    common::with_window(cx, window, &view, |view, window, cx| {
        view.start_over(window, cx)
    });
    assert_eq!(
        turn_with(cx, plain.agent),
        ([false, false], (None, None), None)
    );
    let everything = "Allows everything Plain asks, without showing it";
    assert_eq!(
        modes(cx).1,
        [
            row("Default", "Asks you whenever Plain asks", true),
            row("Run everything", everything, false),
        ]
    );
}

// ----- chats that come back -----

/// An added agent's chat comes back by `session/load`: after a restart, with the agent's own mode,
/// and from the list of past chats. One whose agent cannot load is blank and says why; one whose
/// agent was removed is blank with the default agent.
#[cfg(unix)]
#[gpui_kit::test]
fn acp_chats_come_back(cx: &mut TestAppContext) {
    let place = place("come-back");
    let dir = place.root.join("gemini");
    let said = [
        r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Fix the parser"}}"#,
        r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Fixed."}}"#,
    ];
    let program = stand_in(&dir, LISTS, &[("session/load", &said, "{}")], false);
    let quiet = stand_in(&place.root.join("quiet"), QUIET, &[], false);
    let gemini = added("gemini", "Gemini CLI", Some(&program));
    let quiet = added("quiet", "Quiet", Some(&quiet));
    let all = [gemini.clone(), quiet.clone()];
    let saved = |agent: &str| json!({ "agent": agent, "session": "s-1", "mode": "default" });

    let mut with_mode = saved("gemini");
    with_mode["agentMode"] = json!("yolo");
    let (window, view) = open_chat(cx, &place, all.to_vec());
    cx.update(|cx| view.update(cx, |view, cx| view.restore_state(&with_mode, cx)));
    until(cx, window, &view, "back after a restart", |view, _| {
        says(view, "Fixed.")
    });
    cx.update(|cx| {
        let view = view.read(cx);
        assert_eq!(view.agent(), gemini.agent);
        assert_eq!(view.session().session_id(), Some("s-1"));
        assert_eq!(view.session().agent_mode(), Some("yolo"));
        assert_eq!(view.saved_state()["agentMode"], "yolo");
    });

    let past = SessionSummary {
        id: "l-1".into(),
        title: "Fix the parser".into(),
        modified: SystemTime::now(),
        path: PathBuf::new(),
        agent: gemini.agent,
        folder: PathBuf::new(),
        branch: None,
        profile: None,
        machine: None,
    };
    let (window, view) = open_chat(cx, &place, all.to_vec());
    cx.update(|cx| view.update(cx, |view, cx| view.open_session(&past, cx)));
    until(cx, window, &view, "back from the list", |view, _| {
        says(view, "Fixed.")
    });
    cx.update(|cx| {
        let view = view.read(cx);
        assert_eq!(view.agent(), gemini.agent);
        assert_eq!(view.session().session_id(), Some("l-1"));
    });
    let once = ["initialize", "session/load"];
    assert_eq!(asked(&dir), [once, once].concat());

    let (window, view) = open_chat(cx, &place, all.to_vec());
    cx.update(|cx| view.update(cx, |view, cx| view.restore_state(&saved("quiet"), cx)));
    let why =
        "This chat with Quiet could not come back: Quiet does not let other apps reopen its chats.";
    until(cx, window, &view, "why it is blank", |view, _| {
        let entries = view.session().thread().entries();
        entries
            .iter()
            .any(|entry| matches!(&entry.kind, EntryKind::Notice { text, .. } if text == why))
    });
    cx.update(|cx| {
        let view = view.read(cx);
        assert_eq!((view.is_blank(), view.agent()), (true, quiet.agent));
    });

    let (_, view) = open_chat(cx, &place, all.to_vec());
    cx.update(|cx| view.update(cx, |view, cx| view.restore_state(&saved("removed"), cx)));
    cx.update(|cx| {
        let view = view.read(cx);
        assert_eq!((view.is_blank(), view.agent()), (true, Agent::Claude));
    });
}

/// `program`, held: it notes its start (its `name`, a line of `shared/started`) and works only
/// once `shared/answer` is there. Agents asked at once all start before any of them answers, and
/// one asked after them starts only once they have answered.
#[cfg(unix)]
fn held(program: &Path, shared: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' '{name}' >> '{started}'\nwhile [ ! -e '{answer}' ]; do sleep 0.01; done\nexec '{program}'\n",
        started = shared.join("started").display(),
        answer = shared.join("answer").display(),
        program = program.display(),
    );
    let path = program.with_file_name("held");
    std::fs::write(&path, script).expect("the script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("executable");
    path
}

/// The added agents of a folder's list of chats: each one that runs without a download is asked for
/// its chats, three at a time, and the chats of all stand newest first. One that does not list
/// its chats is asked nothing more, and one whose build is not here is not asked.
#[cfg(unix)]
#[gpui_kit::test]
fn a_folders_chats_ask_the_added_agents(cx: &mut TestAppContext) {
    common::setup(cx);
    cx.executor().allow_parking();
    let place = place("folder-chats");
    let shared = place.root.join("shared");
    std::fs::create_dir_all(&shared).expect("shared");
    let server = serve(b"never asked".to_vec(), Duration::ZERO);
    let archive = format!("{}/agent", server.address);
    place.keep_registry(&[entry("built", "Built", &build_here(&archive))]);
    let lists = |id: &str, day: u8| {
        format!(
            r#"{{"sessions":[{{"sessionId":"{id}","cwd":"/p","title":"A chat","updatedAt":"2026-11-{day}T10:00:00Z"}}]}}"#
        )
    };
    let agent = |name: &str, init: &str, sessions: &str| {
        let dir = place.root.join(name);
        let program = stand_in(&dir, init, &[("session/list", &[], sessions)], false);
        added(name, name, Some(&held(&program, &shared, name)))
    };
    let added = vec![
        agent("older", LISTS, &lists("o-1", 26)),
        agent("quiet", QUIET, "{}"),
        agent("newer", LISTS, &lists("n-1", 27)),
        agent("last", LISTS, &lists("l-1", 25)),
        added("built", "Built", None),
    ];

    // The list asks in the background, which the test's executor runs on this thread inside
    // `run_until_parked`: a thread of the test's own lets the agents answer once it has seen three
    // start. None answers before that. A list that asked all four at once could be caught between
    // its third start and its fourth, so the thread looks again a moment later: that lets a
    // mistake pass now and then, and cannot make a right list fail.
    let started = shared.join("started");
    let lines = |path: &Path| -> Vec<String> {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    };
    let first = {
        let (shared, started) = (shared.clone(), started.clone());
        std::thread::spawn(move || {
            let begun = Instant::now();
            while lines(&started).len() < 3 && begun.elapsed() < HANG_GUARD {
                std::thread::sleep(Duration::from_millis(10));
            }
            // Not a hang guard: the moment that the fourth start of a wrong list would need.
            std::thread::sleep(Duration::from_millis(300));
            let first = lines(&started);
            std::fs::write(shared.join("answer"), "").expect("they may answer");
            first
        })
    };
    let folder = place.root.clone();
    let list = cx.update(|cx| {
        agents::set_agents(
            Agents {
                added,
                folders: Some(place.folders.clone()),
                registry: REGISTRY.into(),
                profiles: Vec::new(),
            },
            cx,
        );
        glint_agent_ui::agent::read_chats_ahead(true);
        cx.new(|cx| {
            let mut list = FolderChats::new(folder, None, None, cx);
            list.ask_agents(None, None, cx);
            list
        })
    });
    let begun = Instant::now();
    while cx.update(|cx| !list.read(cx).reading().is_empty()) {
        cx.run_until_parked();
        assert!(begun.elapsed() < HANG_GUARD, "{:?}", lines(&started));
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut first = first.join().expect("the test's thread");
    first.sort();
    assert_eq!(first, ["newer", "older", "quiet"], "three together");
    assert_eq!(lines(&started)[3..], ["last"], "then the fourth");
    cx.update(|cx| {
        let list = list.read(cx);
        let ids: Vec<&str> = list
            .sessions()
            .iter()
            .map(|chat| chat.id.as_str())
            .collect();
        assert_eq!(ids, ["n-1", "o-1", "l-1"], "newest first");
        assert!(list.failures().is_empty(), "{:?}", list.failures());
    });
    assert_eq!(asked(&place.root.join("quiet")), ["initialize"]);
    assert_eq!(server.asked.load(Ordering::SeqCst), 0, "no download");
}

/// Codex and Cursor take a second or so to list their chats: a chat made in a folder asks them, so
/// the folder's first list opens with theirs. What is known is not asked again.
#[cfg(unix)]
#[gpui_kit::test]
fn a_folders_first_list_opens_with_the_chats_known(cx: &mut TestAppContext) {
    let place = place("listed-ahead");
    let threads =
        r#"{"data":[{"id":"t-1","name":"A chat","updatedAt":1764000000,"path":"/c/t-1.jsonl"}]}"#;
    let sessions = r#"{"sessions":[{"sessionId":"s-1","cwd":"/p","title":"A chat","updatedAt":"2026-11-27T10:00:00Z"}]}"#;
    let codex =
        glint_agent::fake::codex::responder(&place.root.join("codex"), &[("thread/list", threads)]);
    let codex = codex.expect("the stand-in").display().to_string();
    let answers: [(&str, &[&str], &str); 1] = [("session/list", &[], sessions)];
    let cursor_dir = place.root.join("cursor");
    let cursor = stand_in(&cursor_dir, LISTS, &answers, false);
    let cursor = cursor.display().to_string();
    glint_agent_ui::agent::read_chats_ahead(true);
    for _ in 0..2 {
        let (window, view) = open_chat(cx, &place, Vec::new());
        common::with_window(cx, window, &view, |view, window, cx| {
            view.set_codex_program(&codex, window, cx);
            view.set_cursor_program(&cursor, window, cx);
        });
        cx.run_until_parked();
        let folder = place.root.clone();
        let listed: Vec<String> = cx.update(|cx| {
            let programs = (Some(codex.clone()), Some(cursor.clone()));
            let list = cx.new(|cx| FolderChats::new(folder, programs.0, programs.1, cx));
            let chats = list.read(cx).sessions().iter();
            chats.map(|chat| chat.id.clone()).collect()
        });
        assert_eq!(listed, ["s-1", "t-1"]);
        assert_eq!(asked(&cursor_dir), ["initialize", "session/list"]);
    }
}

// ----- edge cases -----

/// Fast mode turned off in a chat whose agent has it on by itself stays off in the chats that
/// run as that one does: one started over, and one back after a restart. Where it was never
/// picked it stays as the agent has it; Glint 0.10.0 saved that as `false`.
#[cfg(unix)]
#[gpui_kit::test]
fn fast_mode_turned_off_stays_off_in_the_chats_that_follow(cx: &mut TestAppContext) {
    let place = place("fast-off");
    let dir = place.root.join("swift");
    let options = r#""configOptions":[{"id":"fast","name":"Fast","category":"speed","type":"boolean","currentValue":true}]"#;
    let program = stand_in(
        &dir,
        LISTS,
        &[
            (
                "session/new",
                &[],
                &format!(r#"{{"sessionId":"s-1",{options}}}"#),
            ),
            (
                "session/load",
                &[
                    r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"hi"}}"#,
                    r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hello."}}"#,
                ],
                &format!("{{{options}}}"),
            ),
            TURN,
            ("session/set_config_option", &[], "{}"),
        ],
        false,
    );
    let swift = added("swift", "Swift", Some(&program));
    // Whether the chat is fast after a turn, and whether the agent was asked for that.
    let after_a_turn = |cx: &mut TestAppContext, window, view: &Entity<AgentView>| {
        let before = asked(&dir).len();
        cx.update(|cx| view.update(cx, |view, cx| view.send("hi", cx)));
        until(cx, window, view, "the turn", |view, _| {
            !view.is_blank() && !view.session().thread().is_running()
        });
        let was_asked = asked(&dir)[before..].contains(&"session/set_config_option".to_owned());
        (
            cx.update(|cx| view.read(cx).model_menu_extras(cx).1),
            was_asked,
        )
    };
    let (window, view) = open_chat(cx, &place, vec![swift.clone()]);
    pick(cx, window, &view, swift.agent);
    assert_eq!(after_a_turn(cx, window, &view), (Some(true), false));
    let never_picked = cx.update(|cx| view.read(cx).saved_state());
    cx.update(|cx| view.update(cx, |view, cx| view.set_fast(false, cx)));
    common::with_window(cx, window, &view, |view, window, cx| {
        view.start_over(window, cx)
    });
    assert_eq!(
        after_a_turn(cx, window, &view),
        (Some(false), true),
        "started over"
    );
    let turned_off = cx.update(|cx| view.read(cx).saved_state());
    let mut old = never_picked.clone();
    old["fast"] = json!(false);
    for (state, expected) in [
        (turned_off, (Some(false), true)),
        (never_picked, (Some(true), false)),
        (old, (Some(true), false)),
    ] {
        let (window, view) = open_chat(cx, &place, vec![swift.clone()]);
        cx.update(|cx| view.update(cx, |view, cx| view.restore_state(&state, cx)));
        until(cx, window, &view, "the chat back", |view, _| {
            !view.is_blank()
        });
        assert_eq!(
            after_a_turn(cx, window, &view),
            expected,
            "{}",
            state["fast"]
        );
    }
}

/// Claude Code's models are the ones it listed, a model Glint has never heard of
/// too, and Fast mode is offered where it says the model has it.
#[cfg(unix)]
#[gpui_kit::test]
fn claude_codes_own_models_are_offered(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, Step};
    let place = place("claude-models");
    let answer = json!({"type": "control_response", "response": {
    "subtype": "success", "request_id": "glint_1", "response": {
        "commands": [{"name": "compact", "description": "Compact", "argumentHint": ""}],
        "models": [
            {"value": "default", "resolvedModel": "claude-opus-5-7", "displayName": "Default",
             "description": "Use the default model (currently Opus 5.7) · $4/$20 per Mtok"},
            {"value": "opus", "resolvedModel": "claude-opus-5-7", "displayName": "Opus",
             "description": "Opus 5.7 · For complex work"},
            {"value": "fable", "resolvedModel": "claude-fable-5-2", "displayName": "Fable",
             "description": "Fable 5.2 · For your toughest challenges",
             "supportsFastMode": true},
        ]}}});
    let mut steps = vec![Step::Read, Step::Say(answer.to_string())];
    steps.extend(std::iter::repeat_with(|| Step::Read).take(8));
    let script = fake::write(&place.root.join("claude"), &steps).expect("the stand-in CLI");
    let (window, view) = open_chat(cx, &place, Vec::new());
    pick(cx, window, &view, Agent::Claude);
    common::with_window(cx, window, &view, |view, window, cx| {
        view.set_program(&script.display().to_string(), window, cx);
        view.append_to_prompt("/model ", window, cx);
    });
    until(cx, window, &view, "Claude Code's models", |view, _| {
        !view.session().commands().is_empty()
    });
    let titles: Vec<String> = cx.update(|cx| {
        glint_agent_ui::agent::slash::rows(&view.read(cx).slash_sections(cx))
            .iter()
            .map(|row| row.title.clone())
            .collect()
    });
    assert_eq!(titles[..3], ["Default", "Opus 5.7", "Fable 5.2"]);
    assert!(titles.iter().any(|title| title == "Opus 5.6"), "{titles:?}");
    for (model, fast) in [
        ("default", Some(false)),
        ("claude-opus-5-7", None),
        ("claude-fable-5-2", Some(false)),
    ] {
        cx.update(|cx| view.update(cx, |view, cx| view.set_model(model, cx)));
        let offered = cx.update(|cx| view.read(cx).model_menu_extras(cx).1);
        assert_eq!(offered, fast, "{model}");
    }
}

/// A worktree chat of an added agent whose build is not here yet has its worktree made and holds
/// the first message while the build downloads. It is not blank and keeps its agent: another one
/// picked meanwhile gets a chat of its own, in a worktree of its own. Once the build is here the
/// message goes, once.
#[cfg(unix)]
#[gpui_kit::test]
fn a_worktree_chat_waits_for_the_download(cx: &mut TestAppContext) {
    let place = place("worktree-download");
    write(&place.root, "README", "x\n").expect("a file");
    let ignored = "cache/\nstate/\nbuilt-agent/\n";
    write(&place.root, ".gitignore", ignored).expect("what git leaves alone");
    init_repo(&place.root).expect("a repository");
    git(&place.root, &["add", "-A"]).expect("staged");
    git(&place.root, &["commit", "-q", "-m", "init"]).expect("a commit");
    let answers = [("session/new", &[][..], r#"{"sessionId":"s-1"}"#), TURN];
    let program = stand_in(&place.root.join("built-agent"), LISTS, &answers, false);
    let server = serve_held(std::fs::read(&program).expect("the stand-in"));
    let archive = format!("{}/agent", server.address);
    place.keep_registry(&[entry("opencode", "OpenCode", &build_here(&archive))]);
    let agent = added("opencode", "OpenCode", None);
    let (window, view) = open_chat(cx, &place, vec![agent.clone()]);
    let options = WorktreeOptions {
        git: git_options(),
        ..Default::default()
    };
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.set_worktree_options(options, WorksIn::Worktree, cx)
        })
    });
    pick(cx, window, &view, agent.agent);
    until(cx, window, &view, "the download card", |view, _| {
        matches!(view.lacks(), Some(Missing::Download { .. })) && view.place() == WorksIn::Worktree
    });

    send(cx, &view, "hi");
    until(cx, window, &view, "the worktree", |view, _| {
        view.chat_worktree().is_some()
    });
    cx.update(|cx| {
        let view = view.read(cx);
        assert!(view.is_downloading(), "still downloading");
        assert!(!view.is_blank() && !view.shows_agent_cards());
    });
    let events = record::<AgentView, AgentEvent>(cx, &view);
    pick(cx, window, &view, Agent::Claude);
    cx.update(|cx| {
        let view = view.read(cx);
        assert_eq!(view.agent(), agent.agent, "the chat keeps its agent");
        assert!(view.session().worktree().is_some(), "and its worktree");
    });
    let own_chat = |event: &AgentEvent| match event {
        AgentEvent::OpenChat { agent, place, .. } => Some((*agent, *place)),
        _ => None,
    };
    let own: Vec<_> = events.borrow().iter().filter_map(own_chat).collect();
    assert_eq!(own, [(Some(Agent::Claude), Some(WorksIn::Worktree))]);

    server.release();
    until(cx, window, &view, "the answer", |view, _| {
        says(view, "Hello.")
    });
    let real = |path: &Path| std::fs::canonicalize(path).expect("the folder");
    cx.update(|cx| {
        let session = view.read(cx).session();
        let worktree = place.root.join(".glint").join("worktrees").join("hi");
        assert_eq!(real(session.cwd()), real(&worktree));
        let entries = session.thread().entries().iter();
        let messages = entries.filter(|entry| matches!(entry.kind, EntryKind::User { .. }));
        assert_eq!(messages.count(), 1, "shown once");
    });
}

// ----- narrow chats -----

/// Draws the chat `width` wide (the cards are measured in one frame and
/// arranged in the next).
fn at_width(cx: &mut TestAppContext, window: AnyWindowHandle, width: f32) {
    VisualTestContext::from_window(window, cx)
        .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(900.)));
    for _ in 0..3 {
        frame(cx, window);
    }
}

fn bounds_of(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: &'static str,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    VisualTestContext::from_window(window, cx)
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// The cards of a blank chat by its width. An agent's name and maker are one whole line at every
/// width, never broken into a letter a line. Its model's select stands beside the name where the
/// card has the room and is as wide as the card where it stands under it; three cards share a row
/// only in a wide chat. The card above the field fits the narrowest chat too.
#[gpui_kit::test]
fn the_cards_fit_a_chat_of_any_width(cx: &mut TestAppContext) {
    let place = place("cards-width");
    let (window, view) = open_chat(cx, &place, Vec::new());
    // The list of terminal commands under them is closed until one asks for it.
    let list = VisualTestContext::from_window(window, cx).debug_bounds("agent-terminal-list");
    assert_eq!(list, None);
    let names = [
        "agent-card-name-claude",
        "agent-card-name-codex",
        "agent-card-name-cursor",
    ];
    at_width(cx, window, 760.);
    let whole = names.map(|name| bounds_of(cx, window, name).size);
    for (width, select_is, cards_are) in [
        (240., "under the name", "one under the other"),
        (380., "under the name", "one under the other"),
        (400., "beside the name", "one under the other"),
        (520., "beside the name", "one under the other"),
        (540., "under the name", "in a row"),
        (760., "under the name", "in a row"),
    ] {
        at_width(cx, window, width);
        for (name, whole) in names.iter().zip(&whole) {
            let drawn = bounds_of(cx, window, name).size;
            assert!(
                drawn.height <= whole.height && drawn.width >= whole.width,
                "{name} at {width}px is {drawn:?}, not one line of {whole:?}"
            );
        }
        let [card, name, maker, select, codex] = [
            "agent-card-claude",
            "agent-card-name-claude",
            "agent-card-maker-claude",
            "agent-card-select-claude",
            "agent-card-codex",
        ]
        .map(|part| bounds_of(cx, window, part));
        assert!(
            maker.size.height <= name.size.height,
            "the maker at {width}px is one line"
        );
        let select = if select.left() >= name.right() && select.top() < name.bottom() {
            "beside the name"
        } else if select.top() >= name.bottom() && select.size.width >= card.size.width - px(32.) {
            "under the name"
        } else {
            "somewhere else"
        };
        let cards = if codex.top() == card.top() {
            "in a row"
        } else if codex.top() >= card.bottom() {
            "one under the other"
        } else {
            "one over the other"
        };
        assert_eq!((select, cards), (select_is, cards_are), "at {width}px");
    }

    common::with_window(cx, window, &view, |view, _, cx| view.show_signed_out(cx));
    at_width(cx, window, 240.);
    let card = bounds_of(cx, window, "agent-claude-sign-in");
    let title = bounds_of(cx, window, "agent-sign-in-title");
    assert!(
        title.right() <= card.right() && card.right() <= px(240.),
        "the title {title:?} inside the card {card:?}"
    );
}

/// A card's model menu lies inside the chat, at least 8px from its right
/// edge: aligned to its select's right edge, but for the first card of a row
/// of three, aligned to its left edge.
#[gpui_kit::test]
fn card_model_menu_keeps_off_the_edge(cx: &mut TestAppContext) {
    let place = place("narrow-menu");
    let program = std::env::current_exe().expect("the test's program");
    let gemini = added("gemini", "Gemini CLI", Some(&program));
    let mine = added("my-agent", "My Agent", Some(&program));
    let (window, view) = open_chat(cx, &place, vec![gemini.clone(), mine.clone()]);
    until(
        cx,
        window,
        &view,
        "the added agents looked at",
        |view, _| view.card_label(gemini.agent).is_none() && view.card_label(mine.agent).is_none(),
    );
    // (width, the card, aligned to the select's right edge)
    for (width, card, right) in [
        (240., "my-agent", true),
        (380., "my-agent", true),
        (560., "my-agent", true),
        (760., "gemini", false),
        (760., "my-agent", true),
    ] {
        at_width(cx, window, width);
        let select: &'static str = Box::leak(format!("agent-card-model-{card}").into_boxed_str());
        let trigger = bounds_of(cx, window, select);
        click(cx, window, select);
        frame(cx, window);
        let row = bounds_of(cx, window, "agent-model-menu-default");
        assert!(
            row.right() <= gpui_kit::px(width - 8.),
            "{card} at {width}px: the menu ends {:?} from the edge",
            gpui_kit::px(width) - row.right()
        );
        // The row leaves room at its right for the tick, inside the menu.
        if right {
            assert!(
                row.right() <= trigger.right()
                    && row.right() >= trigger.right() - gpui_kit::px(40.),
                "{card} at {width}px: aligned to the select's right edge ({:?} vs {:?})",
                row.right(),
                trigger.right()
            );
        } else {
            assert!(
                row.left() >= trigger.left() && row.left() <= trigger.left() + gpui_kit::px(24.),
                "{card} at {width}px: aligned to the select's left edge"
            );
        }
        // Closes it again.
        common::press(cx, window, "escape");
        frame(cx, window);
    }
}

/// A microphone that hears nothing, so the chat offers dictation on every system.
struct Silent;

impl glint_agent_ui::agent::Recorder for Silent {
    fn snapshot(&self) -> glint_media::dictation::Snapshot {
        glint_media::dictation::Snapshot {
            phase: glint_media::dictation::Phase::Listening,
            text: String::new(),
            level: 0.,
        }
    }

    fn finish(&self) {}

    fn cancel(&self) {}
}

fn offer_dictation(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AgentView>) {
    common::with_window(cx, window, view, |view, _, _| {
        view.set_dictation_languages(vec![glint_media::dictation::Language {
            id: "en-US".into(),
            name: "English".into(),
            short: "EN".into(),
        }]);
        view.set_recorder(std::rc::Rc::new(|_: &str, _| {
            Box::new(Silent) as Box<dyn glint_agent_ui::agent::Recorder>
        }));
    });
    frame(cx, window);
}

/// Draws the chat `width` wide and checks the row under its field: +, those of `menus` that the row
/// holds, "…", the microphone and Send follow one another inside the chat on one middle line, Send
/// 4px higher than the others, which are as high as an icon button. "…" is there exactly when a
/// menu is not. Gives the menus the row holds.
fn row_under_the_field(
    width: f32,
    menus: &[&'static str],
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
) -> Vec<&'static str> {
    const MORE: &str = "agent-row-more";
    at_width(cx, window, width);
    let shown: Vec<_> = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let parts = menus.iter().chain([&MORE]);
            parts
                .filter_map(|id| Some((*id, window.try_find(*id)?.bounds())))
                .collect()
        })
        .expect("the window");
    let held: Vec<_> = shown.iter().map(|part| part.0).collect();
    let (held, more) = match held.split_last() {
        Some((&MORE, held)) => (held.to_vec(), true),
        _ => (held, false),
    };
    assert_eq!(more, held.len() < menus.len(), "at {width}px {held:?}");

    let item = cx.update(|cx| glint_theme::theme(cx).metrics.icon_button);
    let mut parts = vec![("+", bounds_of(cx, window, "agent-row-add"))];
    parts.extend(shown);
    parts.push(("the microphone", bounds_of(cx, window, "agent-dictate")));
    for (part, bounds) in &parts {
        assert_eq!(bounds.size.height, item, "{part} at {width}px");
    }
    let send = bounds_of(cx, window, "agent-send");
    assert_eq!(send.size.height, item + px(4.), "Send at {width}px");
    parts.push(("Send", send));
    for pair in parts.windows(2) {
        let ((left, a), (right, b)) = (pair[0], pair[1]);
        assert!(
            a.right() <= b.left() && (a.center().y - b.center().y).abs() <= px(0.5),
            "at {width}px {left} {a:?}, then {right} {b:?}"
        );
    }
    let row = bounds_of(cx, window, "agent-composer-row");
    assert!(
        send.right() <= row.right() && row.right() <= px(width),
        "at {width}px Send {send:?} in the row {row:?}"
    );
    held
}

/// The row under the field of a blank chat: every menu in a chat of 460px and wider, one with a
/// long label in "…" in the narrowest. Dictating takes the row's place and moves nothing.
#[gpui_kit::test]
fn the_row_under_the_field_is_one_line_at_every_width(cx: &mut TestAppContext) {
    let place = place("row-width");
    let (window, view) = open_chat(cx, &place, Vec::new());
    offer_dictation(cx, window, &view);
    let menus = ["agent-mode", "agent-where"];
    // A part measured wrong shows within its own width of where one gives way.
    for width in (240..460_u16).step_by(20) {
        row_under_the_field(width.into(), &menus, window, cx);
    }
    for width in [720., 460.] {
        let held = row_under_the_field(width, &menus, window, cx);
        assert_eq!(held, menus, "at {width}px");
    }

    let [row, send, mic] = ["agent-composer-row", "agent-send", "agent-dictate"]
        .map(|part| bounds_of(cx, window, part));
    let icon = bounds_of(cx, window, "agent-dictate-icon");
    assert_eq!(icon.size.height, px(14.));
    common::with_window(cx, window, &view, |view, window, cx| {
        view.toggle_dictation(window, cx)
    });
    at_width(cx, window, 460.);
    assert!(cx.read(|cx| view.read(cx).is_dictating()));
    let [bar, done, cancel] = [
        "agent-dictation",
        "agent-dictation-done",
        "agent-dictation-cancel",
    ]
    .map(|part| bounds_of(cx, window, part));
    assert_eq!((bar.top(), bar.bottom()), (row.top(), row.bottom()));
    assert_eq!((done, cancel.size), (send, mic.size));
    common::with_window(cx, window, &view, |view, window, cx| {
        view.cancel_dictation(window, cx)
    });

    // The longest of Claude Code's modes.
    let modes = cx.read(|cx| view.read(cx).mode_menu().1);
    let bypass = modes.iter().position(|mode| mode.0 == "Bypass permissions");
    common::with_window(cx, window, &view, |view, _, cx| {
        view.pick_mode(bypass.expect("the mode"), cx)
    });
    row_under_the_field(460., &menus, window, cx);
    let held = row_under_the_field(240., &menus, window, cx);
    assert!(!held.contains(&"agent-mode"), "{held:?}");
}

/// A chat with a conversation has its agent and its model under the field too. With Fast mode,
/// ultracode and an effort on it the model's button keeps its icons in the narrowest chat, and
/// "…" beside it is never cut.
#[cfg(unix)]
#[gpui_kit::test]
fn a_started_chats_row_fits_at_every_width(cx: &mut TestAppContext) {
    use glint_agent::fake;
    let settings = fake::ultracode(true, true, true, "claude-opus-5-6");
    let mut steps = a_turn();
    for _ in 0..4 {
        steps.extend([fake::Step::Read, fake::done()]);
    }
    let chat = claude_chat(cx, "row-started", Some(true), Some(settings), steps);
    let window = chat.window;
    offer_dictation(cx, window, &chat.view);
    chat.ask(cx, "hello");
    chat.update(cx, |view, cx| {
        view.set_model("claude-opus-5-6", cx);
        view.set_effort(Some("high"), cx);
        view.set_fast(true, cx);
    });
    chat.until_row(cx, true, None);
    let menus = ["agent-agent", "agent-mode", "agent-model", "agent-where"];
    let whole = (240..=720_u16).step_by(20).find(|&width| {
        let held = row_under_the_field(width.into(), &menus, window, cx);
        assert!(held.contains(&"agent-model"), "at {width}px {held:?}");
        if held == menus {
            return true;
        }
        let [icon, more, room] = ["agent-model-ultracode", "agent-row-more", "agent-row-menus"]
            .map(|part| bounds_of(cx, window, part));
        assert!(
            icon.size.width >= px(14.) && icon.right() <= more.left(),
            "at {width}px the icon {icon:?} before \"…\" {more:?}"
        );
        // The part of the row between + and the microphone cuts what does not fit it.
        let button = cx.update(|cx| glint_theme::theme(cx).metrics.icon_button);
        assert!(
            more.size.width >= button && more.right() <= room.right() + px(0.5),
            "at {width}px \"…\" {more:?} in {room:?}"
        );
        false
    });
    assert!(
        whole.is_some_and(|width| width > 400),
        "whole from {whole:?}"
    );
}

/// `claude auth status` asked as the chat opened and answered only after a sign-in
/// (a busy machine lets the first answer come last) is old news: a chat that has just
/// signed in never goes back to offering Sign In. The first answer is held at a gate.
#[cfg(unix)]
#[gpui_kit::test]
fn an_older_status_never_undoes_a_sign_in(cx: &mut TestAppContext) {
    use glint_agent::auth::LoginMethod;
    use glint_platform::process::Spawn as _;
    use std::os::unix::fs::PermissionsExt as _;

    let dir = glint_platform::temp::run_dir("glint-tools-status-order");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("the folder");
    let script = dir.join("claude");
    // The first `auth status` is the one from before the sign-in: it says signed out,
    // once the test lets it. Every later one says signed in.
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
DIR='{dir}'
if [ "$1 $2" = 'auth status' ]; then
  if mkdir "$DIR/first" 2>/dev/null; then
    echo $$ > "$DIR/first/pid"
    while [ ! -e "$DIR/answer" ]; do sleep 0.01; done
    echo '{{"loggedIn": false, "authMethod": "none"}}'
  else
    echo '{{"loggedIn": true, "authMethod": "claude.ai"}}'
  fi
  exit 0
fi
if [ "$1 $2" = 'auth login' ]; then echo 'Login successful.'; exit 0; fi
while read line; do :; done
"#,
            dir = dir.display()
        ),
    )
    .expect("the stand-in CLI");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    cx.executor().allow_parking();
    let (root, program) = (dir.clone(), script.display().to_string());
    let (window, view) = open(cx, move |window, cx| {
        AgentView::new(Some(root), &program, window, cx)
    });
    let pid_file = dir.join("first").join("pid");
    until(cx, window, &view, "the first status asked", |_, _| {
        std::fs::read_to_string(&pid_file).is_ok_and(|pid| pid.ends_with('\n'))
    });

    cx.update(|cx| view.update(cx, |view, cx| view.start_sign_in(LoginMethod::Claude, cx)));
    until(cx, window, &view, "the sign-in", |view, _| {
        !view.is_signing_in() && !view.offers_sign_in()
    });

    // Now the first answer comes, from before the sign-in.
    std::fs::write(dir.join("answer"), "").expect("the gate opens");
    let pid = std::fs::read_to_string(&pid_file).expect("pid");
    until(cx, window, &view, "the first status answered", |_, _| {
        !glint_platform::command("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status_alone()
            .is_ok_and(|status| status.success())
    });
    // The chat takes in whatever came (a fixed number of rounds after the answer: on a
    // busy machine it can only let this pass where it should fail, never fail it).
    for _ in 0..20 {
        cx.run_until_parked();
        cx.update(|cx| view.update(cx, |view, cx| view.pump_sign_in(cx)));
        frame(cx, window);
        assert!(
            cx.update(|cx| !view.read(cx).offers_sign_in()),
            "an answer from before the sign-in undid it"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::remove_dir_all(&dir).ok();
}

// ----- Preview: a chat's dev servers -----

/// A chat whose agent is not there, so nothing runs what it sends: in `place`, drawn in a
/// window.
fn preview_chat(cx: &mut TestAppContext, place: &Place) -> (AnyWindowHandle, Entity<AgentView>) {
    cx.executor().allow_parking();
    let root = place.root.clone();
    open(cx, move |window, cx| {
        AgentView::new(Some(root), "/nonexistent/claude", window, cx)
    })
}

/// Writes `root`'s `.claude/launch.json` with `configurations` (JSON objects), as the agent
/// or the person would.
fn write_launch_json(root: &Path, configurations: &str) -> PathBuf {
    let dir = root.join(".claude");
    std::fs::create_dir_all(&dir).expect("the .claude folder");
    let path = dir.join("launch.json");
    std::fs::write(
        &path,
        format!(
            "// The project's dev servers.\n{{\"version\": \"0.0.1\", \"configurations\": [{configurations}]}}\n"
        ),
    )
    .expect("launch.json");
    path
}

/// The Preview menu once the chat read its folder again, as the menu does when it opens.
fn preview_menu(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AgentView>,
) -> PreviewMenu {
    cx.update(|cx| view.update(cx, |view, cx| view.read_launch_json(cx)));
    until(cx, window, view, "the folder read", |view, _| {
        view.launch_json_read()
    });
    cx.update(|cx| view.read(cx).preview_menu(cx))
}

/// A Preview menu as lines: what it notes, its servers (what each runs, or why it cannot) with
/// what a click on it does, and its last rows.
fn preview_lines(menu: &PreviewMenu, root: &Path) -> Vec<String> {
    let root = format!("{}{}", root.display(), std::path::MAIN_SEPARATOR);
    let line = |row: &MenuRow, click: Option<&PreviewRow>| {
        let says = row.dimmed.as_ref().unwrap_or(&row.description);
        let says = (!says.is_empty()).then(|| format!(" [{says}]"));
        let click = click.map_or("nothing".into(), |click| format!("{click:?}"));
        // Debug doubles the backslashes of a Windows path.
        let click = click.replace(r"\\", r"\").replace(&root, "");
        format!("{}{} {click}", row.label, says.unwrap_or_default())
    };
    let mut lines: Vec<String> = menu.note.iter().cloned().collect();
    for entry in &menu.entries {
        lines.push(line(&entry.row, entry.click.as_ref()));
        let running = entry.running.iter().flat_map(|running| &running.1);
        lines.extend(running.map(|(row, click)| format!("  {}", line(row, Some(click)))));
    }
    lines.extend(menu.end.iter().map(|(row, click)| line(row, Some(click))));
    lines
}

/// The Preview menu by what the folder's `.claude/launch.json` holds. A click on a server asks
/// the app to start it; one that runs has rows of its own instead, and a chip.
#[gpui_kit::test]
fn the_preview_menu(cx: &mut TestAppContext) {
    let place = place("preview-menu");
    let root = &place.root;
    let (window, view) = preview_chat(cx, &place);
    let events = record::<AgentView, AgentEvent>(cx, &view);
    let lines = |cx: &mut TestAppContext| preview_lines(&preview_menu(cx, window, &view), root);
    let no_servers = "No dev servers for this project yet.";
    let set_up = "Set Up Preview SetUp";
    let open = r#"Open .claude/launch.json OpenFile(".claude/launch.json")"#;
    assert_eq!(lines(cx), [no_servers, set_up], "without the file");
    let file = write_launch_json(root, "");
    assert_eq!(lines(cx), [no_servers, set_up, open], "an empty list");

    // A command, a script to run with node, and an entry with nothing to run.
    write_launch_json(
        root,
        r#"{"name": "web", "runtimeExecutable": "npm", "runtimeArgs": ["run", "dev"], "port": 3000},
           {"name": "api", "program": "server.js", "args": ["--quiet"], "port": 4000},
           {"name": "docs"}"#,
    );
    let web = r#"web [npm run dev] Start("web")"#;
    let api = r#"api [node server.js --quiet] Start("api")"#;
    let docs = "docs [Nothing to run: set \"runtimeExecutable\" or \"program\", or \"url\" for \
                a server that runs already.] nothing";
    assert_eq!(lines(cx), [web, api, docs, open]);
    let server = DevServer {
        id: 7,
        name: "web".into(),
        folder: root.clone(),
        port: 3001,
        url: "http://localhost:3001".into(),
        state: ServerState::Ready,
    };
    cx.update(|cx| {
        preview::dev_servers(cx).update(cx, |servers, cx| servers.set(vec![server], cx))
    });
    let running = [
        "web :3001 [http://localhost:3001] nothing",
        "  Open in Browser OpenInBrowser(7)",
        "  Show Log ShowLog(7)",
        "  Restart Restart(7)",
        "  Stop Stop(7)",
        api,
        docs,
        open,
    ];
    assert_eq!(lines(cx), running);
    let chips = cx.read(|cx| view.read(cx).dev_server_chips(cx));
    let chips = chips
        .into_iter()
        .map(|chip| (chip.label, chip.tone, chip.click));
    let chip = (
        "web :3001".into(),
        ChipTone::Ready,
        PreviewRow::OpenInBrowser(7),
    );
    assert_eq!(chips.collect::<Vec<_>>(), [chip]);

    for row in [
        PreviewRow::Start("web".into()),
        PreviewRow::OpenFile(file.clone()),
    ] {
        cx.update(|cx| view.update(cx, |view, cx| view.run_preview_row(row, cx)));
    }
    let asked = events.borrow().iter().any(|event| {
        matches!(event, AgentEvent::Preview(PreviewRequest::Start { folder, project, name })
            if folder == root && project.as_ref() == Some(root) && name == "web")
    });
    assert!(asked, "the start is asked of the app");
    let opened = events
        .borrow()
        .iter()
        .any(|event| matches!(event, AgentEvent::OpenFile { path, line: None } if *path == file));
    assert!(opened, "the file is opened");

    std::fs::write(&file, "{\"configurations\": [").expect("a broken file");
    let broken = lines(cx);
    let why = "Could not read .claude/launch.json: ";
    assert!(broken[0].starts_with(why), "{broken:?}");
    assert_eq!(broken[1..], [open]);
}

/// Set Up Preview sends the agent the request as the person's own message; once the agent
/// wrote `.claude/launch.json`, the menu lists what it wrote when it opens.
#[gpui_kit::test]
fn set_up_preview_asks_the_agent(cx: &mut TestAppContext) {
    let place = place("preview-set-up");
    let (window, view) = preview_chat(cx, &place);
    cx.update(|cx| view.update(cx, |view, cx| view.run_preview_row(PreviewRow::SetUp, cx)));
    let asked = setup_message(Locale::En);
    assert!(asked.contains(".claude/launch.json") && asked.contains("\"configurations\""));
    until(cx, window, &view, "the person's message", |view, _| {
        view.session()
            .thread()
            .entries()
            .iter()
            .any(|entry| matches!(&entry.kind, EntryKind::User { text, .. } if *text == asked))
    });

    // The agent writes the file; opening the menu reads it.
    write_launch_json(
        &place.root,
        r#"{"name": "site", "runtimeExecutable": "npm", "runtimeArgs": ["run", "dev"]}"#,
    );
    click(cx, window, "agent-preview");
    until(cx, window, &view, "the menu lists it", |view, cx| {
        view.preview_menu(cx)
            .entries
            .iter()
            .any(|entry| entry.row.label == "site")
    });
}

// ----- chats found by what they say -----

/// Where `selector` is drawn in `window`.
fn drawn(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: String,
) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    VisualTestContext::from_window(window, cx).debug_bounds(Box::leak(selector.into_boxed_str()))
}

/// A list finds an ACP agent's chat by the text Glint showed of it, kept as the chat is loaded and
/// as a turn ends. A chat only read back is as old as when it last changed, as its list said (not
/// known for a tab that comes back as the app starts), so it is still searched once newer chats
/// push it past its agent's cut listing.
#[cfg(unix)]
#[gpui_kit::test]
fn an_acp_chat_keeps_its_text(cx: &mut TestAppContext) {
    use glint_agent::search::{Index, Part};
    let place = place("search-text-acp");
    let texts = place.root.join("kept");
    cx.update(|cx| chat_search::keep_text_in(Some(texts.clone()), cx));
    let program = stand_in(
        &place.root.join("lister"),
        LISTS,
        &[
            (
                "session/load",
                &[
                    r#"{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Fix the lexer"}}"#,
                    r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Fixed the **lexer**."}}"#,
                ],
                "{}",
            ),
            TURN,
        ],
        false,
    );
    let lister = added("lister", "Lister", Some(&program));
    let kept = |id: &str| {
        let chat = Index::open(&texts).get(lister.agent.as_str(), id)?;
        Some((chat.record.modified, chat.record.parts.clone()))
    };
    // A reply's Markdown marks are not its text.
    let loaded = [
        Part::person("Fix the lexer"),
        Part::agent("Fixed the lexer."),
    ];

    let (window, view) = open_chat(cx, &place, vec![lister.clone()]);
    let summary = SessionSummary {
        id: "s-1".into(),
        title: "Fix the lexer".into(),
        modified: SystemTime::UNIX_EPOCH + Duration::from_secs(1_766_924_400),
        path: PathBuf::new(),
        agent: lister.agent,
        folder: place.root.clone(),
        branch: None,
        profile: None,
        machine: None,
    };
    cx.update(|cx| view.update(cx, |view, cx| view.open_session(&summary, cx)));
    until(cx, window, &view, "its text", |_, _| kept("s-1").is_some());
    assert_eq!(kept("s-1"), Some((summary.modified, loaded.to_vec())));

    let (window, view) = open_chat(cx, &place, vec![lister.clone()]);
    let saved = json!({ "agent": "lister", "session": "s-2", "mode": "default" });
    cx.update(|cx| view.update(cx, |view, cx| view.restore_state(&saved, cx)));
    until(cx, window, &view, "its text", |_, _| kept("s-2").is_some());
    assert_eq!(kept("s-2"), Some((SystemTime::UNIX_EPOCH, loaded.to_vec())));

    send(cx, &view, "Make the tokens faster");
    until(cx, window, &view, "the turn's text", |_, _| {
        kept("s-2").is_some_and(|(_, parts)| parts.len() > 2)
    });
    let (modified, parts) = kept("s-2").expect("the kept text");
    let turn = [
        Part::person("Make the tokens faster"),
        Part::agent("Hello."),
    ];
    assert_eq!(parts, [&loaded[..], &turn[..]].concat());
    assert!(modified > summary.modified, "it changed just now");
}

/// A chat opened from what a list found in its text opens at the first place that says the query,
/// "1 of 2", though the text comes later than the find bar: a long reply is read in the background
/// after the short messages below it, and an ACP agent replays the whole chat, which would open at
/// its end.
#[cfg(unix)]
#[gpui_kit::test]
fn a_chat_opens_at_the_place_however_late_its_text_comes(cx: &mut TestAppContext) {
    let place = place("search-text-place");
    let answer = "Renamed. The parser reads the new name.";
    // Past 4 KB a reply's text is read in the background.
    let long = format!(
        "{answer}{}",
        "\n\nEvery call site reads it now.".repeat(200)
    );
    let chat = |reply: &str| {
        let mut said = vec!["Rename the config loader".to_string(), reply.to_string()];
        for n in 1..=30 {
            said.push(format!("Question {n}"));
            said.push(format!("Answer {n}, which says nothing more."));
        }
        said.extend(["Is the parser done?".into(), "Yes.".into()]);
        said
    };
    let transcript = place.root.join("long.jsonl");
    let lines = chat(&long).into_iter().enumerate().map(|(n, text)| {
        let (kind, id) = (["user", "assistant"][n % 2], format!("m-{n}"));
        let content = json!([{ "type": "text", "text": text }]);
        let message = json!({ "id": id, "role": kind, "content": content });
        json!({ "type": kind, "sessionId": "long", "uuid": id, "message": message }).to_string()
    });
    std::fs::write(&transcript, lines.collect::<Vec<_>>().join("\n")).expect("the transcript");
    let replayed: Vec<String> = chat(answer)
        .into_iter()
        .enumerate()
        .map(|(n, text)| {
            let kind = ["user_message_chunk", "agent_message_chunk"][n % 2];
            let content = json!({ "type": "text", "text": text });
            json!({ "sessionUpdate": kind, "content": content }).to_string()
        })
        .collect();
    let replayed: Vec<&str> = replayed.iter().map(String::as_str).collect();
    let program = stand_in(
        &place.root.join("lister"),
        LISTS,
        &[("session/load", &replayed, "{}")],
        false,
    );
    let lister = added("lister", "Lister", Some(&program));
    for (agent, path) in [(Agent::Claude, transcript), (lister.agent, PathBuf::new())] {
        let (window, view) = open_chat(cx, &place, vec![lister.clone()]);
        let summary = SessionSummary {
            id: "long".into(),
            title: "Rename the config loader".into(),
            modified: SystemTime::now(),
            path,
            agent,
            folder: place.root.clone(),
            branch: None,
            profile: None,
            machine: None,
        };
        common::with_window(cx, window, &view, |view, window, cx| {
            view.open_session_at(&summary, "parser", window, cx)
        });
        until(cx, window, &view, "both places", |view, cx| {
            view.find_count(window, cx).as_deref() == Some("1 of 2")
        });
        common::settle(cx, window);
        common::settle(cx, window);
        let reply = cx.read(|cx| {
            let mut entries = view.read(cx).session().thread().entries().iter();
            let first = entries.find(
                |entry| matches!(&entry.kind, EntryKind::Text { text, .. } if text.starts_with(answer)),
            );
            first.expect("the reply that says it").id
        });
        let current = cx.read(|cx| view.read(cx).find_current(window));
        assert_eq!(current, Some(reply), "{agent:?}");
        let shown = drawn(cx, window, "agent-conversation".into()).expect("the conversation");
        let at = drawn(cx, window, format!("agent-reply-{}", reply.0));
        assert!(
            at.is_some_and(|at| at.top() >= shown.top() && at.top() < shown.bottom()),
            "{agent:?}: the place in view: {at:?} in {shown:?}"
        );
    }
}

// ----- Ultracode and workflows -----

/// A chat with a stand-in Claude Code, asked "hello" once, and what the test needs of it.
#[cfg(unix)]
struct ClaudeChat {
    _place: Place,
    /// The stand-in's folder.
    dir: PathBuf,
    program: String,
    window: AnyWindowHandle,
    view: Entity<AgentView>,
}

/// Messages of the stand-in: a turn that says "Done" and ends.
#[cfg(unix)]
fn a_turn() -> Vec<glint_agent::fake::Step> {
    use glint_agent::fake::Step;
    vec![
        Step::Say(
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Done"}]}}"#
                .into(),
        ),
        Step::Say(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into(),
        ),
    ]
}

/// A chat on a stand-in that says `settings` of itself (`None`: it is too old to), starts a
/// session with the first message, then does `steps`. `choice` is what
/// `glint.agent.claudeUltracode` holds as the chat opens. Nothing is sent yet.
#[cfg(unix)]
fn claude_chat(
    cx: &mut TestAppContext,
    name: &str,
    choice: Option<bool>,
    settings: Option<glint_agent::fake::Step>,
    steps: Vec<glint_agent::fake::Step>,
) -> ClaudeChat {
    use glint_agent::fake::{self, Step};
    let place = place(name);
    let dir = place.root.join("claude");
    let mut script: Vec<Step> = settings.into_iter().collect();
    script.extend([
        Step::Read,
        fake::initialized(),
        Step::Read,
        fake::session_started("s-1"),
    ]);
    script.extend(steps);
    let program = fake::write(&dir, &script)
        .expect("the stand-in CLI")
        .display()
        .to_string();
    let (window, view) = open_chat(cx, &place, Vec::new());
    cx.update(|cx| glint_agent_ui::agent::set_last_ultracode(choice, cx));
    set_claude(cx, window, &view, &program);
    ClaudeChat {
        _place: place,
        dir,
        program,
        window,
        view,
    }
}

/// The chat starts over with the stand-in `program`: it takes the choices picked last again.
#[cfg(unix)]
fn set_claude(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AgentView>,
    program: &str,
) {
    common::with_window(cx, window, view, |view, window, cx| {
        view.set_program(program, window, cx)
    });
    // From another agent and back, as a card's click does: a chat as it opens.
    pick(cx, window, view, Agent::Codex);
    pick(cx, window, view, Agent::Claude);
}

#[cfg(unix)]
impl ClaudeChat {
    fn update(
        &self,
        cx: &mut TestAppContext,
        change: impl FnOnce(&mut AgentView, &mut gpui_kit::Context<AgentView>),
    ) {
        cx.update(|cx| self.view.update(cx, change));
    }

    fn until(&self, cx: &mut TestAppContext, what: &str, done: impl Fn(&AgentView) -> bool) {
        until(cx, self.window, &self.view, what, |view, _| done(view));
    }

    /// Sends `text`, and waits for the end of its turn.
    fn ask(&self, cx: &mut TestAppContext, text: &str) {
        let ends = cx.update(|cx| turn_ends(self.view.read(cx)));
        self.update(cx, |view, cx| view.send(text, cx));
        self.until(cx, "the turn's end", |view| turn_ends(view) > ends);
    }

    fn row(&self, cx: &mut TestAppContext) -> Option<(bool, Option<String>)> {
        cx.update(|cx| self.view.read(cx).ultracode_row(cx))
    }

    /// Waits until the menu's row reads `row`.
    fn until_row(&self, cx: &mut TestAppContext, on: bool, why: Option<&str>) {
        let row = Some((on, why.map(str::to_owned)));
        until(cx, self.window, &self.view, "the row", |view, cx| {
            view.ultracode_row(cx) == row
        });
    }

    /// The settings the chat changed in the running Claude Code, oldest first.
    fn applied(&self) -> Vec<Value> {
        glint_agent::fake::received(&self.dir)
            .iter()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|line| line["request"]["subtype"] == "apply_flag_settings")
            .map(|line| line["request"]["settings"].clone())
            .collect()
    }

    fn received(&self, what: &str) -> bool {
        glint_agent::fake::received(&self.dir)
            .iter()
            .any(|line| line.contains(what))
    }

    fn notices(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            let view = self.view.read(cx);
            view.session()
                .thread()
                .entries()
                .iter()
                .filter_map(|entry| match &entry.kind {
                    EntryKind::Notice { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        })
    }

    fn draws(&self, cx: &mut TestAppContext, selector: &'static str) -> bool {
        frame(cx, self.window);
        VisualTestContext::from_window(self.window, cx)
            .debug_bounds(selector)
            .is_some()
    }

    fn open_gate(&self, name: &str) {
        glint_agent::fake::open_gate(&self.dir, name).expect("the gate");
    }
}

#[cfg(unix)]
fn turn_ends(view: &AgentView) -> usize {
    view.session()
        .thread()
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
        .count()
}

/// The title of the `Workflow` call `id`.
#[cfg(unix)]
fn workflow_title(view: &AgentView, id: &str) -> Option<String> {
    let tool = view.session().thread().tool(id)?;
    Some(glint_agent::tools::describe(tool, None).title)
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_new_chat_starts_with_the_remembered_ultracode(cx: &mut TestAppContext) {
    use glint_agent::fake;
    for (name, choice) in [
        ("ultracode-start-on", Some(true)),
        ("ultracode-start-off", Some(false)),
        ("ultracode-start-none", None),
    ] {
        let on = choice == Some(true);
        let settings = fake::ultracode(on, on, true, "claude-opus-5-6");
        let chat = claude_chat(cx, name, choice, Some(settings), a_turn());
        assert_eq!(chat.row(cx), Some((on, None)), "{name}: before it starts");
        chat.ask(cx, "hello");
        let args = fake::args(&chat.dir);
        match choice {
            Some(on) => assert!(args.contains(&format!(r#""ultracode":{on}"#)), "{args}"),
            None => assert!(!args.contains("ultracode"), "{args}"),
        }
        assert_eq!(chat.notices(cx), Vec::<String>::new(), "{name}");
    }
}

/// The model menu's row says what is in effect in the running Claude Code. Its settings can turn
/// ultracode on, and a model without it turns it off: the chat tells of both. A pick is sent,
/// remembered for the next chats, and shown once Claude Code has it. Opening the menu asks Claude
/// Code again.
#[cfg(unix)]
#[gpui_kit::test]
fn the_ultracode_row_follows_claude_code(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, Step};
    let (newer, older) = ("claude-opus-5-6", "claude-opus-4-6");
    let settings = |on, model| fake::ultracode(on, on, model == newer, model);
    let mut steps = a_turn();
    steps.extend([
        Step::Read,
        settings(false, newer),
        fake::done(),
        Step::Read,
        Step::Wait("answer".into()),
        settings(true, newer),
        fake::done(),
        Step::Read,
        fake::ultracode(false, true, false, older),
        fake::done(),
        Step::Read,
        settings(true, newer),
        fake::done(),
    ]);
    let chat = claude_chat(
        cx,
        "ultracode-row",
        None,
        Some(settings(true, newer)),
        steps,
    );
    let icon = "agent-model-ultracode";
    let events = record::<_, AgentEvent>(cx, &chat.view);
    let reads = || fake::set_aside(&chat.dir).len();
    chat.update(cx, |view, cx| view.set_model(newer, cx));
    chat.ask(cx, "hello");
    chat.until_row(cx, true, None);

    chat.update(cx, |view, cx| view.toggle_ultracode(cx));
    chat.until_row(cx, false, None);
    assert_eq!(chat.applied(), [json!({ "ultracode": false })]);
    let choice = cx.read(|cx| chat.view.read(cx).session().ultracode_choice());
    let last = cx.update(|cx| glint_agent_ui::agent::last_ultracode(cx));
    assert_eq!((choice, last), (Some(false), Some(false)));
    let picked = AgentEvent::UltracodePicked { on: false };
    assert!(events.borrow().contains(&picked), "the host keeps it");

    let read = reads();
    chat.update(cx, |view, cx| view.set_ultracode(true, cx));
    chat.until(cx, "the request", |_| chat.applied().len() == 2);
    assert_eq!(chat.applied()[1], json!({ "ultracode": true }));
    assert_eq!(chat.row(cx), Some((false, None)), "not confirmed yet");
    assert!(!chat.draws(cx, icon));
    chat.open_gate("answer");
    chat.until_row(cx, true, None);
    assert!(reads() > read, "asked again after the pick");

    let read = reads();
    assert!(chat.draws(cx, icon));
    click(cx, chat.window, icon);
    chat.until(cx, "the menu's question", |_| reads() > read);
    common::press(cx, chat.window, "escape");

    chat.update(cx, |view, cx| view.set_model(older, cx));
    chat.until_row(cx, false, Some("Not available for Opus 4.6"));
    assert!(!chat.draws(cx, icon));
    assert!(!cx.read(|cx| chat.view.read(cx).offers_ultracode()));
    chat.update(cx, |view, cx| view.set_model(newer, cx));
    chat.until_row(cx, true, None);
    assert!(chat.draws(cx, icon));
    let notices = [
        "Ultracode is on: Claude Code's settings turn it on.",
        "Ultracode is off: Opus 4.6 does not support it.",
    ];
    assert_eq!(
        chat.notices(cx),
        notices,
        "the person's own picks are no news"
    );
}

/// Why a chat cannot have the ultracode it was to start with, on its row and in the chat, and what
/// the next chat with the same Claude Code and a model that has ultracode knows of it before it
/// starts.
#[cfg(unix)]
#[gpui_kit::test]
fn why_ultracode_is_off(cx: &mut TestAppContext) {
    use glint_agent::fake;
    let (newer, unknown) = ("claude-opus-5-6", "claude-sonnet-4-1");
    let off = |model| Some(fake::ultracode(false, true, false, model));
    let workflows = "Needs dynamic workflows (/config in Claude Code)";
    let update = "Needs a newer Claude Code";
    for (name, model, settings, why, notice, next) in [
        (
            "ultracode-workflows-off",
            newer,
            off(newer),
            workflows,
            "Ultracode is off: dynamic workflows are off (/config in Claude Code).",
            Some(workflows),
        ),
        // Glint knows nothing of this model, so nothing of other chats' either.
        (
            "ultracode-unknown-model",
            unknown,
            off(unknown),
            "Not available for Sonnet 4.1",
            "Ultracode is off: Sonnet 4.1 does not support it.",
            None,
        ),
        // It does not answer what its settings are.
        (
            "ultracode-old",
            newer,
            None,
            update,
            "Ultracode is off: this Claude Code is too old for it.",
            Some(update),
        ),
    ] {
        let chat = claude_chat(cx, name, Some(true), settings, a_turn());
        chat.update(cx, |view, cx| view.set_model(model, cx));
        assert_eq!(
            chat.row(cx),
            Some((true, None)),
            "{name}: nothing known yet"
        );
        chat.ask(cx, "hello");
        chat.until_row(cx, false, Some(why));
        assert_eq!(chat.notices(cx), [notice], "{name}");
        assert!(
            !cx.read(|cx| chat.view.read(cx).offers_ultracode()),
            "{name}"
        );

        let root = chat.dir.clone();
        let (window, view) = open(cx, move |window, cx| {
            AgentView::new(Some(root), "", window, cx)
        });
        cx.update(|cx| glint_agent_ui::agent::set_last_ultracode(Some(true), cx));
        set_claude(cx, window, &view, &chat.program);
        cx.update(|cx| view.update(cx, |view, cx| view.set_model(newer, cx)));
        let row = cx.read(|cx| view.read(cx).ultracode_row(cx));
        assert_eq!(
            row,
            Some((next.is_none(), next.map(str::to_owned))),
            "{name}"
        );
    }
}

#[cfg(unix)]
#[gpui_kit::test]
fn only_claude_code_offers_ultracode(cx: &mut TestAppContext) {
    let place = place("ultracode-others");
    let mine = added("mine", "Mine", Some(Path::new("/bin/true")));
    let other = mine.agent;
    let (window, view) = open_chat(cx, &place, vec![mine]);
    cx.update(|cx| glint_agent_ui::agent::set_last_ultracode(Some(true), cx));
    for agent in [Agent::Codex, Agent::Cursor, other] {
        pick(cx, window, &view, agent);
        let (row, offers) = cx.update(|cx| {
            let view = view.read(cx);
            (view.ultracode_row(cx), view.offers_ultracode())
        });
        assert_eq!((row, offers), (None, false), "{agent:?}");
        // The command does nothing where it is not offered.
        cx.update(|cx| view.update(cx, |view, cx| view.toggle_ultracode(cx)));
        assert_eq!(
            cx.update(|cx| glint_agent_ui::agent::last_ultracode(cx)),
            Some(true)
        );
    }
    pick(cx, window, &view, Agent::Claude);
    assert_eq!(
        cx.update(|cx| view.read(cx).ultracode_row(cx)),
        Some((true, None))
    );
}

#[cfg(unix)]
#[gpui_kit::test]
fn stop_a_workflow(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, Step, workflow};
    let mut steps = workflow::launched("w1", "greet");
    steps.push(Step::ReadFor("interrupt".into()));
    steps.push(fake::done());
    steps.push(Step::Say(
        r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":5}"#
            .into(),
    ));
    steps.extend([
        Step::ReadFor("stop_task".into()),
        fake::done(),
        Step::Wait("stopped".into()),
        workflow::ended("w1", "stopped"),
    ]);
    let settings = fake::ultracode(true, true, true, "claude-opus-5-6");
    let chat = claude_chat(cx, "workflow-stop", Some(true), Some(settings), steps);
    chat.update(cx, |view, cx| view.send("greet me", cx));
    let title = |title: &'static str| {
        move |view: &AgentView| workflow_title(view, "w1").as_deref() == Some(title)
    };
    chat.until(cx, "the run", title("Running workflow: greet"));
    // Esc is for the turn: the run goes on.
    common::focus(cx, chat.window, &chat.view);
    common::press(cx, chat.window, "escape");
    chat.until(cx, "the turn's end", |view| {
        !view.session().thread().is_running()
    });
    assert!(chat.received("interrupt") && !chat.received("stop_task"));
    assert_eq!(
        cx.update(|cx| workflow_title(chat.view.read(cx), "w1"))
            .as_deref(),
        Some("Running workflow: greet")
    );
    // The block's own Stop is for the run.
    frame(cx, chat.window);
    click(cx, chat.window, "agent-workflow-stop");
    chat.until(cx, "the stop", title("Stopping workflow: greet"));
    chat.until(cx, "the request", |_| {
        chat.received(r#""task_id":"task-w1""#)
    });
    chat.open_gate("stopped");
    chat.until(cx, "the run's end", title("Stopped workflow: greet"));
    assert!(!chat.draws(cx, "agent-workflow-stop"));
}

/// A chat works while a workflow of it runs, though its turn ended: its tab and a line above its
/// field show it, and it ends with Glint. When the run ends Claude Code goes on by itself, and the
/// chat does not finish in between; where it says nothing more, the chat settles by itself.
/// `children.rs` has the parent's side, and glint-app's `work_runner.rs` a task's, its
/// `attention.rs` the notification's.
#[cfg(unix)]
#[gpui_kit::test]
fn a_chat_works_while_its_workflow_runs(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, Step, workflow};
    use glint_agent_ui::agent::Activity;
    let greets = |state| {
        let phase = workflow::phase(1, "Greet");
        workflow::progress("w1", json!([phase, workflow::agent("one", 1, state)]))
    };
    let mut steps = workflow::launched("w1", "greet");
    steps.push(greets("start"));
    steps.extend(a_turn());
    steps.extend([
        Step::Wait("end".into()),
        greets("done"),
        workflow::ended("w1", "completed"),
    ]);
    steps.extend(workflow::own_turn("s-1", "All greeted"));
    steps.extend([
        Step::Wait("own".into()),
        workflow::own_turn_result(),
        Step::Read,
    ]);
    steps.extend(workflow::launched("w2", "wave"));
    steps.extend(a_turn());
    steps.push(workflow::ended("w2", "completed"));
    let settings = fake::ultracode(true, true, true, "claude-opus-5-6");
    let chat = claude_chat(cx, "workflow-works", Some(true), Some(settings), steps);
    // Whether it says it finished, at any moment before it has.
    let finished = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = finished.clone();
    let _watch = cx.update(|cx| {
        cx.observe(&chat.view, move |view, cx| {
            let view = view.read(cx);
            if turn_ends(view) > 0 && !view.is_working() {
                seen.set(true);
            }
        })
    });
    // Whether a turn runs, whether the tab says it works, and whether it ends with Glint and
    // cannot go to the Trash.
    let stands = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let view = chat.view.read(cx);
            let running = view.session().thread().is_running();
            let works = view.activity() == Activity::Working;
            assert_eq!(view.trash_blocked().is_some(), works);
            (running, works, view.stops_with_glint())
        })
    };
    let open = |cx: &mut TestAppContext| cx.read(|cx| chat.view.read(cx).is_tool_open("w1"));

    chat.ask(cx, "greet me");
    assert_eq!(stands(cx), (false, true, true));
    let line = cx.read(|cx| chat.view.read(cx).workflow_line());
    assert_eq!(line.as_deref(), Some("Workflow greet · 0/1 agents"));
    assert!(chat.draws(cx, "agent-workflow-line"));
    // Its block is open, the phase in it closed until a click.
    assert!(open(cx) && !chat.draws(cx, "agent-workflow-agent"));
    click(cx, chat.window, "agent-workflow-phase-1");
    assert!(chat.draws(cx, "agent-workflow-agent"));

    chat.open_gate("end");
    chat.until(cx, "its own turn", |view| {
        view.session().thread().is_running()
    });
    assert_eq!(stands(cx), (true, true, true));
    assert!(!finished.get(), "it had not finished in between");
    let title = cx.read(|cx| workflow_title(chat.view.read(cx), "w1"));
    assert_eq!(title.as_deref(), Some("Ran workflow: greet"));
    assert!(!open(cx) && !chat.draws(cx, "agent-workflow-line"));
    chat.open_gate("own");
    chat.until(cx, "the end", |view| !view.is_working());
    assert_eq!(stands(cx), (false, false, false));

    chat.ask(cx, "wave at me");
    chat.until(cx, "the second run's end", |view| {
        workflow_title(view, "w2").as_deref() == Some("Ran workflow: wave")
    });
    assert_eq!(stands(cx), (false, true, true), "it is about to go on");
    let started = Instant::now();
    while stands(cx).1 {
        assert!(started.elapsed() < HANG_GUARD, "it never settles");
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
    }
}

/// An agent that works and says nothing new costs the chat no drawing: it is not drawn again with
/// every frame of the screen, with its workflow's block and phase open and their wheels turning,
/// but only for its clocks, which go by the second. Drawn with each frame, a chat took a quarter of a
/// processor for hours with nothing to show for it. The light over the words of what runs is the
/// kit's: its `small_parts.rs` counts how often it draws.
#[cfg(unix)]
#[gpui_kit::test]
fn a_quiet_agent_has_the_chat_drawn_by_the_second_not_by_the_frame(cx: &mut TestAppContext) {
    use glint_agent::fake::{self, Step, workflow};
    let agent = |name, index| workflow::agent(name, index, "start");
    let agents = json!([
        workflow::phase(1, "Greet"),
        agent("one", 1),
        agent("two", 2)
    ]);
    let mut steps = workflow::launched("w1", "greet");
    steps.extend([workflow::progress("w1", agents), Step::Wait("turn".into())]);
    steps.extend(a_turn());
    let settings = fake::ultracode(true, true, true, "claude-opus-5-6");
    let chat = claude_chat(cx, "workflow-quiet", Some(true), Some(settings), steps);
    let draws = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.read(|cx| chat.view.read(cx).sync_stats().draws)
    };
    let moves = |cx: &mut TestAppContext, moves: bool| {
        cx.update(|cx| {
            let mut theme = glint_theme::theme(cx).clone();
            theme.motion.animations = moves;
            glint_theme::set_theme(theme, cx);
            cx.set_reduce_motion(!moves);
        });
    };
    let quiet = |cx: &mut TestAppContext, when: &str| {
        let before = draws(cx);
        for _ in 0..10 {
            cx.update_window(chat.window, |_, window, cx| {
                window.simulate_next_frame(cx);
            })
            .expect("the window");
            cx.run_until_parked();
        }
        assert_eq!(draws(cx), before, "{when}: no frame draws the chat");
        // Where nothing else moves the clocks still go, second after second.
        moves(cx, false);
        for second in 1..=2 {
            let before = draws(cx);
            cx.executor().advance_clock(Duration::from_secs(1));
            assert!(draws(cx) > before, "{when}, second {second}");
        }
        moves(cx, true);
    };

    moves(cx, true);
    chat.update(cx, |view, cx| view.send("greet me", cx));
    chat.until(cx, "the workflow", |view| {
        view.session().thread().running_workflows().count() == 1
    });
    chat.until(cx, "its agents", |view| {
        let run = view.session().thread().running_workflows().next();
        run.is_some_and(|(_, run)| run.agents() == (0, 2))
    });
    click(cx, chat.window, "agent-workflow-phase-1");
    assert!(chat.draws(cx, "agent-workflow-agent"));
    quiet(cx, "in the turn");

    chat.open_gate("turn");
    chat.until(cx, "the turn's end", |view| turn_ends(view) > 0);
    assert!(cx.read(|cx| chat.view.read(cx).is_working()));
    quiet(cx, "after the turn");
}

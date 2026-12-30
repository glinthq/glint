//! The agents a person adds, in the window: the Agents picker and its registry tab, "Agent: <name>"
//! in ⇧⌘P and on a key, a sign-in in a terminal, the model kept for each agent, and an entry the
//! registry does not list. The registry and one agent's build come from a server of the test.

use glint_agent::registry::{Notes, Origin, this_system};
use glint_app::agents::folders;
use glint_github::fake::{Reply, Server};
use glint_pickers::agents_picker::{AgentsPicker, AgentsTab, RegistryState};
use gpui_kit::TestAppContext;
use serde_json::{Value, json};

use crate::app::{App, Chat};
use crate::common::{self, Project};

/// The registry as `server` has it: a program to download, a package of npm, a build in an archive
/// that Glint cannot unpack, and Glint's own three.
fn registry(server: &Server) -> String {
    let system = this_system().expect("a system the registry names");
    let npm = |package: &str| json!({"npx": {"package": package, "args": ["--acp"]}});
    let build = |archive: &str| {
        let archive = format!("{}/{archive}", server.url());
        json!({"binary": {system: {"archive": archive, "cmd": "./agent"}}})
    };
    let agents = [
        ("local-build", "Local Build", build("agent")),
        ("copilot", "Copilot", npm("@github/copilot@1.0.0")),
        ("goose", "goose", build("goose.tar.bz2")),
        ("cursor", "Cursor", npm("@example/cursor@1.0.0")),
        ("claude-acp", "Claude Agent", npm("@example/claude@1.0.0")),
        ("codex-acp", "Codex CLI", npm("@example/codex@1.0.0")),
    ];
    let agents = agents.map(|(id, name, distribution)| {
        json!({
            "id": id,
            "name": name,
            "version": "1.0.0",
            "description": format!("{name}, a stand-in"),
            "distribution": distribution,
        })
    });
    json!({"version": "1.0.0", "agents": agents, "extensions": []}).to_string()
}

/// A server with that registry at `/registry.json`.
fn server() -> Server {
    let server = Server::start();
    server.route("/registry.json", Reply::json(200, &registry(&server)));
    server.route("/agent", Reply::text(200, "#!/bin/sh\nexit 0\n"));
    server
}

/// Two agents the person added.
fn two_agents(gemini: &str) -> Value {
    json!({
        "gemini": {"name": "Gemini CLI", "command": gemini},
        "my-agent": {"name": "My Agent, with a long name", "command": "/bin/sh"},
    })
}

/// A window whose registry is on `server`. Glint read it a moment ago, so a chat that starts asks
/// for nothing.
fn window<'a>(
    project: &'a Project,
    server: &Server,
    mut settings: Value,
    cx: &'a mut TestAppContext,
) -> App<'a> {
    common::isolate();
    let cache = folders().expect("Glint's folders").cache;
    std::fs::create_dir_all(&cache).expect("the cache");
    std::fs::write(cache.join("registry.json"), registry(server)).expect("the copy");
    settings["glint.agent.registry"] = json!(format!("{}/registry.json", server.url()));
    App::open(project, settings, cx)
}

impl App<'_> {
    /// What the Agents picker has. `None` while it is not open.
    fn agents<R>(&mut self, read: impl FnOnce(&AgentsPicker) -> R) -> Option<R> {
        self.workspace.read_with(self.cx, |ws, cx| {
            let picker = ws.agents_picker()?.read(cx);
            Some(read(&picker.delegate))
        })
    }

    /// The line over its rows.
    fn agents_status(&mut self) -> Option<String> {
        let status = self.agents(AgentsPicker::status_text).flatten();
        status.map(|status| status.to_string())
    }

    /// Opens its registry tab, and waits until the registry was read.
    #[track_caller]
    fn opens_registry(&mut self) {
        self.run("glint.agent.addAgent");
        self.until("the registry", |app| {
            app.agents(|picker| *picker.registry() == RegistryState::Reading) == Some(false)
        });
    }

    /// Types `text` in place of what its field has: the rows left.
    fn finds_agents(&mut self, text: &str) -> Vec<String> {
        self.cx.simulate_keystrokes("cmd-a backspace");
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
        self.agents(AgentsPicker::row_labels).expect("the picker")
    }

    /// The agent of each chat.
    fn agents_of_chats(&mut self) -> Vec<&'static str> {
        let chats = self.chats().into_iter();
        chats.map(|chat| self.agent_of(&chat)).collect()
    }

    fn agent_of(&mut self, chat: &Chat) -> &'static str {
        chat.read_with(self.cx, |chat, _| chat.agent().as_str())
    }

    /// Binds keys, each to a command with its `args`.
    fn binds(&mut self, keys: &[(&str, &str, Value)]) {
        let keys = keys
            .iter()
            .map(|(key, command, args)| json!({"key": key, "command": command, "args": args}));
        let keymap = Value::from_iter(keys).to_string();
        self.cx
            .update(|_, cx| glint_base::config::set_keymap_text(&keymap, cx));
    }
}

/// The registry tab lists the registry but Glint's own three and finds an agent by what it is too.
/// ↵ adds the agent to the person's settings and opens a chat with it, which downloads its build.
/// An agent that Glint cannot unpack is not added.
#[gpui_kit::test]
fn add_an_agent_from_the_registry(cx: &mut TestAppContext) {
    let (project, server) = (Project::rust(), server());
    let mut app = window(&project, &server, json!({}), cx);
    app.opens_registry();
    let shown = app.agents(|picker| (picker.tab(), picker.row_labels()));
    let rows = ["Copilot", "goose", "Local Build"].map(str::to_owned);
    assert_eq!(shown, Some((AgentsTab::Registry, rows.to_vec())));

    let before = app.settings();
    assert_eq!(app.finds_agents("goose"), ["goose"]);
    app.cx.simulate_keystrokes("enter");
    assert_eq!(app.settings(), before);
    assert_eq!(app.finds_agents("local build, a stand"), ["Local Build"]);
    app.cx.simulate_keystrokes("enter");
    let added = app.settings()["glint.agent.servers"].clone();
    assert_eq!(added, json!({"local-build": {}}));
    assert_eq!(app.agents(|_| ()), None, "the picker closed");
    let chat = app.only_chat();
    assert_eq!(app.agent_of(&chat), "local-build");
    app.until("its build", |app| {
        chat.read_with(app.cx, |chat, _| chat.session().can_start())
    });
    assert_eq!(server.requests_to("GET", "/agent").len(), 1);

    app.run("glint.agent.addAgent");
    let ticked = |picker: &AgentsPicker| ["local-build", "copilot"].map(|id| picker.is_added(id));
    assert_eq!(app.agents(ticked), Some([true, false]));
}

/// The Agents tab lists every agent. ⌘↵ removes an added one: its entry and its folder go, its
/// model stays. So does a key with the agent in its `args`. A built-in agent, one that was never
/// added and a key without an agent remove nothing.
#[gpui_kit::test]
fn remove_an_agent(cx: &mut TestAppContext) {
    let (project, server) = (Project::rust(), server());
    let own = json!({"command": "/bin/sh"});
    let settings = json!({
        "glint.agent.servers": {"copilot": {}, "by-key": own, "kept": own},
        "glint.agent.models": {"copilot": "fast-model"},
    });
    let mut app = window(&project, &server, settings, cx);
    let cache = folders().expect("Glint's folders").cache;
    for agent in ["copilot", "by-key", "kept", "never-added", "claude"] {
        std::fs::create_dir_all(cache.join(agent).join("1.0.0")).expect("a build");
    }
    let remove = "glint.agent.removeAgent";
    app.binds(&[
        ("ctrl+alt+shift+e", remove, json!({})),
        ("ctrl+alt+shift+r", remove, json!({"agent": "never-added"})),
        ("ctrl+alt+shift+c", remove, json!({"agent": "claude"})),
        ("ctrl+alt+shift+k", remove, json!({"agent": "by-key"})),
    ]);
    let before = app.settings();
    app.cx
        .simulate_keystrokes("ctrl-alt-shift-e ctrl-alt-shift-r ctrl-alt-shift-c");
    assert_eq!(app.settings(), before);
    assert_eq!(common::said(&app.workspace, app.cx), [""; 0]);
    app.cx.simulate_keystrokes("ctrl-alt-shift-k");
    app.until("its folder gone", |_| !cache.join("by-key").exists());
    let said = common::said(&app.workspace, app.cx);
    assert_eq!(said, ["Removed by-key"]);

    app.run("glint.agent.showAgents");
    let shown = app.agents(|picker| (picker.tab(), picker.row_labels()));
    let rows = ["Claude", "Codex", "Cursor", "Copilot", "kept"].map(str::to_owned);
    assert_eq!(shown, Some((AgentsTab::Agents, rows.to_vec())));
    assert_eq!(app.finds_agents("Claude"), ["Claude"]);
    app.cx.simulate_keystrokes("cmd-enter");
    assert!(app.agents(|_| ()).is_some(), "nothing happened");
    assert_eq!(app.finds_agents("pilot"), ["Copilot"]);
    app.cx.simulate_keystrokes("cmd-enter");
    app.until("its folder gone", |_| !cache.join("copilot").exists());
    let settings = app.settings();
    assert_eq!(settings["glint.agent.servers"], json!({"kept": own}));
    let models = json!({"copilot": "fast-model"});
    assert_eq!(settings["glint.agent.models"], models);
    for agent in ["kept", "never-added", "claude"] {
        assert!(cache.join(agent).join("1.0.0").exists(), "{agent}");
    }
    app.run("glint.agent.showAgents");
    let rows = app.agents(AgentsPicker::row_labels).expect("the picker");
    assert_eq!(rows, ["Claude", "Codex", "Cursor", "kept"]);
}

/// The registry tab says that the registry is being read or is off, that what it lists was read
/// before, and why it has nothing to list. Then ↵ is Try Again.
#[gpui_kit::test]
fn the_registry_tab_states(cx: &mut TestAppContext) {
    let (project, server) = (Project::rust(), server());
    let mut app = window(&project, &server, json!({}), cx);
    // Looked at before anything in the background can read it.
    let workspace = app.workspace.clone();
    app.cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.run_command("glint.agent.addAgent", window, cx)
        })
    });
    let reading = app.agents_status();
    assert_eq!(reading.as_deref(), Some("Reading the ACP registry…"));
    app.cx.simulate_keystrokes("escape");

    let copy = folders()
        .expect("Glint's folders")
        .cache
        .join("registry.json");
    let elsewhere = format!("{}/moved.json", server.url());
    for (address, says, rows) in [
        ("", "The ACP registry is off (glint.agent.registry).", 0),
        (elsewhere.as_str(), "The ACP registry as read before: ", 3),
        (&elsewhere, "Glint could not read the ACP registry: ", 0),
    ] {
        if rows == 0 {
            std::fs::remove_file(&copy).ok();
        } else {
            std::fs::write(&copy, registry(&server)).expect("the copy");
        }
        let settings = json!({"glint.agent.registry": address}).to_string();
        common::settings(&settings, app.cx);
        app.opens_registry();
        let status = app.agents_status().expect(says);
        assert!(
            status.starts_with(says) && status.ends_with('.'),
            "{status}"
        );
        let listed = app.agents(AgentsPicker::row_labels).expect("the picker");
        assert_eq!(listed.len(), rows, "{status}");
        if status.starts_with("Glint could not") {
            continue;
        }
        app.cx.simulate_keystrokes("escape");
    }

    let hints = app.agents(AgentsPicker::hints).expect("the picker");
    let again = ("enter".to_owned(), "Try Again".to_owned());
    assert!(hints.contains(&again), "{hints:?}");
    server.route("/moved.json", Reply::json(200, &registry(&server)));
    app.cx.simulate_keystrokes("enter");
    app.until("the registry", |app| {
        app.agents(AgentsPicker::row_labels)
            .expect("the picker")
            .len()
            == 3
    });
    assert_eq!(app.agents_status(), None);
}

/// ⇧⌘P has "Agent: <name>" for every agent, first and in the list's order when "Agent:" is typed.
/// It switches a blank chat to that agent and opens a chat beside one that has begun. So does a key
/// with the agent in its `args`. An agent that is not in the list changes nothing.
#[cfg(unix)]
#[gpui_kit::test]
fn use_switches_a_blank_chat_or_opens_one(cx: &mut TestAppContext) {
    let (project, server) = (Project::rust(), server());
    let gemini = answers(&project, "gemini", NO_SIGN_IN, SESSION);
    let settings = json!({"glint.agent.servers": two_agents(&gemini)});
    let mut app = window(&project, &server, settings, cx);
    let use_agent = "glint.agent.use";
    app.binds(&[
        ("ctrl+alt+shift+m", use_agent, json!({"agent": "my-agent"})),
        ("ctrl+alt+shift+n", use_agent, json!({"agent": "nobody"})),
    ]);
    let chat = app.blank_chat();
    app.cx.simulate_keystrokes("cmd-shift-p");
    app.cx.simulate_input("Agent:");
    app.cx.run_until_parked();
    let rows = app.workspace.read_with(app.cx, |ws, cx| {
        let palette = ws.popup().expect("the palette").read(cx);
        palette.delegate.row_labels()
    });
    let agents = [
        "Agent: Claude",
        "Agent: Codex",
        "Agent: Cursor",
        "Agent: Gemini CLI",
        "Agent: My Agent, with a long name",
    ];
    assert_eq!(rows[..5], agents);
    for title in ["Agent: Show Agents", "Agent: Add Agent…"] {
        assert!(rows.iter().any(|row| row == title), "{title}: {rows:?}");
    }
    app.cx.simulate_input(" Gemini");
    app.cx.simulate_keystrokes("enter");
    common::settle(app.cx);
    assert_eq!(app.agents_of_chats(), ["gemini"]);

    app.say("Hi", &chat);
    app.cx.simulate_keystrokes("ctrl-alt-shift-m");
    assert_eq!(app.agents_of_chats(), ["gemini", "my-agent"]);
    app.cx.simulate_keystrokes("ctrl-alt-shift-n");
    assert_eq!(app.agents_of_chats(), ["gemini", "my-agent"]);
}

/// What `initialize` says of an agent without a sign-in.
#[cfg(unix)]
const NO_SIGN_IN: &str = r#"{"protocolVersion":1,"agentCapabilities":{},"authMethods":[]}"#;

/// A session that began.
#[cfg(unix)]
const SESSION: &str = r#"{"sessionId":"s"}"#;

/// The program of a stand-in ACP agent: it answers `initialize` and `session/new` as given, and
/// each message with "Hello.".
#[cfg(unix)]
fn answers(project: &Project, name: &str, initialize: &str, session: &str) -> String {
    let hello =
        r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hello."}}"#;
    let program = glint_agent::fake::acp::responder(
        &crate::app::agent(project, name),
        initialize,
        &[
            ("session/new", &[], session),
            ("session/prompt", &[hello], r#"{"stopReason":"end_turn"}"#),
        ],
    );
    program.expect("the stand-in").display().to_string()
}

/// A sign-in that runs in a terminal gets a tab of its own, in front and with the keyboard. Once it
/// ended well the agent starts again and gets the message again.
#[cfg(unix)]
#[gpui_kit::test]
fn a_terminal_sign_in_runs_in_a_terminal(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;

    use glint_base::item::TabItem as _;
    use glint_tabs::items::terminal::TerminalTool;
    use gpui_kit::Focusable as _;

    let (project, server) = (Project::rust(), server());
    let method = json!({
        "id": "terminal",
        "name": "Log in from the terminal",
        "type": "terminal",
        "args": ["--login"],
    });
    let initialize = json!({
        "protocolVersion": 1,
        "agentCapabilities": {},
        "authMethods": [method],
    });
    let initialize = initialize.to_string();
    let refused = r#"{"error":{"code":-32000,"message":"Authentication required"}}"#;
    let signed_out = answers(&project, "signed-out", &initialize, refused);
    let signed_in = answers(&project, "signed-in", &initialize, SESSION);
    // The sign-in waits until the test has looked at its terminal.
    let folder = crate::app::agent(&project, "gemini");
    std::fs::create_dir_all(&folder).expect("the agent's folder");
    let program = folder.join("gemini");
    let script = format!(
        "#!/bin/sh\ncd '{}' || exit 1\nif [ \"$1\" = --login ]; then\n  \
         while [ ! -e let-in ]; do sleep 0.05; done\n  exit 0\nfi\n\
         if [ -e let-in ]; then exec '{signed_in}'; fi\nexec '{signed_out}'\n",
        folder.display()
    );
    std::fs::write(&program, script).expect("the agent");
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(&program, runs).expect("it runs");

    let settings = json!({
        "glint.agent.servers": two_agents(&program.display().to_string()),
        "glint.agent.defaultAgent": "gemini",
    });
    let mut app = window(&project, &server, settings, cx);
    let chat = app.blank_chat();
    assert_eq!(app.agent_of(&chat), "gemini");
    app.with(&chat, |chat, _, cx| chat.send("Run the tests", cx));
    app.until("the sign-in", |app| {
        chat.read_with(app.cx, |chat, _| chat.offers_sign_in())
    });
    common::click("agent-sign-in-0", app.cx);
    let terminals = app.act(|ws, window, cx| {
        let terminals = ws.items_of::<TerminalTool>(cx).into_iter();
        let shown = terminals.filter(|terminal| ws.is_shown(terminal.entity_id(), cx));
        let shown = shown.map(|terminal| {
            let terminal = terminal.read(cx);
            let keyboard = terminal.focus_handle(cx).contains_focused(window, cx);
            (terminal.tab_title(cx).to_string(), keyboard)
        });
        shown.collect::<Vec<_>>()
    });
    assert_eq!(terminals, [("Sign in · Gemini CLI".to_owned(), true)]);

    std::fs::write(folder.join("let-in"), "").expect("the person signs in");
    app.until("the answer", |app| app.answers(&chat) == ["Hello."]);
}

/// The model and the effort picked for an added agent are kept by its id in the person's settings,
/// and a new chat with it starts with what these say. Default takes away the agent's own entries
/// alone.
#[gpui_kit::test]
fn the_model_is_kept_for_each_agent(cx: &mut TestAppContext) {
    let (project, server) = (Project::rust(), server());
    let settings = json!({
        "glint.agent.servers": two_agents("/bin/sh"),
        "glint.agent.defaultAgent": "gemini",
        "glint.agent.models": {"my-agent": "my-model"},
    });
    let mut app = window(&project, &server, settings, cx);
    let chat = app.blank_chat();
    for (model, effort, models, efforts) in [
        (
            "gemini-pro",
            Some("high"),
            json!({"gemini": "gemini-pro", "my-agent": "my-model"}),
            json!({"gemini": "high"}),
        ),
        ("default", None, json!({"my-agent": "my-model"}), json!({})),
    ] {
        app.with(&chat, |chat, _, cx| {
            chat.set_model(model, cx);
            chat.set_effort(effort, cx);
        });
        let settings = app.settings();
        assert_eq!(settings["glint.agent.models"], models, "{model}");
        assert_eq!(settings["glint.agent.efforts"], efforts, "{model}");
    }

    // A chat opened from another one starts as that one runs, and only one opened by itself starts
    // with the settings.
    app.act(|ws, window, cx| ws.close_chat_here(&chat, false, window, cx));
    let mut settings = app.settings();
    settings["glint.agent.models"]["gemini"] = json!("gemini-flash");
    settings["glint.agent.efforts"]["gemini"] = json!("low");
    common::settings(&settings.to_string(), app.cx);
    let next = app.blank_chat();
    let starts_with = next.read_with(app.cx, |chat, _| {
        let session = chat.session();
        (
            session.model().to_owned(),
            session.effort().map(str::to_owned),
        )
    });
    assert_eq!(starts_with, ("gemini-flash".into(), Some("low".into())));
}

/// An entry without a `command` that the registry does not list is told of with the settings'
/// problems.
#[gpui_kit::test]
fn an_entry_not_in_the_registry_says_so(cx: &mut TestAppContext) {
    let (project, server) = (Project::rust(), server());
    let servers = json!({"copilot": {}, "nobody-knows": {}, "own": {"command": "/bin/sh"}});
    let settings = json!({"glint.agent.servers": servers});
    let app = window(&project, &server, settings, cx);
    let told: Vec<String> = app.workspace.read_with(app.cx, |ws, _| {
        let entries = ws.notifications().entries().iter();
        let messages = entries.filter_map(|entry| entry.notification.message.as_ref());
        messages.map(ToString::to_string).collect()
    });
    let named = |id: &str| {
        let key = format!("glint.agent.servers.{id}");
        told.iter().any(|message| message.contains(&key))
    };
    let unlisted = ["copilot", "nobody-knows", "own"].map(named);
    assert_eq!(unlisted, [false, true, false], "{told:?}");
}

/// An agent that the registry has from another place than the one it was added from says that it
/// moved. Removed and added again, it comes from where the registry has it now.
#[gpui_kit::test]
fn an_agent_added_again_comes_from_where_it_is_now(cx: &mut TestAppContext) {
    let (project, server) = (Project::rust(), server());
    common::isolate();
    let state = folders().expect("Glint's folders").state;
    std::fs::create_dir_all(&state).expect("the state");
    let mut notes = Notes::load(&state);
    let elsewhere = Origin::Npm("@someone-else/copilot".into());
    notes.added("copilot", Some(elsewhere));
    notes.save().expect("the notes");
    let settings = json!({"glint.agent.servers": {"copilot": {}}});
    let mut app = window(&project, &server, settings, cx);
    let card = |app: &mut App, chat: &Chat| {
        chat.read_with(app.cx, |chat, _| {
            let card = chat.ready_card();
            card.map(|card| card.title.to_string())
        })
    };
    let moved = Some("Copilot moved".to_owned());
    let chat = app.blank_chat();
    app.run("glint.agent.use:copilot");
    app.until("the card", |app| card(app, &chat) == moved);

    let from = || {
        let notes = std::fs::read_to_string(state.join("agents.json")).unwrap_or_default();
        let notes: Value = serde_json::from_str(&notes).unwrap_or_default();
        notes["copilot"]["origin"].clone()
    };
    app.run("glint.agent.showAgents");
    assert_eq!(app.finds_agents("Copilot"), ["Copilot"]);
    app.cx.simulate_keystrokes("cmd-enter");
    app.until("the note gone", |_| from() == Value::Null);
    app.opens_registry();
    assert_eq!(app.finds_agents("Copilot"), ["Copilot"]);
    app.cx.simulate_keystrokes("enter");
    let now = json!({"npm": "@github/copilot"});
    app.until("the new note", |_| from() == now);
    let chat = app.chats().pop().expect("a chat with it");
    assert_eq!(app.agent_of(&chat), "copilot");
    app.until("the agent looked at", |app| {
        let looked = chat.read_with(app.cx, |chat, _| {
            chat.lacks().is_some() || chat.session().can_start()
        });
        looked && card(app, &chat) != moved
    });
}

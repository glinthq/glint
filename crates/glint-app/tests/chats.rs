//! An agent's chat in Glint's window: its tabs, what the rows and links of a reply do there, how it
//! comes back, and an agent that is not installed. What a chat does by itself is tested beside its
//! view (glint-agent-ui).

#![cfg(unix)]

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_agent::fake::{self, Step, codex as server, workflow};
use glint_agent::history::SessionSummary;
use glint_agent::{Agent, EntryKind, PermissionMode};
use glint_agent_ui::agent::ChatPreferences;
use glint_app::workspace::IslandRef;
use glint_app::workspace::pane::DropTarget;
use glint_base::item::TabItem as _;
use glint_base::tools::Dock;
use glint_editor::Editor;
use glint_tabs::chats::RowActionKind;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::terminal::TerminalTool;
use glint_tabs::items::tools::AgentItem;
use gpui_kit::base::TextSelection;
use gpui_kit::{App as Cx, Bounds, Modifiers, MouseButton, Pixels, TestAppContext, point, px};
use serde_json::{Value, json};

use crate::app::{App, Chat, RESULT, agent, replies};
use crate::common::{self, Project, keys, typed};

const MAIN: &str = "fn main() {\n    let answer = 42;\n    println!(\"{answer}\");\n}\n";

fn draft(app: &mut App, chat: &Chat) -> String {
    chat.read_with(app.cx, |chat, cx| chat.draft(cx))
}

/// The names of the chats' tabs, in their order.
fn titles(app: &mut App) -> Vec<String> {
    app.workspace.read_with(app.cx, |ws, cx| {
        let tabs = ws.items_of::<AgentItem>(cx);
        let titles = tabs.iter().map(|tab| tab.read(cx).tab_title(cx));
        titles.map(|title| title.to_string()).collect()
    })
}

/// The agent of each chat, in the order of their tabs.
fn agents(app: &mut App) -> Vec<Agent> {
    let chats = app.chats();
    let agents = chats
        .iter()
        .map(|chat| chat.read_with(app.cx, |chat, _| chat.agent()));
    agents.collect()
}

/// Those of `commands` (chats' own, without "glint.agent.") that ⇧⌘P lists now.
fn listed<'c>(app: &mut App, commands: &[&'c str]) -> Vec<&'c str> {
    let all = app.act(|ws, _, cx| ws.palette_commands(cx));
    let listed = |command: &&str| all.contains(&format!("glint.agent.{command}"));
    commands.iter().copied().filter(listed).collect()
}

/// The numbers of the entries of `chat` that `of` picks, as the ids of their rows have them.
fn entries(app: &mut App, chat: &Chat, of: impl Fn(&EntryKind) -> bool) -> Vec<u64> {
    chat.read_with(app.cx, |chat, _| {
        let entries = chat.session().thread().entries().iter();
        let picked = entries.filter(|entry| of(&entry.kind));
        picked.map(|entry| entry.id.0).collect()
    })
}

/// Where what is drawn as `selector` is, when it is drawn.
fn drawn(app: &mut App, selector: &str) -> Option<Bounds<Pixels>> {
    common::frame(app.cx);
    app.cx.debug_bounds(selector.to_owned().leak())
}

fn press(app: &mut App, selector: &str) {
    let bounds = drawn(app, selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    app.cx.simulate_click(bounds.center(), Modifiers::none());
    common::settle(app.cx);
}

/// The files open in editors, and where the caret is in each.
fn files(app: &mut App) -> Vec<(PathBuf, usize)> {
    app.workspace.read_with(app.cx, |ws, cx| {
        let editors = ws.items_of::<EditorItem>(cx).into_iter();
        let files = editors.map(|editor| {
            let editor = editor.read(cx);
            let path = editor.project_path(cx).expect("a file of the project");
            (path, editor.caret_range(cx).start)
        });
        files.collect()
    })
}

/// What was typed into the terminal, which is open once something was.
fn typed_in_terminal(app: &mut App) -> Option<String> {
    let terminals = app
        .workspace
        .read_with(app.cx, |ws, cx| ws.items_of::<TerminalTool>(cx));
    let terminal = terminals.first()?;
    app.cx.update(|_, cx| {
        let view = terminal.read(cx).view().expect("its view").clone();
        let written = view.update(cx, |view, _| view.terminal_mut().take_written());
        Some(String::from_utf8_lossy(&written).into_owned())
    })
}

/// ⌘L opens a chat with the editor's selection in its field; once there is one, it goes to the
/// chat in sight. New Chat opens a tab right after the chat it is asked from, which runs as that
/// one does. A past chat takes a blank tab, and is the tab it has already.
#[gpui_kit::test]
fn cmd_l_opens_one_chat_and_chats_sit_side_by_side_in_tabs(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/main.rs", MAIN)]);
    let main = project.path("src/main.rs");
    let mut app = App::open(&project, json!({}), cx);
    app.open_file(&main);
    keys("cmd-a cmd-l", app.cx);
    let first = app.only_chat();
    typed("why?", app.cx);
    assert_eq!(draft(&mut app, &first), "@src/main.rs#L1-4 why?");
    // Pressed again, now in the chat's field, it adds only what the message does not hold.
    for (held, adds) in [
        ("@src/main.rs#L1-4 why?", false),
        ("See @src/main.rs#L1-4, it hangs", false),
        ("", true),
        ("@src/main.rs#L1-40", true),
        ("@src/main.rs", true),
    ] {
        app.with(&first, |chat, window, cx| chat.set_draft(held, window, cx));
        keys("cmd-l", app.cx);
        let now = draft(&mut app, &first);
        assert_eq!(now != held, adds, "{held:?} became {now:?}");
        assert!(now.contains("@src/main.rs#L1-4"), "{now:?}");
    }
    assert_eq!(app.chats(), std::slice::from_ref(&first));
    let last = app.new_by(|app| app.run("glint.agent.newChat"));

    app.bring_to_front(&first);
    app.talk_to("first", &[replies("On it.")], &first);
    let runs = ChatPreferences {
        mode: PermissionMode::Plan,
        model: "sonnet".into(),
        ..ChatPreferences::default()
    };
    app.with(&first, |chat, _, cx| chat.set_preferences(&runs, cx));
    app.say("Rename the config loader\nand its tests", &first);
    let second = app.new_by(|app| app.run("glint.agent.newChat"));
    assert_eq!(app.chats(), [first.clone(), second.clone(), last]);
    assert_eq!(titles(&mut app), ["Rename the config…", "Agent", "Agent"]);
    assert!(app.in_sight(&second));
    let as_first = second.read_with(app.cx, |chat, _| chat.preferences());
    let as_picked = ChatPreferences {
        fast: Some(false),
        ..runs
    };
    assert_eq!(as_first, as_picked);

    project.write(
        "past.jsonl",
        json!({"type": "user", "sessionId": "past-1",
            "message": {"role": "user", "content": "Explain the keymap"}})
        .to_string(),
    );
    let past = SessionSummary {
        id: "past-1".into(),
        title: "Explain the keymap".into(),
        modified: SystemTime::now(),
        path: project.path("past.jsonl"),
        agent: Agent::Claude,
        folder: project.root().to_path_buf(),
        branch: None,
        profile: None,
        machine: None,
    };
    for asked_from in [&second, &first] {
        app.bring_to_front(asked_from);
        let from = Some(app.tab(asked_from));
        app.act(|ws, window, cx| {
            ws.open_agent_chat_beside(from, Some(past.clone()), None, None, window, cx)
        });
        app.until("the past chat", |app| {
            app.said(&second) == ["Explain the keymap"]
        });
        assert_eq!(app.chats().len(), 3);
        assert!(app.in_sight(&second));
    }

    app.open_file(&main);
    keys("cmd-l", app.cx);
    typed("here", app.cx);
    assert!(draft(&mut app, &second).ends_with("here"));
    assert_eq!(app.chats().len(), 3);
}

/// What the rows of a reply do in the window. The steps between two messages are one row, which a
/// click opens and folds; a change's own row folds its diff, whose header opens the file at the
/// change; and a shell block goes to the clipboard and into the terminal.
#[gpui_kit::test]
fn a_replys_steps_changes_and_shell_block_act_in_the_window(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/main.rs", MAIN)]);
    let main = project.path("src/main.rs");
    let path = main.display().to_string();
    let step = |id: &str, name: &str, input: Value, result: Value| {
        let call = json!([{"type": "tool_use", "id": id, "name": name, "input": input}]);
        let done = json!([{"type": "tool_result", "tool_use_id": id, "content": "ok"}]);
        [
            json!({"type": "assistant", "message": {"id": "m1", "content": call}}),
            json!({"type": "user", "message": {"role": "user", "content": done},
                "tool_use_result": result}),
        ]
        .map(|line| Step::Say(line.to_string()))
    };
    let (old, new) = ("    let answer = 42;", "    let answer = 43;");
    let edit = json!({"file_path": path, "old_string": old, "new_string": new});
    let patch = json!({"filePath": path, "structuredPatch": [{"oldStart": 2, "oldLines": 1,
        "newStart": 2, "newLines": 1, "lines": [format!("-{old}"), format!("+{new}")]}]});
    let command = "cargo run --release -p glint-app -- .";
    let turn = [
        &step("t1", "Read", json!({"file_path": path}), Value::Null)[..],
        &step("t2", "Bash", json!({"command": "cargo test"}), Value::Null),
        &step("t3", "Edit", edit, patch),
        &replies(&format!("Run it again:\n\n```bash\n{command}\n```\n")),
    ]
    .concat();
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.new_chat("steps", &[turn]);
    app.say("Make the answer 43", &chat);

    let steps = entries(&mut app, &chat, |kind| matches!(kind, EntryKind::Tool(_)));
    let [row, header] = [("steps", 0), ("file", 2)].map(|(of, at)| {
        let step = steps[at];
        format!("agent-{of}-{step}")
    });
    let lines: Vec<String> = steps.iter().map(|id| format!("agent-line-{id}")).collect();
    let shown = |app: &mut App| -> Vec<bool> {
        let rows = lines.iter().chain([&header]);
        rows.map(|row| drawn(app, row).is_some()).collect()
    };
    assert_eq!(shown(&mut app), [false; 4]);
    press(&mut app, &row);
    assert_eq!(shown(&mut app), [true; 4]);
    press(&mut app, &lines[2]);
    assert_eq!(shown(&mut app), [true, true, true, false]);
    press(&mut app, &lines[2]);
    assert_eq!(shown(&mut app), [true; 4]);
    assert!(files(&mut app).is_empty());
    press(&mut app, &header);
    let change = MAIN.find(old).expect("the second line");
    assert_eq!(files(&mut app), [(main, change)]);
    press(&mut app, &row);
    assert_eq!(shown(&mut app), [false; 4]);

    press(&mut app, "copy");
    let copied = app.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(command));
    assert_eq!(typed_in_terminal(&mut app), None);
    press(&mut app, "run");
    assert_eq!(typed_in_terminal(&mut app), Some(format!("{command}\r")));
}

/// A click on a link to a file in a reply opens the file at the line it names, also when the
/// pointer trembles between the press and the release: a text view took any such move for a
/// selection, and links took several tries. A drag selects the text and opens nothing.
#[gpui_kit::test]
fn a_file_link_in_a_reply_opens_the_file(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/main.rs", MAIN)]);
    let mut app = App::open(&project, json!({}), cx);
    let reply = "[main.rs:3](src/main.rs:3) prints the answer.";
    let chat = app.new_chat("links", &[replies(reply)]);
    app.say("Where is the answer printed?", &chat);
    let replies = entries(&mut app, &chat, |kind| {
        matches!(kind, EntryKind::Text { .. })
    });
    let reply = drawn(&mut app, &format!("agent-reply-{}", replies[0])).expect("the reply");
    let link = reply.origin + point(px(20.), px(9.));
    let line = (
        project.path("src/main.rs"),
        MAIN.find("    println").expect("the third line"),
    );
    for (right, down, opens) in [
        (0., 0., true),
        (4., 0., true),
        (0., 4., true),
        (30., 0., false),
        // This one drops the selection too.
        (0., 0., true),
    ] {
        let left = MouseButton::Left;
        app.cx.simulate_mouse_down(link, left, Modifiers::none());
        let mut at = link;
        for part in [0.5, 1.] {
            at = link + point(px(right * part), px(down * part));
            app.cx
                .simulate_mouse_move(at, Some(left), Modifiers::none());
            // A frame between the pointer's events, as a real window has.
            common::frame(app.cx);
        }
        app.cx.simulate_mouse_up(at, left, Modifiers::none());
        common::settle(app.cx);
        let moved = format!("moved by {right}, {down}");
        let opened = files(&mut app);
        assert_eq!(opened.len(), usize::from(opens), "{moved}");
        assert!(opened.iter().all(|file| file == &line), "{moved}");
        let selected = app.cx.update(TextSelection::selected_text);
        assert_eq!(selected.trim().is_empty(), opens, "{moved}: {selected:?}");
        app.act(|ws, window, cx| {
            for editor in ws.items_of::<EditorItem>(cx) {
                ws.close_item(editor.entity_id(), window, cx);
            }
        });
    }
    // A file that is not there is left alone.
    app.with(&chat, |chat, _, cx| chat.open_link("src/gone.rs:12", cx));
    common::settle(app.cx);
    assert!(files(&mut app).is_empty());
}

/// A chat comes back with its conversation, read again from Claude Code's transcript, its name and
/// how it ran: with ⇧⌘T where it was, and after a restart. ⇧⌘T brings back what was closed last
/// first, a blank chat is nothing to bring back, and a chat takes the blank one that is there.
/// Without its transcript a chat is blank, and runs as it did.
#[gpui_kit::test]
fn a_chat_comes_back_after_a_restart_and_after_shift_cmd_t(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/main.rs", MAIN)]);
    let main = project.path("src/main.rs");
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.new_chat("keep-1", &[replies("Renamed.")]);
    let runs = ChatPreferences {
        mode: PermissionMode::Plan,
        model: "sonnet".into(),
        effort: Some("high".into()),
        fast: Some(true),
        ..ChatPreferences::default()
    };
    app.with(&chat, |chat, _, cx| chat.set_preferences(&runs, cx));
    let text = "Rename the config loader";
    app.say(text, &chat);
    let layout = app.act(|ws, _, cx| ws.serialize_layout(cx));
    // The transcript, which the stand-in does not write, in the test's own folder.
    let kept = chat.read_with(app.cx, |chat, _| chat.saved_state());
    let transcript = PathBuf::from(kept["transcript"].as_str().expect("its place"));
    assert!(transcript.starts_with(common::isolate()));
    let lines = [("user", json!(text)), {
        let reply = json!([{"type": "text", "text": "Renamed."}]);
        ("assistant", reply)
    }]
    .map(|(role, content)| {
        json!({"type": role, "sessionId": "keep-1",
            "message": {"id": "m1", "role": role, "content": content}})
        .to_string()
    });
    let folder = transcript.parent().expect("a folder");
    std::fs::create_dir_all(folder).expect("Claude Code's folder");
    std::fs::write(&transcript, lines.join("\n")).expect("the transcript");
    let back = |app: &mut App| -> Chat {
        app.until("the conversation", |app| {
            let chat = app.only_chat();
            !app.answers(&chat).is_empty()
        });
        let chat = app.only_chat();
        assert_eq!(app.said(&chat), [text]);
        assert_eq!(app.answers(&chat), ["Renamed."]);
        assert_eq!(titles(app), ["Rename the config…"]);
        let (session, ran) = chat.read_with(app.cx, |chat, _| {
            let session = chat.session().session_id().map(str::to_owned);
            (session, chat.preferences())
        });
        assert_eq!(session.as_deref(), Some("keep-1"));
        assert_eq!(ran, runs);
        chat
    };
    let reopen = "workbench.action.reopenClosedEditor";

    let tab = app.tab(&chat);
    app.act(|ws, window, cx| {
        let left = IslandRef::Dock(Dock::Left);
        let right = ws.dock(Dock::Right).pane.read(cx).id();
        ws.move_item(tab, right, left, DropTarget::Center, window, cx);
    });
    app.close(chat);
    keys("cmd-shift-t", app.cx);
    let chat = back(&mut app);
    let tab = app.tab(&chat);
    let left = app.act(|ws, _, cx| ws.dock(Dock::Left).pane.read(cx).index_of(tab));
    assert!(left.is_some());
    app.run(reopen);
    assert_eq!(app.chats(), std::slice::from_ref(&chat));

    app.close(chat);
    let root = project.root();
    app.act(|ws, window, cx| ws.apply_layout(&layout, root, window, cx));
    let chat = back(&mut app);
    let blank = app.blank_chat();
    app.close(blank);
    app.run(reopen);
    assert_eq!(app.chats(), std::slice::from_ref(&chat));

    app.open_file(&main);
    app.run("workbench.action.closeActiveEditor");
    app.close(chat);
    let blank = app.blank_chat();
    app.run(reopen);
    assert_eq!(back(&mut app), blank);
    assert!(files(&mut app).is_empty());
    app.run(reopen);
    assert_eq!(files(&mut app), [(main, 0)]);

    std::fs::remove_file(&transcript).expect("the transcript is gone");
    app.close(blank);
    app.act(|ws, window, cx| ws.apply_layout(&layout, root, window, cx));
    let chat = app.only_chat();
    common::settle(app.cx);
    let (blank, ran) = chat.read_with(app.cx, |chat, _| (chat.is_blank(), chat.preferences()));
    assert!(blank);
    assert_eq!(ran, runs);
}

/// A chat with Codex. A blank chat takes the agent in place; one with a conversation keeps it, and
/// the other agent opens beside it. After a restart Codex itself gives the conversation back, and
/// Chats has Codex's other threads, which it renames and archives through Codex.
#[gpui_kit::test]
fn a_codex_chat_runs_a_turn_and_comes_back(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/main.rs", MAIN)]);
    let steps = [
        server::handshake(true),
        server::thread("th-1"),
        server::turn(5, "turn-1"),
        server::says("msg-1", "It is 43 now."),
        server::turn_ended("turn-1"),
    ];
    let program = fake::write(&agent(&project, "codex"), &steps.concat()).expect("a stand-in");
    let mut app = App::open(&project, json!({"glint.agent.codexPath": program}), cx);
    let chat = app.blank_chat();
    assert_eq!(agents(&mut app), [Agent::Claude]);
    app.with(&chat, |chat, window, cx| {
        chat.set_agent(Agent::Codex, window, cx)
    });
    assert_eq!(agents(&mut app), [Agent::Codex]);
    app.say("Make the answer 43", &chat);
    assert_eq!(app.answers(&chat), ["It is 43 now."]);

    let other = app.new_by(|app| {
        app.with(&chat, |chat, window, cx| {
            chat.set_agent(Agent::Claude, window, cx)
        })
    });
    assert_eq!(app.said(&other), Vec::<String>::new());
    app.bring_to_front(&chat);
    app.new_by(|app| app.run("glint.agent.newChat"));
    let all = [Agent::Codex, Agent::Codex, Agent::Claude];
    assert_eq!(agents(&mut app), all);

    // The Codex of the next start answers by method.
    let layout = app.act(|ws, _, cx| ws.serialize_layout(cx));
    let ago = |days: u64| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        (now.expect("after 1970") - Duration::from_secs(days * 86_400)).as_secs()
    };
    let threads = json!({"data": [
        {"id": "th-1", "name": "Make the answer 43", "preview": "Make the answer 43",
            "updatedAt": ago(0), "path": "/c/th-1.jsonl"},
        {"id": "th-2", "name": "", "preview": "Explain the keymap",
            "updatedAt": ago(3), "path": "/c/th-2.jsonl"},
    ]});
    let asked = json!([{"type": "text", "text": "Make the answer 43"}]);
    let turn = json!({"id": "turn-1", "status": "completed", "items": [
        {"type": "userMessage", "id": "u1", "content": asked},
        {"type": "agentMessage", "id": "m1", "text": "It is 43 now."},
    ]});
    let recorded = json!({"thread": {"id": "th-1", "turns": [turn]}});
    let later = agent(&project, "codex-later");
    let program = server::responder(
        &later,
        &[
            ("thread/list", &threads.to_string()),
            ("thread/read", &recorded.to_string()),
            ("thread/name/set", "{}"),
            ("thread/archive", "{}"),
        ],
    );
    let settings = json!({"glint.agent.codexPath": program.expect("a stand-in")});
    common::settings(&settings.to_string(), app.cx);
    drop((chat, other));
    for chat in app.chats() {
        app.close(chat);
    }
    assert!(app.chats().is_empty());
    let root = project.root();
    app.act(|ws, window, cx| ws.apply_layout(&layout, root, window, cx));
    app.until("the thread", |app| {
        app.chats()
            .first()
            .is_some_and(|chat| app.answers(chat) == ["It is 43 now."])
    });
    assert_eq!(agents(&mut app), all);
    let chat = app.chats().remove(0);
    assert_eq!(app.said(&chat), ["Make the answer 43"]);
    assert_eq!(titles(&mut app)[0], "Make the answer 43");
    assert!(!app.runs(&chat));

    // The app asks the agents for their chats ahead; tests leave that off, as it starts them.
    glint_agent_ui::agent::read_chats_ahead(true);
    let list = app.act(|ws, window, cx| {
        ws.show_chats(window, cx);
        ws.chats_lists(cx).first().cloned().expect("Chats")
    });
    // The past chats: the one that is open is no such.
    let past = |app: &mut App| -> Vec<(usize, String)> {
        list.update(app.cx, |list, cx| {
            let rows = list.rows(cx).into_iter().enumerate();
            let past = rows.filter(|(_, row)| row.state.is_none());
            past.map(|(at, row)| (at, row.title)).collect()
        })
    };
    let row = |app: &mut App, title: &str| -> usize {
        app.until(title, |app| past(app).iter().any(|(_, row)| row == title));
        let rows = past(app);
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows[0].0
    };
    let at = row(&mut app, "Explain the keymap");
    glint_agent_ui::agent::read_chats_ahead(false);
    app.cx.update(|window, cx| {
        list.update(cx, |list, cx| {
            list.run_row_action(at, RowActionKind::Rename, window, cx)
        })
    });
    keys("cmd-a", app.cx);
    typed("The keymap, explained", app.cx);
    keys("enter", app.cx);
    let at = row(&mut app, "The keymap, explained");
    app.cx.update(|window, cx| {
        list.update(cx, |list, cx| {
            list.run_row_action(at, RowActionKind::Trash, window, cx)
        })
    });
    app.until("the thread to go", |app| past(app).is_empty());
    let asked = |method: &str| {
        let lines = fake::received(&later).into_iter();
        let lines = lines.filter_map(|line| serde_json::from_str::<Value>(&line).ok());
        let asked = lines.filter(|line| line["method"] == method);
        asked.map(|line| line["params"].clone()).collect::<Vec<_>>()
    };
    app.until("Codex to archive it", |_| {
        !asked("thread/archive").is_empty()
    });
    let name = json!({"threadId": "th-2", "name": "The keymap, explained"});
    assert_eq!(asked("thread/name/set"), [name]);
    assert_eq!(asked("thread/archive"), [json!({"threadId": "th-2"})]);
}

/// A chat whose agent is not installed stays a blank chat, with the agents to choose from and a
/// card that installs it in the terminal; so does a new chat beside it. Once the agent is there and
/// nobody is signed in, the card asks for that, and Codex takes an API key too.
#[gpui_kit::test]
fn a_missing_agent_offers_its_install_then_a_sign_in(cx: &mut TestAppContext) {
    let project = Project::new(&[("src/main.rs", MAIN)]);
    let codex = agent(&project, "codex");
    let missing = codex.join("fake-claude").display().to_string();
    let mut app = App::open(&project, json!({"glint.agent.codexPath": missing}), cx);
    let chat = app.blank_chat();
    app.with(&chat, |chat, window, cx| {
        chat.set_agent(Agent::Codex, window, cx)
    });
    let offers = |app: &mut App, chat: &Chat| {
        chat.update(app.cx, |chat, cx| {
            chat.pump_sign_in(cx);
            (chat.offers_install(), chat.offers_sign_in())
        })
    };
    let beside = app.new_by(|app| {
        app.until("the search for Codex", |app| offers(app, &chat).0);
        app.run("glint.agent.newChat")
    });
    for chat in [beside, chat.clone()] {
        app.bring_to_front(&chat);
        app.until("the search for Codex", |app| offers(app, &chat).0);
        assert!(chat.read_with(app.cx, |chat, _| chat.is_blank()));
        for card in ["agent-card-claude", "agent-card-codex", "agent-install"] {
            assert!(drawn(&mut app, card).is_some(), "{card}");
        }
        if app.chats().len() == 2 {
            app.close(chat);
        }
    }
    common::click("agent-install-run", app.cx);
    let install = Agent::Codex.install_command();
    assert_eq!(typed_in_terminal(&mut app), Some(format!("{install}\r")));

    let mut steps = server::handshake(false);
    // The sign-in with the key.
    steps.push(Step::Read);
    steps.push(server::answer(4, r#"{"type":"apiKey"}"#));
    fake::write(&codex, &steps).expect("a stand-in");
    app.bring_to_front(&chat);
    common::click("agent-install-check", app.cx);
    app.until("nobody signed in", |app| {
        offers(app, &chat) == (false, true)
    });
    assert_eq!(app.notes(&chat), Vec::<String>::new());
    common::click("agent-sign-in-key", app.cx);
    typed(" sk-test-1 ", app.cx);
    common::click("agent-sign-in-key-submit", app.cx);
    app.until("the sign-in", |app| offers(app, &chat) == (false, false));
    let sent = fake::received(&codex);
    let login: Value = serde_json::from_str(sent.last().expect("a line")).expect("JSON");
    assert_eq!(login["method"], "account/login/start");
    let key = json!({"type": "apiKey", "apiKey": "sk-test-1"});
    assert_eq!(login["params"], key);

    // Missing again: Claude Code's card takes the chat over.
    app.with(&chat, |chat, window, cx| {
        chat.set_codex_program("/nonexistent/codex", window, cx)
    });
    app.until("the search for Codex", |app| offers(app, &chat).0);
    press(&mut app, "agent-card-claude");
    assert_eq!(agents(&mut app), [Agent::Claude]);
    assert_eq!(app.notes(&chat), Vec::<String>::new());
}

/// A chat's command run from ⇧⌘P acts on the chat in front though the keyboard is in the editor,
/// and leaves it there unless it is about typing. Without a chat in sight New Chat opens one, and
/// what a chat does itself is not listed. Behind a maximized editor the same chat is in front, and
/// comes in sight with what it does.
#[gpui_kit::test]
fn a_chats_commands_act_from_the_editor(cx: &mut TestAppContext) {
    let project = Project::rust();
    let mut app = App::open(&project, json!({}), cx);
    app.open_file(&project.path("src/main.rs"));
    let run = |app: &mut App, command: &str| {
        app.act(|ws, window, cx| ws.focus_editor(window, cx));
        app.run(&format!("glint.agent.{command}"));
    };
    // Each chat's message, and whether it follows its agent.
    let chats = |app: &mut App| {
        let chats = app.chats().into_iter();
        let says =
            |chat: Chat| chat.read_with(app.cx, |chat, cx| (chat.draft(cx), chat.is_following()));
        chats.map(says).collect::<Vec<_>>()
    };
    let chat = |typed: &str, follows: bool| (typed.to_owned(), follows);
    let ours = ["newChat", "newWorktreeChat", "attachFiles", "find", "stop"];

    assert_eq!(listed(&mut app, &ours), ours[..2]);
    run(&mut app, "newChat");
    typed("one", app.cx);
    assert_eq!(
        chats(&mut app),
        [chat("one", false)],
        "with no chat in sight"
    );
    let width = app.act(|ws, _, _| ws.dock(Dock::Right).size);
    assert!(width >= 400., "a chat has room: {width}");
    assert_eq!(listed(&mut app, &ours), ours);
    run(&mut app, "newChat");
    typed("two", app.cx);
    assert_eq!(chats(&mut app), [chat("one", false), chat("two", false)]);

    run(&mut app, "focusInput");
    typed("!", app.cx);
    assert_eq!(chats(&mut app), [chat("one", false), chat("two!", false)]);
    run(&mut app, "toggleFollow");
    assert_eq!(chats(&mut app), [chat("one", false), chat("two!", true)]);
    typed("§", app.cx);
    let editor = common::active_text(&app.workspace, app.cx);
    let text = |editor: &Editor, cx: &Cx| editor.document().read(cx).text().to_string();
    let text = editor.read_with(app.cx, text);
    assert!(text.contains('§'), "the keyboard is still there: {text:?}");

    let maximized = |app: &mut App| app.act(|ws, _, _| ws.maximized().is_some());
    let maximize = |app: &mut App| {
        app.act(|ws, window, cx| ws.focus_editor(window, cx));
        keys("shift-cmd-'", app.cx);
        assert!(maximized(app));
    };
    maximize(&mut app);
    assert_eq!(listed(&mut app, &ours), ours);
    app.run("glint.agent.toggleFollow");
    assert_eq!(chats(&mut app), [chat("one", false), chat("two!", true)]);
    assert!(!maximized(&mut app));
    maximize(&mut app);
    app.run("glint.agent.focusInput");
    typed("?", app.cx);
    assert_eq!(chats(&mut app), [chat("one", false), chat("two!?", true)]);
    assert!(!maximized(&mut app));
    let refer = |app: &mut App| {
        let refers = |(message, _): &(String, bool)| message.contains("@src/main.rs#L1");
        chats(app).iter().map(refers).collect::<Vec<_>>()
    };
    maximize(&mut app);
    keys("cmd-a cmd-l", app.cx);
    assert_eq!(refer(&mut app), [false, true], "⌘L");
    // Add Selection to New Chat, with a chat in front there that no other opens in: the new one
    // takes it.
    app.act(|ws, window, cx| {
        ws.show_main_chat(window, cx).expect("the main chat");
        let island = ws.active_pane().read(cx);
        let main = island.active_item().expect("its tab").item_id();
        let (from, to) = (island.id(), IslandRef::Dock(Dock::Right));
        ws.move_item(main, from, to, DropTarget::Center, window, cx);
    });
    maximize(&mut app);
    let editor = common::active_editor(&app.workspace, app.cx).entity_id();
    let at = point(px(400.), px(300.));
    app.act(|ws, window, cx| ws.open_editor_menu(editor, at, window, cx));
    common::choose("Add Selection to New Chat", app.cx);
    assert_eq!(refer(&mut app), [false, true, false, true], "a new chat");
}

/// ⇧⌘P lists a command of chats while it can act on the chat in front: Toggle Ultracode where the
/// model can have it, Ask a Side Question, Clear Goal where the agent has goals, and Stop Workflow
/// while one runs.
#[gpui_kit::test]
fn a_chats_commands_are_listed_while_they_act(cx: &mut TestAppContext) {
    let project = Project::rust();
    let mut app = App::open(&project, json!({}), cx);
    let listed = |app: &mut App| {
        let ours = [
            "toggleUltracode",
            "sideQuestion",
            "clearGoal",
            "stopWorkflow",
            // These need a goal, and no chat here has one.
            "keepGoal",
            "resumeGoal",
            "toggleGoal",
        ];
        listed(app, &ours)
    };
    assert!(listed(&mut app).is_empty(), "no chat");
    let chat = app.blank_chat();
    let claude = ["toggleUltracode", "sideQuestion", "clearGoal"];
    assert_eq!(listed(&mut app), claude);

    app.run("glint.agent.toggleUltracode");
    let row = chat.read_with(app.cx, |chat, cx| chat.ultracode_row(cx));
    assert_eq!(row, Some((true, None)));
    let settings = app.cx.update(|_, cx| glint_base::config::settings(cx));
    assert_eq!(settings.glint.agent_claude_ultracode, Some(true));
    for (model, can) in [("claude-opus-4-6", false), ("claude-opus-5-6", true)] {
        app.with(&chat, |chat, _, cx| chat.set_model(model, cx));
        assert_eq!(
            listed(&mut app).contains(&"toggleUltracode"),
            can,
            "{model}"
        );
    }

    let asks = |app: &mut App| {
        app.with(&chat, |chat, window, cx| {
            chat.side_panel(window, cx).is_some()
        })
    };
    app.run("glint.agent.sideQuestion");
    assert!(asks(&mut app), "by the command");
    keys("escape", app.cx);
    assert!(!asks(&mut app), "by Esc");
    keys("cmd-;", app.cx);
    assert!(asks(&mut app), "by its key");
    keys("escape", app.cx);
    app.run("glint.agent.clearGoal");
    assert_eq!(app.notes(&chat), ["No goal set"]);

    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started("flow"),
        Step::Read,
    ];
    steps.extend(workflow::launched("w1", "greet"));
    steps.push(Step::Say(RESULT.into()));
    steps.push(Step::ReadFor(r#""subtype":"stop_task""#.into()));
    steps.push(workflow::ended("w1", "stopped"));
    let program = fake::write(&agent(&project, "flow"), &steps).expect("the stand-in");
    app.with(&chat, |chat, window, cx| {
        chat.set_program(&program.display().to_string(), window, cx)
    });
    app.say("Greet me", &chat);
    assert!(listed(&mut app).contains(&"stopWorkflow"));
    app.run("glint.agent.stopWorkflow");
    app.until("the workflow to stop", |app| {
        !chat.read_with(app.cx, |chat, _| chat.runs_workflow())
    });
    assert!(!listed(&mut app).contains(&"stopWorkflow"));

    let other = app.blank_chat();
    for (agent, commands) in [
        (Agent::Codex, &["sideQuestion", "clearGoal"][..]),
        (Agent::Cursor, &["sideQuestion"]),
    ] {
        app.with(&other, |chat, window, cx| chat.set_agent(agent, window, cx));
        assert_eq!(listed(&mut app), commands, "{agent:?}");
    }
}

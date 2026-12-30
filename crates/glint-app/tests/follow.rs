//! Following the agent through its files: a chat that follows opens the file of each new step in
//! the editor, and stops once the person moves there. The agents are stand-ins, and the wait for
//! the end of a burst of steps runs on the test's clock.
#![cfg(unix)]

use std::time::Duration;

use glint_agent::fake::{self, Step};
use glint_agent_ui::agent::follow::QUIET;
use glint_app::workspace::IslandRef;
use glint_app::workspace::pane::DropTarget;
use glint_app::workspace::split::Direction;
use glint_base::tools::Dock;
use glint_tabs::items::editor::EditorItem;
use gpui_kit::TestAppContext;
use serde_json::{Value, json};

use crate::app::{self, App, Chat};
use crate::common::{self, Project};

const TOGGLE: &str = "glint.agent.toggleFollow";

/// Three files of 30 lines.
fn project() -> Project {
    let text: String = (1..=30).map(|line| format!("// line {line}\n")).collect();
    Project::new(&["a.rs", "b.rs", "c.rs"].map(|file| (file, text.as_str())))
}

/// The agent's step `id`: it uses a tool.
fn step(id: &str, tool: &str, input: &Value) -> Step {
    let call = json!([{"type": "tool_use", "id": id, "name": tool, "input": input}]);
    let said = json!({"type": "assistant", "message": {"id": id, "content": call}});
    Step::Say(said.to_string())
}

/// What the agent is told of the step `id`: it worked.
fn worked(id: &str) -> Value {
    let result = json!([{"type": "tool_result", "tool_use_id": id, "content": "ok"}]);
    json!({"type": "user", "message": {"role": "user", "content": result}})
}

fn reads(id: &str, file: &str, project: &Project) -> Vec<Step> {
    let read = step(id, "Read", &json!({"file_path": project.path(file)}));
    vec![read, Step::Say(worked(id).to_string())]
}

/// The step that changes line `line` of a file, and what came of it.
fn edits(id: &str, file: &str, line: u32, project: &Project) -> Vec<Step> {
    let path = project.path(file);
    let (old, new) = (format!("// line {line}"), format!("// changed {line}"));
    let input = json!({"file_path": path, "old_string": old, "new_string": new});
    let hunk = json!({
        "oldStart": line, "oldLines": 1, "newStart": line, "newLines": 1,
        "lines": [format!("-{old}"), format!("+{new}")],
    });
    let mut done = worked(id);
    done["tool_use_result"] = json!({"filePath": path, "structuredPatch": [hunk]});
    vec![step(id, "Edit", &input), Step::Say(done.to_string())]
}

impl App<'_> {
    fn follows(&mut self, chat: &Chat) -> bool {
        chat.read_with(self.cx, |chat, _| chat.is_following())
    }

    /// Sends a message, and lets the steps of its turn be the last for long enough.
    #[track_caller]
    fn follows_a_turn(&mut self, message: &str, chat: &Chat) {
        self.say(message, chat);
        self.time_passes(QUIET + Duration::from_millis(1));
    }

    fn time_passes(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
        common::frame(self.cx);
    }

    /// The editor's islands from left to right, by their tabs: a file's says the line of its caret
    /// and whether it is a preview, and the one in front stands in brackets.
    fn islands(&mut self) -> Vec<String> {
        self.workspace.read_with(self.cx, |ws, cx| {
            let panes = ws.center().panes().into_iter();
            let islands = panes.map(|id| {
                let pane = ws.pane(id).expect("its island").read(cx);
                let tabs = pane.tabs().iter().enumerate().map(|(index, tab)| {
                    let mut told = tab.item.title(cx).to_string();
                    if let Ok(file) = tab.item.to_any_entity().downcast::<EditorItem>() {
                        let (line, _) = file.read(cx).editor().read(cx).cursor_position(cx);
                        told =
                            format!("{told}:{line}{}", if tab.preview { " preview" } else { "" });
                    }
                    if index == pane.active_index() {
                        told = format!("[{told}]");
                    }
                    told
                });
                tabs.collect::<Vec<_>>().join(" ")
            });
            islands.collect()
        })
    }

    /// The chat has stopped following, and the info bar says so for 3 s.
    #[track_caller]
    fn stopped_following(&mut self, chat: &Chat) {
        assert!(!self.follows(chat));
        common::frame(self.cx);
        assert!(self.cx.debug_bounds("info-follow-stopped").is_some());
        self.time_passes(Duration::from_secs(3));
        assert!(self.cx.debug_bounds("info-follow-stopped").is_none());
    }
}

/// No step opens a file before the chat follows. Then a read opens its file as a preview and an
/// edit at the first line it changed, and what the person types still goes into the chat's field.
/// Of the steps that come within 300 ms only the last opens its file.
#[gpui_kit::test]
fn steps_open_their_files(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let two = [
        reads("t4", "a.rs", &project),
        vec![Step::Wait("second".into())],
        reads("t5", "c.rs", &project),
    ];
    let turns = [
        edits("t1", "a.rs", 3, &project),
        reads("t2", "a.rs", &project),
        edits("t3", "b.rs", 12, &project),
        two.concat(),
    ];
    let chat = app.new_chat("follow", &turns);
    app.follows_a_turn("Change a.", &chat);
    assert_eq!(app.islands(), [""]);

    app.run(TOGGLE);
    for (message, opened) in [
        ("Read a.", "[a.rs:1 preview]"),
        ("Change b.", "[b.rs:12 preview]"),
    ] {
        app.follows_a_turn(message, &chat);
        assert_eq!(app.islands(), [opened], "{message}");
        common::typed("x", app.cx);
    }
    let draft = chat.read_with(app.cx, |chat, cx| chat.draft(cx));
    assert_eq!(draft, "xx");

    app.with(&chat, |chat, _, cx| chat.send("Read a and c.", cx));
    let comes = |app: &mut App, file: &str| {
        let path = project.path(file);
        app.held(file, |app| {
            chat.read_with(app.cx, |chat, _| {
                chat.follow_pending().is_some_and(|step| step.path == path)
            })
        });
    };
    comes(&mut app, "a.rs");
    app.time_passes(QUIET / 2);
    fake::open_gate(&app::agent(&project, "follow"), "second").expect("the gate");
    comes(&mut app, "c.rs");
    app.time_passes(QUIET / 2);
    assert_eq!(app.islands(), ["[b.rs:12 preview]"], "the burst goes on");
    app.time_passes(QUIET / 2);
    assert_eq!(app.islands(), ["[c.rs:1 preview]"]);
}

/// The person's own move in the editor stops it: a letter typed, also before any step opened a
/// file, a caret moved by hand, another tab picked. The keyboard that goes there is no move, and
/// neither is what the agent writes into the file.
#[gpui_kit::test]
fn the_persons_move_stops_it(cx: &mut TestAppContext) {
    let project = project();
    let settings = json!({
        "glint.agent.followByDefault": true,
        "workbench.editor.enablePreview": false,
    });
    let mut app = App::open(&project, settings, cx);
    let turns = [("t1", "b.rs"), ("t2", "c.rs")].map(|(id, file)| reads(id, file, &project));
    let chat = app.new_chat("follow", &turns);
    app.open_file(&project.path("a.rs"));
    assert!(app.follows(&chat));
    common::typed("x", app.cx);
    app.stopped_following(&chat);

    app.run(TOGGLE);
    app.follows_a_turn("Read b.", &chat);
    assert_eq!(app.islands(), ["a.rs:1 [b.rs:1]"]);
    app.run("workbench.action.focusActiveEditorGroup");
    project.write("b.rs", "// The agent's.\n// Its second line.\n");
    let file = common::active_editor(&app.workspace, app.cx);
    let document = common::document(&file, app.cx);
    document.update(app.cx, |document, cx| document.reload(cx));
    app.until("the file read again", |app| {
        document.read_with(app.cx, |document, _| {
            document.text().to_string().contains("agent")
        })
    });
    assert!(app.follows(&chat));
    common::keys("down", app.cx);
    app.stopped_following(&chat);

    app.run(TOGGLE);
    app.follows_a_turn("Read c.", &chat);
    assert_eq!(app.islands(), ["a.rs:1 b.rs:2 [c.rs:1]"]);
    let first = app.workspace.read_with(app.cx, |ws, cx| {
        ws.active_pane().read(cx).tabs()[0].item.item_id()
    });
    common::click(("tab-slot", first.as_u64()), app.cx);
    assert_eq!(app.islands(), ["[a.rs:1] b.rs:2 c.rs:1"]);
    app.stopped_following(&chat);
    common::typed("y", app.cx);
    let text = common::active_text(&app.workspace, app.cx);
    let text = text.read_with(app.cx, |text, cx| {
        text.document().read(cx).text().to_string()
    });
    assert!(
        text.starts_with("xy// line 1\n"),
        "the tab has the keyboard"
    );
}

/// A file opens in the island that was used last for a file, and never over the chat: an island
/// with the chat in front gets one beside it.
#[gpui_kit::test]
fn opens_where_the_chat_is(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    app.open_file(&project.path("a.rs"));
    app.act(|ws, window, cx| ws.split(Direction::Right, window, cx));
    let (left, first) = app.workspace.read_with(app.cx, |ws, cx| {
        let left = ws.center().panes()[0];
        let tabs = ws.pane(left).expect("the left island").read(cx).tabs();
        (left, tabs[0].item.item_id())
    });
    common::click(("tab-slot", first.as_u64()), app.cx);

    let turns = [("t1", "b.rs"), ("t2", "c.rs")].map(|(id, file)| reads(id, file, &project));
    let chat = app.new_chat("follow", &turns);
    app.run(TOGGLE);
    app.follows_a_turn("Read b.", &chat);
    assert_eq!(app.islands(), ["a.rs:1 [b.rs:1 preview]", "[a.rs:1]"]);

    // The chat is dragged in front of that island: a move of the person's, which stops it.
    let tab = app.tab(&chat);
    app.act(|ws, window, cx| {
        let from = ws.dock(Dock::Right).pane.read(cx).id();
        let to = IslandRef::Editor(left);
        ws.move_item(tab, from, to, DropTarget::Center, window, cx);
    });
    assert!(!app.follows(&chat));
    app.run(TOGGLE);
    app.follows_a_turn("Read c.", &chat);
    let islands = app.islands();
    assert!(
        islands[0].starts_with("a.rs:1 b.rs:1 preview ["),
        "{islands:?}"
    );
    assert_eq!(islands[1..], ["a.rs:1 [c.rs:1 preview]"]);
}

/// A chat that comes back follows as it did, whatever a new one starts with
/// (`glint.agent.followByDefault`).
#[gpui_kit::test]
fn remembered_per_chat(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({}), cx);
    for default in [false, true] {
        let settings = json!({"glint.agent.followByDefault": default});
        common::settings(&settings.to_string(), app.cx);
        let chat = app.new_chat(&format!("follow-{default}"), &[app::replies("Hello.")]);
        assert_eq!(app.follows(&chat), default);
        app.say("Hello.", &chat);
        app.run(TOGGLE);
        let chat = app.reopen(chat);
        assert_eq!(app.follows(&chat), !default);
        app.close(chat);
    }
}

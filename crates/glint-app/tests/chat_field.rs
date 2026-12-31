//! What a chat's field takes besides typing, and how the next chat runs: dictation, files and
//! pictures, and the model, the effort and the mode that were picked last.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use glint_agent::{Agent, AttachmentKind, PermissionMode};
use glint_agent_ui::agent::{Dictate, Recorder};
use glint_base::item::TabItem as _;
use glint_media::dictation::{Language, Phase, Snapshot, Wake};
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::tools::FilesItem;
use gpui_kit::{
    ClipboardItem, ExternalPaths, FileDropEvent, Image, ImageFormat, Modifiers, MouseButton,
    Pixels, Point, TestAppContext, point, px, size,
};
use serde_json::{Value, json};

use crate::app::{App, Chat, agent, replies};
use crate::common::{self, Project, keys, typed};

fn draft(app: &mut App, chat: &Chat) -> String {
    chat.read_with(app.cx, |chat, cx| chat.draft(cx))
}

/// A recorder the test speaks into.
struct Microphone(Arc<Mutex<Snapshot>>);

impl Recorder for Microphone {
    fn snapshot(&self) -> Snapshot {
        self.0.lock().expect("the words").clone()
    }

    fn finish(&self) {
        self.0.lock().expect("the words").phase = Phase::Done;
    }

    fn cancel(&self) {
        let mut words = self.0.lock().expect("the words");
        words.phase = Phase::Done;
        words.text.clear();
    }
}

/// Dictation as in the Claude app: the words come into the field as they are recognized, after
/// what was typed. Enter ends it and does not send, Esc puts the field back, another language goes
/// on after the words so far and is kept for the next time, and a refusal says why.
#[gpui_kit::test]
fn the_agent_chat_takes_dictation(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.blank_chat();
    let quiet = Snapshot {
        phase: Phase::Authorizing,
        text: String::new(),
        level: 0.,
    };
    let words = Arc::new(Mutex::new(quiet.clone()));
    // The languages it was started in, and what tells the chat that there is more.
    let started: Rc<RefCell<Vec<String>>> = Rc::default();
    let wakes: Rc<RefCell<Option<Wake>>> = Rc::default();
    let [english, russian] =
        [("en-US", "English", "EN"), ("ru-RU", "Russian", "RU")].map(|(id, name, short)| {
            Language {
                id: id.into(),
                name: name.into(),
                short: short.into(),
            }
        });
    app.with(&chat, |chat, window, cx| {
        chat.set_dictation_languages(vec![english, russian.clone()]);
        let (words, started, wakes) = (words.clone(), started.clone(), wakes.clone());
        chat.set_recorder(Rc::new(move |language: &str, wake: Wake| {
            started.borrow_mut().push(language.to_owned());
            *wakes.borrow_mut() = Some(wake);
            *words.lock().expect("the words") = quiet.clone();
            Box::new(Microphone(words.clone())) as Box<dyn Recorder>
        }));
        chat.focus_prompt(window, cx);
    });
    let speak = |app: &mut App, phase: Phase, text: &str| {
        let (text, level) = (text.to_owned(), 0.5);
        *words.lock().expect("the words") = Snapshot { phase, text, level };
        let wake = wakes.borrow().clone().expect("a recording");
        wake();
        common::settle(app.cx);
    };
    // The bar while it records, and the wave once it hears.
    let bar = |app: &mut App| {
        common::frame(app.cx);
        let parts = ["agent-dictation-cancel", "agent-dictation-wave"];
        parts.map(|part| app.cx.debug_bounds(part).is_some())
    };

    typed("Fix", app.cx);
    app.cx.dispatch_action(Dictate);
    assert_eq!(*started.borrow(), ["en-US"]);
    assert_eq!(bar(&mut app), [true, false]);
    speak(&mut app, Phase::Listening, "the caret");
    assert_eq!(draft(&mut app, &chat), "Fix the caret");
    assert_eq!(bar(&mut app), [true, true]);
    speak(&mut app, Phase::Listening, "the caret glide");
    assert_eq!(draft(&mut app, &chat), "Fix the caret glide");
    keys("enter", app.cx);
    assert_eq!(bar(&mut app), [false, false]);
    assert_eq!(draft(&mut app, &chat), "Fix the caret glide");
    assert_eq!(app.said(&chat), Vec::<String>::new());

    app.cx.dispatch_action(Dictate);
    speak(&mut app, Phase::Listening, "and the blink");
    assert_eq!(draft(&mut app, &chat), "Fix the caret glide and the blink");
    keys("escape", app.cx);
    assert_eq!(bar(&mut app), [false, false]);
    assert_eq!(draft(&mut app, &chat), "Fix the caret glide");

    app.cx.dispatch_action(Dictate);
    speak(&mut app, Phase::Listening, "and");
    app.with(&chat, |chat, window, cx| {
        chat.set_dictation_language(&russian, window, cx)
    });
    speak(&mut app, Phase::Listening, "мигание");
    assert_eq!(draft(&mut app, &chat), "Fix the caret glide and мигание");
    assert_eq!(app.settings()["glint.agent.dictationLanguage"], "ru-RU");
    // It ends by itself.
    speak(&mut app, Phase::Done, "мигание");
    assert_eq!(bar(&mut app), [false, false]);
    app.cx.dispatch_action(Dictate);
    assert_eq!(
        *started.borrow(),
        ["en-US", "en-US", "en-US", "ru-RU", "ru-RU"]
    );

    let refusal = "Microphone access is off for Glint.";
    speak(&mut app, Phase::Failed(refusal.into()), "");
    assert_eq!(bar(&mut app), [false, false]);
    let note = chat.read_with(app.cx, |chat, _| chat.dictation_note().map(str::to_owned));
    assert_eq!(note.as_deref(), Some(refusal));
    assert_eq!(draft(&mut app, &chat), "Fix the caret glide and мигание");
}

/// What was picked last starts the next chat: each agent's model and effort, and the mode (the
/// owner had to pick Auto in every new chat), which the settings keep. Bypass permissions is for
/// its chat alone. A chat that comes back blank after a restart takes the last picks, and what the
/// person writes in the settings is a pick.
#[gpui_kit::test]
fn the_last_picked_model_effort_and_mode_start_the_next_chat(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    // The chats are only set up, no agent runs. What is picked shows only for an agent that is
    // installed, so a program that is there stands for Claude Code.
    let settings = json!({
        "glint.agent.claudePath": std::env::current_exe().expect("this program"),
        "glint.agent.codexPath": "/nonexistent/codex",
    });
    let mut app = App::open(&project, settings, cx);
    let runs = |app: &mut App, chat: &Chat| {
        let runs = chat.read_with(app.cx, |chat, _| chat.preferences());
        (runs.agent, runs.model, runs.effort, runs.mode)
    };
    let as_picked = |agent, model: &str, effort: Option<&str>, mode| {
        (agent, model.to_owned(), effort.map(str::to_owned), mode)
    };
    let pick = |app: &mut App, chat: &Chat, model: &str, effort: Option<&str>| {
        app.with(chat, |chat, _, cx| {
            chat.set_model(model, cx);
            chat.set_effort(effort, cx);
        });
        common::settle(app.cx);
    };
    let pick_mode = |app: &mut App, chat: &Chat, mode: PermissionMode| {
        let offered = PermissionMode::offered(Agent::Claude);
        let index = offered.iter().position(|it| *it == mode).expect("offered");
        app.with(chat, |chat, _, cx| chat.pick_mode(index, cx));
        common::settle(app.cx);
    };
    let kept = |app: &mut App| {
        let settings = app.settings();
        let keys = [
            "claudeModel",
            "claudeEffort",
            "claudeMode",
            "codexModel",
            "codexEffort",
        ];
        json!(keys.map(|key| settings[format!("glint.agent.{key}")].clone()))
    };
    let effort_shows = |app: &mut App| {
        common::frame(app.cx);
        app.cx.debug_bounds("agent-model-effort").is_some()
    };
    use PermissionMode::{Ask, Auto, Bypass, Plan};

    let chat = app.blank_chat();
    let default = as_picked(Agent::Claude, "default", None, Ask);
    assert_eq!(runs(&mut app, &chat), default);
    assert_eq!(kept(&mut app), json!([null, null, null, null, null]));
    assert!(!effort_shows(&mut app));
    pick(&mut app, &chat, "opus", Some("xhigh"));
    pick_mode(&mut app, &chat, Auto);
    assert_eq!(kept(&mut app), json!(["opus", "xhigh", "auto", null, null]));
    assert!(effort_shows(&mut app));
    // This chat alone.
    pick_mode(&mut app, &chat, Bypass);
    assert_eq!(runs(&mut app, &chat).3, Bypass);
    app.close(chat);
    let chat = app.blank_chat();
    let picked = as_picked(Agent::Claude, "opus", Some("xhigh"), Auto);
    assert_eq!(runs(&mut app, &chat), picked);

    let switch = |app: &mut App, chat: &Chat, agent: Agent| {
        app.with(chat, |chat, window, cx| chat.set_agent(agent, window, cx));
        common::settle(app.cx);
        let (agent, model, effort, _) = runs(app, chat);
        (agent, model, effort)
    };
    let codex = |model: &str, effort: Option<&str>| {
        (Agent::Codex, model.to_owned(), effort.map(str::to_owned))
    };
    assert_eq!(
        switch(&mut app, &chat, Agent::Codex),
        codex("default", None)
    );
    pick(&mut app, &chat, "gpt-6-luna", Some("low"));
    let each = json!(["opus", "xhigh", "auto", "gpt-6-luna", "low"]);
    assert_eq!(kept(&mut app), each);
    let claude = (Agent::Claude, "opus".to_owned(), Some("xhigh".to_owned()));
    assert_eq!(switch(&mut app, &chat, Agent::Claude), claude);
    let again = codex("gpt-6-luna", Some("low"));
    assert_eq!(switch(&mut app, &chat, Agent::Codex), again);
    switch(&mut app, &chat, Agent::Claude);
    assert_eq!(
        runs(&mut app, &chat).3,
        Auto,
        "back from an agent without it"
    );

    // Saved with Opus, and Sonnet was picked since.
    let layout = app.act(|ws, _, cx| ws.serialize_layout(cx));
    pick(&mut app, &chat, "sonnet", None);
    let later = json!(["sonnet", null, "auto", "gpt-6-luna", "low"]);
    assert_eq!(kept(&mut app), later);
    app.close(chat);
    let root = project.root();
    app.act(|ws, window, cx| ws.apply_layout(&layout, root, window, cx));
    common::settle(app.cx);
    let chat = app.only_chat();
    let sonnet = as_picked(Agent::Claude, "sonnet", None, Auto);
    assert_eq!(runs(&mut app, &chat), sonnet);

    // The agent's own model is a pick too, over the one a project may name.
    pick(&mut app, &chat, "default", None);
    let settings = app.settings();
    assert_eq!(settings.get("glint.agent.claudeModel"), Some(&Value::Null));
    let by_hand = json!({"glint.agent.claudeModel": "haiku", "glint.agent.claudeEffort": "high",
        "glint.agent.claudeMode": "plan"});
    common::settings(&by_hand.to_string(), app.cx);
    app.close(chat);
    let chat = app.blank_chat();
    let written = as_picked(Agent::Claude, "haiku", Some("high"), Plan);
    assert_eq!(runs(&mut app, &chat), written);
}

/// Files and pictures go with the next message: a row dragged from Files (with all that is
/// selected, when it is selected itself), files dropped from the system, a copied picture. Claude
/// Code gets the pictures as images and the rest as references. A row dropped on the editors opens
/// there.
#[gpui_kit::test]
fn files_and_pictures_reach_the_chat_and_go_with_the_message(cx: &mut TestAppContext) {
    let project = Project::rust();
    let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/brand/png/app-icon-16.png");
    let icon = std::fs::read(icon).expect("Glint's icon");
    project.write("shot.png", &icon);
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.blank_chat();
    let tree = app.workspace.read_with(app.cx, |ws, cx| {
        ws.items_of::<FilesItem>(cx)[0].read(cx).tool().clone()
    });
    tree.update(app.cx, |tree, cx| {
        tree.reveal(&project.path("src/main.rs"), cx)
    });
    let size = app.cx.update(|window, _| window.viewport_size());
    let (editors, over_chat) = (
        point(size.width / 2., size.height / 2.),
        point(size.width - px(150.), size.height / 2.),
    );
    let drag = |app: &mut App, row: &'static str, to: Point<Pixels>| {
        common::settle(app.cx);
        let from = app.cx.debug_bounds(row).expect("the row").center();
        let left = MouseButton::Left;
        app.cx.simulate_mouse_down(from, left, Modifiers::none());
        for at in [from + (to - from) / 2., to] {
            app.cx.simulate_mouse_move(at, left, Modifiers::none());
        }
        app.cx.simulate_mouse_up(to, left, Modifiers::none());
        common::settle(app.cx);
    };
    let attached = |app: &mut App| -> Vec<(String, AttachmentKind)> {
        chat.read_with(app.cx, |chat, _| {
            let attached = chat.attachments().iter();
            attached.map(|it| (it.name(), it.kind)).collect()
        })
    };
    let opened = |app: &mut App| -> Vec<String> {
        app.workspace.read_with(app.cx, |ws, cx| {
            let editors = ws.items_of::<EditorItem>(cx).into_iter();
            let paths = editors.filter_map(|editor| editor.read(cx).project_path(cx));
            let names = paths.filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()));
            names.collect()
        })
    };

    // src/main.rs is selected, this row is not.
    drag(&mut app, "files-row-README.md", over_chat);
    let readme = ("README.md".to_owned(), AttachmentKind::File);
    assert_eq!(attached(&mut app), [readme]);
    tree.update(app.cx, |tree, cx| {
        tree.toggle_in_selection(&project.path("src/lib.rs"), cx);
        tree.toggle_in_selection(&project.path("src"), cx);
    });
    drag(&mut app, "files-row-lib.rs", over_chat);
    let paths = [project.path("shot.png"), project.path("README.md")];
    app.cx.simulate_event(FileDropEvent::Entered {
        position: over_chat,
        paths: ExternalPaths(paths.to_vec().into()),
    });
    app.cx.simulate_event(FileDropEvent::Submit {
        position: over_chat,
    });
    common::settle(app.cx);
    app.with(&chat, |chat, window, cx| chat.focus_prompt(window, cx));
    let copied = Image::from_bytes(ImageFormat::Png, icon);
    for item in [
        ClipboardItem::new_image(&copied),
        ClipboardItem::new_string("What is this?".into()),
    ] {
        app.cx.write_to_clipboard(item);
        keys("cmd-v", app.cx);
    }
    assert_eq!(draft(&mut app, &chat), "What is this?");
    // Each once, whatever was dropped twice.
    let mut all = attached(&mut app);
    let (pasted, kind) = all.pop().expect("the picture");
    assert_eq!(kind, AttachmentKind::Image, "{pasted}");
    all.sort_by(|(a, _), (b, _)| a.cmp(b));
    let [file, image] = [AttachmentKind::File, AttachmentKind::Image];
    let named = [
        ("README.md", file),
        ("lib.rs", file),
        ("main.rs", file),
        ("shot.png", image),
        ("src", AttachmentKind::Folder),
    ];
    assert_eq!(all, named.map(|(name, kind)| (name.to_owned(), kind)));
    assert!(opened(&mut app).is_empty());
    tree.update(app.cx, |tree, cx| {
        tree.reveal(&project.path("README.md"), cx)
    });
    drag(&mut app, "files-row-README.md", editors);
    assert_eq!(opened(&mut app), ["README.md"]);

    if cfg!(not(unix)) {
        // The stand-in agent is a shell script.
        return;
    }
    let pasted = chat.read_with(app.cx, |chat, _| {
        let last = chat.attachments().last().expect("the picture");
        last.path.clone()
    });
    app.talk_to("pictures", &[replies("An icon.")], &chat);
    app.say("What is on the pictures?", &chat);
    std::fs::remove_file(pasted).expect("the pasted picture is a file");
    assert!(attached(&mut app).is_empty());
    let lines = glint_agent::fake::received(&agent(&project, "pictures"));
    let message: Value = serde_json::from_str(lines.last().expect("a message")).expect("JSON");
    let content = message["message"]["content"].as_array().expect("its parts");
    let text = content[0]["text"].as_str().expect("the words");
    let (words, references) = text.split_once("\n\n").expect("references");
    assert_eq!(words, "What is on the pictures?");
    let mut references: Vec<&str> = references.split(' ').collect();
    references.sort_unstable();
    let named = ["@README.md", "@src/", "@src/lib.rs", "@src/main.rs"];
    assert_eq!(references, named);
    let types: Vec<&Value> = content[1..]
        .iter()
        .map(|part| &part["source"]["media_type"])
        .collect();
    assert_eq!(types, ["image/png", "image/png"]);
}

/// A chat with the window to itself is no wider than `glint.agent.maxWidth`, and its field stands
/// in the middle: 720 px of what is said from the start, when nobody set it. Another number in the
/// settings reaches the open chat at once.
#[gpui_kit::test]
fn a_chat_is_no_wider_than_its_setting(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    cx.executor().allow_parking();
    // A folder brings its settings and `App::open` sets some: with neither, the start alone hands
    // the width over.
    let (workspace, cx) = common::window(None, common::options(), cx);
    let mut app = App {
        project: &project,
        workspace,
        cx,
    };
    app.new_by(|app| {
        app.act(|ws, window, cx| ws.new_chat_in_front(window, cx));
    });
    app.act(|ws, window, cx| ws.toggle_maximize(window, cx));
    app.cx.simulate_resize(size(px(1400.), px(800.)));
    let field = |app: &mut App| {
        common::settle(app.cx);
        common::frame(app.cx);
        let panel = app.cx.debug_bounds("agent-chat").expect("the chat");
        let row = app.cx.debug_bounds("agent-composer-row");
        let row = row.expect("the row under the field");
        assert_eq!(row.center().x, panel.center().x, "in the middle");
        (panel.size.width, row.size.width)
    };
    let with = |app: &mut App, settings: Value| {
        common::settings(&settings.to_string(), app.cx);
        field(app)
    };
    let from_the_start = field(&mut app);
    let (panel, whole) = with(&mut app, json!({"glint.agent.maxWidth": 0}));
    assert!(panel > px(1300.), "the window is the chat's: {panel}");
    // What is said has 14 px at each side of it, inside of which the field has its own.
    let at_most = |said: f32| (panel, whole - (panel - px(said + 2. * 14.)));
    assert_eq!(from_the_start, at_most(720.));
    let narrower = json!({"glint.agent.maxWidth": 500});
    assert_eq!(with(&mut app, narrower), at_most(500.));
    assert_eq!(with(&mut app, json!({})), at_most(720.));
}

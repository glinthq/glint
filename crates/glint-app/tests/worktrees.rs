//! Chats that work in git worktrees of their own, in the window: where a new chat starts, the
//! worktree its first message makes, its files in the editor, reviewing and merging its work,
//! conflicts, removal, and a chat that comes back.
//!
//! What git does is tested in glint-git's `worktree` and `merge`, the words of the cards in
//! `glint-agent-ui`. The agents are stand-in CLIs (`tests/app.rs`).

#![cfg(unix)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glint_agent::fake::{self, Step};
use glint_agent::history::SessionSummary;
use glint_agent_ui::agent::{AgentEvent, Place, removal};
use glint_app::workspace::WorkspaceOptions;
use glint_base::item::{TabIcon, TabItem as _};
use glint_base::tools::ToolId;
use glint_lsp::fake::FakeOptions;
use glint_tabs::items::tools::{AgentItem, ChangesItem, GitItem};
use glint_tools::test_support::TempDir;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use serde_json::{Value, json};

use crate::app::{App, Chat, GIT, agent, claude, git, removal_waits, repository, writes};
use crate::common::{self, Project};

/// A repository with `src/lib.rs`.
fn project() -> Project {
    repository(&[("src/lib.rs", "pub fn a() {}\n")])
}

/// The name Glint gives the commit the project is on.
fn head(project: &Project) -> String {
    git(project.root(), &["rev-parse", "--short=7", "HEAD"])
}

fn read(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

/// The past chat `id` of the worktree `name`, as the list of chats names it.
pub(super) fn past_chat(project: &Project, name: &str, id: &str) -> SessionSummary {
    SessionSummary {
        id: id.into(),
        title: name.into(),
        modified: std::time::UNIX_EPOCH,
        path: PathBuf::new(),
        agent: glint_agent::Agent::Claude,
        folder: made(project, name),
        branch: Some(format!("glint/{name}")),
        profile: None,
        machine: None,
    }
}

/// The folder Glint makes the worktree `name` in.
fn made(project: &Project, name: &str) -> PathBuf {
    project.path(".glint/worktrees").join(name)
}

impl App<'_> {
    fn place(&mut self, chat: &Chat) -> Place {
        chat.read_with(self.cx, |chat, _| chat.place())
    }

    fn folder(&mut self, chat: &Chat) -> PathBuf {
        chat.read_with(self.cx, |chat, _| chat.session().cwd().to_path_buf())
    }

    /// Why the chat has no worktree any more.
    fn ended(&mut self, chat: &Chat) -> Option<String> {
        chat.read_with(self.cx, |chat, _| chat.worktree_ended().map(|it| it.text()))
    }
}

// ----- where a chat starts -----

/// A place that is picked is kept, and the next new chat starts there. "New Chat in a Worktree" is
/// for its own chat alone.
#[gpui_kit::test]
fn a_new_chat_starts_where_the_last_pick_says(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let first = app.blank_chat();
    assert_eq!(app.place(&first), Place::Local);
    let second = app.new_by(|app| app.run("glint.agent.newWorktreeChat"));
    assert_eq!(app.place(&second), Place::Worktree);
    assert_eq!(app.settings().get("glint.agent.worktree"), None);

    app.with(&first, |chat, _, cx| chat.pick_place(Place::Worktree, cx));
    app.until("the kept choice", |app| {
        app.settings()["glint.agent.worktree"] == true
    });
    let third = app.new_by(|app| {
        app.act(|ws, window, cx| ws.new_chat_in_front(window, cx));
    });
    assert_eq!(app.place(&third), Place::Worktree);
}

/// The first message makes the worktree from the project's commit, and the agent works there alone.
/// A message sent meanwhile waits for it.
#[gpui_kit::test]
fn the_first_message_creates_the_worktree(cx: &mut TestAppContext) {
    let project = project();
    let head = head(&project);
    let mut app = App::open(&project, json!({ "glint.agent.worktree": true }), cx);
    let chat = app.new_chat("first", &[writes("x.rs", "x"), writes("y.rs", "y")]);
    let meanwhile = app.with(&chat, |chat, _, cx| {
        chat.send("Fix the caret blink", cx);
        chat.send("And the cursor", cx);
        chat.worktree_notes()
    });
    assert_eq!(meanwhile, ["Creating the worktree…"]);
    app.until("both turns", |app| app.turns(&chat) == 2);
    let from = format!("Created glint/fix-the-caret-blink from main at {head}");
    assert_eq!(app.notes(&chat), [from]);
    assert_eq!(app.said(&chat), ["Fix the caret blink", "And the cursor"]);
    let worktree = made(&project, "fix-the-caret-blink");
    assert_eq!(app.folder(&chat), worktree);
    let has = |folder: &Path| ["x.rs", "y.rs"].map(|file| folder.join(file).exists());
    assert_eq!(has(&worktree), [true, true]);
    assert_eq!(has(project.root()), [false, false]);

    // From a commit no branch names, it is named once.
    project.git(&["checkout", "-q", "--detach"]);
    let chat = app.worktree_chat("Detached", &[vec![]]);
    let from = format!("Created glint/detached from {head}");
    assert_eq!(app.notes(&chat), [from]);
}

/// When git cannot make the worktree, the chat shows its words, every message is back in the
/// field, and no agent has started. The chat is never Local by itself.
#[gpui_kit::test]
fn a_failed_creation_gives_the_messages_back(cx: &mut TestAppContext) {
    let project = project();
    // A file where the folder of worktrees goes.
    project.write(".glint/worktrees", "in the way\n");
    // The chat has its CLI from the start: one found later would start it afresh, which a blank
    // chat does without its notes.
    let program = claude(&project, "agent", &[writes("x.rs", "x")]);
    let settings = json!({ "glint.agent.worktree": true, "glint.agent.claudePath": program });
    let mut app = App::open(&project, settings, cx);
    let chat = app.blank_chat();
    app.with(&chat, |chat, _, cx| {
        chat.send("First", cx);
        chat.send("Second", cx);
    });
    app.until("git's refusal", |app| {
        let notes = app.notes(&chat);
        notes.iter().any(|note| {
            note.starts_with("Could not create the worktree: ") && note.contains("fatal:")
        })
    });
    chat.read_with(app.cx, |chat, cx| {
        assert_eq!(chat.draft(cx), "First\n\nSecond");
        assert!(chat.is_blank() && chat.chat_worktree().is_none());
        assert_eq!(chat.place(), Place::Worktree);
    });
    assert!(fake::received(&agent(&project, "agent")).is_empty());
}

/// New Chat in a chat with a worktree starts one with a worktree of its own. Two that begin at once
/// never share one, nor touch the project.
#[gpui_kit::test]
fn two_chats_write_apart(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let first = app.worktree_chat("Change the same file", &[writes("same.rs", "first")]);
    let others = ["second", "third"].map(|name| {
        app.bring_to_front(&first);
        let chat = app.new_chat(name, &[writes("same.rs", name)]);
        assert_eq!(app.place(&chat), Place::Worktree);
        assert!(chat.read_with(app.cx, |chat, _| chat.chat_worktree().is_none()));
        chat
    });
    app.act(|_, _, cx| {
        for chat in &others {
            chat.update(cx, |chat, cx| chat.send("Change the same file too", cx));
        }
    });
    app.until("both turns", |app| {
        others.iter().all(|chat| app.turns(chat) == 1)
    });
    let [second, third] = others;
    let written = [first, second, third].map(|chat| read(&app.worktree(&chat).join("same.rs")));
    assert_eq!(written, ["first\n", "second\n", "third\n"]);
    assert!(!project.path("same.rs").exists());
}

// ----- the worktree's files in the window -----

/// The tab of a chat in a worktree has the branch's icon, but while the chat works. With such a
/// chat in front the tools and the title stay on the project (as the owner changed it).
#[gpui_kit::test]
fn a_worktree_chat_in_front_marks_its_tab_and_keeps_the_window_on_the_project(
    cx: &mut TestAppContext,
) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    app.act(|ws, window, cx| ws.focus_tool(ToolId::Changes, window, cx));
    let turns = [vec![], vec![Step::Wait("go".into())]];
    let chat = app.worktree_chat("Fix the tab", &turns);
    let tab = |app: &mut App| {
        app.workspace.read_with(app.cx, |ws, cx| {
            let tab = ws.items_of::<AgentItem>(cx).remove(0);
            let tab = tab.read(cx);
            (tab.tab_icon(cx), tab.tab_tooltip(cx))
        })
    };
    let branch = TabIcon::Lucide(glint_ui::IconName::GitBranch);
    let (icon, tooltip) = tab(&mut app);
    assert_eq!(icon, branch);
    let says = "Fix the tab\nWorktree glint/fix-the-tab";
    assert_eq!(tooltip.as_deref(), Some(says));
    let (folder, title) = app.workspace.read_with(app.cx, |ws, cx| {
        let changes = ws.items_of::<ChangesItem>(cx).remove(0);
        let tool = changes.read(cx).tool().read(cx);
        let folder = tool.repository().map(|it| it.work_dir().to_path_buf());
        (folder, ws.title_name(cx))
    });
    assert_eq!(folder.as_deref(), Some(project.root()));
    let name = project.root().file_name().and_then(|name| name.to_str());
    assert_eq!(title.as_deref(), name);

    app.with(&chat, |chat, _, cx| chat.send("And more", cx));
    app.until("the turn", |app| app.runs(&chat));
    assert_eq!(tab(&mut app).0, TabIcon::Busy);
    fake::open_gate(&agent(&project, "Fix-the-tab"), "go").expect("the gate");
    app.until("its end", |app| !app.runs(&chat));
    assert_eq!(tab(&mut app).0, branch);
}

/// A worktree's file that is open reloads when the agent writes it. So it does where the person
/// keeps the worktrees outside the project (`glint.agent.worktreeFolder`), a choice an open chat
/// takes at once. Nothing brings the window to the front here: the watcher's word is what reloads
/// it.
#[gpui_kit::test]
fn open_worktree_files_reload_inside_and_outside_the_project(cx: &mut TestAppContext) {
    let project = project();
    let elsewhere = TempDir::new("worktrees").expect("a folder");
    let options = WorkspaceOptions {
        watch: true,
        ..common::options()
    };
    let mut app = App::open_with(options, &project, json!({}), cx);
    let inside = app.worktree_chat("Inside", &[vec![]]);
    let outside = app.new_chat("Outside", &[vec![]]);
    let settings = json!({ "glint.agent.worktreeFolder": elsewhere.path() });
    common::settings(&settings.to_string(), app.cx);
    app.say("Outside", &outside);
    for (chat, folder) in [(inside, project.root()), (outside, elsewhere.path())] {
        let worktree = app.worktree(&chat);
        assert!(worktree.starts_with(folder), "{}", worktree.display());
        let file = worktree.join("src/lib.rs");
        app.open_file(&file);
        let written = "pub fn written_by_the_agent() {}\n";
        app.until("the tab reloads", |app| {
            // The system may begin to report a little later than it was asked to: the agent
            // writes until it is heard.
            std::fs::write(&file, written).expect("the agent writes");
            app.workspace.read_with(app.cx, |ws, cx| {
                let open = ws.document(&file).expect("the open file").read(cx);
                open.text() == written
            })
        });
    }
}

/// A worktree's file names its branch in the tab and saves into the worktree. No language server
/// reads it, and the status bar says so; the project's own file has its server.
#[gpui_kit::test]
fn a_worktree_file_opens_marked_and_without_a_server(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    app.worktree_chat("Mark it", &[vec![]]);
    let own = project.path("src/lib.rs");
    app.open_file(&own);
    let servers = common::serve(FakeOptions::default(), &app.workspace, app.cx);

    let file = made(&project, "mark-it").join("src/lib.rs");
    app.open_file(&file);
    let item = common::active_editor(&app.workspace, app.cx);
    let (title, detail, crumbs) = item.read_with(app.cx, |item, cx| {
        let detail = item.tab_detail(cx).map(|detail| detail.to_string());
        let title = item.tab_title(cx).to_string();
        (title, detail, item.breadcrumb_root(cx))
    });
    assert_eq!(
        (title.as_str(), detail.as_deref()),
        ("lib.rs", Some("glint/mark-it"))
    );
    assert_eq!(crumbs, Some(project.path(".glint/worktrees")));

    common::typed("// edited\n", app.cx);
    app.run("workbench.action.files.save");
    app.until("the save", |_| read(&file).contains("// edited"));
    assert_eq!(read(&own), "pub fn a() {}\n");

    let server = app.act(|ws, _, cx| ws.active_language_server(cx));
    assert_eq!(server, None);
    let started = servers.started();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].text(&own).as_deref(), Some("pub fn a() {}\n"));
    assert_eq!(started[0].text(&file), None);
    assert!(app.cx.debug_bounds("info-worktree-lsp").is_some());
    assert!(app.cx.debug_bounds("info-worktree-open").is_some());
}

// ----- its work, merged -----

/// Review opens the Changes of the worktree against the branch it was made from, and Merge there
/// brings the chat with its merge card. Merge commits the work and merges it into the project's
/// branch. The chat goes on in its worktree, and can merge again.
#[gpui_kit::test]
fn a_chats_work_is_reviewed_merged_and_merged_again(cx: &mut TestAppContext) {
    let project = project();
    project.git(&["branch", "other"]);
    let mut app = App::open(&project, json!({}), cx);
    let turns = [
        writes("src/lib.rs", "pub fn b() {}"),
        writes("two.rs", "two"),
    ];
    let chat = app.worktree_chat("Review me", &turns);
    app.until("the bar", |app| app.bar(&chat).is_some());
    assert_eq!(app.bar(&chat).as_deref(), Some("1 file changed +1 −1"));

    common::click("agent-worktree-review", app.cx);
    let worktree = app.worktree(&chat);
    let tool = app.compared(Some(&worktree));
    let title = app.workspace.read_with(app.cx, |ws, cx| {
        let tabs = ws.items_of::<ChangesItem>(cx);
        let tab = tabs.iter().find(|tab| tab.read(cx).tool() == &tool);
        tab.expect("its tab").read(cx).tab_title(cx).to_string()
    });
    assert_eq!(title, "Changes · review-me");
    // It compares with what Merge goes into: no other branch can be picked there.
    tool.update(app.cx, |tool, cx| tool.pick_base(Some("other".into()), cx));
    app.cx.run_until_parked();
    tool.read_with(app.cx, |tool, _| {
        assert_eq!(tool.heading(), ("main".into(), "glint/review-me".into()));
        assert_eq!(tool.base(), Some("main"));
        let files = &tool.comparison().expect("a comparison").files;
        let paths = files.iter().map(|file| file.path.as_path());
        assert!(paths.eq([Path::new("src/lib.rs")]));
    });

    common::click("changes-merge-worktree", app.cx);
    let card = app.card_with("Merge", &chat);
    assert!(app.in_sight(&chat));
    assert_eq!(card.title, "Merge glint/review-me into main");
    let lines = [
        "1 file changed +1 −1 · 0 commits",
        "Commit message: Review me",
    ];
    assert_eq!(card.lines, lines);
    assert_eq!(card.buttons, ["Merge", "Cancel"]);
    app.press("Merge", &chat);
    app.until("the merge", |app| {
        app.bar(&chat).is_none() && app.card(&chat).is_none()
    });
    let merged =
        |project: &Project| format!("Merged glint/review-me into main · {}", head(project));
    let first = merged(&project);
    assert_eq!(app.notes(&chat).last(), Some(&first));
    assert_eq!(project.read("src/lib.rs"), "pub fn b() {}\n");
    let subject = git(project.root(), &["log", "-1", "--format=%s"]);
    assert_eq!(subject, "Merge branch 'glint/review-me'");

    app.say("More", &chat);
    app.merge_card(&chat);
    app.press("Merge", &chat);
    app.until("the second merge", |app| app.card(&chat).is_none());
    assert_eq!(project.read("two.rs"), "two\n");
    let notes = app.notes(&chat);
    assert!(notes.ends_with(&[first, merged(&project)]), "{notes:?}");
}

/// What is in the way of a merge is said on its card, which checks again when the project's git
/// changes, with the way out. Cancel changes nothing.
#[gpui_kit::test]
fn the_merge_card_states(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.worktree_chat("States", &[writes("src/lib.rs", "pub fn b() {}")]);
    let worktree = app.worktree(&chat);
    app.merge_card(&chat);
    let says = |line: &str, buttons: &[&str], app: &mut App| {
        app.with(&chat, |chat, _, cx| chat.git_changed(cx));
        app.until(line, |app| {
            let card = app.card(&chat).expect("the card");
            card.lines.iter().any(|it| it == line)
        });
        assert_eq!(
            app.card(&chat).expect("the card").buttons,
            buttons,
            "{line}"
        );
    };

    project.git(&["switch", "-q", "-c", "feature-x"]);
    let elsewhere = "The project is on feature-x. Merge goes into main.";
    says(elsewhere, &["Switch to main", "Cancel"], &mut app);
    app.press("Switch to main", &chat);
    app.card_with("Merge", &chat);
    let on = git(project.root(), &["branch", "--show-current"]);
    assert_eq!(on, "main");

    project.write("src/lib.rs", "pub fn local() {}\n");
    let local = "Commit or stash these in the project first: src/lib.rs.";
    says(local, &["Open Git", "Cancel"], &mut app);
    app.press("Open Git", &chat);
    let tools = app
        .workspace
        .read_with(app.cx, |ws, cx| ws.items_of::<GitItem>(cx).len());
    assert_eq!(tools, 1);
    app.bring_to_front(&chat);
    app.press("Cancel", &chat);
    assert!(app.card(&chat).is_none());
    assert_eq!(project.read("src/lib.rs"), "pub fn local() {}\n");
    project.git(&["checkout", "-q", "--", "src/lib.rs"]);

    // Either side in the middle of a merge of its own.
    app.merge_card(&chat);
    let head = git(project.root(), &["rev-parse", "HEAD"]);
    let own = git(&worktree, &["rev-parse", "--absolute-git-dir"]);
    for (folder, line) in [
        (
            project.path(".git"),
            "The project is in the middle of a merge. Finish it first.",
        ),
        (
            own.into(),
            "The chat's worktree is in the middle of a merge. Finish it there first.",
        ),
    ] {
        let merge = folder.join("MERGE_HEAD");
        std::fs::write(&merge, format!("{head}\n")).expect("a merge begins");
        says(line, &["Cancel"], &mut app);
        std::fs::remove_file(merge).expect("it ends");
    }
}

/// While a chat's merge runs its worktree stays, also once the card was opened again and closed:
/// Remove Worktree… is dimmed and does nothing, and a second Merge is dimmed. The question of
/// another worktree, whose chat goes to the Trash meanwhile, never takes the running merge's
/// place. With its card closed, the merge says in the chat how it ended.
#[gpui_kit::test]
fn a_running_merge_holds_removals_and_says_how_it_ended(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.worktree_chat("Merge on", &[writes("src/lib.rs", "pub fn chat() {}")]);
    app.worktree_chat("Other one", &[writes("o.rs", "o")]);
    app.bring_to_front(&chat);
    main_moves_on(&project);
    app.merge_card(&chat);

    // What the other worktree would lose is read, and only the answer to it is left to come, when
    // the merge starts.
    app.cx.run_until_parked();
    let reads = |app: &mut App| while app.cx.dispatcher.tick(true) {};
    let other = past_chat(&project, "other-one", "other");
    app.cx.update(|_, cx| {
        chat.update(cx, |chat, cx| chat.trash_with_worktree(other, cx));
    });
    reads(&mut app);
    app.cx.dispatcher.tick(false);
    reads(&mut app);
    let (remove, merge) = app.cx.update(|window, cx| {
        let remove = chat.update(cx, |chat, cx| {
            chat.merge_worktree(cx);
            chat.ask_remove_worktree(cx);
            chat.open_merge_card(window, cx);
            chat.cancel_worktree_card(cx);
            removal_waits(chat)
        });
        window.render_frame(cx);
        let merge = window.find("agent-worktree-merge");
        (remove, merge.description().map(str::to_owned))
    });
    assert_eq!(remove.as_deref(), Some("Remove when the merge is done."));
    assert_eq!(merge.as_deref(), Some("A merge is running."));
    let ended = "Nothing was merged: conflicts in src/lib.rs.";
    app.until("the merge's end", |app| {
        app.notes(&chat).iter().any(|note| note == ended)
    });
    let notes = app.notes(&chat);
    let later = "Remove glint/other-one when the merge is done.";
    let both = [later, ended].map(str::to_owned);
    assert!(notes.ends_with(&both), "{notes:?}");
    assert_eq!(app.card(&chat), None);
    for name in ["merge-on", "other-one"] {
        assert!(made(&project, name).exists(), "{name} went");
    }
    assert_eq!(app.ended(&chat), None);
}

/// Another commit on the project's branch changes `src/lib.rs`.
pub(super) fn main_moves_on(project: &Project) {
    project.write("src/lib.rs", "pub fn main_side() {}\n");
    project.git(&["commit", "-q", "-am", "main moves on"]);
}

/// A merge with conflicts leaves the project as it is and asks. Merge Anyway leaves them in the
/// project, until its merge ends there. Resolve in Chat has the agent merge the project's branch
/// into its own, and the card checks again when that turn ends.
#[gpui_kit::test]
fn conflicts_go_to_the_project_or_are_resolved_in_the_chat(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let resolve = Step::Shell(format!(
        "{GIT} merge main; echo 'pub fn both() {{}}' > src/lib.rs; {GIT} commit -qam resolved"
    ));
    let turns = [writes("src/lib.rs", "pub fn chat() {}"), vec![resolve]];
    let chat = app.worktree_chat("Resolve it", &turns);
    main_moves_on(&project);
    let moved = head(&project);
    let conflicts = |app: &mut App| {
        app.merge_card(&chat);
        app.press("Merge", &chat);
        app.card_with("Resolve in Chat", &chat)
    };

    let card = conflicts(&mut app);
    let line = "main changed these files too: src/lib.rs. The chat's work is committed on glint/resolve-it.";
    assert_eq!(card.lines, [line]);
    assert_eq!(card.buttons, ["Resolve in Chat", "Merge Anyway", "Cancel"]);
    app.press("Cancel", &chat);
    assert!(app.card(&chat).is_none());
    assert_eq!(head(&project), moved);
    assert_eq!(git(project.root(), &["status", "--porcelain"]), "");

    conflicts(&mut app);
    app.press("Merge Anyway", &chat);
    let card = app.card_with("Open Git", &chat);
    let line = "Resolve the conflicts in src/lib.rs in the project, then commit.";
    assert_eq!(card.lines, [line]);
    assert_eq!(card.buttons, ["Open Git"]);
    assert!(project.path(".git/MERGE_HEAD").exists());
    assert!(project.read("src/lib.rs").contains("<<<<<<<"));
    project.git(&["merge", "--abort"]);
    app.with(&chat, |chat, _, cx| chat.git_changed(cx));
    app.until("the card goes", |app| app.card(&chat).is_none());

    conflicts(&mut app);
    app.press("Resolve in Chat", &chat);
    let request = "Merge main into this branch and resolve the conflicts in src/lib.rs, then commit the result.";
    assert_eq!(app.said(&chat), ["Resolve it", request]);
    app.card_with("Merge", &chat);
    assert_eq!(head(&project), moved);
    app.press("Merge", &chat);
    app.until("the merge", |app| app.card(&chat).is_none());
    assert_eq!(project.read("src/lib.rs"), "pub fn both() {}\n");
}

// ----- removal -----

/// Remove Worktree… says what would be lost and asks; without a loss it goes at once. The chat then
/// has a line that says so instead of its field, and nothing goes from it any more: its folder is
/// gone, and the project is not where it worked.
#[gpui_kit::test]
fn remove_the_worktree(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.worktree_chat("Remove me", &[writes("scratch.rs", "s")]);
    app.run("glint.agent.removeWorktree");
    let card = app.card_with("Remove", &chat);
    assert_eq!(card.title, "Remove the worktree glint/remove-me?");
    let line = "1 changed file that is not committed will be lost, with the files copied from .worktreeinclude.";
    assert_eq!(card.lines, [line]);
    assert_eq!(card.buttons, ["Remove", "Cancel"]);
    app.press("Remove", &chat);
    app.until("the removal", |app| app.ended(&chat).is_some());
    let ended = app.ended(&chat);
    assert_eq!(ended.as_deref(), Some("This chat's worktree was removed."));
    assert!(!made(&project, "remove-me").exists());
    common::frame(app.cx);
    assert!(app.cx.debug_bounds("agent-worktree-ended").is_some());
    app.with(&chat, |chat, _, cx| chat.send("One more thing", cx));
    assert_eq!(app.said(&chat), ["Remove me"]);
    assert!(!app.runs(&chat));

    let clean = app.new_by(|app| common::click("agent-worktree-new-chat", app.cx));
    app.talk_to("clean", &[vec![]], &clean);
    app.with(&clean, |chat, _, cx| chat.start_in(Place::Worktree, cx));
    app.say("Clean one", &clean);
    app.run("glint.agent.removeWorktree");
    app.until("the removal", |app| app.ended(&clean).is_some());
    assert!(!made(&project, "clean-one").exists());
}

/// Removals asked at the same moment all end. A chat's own worktree goes, and the chat says so,
/// though an earlier chat of it and the chat of another worktree go to the Trash as well. The
/// other one would lose work, and is asked about first. Two that lose nothing both go unasked.
/// Each conversation goes once its worktree went.
#[gpui_kit::test]
fn removals_at_once_all_end(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let own = app.worktree_chat("Own one", &[writes("a.rs", "a")]);
    app.worktree_chat("Other one", &[writes("b.rs", "b")]);
    app.worktree_chat("Why one", &[vec![]]);
    app.worktree_chat("Zed one", &[vec![]]);
    app.bring_to_front(&own);
    // The past chats whose conversation goes. They have no transcript on the disk.
    let gone = Rc::new(RefCell::new(Vec::new()));
    let hear = gone.clone();
    app.cx.update(|_, cx| {
        own.update(cx, |chat, _| chat.set_remover(Arc::new(|_| Ok(()))));
        cx.subscribe(&own, move |_, event: &AgentEvent, _| {
            if let AgentEvent::ChatTrashed(summary) = event {
                hear.borrow_mut().push(summary.id.clone());
            }
        })
        .detach();
    });
    let went = |id: &str| gone.borrow().iter().any(|it| it == id);

    app.run("glint.agent.removeWorktree");
    app.card_with("Remove", &own);
    let folder = made(&project, "own-one");
    app.cx
        .update(|_, cx| own.update(cx, |chat, cx| chat.remove_worktree(cx)));
    while app
        .cx
        .update(|_, cx| removal::busy_in(&folder, cx))
        .is_none()
    {
        assert!(app.cx.dispatcher.tick(false), "its removal never began");
    }
    app.cx.update(|_, cx| {
        own.update(cx, |chat, cx| {
            chat.trash_with_worktree(past_chat(&project, "own-one", "earlier"), cx);
            chat.trash_with_worktree(past_chat(&project, "other-one", "other"), cx);
        });
    });
    // Nothing asks about the worktree that goes.
    while app.cx.dispatcher.tick(false) {
        let asked = app.card(&own).map(|card| card.title);
        assert_ne!(asked.as_deref(), Some("Remove the worktree glint/own-one?"));
    }
    app.until("its removal", |app| app.ended(&own).is_some());
    let ended = app.ended(&own);
    assert_eq!(ended.as_deref(), Some("This chat's worktree was removed."));
    assert!(!folder.exists());
    let card = app.card_with("Remove", &own);
    assert_eq!(card.title, "Remove the worktree glint/other-one?");
    assert!(made(&project, "other-one").exists() && !went("other"));
    app.with(&own, |chat, _, cx| chat.remove_worktree(cx));
    app.until("the other chat", |_| went("other"));
    assert!(!made(&project, "other-one").exists());

    app.with(&own, |chat, _, cx| {
        chat.trash_with_worktree(past_chat(&project, "why-one", "why"), cx);
        chat.trash_with_worktree(past_chat(&project, "zed-one", "zed"), cx);
    });
    app.until("both chats", |_| went("why") && went("zed"));
    for name in ["why-one", "zed-one"] {
        assert!(!made(&project, name).exists(), "{name} stays");
    }
    assert_eq!(app.errors(&own), Vec::<String>::new());
}

/// The state of a chat, as a restart keeps it, that works in `folder`.
fn kept(folder: &Path, branch: &str, more: Value) -> Value {
    let mut state = json!({
        "agent": "claude",
        "worktree": { "folder": folder, "branch": branch },
    });
    let more = more.as_object().cloned().unwrap_or_default();
    state.as_object_mut().expect("an object").extend(more);
    state
}

/// Glint never removes a worktree it did not make. Merge goes from there into the branch the
/// project is on.
#[gpui_kit::test]
fn a_foreign_worktree_is_not_removed(cx: &mut TestAppContext) {
    let project = project();
    let theirs = project.path(".claude/worktrees/bold-otter");
    let folder = theirs.to_string_lossy();
    project.git(&["worktree", "add", "-q", "-b", "bold-otter", &folder]);
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.blank_chat();
    let state = kept(&theirs, "bold-otter", json!({}));
    app.with(&chat, |chat, _, cx| chat.restore_state(&state, cx));
    let (remove, base) = chat.read_with(app.cx, |chat, _| {
        let base = chat.chat_worktree().map(|worktree| worktree.base_label());
        (removal_waits(chat), base)
    });
    let why = "Made outside Glint. Remove it where it was made.";
    assert_eq!(remove.as_deref(), Some(why));
    assert_eq!(base.as_deref(), Some("main"));
    app.run("glint.agent.removeWorktree");
    common::settle(app.cx);
    assert!(app.card(&chat).is_none());
    assert!(theirs.join("src/lib.rs").exists());
}

// ----- a chat that comes back -----

/// A chat that was closed comes back in its worktree, and works on there.
#[gpui_kit::test]
fn a_closed_worktree_chat_reopens_there(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.worktree_chat("Reopen me", &[vec![]]);
    let chat = app.reopen(chat);
    let worktree = made(&project, "reopen-me");
    assert_eq!(app.folder(&chat), worktree);
    let known = chat.read_with(app.cx, |chat, _| {
        let known = chat.session().worktree();
        known.map(|worktree| worktree.path.clone())
    });
    assert_eq!(known.as_ref(), Some(&worktree));
    app.talk_to("again", &[writes("two.rs", "two")], &chat);
    app.say("Go on", &chat);
    assert!(worktree.join("two.rs").exists() && !project.path("two.rs").exists());
}

/// A chat whose worktree is gone keeps its conversation, and says so instead of its field.
#[gpui_kit::test]
fn a_gone_worktree_keeps_its_conversation(cx: &mut TestAppContext) {
    let project = project();
    let lines = [
        r#"{"type":"user","sessionId":"gone-1","message":{"role":"user","content":"Fix the caret"}}"#,
        r#"{"type":"assistant","sessionId":"gone-1","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"Fixed."}]}}"#,
    ];
    project.write(".git/gone-1.jsonl", lines.join("\n"));
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.blank_chat();
    let told = json!({ "session": "gone-1", "transcript": project.path(".git/gone-1.jsonl") });
    let state = kept(&made(&project, "was-here"), "glint/was-here", told);
    app.with(&chat, |chat, _, cx| chat.restore_state(&state, cx));
    app.until("its conversation", |app| {
        chat.read_with(app.cx, |chat, _| !chat.is_blank())
    });
    assert_eq!(app.said(&chat), ["Fix the caret"]);
    assert_eq!(app.answers(&chat), ["Fixed."]);
    let ended = "This chat's worktree is gone: .glint/worktrees/was-here";
    assert_eq!(app.ended(&chat).as_deref(), Some(ended));
    common::frame(app.cx);
    assert!(app.cx.debug_bounds("agent-worktree-ended").is_some());
    assert!(app.cx.debug_bounds("agent-worktree-new-chat").is_some());
}

/// "Open the Chat's Worktree in a New Window" opens it as a project of its own. It is trusted as
/// its project is: git runs its hooks and filters there too. That a folder which only claims to be
/// a worktree stays untrusted is tested in `agent_path.rs`.
#[gpui_kit::test]
fn the_worktree_opens_in_its_own_window_trusted_as_its_project_is(cx: &mut TestAppContext) {
    let project = project();
    glint_base::persistence::trust_folder(project.root()).expect("trusted");
    let mut app = App::open(&project, json!({}), cx);
    let chat = app.worktree_chat("New window", &[vec![]]);
    let worktree = app.worktree(&chat);
    app.run("glint.agent.openWorktreeInNewWindow");
    let untrusted = app.cx.update(|_, cx| {
        let window = glint_app::app::window_with_root(&worktree, None, cx);
        let (_, workspace) = window.expect("its window");
        let workspace = workspace.upgrade().expect("its workspace").read(cx);
        let project = workspace.project().expect("its project").read(cx);
        let repository = project.project().repository().expect("its repository");
        repository.options().untrusted
    });
    assert!(!untrusted);
}

//! What is written about changed lines, given to an agent's chat, in the app: the chat that gets a
//! folder's comments and its findings, one set of comments a folder in every diff of its working
//! tree, and both kept across a restart.
//!
//! The comments and the findings are written through their folder's store, as a diff's box and a
//! chat's reply write them (`glint-agent-ui`'s `tests/comments.rs` and `tests/findings.rs`). The
//! agents are stand-in CLIs (`glint_agent::fake`, shell scripts) that note what they read.

#![cfg(unix)]

use std::path::Path;

use glint_agent::fake::{self, Step, codex as server};
use glint_agent::{Agent, EntryKind};
use glint_agent_ui::agent::Place;
use glint_agent_ui::changes::ChangesTool;
use glint_base::item::OpenMode;
use glint_base::persistence::{CommentsKeeper, FindingsKeeper};
use glint_base::tools::{Dock, ToolId};
use glint_git_ui::diff::comments::{self, Base, DraftKey, LineComment, Side};
use glint_git_ui::diff::findings::{self, Placed, Review, Severity, State, Written};
use glint_tabs::items::tools::{ChangesItem, DiffItem};
use gpui_kit::{Entity, TestAppContext};
use serde_json::{Value, json};

use crate::app::{App, Chat, agent, claude};
use crate::common::{self, Project};

/// `src/lib.rs` as committed, and as the agent left it: line 2 changed.
const LIB: &str = "pub fn one() -> u32 {\n    1\n}\n\npub fn two() -> u32 {\n    2\n}\n";
const LIB_NEW: &str = "pub fn one() -> u32 {\n    10\n}\n\npub fn two() -> u32 {\n    2\n}\n";
/// `src/main.rs` as committed, and with its third line removed.
const MAIN: &str =
    "fn main() {\n    let total = 1;\n    let unused = 2;\n    println!(\"{total}\");\n}\n";
const MAIN_NEW: &str = "fn main() {\n    let total = 1;\n    println!(\"{total}\");\n}\n";

/// A comment on `src/lib.rs`'s changed line, and the message that gives it to a chat.
const TEN: (&str, u32, &str, &str) = ("src/lib.rs", 2, "    10", "Why ten?");
const TEN_SENT: &str = "Comments on the changes:\n\nsrc/lib.rs:2\n>     10\nWhy ten?";

/// Another, on `src/main.rs`.
const TOTAL: (&str, u32, &str, &str) = ("src/main.rs", 2, "    let total = 1;", "Keep it.");
const TOTAL_SENT: &str =
    "Comments on the changes:\n\nsrc/main.rs:2\n>     let total = 1;\nKeep it.";

/// A finding on `src/lib.rs`'s changed line, as an agent's reply writes it, and what Fix sends.
const GUESS: &str = r#"{"file": "src/lib.rs", "line": 2, "severity": "bug", "title": "Ten is a guess", "detail": "Say why."}"#;
const FIX_GUESS: &str = "Fix this issue: Ten is a guess (src/lib.rs:2). Say why.";

/// The first words of the request about what is not committed.
const UNCOMMITTED: &str = "Find issues in the changes: what is not committed (git diff HEAD, and the new files git status lists).";

/// A project whose `src/lib.rs` and `src/main.rs` an agent changed.
fn project() -> Project {
    let project = Project::new(&[("src/lib.rs", LIB), ("src/main.rs", MAIN)]);
    project.commit();
    project.write("src/lib.rs", LIB_NEW);
    project.write("src/main.rs", MAIN_NEW);
    project
}

/// A reply whose findings are `lines`.
fn finds(lines: &[&str]) -> Vec<Step> {
    let text = format!("Read.\n\n```glint-findings\n{}\n```", lines.join("\n"));
    let content = json!([{"type": "text", "text": text}]);
    let reply = json!({"type": "assistant", "message": {"id": "m", "content": content}});
    vec![Step::Say(reply.to_string())]
}

impl App<'_> {
    /// Keeps the comments and the findings in Glint's data folder, as Glint does. It keeps none
    /// by itself while its settings are in memory, as they are here.
    fn keeps_them(self) -> Self {
        self.cx.update(|_, cx| {
            comments::set_keeper(CommentsKeeper, cx);
            findings::set_keeper(FindingsKeeper, cx);
        });
        self
    }

    /// Says that the last message of `chat` asks for issues, and starts with `words`.
    fn asked(&mut self, chat: &Chat, words: &str) {
        let last = self.said(chat).pop().unwrap_or_default();
        assert!(
            findings::is_request(&last) && last.starts_with(words),
            "{last}"
        );
    }

    /// The Changes tool, opened in the left panel (chats open on the right), once it has compared.
    pub fn changes(&mut self) -> Entity<ChangesTool> {
        self.act(|ws, window, cx| ws.new_tool(ToolId::Changes, Some(Dock::Left), window, cx));
        self.compared(None)
    }

    /// A comment on a line (from 1) of the new side of a file in `folder`, as a box saves it.
    pub fn comment(
        &mut self,
        folder: &Path,
        (path, line, quoted, text): (&str, u32, &str, &str),
    ) -> u64 {
        let store = self.cx.update(|_, cx| comments::comments_of(folder, cx));
        let id = store.update(self.cx, |store, cx| {
            let (path, row, quoted) = (Path::new(path), line - 1, vec![quoted.to_owned()]);
            store.add(path, Side::New, row, row, quoted, text, cx)
        });
        // The window draws it by itself: no frame is asked for here.
        self.cx.run_until_parked();
        id.expect("a comment")
    }

    fn comments(&mut self, folder: &Path) -> Vec<LineComment> {
        let store = self.cx.update(|_, cx| comments::comments_of(folder, cx));
        store.read_with(self.cx, |store, _| store.comments().to_vec())
    }

    /// What the bar of the comments says in `tool`: how many there are, and what Send says.
    fn comments_bar(&mut self, tool: &Entity<ChangesTool>) -> Option<[String; 2]> {
        let bar = tool.read_with(self.cx, |tool, cx| tool.comment_bar(cx));
        bar.map(|bar| [bar.count, bar.send])
    }

    pub fn sends_comments(&mut self, tool: &Entity<ChangesTool>) {
        tool.update(self.cx, |tool, cx| tool.send_comments(cx));
        self.cx.run_until_parked();
        common::frame(self.cx);
    }

    /// Glint has one finding of the chat `chat`, which is not open: [`GUESS`].
    fn found(&mut self, chat: &str, titles: &[&str]) -> Vec<u64> {
        let found = titles.iter().enumerate().map(|(index, title)| Placed {
            written: Written {
                index,
                file: "src/lib.rs".into(),
                line: 2,
                severity: Severity::Bug,
                title: (*title).to_owned(),
                detail: "Say why.".into(),
            },
            quoted: Some("    10".into()),
        });
        let found = found.collect();
        let store = self.findings();
        store.update(self.cx, |store, cx| {
            store.replace(chat, "claude", Some(1), found, 0, cx)
        })
    }

    fn findings(&mut self) -> Entity<findings::Findings> {
        let root = self.project.root();
        self.cx.update(|_, cx| findings::findings_of(root, cx))
    }

    /// The findings of the project nobody dealt with yet.
    fn open_findings(&mut self) -> Vec<u64> {
        let store = self.findings();
        store.read_with(self.cx, |store, _| {
            store.open().iter().map(|finding| finding.id).collect()
        })
    }

    /// What a card in the chat `chat` shows.
    fn review(&mut self, chat: &str) -> Option<Review> {
        let store = self.findings();
        store.read_with(self.cx, |store, _| store.review_of_chat(chat).cloned())
    }

    /// The titles of the window's toasts.
    fn toasts(&mut self) -> Vec<String> {
        common::said(&self.workspace, self.cx)
    }
}

// ----- comments -----

/// The comments go to the chat in sight, else to the first, else to a new one with the default
/// agent, and that chat comes to the front. They leave the diffs then. The bar names the agent of
/// the chat that would get them.
#[gpui_kit::test]
fn send_goes_to_the_right_chat(cx: &mut TestAppContext) {
    let project = project();
    let program = claude(&project, "first", &[vec![], vec![]]);
    let mut app = App::open(&project, json!({ "glint.agent.claudePath": program }), cx);
    let tool = app.changes();
    let bar = |send: &str| Some(["1 comment".to_owned(), send.to_owned()]);

    // No chat.
    app.comment(project.root(), TEN);
    assert_eq!(app.comments_bar(&tool), bar("Send to Chat"));
    app.sends_comments(&tool);
    let first = app.only_chat();
    assert!(app.in_sight(&first));
    assert_eq!(app.said(&first), [TEN_SENT]);
    assert_eq!(app.comments_bar(&tool), None);
    app.until("the turn", |app| !app.runs(&first));

    // Two chats: the one in sight.
    let second = app.new_chat("second", &[vec![]]);
    app.comment(project.root(), TOTAL);
    assert_eq!(app.comments_bar(&tool), bar("Send to Claude Code"));
    app.sends_comments(&tool);
    assert_eq!(app.said(&second), [TOTAL_SENT]);
    assert_eq!(app.said(&first), [TEN_SENT]);
    app.until("the turn", |app| !app.runs(&second));

    // None in sight: the panel they are in is hidden.
    app.act(|ws, window, cx| ws.toggle_dock(Dock::Right, window, cx));
    assert!(!app.in_sight(&first) && !app.in_sight(&second));
    app.comment(project.root(), TOTAL);
    app.sends_comments(&tool);
    assert!(app.in_sight(&first));
    assert_eq!(app.said(&first), [TEN_SENT, TOTAL_SENT]);
    assert_eq!(app.said(&second), [TOTAL_SENT]);
}

/// The message goes as typed text does. While Codex works, it joins the turn (`turn/steer`).
#[gpui_kit::test]
fn sent_as_if_typed(cx: &mut TestAppContext) {
    let project = project();
    let steps = [
        server::handshake(true),
        server::thread("th-1"),
        server::turn(5, "turn-1"),
        server::says("msg-1", "Working on it."),
        // The turn ends once a message joined it.
        vec![
            server::request_of("turn/steer"),
            server::answer_last(r#"{"turnId":"turn-1"}"#),
        ],
        server::turn_ended("turn-1"),
    ];
    let program = fake::write(&agent(&project, "codex"), &steps.concat());
    let program = program.expect("the stand-in");
    let mut app = App::open(&project, json!({ "glint.agent.codexPath": program }), cx);
    let tool = app.changes();
    let chat = app.new_chat("claude", &[]);
    app.with(&chat, |chat, window, cx| {
        chat.set_agent(Agent::Codex, window, cx);
        chat.send("Refactor it", cx);
    });
    app.until("Codex's first words", |app| {
        chat.read_with(app.cx, |chat, _| {
            let mut entries = chat.session().thread().entries().iter();
            entries.any(|entry| matches!(entry.kind, EntryKind::Text { .. }))
        })
    });

    app.comment(project.root(), TOTAL);
    app.sends_comments(&tool);
    app.until("the turn", |app| !app.runs(&chat));
    assert_eq!(app.said(&chat), ["Refactor it", TOTAL_SENT]);
    let received = fake::received(&agent(&project, "codex")).into_iter();
    let mut received = received.filter_map(|line| serde_json::from_str::<Value>(&line).ok());
    let steer = received.find(|line| line["method"] == "turn/steer");
    let steer = steer.expect("it joined the turn")["params"].clone();
    assert_eq!(steer["expectedTurnId"], "turn-1");
    assert_eq!(steer["input"][0]["text"], TOTAL_SENT);
}

/// With `glint.review.send` set to `"field"`, Send puts the message after the text in the field of
/// the chat, and nothing goes.
#[gpui_kit::test]
fn send_to_the_field(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({ "glint.review.send": "field" }), cx);
    let tool = app.changes();
    let chat = app.new_chat("chat", &[vec![]]);
    app.with(&chat, |chat, window, cx| {
        chat.set_draft("Also run the tests.", window, cx)
    });
    app.comment(project.root(), TEN);
    // A file that has no change any more, so Changes does not list it, goes last and says so.
    app.comment(
        project.root(),
        ("Cargo.toml", 1, "[package]", "Which edition?"),
    );
    app.sends_comments(&tool);
    let gone = "Cargo.toml:1 (file no longer changed)\n> [package]\nWhich edition?";
    assert_eq!(
        chat.read_with(app.cx, |chat, cx| chat.draft(cx)),
        format!("Also run the tests.\n\n{TEN_SENT}\n\n{gone}")
    );
    assert!(app.in_sight(&chat));
    assert_eq!(app.comments_bar(&tool), None);
    assert!(app.said(&chat).is_empty());
    assert!(fake::received(&agent(&project, "chat")).is_empty());
}

/// A folder's comments are one set, which every diff of its working tree shows, Changes and the Git
/// tool's diff tab; the staged diff, whose new side is the index, takes none.
#[gpui_kit::test]
fn one_folder_one_set_of_comments(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let tool = app.changes();
    let id = app.comment(project.root(), TEN);
    let path = project.path("src/lib.rs");
    let diff = |app: &mut App, staged: bool| {
        app.act(|ws, window, cx| ws.open_diff(&path, staged, OpenMode::Permanent, window, cx));
        let tab = |app: &mut App| {
            app.workspace.read_with(app.cx, |ws, cx| {
                let tabs = ws.items_of::<DiffItem>(cx);
                let tab = tabs.iter().find(|tab| tab.read(cx).staged() == staged);
                tab.map(|tab| tab.read(cx).view().clone())
            })
        };
        app.until("the diff", |app| {
            let diff = tab(app);
            diff.is_some_and(|diff| {
                diff.read_with(app.cx, |diff, _| !diff.model().hunks().is_empty())
            })
        });
        common::frame(app.cx);
        tab(app).expect("the diff")
    };

    // The card of the comment written in Changes stands in the diff tab, and one more is
    // counted by both.
    let unstaged = diff(&mut app, false);
    let card =
        |id| -> &'static str { Box::leak(format!("diff-comment-card-{id}").into_boxed_str()) };
    assert!(app.cx.debug_bounds(card(id)).is_some());
    let second = app.comment(
        project.root(),
        ("src/lib.rs", 5, "pub fn two() -> u32 {", "Two stays."),
    );
    assert!(app.cx.debug_bounds(card(second)).is_some());
    let counted = unstaged.read_with(app.cx, |diff, cx| diff.comment_bar_text(cx));
    assert_eq!(counted.map(|bar| bar.count).as_deref(), Some("2 comments"));
    let bar = app.comments_bar(&tool).expect("the bar in Changes");
    assert_eq!(bar[0], "2 comments");

    project.git(&["add", "src/lib.rs"]);
    let staged = diff(&mut app, true);
    // Changes' own diff has the column too: look at the staged one alone.
    app.act(|ws, window, cx| ws.toggle_dock(Dock::Left, window, cx));
    assert!(app.cx.debug_bounds(card(id)).is_none());
    let row = staged.read_with(app.cx, |diff, _| {
        assert_eq!(diff.review_comments(), None);
        diff.row_index(Side::New, 1).expect("its changed line")
    });
    let column: &'static str = Box::leak(format!("diff-line-{row}").into_boxed_str());
    assert!(app.cx.debug_bounds(column).is_none(), "no column for the +");
}

/// And the same for Find Issues: the Review tab of a worktree's changes. Both go to the worktree's
/// own chat, though another is in sight, and it comes to the front; it is asked about its branch.
/// With that chat closed Send names no agent, says in a toast that no chat can take the comments,
/// and keeps them.
#[gpui_kit::test]
fn a_review_goes_to_its_worktrees_chat(cx: &mut TestAppContext) {
    let project = project();
    let mut app = App::open(&project, json!({}), cx);
    let other = app.new_chat("other", &[vec![]]);
    app.say("Hello", &other);
    let hundred = "pub fn one() -> u32 { 100 }";
    let writes = Step::Write {
        path: "src/lib.rs".into(),
        text: hundred.into(),
    };
    let program = claude(&project, "worktree", &[vec![writes], vec![], finds(&[])]);
    app.run("glint.agent.newWorktreeChat");
    let chat = app.chats().pop().expect("the worktree's chat");
    app.with(&chat, |chat, window, cx| {
        chat.set_program(&program, window, cx)
    });
    app.say("Make it a hundred", &chat);
    let worktree = chat.read_with(app.cx, |chat, _| chat.chat_worktree().cloned());
    let worktree = worktree.expect("its worktree");
    app.with(&chat, |chat, _, cx| chat.review_worktree(cx));
    let review = app.compared(Some(&worktree.path));
    let bar = |send: &str| Some(["1 comment".to_owned(), send.to_owned()]);

    app.bring_to_front(&other);
    app.comment(&worktree.path, ("src/lib.rs", 1, hundred, "Why?"));
    assert_eq!(app.comments_bar(&review), bar("Send to Claude Code"));
    app.sends_comments(&review);
    assert!(app.in_sight(&chat));
    let sent = "Comments on the changes:\n\nsrc/lib.rs:1\n> pub fn one() -> u32 { 100 }\nWhy?";
    assert_eq!(app.said(&chat), ["Make it a hundred", sent]);
    app.until("the turn", |app| !app.runs(&chat));

    app.bring_to_front(&other);
    review.update(app.cx, |tool, cx| tool.find_issues(cx));
    app.cx.run_until_parked();
    assert!(app.in_sight(&chat));
    let branch = &worktree.branch;
    app.asked(
        &chat,
        &format!("Find issues in the changes: the branch {branch} since it left main,"),
    );
    app.until("the turn", |app| !app.runs(&chat));

    app.comment(&worktree.path, ("src/lib.rs", 1, hundred, "Why?"));
    let tab = app.tab(&chat);
    app.act(|ws, window, cx| ws.close_item(tab, window, cx));
    app.bring_to_front(&other);
    assert_eq!(app.comments_bar(&review), bar("Send to Chat"));
    app.sends_comments(&review);
    assert_eq!(app.toasts(), ["No chat can take the comments"]);
    assert_eq!(app.comments(&worktree.path).len(), 1);
    assert_eq!(app.said(&other), ["Hello"]);
}

/// The comments, and what each chat found with what became of it, come back after a restart, and
/// Changes counts them. Comments that were sent do not; findings that were sent are no longer open,
/// but the chat's card still lists them.
#[gpui_kit::test]
fn comments_and_findings_come_back_after_a_restart(cx: &mut TestAppContext) {
    let project = project();
    let root = project.root();
    let mut app = App::open(&project, json!({}), cx).keeps_them();
    app.comment(root, TEN);
    // On a removed line: it belongs to what the diff compares with.
    let store = app.cx.update(|_, cx| comments::comments_of(root, cx));
    store.update(app.cx, |store, cx| {
        let key = DraftKey {
            path: "src/main.rs".into(),
            side: Side::Old,
            first: 2,
            last: 2,
            base: Some(Base::Rev("main".into())),
        };
        store.add_at(&key, vec!["    let unused = 2;".into()], "Who used it?", cx)
    });
    let comments = app.comments(root);
    assert_eq!(comments.len(), 2);
    let ids = app.found("chat", &["Ten is a guess", "One was right"]);
    let store = app.findings();
    store.update(app.cx, |store, cx| {
        store.mark(&ids[1..], State::Dismissed, cx)
    });
    let review = app.review("chat");
    assert!(review.is_some());

    // Glint again, with the same data folder.
    let mut again = cx.new_app();
    let mut app = App::open(&project, json!({}), &mut again).keeps_them();
    let tool = app.changes();
    assert_eq!(app.comments(root), comments);
    let bar = app.comments_bar(&tool).expect("the bar");
    assert_eq!(bar[0], "2 comments in 2 files");
    assert_eq!(app.review("chat"), review);
    assert_eq!(app.open_findings(), ids[..1]);
    let counted = tool.read_with(app.cx, |tool, cx| tool.findings_count(cx));
    assert_eq!(counted.as_deref(), Some("1 issue"));

    let chat = app.new_chat("chat", &[vec![]]);
    app.sends_comments(&tool);
    assert_eq!(app.said(&chat).len(), 1);
    let store = app.findings();
    store.update(app.cx, |store, cx| store.mark(&ids[..1], State::Sent, cx));
    let mut third = again.new_app();
    let mut app = App::open(&project, json!({}), &mut third).keeps_them();
    assert!(app.comments(root).is_empty());
    assert!(app.open_findings().is_empty());
    let card = app.review("chat").expect("the chat's card");
    assert_eq!(card.findings.len(), 2);
}

// ----- findings -----

/// Find Issues in Changes asks the chat that works in the folder, here a new one, and waits
/// for it. Show in Changes brings Changes to the front at the first finding. Fix in its diff goes
/// to the chat that found it, though another is in sight. Find Issues of the palette asks the
/// chat in front.
#[gpui_kit::test]
fn find_issues_reaches_its_chat(cx: &mut TestAppContext) {
    let project = project();
    let review = [vec![Step::Wait("review".into())], finds(&[GUESS])].concat();
    let program = claude(&project, "first", &[review, vec![]]);
    let mut app = App::open(&project, json!({ "glint.agent.claudePath": program }), cx);
    let tool = app.changes();
    let button = |app: &mut App| tool.read_with(app.cx, |tool, cx| tool.find_issues_button(cx));

    tool.update(app.cx, |tool, cx| tool.find_issues(cx));
    app.cx.run_until_parked();
    let first = app.only_chat();
    assert!(app.in_sight(&first));
    app.asked(&first, UNCOMMITTED);
    assert_eq!(button(&mut app), Some(("Finding issues…".into(), true)));
    fake::open_gate(&agent(&project, "first"), "review").expect("the gate");
    app.until("the finding", |app| {
        !app.runs(&first) && app.open_findings().len() == 1
    });
    assert_eq!(button(&mut app), Some(("Find Issues".into(), false)));

    let guess = app.open_findings()[0];
    app.act(|ws, window, cx| ws.toggle_dock(Dock::Left, window, cx));
    app.with(&first, |chat, _, cx| chat.show_findings(cx));
    let diff = tool.read_with(app.cx, |tool, _| tool.diff().clone());
    app.until("the finding in sight", |app| {
        diff.read_with(app.cx, |diff, _| diff.current_finding()) == Some(guess)
    });
    let shown = app.workspace.read_with(app.cx, |ws, cx| {
        let tab = ws.items_of::<ChangesItem>(cx)[0].entity_id();
        ws.is_shown(tab, cx)
    });
    assert!(shown, "Changes came to the front");

    let second = app.new_chat("second", &[finds(&[])]);
    diff.update(app.cx, |diff, cx| diff.fix_finding(guess, cx));
    app.cx.run_until_parked();
    assert!(app.in_sight(&first));
    assert_eq!(app.said(&first).last().map(String::as_str), Some(FIX_GUESS));
    assert!(app.said(&second).is_empty());
    assert!(app.open_findings().is_empty(), "sent");
    app.until("the turn", |app| !app.runs(&first));

    app.bring_to_front(&second);
    app.run("glint.review.findIssues");
    app.asked(&second, UNCOMMITTED);
    assert_eq!(app.said(&first).len(), 2);
}

/// Review: Fix All Issues with a finding whose chat is closed. With no chat open a new one gets
/// it, which works in the project's own folder, where the finding's lines are, though new chats
/// start in a worktree. A chat that found nothing itself gets it too. With nothing to fix it says
/// so, and opens no chat.
#[gpui_kit::test]
fn a_fix_whose_chat_closed_goes_to_a_chat_in_the_project(cx: &mut TestAppContext) {
    const FIX_ALL: &str = "glint.review.fixAllFindings";
    let project = project();
    let settings = json!({
        "glint.agent.claudePath": claude(&project, "fixer", &[vec![], vec![]]),
        "glint.agent.worktree": true,
    });
    let mut app = App::open(&project, settings, cx);
    app.run(FIX_ALL);
    assert!(app.chats().is_empty());
    assert_eq!(app.toasts(), ["No issues to fix"]);

    app.found("closed", &["Ten is a guess"]);
    app.run(FIX_ALL);
    let chat = app.only_chat();
    assert_eq!(app.said(&chat), [FIX_GUESS]);
    assert!(app.open_findings().is_empty());
    app.until("the turn", |app| !app.runs(&chat));
    chat.read_with(app.cx, |chat, _| {
        assert_eq!(chat.place(), Place::Local);
        assert_eq!(chat.session().cwd(), project.root());
    });

    app.found("closed too", &["Ten is a guess"]);
    app.run(FIX_ALL);
    assert_eq!(app.only_chat(), chat);
    assert_eq!(app.said(&chat), [FIX_GUESS, FIX_GUESS]);
    assert!(app.open_findings().is_empty());
    assert_eq!(app.toasts(), ["No issues to fix"], "nothing more was said");
}

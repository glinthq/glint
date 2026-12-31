//! Find Issues: the request a chat sends, the findings read from its reply, the Issues card drawn
//! in the chat, Fix, Fix All and Dismiss, one request at a time, and the same for every agent.
//!
//! The projects are throwaway git repositories, with git kept from the user's own
//! configuration; the agents are the stand-in CLIs of `glint_agent::fake` and a stand-in
//! ACP agent (shell scripts, so these tests run on macOS and Linux).

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::{frame, open, until, with_window};
use glint_agent::fake::{self, Step};
use glint_agent::{Agent, EntryId, EntryKind};
use glint_agent_ui::agent::{AgentEvent, AgentView, IssuesCard, Place, WorktreeOptions};
use glint_agent_ui::changes::{ChangesEvent, ChangesTool};
use glint_git_ui::diff::comments::{Side, comments_of};
use glint_git_ui::diff::findings::{self, Severity, State};
use glint_git_ui::diff::{DiffEvent, DiffView};
use glint_project::git::Repository;
use glint_tools::test_support::{TempDir, at_row, git, git_options, init_repo, write};
use gpui_kit::{AnyWindowHandle, Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

/// A folder of the test's own, removed when it ends.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = glint_platform::temp::run_dir(&format!("glint-tools-findings-{name}"));
        std::fs::remove_dir_all(&path).ok();
        std::fs::create_dir_all(&path).expect("the test's folder");
        Self(path)
    }

    fn write(&self, rel: &str, text: &str) {
        write(&self.0, rel, text).expect("write");
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// `src/lib.rs` as committed on main.
const LIB: &str = "pub fn a() {\n    let n = 1;\n    let m = 2;\n}\n";

/// A repository with one commit on main: `src/lib.rs` and `src/main.rs`.
fn repository(name: &str) -> Folder {
    let folder = Folder::new(name);
    init_repo(&folder.0).expect("init");
    folder.write("src/lib.rs", LIB);
    folder.write("src/main.rs", "fn main() {}\n");
    git(&folder.0, &["add", "-A"]).expect("add");
    git(&folder.0, &["commit", "-q", "-m", "init"]).expect("commit");
    folder
}

/// A repository with changes not committed: `src/lib.rs` changed on its second and third
/// lines, and `src/new.rs` new.
fn changed(name: &str) -> Folder {
    let folder = repository(name);
    folder.write(
        "src/lib.rs",
        "pub fn a() {\n    let n = 10;\n    let m = 20;\n}\n",
    );
    folder.write("src/new.rs", "pub fn new_thing() {}\n");
    folder
}

/// A blank chat in `root`, with `kept` as `glint.agent.worktree` says.
fn open_chat(
    cx: &mut TestAppContext,
    root: &Path,
    kept: Place,
) -> (AnyWindowHandle, Entity<AgentView>) {
    cx.executor().allow_parking();
    let root = root.to_path_buf();
    let (window, view) = open(cx, move |window, cx| {
        let mut view = AgentView::new(Some(root), "/nonexistent/claude", window, cx);
        let options = WorktreeOptions {
            git: git_options(),
            ..Default::default()
        };
        view.set_worktree_options(options, kept, cx);
        view
    });
    for _ in 0..5 {
        cx.run_until_parked();
        cx.update(|cx| view.update(cx, |view, cx| view.pump(cx)));
        frame(cx, window);
        std::thread::sleep(Duration::from_millis(20));
    }
    (window, view)
}

/// Claude Code says `text`, a whole message (`id` names it).
fn says(id: &str, text: &str) -> Step {
    Step::Say(
        json!({
            "type": "assistant",
            "message": {"id": id, "content": [{"type": "text", "text": text}]}
        })
        .to_string(),
    )
}

/// A stand-in Claude Code that answers each message the chat sends with the next of
/// `turns`, then a result.
fn claude(dir: &Path, session: &str, turns: Vec<Vec<Step>>) -> String {
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started(session),
    ];
    for turn in turns {
        steps.push(Step::Read);
        steps.extend(turn);
        steps.push(Step::Say(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into(),
        ));
    }
    fake::write(dir, &steps)
        .expect("the stand-in")
        .display()
        .to_string()
}

/// The messages the stand-in Claude Code in `dir` read, in order.
fn messages_read(dir: &Path) -> Vec<String> {
    fake::received(dir)
        .iter()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["type"] == "user")
        .filter_map(|line| line["message"]["content"].as_str().map(str::to_string))
        .collect()
}

/// The chat's program is `program`.
fn use_program(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AgentView>,
    program: &str,
) {
    let program = program.to_string();
    with_window(cx, window, view, move |view, window, cx| {
        view.set_program(&program, window, cx)
    });
}

/// Sends `text` from the chat's field.
fn send(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AgentView>, text: &str) {
    let text = text.to_string();
    with_window(cx, window, view, move |view, window, cx| {
        view.insert_into_prompt(&text, window, cx);
        view.submit(window, cx);
    });
}

/// Find Issues in the chat.
fn find_issues(cx: &mut TestAppContext, view: &Entity<AgentView>) -> bool {
    cx.update(|cx| view.update(cx, |view, cx| view.find_issues(cx)))
}

/// What the person said in the chat, in order.
fn said(view: &AgentView) -> Vec<String> {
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

/// The ids of the chat's replies and of its turns' ends, in order.
fn replies(view: &AgentView) -> Vec<EntryId> {
    view.session()
        .thread()
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind, EntryKind::Text { .. }))
        .map(|entry| entry.id)
        .collect()
}

fn turn_ends(view: &AgentView) -> Vec<EntryId> {
    view.session()
        .thread()
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
        .map(|entry| entry.id)
        .collect()
}

/// The Issues cards of the reply `entry`.
fn cards(cx: &mut TestAppContext, view: &Entity<AgentView>, entry: EntryId) -> Vec<IssuesCard> {
    cx.update(|cx| view.update(cx, |view, cx| view.issues_cards(entry, cx)))
}

/// The request for `scope`, whose words `glint_git_ui::diff::findings` checks.
fn request(scope: &findings::Scope) -> String {
    findings::request(scope, glint_l10n::Locale::En)
}

/// A reply ending in a findings block of `lines`.
fn reply_with(words: &str, lines: &[&str]) -> String {
    format!("{words}\n\n```glint-findings\n{}\n```", lines.join("\n"))
}

/// A finding as a card lists it: its severity, title, line and state.
type Listed<'a> = (Severity, &'a str, u32, State);

/// The three findings most tests use: two on `src/lib.rs`'s changed lines, one on the
/// new file.
const THREE: [&str; 3] = [
    r#"{"file": "src/lib.rs", "line": 2, "severity": "bug", "title": "Off by one", "detail": "The loop ends one early."}"#,
    r#"{"file": "src/new.rs", "line": 1, "severity": "nit", "title": "Name it"}"#,
    r#"{"file": "src/lib.rs", "line": 3, "severity": "risk", "title": "Twenty is a guess"}"#,
];

/// Where the element drawn as `selector` is, if it is drawn.
fn bounds(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    selector: &str,
) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    // The selectors are made as the test goes; a test is short.
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    VisualTestContext::from_window(window, cx).debug_bounds(selector)
}

/// Clicks the element drawn as `selector`.
fn click(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &str) {
    let at = bounds(cx, window, selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    VisualTestContext::from_window(window, cx).simulate_click(at.center(), Modifiers::none());
}

/// Puts the mouse over the element drawn as `selector`.
fn hover(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &str) {
    let at = bounds(cx, window, selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    VisualTestContext::from_window(window, cx).simulate_mouse_move(
        at.center(),
        None,
        Modifiers::none(),
    );
    frame(cx, window);
}

fn drawn(cx: &mut TestAppContext, window: AnyWindowHandle, selector: &str) -> bool {
    bounds(cx, window, selector).is_some()
}

// ----- the request and the block -----

/// Find Issues in a worktree chat sends, as the person, the request naming its branch and
/// base; a chat outside a worktree names what is not committed. A chat whose folder is no
/// repository sends nothing, until the folder becomes one (the person ran `git init`).
#[cfg(unix)]
#[gpui_kit::test]
fn find_issues_asks_the_chat(cx: &mut TestAppContext) {
    // A worktree chat: its branch since it left main, with what is not committed.
    let project = repository("asks");
    let bin = Folder::new("asks-bin");
    let finding =
        r#"{"file": "src/lib.rs", "line": 1, "severity": "bug", "title": "b does nothing"}"#;
    let wrote = Step::Write {
        path: "src/lib.rs".into(),
        text: "pub fn b() {}".into(),
    };
    let turns = vec![
        vec![wrote, says("m1", "Done.")],
        vec![says("m2", &reply_with("One thing.", &[finding]))],
    ];
    let program = claude(&bin.0, "asks", turns);
    let (window, view) = open_chat(cx, &project.0, Place::Worktree);
    use_program(cx, window, &view, &program);
    send(cx, window, &view, "Fix the caret");
    until(cx, window, &view, "the first turn's end", |view, _| {
        turn_ends(view).len() == 1
    });
    let worktree = cx.update(|cx| view.read(cx).chat_worktree().cloned());
    let worktree = worktree.expect("a worktree");
    assert!(find_issues(cx, &view));
    let asked = cx.update(|cx| said(view.read(cx)));
    let branch = findings::Scope::Branch {
        branch: "glint/fix-the-caret".into(),
        base: "main".into(),
    };
    assert_eq!(asked, ["Fix the caret".to_string(), request(&branch)]);
    until(cx, window, &view, "the findings", |view, _| {
        !view.finding_issues()
    });
    // The agent read it as the person's message, and its findings are the worktree's.
    assert_eq!(messages_read(&bin.0), asked);
    let open = cx.update(|cx| {
        let store = findings::existing_findings(&worktree.path, cx).expect("the findings");
        let open = store.read(cx).open();
        let at = |finding: &&findings::Finding| (finding.path.clone(), finding.row);
        open.iter().map(at).collect::<Vec<_>>()
    });
    assert_eq!(open, [(PathBuf::from("src/lib.rs"), 0)]);

    // A blank chat that would start in a worktree starts in the project, where the changes are.
    let local = changed("asks-local");
    let bin = Folder::new("asks-local-bin");
    let program = claude(&bin.0, "asks-local", vec![vec![says("m1", "Nothing.")]]);
    let (window, view) = open_chat(cx, &local.0, Place::Worktree);
    use_program(cx, window, &view, &program);
    assert!(find_issues(cx, &view));
    let uncommitted = [request(&findings::Scope::Uncommitted)];
    assert_eq!(cx.update(|cx| said(view.read(cx))), uncommitted);
    until(cx, window, &view, "its turn's end", |view, _| {
        turn_ends(view).len() == 1 && !view.finding_issues()
    });
    cx.update(|cx| {
        let view = view.read(cx);
        assert!(view.chat_worktree().is_none(), "no worktree was made");
        assert_eq!(view.place(), Place::Local);
    });

    // No repository: nothing to review, nothing sent.
    let plain = Folder::new("asks-plain");
    let bin = Folder::new("asks-plain-bin");
    let program = claude(&bin.0, "asks-plain", vec![vec![says("m1", "Nothing.")]]);
    let (window, view) = open_chat(cx, &plain.0, Place::Local);
    use_program(cx, window, &view, &program);
    assert!(!find_issues(cx, &view));
    assert!(cx.update(|cx| said(view.read(cx))).is_empty());
    git(&plain.0, &["init", "-q", "-b", "main"]).expect("git init");
    assert!(find_issues(cx, &view), "a repository now");
    assert_eq!(cx.update(|cx| said(view.read(cx))), uncommitted);
}

/// The last findings block of the request's turn is read a line at a time: findings on the
/// changes' files, with the text of their lines. Lines that are not findings, and findings of
/// files outside the changes, are left out and counted under the card's rows, over its buttons.
/// A block none of whose lines could be read does not say that no issues were found.
#[cfg(unix)]
#[gpui_kit::test]
fn the_block_is_read_line_by_line(cx: &mut TestAppContext) {
    let project = changed("lines");
    let bin = Folder::new("lines-bin");
    let garbled = [
        // Not in the changes.
        r#"{"file": "src/main.rs", "line": 1, "severity": "risk", "title": "Not changed"}"#,
        "not a finding",
        r#"{"file": "src/lib.rs", "title": "No line"}"#,
    ];
    let first = reply_with("A first look.", &THREE[..1]);
    let last = reply_with("I found three.", &[&THREE[..], &garbled].concat());
    let turns = vec![
        vec![says("m1", &first), says("m2", &last)],
        vec![says("m3", &reply_with("Two.", &garbled[..2]))],
    ];
    let program = claude(&bin.0, "lines", turns);
    let (window, view) = open_chat(cx, &project.0, Place::Local);
    use_program(cx, window, &view, &program);
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the findings", |view, cx| {
        !view.finding_issues() && findings::existing_findings(&project.0, cx).is_some()
    });
    let open = cx.update(|cx| {
        let store = findings::existing_findings(&project.0, cx).expect("the findings");
        let store = store.read(cx);
        assert_eq!(store.reviews().len(), 1);
        let line = |finding: &findings::Finding| {
            let path = finding.path.display().to_string();
            (path, finding.row, finding.quoted.clone())
        };
        store.open().into_iter().map(line).collect::<Vec<_>>()
    });
    let line = |path: &str, row: u32, text: &str| (path.to_string(), row, Some(text.to_string()));
    assert_eq!(
        open,
        [
            line("src/lib.rs", 1, "    let n = 10;"),
            line("src/lib.rs", 2, "    let m = 20;"),
            line("src/new.rs", 0, "pub fn new_thing() {}"),
        ]
    );
    let last_card = |cx: &mut TestAppContext| {
        frame(cx, window);
        let reply = cx
            .update(|cx| replies(view.read(cx)).pop())
            .expect("a reply");
        cards(cx, &view, reply).pop().expect("the card")
    };
    let card = last_card(cx);
    let unreadable = card.unreadable.as_deref();
    assert_eq!(unreadable, Some("3 lines could not be read"));
    let id = card.rows().last().and_then(|row| row.id).expect("a row");
    let block = card.block;
    let [row, unreadable, fix_all] = [
        format!("agent-finding-{id}"),
        format!("agent-findings-unreadable-{block}"),
        format!("agent-findings-fix-all-{block}"),
    ]
    .map(|part| bounds(cx, window, &part).expect("drawn"));
    assert!(row.bottom() <= unreadable.top(), "under the rows");
    assert!(unreadable.bottom() <= fix_all.top(), "over the buttons");

    // None of the lines could be read: the agent named issues all the same.
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the second review", |view, _| {
        turn_ends(view).len() == 2 && !view.finding_issues()
    });
    let card = last_card(cx);
    assert_eq!(card.title, "No issues could be shown");
    let unreadable = card.unreadable.as_deref();
    assert_eq!(unreadable, Some("2 lines could not be read"));
}

/// A finding is kept on a file the changes show, by the text of its line there. Its path is
/// taken from the folder, also with git's "a/" or "b/" before it, or in full. One on a file that
/// did not change, on one Changes shows no lines of (a binary file, one git is told not to
/// diff), or outside the folder is left out and counted. With no repository the folder's own
/// files are kept.
#[test]
fn a_finding_is_kept_on_a_file_the_changes_show() {
    let project = changed("kept");
    project.write(".gitattributes", "src/data.txt -diff\n");
    project.write("src/data.txt", "one\ntwo\n");
    git(&project.0, &["add", ".gitattributes", "src/data.txt"]).expect("add");
    git(&project.0, &["commit", "-q", "-m", "data"]).expect("commit");
    project.write("src/data.txt", "one\nthree\n");
    project.write("src/logo.bin", "PNG\0\u{1}\u{2}\nmore\n");
    let plain = Folder::new("kept-plain");
    plain.write("src/lib.rs", LIB);
    let in_full = |folder: &Folder| (folder.0.join("src").join("lib.rs").display()).to_string();
    let (ours, theirs) = (in_full(&project), in_full(&plain));
    for (folder, file, kept) in [
        (&project, "src/lib.rs", Some("    let n = 10;")),
        (&project, "b/src/lib.rs", Some("    let n = 10;")),
        (&project, &ours, Some("    let n = 10;")),
        (&project, &theirs, None),
        (&project, "src/main.rs", None),
        (&project, "src/logo.bin", None),
        (&project, "src/data.txt", None),
        (&plain, "src/lib.rs", Some("    let n = 1;")),
        (&plain, &theirs, Some("    let n = 1;")),
        (&plain, &ours, None),
        (&plain, "src/none.rs", None),
    ] {
        let line = json!({"file": file, "line": 2, "title": "Why?"}).to_string();
        let block = findings::read_block(&line);
        let (placed, unreadable) = findings::place(&folder.0, None, &block, &git_options());
        let found: Vec<_> = placed
            .iter()
            .map(|placed| (placed.written.file.as_path(), placed.quoted.as_deref()))
            .collect();
        let wanted: Vec<_> = kept
            .map(|line| (Path::new("src/lib.rs"), Some(line)))
            .into_iter()
            .collect();
        assert_eq!(found, wanted, "{file}");
        assert_eq!(unreadable, usize::from(kept.is_none()), "{file}");
    }
}

/// The block is drawn as the Issues card: its title, its findings by file with their
/// lines, Fix All and Show in Changes; copying the reply copies the block as the agent
/// wrote it. A turn with no words and no block says "No issues found"; one with words
/// and no block says nothing more; a card whose review was replaced only lists.
#[cfg(unix)]
#[gpui_kit::test]
fn the_card_in_the_chat(cx: &mut TestAppContext) {
    let project = changed("card");
    let bin = Folder::new("card-bin");
    let mut lines = THREE.to_vec();
    lines.push("not a finding");
    let reply = reply_with("I found three.", &lines);
    let program = claude(
        &bin.0,
        "card",
        vec![
            vec![says("m1", &reply)],
            // No words, no block.
            vec![],
            // Words, no block.
            vec![says("m3", "The changes look right to me.")],
        ],
    );
    let (window, view) = open_chat(cx, &project.0, Place::Local);
    use_program(cx, window, &view, &program);
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the findings", |view, cx| {
        !view.finding_issues()
            && findings::existing_findings(&project.0, cx)
                .is_some_and(|store| store.read(cx).open_count() == 3)
    });
    let entry = cx.update(|cx| replies(view.read(cx)))[0];
    let card = cards(cx, &view, entry).pop().expect("the card");
    assert_eq!(card.title, "Issues · 3 in 2 files");
    assert_eq!(card.unreadable.as_deref(), Some("1 line could not be read"));
    assert!(card.live);
    let files: Vec<(PathBuf, Vec<Listed>)> = card
        .files
        .iter()
        .map(|file| {
            (
                file.path.clone(),
                file.rows
                    .iter()
                    .map(|row| (row.severity, row.title.as_str(), row.line, row.state))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        files,
        [
            (
                PathBuf::from("src/lib.rs"),
                vec![
                    (Severity::Bug, "Off by one", 2, State::Open),
                    (Severity::Risk, "Twenty is a guess", 3, State::Open),
                ]
            ),
            (
                PathBuf::from("src/new.rs"),
                vec![(Severity::Nit, "Name it", 1, State::Open)]
            ),
        ]
    );
    // Drawn in place of the block: the card, its rows, its two buttons.
    let block = card.block;
    for selector in [
        format!("agent-findings-{block}"),
        format!("agent-findings-unreadable-{block}"),
        format!("agent-findings-fix-all-{block}"),
        format!("agent-findings-show-{block}"),
    ] {
        assert!(drawn(cx, window, &selector), "{selector}");
    }
    for row in card.rows() {
        let id = row.id.expect("a live card's findings have ids");
        assert!(drawn(cx, window, &format!("agent-finding-{id}")));
        assert!(drawn(cx, window, &format!("agent-finding-{id}-line")));
    }
    // Copying the reply copies the block as the agent wrote it.
    let copied = cx
        .update(|cx| view.update(cx, |view, cx| view.copied_reply(window, entry, cx)))
        .expect("the reply is drawn");
    assert!(copied.contains("I found three."), "{copied}");
    assert!(
        copied.contains(&format!("```glint-findings\n{}\n```", lines.join("\n"))),
        "{copied}"
    );

    // No words and no block: "No issues found", drawn under the turn.
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the second answer", |view, _| {
        turn_ends(view).len() == 2 && !view.finding_issues()
    });
    let end = cx.update(|cx| turn_ends(view.read(cx)))[1];
    assert_eq!(
        cx.update(|cx| view.read(cx).no_issues_found(end, cx)),
        Some("No issues found".to_string())
    );
    assert!(drawn(cx, window, &format!("agent-no-issues-{}", end.0)));
    // Its review replaced the first: no findings open, and the first card only lists.
    assert_eq!(
        cx.update(|cx| {
            findings::existing_findings(&project.0, cx).map(|store| store.read(cx).open_count())
        }),
        Some(0)
    );
    let past = cards(cx, &view, entry).pop().expect("the first card");
    assert!(!past.live);
    assert!(past.rows().all(|row| row.id.is_none()));
    assert_eq!(past.title, "Issues · 3 in 2 files");
    assert!(!drawn(
        cx,
        window,
        &format!("agent-findings-fix-all-{block}")
    ));

    // Words and no block: nothing more.
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the third answer", |view, _| {
        turn_ends(view).len() == 3 && !view.finding_issues()
    });
    let end = cx.update(|cx| turn_ends(view.read(cx)))[2];
    assert_eq!(cx.update(|cx| view.read(cx).no_issues_found(end, cx)), None);
    assert!(!drawn(cx, window, &format!("agent-no-issues-{}", end.0)));
}

/// A chat read back (a restart, Past Chats) whose transcript has a request draws its card
/// from the folder's kept review: Fix All and the rest act, as before the restart.
#[gpui_kit::test]
fn a_chat_read_back_keeps_its_card(cx: &mut TestAppContext) {
    let project = changed("read-back");
    let transcripts = Folder::new("read-back-transcripts");
    let id = "s-read-back";
    let request = findings::request(&findings::Scope::Uncommitted, glint_l10n::Locale::En);
    let reply = reply_with("One.", &[THREE[0]]);
    let lines: String = [
        json!({"type": "user", "sessionId": id, "uuid": "u0",
            "message": {"role": "user", "content": request}}),
        json!({"type": "assistant", "sessionId": id, "uuid": "u1",
            "message": {"id": "m1", "role": "assistant",
                "content": [{"type": "text", "text": reply}]}}),
    ]
    .iter()
    .map(|line| format!("{line}\n"))
    .collect();
    let path = transcripts.0.join(format!("{id}.jsonl"));
    std::fs::write(&path, lines).expect("the transcript");
    let summary = glint_agent::history::SessionSummary {
        id: id.into(),
        title: "Find issues".into(),
        modified: std::time::SystemTime::now(),
        path,
        agent: Agent::Claude,
        folder: project.0.clone(),
        branch: None,
        profile: None,
        machine: None,
    };
    // The folder's review of that block, kept under the chat's session as the app keeps it.
    let block = findings::read_block(&findings::last_block(&reply).expect("a block"));
    let (placed, unreadable) = findings::place(&project.0, None, &block, &git_options());
    let folder = project.0.clone();
    cx.update(|cx| {
        findings::findings_of(&folder, cx).update(cx, |store, cx| {
            store.replace(id, "claude", Some(block.id), placed, unreadable, cx);
        })
    });
    let (window, view) = open_chat(cx, &project.0, Place::Local);
    cx.update(|cx| view.update(cx, |view, cx| view.open_session(&summary, cx)));
    until(cx, window, &view, "the chat read back", |view, _| {
        !replies(view).is_empty()
    });
    frame(cx, window);
    let reply = cx.update(|cx| replies(view.read(cx)))[0];
    let card = cards(cx, &view, reply).pop().expect("the card");
    assert!(card.live, "the card acts: {card:?}");
    assert_eq!(card.open().len(), 1);
    assert!(drawn(
        cx,
        window,
        &format!("agent-findings-fix-all-{}", card.block)
    ));
}

/// In Russian the card keeps one line to a finding: the severity words fit their column, the
/// titles start in line after it, and Fix and Dismiss, hidden until the pointer is over a
/// row, take no room from the titles (the line link ends the row).
#[cfg(unix)]
#[gpui_kit::test]
fn the_card_in_russian(cx: &mut TestAppContext) {
    let project = changed("card-ru");
    let bin = Folder::new("card-ru-bin");
    let program = claude(
        &bin.0,
        "card-ru",
        vec![vec![says("m1", &reply_with("Три.", &THREE))]],
    );
    let (window, view) = open_chat(cx, &project.0, Place::Local);
    cx.update(|cx| glint_ui::set_locale(glint_l10n::Locale::Ru, cx));
    use_program(cx, window, &view, &program);
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the findings", |view, cx| {
        !view.finding_issues()
            && findings::existing_findings(&project.0, cx)
                .is_some_and(|store| store.read(cx).open_count() == 3)
    });
    frame(cx, window);
    let entry = cx.update(|cx| replies(view.read(cx)))[0];
    let card = cards(cx, &view, entry).pop().expect("the card");
    assert!(card.title.starts_with("Проблемы"), "{}", card.title);
    let ids: Vec<u64> = card.rows().map(|row| row.id.expect("an id")).collect();
    let drawn_as = |cx: &mut TestAppContext, selector: String| {
        bounds(cx, window, &selector).unwrap_or_else(|| panic!("{selector} is drawn"))
    };
    let mut rows = Vec::new();
    for id in &ids {
        let row = drawn_as(cx, format!("agent-finding-{id}"));
        let severity = drawn_as(cx, format!("agent-finding-{id}-severity"));
        let title = drawn_as(cx, format!("agent-finding-{id}-title"));
        let line = drawn_as(cx, format!("agent-finding-{id}-line"));
        assert!(
            severity.size.height <= title.size.height,
            "the severity word of {id} is on one line: {severity:?}, {title:?}"
        );
        assert!(
            row.right() - line.right() <= gpui_kit::px(4.5),
            "nothing takes room after the line link of {id}: {row:?}, {line:?}"
        );
        rows.push((row, title));
    }
    let (first, first_title) = rows[0];
    for (row, title) in &rows {
        assert_eq!(row.size.height, first.size.height, "one line each");
        assert_eq!(
            title.origin.x, first_title.origin.x,
            "the titles start in line"
        );
    }
}

// ----- Fix, Fix All and Dismiss -----

/// What a finding's row and the card do. The line is a link that opens the file there. Dismiss
/// puts a finding away and sends nothing. Fix sends one finding as the person, Fix All every
/// open one in one message, in Changes' order; the card says which were sent, and with nothing
/// left Fix All sends nothing more.
#[cfg(unix)]
#[gpui_kit::test]
fn fix_dismiss_and_the_line_act_from_the_card(cx: &mut TestAppContext) {
    let project = changed("acts");
    let bin = Folder::new("acts-bin");
    let undocumented =
        r#"{"file": "src/new.rs", "line": 1, "severity": "risk", "title": "Undocumented"}"#;
    let four = [&THREE[..], &[undocumented]].concat();
    let turns = vec![
        vec![says("m1", &reply_with("I found four.", &four))],
        vec![says("m2", "On it.")],
        vec![says("m3", "On it.")],
    ];
    let program = claude(&bin.0, "acts", turns);
    let (window, view) = open_chat(cx, &project.0, Place::Local);
    use_program(cx, window, &view, &program);
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the findings", |view, _| {
        turn_ends(view).len() == 1 && !view.finding_issues()
    });
    let entry = cx.update(|cx| replies(view.read(cx)))[0];
    let states = |cx: &mut TestAppContext| -> Vec<(String, State)> {
        let card = cards(cx, &view, entry).pop().expect("the card");
        let rows = card.rows();
        rows.map(|row| (row.title.clone(), row.state)).collect()
    };
    let became = |titles: [(&str, State); 4]| titles.map(|(title, state)| (title.into(), state));
    let card = cards(cx, &view, entry).pop().expect("the card");
    let row = |title: &str| {
        let row = card.rows().find(|row| row.title == title);
        let id = row.and_then(|row| row.id).expect("a live card's row");
        format!("agent-finding-{id}")
    };
    let last_said = |cx: &mut TestAppContext| {
        let said = cx.update(|cx| said(view.read(cx)));
        (said.len(), said.last().cloned().unwrap_or_default())
    };

    let events = common::record::<AgentView, AgentEvent>(cx, &view);
    click(cx, window, &format!("{}-line", row("Off by one")));
    let opened: Vec<(PathBuf, Option<u32>)> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            AgentEvent::OpenFile { path, line } => Some((path.clone(), *line)),
            _ => None,
        })
        .collect();
    assert_eq!(opened, [(project.0.join("src").join("lib.rs"), Some(2))]);

    // The buttons of a row show under the pointer.
    let undocumented = row("Undocumented");
    hover(cx, window, &undocumented);
    click(cx, window, &format!("{undocumented}-dismiss"));
    frame(cx, window);
    assert!(drawn(cx, window, &format!("{undocumented}-state")));
    assert_eq!(last_said(cx).0, 1, "nothing was sent");

    let off_by_one = row("Off by one");
    hover(cx, window, &off_by_one);
    click(cx, window, &format!("{off_by_one}-fix"));
    let fix = "Fix this issue: Off by one (src/lib.rs:2). The loop ends one early.";
    assert_eq!(last_said(cx), (2, fix.to_string()));
    until(cx, window, &view, "the fix's turn", |view, _| {
        turn_ends(view).len() == 2
    });
    assert_eq!(messages_read(&bin.0).last().map(String::as_str), Some(fix));
    assert!(drawn(cx, window, &format!("{off_by_one}-state")));
    assert_eq!(
        states(cx),
        became([
            ("Off by one", State::Sent),
            ("Twenty is a guess", State::Open),
            ("Name it", State::Open),
            ("Undocumented", State::Dismissed),
        ])
    );

    let fix_all = format!("agent-findings-fix-all-{}", card.block);
    click(cx, window, &fix_all);
    let all =
        "Fix these issues:\n\n1. Twenty is a guess (src/lib.rs:3).\n2. Name it (src/new.rs:1).";
    assert_eq!(last_said(cx), (3, all.to_string()));
    until(cx, window, &view, "the fixes' turn", |view, _| {
        turn_ends(view).len() == 3
    });
    assert_eq!(
        states(cx),
        became([
            ("Off by one", State::Sent),
            ("Twenty is a guess", State::Sent),
            ("Name it", State::Sent),
            ("Undocumented", State::Dismissed),
        ])
    );
    click(cx, window, &fix_all);
    assert_eq!(last_said(cx).0, 3, "nothing is left to send");
}

/// While a request's turn runs, the chat is finding issues and a second request waits for
/// its findings; a request made while another turn runs waits for that turn's end.
#[cfg(unix)]
#[gpui_kit::test]
fn one_request_at_a_time(cx: &mut TestAppContext) {
    let project = changed("one");
    let bin = Folder::new("one-bin");
    let program = claude(
        &bin.0,
        "one",
        vec![
            // An ordinary turn, held until the test lets it end.
            vec![Step::Wait("start".into()), says("m1", "Started.")],
            // The first request, held.
            vec![
                Step::Wait("review".into()),
                says("m2", &reply_with("One.", &[THREE[0]])),
            ],
            // The second.
            vec![says("m3", &reply_with("Two.", &[THREE[0], THREE[1]]))],
        ],
    );
    let (window, view) = open_chat(cx, &project.0, Place::Local);
    use_program(cx, window, &view, &program);
    send(cx, window, &view, "Start");
    until(cx, window, &view, "the turn runs", |view, _| {
        view.session().thread().is_running()
    });
    // Asked while the turn runs: it waits for the turn's end.
    assert!(find_issues(cx, &view));
    assert!(cx.update(|cx| view.read(cx).finding_issues()));
    assert!(cx.update(|cx| {
        findings::existing_findings(&project.0, cx).is_some_and(|store| store.read(cx).is_asking())
    }));
    assert_eq!(cx.update(|cx| said(view.read(cx))), ["Start"]);
    fake::open_gate(&bin.0, "start").expect("the gate");
    until(cx, window, &view, "the request sent", |view, _| {
        said(view).len() == 2
    });
    assert!(cx.update(|cx| findings::is_request(&said(view.read(cx))[1])));
    // A second request while the first one's turn runs: it waits for its findings.
    until(cx, window, &view, "the request's turn runs", |view, _| {
        view.session().thread().is_running()
    });
    assert!(find_issues(cx, &view));
    frame(cx, window);
    assert_eq!(cx.update(|cx| said(view.read(cx))).len(), 2);
    fake::open_gate(&bin.0, "review").expect("the gate");
    until(
        cx,
        window,
        &view,
        "the second request's findings",
        |view, cx| {
            said(view).len() == 3
                && !view.finding_issues()
                && findings::existing_findings(&project.0, cx)
                    .is_some_and(|store| store.read(cx).open_count() == 2)
        },
    );
    cx.update(|cx| {
        let view = view.read(cx);
        assert!(findings::is_request(&said(view)[2]));
        assert!(
            !findings::existing_findings(&project.0, cx)
                .expect("the findings")
                .read(cx)
                .is_asking()
        );
    });
    // The first request's answer was read from its own turn: one finding, replaced by the
    // second's two.
    let replies = cx.update(|cx| replies(view.read(cx)));
    assert_eq!(cards(cx, &view, replies[1])[0].rows().count(), 1);
    assert!(!cards(cx, &view, replies[1])[0].live);
    assert!(cards(cx, &view, replies[2])[0].live);
}

/// A message sent while a turn runs waits for that turn's end, and a request made meanwhile waits
/// for both: Claude Code answers the message in a turn of its own first, and the request comes
/// after it. The request's findings are read from the turn whose result names its message, not from
/// the one before it: that one's silence is not "No issues found".
#[cfg(unix)]
#[gpui_kit::test]
fn a_message_read_after_its_turn_ended(cx: &mut TestAppContext) {
    let project = changed("late");
    let bin = Folder::new("late-bin");
    // The turn in which Claude Code answers the K-th message it read, held at `gate`.
    let turn = |k: u32, gate: &str, reply: Option<Step>| {
        let lifecycle = |state: &str| {
            Step::Say(format!(
                r#"{{"type":"command_lifecycle","command_uuid":"{{uuid:{k}}}","state":"{state}"}}"#
            ))
        };
        let result = json!({"type": "result", "subtype": "success", "is_error": false,
            "duration_ms": 5, "user_message_uuids": [format!("{{uuid:{k}}}")]});
        let mut steps = vec![Step::Read, lifecycle("queued"), lifecycle("started")];
        steps.push(Step::Wait(gate.into()));
        steps.extend(reply);
        steps.extend([Step::Say(result.to_string()), lifecycle("completed")]);
        steps
    };
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started("late"),
    ];
    steps.extend(turn(1, "start", Some(says("m1", "Started."))));
    steps.extend(turn(2, "second", None));
    let review = says("m3", &reply_with("One.", &THREE[..1]));
    steps.extend(turn(3, "review", Some(review)));
    let program = fake::write(&bin.0, &steps).expect("the stand-in");
    let (window, view) = open_chat(cx, &project.0, Place::Local);
    use_program(cx, window, &view, &program.display().to_string());
    send(cx, window, &view, "Start");
    until(cx, window, &view, "the turn runs", |view, _| {
        view.session().thread().is_running()
    });
    assert!(find_issues(cx, &view));
    send(cx, window, &view, "Also add tests");
    fake::open_gate(&bin.0, "start").expect("the gate");
    until(cx, window, &view, "the message's turn", |view, _| {
        turn_ends(view).len() == 1 && view.session().thread().is_running()
    });
    cx.update(|cx| {
        let view = view.read(cx);
        assert!(view.finding_issues());
        assert_eq!(
            said(view),
            ["Start", "Also add tests"],
            "it waits for that turn"
        );
    });
    fake::open_gate(&bin.0, "second").expect("the gate");
    until(cx, window, &view, "the request sent", |view, _| {
        said(view).len() == 3
    });
    assert!(cx.update(|cx| findings::is_request(&said(view.read(cx))[2])));
    assert!(cx.update(|cx| view.read(cx).finding_issues()));
    fake::open_gate(&bin.0, "review").expect("the gate");
    until(cx, window, &view, "the request's findings", |view, _| {
        turn_ends(view).len() == 3
            && !view.finding_issues()
            && !view.session().thread().is_running()
    });
    let (replies, ends) = cx.update(|cx| (replies(view.read(cx)), turn_ends(view.read(cx))));
    assert_eq!(replies.len(), 2);
    let card = cards(cx, &view, replies[1]).remove(0);
    assert!(card.live);
    assert_eq!(card.rows().count(), 1);
    for end in ends {
        assert_eq!(cx.update(|cx| view.read(cx).no_issues_found(end, cx)), None);
    }
}

/// A request whose turn ends without the agent ending it lets go: its CLI exits in the
/// middle of the turn, or cannot start. The button comes back, the chat's last findings
/// stay, and the next ordinary turn is not read as the request's answer.
#[cfg(unix)]
#[gpui_kit::test]
fn a_request_whose_turn_fails_lets_go(cx: &mut TestAppContext) {
    let project = changed("fails");
    let bin = Folder::new("fails-bin");
    // The agent answers the first request; in the second one's turn it exits, with no
    // result.
    let program = fake::write(
        &bin.0,
        &[
            Step::Read,
            fake::initialized(),
            fake::session_started("fails"),
            Step::Read,
            says("m1", &reply_with("I found three.", &THREE)),
            Step::Say(
                r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into(),
            ),
            Step::Read,
            says("m2", "Looking…"),
            Step::Shell("kill $$".into()),
        ],
    )
    .expect("the stand-in");
    let (window, view) = open_chat(cx, &project.0, Place::Local);
    use_program(cx, window, &view, &program.display().to_string());
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the findings", |view, cx| {
        !view.finding_issues()
            && findings::existing_findings(&project.0, cx)
                .is_some_and(|store| store.read(cx).open_count() == 3)
    });
    let store = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let store = findings::existing_findings(&project.0, cx).expect("the findings");
            let store = store.read(cx);
            (store.open_count(), store.is_asking())
        })
    };
    assert_eq!(store(cx), (3, false));

    assert!(find_issues(cx, &view));
    assert!(cx.update(|cx| view.read(cx).finding_issues()));
    until(cx, window, &view, "the agent's exit", |view, _| {
        said(view).len() == 2 && !view.session().thread().is_running()
    });
    until(cx, window, &view, "the request let go", |view, _| {
        !view.finding_issues()
    });
    assert_eq!(store(cx), (3, false), "a turn cut off replaced nothing");

    // The agent cannot start.
    std::fs::remove_file(&program).expect("the stand-in removed");
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the request let go", |view, _| {
        said(view).len() == 3 && !view.session().thread().is_running() && !view.finding_issues()
    });
    assert_eq!(
        store(cx),
        (3, false),
        "a turn that never started replaced nothing"
    );

    // An ordinary turn after them is not read as their answer.
    claude(&bin.0, "fails", vec![vec![says("m3", "Hello.")]]);
    send(cx, window, &view, "Hello");
    until(cx, window, &view, "the ordinary turn's end", |view, _| {
        turn_ends(view).len() == 2
    });
    frame(cx, window);
    assert_eq!(store(cx), (3, false), "an ordinary turn replaced nothing");
}

/// Codex and an ACP agent are asked in the same words as Claude Code, and answer the same way.
#[cfg(unix)]
#[gpui_kit::test]
fn every_agent(cx: &mut TestAppContext) {
    use glint_agent::fake::{acp, codex as server};

    let reply = reply_with("I found one.", &THREE[..1]);
    let bin = Folder::new("every-bin");
    let mut steps = server::handshake(true);
    steps.extend(server::thread("th-1"));
    steps.extend(server::turn(5, "turn-1"));
    steps.extend(server::says("msg-1", &reply));
    steps.extend(server::turn_ended("turn-1"));
    let codex = fake::write(&bin.0.join("codex"), &steps).expect("the stand-in server");
    let words = json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": reply}})
    .to_string();
    let stand_in = acp::responder(
        &bin.0.join("stand-in"),
        r#"{"protocolVersion":1,"agentCapabilities":{},"authMethods":[]}"#,
        &[
            ("session/new", &[], r#"{"sessionId":"s-1"}"#),
            ("session/prompt", &[&words], r#"{"stopReason":"end_turn"}"#),
        ],
    )
    .expect("the stand-in agent");
    let added = Agent::added("stand-in", "Stand-in");
    let entry = glint_agent::acp::launch::ServerEntry {
        name: Some("Stand-in".into()),
        command: Some(stand_in.display().to_string()),
        ..Default::default()
    };
    let letters = glint_tools::agents::monogram("Stand-in");
    let agents = glint_tools::agents::Agents {
        added: vec![glint_tools::agents::AgentInfo::added(
            added, None, letters, entry,
        )],
        folders: Some(glint_agent::acp::prepare::Folders {
            cache: bin.0.join("cache"),
            state: bin.0.join("state"),
        }),
        registry: "http://127.0.0.1:9/registry.json".into(),
        profiles: Vec::new(),
    };

    for (agent, name, method, field) in [
        (Agent::Codex, "codex", "turn/start", "input"),
        (added, "stand-in", "session/prompt", "prompt"),
    ] {
        let _row = at_row(name);
        let project = changed(&format!("every-{name}"));
        let (window, view) = open_chat(cx, &project.0, Place::Local);
        let (codex, agents) = (codex.display().to_string(), agents.clone());
        with_window(cx, window, &view, move |view, window, cx| {
            glint_tools::agents::set_agents(agents, cx);
            view.set_codex_program(&codex, window, cx);
            view.set_agent(agent, window, cx);
        });
        assert!(find_issues(cx, &view));
        until(cx, window, &view, "the findings", |view, cx| {
            !view.finding_issues() && findings::existing_findings(&project.0, cx).is_some()
        });
        let asked = request(&findings::Scope::Uncommitted);
        let said = cx.update(|cx| said(view.read(cx)));
        assert_eq!(said, std::slice::from_ref(&asked));
        let received = fake::received(&bin.0.join(name));
        let sent = received
            .iter()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|line| line["method"] == method)
            .expect("the turn");
        assert_eq!(sent["params"][field][0]["text"], asked);
        let card = cx
            .update(|cx| replies(view.read(cx)).pop())
            .expect("a reply");
        let card = cards(cx, &view, card).pop().expect("the card");
        assert_eq!(
            (card.title.as_str(), card.live),
            ("Issues · 1 in 1 file", true)
        );
        cx.update(|cx| {
            let store = findings::existing_findings(&project.0, cx).expect("the findings");
            assert_eq!(store.read(cx).reviews()[0].agent, name);
        });
    }
}

// ----- the diffs -----

/// Thirty lines, `let vN = N;`.
fn old_lines() -> String {
    (1..=30).map(|n| format!("let v{n} = {n};\n")).collect()
}

/// Line 3 changed and lines 12–14 changed.
fn new_lines() -> String {
    (1..=30)
        .map(|n| match n {
            3 => "let v3 = 33;\n".to_string(),
            12..=14 => format!("let v{n} = {};\n", n * 10),
            n => format!("let v{n} = {n};\n"),
        })
        .collect()
}

/// A finding written on `line` (from 1) of `file`, with that line's text.
fn placed(index: usize, file: &str, line: u32, title: &str, quoted: &str) -> findings::Placed {
    findings::Placed {
        written: findings::Written {
            index,
            file: PathBuf::from(file),
            line,
            severity: Severity::Bug,
            title: title.into(),
            detail: format!("About {title}."),
        },
        quoted: Some(quoted.into()),
    }
}

/// Gives `folder` the findings of a chat, as its turn would: their ids.
fn give_findings(
    cx: &mut TestAppContext,
    folder: &Path,
    placed: Vec<findings::Placed>,
) -> Vec<u64> {
    let folder = folder.to_path_buf();
    cx.update(|cx| {
        findings::findings_of(&folder, cx).update(cx, |store, cx| {
            store.replace("chat-1", "claude", Some(1), placed, 0, cx)
        })
    })
}

/// A diff of `src/lib.rs` whose new side is the working tree of `folder`, as the Git tool
/// shows it.
fn open_diff(
    cx: &mut TestAppContext,
    folder: &Path,
    new: String,
) -> (AnyWindowHandle, Entity<DiffView>) {
    let folder = folder.to_path_buf();
    let (window, diff) = open(cx, move |window, cx| {
        let mut diff = DiffView::new(window, cx);
        let store = comments_of(&folder, cx);
        diff.set_review(Some((store, PathBuf::from("src/lib.rs"))), cx);
        diff.set_texts(&old_lines(), &new, Some(Path::new("src/lib.rs")), cx);
        diff
    });
    common::settle(cx, window);
    (window, diff)
}

/// The inline row of `line` (from 1) of the working tree.
fn row_of(cx: &mut TestAppContext, diff: &Entity<DiffView>, line: u32) -> usize {
    cx.update(|cx| diff.read(cx).row_index(Side::New, line - 1))
        .unwrap_or_else(|| panic!("line {line} is shown"))
}

/// A repository on main whose work tree changes `src/lib.rs` (lines 3 and 12–14) and adds
/// `src/new.rs`.
fn repo_with_changes(dir: &Path) -> Arc<Repository> {
    init_repo(dir).expect("init");
    write(dir, "src/lib.rs", &old_lines()).expect("write");
    git(dir, &["add", "-A"]).expect("add");
    git(dir, &["commit", "-q", "-m", "base"]).expect("commit");
    write(dir, "src/lib.rs", &new_lines()).expect("write");
    write(dir, "src/new.rs", "pub fn one() {}\npub fn two() {}\n").expect("write");
    Arc::new(
        Repository::discover_with(dir, git_options())
            .expect("discover")
            .expect("a repository"),
    )
}

/// A Changes tab on `repo`, compared once.
fn open_changes(
    cx: &mut TestAppContext,
    repo: Arc<Repository>,
) -> (AnyWindowHandle, Entity<ChangesTool>) {
    let (window, tool) = open(cx, move |window, cx| {
        let mut tool = ChangesTool::new(window, cx);
        tool.set_repository(Some(repo), cx);
        tool
    });
    common::settle(cx, window);
    (window, tool)
}

// ----- under their lines -----

/// Each open finding is a card under its line, after the person's comments on that line; a
/// finding of another file, and one sent or dismissed, is not drawn. When the diff is made again
/// a finding goes with its line, and says "This line changed" when its text is gone, staying
/// where it was; one that came without its line's text stays where the block put it.
#[gpui_kit::test]
fn findings_at_their_lines(cx: &mut TestAppContext) {
    let folder = PathBuf::from("/work/findings-at-lines");
    let mut unquoted = placed(4, "src/lib.rs", 12, "No text", "");
    unquoted.quoted = None;
    let given = vec![
        placed(0, "src/lib.rs", 3, "Thirty-three", "let v3 = 33;"),
        placed(1, "src/lib.rs", 13, "One thirty", "let v13 = 130;"),
        placed(2, "src/other.rs", 1, "Elsewhere", "fn other() {}"),
        placed(3, "src/lib.rs", 14, "Sent already", "let v14 = 140;"),
        unquoted,
    ];
    let ids = give_findings(cx, &folder, given);
    let comment = cx.update(|cx| {
        findings::findings_of(&folder, cx)
            .update(cx, |store, cx| store.mark(&[ids[3]], State::Sent, cx));
        comments_of(&folder, cx).update(cx, |store, cx| {
            store.add(
                Path::new("src/lib.rs"),
                Side::New,
                2,
                2,
                vec![],
                "Why 33?",
                cx,
            )
        })
    });
    let comment = comment.expect("the comment");
    let (window, diff) = open_diff(cx, &folder, new_lines());
    let row = |cx: &mut TestAppContext, id: u64| cx.update(|cx| diff.read(cx).finding_row(id, cx));
    for (id, line) in [(ids[0], 3), (ids[1], 13), (ids[4], 12)] {
        assert_eq!(row(cx, id), Some(row_of(cx, &diff, line)));
    }
    for id in [ids[2], ids[3]] {
        assert_eq!(row(cx, id), None);
        assert!(!drawn(cx, window, &format!("diff-finding-{id}")));
    }
    let first = ids[0];
    let line_3 = row_of(cx, &diff, 3);
    let [line, comment, card] = [
        format!("diff-line-{line_3}"),
        format!("diff-comment-card-{comment}"),
        format!("diff-finding-{first}"),
    ]
    .map(|part| bounds(cx, window, &part).expect("drawn").origin.y);
    assert!(
        line < comment && comment < card,
        "the line, then the person's comment, then the finding"
    );

    // Two lines come in above them, and the first one's line is another.
    let moved = new_lines().replacen("let v1 = 1;\n", "let v1 = 1;\n// a\n// b\n", 1);
    let moved = moved.replace("let v3 = 33;\n", "let v3 = 34;\n");
    diff.update(cx, |diff, cx| {
        diff.set_texts(&old_lines(), &moved, Some(Path::new("src/lib.rs")), cx)
    });
    common::settle(cx, window);
    for (id, line, changed) in [(first, 3, true), (ids[1], 15, false), (ids[4], 12, false)] {
        let at = row_of(cx, &diff, line);
        assert_eq!(row(cx, id), Some(at));
        diff.update(cx, |diff, cx| diff.reveal_row(at, cx));
        common::settle(cx, window);
        assert!(drawn(cx, window, &format!("diff-finding-{id}")));
        let says_changed = drawn(cx, window, &format!("diff-finding-changed-{id}"));
        assert_eq!(says_changed, changed, "the finding now on line {line}");
    }
}

// ----- what the diffs ask -----

/// What the diffs ask of the host. A finding card's Fix asks to give that finding to its chat,
/// and Dismiss takes it out of the diff; Find Issues asks for the folder. A diff of its own says
/// so itself; a Changes tab says it for its folder, counts the open findings of its files, and
/// while a chat is finding issues there its button says "Finding issues…" and is dimmed.
#[gpui_kit::test]
fn the_findings_buttons_ask_the_host(cx: &mut TestAppContext) {
    let two = || {
        vec![
            placed(0, "src/lib.rs", 3, "Thirty-three", "let v3 = 33;"),
            placed(1, "src/lib.rs", 12, "One twenty", "let v12 = 120;"),
        ]
    };
    let folder = PathBuf::from("/work/findings-fix");
    let ids = give_findings(cx, &folder, two());
    let (window, diff) = open_diff(cx, &folder, new_lines());
    let events = common::record::<_, DiffEvent>(cx, &diff);
    click(cx, window, &format!("diff-finding-fix-{}", ids[0]));
    click(cx, window, "diff-find-issues");
    assert_eq!(
        events.take(),
        [
            DiffEvent::FixFindings {
                folder: folder.clone(),
                ids: vec![ids[0]],
            },
            DiffEvent::FindIssues {
                folder: folder.clone()
            },
        ]
    );
    click(cx, window, &format!("diff-finding-dismiss-{}", ids[1]));
    common::settle(cx, window);
    assert!(!drawn(cx, window, &format!("diff-finding-{}", ids[1])));
    let state = cx.update(|cx| {
        findings::existing_findings(&folder, cx)
            .and_then(|store| store.read(cx).get(ids[1]).map(|(_, f)| f.state))
    });
    assert_eq!(state, Some(State::Dismissed));

    let dir = TempDir::new("findings-changes").expect("temp dir");
    let repo = repo_with_changes(dir.path());
    let folder = repo.work_dir().to_path_buf();
    let ids = give_findings(cx, &folder, two());
    let (window, tool) = open_changes(cx, repo);
    let count = cx.update(|cx| tool.read(cx).findings_count(cx));
    assert_eq!(count.as_deref(), Some("2 issues"));
    assert!(drawn(cx, window, "changes-findings-count"));
    let events = common::record::<_, ChangesEvent>(cx, &tool);
    click(cx, window, &format!("diff-finding-fix-{}", ids[0]));
    click(cx, window, "changes-find-issues");
    let asked = events.take();
    let [
        ChangesEvent::FixFindings {
            folder: a,
            ids: fix,
        },
        ChangesEvent::FindIssues { folder: b },
    ] = asked.as_slice()
    else {
        panic!("{asked:?}");
    };
    assert_eq!((a, b, fix.as_slice()), (&folder, &folder, &ids[..1]));

    // A chat is finding issues in the folder, then no longer.
    let chat_dir = Folder::new("button-chat");
    let (_, chat) = open_chat(cx, &chat_dir.0, Place::Local);
    let store = cx.update(|cx| findings::findings_of(&folder, cx));
    for (asking, label) in [(true, "Finding issues…"), (false, "Find Issues")] {
        store.update(cx, |store, cx| store.set_asking(&chat, asking, cx));
        frame(cx, window);
        let button = cx.update(|cx| tool.read(cx).find_issues_button(cx));
        assert_eq!(button, Some((label.to_string(), asking)));
        click(cx, window, "changes-find-issues");
        assert_eq!(
            events.take().is_empty(),
            asking,
            "a dimmed button asks nothing"
        );
    }
}

/// ⌥F8 and ⇧⌥F8 go round the open findings: across the files of a Changes tab, by file and then
/// by line, and round the file in a diff of its own. Side by side draws no cards: going to a
/// finding (⌥F8, Show in Changes) turns the diff inline first, as Comment on Line does.
#[gpui_kit::test]
fn going_round_the_findings(cx: &mut TestAppContext) {
    let dir = TempDir::new("findings-round").expect("temp dir");
    let repo = repo_with_changes(dir.path());
    let work = repo.work_dir().to_path_buf();
    let given = vec![
        placed(0, "src/new.rs", 2, "Two", "pub fn two() {}"),
        placed(1, "src/lib.rs", 13, "One thirty", "let v13 = 130;"),
        placed(2, "src/lib.rs", 3, "Thirty-three", "let v3 = 33;"),
    ];
    let ids = give_findings(cx, &work, given);
    let (window, tool) = open_changes(cx, repo);
    let diff = cx.update(|cx| tool.read(cx).diff().clone());
    common::focus(cx, window, &diff);
    let at = |cx: &mut TestAppContext, file: &str, id: u64| {
        common::settle(cx, window);
        let shown = cx.update(|cx| tool.read(cx).selected_file().map(|file| file.path.clone()));
        assert_eq!(shown, Some(PathBuf::from(file)));
        let current = cx.update(|cx| diff.read(cx).current_finding());
        assert_eq!(current, Some(id));
        assert!(drawn(cx, window, &format!("diff-finding-{id}")));
    };
    let round = [
        ("src/lib.rs", ids[2]),
        ("src/lib.rs", ids[1]),
        ("src/new.rs", ids[0]),
        ("src/lib.rs", ids[2]),
    ];
    for (file, id) in round {
        common::press(cx, window, "alt-f8");
        at(cx, file, id);
    }
    common::press(cx, window, "shift-alt-f8");
    at(cx, "src/new.rs", ids[0]);

    // Side by side.
    for (way, by_key) in [("⌥F8", true), ("Show in Changes", false)] {
        let _row = at_row(format!("side by side, {way}"));
        diff.update(cx, |diff, cx| diff.set_side_by_side(true, cx));
        common::settle(cx, window);
        assert!(cx.update(|cx| diff.read(cx).is_side_by_side()));
        if by_key {
            common::press(cx, window, "alt-f8");
        } else {
            assert!(tool.update(cx, |tool, cx| tool.show_first_finding(cx)));
        }
        at(cx, "src/lib.rs", ids[2]);
        assert!(!cx.update(|cx| diff.read(cx).is_side_by_side()));
    }

    // A diff of its own goes round its file.
    let folder = PathBuf::from("/work/findings-round-diff");
    let given = vec![
        placed(0, "src/lib.rs", 13, "One thirty", "let v13 = 130;"),
        placed(1, "src/lib.rs", 3, "Thirty-three", "let v3 = 33;"),
    ];
    let ids = give_findings(cx, &folder, given);
    let (window, diff) = open_diff(cx, &folder, new_lines());
    for (key, id) in [
        ("alt-f8", ids[1]),
        ("alt-f8", ids[0]),
        ("alt-f8", ids[1]),
        ("shift-alt-f8", ids[0]),
    ] {
        common::press(cx, window, key);
        common::settle(cx, window);
        assert_eq!(cx.update(|cx| diff.read(cx).current_finding()), Some(id));
    }
}

/// Find Issues answered with a workflow. Its issues are those of the turn Claude Code takes when
/// the workflow ends, whatever was said meanwhile; a workflow that was stopped is no review, and
/// the last one stays.
#[cfg(unix)]
#[gpui_kit::test]
fn a_request_answered_by_a_workflow(cx: &mut TestAppContext) {
    use glint_agent::fake::workflow;
    let project = changed("workflow");
    let bin = Folder::new("workflow-bin");
    let result = || {
        Step::Say(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":5}"#.into(),
        )
    };
    let mut steps = vec![
        Step::Read,
        fake::initialized(),
        fake::session_started("workflow"),
        Step::Read,
    ];
    steps.extend(workflow::launched("w1", "review"));
    steps.extend([says("m1", "Launched."), result(), Step::Read]);
    steps.extend([says("m2", "Soon."), result(), Step::Wait("end".into())]);
    steps.push(workflow::ended("w1", "completed"));
    steps.extend(workflow::own_turn(
        "workflow",
        &reply_with("I found three.", &THREE),
    ));
    steps.extend([workflow::own_turn_result(), Step::Read]);
    steps.extend(workflow::launched("w2", "review"));
    steps.extend([says("m3", "Launched."), result()]);
    steps.push(Step::Wait("stop".into()));
    steps.push(workflow::ended("w2", "stopped"));
    let program = fake::write(&bin.0, &steps).expect("the stand-in");
    let (window, view) = open_chat(cx, &project.0, Place::Local);
    use_program(cx, window, &view, &program.display().to_string());
    let open = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            findings::existing_findings(&project.0, cx).map(|store| store.read(cx).open_count())
        })
    };
    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the launch", |view, _| {
        turn_ends(view).len() == 1
    });
    send(cx, window, &view, "How long?");
    until(cx, window, &view, "the answer", |view, _| {
        turn_ends(view).len() == 2
    });
    frame(cx, window);
    assert!(cx.update(|cx| view.read(cx).finding_issues()));
    assert_eq!(open(cx).unwrap_or(0), 0);
    fake::open_gate(&bin.0, "end").expect("the gate");
    until(cx, window, &view, "the issues", |view, _| {
        !view.finding_issues()
    });
    assert_eq!(open(cx), Some(3));

    assert!(find_issues(cx, &view));
    until(cx, window, &view, "the second launch", |view, _| {
        turn_ends(view).len() == 4
    });
    frame(cx, window);
    assert!(cx.update(|cx| view.read(cx).finding_issues()));
    fake::open_gate(&bin.0, "stop").expect("the gate");
    until(cx, window, &view, "the request let go", |view, _| {
        !view.finding_issues()
    });
    assert_eq!(open(cx), Some(3), "the last review stays");
}

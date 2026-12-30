//! The Git tool on repositories of its own, with git kept apart from the person's
//! configuration: the list of changes, what its buttons, keys and menu do, and History.

extern crate gpui_kit as gpui;

use crate::common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use glint_git_ui::git::graph::{GraphRow, LaneColor, Node};
use glint_git_ui::git::ops::{self, GitSnapshot, StashEntry, SyncAction};
use glint_git_ui::git::{
    CARD_CLOSE, CARD_OPEN, CARD_SWITCH_READ, GitEvent, GitTool, LOG_PAGE, LOG_READER_IDLE, Section,
};
use glint_platform::process::{count_starts, take_start_counts};
use glint_project::git::{LogScope, Repository};
use glint_tools::test_support::{
    TempDir, big_repo, demo_repo, git, git_at, git_options, init_repo, write,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, ElementId, Entity, Modifiers, TestAppContext,
    VisualTestContext, Window, px, size,
};

/// The Git tool in a window, on a repository in a folder of its own.
struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    repo: Arc<Repository>,
    window: AnyWindowHandle,
    tool: Entity<GitTool>,
    events: Rc<RefCell<Vec<GitEvent>>>,
}

impl Fixture {
    /// The demo repository: two staged files, three changed ones, a stash and three commits.
    fn demo(cx: &mut TestAppContext) -> Self {
        let (dir, root) = folder("demo");
        demo_repo(&root).expect("demo repo");
        Self::open(cx, dir, root)
    }

    /// A repository with a long history: `commits` commits or a few more.
    fn long(cx: &mut TestAppContext, commits: usize) -> Self {
        let (dir, root) = folder("long");
        big_repo(&root, commits).expect("big repo");
        Self::open(cx, dir, root)
    }

    fn open(cx: &mut TestAppContext, dir: TempDir, root: PathBuf) -> Self {
        let repo = Arc::new(repository(&root));
        let shared = repo.clone();
        let (window, tool) = open(cx, move |window, cx| {
            let mut tool = GitTool::new(window, cx);
            tool.set_repository(Some(shared), cx);
            tool
        });
        let events = record(cx, &tool);
        settle(cx, window);
        Self {
            _dir: dir,
            root,
            repo,
            window,
            tool,
            events,
        }
    }

    /// Runs `f` on the tool, then what it started.
    fn act(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut GitTool, &mut Window, &mut Context<GitTool>),
    ) {
        with_window(cx, self.window, &self.tool, f);
        settle(cx, self.window);
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        press(cx, self.window, key);
        settle(cx, self.window);
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(self.window, |_, window, cx| window.click(id, cx))
            .expect("window");
        settle(cx, self.window);
    }

    /// Clicks a button that shows while the pointer is over its row: a change's or a stash's.
    fn click_in(
        &self,
        cx: &mut TestAppContext,
        (row, ix): (&'static str, usize),
        button: &'static str,
    ) {
        self.point(cx, (row, ix));
        self.click(cx, (button, ix));
    }

    /// Folds or unfolds a section by a click on its name.
    fn fold(&self, cx: &mut TestAppContext, name: &'static str) {
        let mut pointer = VisualTestContext::from_window(self.window, cx);
        let name = pointer.debug_bounds(name).expect("the section is drawn");
        pointer.simulate_click(name.center(), Modifiers::default());
        settle(cx, self.window);
    }

    /// Moves the pointer onto `id`.
    fn point(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(self.window, |_, window, cx| window.hover(id, cx))
            .expect("window");
        settle(cx, self.window);
    }

    /// Makes the window, which the tool fills, `width` pixels wide.
    fn resize(&self, cx: &mut TestAppContext, width: f32) {
        VisualTestContext::from_window(self.window, cx).simulate_resize(size(px(width), px(900.)));
        // Narrower or wider than before, it is drawn again for its width.
        settle(cx, self.window);
        settle(cx, self.window);
    }

    /// Whether the panel draws the element with this selector.
    fn draws(&self, cx: &mut TestAppContext, selector: &'static str) -> bool {
        let mut drawn = VisualTestContext::from_window(self.window, cx);
        drawn.debug_bounds(selector).is_some()
    }

    /// Lets `time` pass on the test's clock.
    fn wait(&self, cx: &mut TestAppContext, time: Duration) {
        cx.executor().advance_clock(time);
        settle(cx, self.window);
    }

    /// Runs git in the repository, as somebody else would, and has the tool look again.
    fn outside(&self, cx: &mut TestAppContext, args: &[&str]) {
        git(&self.root, args).expect("git");
        self.act(cx, |tool, _, cx| tool.refresh(cx));
    }

    fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&GitTool, &App) -> R) -> R {
        cx.update(|cx| f(self.tool.read(cx), cx))
    }

    fn snapshot(&self, cx: &mut TestAppContext) -> GitSnapshot {
        self.read(cx, |tool, _| tool.snapshot().cloned())
            .expect("the repository is read")
    }

    /// The list's changes, top to bottom: "staged caret.rs", "changed Cargo.toml".
    fn changes(&self, cx: &mut TestAppContext) -> Vec<String> {
        let rows = self.read(cx, |tool, _| tool.change_rows());
        rows.iter()
            .map(|(section, path)| {
                let name = path.file_name().expect("a file").to_string_lossy();
                match section {
                    Section::Staged => format!("staged {name}"),
                    _ => format!("changed {name}"),
                }
            })
            .collect()
    }

    /// The subjects of the commits History shows.
    fn subjects(&self, cx: &mut TestAppContext) -> Vec<String> {
        let log = self.snapshot(cx).log;
        log.into_iter().map(|commit| commit.summary).collect()
    }

    /// The ids of the commits History shows.
    fn oids(&self, cx: &mut TestAppContext) -> Vec<String> {
        let log = self.snapshot(cx).log;
        log.into_iter().map(|commit| commit.oid).collect()
    }

    /// The tool's error line.
    fn error(&self, cx: &mut TestAppContext) -> Option<String> {
        self.read(cx, |tool, _| tool.error().map(str::to_owned))
    }

    /// What the tool said since this was last asked.
    fn events(&self) -> Vec<GitEvent> {
        self.events.take()
    }
}

/// A folder of the test's own, and an empty one in it for the repository.
fn folder(name: &str) -> (TempDir, PathBuf) {
    let dir = TempDir::new(&format!("git-{name}")).expect("temp dir");
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).expect("root");
    (dir, root)
}

fn repository(root: &Path) -> Repository {
    Repository::discover_with(root, git_options())
        .expect("discover")
        .expect("a repository")
}

/// How many programs Glint has started since this was last asked: here, git alone.
fn started() -> u64 {
    take_start_counts().iter().map(|(_, count)| count).sum()
}

/// The ids of the newest `count` commits, read from the repository at once.
fn history(repo: &Repository, count: usize) -> Vec<String> {
    let mut reader = repo.log_graph_reader(&LogScope::Auto, 0).expect("reader");
    let commits = reader.read(count).expect("log");
    commits.into_iter().map(|commit| commit.oid).collect()
}

/// The list of changes: a file's box stages it and opens nothing, a click previews its
/// diff, ↵ keeps the diff's tab, Space stages, and a section's box takes the whole section.
#[gpui_kit::test]
fn changes_are_listed_staged_and_opened(cx: &mut TestAppContext) {
    let f = Fixture::demo(cx);
    let snapshot = f.snapshot(cx);
    assert_eq!(snapshot.head.branch_name(), Some("main"));
    assert_eq!(
        f.subjects(cx),
        [
            "theme: Nova preset",
            "syntax: 15 languages",
            "text: undo groups"
        ]
    );
    // The question before it is dropped calls it by the name git knows.
    let name = snapshot.stashes[0].refname();
    let made = git(&f.root, &["log", "-1", "--format=%ct", &name]).expect("log");
    let stash = StashEntry {
        index: 0,
        message: "On main: docs: layers draft".into(),
        time: made.trim().parse().expect("seconds"),
    };
    assert_eq!(snapshot.stashes, [stash]);
    // No remote: nothing to push, pull or publish.
    assert_eq!(snapshot.sync_action(), None);
    let listed = [
        "staged caret.rs",
        "staged element.rs",
        "changed Cargo.toml",
        "changed editor.rs",
        "changed motion.rs",
    ];
    assert_eq!(f.changes(cx), listed);

    // The keys pass over the sections' names: the third row is Cargo.toml.
    let diff = |path: &str, staged, preview| GitEvent::OpenDiff {
        path: f.root.join(path),
        staged,
        preview,
    };
    for _ in 0..3 {
        f.press(cx, "down");
    }
    f.press(cx, "enter");
    assert_eq!(f.events(), [diff("Cargo.toml", false, false)]);
    // Space stages it and stays with it among the staged ones: once more takes it back.
    let staged = [
        "staged Cargo.toml",
        "staged caret.rs",
        "staged element.rs",
        "changed editor.rs",
        "changed motion.rs",
    ];
    for changes in [staged, listed, staged] {
        f.press(cx, "space");
        assert_eq!(f.events(), [GitEvent::RepositoryChanged]);
        assert_eq!(f.changes(cx), changes);
    }
    // Edited since, the file stands in both sections. Folding the staged ones takes the
    // selection with them: Space must not stage the rest, in the section still open.
    write(&f.root, "Cargo.toml", "[workspace]\n# the rest\n").expect("write");
    f.act(cx, |tool, _, cx| tool.refresh(cx));
    f.fold(cx, "section-label-Staged");
    f.press(cx, "space");
    assert_eq!(
        f.changes(cx),
        [
            "changed Cargo.toml",
            "changed editor.rs",
            "changed motion.rs"
        ]
    );
    f.fold(cx, "section-label-Staged");
    f.events();
    // So does its box, and that is all: the row under the box opens no diff.
    f.click(cx, ("git-check", 1_usize));
    assert_eq!(f.changes(cx), listed);
    assert_eq!(f.events(), [GitEvent::RepositoryChanged]);
    // A click on the row does, in a tab that the next one takes.
    f.click(cx, ("git-change", 1_usize));
    f.click(cx, ("git-change", 4_usize));
    assert_eq!(
        f.events(),
        [
            diff("crates/glint-editor/src/caret.rs", true, true),
            diff("Cargo.toml", false, true),
        ]
    );

    // The boxes beside Unstaged and Staged: everything, the new file too, then nothing.
    f.click(cx, ("git-all", 3_usize));
    assert_eq!(
        f.changes(cx),
        [
            "staged Cargo.toml",
            "staged caret.rs",
            "staged editor.rs",
            "staged element.rs",
            "staged motion.rs",
        ]
    );
    f.click(cx, ("git-all", 0_usize));
    // The two git does not know yet come last.
    assert_eq!(
        f.changes(cx),
        [
            "changed Cargo.toml",
            "changed editor.rs",
            "changed element.rs",
            "changed caret.rs",
            "changed motion.rs",
        ]
    );
}

/// Clicks that come while git is still at the one before wait their turn: none is lost.
#[gpui_kit::test]
fn rapid_stage_clicks_all_land(cx: &mut TestAppContext) {
    let f = Fixture::demo(cx);
    f.act(cx, |tool, _, cx| {
        tool.stage(vec!["Cargo.toml".into()], cx);
        tool.stage(vec!["crates/glint-editor/src/editor.rs".into()], cx);
        tool.unstage(vec!["crates/glint-editor/src/caret.rs".into()], cx);
        assert!(tool.is_busy());
    });
    assert_eq!(
        f.changes(cx),
        [
            "staged Cargo.toml",
            "staged editor.rs",
            "staged element.rs",
            "changed caret.rs",
            "changed motion.rs",
        ]
    );
    assert!(!f.read(cx, |tool, _| tool.is_busy()));
}

/// A commit needs a message and staged work, and says so. ⌘↵ in the message commits what
/// is staged; an amend with no message keeps the one the commit has.
#[gpui_kit::test]
fn a_commit_needs_a_message_and_staged_work(cx: &mut TestAppContext) {
    let f = Fixture::demo(cx);
    f.act(cx, |tool, window, cx| tool.focus_message(window, cx));
    f.press(cx, "cmd-enter");
    assert_eq!(f.error(cx).as_deref(), Some("Enter a commit message."));
    f.act(cx, |tool, _, cx| tool.unstage_all(cx));
    type_text(cx, f.window, "editor: smooth caret");
    f.press(cx, "cmd-enter");
    assert_eq!(
        f.error(cx).as_deref(),
        Some("Nothing is staged. Check the files to commit first.")
    );
    assert_eq!(f.repo.log(10).expect("log").len(), 3);

    f.act(cx, |tool, _, cx| tool.stage(vec!["Cargo.toml".into()], cx));
    f.events();
    f.press(cx, "cmd-enter");
    let oid = f.repo.log(1).expect("log")[0].oid.clone();
    // Once: the field has a ⌘↵ of its own, and a second commit would fail with nothing staged.
    assert_eq!(
        f.events(),
        [GitEvent::Committed { oid }, GitEvent::RepositoryChanged]
    );
    assert_eq!(f.error(cx), None);
    assert_eq!(f.read(cx, |tool, cx| tool.message(cx)), "");
    assert_eq!(f.subjects(cx)[0], "editor: smooth caret");
    assert_eq!(
        f.changes(cx),
        [
            "changed editor.rs",
            "changed element.rs",
            "changed caret.rs",
            "changed motion.rs"
        ]
    );

    let motion = "crates/glint-theme/src/motion.rs";
    f.act(cx, |tool, _, cx| tool.stage(vec![motion.into()], cx));
    f.click(cx, "git-amend");
    f.click(cx, "git-commit");
    assert_eq!(f.repo.log(10).expect("log").len(), 4);
    let last = ["show", "--format=%s", "--name-only", "HEAD"];
    assert_eq!(
        git(&f.root, &last).expect("show"),
        format!("editor: smooth caret\n\nCargo.toml\n{motion}\n")
    );
    // The next commit is a new one again.
    assert!(!f.read(cx, |tool, _| tool.amend()));
}

/// Discard asks first: Esc leaves everything, ↵ brings the file back to what is staged and
/// deletes a new one. Staged work stays.
#[gpui_kit::test]
fn discard_needs_confirmation(cx: &mut TestAppContext) {
    let f = Fixture::demo(cx);
    let confirming = |cx: &mut TestAppContext| f.read(cx, |tool, _| tool.is_confirming());
    let cargo = || std::fs::read_to_string(f.root.join("Cargo.toml")).expect("read");
    let before = f.changes(cx);
    // The button on Cargo.toml's row.
    f.click_in(cx, ("git-change", 4), "git-discard");
    assert!(confirming(cx));
    f.press(cx, "escape");
    assert!(!confirming(cx));
    assert_eq!(f.changes(cx), before);
    assert!(cargo().contains("[profile.dev]"));
    f.click_in(cx, ("git-change", 4), "git-discard");
    f.press(cx, "enter");
    assert_eq!(
        f.changes(cx),
        [
            "staged caret.rs",
            "staged element.rs",
            "changed editor.rs",
            "changed motion.rs"
        ]
    );
    assert!(!cargo().contains("[profile.dev]"));

    // Every change: the new file is deleted too.
    f.act(cx, |tool, _, cx| tool.request_discard_all(cx));
    assert!(confirming(cx));
    f.press(cx, "enter");
    assert_eq!(f.changes(cx), ["staged caret.rs", "staged element.rs"]);
    assert!(!f.root.join("crates/glint-theme/src/motion.rs").exists());
    f.act(cx, |tool, _, cx| tool.request_discard_all(cx));
    assert!(!confirming(cx));
    assert_eq!(
        f.error(cx).as_deref(),
        Some("There are no changes to discard.")
    );
}

/// The "…" menu's commands and a stash's own buttons: Stash takes everything, the new files
/// too, Pop and Drop act on the stash they stand beside, Drop asks first, Apply Latest Stash
/// keeps the stash, Commit All commits what is not staged as well, and Undo Last Commit
/// gives the changes and the message back.
#[gpui_kit::test]
fn the_menu_commits_undoes_discards_and_stashes(cx: &mut TestAppContext) {
    let f = Fixture::demo(cx);
    let stashes = |cx: &mut TestAppContext| -> Vec<String> {
        let stashes = f.snapshot(cx).stashes;
        stashes.into_iter().map(|stash| stash.message).collect()
    };
    let stash = |cx: &mut TestAppContext, message: &str| {
        f.act(cx, |tool, window, cx| {
            tool.set_message(message, window, cx);
            tool.stash(cx);
        });
        assert!(f.changes(cx).is_empty(), "{message}: the tree is clean");
    };
    // The demo's own stash changes the architecture notes.
    let notes = ["changed ARCHITECTURE.md"];

    stash(cx, "wip: caret");
    assert_eq!(
        stashes(cx),
        ["On main: wip: caret", "On main: docs: layers draft"]
    );
    // Clean, Stashes, its two stashes: the second is row 3.
    f.fold(cx, "section-label-Stashes");
    f.click_in(cx, ("git-stash", 3), "stash-pop");
    assert_eq!(f.changes(cx), notes);
    assert_eq!(stashes(cx), ["On main: wip: caret"]);

    stash(cx, "wip: docs");
    f.click_in(cx, ("git-stash", 3), "stash-drop");
    assert!(f.read(cx, |tool, _| tool.is_confirming()));
    f.press(cx, "escape");
    assert_eq!(stashes(cx), ["On main: wip: docs", "On main: wip: caret"]);
    f.click_in(cx, ("git-stash", 3), "stash-drop");
    f.press(cx, "enter");
    assert_eq!(stashes(cx), ["On main: wip: docs"]);

    f.act(cx, |tool, _, cx| tool.stash_apply_latest(cx));
    assert_eq!(f.changes(cx), notes);
    assert_eq!(stashes(cx), ["On main: wip: docs"]);

    f.act(cx, |tool, window, cx| {
        tool.set_message("everything at once", window, cx);
        tool.commit_all(window, cx);
    });
    assert_eq!(f.changes(cx), [""; 0]);
    assert_eq!(f.subjects(cx)[0], "everything at once");
    f.act(cx, |tool, _, cx| tool.undo_last_commit(cx));
    assert_eq!(f.subjects(cx)[0], "theme: Nova preset");
    assert_eq!(f.changes(cx), ["staged ARCHITECTURE.md"]);
    assert_eq!(
        f.read(cx, |tool, cx| tool.message(cx)),
        "everything at once"
    );
}

/// Undo Last Commit of a repository's first commit leaves the branch with no
/// commit and the files staged.
#[test]
fn undoing_the_first_commit_leaves_its_files_staged() {
    let (_dir, root) = folder("undo-first");
    init_repo(&root).expect("init");
    write(&root, "a.txt", "a\n").expect("write");
    git(&root, &["add", "a.txt"]).expect("add");
    git(&root, &["commit", "-q", "-m", "first\n\nwith a body"]).expect("commit");
    let message = ops::undo_last_commit(&repository(&root)).expect("undone");
    assert_eq!(message, "first\n\nwith a body");
    assert!(
        git(&root, &["rev-parse", "--verify", "-q", "HEAD"]).is_err(),
        "no commit"
    );
    let status = git(&root, &["status", "--porcelain"]).expect("status");
    assert_eq!(status.trim(), "A  a.txt");
}

/// Sync with new commits on both sides merges them where git is not told how they come together, and
/// does as it is told where it is.
#[test]
fn sync_brings_both_sides_together() {
    let commit = ["commit", "-q", "--allow-empty", "-m"];
    for (told, history) in [
        (None, Some("merge")),
        (Some(["pull.rebase", "true"]), Some("ours theirs first")),
        (
            Some(["branch.main.rebase", "true"]),
            Some("ours theirs first"),
        ),
        (Some(["pull.ff", "only"]), None),
    ] {
        let (dir, root) = folder("sync");
        let at = dir.path();
        git(at, &["init", "-q", "--bare", "-b", "main", "remote.git"]).expect("bare");
        let url = at.join("remote.git").display().to_string();
        let theirs = at.join("theirs");
        std::fs::create_dir_all(&theirs).expect("folder");
        for (folder, message) in [(&root, "first"), (&theirs, "theirs")] {
            init_repo(folder).expect("init");
            git(folder, &["remote", "add", "origin", &url]).expect("remote");
            if message == "theirs" {
                git(folder, &["pull", "-q", "origin", "main"]).expect("pull");
            }
            git(folder, &[&commit[..], &[message]].concat()).expect("commit");
            git(folder, &["push", "-q", "-u", "origin", "main"]).expect("push");
        }
        git(&root, &[&commit[..], &["ours"]].concat()).expect("commit");
        if let Some([key, value]) = told {
            git(&root, &["config", key, value]).expect("config");
        }
        let action = SyncAction::Sync {
            ahead: 1,
            behind: 1,
        };
        let result = ops::run_sync_action(&repository(&root), action);
        assert_eq!(result.is_ok(), history.is_some(), "{told:?}: {result:?}");
        let log = ["log", "--topo-order", "--format=%s", "main"];
        let there = git(&at.join("remote.git"), &log).expect("log");
        let mut there: Vec<&str> = there.lines().collect();
        if history.is_some_and(|history| history.starts_with("merge")) {
            assert!(there.remove(0).starts_with("Merge branch"), "{there:?}");
            there.sort_unstable();
            assert_eq!(there, ["first", "ours", "theirs"]);
        } else {
            let expected = history.unwrap_or("theirs first");
            assert_eq!(there.join(" "), expected, "{told:?}");
        }
    }
}

/// A branch and its remote: Publish sets the upstream, then the header's button and
/// History's own push what is new here, fetch what is new there and pull it.
#[gpui_kit::test]
fn publish_then_push_to_a_local_remote(cx: &mut TestAppContext) {
    let (dir, root) = folder("remote");
    let remote = dir.path().join("remote.git");
    git(
        dir.path(),
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    )
    .expect("bare");
    init_repo(&root).expect("init");
    let here = ["commit", "-q", "--allow-empty", "-m"];
    git(&root, &[&here[..], &["first"]].concat()).expect("commit");
    let url = remote.display().to_string();
    git(&root, &["remote", "add", "origin", &url]).expect("remote");
    let there = || git(&remote, &["log", "-1", "--format=%s", "main"]).expect("log");

    let f = Fixture::open(cx, dir, root);
    let offered = |cx: &mut TestAppContext| f.snapshot(cx).sync_action();
    assert_eq!(offered(cx), Some(SyncAction::Publish));
    f.click(cx, "git-sync");
    let upstream = f.repo.upstream().expect("upstream").expect("set");
    assert_eq!(upstream.name, "origin/main");
    assert_eq!((offered(cx), there().as_str()), (None, "first\n"));

    f.outside(cx, &[&here[..], &["second"]].concat());
    assert_eq!(offered(cx), Some(SyncAction::Push { ahead: 1 }));
    f.click(cx, "git-sync");
    assert_eq!((offered(cx), there().as_str()), (None, "second\n"));
    f.outside(cx, &[&here[..], &["third"]].concat());
    f.click(cx, "git-history-push");
    assert_eq!((offered(cx), there().as_str()), (None, "third\n"));

    // Someone else pushes to the remote.
    let tree = ["commit-tree", "main^{tree}", "-p", "main", "-m", "theirs"];
    let theirs = git(&remote, &tree).expect("commit");
    git(&remote, &["update-ref", "refs/heads/main", theirs.trim()]).expect("push");
    f.click(cx, "git-history-fetch");
    assert_eq!(offered(cx), Some(SyncAction::Pull { behind: 1 }));
    assert_eq!(f.subjects(cx)[0], "theirs", "shown, not yet pulled");
    assert_eq!(f.repo.log(1).expect("log")[0].summary, "third");
    f.click(cx, "git-history-pull");
    assert_eq!(offered(cx), None);
    assert_eq!(f.repo.log(1).expect("log")[0].summary, "theirs");
    assert_eq!(f.error(cx), None);
}

/// A folder git does not know offers to make a repository of it.
#[gpui_kit::test]
fn no_repository_offers_init(cx: &mut TestAppContext) {
    let (window, tool) = open(cx, GitTool::new);
    let events = record::<_, GitEvent>(cx, &tool);
    cx.update_window(window, |_, window, cx| window.click("git-init", cx))
        .expect("window");
    assert_eq!(*events.borrow(), [GitEvent::InitRepository]);
}

/// A refresh while neither HEAD nor a ref has moved keeps the history read before; for
/// another HEAD, a moved ref, other branches or more commits git reads it again.
#[test]
fn snapshots_reuse_the_log_while_nothing_moves() {
    let (_dir, root) = folder("cache");
    demo_repo(&root).expect("demo repo");
    let repo = repository(&root);
    let load = |scope: &LogScope, limit, cached| {
        ops::load_snapshot_reading(&repo, scope, limit, cached)
            .expect("snapshot")
            .0
    };
    let fresh = load(&LogScope::Auto, 100, None);
    let mut marked = fresh.log.clone();
    marked[0].summary = "from the cache".into();
    let cached = ops::CachedLog {
        head: fresh.head.oid().expect("head").to_owned(),
        refs_stamp: fresh.refs_stamp,
        scope: LogScope::Auto,
        limit: 100,
        commits: marked,
    };
    let newest = |scope: &LogScope, limit, cached: &ops::CachedLog| {
        load(scope, limit, Some(cached.clone())).log[0]
            .summary
            .clone()
    };
    assert_eq!(newest(&LogScope::Auto, 100, &cached), "from the cache");
    let read = "theme: Nova preset";
    assert_eq!(newest(&LogScope::Auto, 200, &cached), read, "more commits");
    assert_eq!(newest(&LogScope::All, 100, &cached), read, "every branch");
    let moved = ops::CachedLog {
        head: "0".repeat(40),
        ..cached.clone()
    };
    assert_eq!(newest(&LogScope::Auto, 100, &moved), read, "another HEAD");
    git(&root, &["tag", "v1"]).expect("tag");
    assert_eq!(newest(&LogScope::Auto, 100, &cached), read, "a new tag");
}

/// A repository with a merge, a side branch and a remote that has `main`:
/// `one` (tag v1) ← `three` ← `Merge feat` (main, origin/main) ← `four` (topic,
/// checked out), with `two` (feat) merged in and `five` (side) apart.
fn graph_repo(root: &Path) {
    let remote = root.with_file_name("remote.git");
    std::fs::create_dir_all(&remote).expect("remote dir");
    git(&remote, &["init", "-q", "--bare", "-b", "main"]).expect("bare");
    init_repo(root).expect("init");
    let git = |args: &[&str]| git(root, args).expect("git");
    let age = std::cell::Cell::new(100);
    // Each a minute after the one before, so that git always lists them alike.
    let commit = |file: &str, message: &str| {
        write(root, file, message).expect("write");
        git(&["add", "-A"]);
        age.set(age.get() - 1);
        let age = Duration::from_secs(60 * age.get());
        git_at(root, &["commit", "-q", "-m", message], Some(age)).expect("commit");
    };
    commit("a.txt", "one");
    git(&["tag", "v1"]);
    git(&["switch", "-q", "-c", "feat"]);
    commit("b.txt", "two");
    git(&["switch", "-q", "main"]);
    commit("c.txt", "three");
    let merge = ["merge", "-q", "--no-ff", "feat", "-m", "Merge feat"];
    git_at(root, &merge, Some(Duration::from_secs(60 * 50))).expect("merge");
    git(&["remote", "add", "origin", &remote.display().to_string()]);
    git(&["push", "-q", "-u", "origin", "main"]);
    git(&["remote", "set-head", "origin", "main"]);
    git(&["switch", "-q", "-c", "side", "v1"]);
    age.set(40);
    commit("e.txt", "five");
    git(&["switch", "-q", "-c", "topic", "main"]);
    commit("d.txt", "four");
}

/// History is a graph: the checked-out branch, its upstream and the remote's default branch
/// have colors of their own. Its header picks the branches shown (one that is gone gives
/// way to Auto) and goes to the checked-out commit, whose dot is a ring (`@`).
#[gpui_kit::test]
fn history_is_a_graph_with_its_own_actions(cx: &mut TestAppContext) {
    let (dir, root) = folder("graph");
    graph_repo(&root);
    let f = Fixture::open(cx, dir, root);
    // Each commit with the color of its line.
    let graph = |cx: &mut TestAppContext| -> Vec<String> {
        let subjects = f.subjects(cx);
        let rows = f.read(cx, |tool, _| tool.graph().to_vec());
        assert_eq!(rows.len(), subjects.len(), "a row for each commit");
        let line = |(subject, row): (&String, GraphRow)| {
            let head = if row.node == Node::Head { "@" } else { "" };
            match row.color {
                LaneColor::Palette(_) => format!("{head}{subject}"),
                color => format!("{head}{subject}: {color:?}"),
            }
        };
        subjects.iter().zip(rows).map(line).collect()
    };
    let selected =
        |cx: &mut TestAppContext| f.read(cx, |tool, _| tool.selected_commit().map(str::to_owned));

    // A branch with no upstream: it and the remote's default branch.
    let auto = [
        "@four: Head",
        "Merge feat: Base",
        "two",
        "three: Base",
        "one: Base",
    ];
    assert_eq!(graph(cx), auto);
    // The button asks the window for the picker, and does not fold History.
    f.click(cx, "git-history-scope");
    assert_eq!(f.events(), [GitEvent::PickHistoryScope]);
    assert!(f.draws(cx, "git-commit-subject-0"));
    let pick = |cx: &mut TestAppContext, scope: LogScope| {
        f.act(cx, |tool, _, cx| tool.set_history_scope(scope, cx));
    };
    pick(cx, LogScope::All);
    assert_eq!(f.subjects(cx).len(), 6, "{:?}", f.subjects(cx));
    pick(cx, LogScope::Ref("refs/heads/side".into()));
    assert_eq!(f.subjects(cx), ["five", "one"]);
    // The checked-out commit is not among them: nowhere to go.
    f.click(cx, "git-history-head");
    assert_eq!(selected(cx), None);
    f.outside(cx, &["branch", "-q", "-D", "side"]);
    assert_eq!(graph(cx), auto);
    assert_eq!(
        f.read(cx, |tool, _| tool.history_scope().clone()),
        LogScope::Auto
    );
    // Folded, History opens to show the commit.
    f.fold(cx, "section-label-History");
    f.click(cx, "git-history-head");
    assert_eq!(selected(cx), Some(f.oids(cx)[0].clone()));

    // On `main`, one commit past its upstream.
    git(&f.root, &["switch", "-q", "main"]).expect("main");
    f.outside(cx, &["commit", "-q", "--allow-empty", "-m", "local"]);
    assert_eq!(graph(cx)[..2], ["@local: Head", "Merge feat: Upstream"]);
}

/// A commit's card shows once the pointer has rested on the commit's row and changes at
/// once with the row; it stays while the pointer is on it, and goes a moment after the
/// pointer left both.
#[gpui_kit::test]
fn a_commit_shows_its_card_under_the_pointer(cx: &mut TestAppContext) {
    let (dir, root) = folder("card");
    graph_repo(&root);
    let f = Fixture::open(cx, dir, root);
    // With room for the card beside the pointer's way over the rows.
    f.resize(cx, 1200.);
    let oids = f.oids(cx);
    let first = f
        .read(cx, |tool, _| tool.history_row())
        .expect("a commit's row");
    let onto = |cx: &mut TestAppContext, at: usize| f.point(cx, ("git-commit-row", first + at));
    let away = |cx: &mut TestAppContext| f.point(cx, "git-refresh");
    // The commit whose card shows, by its place in History.
    let shown = |cx: &mut TestAppContext| {
        let card = f.read(cx, |tool, _| tool.commit_card().map(str::to_owned))?;
        oids.iter().position(|oid| *oid == card)
    };
    let moment = Duration::from_millis(20);

    // The pointer passing over a row shows nothing.
    onto(cx, 1);
    f.wait(cx, CARD_OPEN - moment);
    assert_eq!(shown(cx), None);
    away(cx);
    f.wait(cx, CARD_OPEN);
    assert_eq!(shown(cx), None, "the pointer went on");
    // Resting on it does, and the next row then shows its own with no wait.
    onto(cx, 1);
    f.wait(cx, CARD_OPEN + moment);
    assert_eq!(shown(cx), Some(1));
    onto(cx, 2);
    assert_eq!(shown(cx), Some(2));

    // Off the row and onto the card within a moment: it stays, however long.
    away(cx);
    f.wait(cx, CARD_CLOSE - moment);
    f.point(cx, "git-commit-card");
    f.wait(cx, CARD_CLOSE * 4);
    assert_eq!(shown(cx), Some(2));
    // Off the card and back on the row in time: it stays too.
    away(cx);
    f.wait(cx, CARD_CLOSE - moment);
    onto(cx, 2);
    f.wait(cx, CARD_CLOSE * 4);
    assert_eq!(shown(cx), Some(2));
    away(cx);
    f.wait(cx, CARD_CLOSE - moment);
    assert_eq!(shown(cx), Some(2));
    f.wait(cx, moment * 2);
    assert_eq!(shown(cx), None);

    // A refresh that leaves the commit where it is keeps its card, a new commit on top of
    // it does not.
    onto(cx, 0);
    f.wait(cx, CARD_OPEN + moment);
    f.act(cx, |tool, _, cx| tool.refresh(cx));
    assert_eq!(shown(cx), Some(0));
    f.outside(cx, &["commit", "-q", "--allow-empty", "-m", "on top"]);
    assert_eq!(shown(cx), None);
}

// ----- the Git panel at its 200px minimum -----

/// At 200px nothing of the panel runs past its edge: History's actions are in sight, its
/// name and its commits' subjects keep a start, a change's name stays in its row. At any
/// width a section's count is whole beside the name, or not beside it.
#[gpui_kit::test]
fn the_git_panel_fits_200px(cx: &mut TestAppContext) {
    let f = Fixture::demo(cx);
    let bounds = |cx: &mut TestAppContext, selector: &'static str| {
        VisualTestContext::from_window(f.window, cx)
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    };
    let count = |cx: &mut TestAppContext| {
        let count = bounds(cx, "section-count-History");
        let beside = count.top() < bounds(cx, "section-label-History").bottom();
        (beside, count.size.width)
    };
    f.resize(cx, 600.);
    let (beside, whole) = count(cx);
    assert!(beside, "there is room for the count");
    for width in [320., 260., 200.] {
        f.resize(cx, width);
        let (beside, shown) = count(cx);
        assert!(!beside || shown >= whole, "{width}px: cut to {shown:?}");
    }

    let edge = px(200.);
    let actions = bounds(cx, "section-actions-History");
    assert!(actions.right() <= edge - px(8.), "{actions:?}");
    let scope = cx
        .update_window(f.window, |_, window, _| {
            window.find("git-history-scope").bounds()
        })
        .expect("window");
    assert!(scope.size.width > px(0.), "the branch filter in sight");
    // Two characters of the name at 11px and six of the subject at 12px, 0.6em each.
    let label = bounds(cx, "section-label-History");
    assert!(label.size.width >= px(2. * 0.6 * 11.), "{label:?}");
    let subject = bounds(cx, "git-commit-subject-0");
    assert!(subject.size.width >= px(6. * 0.6 * 12.), "{subject:?}");
    let name = bounds(cx, "git-change-name");
    assert!(name.right() <= edge, "{name:?}");
}

// ----- History stays smooth on big repositories -----

/// History opens with a page of commits, and its end reads the next from the same `git
/// log`: no git starts for it. Left idle, History lets that git go (one that waits holds
/// the pack files open), and the next page starts another past the commits shown.
#[gpui_kit::test]
fn history_reads_in_pages_from_one_git_log(cx: &mut TestAppContext) {
    let f = Fixture::long(cx, 450);
    assert_eq!(f.oids(cx), history(&f.repo, LOG_PAGE));
    count_starts(true);
    let rest = |cx: &mut TestAppContext| {
        // The test's own clock goes past the rest, nothing waits for it: not a hang guard.
        f.wait(cx, LOG_READER_IDLE + Duration::from_secs(1));
    };
    let next = |cx: &mut TestAppContext, commits: usize, starts: bool| {
        // What the test itself read of the repository is not counted.
        started();
        f.press(cx, "end");
        assert_eq!(started() > 0, starts, "a git for the page up to {commits}");
        assert_eq!(f.oids(cx), history(&f.repo, commits));
        assert_eq!(f.read(cx, |tool, _| tool.graph().len()), commits);
        f.read(cx, |tool, _| tool.history_complete())
    };
    assert!(!next(cx, 2 * LOG_PAGE, false));
    rest(cx);
    // A commit came: the list stays as long, and the log it is read from is let go as well.
    f.outside(cx, &["commit", "-q", "--allow-empty", "-m", "new"]);
    assert_eq!(f.oids(cx), history(&f.repo, 2 * LOG_PAGE));
    rest(cx);
    assert!(!next(cx, 3 * LOG_PAGE, true));
    assert!(!next(cx, 4 * LOG_PAGE, false));
    rest(cx);
    let all = history(&f.repo, 10_000).len();
    assert!(next(cx, all, true));
    // Nothing moved, then another came: every commit shown stays.
    f.act(cx, |tool, _, cx| tool.refresh(cx));
    assert_eq!(f.oids(cx), history(&f.repo, all));
    f.outside(cx, &["commit", "-q", "--allow-empty", "-m", "newer"]);
    assert_eq!(f.oids(cx), history(&f.repo, all + 1));
}

/// The pointer passing over 200 commits starts no git; resting on one starts one, for its
/// card. While a card is open the cards follow the pointer, and only the commit it stays on
/// is read.
#[gpui_kit::test]
fn passing_rows_reads_no_details(cx: &mut TestAppContext) {
    let f = Fixture::long(cx, 250);
    f.press(cx, "end");
    let oids = f.oids(cx);
    let shown =
        |cx: &mut TestAppContext| f.read(cx, |tool, _| tool.commit_card().map(str::to_owned));
    // A row every 20 ms, as a quick hand moves.
    let step = Duration::from_millis(20);
    let onto = |cx: &mut TestAppContext, at: usize| {
        f.act(cx, |tool, _, cx| tool.hover_commit(at, true, cx));
        f.wait(cx, step);
    };
    let off = |cx: &mut TestAppContext, at: usize| {
        f.act(cx, |tool, _, cx| tool.hover_commit(at, false, cx));
    };
    count_starts(true);
    for at in 0..200 {
        onto(cx, at);
        off(cx, at);
    }
    f.wait(cx, CARD_OPEN * 2);
    assert_eq!((started(), shown(cx)), (0, None));

    onto(cx, 42);
    f.wait(cx, CARD_OPEN);
    assert_eq!((started(), shown(cx)), (1, Some(oids[42].clone())));
    for at in 43..143 {
        off(cx, at - 1);
        onto(cx, at);
    }
    assert_eq!((started(), shown(cx)), (0, Some(oids[142].clone())));
    f.wait(cx, CARD_SWITCH_READ);
    assert_eq!(started(), 1, "staying on the last");
}

/// A page that arrives leaves the rows in view where they were.
#[gpui_kit::test]
fn a_page_keeps_the_view_still(cx: &mut TestAppContext) {
    let f = Fixture::long(cx, 250);
    for _ in 0..3 {
        f.press(cx, "pagedown");
    }
    let subjects = |cx: &mut TestAppContext| {
        let mut window = gpui_kit::VisualTestContext::from_window(f.window, cx);
        (0..LOG_PAGE)
            .filter_map(|at| {
                let selector = format!("git-commit-subject-{at}").leak();
                Some((at, window.debug_bounds(selector)?))
            })
            .collect::<Vec<_>>()
    };
    let before = subjects(cx);
    assert!(before.len() > 3, "commits are in view: {before:?}");
    f.act(cx, |tool, _, cx| tool.load_more_history(cx));
    assert_eq!(f.oids(cx).len(), 2 * LOG_PAGE);
    assert_eq!(subjects(cx), before);
}

/// A reader of the log gives, page by page and from any start, the commits
/// one read gives; and a commit's totals for its card are those of its details.
#[test]
fn the_log_reads_in_pages_and_a_commit_in_totals() {
    let (_dir, root) = folder("reader");
    graph_repo(&root);
    let repo = repository(&root);
    let read = |scope: &LogScope, skip| {
        let mut reader = repo.log_graph_reader(scope, skip).expect("reader");
        reader.read(1000).expect("log")
    };
    for scope in [LogScope::Auto, LogScope::All] {
        let whole = read(&scope, 0);
        let mut reader = repo.log_graph_reader(&scope, 0).expect("reader");
        let mut paged = Vec::new();
        loop {
            let page = reader.read(2).expect("page");
            if page.is_empty() {
                break;
            }
            paged.extend(page);
        }
        assert_eq!(paged, whole, "{scope:?}");
        assert_eq!(read(&scope, 3), whole[3..], "{scope:?}");
    }
    // A branch that is gone fails at the first read.
    let mut gone = repo
        .log_graph_reader(&LogScope::Ref("refs/heads/no-such".into()), 0)
        .expect("started");
    gone.read(10).unwrap_err();

    // Each commit, the root and the merge among them.
    for commit in read(&LogScope::All, 0) {
        let details = repo.commit_details(&commit.oid).expect("details");
        let (added, removed) = details.line_totals();
        let totals = repo
            .commit_totals(&commit.oid, commit.parents.first().map(String::as_str))
            .expect("totals");
        assert_eq!(
            (totals.files, totals.added, totals.removed),
            (details.files.len(), added, removed),
            "{}",
            commit.summary
        );
    }
}

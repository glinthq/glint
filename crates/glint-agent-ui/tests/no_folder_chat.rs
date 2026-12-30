//! A chat in a window with no folder works in the home folder, with the login shell's
//! `PATH`. That folder may be a git repository of its own (dotfiles kept in `~/.git`), which
//! is no project of the chat's: it reads no start point there and stays Local, whatever
//! `glint.agent.worktree` says, so it makes no worktree of the home folder and runs none of
//! its hooks, as when it worked in `/`.
//!
//! Its own test binary: it sets `HOME` for the whole process.
#![cfg(unix)]

use crate::common;

use std::time::Duration;

use common::{frame, open};
use glint_agent_ui::agent::{AgentView, Place, WorktreeOptions};
use glint_tools::test_support::{TempDir, git, init_repo, write};
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn a_chat_with_no_folder_makes_no_worktree_of_the_home_folder(cx: &mut TestAppContext) {
    let home = TempDir::new("no-folder-home").expect("home");
    init_repo(home.path()).expect("init");
    write(home.path(), ".zshrc", "export EDITOR=vi\n").expect("write");
    git(home.path(), &["add", "-A"]).expect("add");
    git(home.path(), &["commit", "-q", "-m", "dotfiles"]).expect("commit");
    // SAFETY: the only test of this binary, before it starts anything that reads `HOME`.
    unsafe { std::env::set_var("HOME", home.path()) };

    cx.executor().allow_parking();
    let (window, view) = open(cx, |window, cx| {
        let mut view = AgentView::new(None, "/nonexistent/claude", window, cx);
        view.set_worktree_options(WorktreeOptions::default(), Place::Worktree, cx);
        view
    });
    // Long enough for a start point read in the background to come back.
    for _ in 0..10 {
        cx.run_until_parked();
        frame(cx, window);
        std::thread::sleep(Duration::from_millis(20));
    }

    let (cwd, place) = cx.update(|cx| {
        let view = view.read(cx);
        (view.session().cwd().to_path_buf(), view.place())
    });
    assert_eq!(cwd, home.path());
    assert_eq!(
        place,
        Place::Local,
        "the chat would work in a worktree of ~"
    );
}

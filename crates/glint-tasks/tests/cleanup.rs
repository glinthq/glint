//! When a done task's worktree goes, and how much that gives back.

use std::path::Path;

use glint_tasks::cleanup::{Busy, Kept, RemoveWhen, State, Verdict, folder_size, verdict};

#[test]
fn every_state_has_its_verdict() {
    use RemoveWhen::{Never, OnDone, OnMerge};
    // A worktree of Glint's with all its work committed.
    let clean = State {
        made_by_glint: true,
        ..State::default()
    };
    let merged = State {
        merged: true,
        ..clean
    };
    let uncommitted = |uncommitted| State {
        uncommitted,
        ..clean
    };
    let loose = State {
        loose_commits: 2,
        ..clean
    };
    let inside = State {
        task_inside: true,
        ..clean
    };
    let shared = State {
        shared: true,
        ..clean
    };
    let failed = State {
        cleanup_failed: true,
        ..clean
    };
    let busy = |state, busy| State {
        busy: Some(busy),
        ..state
    };
    let not_glints = State::default();
    assert_eq!(RemoveWhen::default(), OnDone);
    for (state, when, expected) in [
        // Commits that are not merged are not in the state at all: they stay on the branch.
        (clean, OnDone, Verdict::Remove),
        (merged, OnDone, Verdict::Remove),
        (clean, OnMerge, Verdict::Keep(Kept::Setting)),
        (merged, OnMerge, Verdict::Remove),
        (clean, Never, Verdict::Keep(Kept::Setting)),
        (merged, Never, Verdict::Keep(Kept::Setting)),
        (uncommitted(3), OnDone, Verdict::Keep(Kept::Uncommitted(3))),
        (loose, OnDone, Verdict::Keep(Kept::LooseCommits(2))),
        (inside, OnDone, Verdict::Keep(Kept::TaskInside)),
        (shared, OnDone, Verdict::Keep(Kept::Shared)),
        (failed, OnDone, Verdict::Keep(Kept::CleanupFailed)),
        (busy(clean, Busy::Agent), OnDone, Verdict::Wait(Busy::Agent)),
        (busy(clean, Busy::Setup), OnDone, Verdict::Wait(Busy::Setup)),
        (busy(clean, Busy::Merge), OnDone, Verdict::Wait(Busy::Merge)),
        // What is not committed yet may be by the time the agent stops.
        (
            busy(uncommitted(1), Busy::Agent),
            OnDone,
            Verdict::Wait(Busy::Agent),
        ),
        (not_glints, OnDone, Verdict::Keep(Kept::OutsideGlint)),
        // A worktree that is not Glint's never waits: it would never go.
        (
            busy(not_glints, Busy::Agent),
            OnDone,
            Verdict::Keep(Kept::OutsideGlint),
        ),
    ] {
        assert_eq!(verdict(&state, when), expected, "{when:?}, {state:?}");
    }
}

fn write(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
    std::fs::write(path, vec![b'x'; bytes]).expect("the file");
}

#[test]
fn size_skips_links() {
    let dir = glint_platform::temp::run_dir("tasks-cleanup-size");
    let worktree = dir.join("worktree");
    let shared = dir.join("shared");
    write(&shared.join("big"), 100_000);
    write(&worktree.join("a.rs"), 10);
    write(&worktree.join("target").join("debug").join("glint"), 1_000);
    glint_platform::link_folder(&shared, &worktree.join("node_modules")).expect("the link");
    assert_eq!(folder_size(&worktree).expect("the size"), 1_010);
    folder_size(&dir.join("missing")).unwrap_err();

    // One file under two names takes its place on the disk once, and gives none back while a
    // name outside keeps it.
    if cfg!(unix) {
        let deps = worktree.join("target").join("debug").join("deps");
        std::fs::create_dir_all(&deps).expect("the folder");
        std::fs::hard_link(
            worktree.join("target").join("debug").join("glint"),
            deps.join("glint-1"),
        )
        .expect("the second name");
        std::fs::hard_link(shared.join("big"), worktree.join("from-the-store"))
            .expect("the store's file");
        assert_eq!(folder_size(&worktree).expect("the size"), 1_010);
    }
}

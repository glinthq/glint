//! The runner's rules without a window, a merged branch's task living in the main checkout again,
//! and Import Specs.

use crate::common;

use std::collections::HashSet;

use common::{commit_all, git, init, task, temp, worktree};
use glint_tasks::runner::{Candidate, Decision, SpecStatus, Wait, import_specs, overlap, plan};
use glint_tasks::{Config, Index, Place, Stage};

fn owns(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|p| (*p).to_owned()).collect()
}

fn ready_to_run(number: u32) -> Candidate {
    Candidate {
        number,
        stage: Stage::InProgress,
        autostart: true,
        ..Candidate::default()
    }
}

#[test]
fn owns_overlap_by_prefix() {
    // A folder overlaps what is inside it, either way round.
    assert_eq!(
        overlap(
            &owns(&["crates/glint-editor/"]),
            &owns(&["crates/glint-editor/src/a.rs"])
        ),
        Some("crates/glint-editor/".into())
    );
    assert!(
        overlap(
            &owns(&["crates/glint-editor/src"]),
            &owns(&["crates/glint-editor"])
        )
        .is_some()
    );
    // Whole parts only.
    assert_eq!(
        overlap(
            &owns(&["crates/glint-edit"]),
            &owns(&["crates/glint-editor"])
        ),
        None
    );
    // A task without `owns` overlaps nothing.
    assert_eq!(overlap(&[], &owns(&["crates/"])), None);

    // A running task keeps one that overlaps waiting, and says which and where.
    let mut running = ready_to_run(50);
    running.owns = owns(&["crates/glint-editor/"]);
    running.holds_slot = true;
    let mut waiting = ready_to_run(51);
    waiting.owns = owns(&["crates/glint-editor/src/"]);
    let free = ready_to_run(52);
    let decisions = plan(&[running, waiting, free], &HashSet::new(), 3);
    assert_eq!(
        decisions,
        vec![
            (
                51,
                Decision::Queued(Wait::Owns(50, "crates/glint-editor/".into()))
            ),
            (52, Decision::Start),
        ]
    );
    assert_eq!(
        Wait::Owns(50, "crates/glint-editor/".into()).text(),
        "waits for 050 (crates/glint-editor/)"
    );
}

#[test]
fn the_rules_of_the_queue() {
    // Board order, limit 2: the first two start, the third waits for a slot.
    let tasks = [ready_to_run(3), ready_to_run(1), ready_to_run(2)];
    assert_eq!(
        plan(&tasks, &HashSet::new(), 2),
        vec![
            (3, Decision::Start),
            (1, Decision::Start),
            (2, Decision::Queued(Wait::Limit(2)))
        ]
    );
    assert_eq!(Wait::Limit(2).text(), "queued · limit 2");

    // `after` waits until the task is done.
    let mut later = ready_to_run(54);
    later.after = vec![53];
    assert_eq!(
        plan(std::slice::from_ref(&later), &HashSet::new(), 2),
        vec![(54, Decision::Queued(Wait::After(53)))]
    );
    assert_eq!(
        plan(std::slice::from_ref(&later), &HashSet::from([53]), 2),
        vec![(54, Decision::Start)]
    );

    // Not runnable: autostart off, a ready plan, the inbox, a merged branch, a chat open.
    let mut off = ready_to_run(1);
    off.autostart = false;
    let mut ready = ready_to_run(2);
    ready.stage = Stage::Plan;
    ready.ready = true;
    let mut inbox = ready_to_run(3);
    inbox.stage = Stage::Inbox;
    let mut merged = ready_to_run(4);
    merged.merged = true;
    let mut open = ready_to_run(5);
    open.live_chat = true;
    assert!(plan(&[off, ready, inbox, merged, open], &HashSet::new(), 5).is_empty());

    // A plan not ready yet runs.
    let mut planning = ready_to_run(6);
    planning.stage = Stage::Plan;
    assert_eq!(
        plan(&[planning], &HashSet::new(), 1),
        vec![(6, Decision::Start)]
    );
}

#[test]
fn a_merged_branch_is_not_live() {
    let root = temp("merged-branch");
    init(&root);
    let path = root.join(".glint/worktrees/070-x");
    worktree(&root, &path, "glint/070-x");
    task(
        &path,
        "070-x",
        "---\nstage: review\nbranch: glint/070-x\n---\n# X\n",
    );
    commit_all(&path, "Work: 070 to review");
    let index = Index::load(&root, Config::legacy()).expect("index");
    let live = &index.tasks()[0];
    assert!(matches!(live.live, Place::Worktree { .. }));
    assert!(!live.merged);

    // Merged into main by hand: the main checkout's copy is live now.
    git(
        &root,
        &["merge", "-q", "--no-ff", "-m", "Merge", "glint/070-x"],
    );
    let index = Index::load(&root, Config::legacy()).expect("index");
    let task = &index.tasks()[0];
    assert!(task.merged);
    assert_eq!(task.live, Place::Main);
    assert_eq!(task.file.fields.stage, Stage::Review);
}

#[test]
fn a_specs_status_gives_the_stage() {
    assert_eq!(
        SpecStatus::of("# 1\n\n- **Status:** approved (the owner)\n"),
        Some(SpecStatus::Approved)
    );
    assert_eq!(
        SpecStatus::of("- **Status:** in progress"),
        Some(SpecStatus::InProgress)
    );
    assert_eq!(
        SpecStatus::of("- **Status:** draft"),
        Some(SpecStatus::Draft)
    );
    assert_eq!(SpecStatus::of("- **Status:** done"), Some(SpecStatus::Done));
    assert_eq!(SpecStatus::of("no status"), None);
    assert_eq!(SpecStatus::Draft.stage(), Some((Stage::Plan, true)));
    assert_eq!(
        SpecStatus::Approved.stage(),
        Some((Stage::InProgress, false))
    );
    assert_eq!(SpecStatus::Done.stage(), None);

    let root = temp("import-specs");
    init(&root);
    let specs = root.join("docs/specs");
    std::fs::create_dir_all(&specs).expect("specs");
    let spec = |name: &str, status: &str, title: &str| {
        std::fs::write(
            specs.join(name),
            format!("# {title}\n\n- **Status:** {status}\n"),
        )
        .expect("spec");
    };
    spec(
        "046-usage-limits.md",
        "approved (2026-12-14)",
        "046 — Usage limits",
    );
    spec("047-commit-message.md", "draft", "047 — Commit message");
    spec("048-queue.md", "done", "048 — Queue");
    spec("049-continue.md", "in progress", "049 — Continue");
    std::fs::write(specs.join("_TEMPLATE.md"), "- **Status:** draft\n").expect("template");
    let config = Config::new("tasks", &["docs/specs".to_owned()]);
    let done = import_specs(&root, &config, &HashSet::from([49])).expect("import");
    assert_eq!(done.made, vec![46, 47]);
    assert_eq!(done.skipped, 1);

    let read = |name: &str| glint_tasks::json::task(&root.join("tasks").join(name));
    let usage = read("046-usage-limits");
    assert_eq!(usage.title.as_deref(), Some("Usage limits"));
    assert_eq!(usage.fields.stage, Stage::InProgress);
    assert!(!usage.fields.autostart);
    assert!(!usage.fields.ready);
    assert_eq!(
        usage.fields.spec.as_deref(),
        Some("../../docs/specs/046-usage-limits.md")
    );
    let commit = read("047-commit-message");
    assert_eq!(commit.fields.stage, Stage::Plan);
    assert!(commit.fields.ready);
    assert!(commit.problems.is_empty(), "{:?}", commit.problems);
    assert!(root.join("tasks/README.md").is_file());

    // Again: nothing new, both skipped.
    let again = import_specs(&root, &config, &HashSet::from([46, 47, 49])).expect("import");
    assert!(again.made.is_empty());
    assert_eq!(again.skipped, 3);
}

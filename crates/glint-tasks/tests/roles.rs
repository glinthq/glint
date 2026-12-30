//! A task's three roles and their fallbacks, and the lessons a branch adds.

use crate::common;

use std::path::Path;

use common::{commit_all, git, init, temp, worktree};
use glint_project::git::GitOptions;
use glint_tasks::format::TaskFile;
use glint_tasks::roles::{Role, RoleDefaults, agent_for, lessons_added, settle_lesson};

fn fields(front: &str) -> glint_tasks::Fields {
    TaskFile::parse(&format!("---\n{front}\n---\n# T\n")).fields
}

/// A missing role falls back to the defaults; `agent` alone sets the planner and the builder, never
/// the reviewer.
#[test]
fn roles_fall_back() {
    let defaults = RoleDefaults {
        plan: "codex".into(),
        build: String::new(),
        review: "cursor".into(),
        default: "claude".into(),
    };
    // Nothing named: the project's key for the role, else the default agent.
    let none = fields("stage: plan");
    assert_eq!(agent_for(&none, Role::Plan, &defaults), "codex");
    assert_eq!(agent_for(&none, Role::Build, &defaults), "claude");
    assert_eq!(agent_for(&none, Role::Review, &defaults), "cursor");

    // `agent` sets the planner and the builder.
    let agent = fields("agent: grok");
    assert_eq!(agent_for(&agent, Role::Plan, &defaults), "grok");
    assert_eq!(agent_for(&agent, Role::Build, &defaults), "grok");
    assert_eq!(agent_for(&agent, Role::Review, &defaults), "cursor");

    // A role's own key wins over `agent`.
    let own = fields("agent: grok\nplanner: gemini\nbuilder: codex\nreviewer: claude");
    assert_eq!(agent_for(&own, Role::Plan, &defaults), "gemini");
    assert_eq!(agent_for(&own, Role::Build, &defaults), "codex");
    assert_eq!(agent_for(&own, Role::Review, &defaults), "claude");

    // With no project keys every role is the default agent.
    let plain = RoleDefaults {
        default: "claude".into(),
        ..RoleDefaults::default()
    };
    for role in Role::ALL {
        assert_eq!(agent_for(&none, role, &plain), "claude");
    }
    assert_eq!(Role::Plan.named(&none), None);
    assert_eq!(Role::Review.named(&agent), None);
}

/// The lines a task's branch adds to the lessons file, committed or not, and the whole file when
/// the base has none. Keep commits a lesson on the branch, Skip takes its line out.
#[test]
fn lessons_added_on_a_branch() {
    let dir = temp("lessons-added");
    let options = GitOptions::default();
    let added = |checkout: &Path, file: &Path| {
        lessons_added(checkout, file, "main", &options).expect("the lessons read")
    };
    let settle = |checkout: &Path, file: &Path, lesson: &str, keep: bool| {
        settle_lesson(checkout, file, lesson, keep, &options).expect("the lesson settled");
        assert_eq!(git(checkout, &["status", "--porcelain"]), "");
        git(checkout, &["log", "--format=%s", "main.."])
    };

    let repo = dir.join("repo");
    init(&repo);
    let lessons = Path::new("docs/harness/LESSONS.md");
    let old = "# Lessons\n\n- An old lesson. (001)\n";
    std::fs::create_dir_all(repo.join("docs/harness")).expect("the folder");
    std::fs::write(repo.join(lessons), old).expect("the lessons");
    commit_all(&repo, "Lessons");
    let wt = dir.join("wt");
    worktree(&repo, &wt, "glint/074-x");
    assert_eq!(added(&wt, lessons), [""; 0]);

    // One committed on the branch, one not yet; main has a lesson of its own meanwhile.
    let compare = "- Compare paths as `Path`, not as text. (074)";
    let wait = "- Wait for an event, never a pause. (074)";
    std::fs::write(wt.join(lessons), format!("{old}{compare}\n")).expect("a lesson");
    commit_all(&wt, "Review: a lesson");
    let both = format!("{old}{compare}\n\n{wait}\n");
    std::fs::write(wt.join(lessons), both).expect("a lesson");
    let of_main = format!("{old}- A lesson of main. (002)\n");
    std::fs::write(repo.join(lessons), of_main).expect("a lesson");
    commit_all(&repo, "Another lesson");
    assert_eq!(added(&wt, lessons), [compare, wait]);

    let kept = "Lessons: keep a lesson\nReview: a lesson\n";
    assert_eq!(settle(&wt, lessons, wait, true), kept);
    let skipped = format!("Lessons: skip a lesson\n{kept}");
    assert_eq!(settle(&wt, lessons, compare, false), skipped);
    // What the branch has already makes no commit.
    assert_eq!(settle(&wt, lessons, wait, true), skipped);
    assert_eq!(added(&wt, lessons), [wait]);

    // A project without the file: the first lesson makes it, and it counts whole.
    let fresh = dir.join("fresh");
    init(&fresh);
    let wt = dir.join("fresh-wt");
    worktree(&fresh, &wt, "glint/075-y");
    let lessons = Path::new("tasks/LESSONS.md");
    assert_eq!(added(&wt, lessons), [""; 0]);
    let first = "- First lesson. (075)";
    std::fs::create_dir_all(wt.join("tasks")).expect("the folder");
    std::fs::write(wt.join(lessons), format!("{first}\n")).expect("a lesson");
    assert_eq!(added(&wt, lessons), [first]);
    let kept = settle(&wt, lessons, first, true);
    assert_eq!(kept, "Lessons: keep a lesson\n");
}

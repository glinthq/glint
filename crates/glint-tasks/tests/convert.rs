use glint_tasks::{
    Config, Links, Stage,
    activity::{Activity, Seen},
    json,
    links::ReviewRounds,
    roles,
};
use std::fs;
use std::path::Path;

#[test]
fn keeps_everything() {
    let root = glint_platform::temp::run_dir("convert");
    let dir = root.join("tasks/009-task");
    fs::create_dir_all(&dir).unwrap();
    let text = "---\nstage: review\nready: true\nplanner: claude\nbuilder: codex\nreviewer: claude\ncreated: 2026-12-17\nafter: [1, 3]\nbranch: glint/009-task\nextra: keep\n---\n# Example\n\nDescription\n\n## Steps\n- [x] Build\n- [ ] Test\n\n## Review\n- open: Pending\n- moved: Deferred (task 010)\n\n## Decisions\n1. Decision\n\n## Notes\n- Keep me\n\n## More\nMore text\n";
    fs::write(dir.join("task.md"), text).unwrap();
    let mut links = Links::at(root.join("links.json"));
    links
        .link_as("codex", "s", 9, Some(glint_tasks::Role::Build))
        .unwrap();
    links.set_places(vec![2, 9, 4]).unwrap();
    links
        .set_rounds(
            9,
            Some(ReviewRounds {
                task: 9,
                sent_back: 1,
                sent_open: vec!["Pending".into()],
            }),
        )
        .unwrap();
    let mut activity = Activity::beside(links.path());
    activity.observe(&[(9, Seen::new(Stage::Plan))], 1).unwrap();
    activity
        .observe(&[(9, Seen::new(Stage::Review))], 2)
        .unwrap();
    json::convert_project(&root, &Config::legacy(), &links).unwrap();
    assert_eq!(fs::read_to_string(dir.join("task.md.old")).unwrap(), text);
    let v = json::read(&dir).unwrap();
    assert_eq!(v["extra"], "keep");
    assert_eq!(v["roles"]["builder"], "codex");
    assert_eq!(v["review"][1]["to"], 10);
    assert_eq!(v["position"], 1);
    assert_eq!(v["chats"][0]["session"], "s");
    assert_eq!(v["rounds_sent_back"], 1);
    assert_eq!(v["activity"]["events"][0]["stage"], "review");
    let file = json::task(&dir);
    assert_eq!(file.fields.stage, Stage::Review);
    assert_eq!(file.fields.after, [1, 3]);
    assert_eq!(file.description, "Description");
    assert_eq!(roles::steps(&file).len(), 2);
    assert!(roles::steps(&file)[0].done);
    assert!(
        file.sections
            .iter()
            .any(|s| s.heading == "More" && s.body == "More text")
    );
    assert_eq!(file.decisions, ["Decision"]);
}

/// Part way through: a task already in task.json beside the old ones must not take the old cards'
/// places with it.
#[test]
fn a_json_task_beside_keeps_the_old_places() {
    let root = glint_platform::temp::run_dir("convert-places");
    let tasks = root.join("tasks");
    for (name, n) in [("004-a", 4), ("009-b", 9)] {
        let dir = tasks.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("task.md"), format!("# Task {n}\n")).unwrap();
    }
    let new = tasks.join("012-new");
    fs::create_dir_all(&new).unwrap();
    json::create(&new, 12, "# New", None).unwrap();
    let mut links = Links::at(root.join("links.json"));
    links.set_places(vec![9, 4]).unwrap();
    links.use_folder(tasks.clone());
    assert_eq!(links.places(), [9, 4, 12]);
    json::convert_project(&root, &Config::legacy(), &links).unwrap();
    assert_eq!(json::places(&tasks), [9, 4, 12]);
}

/// A conversion into another folder that stops leaves the task where it was, for the next try;
/// a link of the task's is right from the new folder.
#[test]
fn a_failed_copy_can_be_retried() {
    let root = glint_platform::temp::run_dir("retry-convert");
    let source = root.join("tasks/003-three");
    fs::create_dir_all(&source).unwrap();
    fs::write(
        source.join("task.md"),
        "---\nspec: docs/three.md\n---\n# Three",
    )
    .unwrap();
    fs::write(source.join("notes.md"), "conflict").unwrap();
    let config = Config::new("work/tasks", &[]);
    let links = Links::at(root.join("links"));
    json::convert_project(&root, &config, &links).unwrap_err();
    fs::remove_file(source.join("notes.md")).unwrap();
    assert_eq!(json::convert_project(&root, &config, &links).unwrap(), 1);
    let v = json::read(&root.join("work/tasks/003-three")).unwrap();
    assert_eq!(v["docs"]["spec"], "../../../docs/three.md");
}

/// The live copy of a task, in its worktree, becomes the task. What the main checkout had is
/// kept beside it, a link in the documents leads where it led, and a chat stays in the worktree
/// it ran in.
#[test]
fn the_live_copy_is_converted_and_the_stale_one_kept() {
    use crate::common::{commit_all, init, temp, worktree};
    let root = temp("convert-live");
    let repo = root.join("repo");
    init(&repo);
    let folder = "work/backlog/001-one";
    let write = |checkout: &Path, task: &str, documents: &str| {
        let dir = checkout.join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("task.md"), task).unwrap();
        for name in ["spec.md", "research.md"] {
            fs::write(dir.join(name), documents).unwrap();
        }
    };
    write(&repo, "# Old", "stale");
    commit_all(&repo, "task");
    let tree = root.join("tree");
    worktree(&repo, &tree, "glint/one");
    let live = "---\nstage: review\nbranch: glint/one\nspec: docs/one.md\n---\n# Live\n\n## Review\n- open: Fix";
    write(&tree, live, "live");
    let mut links = Links::at(root.join("links"));
    links.link("claude", "original", 1).unwrap();

    let config = Config::new("work/backlog", &[]);
    assert_eq!(json::convert_project(&repo, &config, &links).unwrap(), 1);
    let main = repo.join(folder);
    let v = json::read(&main).unwrap();
    assert_eq!(v["stage"], "review");
    assert_eq!(v["docs"]["spec"], "../../../docs/one.md");
    assert!(!main.join("task.md").exists());
    for (name, text) in [
        ("task.md.old", live),
        ("main-task.md.old", "# Old"),
        ("spec.md", "live"),
        ("main-spec.md.old", "stale"),
        ("research.md", "live"),
        ("main-research.md.old", "stale"),
    ] {
        assert_eq!(fs::read_to_string(main.join(name)).unwrap(), text, "{name}");
    }
    let chat = &v["chats"][0];
    let ran_in = Path::new(chat["folder"].as_str().unwrap());
    assert!(crate::common::same_path(ran_in, &tree), "{ran_in:?}");
    assert!(json::chat_time(chat).is_some());
}

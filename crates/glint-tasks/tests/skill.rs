//! The `/task` skill (`.claude/skills/task/SKILL.md`) writes task files without Glint, so what it
//! tells an agent to write must be what Glint reads.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_platform::process::{Spawn as _, command};
use glint_tasks::json;

use crate::common::temp;

/// The skill's fenced block that opens with `fence`.
fn block(fence: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.claude/skills/task/SKILL.md");
    let text = std::fs::read_to_string(path).expect("the skill");
    let mut lines = text.lines().skip_while(|line| line.trim() != fence);
    let open = lines.next().expect("the block");
    let indent = open.len() - open.trim_start().len();
    lines
        .take_while(|line| line.trim() != "```")
        .map(|line| format!("{}\n", line.get(indent..).unwrap_or_default()))
        .collect()
}

fn new_task(name: &str) -> PathBuf {
    let dir = temp(name).join("tasks/001-task");
    std::fs::create_dir_all(&dir).expect("the folder");
    json::create(&dir, 1, "# Task", None).expect("the task");
    dir
}

/// The skill's script, started as an agent's shell would.
fn note(dir: &Path, section: &str, text: &str) -> std::process::Child {
    command("python3")
        .arg("-c")
        .arg(block("```python"))
        .arg(dir)
        .arg(section)
        .arg(text)
        .spawn_alone()
        .expect("python3 runs")
}

#[test]
fn the_skills_task_is_read() {
    let dir = temp("skill-task").join("tasks/007-a-task");
    std::fs::create_dir_all(&dir).expect("the folder");
    let text = block("```json")
        .replace("NNN", "7")
        .replace("YYYY-MM-DD", "2026-12-26")
        .replace("<title>", "A task");
    std::fs::write(dir.join("task.json"), text).expect("task.json");
    std::fs::write(dir.join("description.md"), "What and why.\n").expect("description.md");
    std::fs::write(dir.join("notes.md"), "").expect("notes.md");
    let doc = json::read(&dir).expect("a task Glint reads");
    assert_eq!(doc["number"], 7);
    let file = json::task(&dir);
    assert!(file.problems.is_empty(), "{:?}", file.problems);
    assert_eq!(file.title.as_deref(), Some("A task"));
    assert_eq!(file.description.trim(), "What and why.");
    assert_eq!(file.fields.stage, glint_tasks::Stage::Inbox);
    // Glint's own commands go on from it.
    json::command(&dir, &["ready".into()], "you").expect("a change");
}

#[test]
fn a_note_waits_for_the_lock() {
    let dir = new_task("skill-note");
    json::command(&dir, &["note".into(), "by Glint".into()], "you").expect("a note");
    json::command(&dir, &["decision".into(), "by Glint".into()], "you").expect("a decision");
    let lock = std::fs::File::open(dir.join("task.json.lock")).expect("the lock file");
    lock.lock().expect("the lock");
    let mut child = note(&dir, "Notes", "by the skill");
    std::thread::sleep(Duration::from_millis(700));
    assert!(
        child.try_wait().expect("the script").is_none(),
        "the script waits while Glint writes"
    );
    let notes = || std::fs::read_to_string(dir.join("notes.md")).expect("notes.md");
    assert!(!notes().contains("by the skill"));
    drop(lock);
    assert!(child.wait().expect("the script").success());
    let mut child = note(&dir, "Decisions", "said by the skill");
    assert!(child.wait().expect("the script").success());
    let text = notes();
    let (before, after) = text.split_once("## Notes").expect("the section");
    let (decisions, notes) = if before.contains("## Decisions") {
        (before, after)
    } else {
        let (notes, decisions) = after.split_once("## Decisions").expect("the section");
        (decisions, notes)
    };
    assert!(
        notes.contains("- by Glint") && notes.contains("- by the skill"),
        "{text}"
    );
    assert!(
        decisions.contains("by Glint") && decisions.contains("said by the skill"),
        "{text}"
    );
}

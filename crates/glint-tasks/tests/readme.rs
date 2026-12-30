//! The README for agents explains what they find in a task and what they write there.

use glint_tasks::{Config, README, ensure_readme, format::FIELDS};

#[test]
fn every_field_is_explained() {
    for field in FIELDS {
        assert!(
            README.contains(&format!("| `{field}` |")),
            "the README's table does not explain `{field}`"
        );
    }
    for section in [
        "## Decisions",
        "## Pain points",
        "## Open questions",
        "## Runs",
        "## Roles and the review",
        "## Lessons",
    ] {
        assert!(README.contains(section), "{section}");
    }
    for stage in glint_tasks::Stage::ALL {
        assert!(README.contains(&format!("- `{stage}`:")), "stage {stage}");
    }
    assert!(README.contains("largest folder number plus one"));
    for command in [
        "show", "status", "ready", "reviewed", "step", "finding", "note", "decision", "question",
    ] {
        assert!(
            README.contains(&format!("\"$GLINT\" task {command}")),
            "{command}"
        );
    }
    assert!(README.contains("Never edit `task.json` directly"));
    assert!(README.contains("change only that task's folder"));
}

#[test]
fn the_readme_is_written_once() {
    let dir = glint_platform::temp::run_dir("glint-tasks").join("the_readme_is_written_once");
    std::fs::remove_dir_all(&dir).ok();
    let config = Config::legacy();
    assert!(ensure_readme(&dir, &config).expect("first"));
    std::fs::write(dir.join("tasks/README.md"), "mine\n").expect("edit");
    assert!(!ensure_readme(&dir, &config).expect("second"));
    assert_eq!(
        std::fs::read_to_string(dir.join("tasks/README.md")).expect("kept"),
        "mine\n"
    );
}

use glint_platform::process::{Spawn as _, command};
use std::{fs, path::Path};
fn run(root: &Path, args: &[&str]) -> std::process::Output {
    command(env!("CARGO_BIN_EXE_Glint"))
        .current_dir(root)
        .env_remove("GLINT_TASK")
        .env("GLINT_DATA_DIR", root.join("data"))
        .env("GLINT_AGENT", "codex")
        .env("GLINT_ROLE", "builder")
        .arg("task")
        .args(args)
        .output_alone()
        .unwrap()
}
fn setup() -> std::path::PathBuf {
    let root = glint_platform::temp::run_dir("task-cli").join(".glint");
    let dir = root.join("tasks/001-task");
    fs::create_dir_all(&dir).unwrap();
    glint_tasks::json::create(&dir, 1, "---\nstage: plan\n---\n# A task", None).unwrap();
    let tree = root.join("worktrees/001-task/sub");
    fs::create_dir_all(&tree).unwrap();
    tree
}
/// An agent in a task's worktree finds its task, wherever the project keeps them.
#[test]
fn finds_the_task_from_its_worktree() {
    let tree = setup();
    let glint = tree.parent().unwrap().parent().unwrap().parent().unwrap();
    let project = glint.parent().unwrap();
    let finds = |place: &str| {
        let out = run(&tree, &["show"]);
        assert!(out.status.success(), "{place}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("A task"));
    };
    finds(".glint/tasks");
    fs::rename(glint.join("tasks"), project.join("tasks")).unwrap();
    finds("tasks");
    fs::create_dir_all(project.join("work")).unwrap();
    fs::rename(project.join("tasks"), project.join("work/backlog")).unwrap();
    fs::write(
        glint.join("settings.json"),
        r#"{"glint.work.folder":"work/backlog"}"#,
    )
    .unwrap();
    finds("work/backlog");
}

#[test]
fn status_is_checked_and_logged() {
    let tree = setup();
    let path = tree.join("../../../tasks/001-task/task.json");
    for stage in glint_tasks::Stage::ALL {
        let out = run(&tree, &["status", stage.as_str()]);
        assert!(out.status.success());
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["stage"], stage.as_str());
        assert_eq!(v["activity"]["events"][0]["actor"], "codex builder");
    }
    let old = fs::read(&path).unwrap();
    assert_eq!(run(&tree, &["status", "reveiw"]).status.code(), Some(2));
    assert_eq!(old, fs::read(path).unwrap());
}

#[test]
fn links_a_versioned_spec_from_the_planner_worktree() {
    let tree = setup();
    let dir = tree.join("../../../tasks/001-task");
    let spec = "docs/specs/120-example.md";
    let path = tree.parent().unwrap().join(spec);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "# Plan").unwrap();
    fs::write(dir.join("spec.md"), "old").unwrap();
    let out = run(&tree, &["spec", spec]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(run(&tree, &["ready"]).status.success());
    let doc = glint_tasks::json::read(&dir).unwrap();
    assert_eq!(doc["docs"]["spec"], "../../../docs/specs/120-example.md");
    assert_eq!(doc["activity"]["events"][0]["actor"], "codex builder");
    for bad in [
        "../other.md",
        "docs/specs/missing.md",
        "/outside.md",
        "task.json",
    ] {
        assert_eq!(run(&tree, &["spec", bad]).status.code(), Some(2));
        assert_eq!(glint_tasks::json::read(&dir).unwrap(), doc);
    }
}

/// While a loop's check decides, no command moves the task to Review, and the agent can say that
/// only the person can help.
#[test]
fn a_round_cannot_move_its_task() {
    let tree = setup();
    let dir = tree.join("../../../tasks/001-task");
    glint_tasks::json::update(&dir, |v| {
        v["stage"] = "in-progress".into();
        Ok(())
    })
    .unwrap();
    glint_tasks::loop_file::start(&dir, "make check", 20).unwrap();
    glint_tasks::loop_file::begin(&dir, "make check", None).unwrap();
    for stage in ["review", "done"] {
        let out = run(&tree, &["status", stage]);
        assert!(!out.status.success(), "{stage}");
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(
            said.contains("The loop's check decides when this is done."),
            "{said}"
        );
        assert_eq!(
            glint_tasks::json::read(&dir).unwrap()["stage"],
            "in-progress"
        );
    }
    assert!(!run(&tree, &["blocked"]).status.success(), "it says why");
    assert!(run(&tree, &["blocked", "No key"]).status.success());
    let doc = glint_tasks::json::read(&dir).unwrap();
    assert_eq!(doc["loop"]["state"], "stopped");
    assert_eq!(doc["loop"]["why"]["words"], "No key");
    let shown = run(&tree, &["show"]);
    assert!(String::from_utf8_lossy(&shown.stdout).contains("make check"));
}

/// `Glint task` for an agent on Windows. A released Glint has no console, and PowerShell goes on
/// without waiting for such a program: `glint-task` beside it answers there. Each shell an agent may
/// use waits for it, reads what it says and has its exit code.
#[test]
fn every_shell_waits_for_the_task_program() {
    let tree = setup();
    let dir = fs::canonicalize(tree.join("../../../tasks/001-task")).unwrap();
    let program = env!("CARGO_BIN_EXE_glint-task");
    let windows = glint_platform::Platform::native() == glint_platform::Platform::Windows;
    let powershell = r#"& "$env:GLINT" task show; "after $LASTEXITCODE"; & "$env:GLINT" task status nowhere; "after $LASTEXITCODE""#;
    let posix =
        r#""$GLINT" task show; echo "after $?"; "$GLINT" task status nowhere; echo "after $?""#;
    let shells: &[(&str, &[&str])] = if windows {
        &[
            ("powershell", &["-NoProfile", "-Command", powershell]),
            ("pwsh", &["-NoProfile", "-Command", powershell]),
            (
                "cmd",
                &[
                    "/v:on",
                    "/c",
                    "%GLINT% task show & echo after !errorlevel! & %GLINT% task status nowhere & echo after !errorlevel!",
                ],
            ),
            (r"C:\Program Files\Git\bin\bash.exe", &["-c", posix]),
        ]
    } else {
        &[("sh", &["-c", posix])]
    };
    for (shell, args) in shells {
        let out = command(shell)
            .args(*args)
            .current_dir(&tree)
            .env("GLINT", program)
            .env("GLINT_TASK", &dir)
            .env("GLINT_DATA_DIR", tree.join("data"))
            .output_alone()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        let lines = said.lines().map(str::trim).collect::<Vec<_>>();
        assert!(lines[0].contains("A task"), "{shell}: {out:?}");
        assert_eq!(lines[1..], ["after 0", "after 2"], "{shell}: {out:?}");
    }
}

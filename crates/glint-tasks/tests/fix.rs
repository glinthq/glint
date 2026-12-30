//! The record of a failed step and what the fixer is told.

use glint_tasks::fix::{self, Brief, Failure, Step};
use glint_tasks::{Change, format::FieldValue, json};
use serde_json::json;

fn clone_failure() -> Failure {
    Failure::new(
        Step::Clone,
        "home-pc",
        "D:\\",
        "git clone -- git@github.com:example/app.git D:\\app",
        "Host key verification failed.\nfatal: Could not read from remote repository.\n",
        Some(128),
    )
    .named("Home PC")
}

/// The record of a failure keeps every field through `task.json`, and what an earlier Glint wrote
/// is still read.
#[test]
fn a_failure_reads_back_from_task_json() {
    let failure = Failure {
        at: "2026-12-18T10:00:00+00:00".into(),
        ..clone_failure()
    };
    assert_eq!(
        failure.to_value(),
        json!({
            "step": "clone",
            "machine": "home-pc",
            "machine_name": "Home PC",
            "folder": "D:\\",
            "command": "git clone -- git@github.com:example/app.git D:\\app",
            "output": "Host key verification failed.\nfatal: Could not read from remote repository.",
            "exit": 128,
            "at": "2026-12-18T10:00:00+00:00",
            "rounds": 0,
        })
    );
    assert_eq!(Failure::from_value(&failure.to_value()), Some(failure));

    let ids = [
        "clone",
        "worktree",
        "task-files",
        "setup",
        "agent-start",
        "gate",
        "push",
        "merge",
        "move",
        "unknown",
    ];
    assert_eq!(Step::ALL.map(Step::id), ids);
    for step in Step::ALL {
        assert_eq!(serde_json::to_value(step).unwrap(), json!(step.id()));
        assert_eq!(Step::parse(step.id()), Some(step));
    }

    // An earlier Glint wrote a failure as a sentence.
    let failure = Failure::from_value(&json!("Could not make the worktree: x")).unwrap();
    assert_eq!(failure.step, Step::Unknown);
    assert_eq!(failure.summary(), "Could not make the worktree: x");
    assert_eq!(Failure::from_value(&serde_json::Value::Null), None);
}

/// A long output is kept from its end, the panel shows its last ten lines, and the card's line
/// names the step, the machine and the first line that says why.
#[test]
fn a_failure_shows_its_reason_and_its_end() {
    let setup = |output: &str| Failure::new(Step::Setup, "local", "/work", "make", output, Some(1));
    let long: String = (1..=500).map(|n| format!("line {n}\n")).collect();
    let failure = setup(&long);
    let lines: Vec<&str> = failure.output.lines().collect();
    assert_eq!(
        (lines.len(), lines[0], lines[199]),
        (200, "line 301", "line 500")
    );
    let (before, shown) = failure.shown_output();
    assert_eq!((before, shown.lines().count()), (190, 10));
    assert!(shown.starts_with("line 491"), "{shown}");

    assert_eq!(
        clone_failure().summary(),
        "clone on Home PC: Host key verification failed."
    );
    // What a program printed before it stopped is not why it stopped.
    let noisy = "debug1: reading settings\nadded 3 packages\nnpm ERR! code ENOENT\n";
    assert_eq!(setup(noisy).first_line(), "npm ERR! code ENOENT");
    assert_eq!(setup("one\ntwo\n").first_line(), "two");
}

/// A step that was about to make its folder runs its fixer in the nearest one that exists.
#[test]
fn the_nearest_folder_is_found() {
    let root = glint_platform::temp::run_dir("glint-tasks-fix-nearest");
    std::fs::create_dir_all(root.join("a")).unwrap();
    let missing = root.join("a/b/c");
    assert_eq!(
        fix::nearest_folder(&missing),
        Some(root.join("a").as_path())
    );
}

/// The prompt holds everything about the failure, and the rules of its repair.
#[test]
fn the_prompt_has_everything() {
    let failure = clone_failure();
    let text = fix::prompt(&Brief {
        failure: &failure,
        system: "Windows, PowerShell",
        number: 100,
        title: "Task state in JSON",
        lessons: "docs/harness/LESSONS.md",
        can_retry: true,
    });
    for part in [
        "Step: clone",
        "Machine: Home PC (Windows, PowerShell)",
        "Folder: D:\\",
        "Command: git clone -- git@github.com:example/app.git D:\\app",
        "Exit code: 128",
        "Host key verification failed.",
        "docs/harness/LESSONS.md",
        "task retry",
        "100",
        "not the task's code",
        "running the command again",
        "Never change the task's stage, never push",
    ] {
        assert!(text.contains(part), "the prompt misses {part:?}:\n{text}");
    }
    let without = fix::prompt(&Brief {
        failure: &failure,
        system: "Linux, sh",
        number: 100,
        title: "T",
        lessons: "",
        can_retry: false,
    });
    assert!(!without.contains("task retry"));
    assert!(without.contains("Retry"));
}

/// A failed step is kept until its retry, and a retry needs one. Only a failed take turns Autostart
/// off, and a fixer moves no task.
#[test]
fn a_failed_step_is_kept_until_its_retry() {
    let dir = glint_platform::temp::run_dir("glint-tasks-fix-retry").join("001-x");
    std::fs::create_dir_all(&dir).unwrap();
    json::create(
        &dir,
        1,
        "---\nstage: review\nautostart: true\n---\n# X",
        None,
    )
    .unwrap();
    let fixer = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        json::command(&dir, &args, "claude fixer")
    };
    let read = || json::read(&dir).unwrap();
    let fail = |failure: &Failure| {
        json::change(&dir, &Change::StepFailed(Box::new(failure.clone()))).unwrap();
        assert_eq!(
            Failure::from_value(&read()["run"]["failed"]).as_ref(),
            Some(failure)
        );
    };
    fixer(&["retry"]).unwrap_err();

    let push = Failure::new(
        Step::Push,
        "local",
        "/work/x",
        "git push -q -u origin glint/001-x",
        "fatal: unable to access remote",
        Some(128),
    );
    fail(&push);
    assert_eq!(read()["autostart"], true);
    fail(&clone_failure());
    assert_eq!(read()["autostart"], false);

    fixer(&["status", "done"]).unwrap_err();
    fixer(&["retry"]).unwrap();
    let v = read();
    assert_eq!(v["stage"], "review");
    assert_eq!(v["run"]["retry"], true);
    let events = v["activity"]["events"].as_array().unwrap();
    let said: Vec<_> = events
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["actor"].as_str().unwrap()))
        .collect();
    assert_eq!(
        said,
        [
            ("failed", "Glint"),
            ("failed", "Glint"),
            ("retry", "claude fixer")
        ]
    );
    json::change(&dir, &Change::Retried).unwrap();
    let v = read();
    assert!(v["run"]["failed"].is_null() && v["run"]["retry"].is_null());

    // Autostart turned on or off by the person forgets the failure too, and moves nothing.
    for (on, stopped) in [(true, false), (false, true)] {
        fail(&clone_failure());
        let autostart = Change::Field("autostart".into(), FieldValue::Bool(on));
        json::change(&dir, &autostart).unwrap();
        let v = read();
        assert!(v["run"]["failed"].is_null(), "{on}");
        assert_eq!(v["run"]["stopped"], stopped, "{on}");
        assert_eq!(v["stage"], "review", "{on}");
    }
}

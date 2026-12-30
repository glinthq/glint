//! A run made from a template, and the template's `## Runs`.

use crate::common;

use common::{init, task, temp};
use glint_tasks::format::{SectionKind, Stage, TaskFile};
use glint_tasks::json::convert_project;
use glint_tasks::runs::{
    GATE_OUTPUT_LIMIT, Made, RunLine, add_run_line, last_due, make_run, nothing_changed_line,
    run_line, runs_lines, set_run_line, write_run,
};
use glint_tasks::schedule::{FixedZone, parse_local};
use glint_tasks::{Config, Index, Links};

const TEMPLATE: &str = "---
stage: plan
ready: true
every: day 09:00
gate: scripts/outdated.sh
paused: false
planner: claude
builder: codex@work
reviewer: claude@home
owns: [Cargo.lock]
after: [050]
spec: docs/specs/079-scheduled-tasks.md
branch: glint/105-nightly-deps
created: 2026-12-01
team: deps
autostart: false
---
# Nightly deps

Update what `cargo outdated` lists, one crate per commit.

## Decisions

- Pin exact versions.

## Runs

- 2026-12-15 09:00: run 110
";

/// A run has the dated title, the description with the gate's output, every carried key, `from`,
/// `stage: in-progress`, `autostart: true`, and no schedule keys.
#[test]
fn a_run_copies_the_template() {
    let text = make_run(TEMPLATE, 105, Some("serde 1.0.1 -> 1.0.2\n"), "2026-12-17");
    let run = TaskFile::parse(&text);
    assert!(run.problems.is_empty(), "{:?}\n{text}", run.problems);
    assert_eq!(run.title.as_deref(), Some("Nightly deps — 2026-12-17"));
    assert!(
        run.description
            .starts_with("Update what `cargo outdated` lists, one crate per commit."),
        "{text}"
    );
    let gate = run
        .sections
        .iter()
        .find(|s| s.heading == "Gate output")
        .expect("## Gate output");
    assert!(gate.body.contains("serde 1.0.1 -> 1.0.2"), "{text}");
    let f = &run.fields;
    assert_eq!(f.from, Some(105));
    assert_eq!(f.stage, Stage::InProgress);
    assert!(f.autostart);
    assert_eq!(f.created.as_deref(), Some("2026-12-17"));
    // Carried over.
    assert_eq!(f.planner.as_deref(), Some("claude"));
    assert_eq!(f.builder.as_deref(), Some("codex@work"));
    assert_eq!(f.reviewer.as_deref(), Some("claude@home"));
    assert_eq!(f.owns, ["Cargo.lock"]);
    assert_eq!(f.after, [50]);
    assert_eq!(f.spec.as_deref(), Some("docs/specs/079-scheduled-tasks.md"));
    assert!(f.other.iter().any(|(k, v)| k == "team" && v == "deps"));
    // Left out.
    assert_eq!(f.every, None);
    assert_eq!(f.gate, None);
    assert!(!f.paused);
    assert!(!f.ready);
    assert_eq!(f.branch, None);
    for key in ["every:", "gate:", "paused:", "ready:", "branch:"] {
        assert!(!text.contains(key), "{key} in\n{text}");
    }
    // The template's sections are not carried; the three are there, empty.
    assert!(run.decisions.is_empty() && run.pain_points.is_empty());
    assert!(!run.sections.iter().any(|s| s.heading == "Runs"), "{text}");
    for kind in SectionKind::ALL {
        assert!(text.contains(&format!("## {}", kind.heading())));
    }

    // Without output: no section. With too much: cut, and the cut said.
    let quiet = make_run(TEMPLATE, 105, Some("  \n"), "2026-12-17");
    assert!(!quiet.contains("## Gate output"));
    let long = "x".repeat(GATE_OUTPUT_LIMIT + 10);
    let cut = make_run(TEMPLATE, 105, Some(&long), "2026-12-17");
    assert!(cut.contains(&"x".repeat(GATE_OUTPUT_LIMIT)));
    assert!(!cut.contains(&"x".repeat(GATE_OUTPUT_LIMIT + 1)));
    assert!(cut.contains("cut at 4000 characters"), "{cut}");
}

/// The run gets the next number and a folder named after the template, and keeps what the template
/// says of who does the work, where and by which spec, in the template's format.
#[test]
fn a_run_takes_the_next_number() {
    let versioned = "spec: docs/specs/079-scheduled-tasks.md\n";
    // The template's format, its `spec:` line, and the run's own link.
    for (json, spec, link) in [
        (false, versioned, "docs/specs/079-scheduled-tasks.md"),
        (true, versioned, "../../docs/specs/079-scheduled-tasks.md"),
        // Without a link a task's spec is the `spec.md` in its folder.
        (false, "", "tasks/105-nightly-deps/spec.md"),
        (true, "", "../105-nightly-deps/spec.md"),
    ] {
        let root = temp("run-number");
        init(&root);
        let text = TEMPLATE.replace(versioned, spec);
        let template = task(&root, "105-nightly-deps", &text);
        let earlier = "---\nfrom: 105\nstage: done\n---\n# Old\n";
        task(&root, "110-nightly-deps", earlier);
        if spec.is_empty() {
            std::fs::write(template.join("spec.md"), "# How").expect("the spec");
        }
        if json {
            let links = Links::at(root.join("links.json"));
            convert_project(&root, &Config::legacy(), &links).expect("task.json files");
            if spec.is_empty() {
                // The planner wrote it after the task was made, and named it nowhere.
                glint_tasks::json::update(&template, |task| {
                    task["docs"]["spec"] = serde_json::Value::Null;
                    Ok(())
                })
                .expect("the template");
            }
        }
        let config = Config::legacy();
        let from = (105, "105-nightly-deps");
        let (number, name) =
            write_run(&root, &config, from, &text, None, "2026-12-17").expect("the run");
        assert_eq!((number, &*name), (111, "111-nightly-deps"));

        let index = Index::load(&root, config).expect("the index");
        let run = index.with_number(111).next().expect("listed");
        assert_eq!(run.title, "Nightly deps — 2026-12-17", "{link}");
        assert_eq!(run.file.document.is_some(), json);
        let f = &run.file.fields;
        assert_eq!((f.stage, f.from), (Stage::InProgress, Some(105)));
        assert_eq!(f.planner.as_deref(), Some("claude"));
        assert_eq!(f.builder.as_deref(), Some("codex@work"));
        assert_eq!(f.reviewer.as_deref(), Some("claude@home"));
        assert_eq!(
            (&*f.owns, &*f.after),
            (&["Cargo.lock".to_owned()][..], &[50][..])
        );
        assert_eq!(f.spec.as_deref(), Some(link));
        assert_eq!((f.every.as_deref(), f.gate.as_deref()), (None, None));
        // A key of somebody else's, and nothing of the template's own work.
        if json {
            let folder = root.join("tasks").join(&name);
            let written = glint_tasks::json::read(&folder).expect("the run");
            assert_eq!(written["team"], "deps");
            assert_eq!(written["branch"], serde_json::Value::Null);
        }
    }
}

/// `## Runs` lines are read and written, and a run's line is replaced.
#[test]
fn runs_lines_round_trip() {
    let file = TaskFile::parse(TEMPLATE);
    assert!(file.fields.is_template());
    assert_eq!(file.fields.shown_stage(), Stage::Inbox);
    let lines = runs_lines(&file);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].when, "2026-12-15 09:00");
    assert_eq!(lines[0].run, Some(110));

    let text = add_run_line(
        TEMPLATE,
        &run_line("2026-12-17 09:00", 112, Made::CaughtUp(3)),
    );
    let text = add_run_line(&text, &run_line("2026-12-17 14:37", 113, Made::ByHand));
    let lines = runs_lines(&TaskFile::parse(&text));
    assert_eq!(
        lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        [
            "2026-12-15 09:00: run 110",
            "2026-12-17 09:00: run 112 (caught up, 3 missed)",
            "2026-12-17 14:37: run 113 (by hand)",
        ]
    );
    assert!(lines[2].by_hand);
    // Nothing else changed.
    assert!(text.starts_with(&TEMPLATE[..TEMPLATE.find("## Runs").expect("runs")]));

    let closed = nothing_changed_line(&lines[1], Some("Nothing was outdated.\nmore"));
    let text = set_run_line(&text, 112, &closed);
    let lines = runs_lines(&TaskFile::parse(&text));
    assert_eq!(
        lines[1].text,
        "2026-12-17 09:00: run 112 (caught up, 3 missed), nothing changed: Nothing was outdated."
    );
    assert!(lines[1].nothing_changed);
    assert_eq!(lines.len(), 3);

    // A file without the section gets one at its end; CRLF stays CRLF.
    let bare = "---\r\nevery: 30m\r\n---\r\n# T\r\n\r\n## Decisions\r\n";
    let added = add_run_line(bare, "2026-12-17 09:00: run 007");
    assert!(
        added.ends_with("## Decisions\r\n\r\n## Runs\r\n\r\n- 2026-12-17 09:00: run 007\r\n"),
        "{added:?}"
    );
    assert_eq!(runs_lines(&TaskFile::parse(&added))[0].run, Some(7));
    assert_eq!(RunLine::parse("not a time"), None);
}

/// The last due time is the later of the last line made on time and the time this machine keeps.
#[test]
fn last_due_time() {
    let zone = FixedZone(3_600);
    let at = |text: &str| parse_local(text, &zone).expect("a time");
    let lines = runs_lines(&TaskFile::parse(&add_run_line(
        TEMPLATE,
        "2026-12-16 18:00: run 111 (by hand)",
    )));
    // A line made by hand is no due time.
    assert_eq!(last_due(&lines, None, &zone), Some(at("2026-12-15 09:00")));
    assert_eq!(
        last_due(&lines, Some(at("2026-12-16 09:00")), &zone),
        Some(at("2026-12-16 09:00"))
    );
    assert_eq!(
        last_due(&lines, Some(at("2026-12-14 09:00")), &zone),
        Some(at("2026-12-15 09:00"))
    );
    assert_eq!(last_due(&[], None, &zone), None);
    assert_eq!(last_due(&[], Some(5), &zone), Some(5));
}

/// Exit 0 makes a run with what the gate printed, exit 1 is nothing to do, and anything else fails
/// with a line that says why: another exit, a command that is not there, or a gate that runs too
/// long, which is stopped. The gate knows its template's number.
#[cfg(unix)]
#[test]
fn a_gates_exit_says_what_to_do() {
    use std::time::Duration;

    use glint_platform::timing::HANG_GUARD;
    use glint_tasks::runs::{GateEnd, run_gate};

    let folder = temp("gate");
    let env = std::collections::BTreeMap::new();
    let ends = |gate: &str, timeout| run_gate(gate, &folder, 105, &env, timeout);
    let failed = |why: &str| GateEnd::Failed(why.into());
    #[rustfmt::skip]
    let rows = [
        ("echo \"for $GLINT_TASK\"",   HANG_GUARD, GateEnd::Run("for 105\n".into())),
        ("exit 1",                     HANG_GUARD, GateEnd::NothingToDo),
        ("echo broken >&2; exit 2",    HANG_GUARD, failed("the gate exited with 2: broken")),
        // Not a hang guard: this row is what the limit is for.
        ("sleep 300", Duration::from_secs(1), failed("the gate ran longer than 1 s")),
    ];
    for (gate, timeout, end) in rows {
        assert_eq!(ends(gate, timeout), end, "{gate}");
    }
    let missing = ends("no-such-gate-command-079", HANG_GUARD);
    let GateEnd::Failed(why) = &missing else {
        panic!("{missing:?}");
    };
    assert!(why.starts_with("the gate exited with 127: "), "{why}");
}

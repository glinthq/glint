//! Commands, the host's part: a command reads the active document, edits it, notifies and picks
//! through the app; its own error is its failure and not a stop; a trap is a stop, and the next
//! call starts the extension again.

use crate::common;

use common::{App, Asked};
use glint_extension_host::{CallError, Document, Level, PickItem, Stop, TextEdit};
use serde_json::Value;

#[test]
fn a_command_reads_edits_and_asks() {
    let folders = common::folders("a_command_reads_edits_and_asks", "probe");
    let app = App::new();
    app.open_project(&folders.project);
    let path = folders.project.join("notes.txt");
    std::fs::write(&path, "hello brave world").expect("the document's file");
    app.set_document(Document {
        path: path.clone(),
        language: "plaintext".into(),
        text: "hello brave world".into(),
        selections: vec![(6, 11)],
    });
    *app.notify_answer.lock().expect("lock") = Some(0);
    *app.pick_answer.lock().expect("lock") = Some(1);
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));
    probe
        .run_command("probe.edit", &Value::Null)
        .wait()
        .expect("the command runs");
    assert_eq!(
        app.asked(),
        [
            Asked::ActiveDocument,
            Asked::ApplyEdits(
                path.clone(),
                None,
                vec![TextEdit {
                    start: 6,
                    end: 11,
                    text: "BRAVE".into()
                }]
            ),
            Asked::Notify("3 words in plaintext".into(), vec!["OK".into()]),
            Asked::Pick(
                "Pick one".into(),
                vec![
                    PickItem {
                        label: "first".into(),
                        detail: None
                    },
                    PickItem {
                        label: "second".into(),
                        detail: Some("the other one".into())
                    },
                ]
            ),
            Asked::Open(path, Some(6)),
        ]
    );
    assert!(app.has_line(Level::Info, "notify -> Some(0) pick -> Some(1)"));
}

#[test]
fn its_own_error_is_a_failure_and_a_trap_is_a_stop() {
    let folders = common::folders("its_own_error_is_a_failure", "probe");
    let app = App::new();
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));

    let failed = probe
        .run_command("probe.fail", &Value::Null)
        .wait()
        .expect_err("it fails");
    assert_eq!(failed, CallError::Failed("it failed on purpose".into()));
    assert_eq!(
        failed.sentence("Probe"),
        "The Probe extension failed: it failed on purpose"
    );

    let trapped = probe
        .run_command("probe.trap", &Value::Null)
        .wait()
        .expect_err("it traps");
    assert!(
        matches!(
            trapped,
            CallError::Stopped {
                stop: Stop::Trap { .. },
                off: false
            }
        ),
        "{trapped:?}"
    );
    assert_eq!(
        trapped.sentence("Probe"),
        "The Probe extension stopped: it crashed."
    );
    assert!(
        app.lines()
            .iter()
            .any(|line| line.contains("the probe panicked on purpose")),
        "the panic is in its log: {:?}",
        app.lines()
    );

    let exited = probe
        .run_command("probe.exit", &Value::Null)
        .wait()
        .expect_err("it exits");
    assert!(
        matches!(&exited, CallError::Stopped { stop: Stop::Trap { message }, .. } if message.contains("exited")),
        "{exited:?}"
    );

    // Two stops, one failure: not off, and it starts again.
    assert!(!probe.is_off());
    probe
        .run_command("probe.print", &Value::Null)
        .wait()
        .expect("it starts again on its next call");
}

//! The body of the fuzz target for the journal of a task on another machine: any bytes read as one
//! and made in a task here. `fuzz/` calls it under libFuzzer, and this crate's tests replay the
//! inputs kept in `fuzz/regressions/` through it. A panic or a hang is a finding, and so is a
//! change that no command makes.
//!
//! Built for tests and with the `fuzzing` feature only, never into a release.

use serde_json::json;

/// `guest_journal`: the bytes as a whole journal, made in a task and then once more.
pub fn guest_journal(data: &[u8]) {
    let task = json!({
        "version": 1, "number": 1, "stage": "in-progress", "title": "Task",
        "roles": {"builder": "claude"}, "steps": [{"text": "One", "done": false}],
        "review": [{"text": "A leak", "state": "open"}], "docs": {"notes": "notes.md"},
        "activity": {"events": [], "seen": 0}, "chats": [{"id": "c-1"}], "position": 1.5,
        "run": {}, "away": {"machine": "pc", "guest": "g-1", "applied": 0}, "branch": "glint/001"
    });
    let mut after = task.clone();
    crate::guest::replay_for_fuzzing(&mut after, data);
    if let Err(error) = crate::json::check(&after) {
        panic!("a journal broke the task: {error}");
    }
    let mut again = after.clone();
    crate::guest::replay_for_fuzzing(&mut again, data);
    assert_eq!(again, after, "a journal's entry was made twice");
    // What the commands may change; the rest of the task is the owner's and Glint's.
    for key in [
        "stage", "steps", "review", "docs", "activity", "away", "ready", "reviewed", "run", "done",
    ] {
        after[key] = task[key].clone();
    }
    let mut before = task;
    for key in ["ready", "reviewed", "done"] {
        before[key] = serde_json::Value::Null;
    }
    assert_eq!(after, before, "a journal changed what no command changes");
}

#[cfg(test)]
#[path = "../../../fuzz/replay.rs"]
mod replay;

#[cfg(test)]
mod tests {
    use super::replay;

    #[test]
    fn fuzz_regressions_do_not_panic() {
        replay::replay(
            env!("CARGO_MANIFEST_DIR"),
            "guest_journal",
            super::guest_journal,
        );
    }
}

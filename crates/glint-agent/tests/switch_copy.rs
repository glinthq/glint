//! Copying Claude Code's transcript from one account's folder to another's. A plain file copy on
//! every system, so this runs on Windows too (the stand-in CLI tests in `switch.rs` need a Unix
//! shell).

use std::path::{Path, PathBuf};

use glint_agent::switch::carry_claude;
use glint_agent::{Agent, Profile};

fn profile(id: &str, folder: PathBuf) -> Profile {
    Profile {
        id: id.into(),
        name: format!("Claude · {id}"),
        agent: Agent::Claude,
        folder,
        model: None,
    }
}

/// The transcript goes into the same project's folder under the new account, where `--resume` looks
/// for it. A longer one already there is not replaced; a shorter one (an earlier copy of the same
/// session) is; the old account's is never touched.
#[test]
fn the_old_transcript_stays() {
    let dir = glint_platform::temp::run_dir("glint-agent-switch-copy");
    let place = |account: &str| dir.join(account).join("projects/-work-app/s-1.jsonl");
    let accounts = ["personal", "work"].map(|id| profile(id, dir.join(id)));
    let carry = |session: &str| {
        let [personal, work] = &accounts;
        carry_claude(session, Path::new("/work/app"), Some(personal), Some(work))
    };
    let old = place("personal");
    std::fs::create_dir_all(old.parent().expect("a folder")).expect("the old account's folder");
    std::fs::write(&old, "one\ntwo\n").expect("the old transcript");
    // Nothing to carry: an error, and nothing made under the new account.
    carry("s-2").expect_err("no such session");
    assert!(!dir.join("work").exists());

    for (there, then) in [
        (None, "one\ntwo\n"),
        (Some("one\ntwo\nthree\n"), "one\ntwo\nthree\n"),
        (Some("one\n"), "one\ntwo\n"),
    ] {
        if let Some(there) = there {
            std::fs::write(place("work"), there).expect("what is there already");
        }
        assert_eq!(carry("s-1").expect("carried"), place("work"));
        let read = |account| std::fs::read_to_string(place(account)).expect("a transcript");
        assert_eq!(read("work"), then, "over {there:?}");
        assert_eq!(read("personal"), "one\ntwo\n");
    }
    std::fs::remove_dir_all(dir).expect("a clean end");
}

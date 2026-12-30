//! A live check of tasks on another machine: a real `ssh`, a real PC and the real `claude` there.
//!
//! ```text
//! cargo run -p glint-app --example machines_live -- <machine id> [<project folder>]
//! ```
//!
//! The machine comes from `glint.machines` in the user's settings; the project defaults to
//! the current folder and must have an `origin` the machine can reach. Step by step, as the
//! runner does it, and each step printed:
//!
//! 1. Check: `ssh` reaches the machine, its system, git and the agents' versions there.
//! 2. The project there: cloned from `origin`, or fetched.
//! 3. A worktree there on a throwaway branch `glint/live-check-<time>` from `origin/<base>`.
//! 4. Claude Code there in that worktree, over `ssh`, asked to answer one word; its answer
//!    comes back through the same stream a chat reads.
//! 5. The worktree and the branch there removed.
//!
//! It ends with `PASS` or `FAIL` and why. The full run (plan, build, review, merge) is then
//! the app's: set `glint.work.runOn` to `["<id>", "local"]`, give a task Autostart, and watch
//! it on the board.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use glint_agent::Session;
use glint_agent::remote::Remote;
use glint_agent::thread::EntryKind;
use glint_project::git::remote_machine;
use glint_settings::settings::store::{LayerKind, SettingsStore};

fn fail(why: impl std::fmt::Display) -> ! {
    println!("FAIL: {why}");
    std::process::exit(1);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let id = args.next().unwrap_or_else(|| "pc".into());
    let project = args
        .next()
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();

    let mut store = SettingsStore::new();
    if let Some(paths) = glint_settings::paths::ConfigPaths::user() {
        let report = store.load_file(LayerKind::User, paths.settings());
        if !report.diagnostics.is_empty() {
            println!("note: the user settings have problems; the machine may read wrong");
        }
    }
    let settings = store.settings().glint.clone();
    let Some(machine) = settings.machines.iter().find(|m| m.id == id).cloned() else {
        fail(format!("glint.machines has no machine \"{id}\""));
    };
    let data = glint_settings::paths::data_dir().unwrap_or_else(std::env::temp_dir);
    let ssh = glint_pickers::machines::ssh_program(&settings.ssh_path);
    println!(
        "machine {} ({}), ssh {}",
        machine.shown_name(),
        machine.ssh,
        ssh.display()
    );

    // 1. Check.
    let checked = glint_pickers::machines::check(&machine, &ssh, &data);
    if let Err(why) = &checked.reached {
        fail(format!("ssh did not reach it: {why}"));
    }
    println!(
        "1. reached: {:?}; git {:?}; Claude Code {:?}; Codex {:?}",
        checked.platform, checked.git, checked.claude, checked.codex
    );
    let missing = checked.missing();
    if missing.contains(&"git") || missing.contains(&"Claude Code") {
        fail(format!("missing there: {}", missing.join(", ")));
    }
    let reached = match glint_pickers::machines::reach(&machine, &ssh, &data) {
        Ok(reached) => reached,
        Err(why) => fail(why),
    };

    // 2. The project there.
    let git = glint_project::git::GitOptions::default();
    let Some(url) = glint_pickers::machines::origin_url(&project, &git) else {
        fail(format!("{} has no origin remote", project.display()));
    };
    let remote_git = glint_pickers::machines::git_on(&reached);
    let there = match remote_machine::clone_or_fetch(&remote_git, &machine.folder, &url) {
        Ok(there) => there,
        Err(why) => fail(format!("clone or fetch there: {why}")),
    };
    println!(
        "2. project there: {} ({})",
        there.path,
        if there.cloned { "cloned" } else { "fetched" }
    );

    // 3. A worktree on a throwaway branch.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let branch = format!("glint/live-check-{stamp}");
    let worktree = reached.join(&there.path, &["..", ".glint-worktrees", "live-check"]);
    if let Err(why) =
        remote_machine::worktree_add(&remote_git, &there.path, &worktree, &branch, "origin/HEAD")
    {
        fail(format!("worktree there: {why}"));
    }
    println!("3. worktree there: {worktree} on {branch}");

    // 4. Claude Code there.
    let remote = Remote {
        machine: reached,
        id: machine.id.clone(),
        name: machine.shown_name().to_owned(),
        cwd: worktree.clone(),
        folder: machine.folder.clone(),
        claude: machine.claude_path.clone(),
        codex: machine.codex_path.clone(),
        session: None,
        max: 0,
    };
    let local = std::env::temp_dir().join("glint-machines-live");
    if let Err(why) = std::fs::create_dir_all(&local) {
        fail(format!("a local folder: {why}"));
    }
    let mut session = Session::new(&local, "claude");
    session.set_remote(Some(remote));
    session.send(
        "Reply with the single word PONG and nothing else.",
        &[],
        Instant::now(),
    );
    let deadline = Instant::now() + Duration::from_secs(180);
    let answered = |session: &Session| {
        session
            .thread()
            .entries()
            .iter()
            .any(|entry| matches!(entry.kind, EntryKind::TurnEnd(_)))
    };
    while !answered(&session) && !session.lost_machine() && Instant::now() < deadline {
        session.pump(Instant::now());
        session.send_due(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
    let said: Vec<String> = session
        .thread()
        .entries()
        .iter()
        .filter_map(|entry| match &entry.kind {
            EntryKind::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    let lost = session.lost_machine();
    drop(session);
    println!("4. Claude Code there said: {said:?}");

    // 5. Clean up there, whatever 4 did.
    let removed = remote_machine::worktree_remove(&remote_git, &there.path, &worktree, true);
    let deleted = remote_git.run(&there.path, ["branch", "-D", branch.as_str()]);
    println!(
        "5. cleaned up there: worktree {}, branch {}",
        if removed.is_ok() { "removed" } else { "left" },
        if deleted.is_ok() { "deleted" } else { "left" }
    );

    if lost {
        fail("the connection was lost while Claude Code ran");
    }
    if !said.iter().any(|text| text.contains("PONG")) {
        fail("no PONG came back");
    }
    println!(
        "PASS: {} runs tasks. Now the full run: \"glint.work.runOn\": [\"{id}\", \"local\"], a task with Autostart, plan → build → review → merge on the board.",
        machine.shown_name()
    );
}

//! Every program Glint starts, and the `PATH` it starts with. An app started from Finder
//! or the Dock has a bare `PATH`
//! (`/usr/bin:/bin:/usr/sbin:/sbin`). A person's tool started with it, or a program that
//! starts one (git and its hooks, an agent CLI and its shell), finds no `npm`, `node`, `gh`
//! or anything else from Homebrew or a version manager: a husky hook would say "npm: command
//! not found" from Glint and not from a terminal. So each file that builds or starts a program
//! says here which `PATH` it gets, and a new one fails until its author has said so.
//!
//! What it cannot see: a count is per file, so another start in a file already listed asks
//! only for the number to change (the failure says what to choose); and a helper that
//! builds commands for others (`Repository::command`) is listed once, its callers not.

use crate::common;

use std::collections::BTreeMap;

/// The `PATH` a program gets.
#[derive(Clone, Copy, Debug)]
enum Gets {
    /// The login shell's, as a terminal has it: `glint_lint::login_path`; for git and `gh`
    /// in a trusted folder `GitOptions::path` (`GitOptions::program_path`); for an agent's
    /// CLI `glint_agent::program_path`, in a trusted folder or for none.
    Login,
    /// This process's own, for the reason given. "Gap" opens a known shortfall that waits
    /// for its fix.
    Own(&'static str),
}

/// Each file under `crates/<crate>/src` that builds or starts programs outside its test
/// module (see [`starts`]), how many, and with which `PATH`. A person's tool, or a program
/// that runs one, gets [`Gets::Login`].
const STARTS: &[(&str, usize, Gets)] = &[
    // An agent asked for its past chats, in the folder they were had in: the login shell's
    // PATH in a trusted folder, Glint's own otherwise.
    ("crates/glint-agent/src/acp/history.rs", 3, Gets::Login),
    // An agent CLI's sign-in and its status, for no folder; one more is `ssh` to sign in on another
    // machine, whose CLI gets that machine's PATH.
    ("crates/glint-agent/src/auth.rs", 9, Gets::Login),
    // An agent CLI on another machine, started through `ssh`.
    (
        "crates/glint-agent/src/remote.rs",
        1,
        Gets::Own(
            "the system's `ssh` (or `glint.sshPath`), to another machine: what runs \
             there gets that machine's own PATH",
        ),
    ),
    // A copy's folder on another machine, through the link.
    (
        "crates/glint-pickers/src/machines/copies.rs",
        1,
        Gets::Own(
            "another machine's Glint, through the link: it runs there with that machine's PATH",
        ),
    ),
    // A program's own installer on another machine, through the link.
    (
        "crates/glint-pickers/src/machine_setup.rs",
        3,
        Gets::Own(
            "another machine's Glint, through the link: it runs there with that machine's PATH",
        ),
    ),
    // `git merge-file`, for a document changed on two machines.
    ("crates/glint-tasks/src/guest.rs", 1, Gets::Login),
    // Git, the task file and Check on another machine, through `ssh`.
    (
        "crates/glint-pickers/src/machines.rs",
        4,
        Gets::Own(
            "the system's `ssh` (or `glint.sshPath`), to another machine: what runs \
             there gets that machine's own PATH",
        ),
    ),
    (
        "crates/glint-platform/src/remote.rs",
        6,
        Gets::Own(
            "the system's `ssh` (or `glint.sshPath`), to another machine: what runs \
             there gets that machine's own PATH",
        ),
    ),
    (
        "crates/glint-project/src/git/remote_machine.rs",
        2,
        Gets::Own(
            "the system's `ssh` (or `glint.sshPath`), to another machine: what runs \
             there gets that machine's own PATH",
        ),
    ),
    // `cargo`, which builds an extension's code.
    (
        "crates/glint-extensions/src/store/compile.rs",
        1,
        Gets::Own(
            "glint-store is a command-line tool, run from a terminal or in CI: its `cargo` keeps \
             the PATH it was run with",
        ),
    ),
    // `tailscale status --json`, to find a paired Glint among the Tailscale peers.
    (
        "crates/glint-link/src/find.rs",
        2,
        Gets::Own(
            "Tailscale's own command line, on the PATH or where its app installs it: a system \
             program, not a person's tool",
        ),
    ),
    // A paired Glint's program on this computer: the PATH the app gives the host
    // (`HostConfig::path`), the login shell's, as a terminal has it. `program.rs` starts it.
    ("crates/glint-link/src/host.rs", 1, Gets::Login),
    // A program that `host.rs` or `sessions.rs` built, with the PATH it has from there.
    ("crates/glint-link/src/program.rs", 1, Gets::Login),
    // A session the host runs for a paired Glint: the agent's CLI, with the PATH the Mac's chat
    // asked for (the login shell's), as `host.rs` runs one.
    ("crates/glint-link/src/sessions.rs", 1, Gets::Login),
    // How busy and how idle this computer is: `sysctl`, `vm_stat` and `ioreg` on macOS, `loginctl`
    // on Linux.
    (
        "crates/glint-platform/src/load.rs",
        1,
        Gets::Own(
            "the system's own sysctl, vm_stat, ioreg or loginctl, reading load and idle: no person's tool.",
        ),
    ),
    // The app's side of the link: `scutil` for the computer's name, Glint's own program started as
    // the host when Glint closes, and PowerShell, which reads the PATH that Windows gives a new
    // terminal.
    (
        "crates/glint-base/src/link.rs",
        6,
        Gets::Own(
            "macOS' own scutil, Windows' own PowerShell and Glint's own program: no person's tool.",
        ),
    ),
    // The sign-in item of "Keep running after Glint is closed".
    (
        "crates/glint-platform/src/login_item.rs",
        2,
        Gets::Own("Windows' own reg.exe, writing the sign-in item: a system program."),
    ),
    // Codex asked for its past chats, as an ACP agent is. A worktree chat's snapshots of its files,
    // taken before each message and put back by going back to one: git with the chat's own
    // `GitOptions`, so the login shell's PATH in a trusted folder; in an untrusted one its filters
    // do not run.
    ("crates/glint-agent/src/checkpoint.rs", 4, Gets::Login),
    ("crates/glint-agent/src/codex/history.rs", 2, Gets::Login),
    (
        "crates/glint-agent/src/fake.rs",
        8,
        Gets::Own(
            "The tests' stand-in agents: /bin/sh, /bin/kill and the script itself, by their full paths.",
        ),
    ),
    (
        "crates/glint-agent/src/test_chat.rs",
        2,
        Gets::Own("The tests' look at what is still running: `pgrep`, a system program."),
    ),
    // An agent chat's CLI (Claude Code, Codex's server, an ACP agent): the login shell's
    // PATH in a trusted folder, Glint's own otherwise.
    ("crates/glint-agent/src/process.rs", 2, Gets::Login),
    (
        "crates/glint-agent/src/usage.rs",
        2,
        Gets::Own("macOS's own security, asked for Claude Code's sign-in: a system program."),
    ),
    // A commit message's agent CLI or the person's own command line through the system's shell: the
    // login shell's PATH in a trusted folder; nothing runs in an untrusted one.
    ("crates/glint-agent/src/one_shot.rs", 3, Gets::Login),
    // A worktree's setup and cleanup commands: the login shell's PATH in a trusted folder; an
    // untrusted folder runs none.
    ("crates/glint-agent/src/worktree_setup.rs", 2, Gets::Login),
    // The program that holds idle sleep back while an agent works: `caffeinate` and
    // `systemd-inhibit` are the system's own, in its folders, not a person's tool.
    (
        "crates/glint-app/src/awake.rs",
        2,
        Gets::Own("a system program that holds sleep back, found where the system keeps it"),
    ),
    (
        "crates/glint-previews/src/store.rs",
        1,
        Gets::Own("this program itself, once for each pack: it starts no other."),
    ),
    (
        "crates/glint-shot/src/demo.rs",
        4,
        Gets::Own(
            "The screenshot tool, run from a terminal by a developer: sips, git and ffmpeg \
             come from that terminal's PATH.",
        ),
    ),
    (
        "crates/glint-shot/src/scenes/file_views.rs",
        2,
        Gets::Own(
            "The screenshot tool, run from a terminal by a developer: mkfifo, whose pipe holds an \
             extension at \"Preparing\".",
        ),
    ),
    (
        "crates/glint-shot/src/scenes/files.rs",
        4,
        Gets::Own(
            "The screenshot tool, run from a terminal by a developer: sips, git and ffmpeg \
             come from that terminal's PATH.",
        ),
    ),
    (
        "crates/glint-pickers/src/terminal_profiles.rs",
        2,
        Gets::Own("Windows' own reg.exe, asked where Git for Windows is: a system program."),
    ),
    // Init Repository: the login shell's PATH in a trusted folder, Glint's own otherwise.
    (
        "crates/glint-app/src/workspace/integration.rs",
        2,
        Gets::Login,
    ),
    ("crates/glint-github/src/token.rs", 2, Gets::Login),
    (
        "crates/glint-lint/src/env.rs",
        2,
        Gets::Own("The login shell itself, asked for its PATH: its profile sets that PATH."),
    ),
    ("crates/glint-lint/src/process.rs", 2, Gets::Login),
    // The language server's command is built in manager.rs with the login shell's PATH and
    // started here.
    ("crates/glint-lsp/src/client.rs", 1, Gets::Login),
    ("crates/glint-lsp/src/manager.rs", 1, Gets::Login),
    (
        "crates/glint-platform/src/lib.rs",
        1,
        Gets::Own(
            "Windows' own cmd.exe for mklink /J, which links a worktree's shared folder: \
             a system program.",
        ),
    ),
    (
        "crates/glint-platform/src/process.rs",
        6,
        Gets::Own(
            "The Spawn trait itself, whose callers choose the PATH; Windows' own \
             taskkill.exe, which ends a process tree; and the system's own kill, which \
             signals a dev server's process group.",
        ),
    ),
    (
        "crates/glint-project/src/fs_ops.rs",
        2,
        Gets::Own("macOS's own /usr/bin/trash, by its full path: a system program."),
    ),
    // `git blame` of the editor's text, with the repository's options.
    ("crates/glint-project/src/git/blame.rs", 1, Gets::Login),
    // `git cat-file`, with the repository's options.
    ("crates/glint-project/src/git/cat_file.rs", 1, Gets::Login),
    // `git clone`, with the person's PATH: their credential helpers (`gh`) answer.
    ("crates/glint-project/src/git/clone.rs", 2, Gets::Login),
    // Every other git for a folder; an untrusted one keeps this process's PATH.
    ("crates/glint-project/src/git.rs", 7, Gets::Login),
    (
        "crates/glint-project/src/test_support.rs",
        3,
        Gets::Own("The tests' own git, isolated from the person's configuration."),
    ),
    // Task folders on branches: one `git cat-file --batch` with the repository's `GitOptions`, so
    // the login shell's PATH in a trusted folder.
    ("crates/glint-tasks/src/git.rs", 1, Gets::Login),
    // A template's gate script and a loop's check, through the system shell: the caller puts the
    // login shell's PATH in its environment, unless the terminal's settings set one. `shell.rs`
    // stops what they started.
    ("crates/glint-tasks/src/loop_check.rs", 1, Gets::Login),
    ("crates/glint-tasks/src/runs.rs", 1, Gets::Login),
    ("crates/glint-tasks/src/shell.rs", 1, Gets::Login),
    // `gh pr view` for the branch's pull request: the repository's program PATH, the login
    // shell's in a trusted folder.
    ("crates/glint-agent-ui/src/changes.rs", 2, Gets::Login),
    (
        "crates/glint-tools/src/test_support.rs",
        4,
        Gets::Own(
            "The tests' and the gallery's own git, isolated from the person's configuration.",
        ),
    ),
];

#[test]
fn every_program_start_says_which_path_it_gets() {
    let root = common::repository_root();
    let mut found = BTreeMap::new();
    for file in common::rust_files(&root.join("crates")) {
        let Ok(relative) = file.strip_prefix(&root) else {
            continue;
        };
        let parts: Vec<String> = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        // `crates/<crate>/src/…`: tests, examples and benches are not the app.
        if parts.len() < 4 || parts[2] != "src" {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let count = starts(&text);
        if count > 0 {
            found.insert(parts.join("/"), count);
        }
    }
    let listed: BTreeMap<&str, (usize, Gets)> = STARTS
        .iter()
        .map(|(file, count, gets)| (*file, (*count, *gets)))
        .collect();
    let mut wrong = Vec::new();
    for (file, count) in &found {
        match listed.get(file.as_str()) {
            Some((n, _)) if n == count => {}
            Some((n, gets)) => {
                wrong.push(format!(
                    "{file}: {count} builds and starts, {n} listed as {gets:?}"
                ));
            }
            None => wrong.push(format!("{file}: {count} builds and starts, not listed")),
        }
    }
    for (file, (n, gets)) in &listed {
        if !found.contains_key(*file) {
            wrong.push(format!("{file}: listed with {n}, builds or starts none"));
        }
        // A program that keeps this process's `PATH` says why, so the choice was made on purpose.
        if let Gets::Own(why) = gets
            && why.split_whitespace().count() < 5
        {
            wrong.push(format!("{file}: keeps this process's PATH, say why"));
        }
    }
    assert!(
        wrong.is_empty(),
        "programs built or started without saying which PATH they get. A person's tool, \
         or a program that runs one (git, an agent CLI), gets the login shell's: \
         glint_lint::login_path, GitOptions::program_path for git and gh, \
         glint_agent::program_path for an agent CLI. Then list the file, or its \
         new count, in crates/glint-platform/tests/program_path.rs with what it gets:\n{}",
        wrong.join("\n")
    );
}

/// How many programs `text` builds and starts: commands built (`glint_platform::command`,
/// `Command::new`), where a `PATH` is chosen, and calls of the `Spawn` methods (clippy
/// forbids `Command::spawn`, `output` and `status`), so that a command built here and
/// started by a helper elsewhere counts too. Comment lines and the test module at the end
/// are left out.
fn starts(text: &str) -> usize {
    let code = test_module_start(text).map_or(text, |at| &text[..at]);
    code.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .map(|line| {
            [
                "glint_platform::command(",
                "Command::new(",
                "spawn_alone(",
                "output_alone(",
                "status_alone(",
            ]
            .iter()
            .flat_map(|call| line.match_indices(call))
            .filter(|(at, _)| {
                let before = &line[..*at];
                // A name that only ends so (`ShellCommand::new`) is another call, and the
                // trait's own definitions are no calls.
                !before
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
                    && !before.trim_end().ends_with("fn")
            })
            .count()
        })
        .sum()
}

/// Where the file's test module starts: `#[cfg(test)]`, then `mod <name> {` on the next
/// line.
fn test_module_start(text: &str) -> Option<usize> {
    let mut offset = 0;
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        if line.trim() == "#[cfg(test)]"
            && lines.peek().is_some_and(|next| {
                let next = next.trim();
                next.starts_with("mod ") && next.ends_with('{')
            })
        {
            return Some(offset);
        }
        offset += line.len();
    }
    None
}

/// On Windows an agent's `Glint task` is the console program beside Glint, when it is there.
#[test]
fn the_task_program_is_the_one_with_a_console() {
    use glint_platform::process::{TASK_PROGRAM, task_program_beside};
    let dir = glint_platform::temp::run_dir("task-program");
    std::fs::create_dir_all(&dir).unwrap();
    let glint = dir.join("Glint.exe");
    let console = dir.join(TASK_PROGRAM);
    let beside = |platform| task_program_beside(&glint, platform);
    assert_eq!(beside(glint_platform::Platform::Windows), glint);
    std::fs::write(&console, "").unwrap();
    assert_eq!(beside(glint_platform::Platform::Windows), console);
    assert_eq!(beside(glint_platform::Platform::Mac), glint);
}

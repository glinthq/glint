//! Agent CLIs find the person's tools. An app started from Finder or the Dock has a bare
//! `PATH`: a CLI that npm installed is `#!/usr/bin/env node`, and `npx` runs `node`, so with it
//! neither starts. So a CLI starts with the `PATH` the app gives for its folder, the login
//! shell's (`program_path::use_source`). Which folder gets what is the app's choice, tested in
//! glint-app (`tests/agent_path.rs`).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use glint_agent::acp::launch::{Launch as AcpLaunch, Via};
use glint_agent::acp::{self, AcpAgent, Start};
use glint_agent::auth::{self, Login, LoginEvent, LoginMethod};
use glint_agent::history::ChatFolder;
use glint_agent::process::{self, Launch, Process, ProcessEvent, Signal};
use glint_agent::{Agent, codex, program_path};
use glint_platform::timing::HANG_GUARD;

/// A program `name` in `folder` that runs `script`.
fn program(folder: &Path, name: &str, script: &str) -> PathBuf {
    let path = folder.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).expect("a program");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

/// A folder `name` of this test's own.
fn folder(name: &str) -> PathBuf {
    let folder = glint_platform::temp::run_dir("glint-agent-path").join(name);
    std::fs::create_dir_all(&folder).expect("a folder");
    folder
}

/// Waits for what comes from a CLI's thread.
fn wait<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + HANG_GUARD;
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(std::time::Instant::now() < deadline, "no {what}");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Every way Glint starts a CLI asks for the `PATH` of the folder it runs in, or of none for
/// what belongs to no folder, and keeps this process's own where the app gives none. A `PATH`
/// of the person's own `env` for an added agent wins (the registry's and a sign-in method's
/// never get there: `acp::launch::UNSAFE_ENV`).
#[test]
fn every_cli_starts_with_the_path_given_for_its_folder() {
    program_path::use_source(|folder| match folder {
        None => Some("/of/no/folder".into()),
        Some(folder) if folder.ends_with("bare") => None,
        Some(folder) => Some(folder.join("bin").into()),
    });
    let own = [("PATH".to_owned(), "/the/persons/own".to_owned())];
    let bare = std::env::var("PATH").expect("a PATH");
    let given = folder("given").join("bin").display().to_string();
    for (start, place, env, expected) in [
        ("a chat", "given", &[][..], given.as_str()),
        ("a chat", "given", &own, "/the/persons/own"),
        ("a chat", "bare", &[], &bare),
        ("its sign-in", "given", &[], "/of/no/folder"),
        ("whether it is signed in", "given", &[], "/of/no/folder"),
        ("Codex's chats", "given", &[], &given),
        ("Codex's chats", "bare", &[], &bare),
        ("Cursor's chats", "given", &[], &given),
        ("Cursor's chats", "bare", &[], &bare),
        ("an added agent's chats", "given", &[], &given),
        ("an added agent's chats", "given", &own, "/the/persons/own"),
        ("an added agent's chats", "bare", &[], &bare),
    ] {
        let cwd = folder(place);
        let noted = cwd.join("path");
        std::fs::remove_file(&noted).ok();
        let cli = program(
            &cwd,
            "cli",
            &format!("echo \"$PATH\" > '{}'", noted.display()),
        );
        let name = cli.display().to_string();
        let project = [ChatFolder::project(&cwd)];
        match start {
            "a chat" => {
                let launch = Launch {
                    program: Box::new(move || Ok(cli)),
                    args: Vec::new(),
                    env: env.to_vec(),
                    cwd,
                    without_env: &[],
                    untrusted_args: None,
                    folder_args: None,
                };
                let chat = Process::<String>::launch(launch, |line| Ok(line.into()), Signal::new());
                wait("end", || {
                    let ended = |event| matches!(event, ProcessEvent::Exited { code: Some(0), .. });
                    chat.drain().into_iter().any(ended).then_some(())
                });
            }
            "its sign-in" => {
                let login =
                    Login::start_for(Agent::Claude, &name, LoginMethod::Claude, Signal::new());
                wait("sign-in", || {
                    login.drain().contains(&LoginEvent::Succeeded).then_some(())
                });
            }
            "whether it is signed in" => drop(auth::status(&name)),
            "Codex's chats" => drop(codex::history::list_folders_of(&name, &[], &project, 10)),
            "Cursor's chats" => {
                drop(acp::history::list_offered_in(
                    &AcpAgent::cursor(&name),
                    &project,
                    10,
                ));
            }
            _ => {
                let start = Start::Launch(AcpLaunch {
                    program: cli,
                    launcher_args: Vec::new(),
                    args: Vec::new(),
                    env: env.to_vec(),
                    via: Via::Command,
                });
                let agent = AcpAgent {
                    id: "added".into(),
                    name: "Added".into(),
                    start,
                };
                drop(acp::history::list_offered_in(&agent, &project, 10));
            }
        }
        let path = std::fs::read_to_string(&noted).expect(start);
        assert_eq!(path.trim_end(), expected, "{start} in {place}, {env:?}");
    }
}

/// A CLI that is neither on this process's `PATH` nor where installers put it is looked for on
/// the one the app gives. Glint-agent starts no shell itself: it did, and read its output to
/// the end, which a daemon the person's profile starts holds open for as long as it runs.
#[test]
fn a_cli_is_found_on_the_apps_path_and_no_shell_is_asked() {
    let bin = folder("bin");
    let cli = program(&bin, "glint-test-cli", "exit 0");
    let asked = bin.join("asked");
    let shell = program(
        &bin,
        "shell",
        &format!("echo asked >> '{}'", asked.display()),
    );
    // SAFETY: nothing else runs in this process yet.
    unsafe { std::env::set_var("SHELL", shell) };
    program_path::use_source(move |_| Some(bin.clone().into()));
    assert_eq!(process::find_command("glint-test-cli"), Some(cli));
    assert_eq!(process::find_command("glint-no-such-program"), None);
    assert!(!asked.exists(), "the login shell was started");
}
